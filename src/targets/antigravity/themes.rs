//! Antigravity theme persistence, media payload builder, and DOM/CSS injection runtime.
//!
//! Shares the common `src/media_library` assets (theme packages, images, videos,
//! and Wallpaper Engine video projects) with Codex while keeping Antigravity's
//! DOM/CSS tokens, state file (`antigravity-theme-state.json`), and CDP globals
//! isolated from both Codex and Antigravity-Hans localization.
use crate::media_library::{
    Framing, FramingMode, LiveWallpaperKind, MediaLibrary, image_extension,
    live_wallpaper::live_entry,
    theme_package::{image_reference, read_theme},
    video_extension, wallpaper_video,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_CUSTOM_CSS_BYTES: u64 = 512 * 1024;
pub(crate) const MAX_BLUR_PX: u8 = 24;

pub(crate) const DIRECT_FILE_OBJECT_GROUP: &str = "codex-switch-ag-video";
pub(crate) const DIRECT_FILE_INPUT_JS: &str = "(() => { const input = document.createElement('input'); input.type = 'file'; return input; })()";
pub(crate) const DIRECT_FILE_STAGE_JS: &str = r#"function (size, identity) {
  const file = this.files?.[0];
  if (!(file instanceof File) || file.size !== size) return false;
  const prev = window.__CODEX_SWITCH_AG_VIDEO_STAGED__;
  if (prev?.url) { try { URL.revokeObjectURL(prev.url); } catch {} }
  window.__CODEX_SWITCH_AG_VIDEO_STAGED__ = { blob: file, url: URL.createObjectURL(file), identity };
  return true;
}"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AntigravityThemeSource {
    ThemePackage {
        dir: PathBuf,
        name: String,
    },
    Image {
        path: PathBuf,
        name: String,
    },
    Video {
        path: PathBuf,
        name: String,
    },
    WallpaperEngineVideo {
        project_dir: PathBuf,
        name: String,
    },
    WallpaperEngineLive {
        project_dir: PathBuf,
        name: String,
        kind: LiveWallpaperKind,
    },
}

impl AntigravityThemeSource {
    pub(crate) fn id(&self) -> String {
        self.path().to_string_lossy().into_owned()
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Self::ThemePackage { name, .. }
            | Self::Image { name, .. }
            | Self::Video { name, .. }
            | Self::WallpaperEngineVideo { name, .. }
            | Self::WallpaperEngineLive { name, .. } => name,
        }
    }

    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::ThemePackage { dir, .. } => dir,
            Self::Image { path, .. } | Self::Video { path, .. } => path,
            Self::WallpaperEngineVideo { project_dir, .. }
            | Self::WallpaperEngineLive { project_dir, .. } => project_dir,
        }
    }

    pub(crate) fn is_video(&self) -> bool {
        matches!(self, Self::Video { .. } | Self::WallpaperEngineVideo { .. })
    }

    pub(crate) fn is_live_wallpaper(&self) -> bool {
        matches!(self, Self::WallpaperEngineLive { .. })
    }

    pub(crate) fn has_playback_controls(&self) -> bool {
        self.is_video() || self.is_live_wallpaper()
    }

    fn to_json(&self) -> Value {
        match self {
            Self::ThemePackage { dir, name } => json!({
                "kind": "themePackage",
                "dir": dir,
                "name": name,
            }),
            Self::Image { path, name } => json!({
                "kind": "image",
                "path": path,
                "name": name,
            }),
            Self::Video { path, name } => json!({
                "kind": "video",
                "path": path,
                "name": name,
            }),
            Self::WallpaperEngineVideo { project_dir, name } => json!({
                "kind": "wallpaperEngineVideo",
                "projectDir": project_dir,
                "name": name,
            }),
            Self::WallpaperEngineLive {
                project_dir,
                name,
                kind,
            } => json!({
                "kind": "wallpaperEngineLive",
                "projectDir": project_dir,
                "name": name,
                "liveKind": match kind {
                    LiveWallpaperKind::Web => "web",
                    LiveWallpaperKind::Scene => "scene",
                },
            }),
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        let kind = obj.get("kind")?.as_str()?;
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        match kind {
            "themePackage" => {
                let dir = obj.get("dir")?.as_str().filter(|s| !s.is_empty())?;
                Some(Self::ThemePackage {
                    dir: PathBuf::from(dir),
                    name,
                })
            }
            "image" => {
                let path = obj.get("path")?.as_str().filter(|s| !s.is_empty())?;
                Some(Self::Image {
                    path: PathBuf::from(path),
                    name,
                })
            }
            "video" => {
                let path = obj.get("path")?.as_str().filter(|s| !s.is_empty())?;
                Some(Self::Video {
                    path: PathBuf::from(path),
                    name,
                })
            }
            "wallpaperEngineVideo" => {
                let project_dir = obj.get("projectDir")?.as_str().filter(|s| !s.is_empty())?;
                Some(Self::WallpaperEngineVideo {
                    project_dir: PathBuf::from(project_dir),
                    name,
                })
            }
            "wallpaperEngineLive" => {
                let project_dir = obj.get("projectDir")?.as_str().filter(|s| !s.is_empty())?;
                let live_kind = match obj.get("liveKind").and_then(Value::as_str)? {
                    "web" => LiveWallpaperKind::Web,
                    "scene" => LiveWallpaperKind::Scene,
                    _ => return None,
                };
                Some(Self::WallpaperEngineLive {
                    project_dir: PathBuf::from(project_dir),
                    name,
                    kind: live_kind,
                })
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AntigravityThemeEffects {
    pub(crate) transparency: u8,
    pub(crate) wallpaper_reveal: u8,
    pub(crate) wallpaper_blur: u8,
    pub(crate) composer_transparency: u8,
    pub(crate) composer_occluded_transparency: u8,
    pub(crate) full_ui: bool,
    pub(crate) video_muted: bool,
    pub(crate) video_volume: u8,
    pub(crate) video_speed_tenths: u8,
    pub(crate) global_muted: bool,
    pub(crate) global_volume: u8,
    pub(crate) framing: Framing,
}

fn default_transparency() -> u8 {
    65
}

fn default_wallpaper_reveal() -> u8 {
    85
}

fn default_composer_transparency() -> u8 {
    60
}

fn default_composer_occluded_transparency() -> u8 {
    20
}

fn default_video_volume() -> u8 {
    50
}

fn default_video_speed_tenths() -> u8 {
    crate::media_library::ui::transport::DEFAULT_VIDEO_SPEED_TENTHS
}

impl Default for AntigravityThemeEffects {
    fn default() -> Self {
        Self {
            transparency: default_transparency(),
            wallpaper_reveal: default_wallpaper_reveal(),
            wallpaper_blur: 0,
            composer_transparency: default_composer_transparency(),
            composer_occluded_transparency: default_composer_occluded_transparency(),
            full_ui: false,
            video_muted: false,
            video_volume: default_video_volume(),
            video_speed_tenths: default_video_speed_tenths(),
            global_muted: false,
            global_volume: 100,
            framing: Framing::default(),
        }
    }
}

impl AntigravityThemeEffects {
    pub(crate) fn clamped(&self) -> Self {
        let speed_range = crate::media_library::ui::transport::VIDEO_SPEED_TENTHS;
        let video_speed_tenths = if speed_range.contains(&self.video_speed_tenths) {
            self.video_speed_tenths
        } else {
            default_video_speed_tenths()
        };
        Self {
            transparency: self.transparency.min(100),
            wallpaper_reveal: self.wallpaper_reveal.min(100),
            wallpaper_blur: self.wallpaper_blur.min(MAX_BLUR_PX),
            composer_transparency: self.composer_transparency.min(100),
            composer_occluded_transparency: self.composer_occluded_transparency.min(100),
            full_ui: self.full_ui,
            video_muted: self.video_muted,
            video_volume: self.video_volume.min(100),
            video_speed_tenths,
            global_muted: self.global_muted,
            global_volume: self.global_volume.min(100),
            framing: Framing {
                mode: self.framing.mode,
                flip_horizontal: self.framing.flip_horizontal,
                zoom: self.framing.zoom.clamp(1.0, 3.0),
                x: self.framing.x.clamp(0.0, 1.0),
                y: self.framing.y.clamp(0.0, 1.0),
            },
        }
    }

    pub(crate) fn effective_muted(&self) -> bool {
        self.video_muted || self.global_muted
    }

    pub(crate) fn effective_volume_ratio(&self) -> f64 {
        let target = self.video_volume.min(100);
        let global = self.global_volume.min(100);
        if global == 100 {
            f64::from(target) / 100.0
        } else {
            (f64::from(target) * f64::from(global)) / 10_000.0
        }
    }

    pub(crate) fn effective_volume_percent(&self) -> u8 {
        let target = u16::from(self.video_volume.min(100));
        let global = u16::from(self.global_volume.min(100));
        ((target * global + 50) / 100) as u8
    }

    fn to_json(&self) -> Value {
        let clamped = self.clamped();
        json!({
            "transparency": clamped.transparency,
            "wallpaperReveal": clamped.wallpaper_reveal,
            "wallpaperBlur": clamped.wallpaper_blur,
            "composerTransparency": clamped.composer_transparency,
            "composerOccludedTransparency": clamped.composer_occluded_transparency,
            "fullUi": clamped.full_ui,
            "videoMuted": clamped.video_muted,
            "videoVolume": clamped.video_volume,
            "videoSpeedTenths": clamped.video_speed_tenths,
            "globalMuted": clamped.global_muted,
            "globalVolume": clamped.global_volume,
            "framing": clamped.framing.json(),
        })
    }

    fn from_json(value: &Value) -> Self {
        let read_u8 = |key: &str, default: u8| {
            value[key]
                .as_u64()
                .map_or(default, |v| v.min(u64::from(u8::MAX)) as u8)
        };
        Self {
            transparency: read_u8("transparency", default_transparency()),
            wallpaper_reveal: read_u8("wallpaperReveal", default_wallpaper_reveal()),
            wallpaper_blur: read_u8("wallpaperBlur", 0),
            composer_transparency: read_u8("composerTransparency", default_composer_transparency()),
            composer_occluded_transparency: read_u8(
                "composerOccludedTransparency",
                default_composer_occluded_transparency(),
            ),
            full_ui: value["fullUi"].as_bool().unwrap_or(false),
            video_muted: value["videoMuted"].as_bool().unwrap_or(false),
            video_volume: read_u8("videoVolume", default_video_volume()),
            video_speed_tenths: read_u8("videoSpeedTenths", default_video_speed_tenths()),
            global_muted: value["globalMuted"].as_bool().unwrap_or(false),
            global_volume: read_u8("globalVolume", 100),
            framing: Framing::from_json(&value["framing"]),
        }
        .clamped()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AntigravityThemeState {
    pub(crate) selected: Option<AntigravityThemeSource>,
    pub(crate) effects: AntigravityThemeEffects,
}

impl AntigravityThemeState {
    pub(crate) fn clamped(&self) -> Self {
        Self {
            selected: self.selected.clone(),
            effects: self.effects.clamped(),
        }
    }

    fn to_json(&self) -> Value {
        let clamped = self.clamped();
        json!({
            "selected": clamped.selected.as_ref().map(AntigravityThemeSource::to_json),
            "effects": clamped.effects.to_json(),
        })
    }

    fn from_json(value: &Value) -> Self {
        Self {
            selected: AntigravityThemeSource::from_json(&value["selected"]),
            effects: AntigravityThemeEffects::from_json(&value["effects"]),
        }
        .clamped()
    }
}

pub(crate) fn load_state(path: &Path) -> Result<AntigravityThemeState> {
    let raw = crate::persistence::state_file::read(
        path,
        crate::persistence::state_file::DEFAULT_MAX_BYTES,
    )?;
    if raw.is_null() {
        return Ok(AntigravityThemeState::default());
    }
    ensure!(
        raw.is_object(),
        "Invalid Antigravity theme state {}",
        path.display()
    );
    Ok(AntigravityThemeState::from_json(&raw))
}

pub(crate) fn save_state(path: &Path, state: &AntigravityThemeState) -> Result<()> {
    crate::persistence::state_file::write(path, &state.to_json())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DirectVideoSpec {
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
    pub(crate) identity: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LiveWallpaperSpec {
    pub(crate) project_dir: PathBuf,
    pub(crate) kind: LiveWallpaperKind,
    pub(crate) identity: String,
}

#[derive(Clone, Debug)]
pub(crate) struct PreparedThemePayload {
    pub(crate) fingerprint: String,
    pub(crate) direct_video: Option<DirectVideoSpec>,
    pub(crate) live_wallpaper: Option<LiveWallpaperSpec>,
    pub(crate) install_script: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ThemeProbeState {
    pub(crate) installed: bool,
    pub(crate) matches_fingerprint: bool,
    pub(crate) has_video_blob: bool,
    pub(crate) has_cleanup: bool,
}

impl ThemeProbeState {
    pub(crate) fn from_cdp_value(value: &Value) -> Self {
        Self {
            installed: value["installed"].as_bool().unwrap_or(false),
            matches_fingerprint: value["matches"].as_bool().unwrap_or(false),
            has_video_blob: value["hasVideoBlob"].as_bool().unwrap_or(false),
            has_cleanup: value["hasCleanup"].as_bool().unwrap_or(false),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AgPlaybackState {
    pub(crate) position: f64,
    pub(crate) duration: f64,
    pub(crate) seekable: bool,
    pub(crate) paused: bool,
    pub(crate) identity: String,
}

impl AgPlaybackState {
    pub(crate) fn from_cdp_value(value: &Value) -> Option<Self> {
        let position = value["position"].as_f64()?;
        let duration = value["duration"].as_f64()?;
        let seekable = value["seekable"].as_bool()?;
        let paused = value["paused"].as_bool()?;
        let identity = value["identity"].as_str()?.to_owned();
        (duration.is_finite()
            && duration >= 0.0
            && (!seekable || duration > 0.0)
            && position.is_finite()
            && position >= 0.0
            && !identity.is_empty())
        .then_some(Self {
            position,
            duration,
            seekable,
            paused,
            identity,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum AgPlaybackControl {
    Pause(bool),
    Seek(f64),
}

pub(crate) fn playback_expression(control: Option<AgPlaybackControl>) -> Result<String> {
    let command = match control {
        None => Value::Null,
        Some(AgPlaybackControl::Pause(paused)) => json!({ "paused": paused }),
        Some(AgPlaybackControl::Seek(position)) => {
            ensure!(
                position.is_finite() && position >= 0.0,
                "Invalid video position"
            );
            json!({ "position": position })
        }
    };
    let command_json = serde_json::to_string(&command)?;
    Ok(format!(
        r#"(() => {{
  const api = window.__CODEX_SWITCH_AG_PLAYBACK__;
  if (!api || typeof api.read !== 'function') return null;
  const cmd = {command_json};
  if (cmd && typeof cmd.paused === 'boolean' && typeof api.setPaused === 'function') {{
    return api.setPaused(cmd.paused);
  }}
  if (cmd && typeof cmd.position === 'number' && typeof api.seek === 'function') {{
    return api.seek(cmd.position);
  }}
  return api.read();
}})()"#
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemeRestoreOutcome {
    Restored,
    AlreadyClean,
}

pub(crate) fn parse_theme_restore_outcome(value: &Value) -> ThemeRestoreOutcome {
    match value.as_str() {
        Some("restored") => ThemeRestoreOutcome::Restored,
        _ => ThemeRestoreOutcome::AlreadyClean,
    }
}

pub(crate) fn probe_theme_expression(
    expected_fp: Option<&str>,
    expected_video_id: Option<&str>,
) -> String {
    let fp_json =
        serde_json::to_string(&expected_fp.unwrap_or_default()).unwrap_or_else(|_| "\"\"".into());
    let video_json = serde_json::to_string(&expected_video_id.unwrap_or_default())
        .unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"(() => {{
  const expectedFp = {fp_json};
  const expectedVideoId = {video_json};
  const installed = Boolean(window.__CODEX_SWITCH_AG_THEME_INSTALLED__);
  const currentFp = typeof window.__CODEX_SWITCH_AG_THEME_FP__ === 'string' ? window.__CODEX_SWITCH_AG_THEME_FP__ : '';
  const state = window.__CODEX_SWITCH_AG_THEME_STATE__;
  const staged = window.__CODEX_SWITCH_AG_VIDEO_STAGED__;
  const hasVideoBlob = Boolean(
    expectedVideoId && (
      (state && state.identity === expectedVideoId && state.blob instanceof Blob) ||
      (staged && staged.identity === expectedVideoId && staged.blob instanceof Blob)
    )
  );
  return {{
    installed,
    matches: installed && Boolean(expectedFp) && currentFp === expectedFp,
    hasVideoBlob,
    hasCleanup: typeof window.__CODEX_SWITCH_AG_THEME_CLEANUP__ === 'function',
  }};
}})()"#
    )
}

pub(crate) fn exchange_web_frame_expression(arg: &str) -> String {
    format!("window.__CODEX_SWITCH_AG_WEB_FRAMES__?.exchange?.({arg}) ?? null")
}

pub(crate) fn restore_theme_expression() -> &'static str {
    r#"(() => {
  const wasInstalled = Boolean(
    window.__CODEX_SWITCH_AG_THEME_INSTALLED__ ||
    document.getElementById('codex-switch-ag-theme-style') ||
    document.getElementById('codex-switch-ag-theme-custom-css') ||
    document.getElementById('codex-switch-ag-theme-media')
  );
  if (typeof window.__CODEX_SWITCH_AG_THEME_CLEANUP__ === 'function') {
    try { window.__CODEX_SWITCH_AG_THEME_CLEANUP__(); } catch {}
  }
  if (typeof window.__CODEX_SWITCH_AG_SCROLL_DISPOSE__ === 'function') {
    try { window.__CODEX_SWITCH_AG_SCROLL_DISPOSE__(); } catch {}
  }
  if (typeof window.__CODEX_SWITCH_AG_WEB_DISPOSE__ === 'function') {
    try { window.__CODEX_SWITCH_AG_WEB_DISPOSE__(); } catch {}
  }
  try { delete document.documentElement.dataset.codexSwitchComposerOccluded; } catch {}
  for (const id of [
    'codex-switch-ag-theme-style',
    'codex-switch-ag-theme-custom-css',
    'codex-switch-ag-theme-media',
  ]) {
    const node = document.getElementById(id);
    if (node && node.parentNode) node.parentNode.removeChild(node);
  }
  for (const key of ['__CODEX_SWITCH_AG_THEME_STATE__', '__CODEX_SWITCH_AG_VIDEO_STAGED__']) {
    const holder = window[key];
    if (holder && holder.url) {
      try { URL.revokeObjectURL(holder.url); } catch {}
    }
    try { delete window[key]; } catch {}
  }
  try { delete window.__CODEX_SWITCH_AG_THEME_INSTALLED__; } catch {}
  try { delete window.__CODEX_SWITCH_AG_THEME_FP__; } catch {}
  try { delete window.__CODEX_SWITCH_AG_THEME_CLEANUP__; } catch {}
  try { delete window.__CODEX_SWITCH_AG_PLAYBACK__; } catch {}
  try { delete window.__CODEX_SWITCH_AG_WEB_FRAMES__; } catch {}
  try { delete window.__CODEX_SWITCH_AG_WEB_DISPOSE__; } catch {}
  return wasInstalled ? 'restored' : 'clean';
})()"#
}

enum ResolvedMedia {
    None,
    ImageDataUri { data_uri: String, identity: String },
    DirectVideo(DirectVideoSpec),
    LiveFrames(LiveWallpaperSpec),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ThemeOptions {
    pub(crate) background_playback: bool,
    pub(crate) settings_theme: bool,
}
impl Default for ThemeOptions {
    fn default() -> Self {
        Self {
            background_playback: true,
            settings_theme: true,
        }
    }
}

#[cfg(test)]
pub(crate) fn prepare_payload(
    state: &AntigravityThemeState,
    media_library_path: Option<&Path>,
) -> Result<Option<PreparedThemePayload>> {
    prepare_payload_with_options(state, media_library_path, ThemeOptions::default())
}

pub(crate) fn prepare_payload_with_options(
    state: &AntigravityThemeState,
    media_library_path: Option<&Path>,
    options: ThemeOptions,
) -> Result<Option<PreparedThemePayload>> {
    let Some(source) = state.selected.as_ref() else {
        return Ok(None);
    };
    let mut effects = state.effects.clamped();
    let (media, style_json, raw_custom_css) = match source {
        AntigravityThemeSource::ThemePackage { dir, .. } => {
            let (media, theme_json, custom_css) = resolve_theme_package(dir, effects.full_ui)?;
            if theme_json["wallpaperFraming"].is_object() {
                effects.framing = Framing::from_json(&theme_json["wallpaperFraming"]);
            }
            (media, effects.full_ui.then_some(theme_json), custom_css)
        }
        AntigravityThemeSource::Image { path, .. } => {
            let (style_json, custom_css) =
                resolve_media_style(media_library_path, path, effects.full_ui)?;
            (resolve_image_file(path)?, style_json, custom_css)
        }
        AntigravityThemeSource::Video { path, .. } => {
            let (style_json, custom_css) =
                resolve_media_style(media_library_path, path, effects.full_ui)?;
            (
                ResolvedMedia::DirectVideo(resolve_video_spec(path)?),
                style_json,
                custom_css,
            )
        }
        AntigravityThemeSource::WallpaperEngineVideo { project_dir, .. } => {
            let video_path = wallpaper_video(project_dir)?;
            let (style_json, custom_css) =
                resolve_media_style(media_library_path, &video_path, effects.full_ui)?;
            (
                ResolvedMedia::DirectVideo(resolve_video_spec(&video_path)?),
                style_json,
                custom_css,
            )
        }
        AntigravityThemeSource::WallpaperEngineLive {
            project_dir, kind, ..
        } => {
            ensure!(
                cfg!(any(windows, target_os = "macos")),
                "Web and Scene wallpapers require Windows or macOS"
            );
            let spec = resolve_live_spec(project_dir, *kind)?;
            let (style_json, custom_css) =
                resolve_media_style(media_library_path, &spec.project_dir, effects.full_ui)?;
            (ResolvedMedia::LiveFrames(spec), style_json, custom_css)
        }
    };

    let custom_css =
        combine_full_style_css(style_json.as_ref(), raw_custom_css.as_deref(), &effects);

    let media_identity = match &media {
        ResolvedMedia::None => "none",
        ResolvedMedia::ImageDataUri { identity, .. } => identity.as_str(),
        ResolvedMedia::DirectVideo(spec) => spec.identity.as_str(),
        ResolvedMedia::LiveFrames(spec) => spec.identity.as_str(),
    };
    let fingerprint = compute_fingerprint(
        source,
        media_identity,
        custom_css.as_deref().unwrap_or_default(),
        &effects,
        options,
    );

    let css = build_theme_css(&effects);
    let direct_video = match &media {
        ResolvedMedia::DirectVideo(spec) => Some(spec.clone()),
        _ => None,
    };
    let live_wallpaper = match &media {
        ResolvedMedia::LiveFrames(spec) => Some(spec.clone()),
        _ => None,
    };
    let install_script = build_install_script(
        &fingerprint,
        &css,
        custom_css.as_deref(),
        &media,
        &effects,
        options,
    )?;

    Ok(Some(PreparedThemePayload {
        fingerprint,
        direct_video,
        live_wallpaper,
        install_script,
    }))
}

fn resolve_media_style(
    media_library_path: Option<&Path>,
    playback_path: &Path,
    full_ui: bool,
) -> Result<(Option<Value>, Option<String>)> {
    if !full_ui {
        return Ok((None, None));
    }
    let Some(lib_path) = media_library_path else {
        return Ok((None, None));
    };
    let Some(style) = MediaLibrary::new(lib_path.to_owned()).style(playback_path)? else {
        return Ok((None, None));
    };
    let css = style.css.and_then(|text| {
        let trimmed = text.trim();
        (!trimmed.is_empty() && trimmed.len() as u64 <= MAX_CUSTOM_CSS_BYTES)
            .then(|| trimmed.to_owned())
    });
    Ok((Some(style.json), css))
}

fn combine_full_style_css(
    style_json: Option<&Value>,
    custom_css: Option<&str>,
    effects: &AntigravityThemeEffects,
) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(json) = style_json {
        let overrides = build_full_style_css(json, effects);
        if !overrides.is_empty() {
            parts.push(overrides);
        }
    }
    if let Some(css) = custom_css {
        let trimmed = css.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed.to_owned());
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

fn parse_rgb(color: &str) -> Option<(u8, u8, u8)> {
    let trimmed = color.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        let expanded = match hex.len() {
            3 => format!("{0}{0}{1}{1}{2}{2}", &hex[0..1], &hex[1..2], &hex[2..3]),
            6 | 8 => hex[0..6].to_owned(),
            _ => return None,
        };
        let r = u8::from_str_radix(&expanded[0..2], 16).ok()?;
        let g = u8::from_str_radix(&expanded[2..4], 16).ok()?;
        let b = u8::from_str_radix(&expanded[4..6], 16).ok()?;
        return Some((r, g, b));
    }
    let body = trimmed
        .strip_prefix("rgba(")
        .or_else(|| trimmed.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let mut parts = body.split(',').map(|p| p.trim().parse::<f32>().ok());
    let r = parts.next()??.clamp(0.0, 255.0).round() as u8;
    let g = parts.next()??.clamp(0.0, 255.0).round() as u8;
    let b = parts.next()??.clamp(0.0, 255.0).round() as u8;
    Some((r, g, b))
}

fn build_full_style_css(theme_json: &Value, effects: &AntigravityThemeEffects) -> String {
    let Some(colors) = theme_json["colors"].as_object() else {
        return String::new();
    };
    let panel_alpha = ((100.0 - f32::from(effects.transparency)) / 100.0).clamp(0.0, 1.0);
    let sidebar_alpha = (panel_alpha * 0.92).clamp(0.0, 1.0);
    let card_alpha = if panel_alpha <= 0.001 {
        0.0
    } else {
        (panel_alpha * 1.05).clamp(0.0, 0.95)
    };
    let mut decls = Vec::new();
    let read_rgb = |key: &str| colors.get(key).and_then(Value::as_str).and_then(parse_rgb);
    if let Some((r, g, b)) = read_rgb("background") {
        decls.push(format!("  --codex-switch-base-bg: rgb({r}, {g}, {b});"));
        decls.push(format!(
            "  --background: rgba({r}, {g}, {b}, {panel_alpha:.3}) !important;"
        ));
        decls.push(format!(
            "  --color-background: rgba({r}, {g}, {b}, {panel_alpha:.3}) !important;"
        ));
    }
    if let Some((r, g, b)) = read_rgb("panel") {
        decls.push(format!(
            "  --sidebar: rgba({r}, {g}, {b}, {sidebar_alpha:.3}) !important;"
        ));
        decls.push(format!(
            "  --color-sidebar: rgba({r}, {g}, {b}, {sidebar_alpha:.3}) !important;"
        ));
        decls.push(format!(
            "  --shell-canvas: rgba({r}, {g}, {b}, {sidebar_alpha:.3}) !important;"
        ));
        decls.push(format!(
            "  --card: rgba({r}, {g}, {b}, {card_alpha:.3}) !important;"
        ));
        decls.push(format!(
            "  --color-card: rgba({r}, {g}, {b}, {card_alpha:.3}) !important;"
        ));
        decls.push(format!(
            "  --glass: rgba({r}, {g}, {b}, {card_alpha:.3}) !important;"
        ));
    }
    if let Some((r, g, b)) = read_rgb("panelAlt") {
        decls.push(format!(
            "  --secondary: rgba({r}, {g}, {b}, {card_alpha:.3}) !important;"
        ));
    }
    if let Some((r, g, b)) = read_rgb("accent") {
        decls.push(format!("  --primary: rgb({r}, {g}, {b}) !important;"));
        decls.push(format!("  --accent: rgb({r}, {g}, {b}) !important;"));
    }
    if let Some((r, g, b)) = read_rgb("text") {
        decls.push(format!("  --foreground: rgb({r}, {g}, {b}) !important;"));
        decls.push(format!(
            "  --color-foreground: rgb({r}, {g}, {b}) !important;"
        ));
    }
    if let Some((r, g, b)) = read_rgb("muted") {
        decls.push(format!(
            "  --muted-foreground: rgb({r}, {g}, {b}) !important;"
        ));
    }
    if let Some((r, g, b)) = read_rgb("line") {
        decls.push(format!("  --border: rgb({r}, {g}, {b}) !important;"));
        decls.push(format!("  --color-border: rgb({r}, {g}, {b}) !important;"));
    }
    if decls.is_empty() {
        return String::new();
    }
    format!(
        ":root,\nbody.theme-standalone.theme-light,\nbody.theme-standalone.theme-dark,\n.dark {{\n{}\n}}",
        decls.join("\n")
    )
}

fn resolve_theme_package(
    dir: &Path,
    full_ui: bool,
) -> Result<(ResolvedMedia, Value, Option<String>)> {
    ensure!(
        dir.is_dir(),
        "Theme folder does not exist: {}",
        dir.display()
    );
    let theme_json = read_theme(dir)?;
    let media = if let Some(image_ref) = image_reference(&theme_json) {
        let image_path = resolve_contained_path(dir, image_ref)?;
        if video_extension(&image_path) {
            ResolvedMedia::DirectVideo(resolve_video_spec(&image_path)?)
        } else {
            resolve_image_file(&image_path)?
        }
    } else {
        ResolvedMedia::None
    };

    let css_path = dir.join("theme.css");
    let custom_css = if (full_ui || matches!(media, ResolvedMedia::None)) && css_path.is_file() {
        let meta = fs::metadata(&css_path)?;
        ensure!(
            meta.len() <= MAX_CUSTOM_CSS_BYTES,
            "Theme stylesheet exceeds {} bytes",
            MAX_CUSTOM_CSS_BYTES
        );
        let text = fs::read_to_string(&css_path)
            .with_context(|| format!("Could not read {}", css_path.display()))?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    } else {
        None
    };

    ensure!(
        !matches!(media, ResolvedMedia::None) || custom_css.is_some(),
        "Theme package has neither a background image nor a theme.css stylesheet"
    );

    Ok((media, theme_json, custom_css))
}

fn resolve_contained_path(dir: &Path, reference: &str) -> Result<PathBuf> {
    let trimmed = reference.trim();
    ensure!(
        !trimmed.is_empty(),
        "Empty background reference in theme.json"
    );
    let root = fs::canonicalize(dir)
        .with_context(|| format!("Could not resolve theme folder {}", dir.display()))?;
    let candidate = dir.join(trimmed);
    let canonical = fs::canonicalize(&candidate)
        .with_context(|| format!("Theme background file not found: {}", candidate.display()))?;
    ensure!(
        canonical.starts_with(&root),
        "Theme background path must stay inside the theme folder"
    );
    Ok(canonical)
}

fn resolve_image_file(path: &Path) -> Result<ResolvedMedia> {
    ensure!(
        image_extension(path),
        "Unsupported image format: {}",
        path.display()
    );
    let metadata =
        fs::metadata(path).with_context(|| format!("Could not read {}", path.display()))?;
    ensure!(
        metadata.is_file(),
        "Image path is not a file: {}",
        path.display()
    );
    ensure!(
        metadata.len() > 0 && metadata.len() <= MAX_IMAGE_BYTES,
        "Image file must be non-empty and at most 32 MiB"
    );
    let bytes = fs::read(path).with_context(|| format!("Could not read {}", path.display()))?;
    let mime = image_mime(path);
    let data_uri = format!("data:{mime};base64,{}", STANDARD.encode(&bytes));
    let identity = file_identity(path, &metadata)?;
    Ok(ResolvedMedia::ImageDataUri { data_uri, identity })
}

pub(crate) fn resolve_video_spec(path: &Path) -> Result<DirectVideoSpec> {
    ensure!(
        path.is_absolute() && video_extension(path),
        "Unsupported video file: {}",
        path.display()
    );
    let metadata =
        fs::metadata(path).with_context(|| format!("Could not read {}", path.display()))?;
    ensure!(
        metadata.is_file() && metadata.len() > 0,
        "Video file is empty or missing: {}",
        path.display()
    );
    let identity = file_identity(path, &metadata)?;
    Ok(DirectVideoSpec {
        path: path.to_owned(),
        size: metadata.len(),
        identity,
    })
}

fn resolve_live_spec(project_dir: &Path, kind: LiveWallpaperKind) -> Result<LiveWallpaperSpec> {
    let canonical = fs::canonicalize(project_dir).with_context(|| {
        format!(
            "Could not resolve wallpaper folder {}",
            project_dir.display()
        )
    })?;
    let entry = live_entry(kind, &canonical)?;
    let kind_code = match kind {
        LiveWallpaperKind::Web => "web",
        LiveWallpaperKind::Scene => "scene",
    };
    let digest = Sha256::digest(
        format!(
            "live:{kind_code}:{}:{}",
            canonical.display(),
            entry.display()
        )
        .as_bytes(),
    );
    Ok(LiveWallpaperSpec {
        project_dir: canonical,
        kind,
        identity: format!("{digest:x}"),
    })
}

fn file_identity(path: &Path, metadata: &fs::Metadata) -> Result<String> {
    let modified = metadata.modified().ok();
    let digest =
        Sha256::digest(format!("{}:{}:{modified:?}", path.display(), metadata.len()).as_bytes());
    Ok(format!("{digest:x}"))
}

fn image_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        _ => "image/png",
    }
}

fn compute_fingerprint(
    source: &AntigravityThemeSource,
    media_identity: &str,
    custom_css: &str,
    effects: &AntigravityThemeEffects,
    options: ThemeOptions,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"ag-theme-v6:");
    hasher.update(source.id().as_bytes());
    hasher.update(b"\nmedia:");
    hasher.update(media_identity.as_bytes());
    hasher.update(b"\ncss:");
    hasher.update(custom_css.as_bytes());
    hasher.update(
        format!(
            "\nt={};r={};b={};c={};co={};fu={};m={};v={};s={};gm={};gv={};bp={};settings={};f={}",
            effects.transparency,
            effects.wallpaper_reveal,
            effects.wallpaper_blur,
            effects.composer_transparency,
            effects.composer_occluded_transparency,
            effects.full_ui,
            effects.video_muted,
            effects.video_volume,
            effects.video_speed_tenths,
            effects.global_muted,
            effects.global_volume,
            options.background_playback,
            options.settings_theme,
            effects.framing.json()
        )
        .as_bytes(),
    );
    let full = format!("{:x}", hasher.finalize());
    full[..16].to_owned()
}

fn build_theme_css(effects: &AntigravityThemeEffects) -> String {
    // Match Codex DreamSkin semantics: 100% transparency => alpha 0.0 (fully clear),
    // 0% transparency => alpha 1.0 (opaque). Outer shells (.agy-shell, .agy-inset-shell,
    // .agy-sheet) stay 100% transparent so only ONE translucent veil paints over the media.
    let panel_alpha = ((100.0 - f32::from(effects.transparency)) / 100.0).clamp(0.0, 1.0);
    let sidebar_alpha = (panel_alpha * 0.92).clamp(0.0, 1.0);
    let card_alpha = if panel_alpha <= 0.001 {
        0.0
    } else {
        (panel_alpha * 1.05).clamp(0.0, 0.95)
    };
    let composer_alpha =
        ((100.0 - f32::from(effects.composer_transparency)) / 100.0).clamp(0.0, 1.0);
    let composer_occluded_alpha =
        ((100.0 - f32::from(effects.composer_occluded_transparency)) / 100.0).clamp(0.0, 1.0);
    let composer_border_alpha = (composer_alpha * 0.45).clamp(0.0, 0.55);
    let composer_occluded_border_alpha = (composer_occluded_alpha * 0.55).clamp(0.0, 0.65);
    let composer_ring_alpha = (composer_alpha * 0.85).clamp(0.0, 0.95);
    let composer_occluded_ring_alpha = (composer_occluded_alpha * 0.85).clamp(0.0, 0.95);
    let composer_highlight_alpha = (composer_alpha * 0.65).clamp(0.0, 0.85);
    let composer_occluded_highlight_alpha = (composer_occluded_alpha * 0.65).clamp(0.0, 0.85);
    let composer_shadow_alpha = (composer_alpha * 0.067).clamp(0.0, 0.08);
    let composer_occluded_shadow_alpha = (composer_occluded_alpha * 0.067).clamp(0.0, 0.08);
    let composer_drop_alpha = (composer_alpha * 0.04).clamp(0.0, 0.05);
    let composer_occluded_drop_alpha = (composer_occluded_alpha * 0.04).clamp(0.0, 0.05);
    let media_opacity = (f32::from(effects.wallpaper_reveal) / 100.0).clamp(0.0, 1.0);
    let dialog_alpha = (0.86 + panel_alpha * 0.12).clamp(0.86, 0.98);

    let object_fit = match effects.framing.mode {
        FramingMode::Cover => "cover",
        FramingMode::Contain => "contain",
        FramingMode::Stretch => "fill",
    };
    let pos_x = (effects.framing.x.clamp(0.0, 1.0) * 100.0).round();
    let pos_y = (effects.framing.y.clamp(0.0, 1.0) * 100.0).round();
    let scale_x = if effects.framing.flip_horizontal {
        -effects.framing.zoom
    } else {
        effects.framing.zoom
    };
    let scale_y = effects.framing.zoom;
    let blur_px = effects.wallpaper_blur;
    // Slight overscan when blurring avoids transparent halos around viewport edges.
    let blur_scale = if blur_px > 0 { 1.04 } else { 1.0 };
    let final_sx = scale_x * blur_scale;
    let final_sy = scale_y * blur_scale;

    format!(
        r#"/* Codex Switch — Antigravity Theme Runtime */
:root,
body.theme-standalone.theme-light {{
  --codex-switch-base-bg: #ffffff;
  --background: rgba(255, 255, 255, {panel_alpha:.3}) !important;
  --color-background: rgba(255, 255, 255, {panel_alpha:.3}) !important;
  --sidebar: rgba(250, 250, 250, {sidebar_alpha:.3}) !important;
  --color-sidebar: rgba(250, 250, 250, {sidebar_alpha:.3}) !important;
  --shell: transparent !important;
  --shell-canvas: rgba(250, 250, 250, {sidebar_alpha:.3}) !important;
  --card: rgba(255, 255, 255, {card_alpha:.3}) !important;
  --color-card: rgba(255, 255, 255, {card_alpha:.3}) !important;
  --glass: rgba(255, 255, 255, {card_alpha:.3}) !important;
  --codex-switch-composer-bg: rgba(255, 255, 255, {composer_alpha:.3});
  --codex-switch-composer-border: rgba(220, 224, 232, {composer_border_alpha:.3});
  --codex-switch-composer-shadow: rgba(10, 10, 12, {composer_drop_alpha:.3}) 0px 1px 2px 0px inset, rgba(249, 249, 249, {composer_ring_alpha:.3}) 0px 0px 0px 4px, rgba(10, 10, 12, {composer_shadow_alpha:.3}) 0px 0px 0px 5px, rgba(10, 10, 12, {composer_drop_alpha:.3}) 0px 12px 28px -10px;
  --codex-switch-composer-card-shadow: rgba(255, 255, 255, {composer_highlight_alpha:.3}) 0px 1px 0px 0px inset, rgba(10, 10, 12, {composer_shadow_alpha:.3}) 0px 0px 0px 1px, rgba(10, 10, 12, {composer_drop_alpha:.3}) 0px 2px 6px -1px;
  --codex-switch-composer-occluded-bg: rgba(255, 255, 255, {composer_occluded_alpha:.3});
  --codex-switch-composer-occluded-border: rgba(210, 214, 224, {composer_occluded_border_alpha:.3});
  --codex-switch-composer-occluded-shadow: rgba(10, 10, 12, {composer_occluded_drop_alpha:.3}) 0px 1px 2px 0px inset, rgba(249, 249, 249, {composer_occluded_ring_alpha:.3}) 0px 0px 0px 4px, rgba(10, 10, 12, {composer_occluded_shadow_alpha:.3}) 0px 0px 0px 5px, rgba(10, 10, 12, {composer_occluded_drop_alpha:.3}) 0px 12px 28px -10px;
  --codex-switch-composer-occluded-card-shadow: rgba(255, 255, 255, {composer_occluded_highlight_alpha:.3}) 0px 1px 0px 0px inset, rgba(10, 10, 12, {composer_occluded_shadow_alpha:.3}) 0px 0px 0px 1px, rgba(10, 10, 12, {composer_occluded_drop_alpha:.3}) 0px 2px 6px -1px;
  --codex-switch-dialog-bg: rgba(255, 255, 255, {dialog_alpha:.3});
}}
body.theme-standalone.theme-dark,
.dark {{
  --codex-switch-base-bg: #121316;
  --background: rgba(18, 19, 22, {panel_alpha:.3}) !important;
  --color-background: rgba(18, 19, 22, {panel_alpha:.3}) !important;
  --sidebar: rgba(14, 15, 18, {sidebar_alpha:.3}) !important;
  --color-sidebar: rgba(14, 15, 18, {sidebar_alpha:.3}) !important;
  --shell: transparent !important;
  --shell-canvas: rgba(14, 15, 18, {sidebar_alpha:.3}) !important;
  --card: rgba(24, 25, 30, {card_alpha:.3}) !important;
  --color-card: rgba(24, 25, 30, {card_alpha:.3}) !important;
  --glass: rgba(24, 25, 30, {card_alpha:.3}) !important;
  --codex-switch-composer-bg: rgba(24, 25, 30, {composer_alpha:.3});
  --codex-switch-composer-border: rgba(255, 255, 255, {composer_border_alpha:.3});
  --codex-switch-composer-shadow: rgba(255, 255, 255, {composer_drop_alpha:.3}) 0px 1px 2px 0px inset, rgba(24, 25, 30, {composer_ring_alpha:.3}) 0px 0px 0px 4px, rgba(255, 255, 255, {composer_shadow_alpha:.3}) 0px 0px 0px 5px, rgba(0, 0, 0, {composer_drop_alpha:.3}) 0px 12px 28px -10px;
  --codex-switch-composer-card-shadow: rgba(255, 255, 255, {composer_highlight_alpha:.3}) 0px 1px 0px 0px inset, rgba(255, 255, 255, {composer_shadow_alpha:.3}) 0px 0px 0px 1px;
  --codex-switch-composer-occluded-bg: rgba(24, 25, 30, {composer_occluded_alpha:.3});
  --codex-switch-composer-occluded-border: rgba(255, 255, 255, {composer_occluded_border_alpha:.3});
  --codex-switch-composer-occluded-shadow: rgba(255, 255, 255, {composer_occluded_drop_alpha:.3}) 0px 1px 2px 0px inset, rgba(24, 25, 30, {composer_occluded_ring_alpha:.3}) 0px 0px 0px 4px, rgba(255, 255, 255, {composer_occluded_shadow_alpha:.3}) 0px 0px 0px 5px, rgba(0, 0, 0, {composer_occluded_drop_alpha:.3}) 0px 12px 28px -10px;
  --codex-switch-composer-occluded-card-shadow: rgba(255, 255, 255, {composer_occluded_highlight_alpha:.3}) 0px 1px 0px 0px inset, rgba(255, 255, 255, {composer_occluded_shadow_alpha:.3}) 0px 0px 0px 1px;
  --codex-switch-dialog-bg: rgba(24, 25, 30, {dialog_alpha:.3});
}}
html {{
  background: var(--codex-switch-base-bg) !important;
  background-color: var(--codex-switch-base-bg) !important;
}}
body.theme-standalone {{
  background: transparent !important;
  background-color: transparent !important;
  isolation: isolate;
}}
/* Keep outer wrapper shells transparent so leaf panels paint only a single veil. */
body[data-agy-theme] .agy-shell,
body[data-agy-theme] .agy-inset-shell,
body[data-agy-theme] .agy-sheet,
.agy-shell,
.agy-inset-shell,
.agy-sheet {{
  background: transparent !important;
  background-color: transparent !important;
}}
.agy-shell,
.agy-inset-shell,
.dark .agy-shell,
.dark .agy-inset-shell {{
  --shell-canvas: var(--sidebar) !important;
}}
#codex-switch-ag-theme-media {{
  position: fixed;
  inset: 0;
  z-index: -1;
  pointer-events: none;
  overflow: hidden;
  user-select: none;
  opacity: {media_opacity:.3};
}}
#codex-switch-ag-theme-media > img,
#codex-switch-ag-theme-media > video,
#codex-switch-ag-theme-media > canvas,
.settings-modal-container > .codex-switch-ag-settings-frame {{
  width: 100%;
  height: 100%;
  display: block;
  object-fit: {object_fit};
  object-position: {pos_x:.0}% {pos_y:.0}%;
  transform: scale({final_sx:.3}, {final_sy:.3});
  transform-origin: {pos_x:.0}% {pos_y:.0}%;
  filter: blur({blur_px}px);
}}
[data-testid="agent-input-box"] {{
  background: transparent !important;
  background-color: transparent !important;
}}
[data-testid="agent-input-box"] .surface-composer {{
  background-color: var(--codex-switch-composer-border) !important;
  box-shadow: var(--codex-switch-composer-shadow) !important;
  transition: background-color 140ms ease, box-shadow 140ms ease;
}}
[data-testid="agent-input-box"] .surface-composer-card {{
  background-color: var(--codex-switch-composer-bg) !important;
  box-shadow: var(--codex-switch-composer-card-shadow) !important;
  backdrop-filter: blur(12px);
  transition: background-color 140ms ease, box-shadow 140ms ease;
}}
:root[data-codex-switch-composer-occluded="true"] [data-testid="agent-input-box"] .surface-composer {{
  background-color: var(--codex-switch-composer-occluded-border) !important;
  box-shadow: var(--codex-switch-composer-occluded-shadow) !important;
}}
:root[data-codex-switch-composer-occluded="true"] [data-testid="agent-input-box"] .surface-composer-card {{
  background-color: var(--codex-switch-composer-occluded-bg) !important;
  box-shadow: var(--codex-switch-composer-occluded-card-shadow) !important;
}}
.agy-dialog,
[role="dialog"] {{
  background-color: var(--codex-switch-dialog-bg) !important;
  backdrop-filter: blur(16px);
}}
.settings-modal-container[data-codex-switch-snapshot] {{
  isolation: isolate;
  background-color: var(--codex-switch-base-bg) !important;
  backdrop-filter: none;
}}
.settings-modal-container > .codex-switch-ag-settings-frame {{
  position: absolute;
  inset: 0;
  z-index: -1;
  opacity: {media_opacity:.3};
  pointer-events: none;
}}
"#
    )
}

fn build_install_script(
    fingerprint: &str,
    css: &str,
    custom_css: Option<&str>,
    media: &ResolvedMedia,
    effects: &AntigravityThemeEffects,
    options: ThemeOptions,
) -> Result<String> {
    let media_config = match media {
        ResolvedMedia::None => json!({ "kind": "none" }),
        ResolvedMedia::ImageDataUri { data_uri, identity } => json!({
            "kind": "image",
            "src": data_uri,
            "identity": identity,
        }),
        ResolvedMedia::DirectVideo(spec) => json!({
            "kind": "video",
            "identity": spec.identity,
            "muted": effects.effective_muted(),
            "volume": effects.effective_volume_ratio(),
            "playbackRate": f64::from(effects.video_speed_tenths) / 10.0,
            "backgroundPlayback": options.background_playback,
        }),
        ResolvedMedia::LiveFrames(spec) => json!({
            "kind": "web-frames",
            "identity": spec.identity,
            "framing": effects.framing.json(),
            "wallpaperReveal": f64::from(effects.wallpaper_reveal) / 100.0,
            "backgroundPlayback": options.background_playback,
        }),
    };

    let fp_json = serde_json::to_string(fingerprint)?;
    let css_json = serde_json::to_string(css)?;
    let custom_css_json = serde_json::to_string(custom_css.unwrap_or_default())?;
    let settings_snapshot = if options.settings_theme && !matches!(media, ResolvedMedia::None) {
        include_str!("settings_snapshot.js")
    } else {
        ""
    };
    let snapshot_init = if settings_snapshot.is_empty() {
        "null"
    } else {
        "settingsSnapshot(host)"
    };
    let media_json = serde_json::to_string(&media_config)?;

    Ok(format!(
        r#"(() => {{
  const fp = {fp_json};
  const css = {css_json};
  const customCss = {custom_css_json};
  const media = {media_json};
  if (!document.head || !document.body) return false;

  let styleEl = document.getElementById('codex-switch-ag-theme-style');
  if (!styleEl) {{
    styleEl = document.createElement('style');
    styleEl.id = 'codex-switch-ag-theme-style';
    document.head.appendChild(styleEl);
  }}
  if (styleEl.textContent !== css) styleEl.textContent = css;

  let customEl = document.getElementById('codex-switch-ag-theme-custom-css');
  if (customCss) {{
    if (!customEl) {{
      customEl = document.createElement('style');
      customEl.id = 'codex-switch-ag-theme-custom-css';
      document.head.appendChild(customEl);
    }}
    if (customEl.textContent !== customCss) customEl.textContent = customCss;
  }} else if (customEl && customEl.parentNode) {{
    customEl.parentNode.removeChild(customEl);
  }}

  const revokeHolder = (holder) => {{
    if (holder && holder.url) {{
      try {{ URL.revokeObjectURL(holder.url); }} catch {{}}
    }}
  }};

  if (typeof window.__CODEX_SWITCH_AG_WEB_DISPOSE__ === 'function') {{
    try {{ window.__CODEX_SWITCH_AG_WEB_DISPOSE__(); }} catch {{}}
  }}
  if (typeof window.__CODEX_SWITCH_AG_VIDEO_DISPOSE__ === 'function') {{
    try {{ window.__CODEX_SWITCH_AG_VIDEO_DISPOSE__(); }} catch {{}}
  }}
  delete window.__CODEX_SWITCH_AG_WEB_FRAMES__;

  let host = document.getElementById('codex-switch-ag-theme-media');
  if (media.kind === 'none') {{
    if (host && host.parentNode) host.parentNode.removeChild(host);
    revokeHolder(window.__CODEX_SWITCH_AG_THEME_STATE__);
    delete window.__CODEX_SWITCH_AG_THEME_STATE__;
  }} else {{
    if (!host) {{
      host = document.createElement('div');
      host.id = 'codex-switch-ag-theme-media';
      host.setAttribute('aria-hidden', 'true');
      document.body.prepend(host);
    }}
    if (media.kind === 'image') {{
      revokeHolder(window.__CODEX_SWITCH_AG_THEME_STATE__);
      delete window.__CODEX_SWITCH_AG_THEME_STATE__;
      let imgEl = host.querySelector(':scope > img');
      if (!imgEl) {{
        host.textContent = '';
        imgEl = document.createElement('img');
        imgEl.alt = '';
        imgEl.decoding = 'async';
        host.appendChild(imgEl);
      }}
      if (imgEl.dataset.codexSwitchIdentity !== media.identity) {{
        imgEl.src = media.src;
        imgEl.dataset.codexSwitchIdentity = media.identity;
      }}
    }} else if (media.kind === 'video') {{
      const prevState = window.__CODEX_SWITCH_AG_THEME_STATE__;
      const staged = window.__CODEX_SWITCH_AG_VIDEO_STAGED__;
      let active = null;
      if (prevState && prevState.identity === media.identity && prevState.url) {{
        active = prevState;
        if (staged && staged.url && staged.url !== prevState.url) {{
          revokeHolder(staged);
          delete window.__CODEX_SWITCH_AG_VIDEO_STAGED__;
        }}
      }} else if (staged && staged.identity === media.identity && staged.url) {{
        revokeHolder(prevState);
        active = staged;
        window.__CODEX_SWITCH_AG_THEME_STATE__ = active;
        delete window.__CODEX_SWITCH_AG_VIDEO_STAGED__;
      }} else {{
        return false;
      }}
      active.backgroundPlayback = media.backgroundPlayback !== false;

      let videoEl = host.querySelector(':scope > video');
      const targetMuted = Boolean(media.muted);
      const targetVolume = Math.max(0, Math.min(1, Number(media.volume) || 0));
      const targetRate = Math.max(0.1, Math.min(3.0, Number(media.playbackRate) || 1.0));
      if (!videoEl) {{
        host.textContent = '';
        videoEl = document.createElement('video');
        videoEl.autoplay = true;
        videoEl.loop = true;
        videoEl.playsInline = true;
        videoEl.disablePictureInPicture = true;
        videoEl.defaultMuted = targetMuted;
        videoEl.muted = targetMuted;
        videoEl.volume = targetVolume;
        videoEl.playbackRate = targetRate;
        host.appendChild(videoEl);
      }}
      videoEl.defaultMuted = targetMuted;
      videoEl.muted = targetMuted;
      videoEl.volume = targetVolume;
      videoEl.playbackRate = targetRate;
      let switchedVideo = false;
      if (videoEl.dataset.codexSwitchIdentity !== media.identity || videoEl.src !== active.url) {{
        videoEl.src = active.url;
        videoEl.dataset.codexSwitchIdentity = media.identity;
        active.userPaused = false;
        switchedVideo = true;
      }}
      const syncVideoPlayback = () => {{
        const pageBackgrounded = Boolean(document.hidden ||
          (typeof document.hasFocus === 'function' && !document.hasFocus()));
        if (active.userPaused || (!active.backgroundPlayback && pageBackgrounded)) {{
          videoEl.pause();
        }} else if (videoEl.paused || switchedVideo) {{
          const p = videoEl.play();
          if (p && typeof p.catch === 'function') p.catch(() => {{}});
        }}
      }};
      active.syncPlayback = syncVideoPlayback;
      const onVideoActivity = () => syncVideoPlayback();
      document.addEventListener('visibilitychange', onVideoActivity);
      window.addEventListener('blur', onVideoActivity, true);
      window.addEventListener('focus', onVideoActivity, true);
      window.__CODEX_SWITCH_AG_VIDEO_DISPOSE__ = () => {{
        document.removeEventListener('visibilitychange', onVideoActivity);
        window.removeEventListener('blur', onVideoActivity, true);
        window.removeEventListener('focus', onVideoActivity, true);
        delete window.__CODEX_SWITCH_AG_VIDEO_DISPOSE__;
      }};
      syncVideoPlayback();
    }} else if (media.kind === 'web-frames') {{
      const prevState = window.__CODEX_SWITCH_AG_THEME_STATE__;
      const keepPaused = Boolean(
        prevState && prevState.kind === 'web-frames' && prevState.identity === media.identity && prevState.userPaused
      );
      if (prevState && prevState.url) revokeHolder(prevState);
      const active = {{
        kind: 'web-frames',
        identity: media.identity,
        userPaused: keepPaused,
        framing: media.framing || {{}},
        wallpaperReveal: Number(media.wallpaperReveal ?? 1),
        backgroundPlayback: media.backgroundPlayback !== false,
      }};
      window.__CODEX_SWITCH_AG_THEME_STATE__ = active;

      let canvas = host.querySelector(':scope > canvas');
      if (!canvas) {{
        host.textContent = '';
        canvas = document.createElement('canvas');
        host.appendChild(canvas);
      }}
      if (canvas.dataset.codexSwitchIdentity !== media.identity) {{
        delete canvas.dataset.frameReady;
        canvas.dataset.codexSwitchIdentity = media.identity;
        const ctx = canvas.getContext('2d');
        if (ctx && canvas.width > 0 && canvas.height > 0) ctx.clearRect(0, 0, canvas.width, canvas.height);
      }}

      const WEB_POINTER_EVENTS = ['pointermove', 'pointerdown', 'pointerup', 'pointerout', 'pointercancel'];
      const webInput = [];
      let webButtons = 0;
      let webHover = false;
      let webDecoding = false;
      const webClicks = new Map();
      const pageBackgrounded = () => Boolean(document.hidden ||
        (typeof document.hasFocus === 'function' && !document.hasFocus()));
      const playbackBlocked = () => Boolean(active.userPaused || (!active.backgroundPlayback && pageBackgrounded()));
      const queueWebPointer = (ev) => {{
        if (ev.type === 'move' && webInput.length && webInput[webInput.length - 1].type === 'move') webInput.pop();
        if (webInput.length >= 48) {{
          webInput.length = 0;
          webInput.push({{ type: 'reset' }});
          webButtons = 0;
          webClicks.clear();
          return;
        }}
        webInput.push(ev);
      }};
      const leaveWebWallpaper = () => {{
        if (webHover || webButtons) queueWebPointer({{ type: 'reset' }});
        webHover = false;
        webButtons = 0;
      }};
      const webPointerEvent = (event) => {{
        if (!event.isTrusted || event.pointerType !== 'mouse') return;
        if (event.type === 'pointercancel' || (event.type === 'pointerout' && !event.relatedTarget)) {{
          leaveWebWallpaper();
          return;
        }}
        if (event.type === 'pointerout') return;
        const width = document.documentElement.clientWidth;
        const height = document.documentElement.clientHeight;
        if (!canvas.isConnected || !canvas.width || !canvas.height || document.hidden || active.wallpaperReveal <= 0 || !width || !height) {{
          leaveWebWallpaper();
          return;
        }}
        const {{ mode = 'cover', zoom = 1, x = 0.5, y = 0.5, flipHorizontal = false }} = active.framing || {{}};
        const scale = (mode === 'contain' ? Math.min : Math.max)(width / canvas.width, height / canvas.height) * zoom;
        const w = mode === 'stretch' ? width * zoom : canvas.width * scale;
        const h = mode === 'stretch' ? height * zoom : canvas.height * scale;
        const px = (event.clientX - (width - w) * x) / w;
        const py = (event.clientY - (height - h) * y) / h;
        const inside = px >= 0 && px < 1 && py >= 0 && py < 1;
        const type = event.type === 'pointerdown' ? 'down' : event.type === 'pointerup' ? 'up' : 'move';
        const mask = [1, 4, 2][event.button] ?? 0;
        if (type !== 'move' && (!mask || (type === 'down' ? !inside : !(webButtons & mask)))) return;
        if (type === 'move' && !inside && !webButtons) {{ leaveWebWallpaper(); return; }}
        webHover = inside;
        let clicks = 0;
        if (type === 'down') {{
          const previous = webClicks.get(event.button);
          clicks = previous && event.timeStamp - previous.at < 500 &&
            Math.hypot(event.clientX - previous.x, event.clientY - previous.y) < 5 ? (previous.count % 3) + 1 : 1;
          webClicks.set(event.button, {{ at: event.timeStamp, x: event.clientX, y: event.clientY, count: clicks }});
          webButtons |= mask;
        }} else if (type === 'up') {{
          clicks = webClicks.get(event.button)?.count ?? 1;
          webButtons &= ~mask;
        }}
        queueWebPointer({{
          type,
          x: inside ? (flipHorizontal ? 1 - px : px) : -1,
          y: inside ? py : -1,
          button: type === 'move' ? 0 : event.button,
          buttons: webButtons,
          clicks,
        }});
      }};
      const onVisibility = () => {{ if (pageBackgrounded()) leaveWebWallpaper(); }};
      for (const type of WEB_POINTER_EVENTS) window.addEventListener(type, webPointerEvent, true);
      window.addEventListener('blur', leaveWebWallpaper, true);
      document.addEventListener('visibilitychange', onVisibility);
      window.__CODEX_SWITCH_AG_WEB_DISPOSE__ = () => {{
        for (const type of WEB_POINTER_EVENTS) window.removeEventListener(type, webPointerEvent, true);
        window.removeEventListener('blur', leaveWebWallpaper, true);
        document.removeEventListener('visibilitychange', onVisibility);
        delete window.__CODEX_SWITCH_AG_WEB_DISPOSE__;
      }};

      const drawWebFrame = (jpeg) => {{
        if (webDecoding || document.hidden || playbackBlocked() || typeof jpeg !== 'string' || jpeg.length > 8 * 1024 * 1024) return false;
        if (!canvas.isConnected) return false;
        webDecoding = true;
        const expectedId = media.identity;
        void (async () => {{
          let frame;
          try {{
            const bytes = typeof Uint8Array.fromBase64 === 'function' ? Uint8Array.fromBase64(jpeg) : (() => {{
              const raw = atob(jpeg);
              const decoded = new Uint8Array(raw.length);
              for (let i = 0; i < raw.length; i++) decoded[i] = raw.charCodeAt(i);
              return decoded;
            }})();
            frame = await createImageBitmap(new Blob([bytes], {{ type: 'image/jpeg' }}));
            if (window.__CODEX_SWITCH_AG_THEME_STATE__?.identity !== expectedId || !canvas.isConnected) return;
            if (canvas.width !== frame.width) canvas.width = frame.width;
            if (canvas.height !== frame.height) canvas.height = frame.height;
            canvas.getContext('2d').drawImage(frame, 0, 0);
            if (!canvas.dataset.frameReady) {{
              canvas.dataset.frameReady = 'true';
              canvas.dispatchEvent(new Event('codex-switch-first-frame'));
            }}
          }} catch {{
            // Ignore malformed frames; the capture loop sends newer frames.
          }} finally {{
            frame?.close();
            webDecoding = false;
          }}
        }})();
        return true;
      }};

      window.__CODEX_SWITCH_AG_WEB_FRAMES__ = {{
        exchange: (jpeg) => {{
          const accepted = jpeg !== null && drawWebFrame(jpeg);
          return {{ accepted, input: webInput.splice(0), paused: playbackBlocked() }};
        }},
        leave: leaveWebWallpaper,
      }};
    }}
  }}

  const readPlayback = () => {{
    const st = window.__CODEX_SWITCH_AG_THEME_STATE__;
    if (!st || !st.identity) return null;
    if (st.kind === 'web-frames') {{
      const canvas = document.querySelector('#codex-switch-ag-theme-media > canvas');
      if (!canvas) return null;
      return {{
        position: 0,
        duration: 0,
        seekable: false,
        paused: Boolean(st.userPaused),
        identity: String(st.identity),
      }};
    }}
    const videoEl = document.querySelector('#codex-switch-ag-theme-media > video');
    if (!videoEl) return null;
    const duration = Number(videoEl.duration);
    const position = Number(videoEl.currentTime);
    const seekable = Number.isFinite(duration) && duration > 0;
    return {{
      position: Number.isFinite(position) && position >= 0 ? position : 0,
      duration: seekable ? duration : 0,
      seekable,
      paused: Boolean(videoEl.paused),
      identity: String(st.identity),
    }};
  }};
  window.__CODEX_SWITCH_AG_PLAYBACK__ = {{
    read: readPlayback,
    setPaused: (paused) => {{
      const st = window.__CODEX_SWITCH_AG_THEME_STATE__;
      if (!st) return null;
      st.userPaused = Boolean(paused);
      if (st.kind === 'web-frames') {{
        if (paused) window.__CODEX_SWITCH_AG_WEB_FRAMES__?.leave?.();
        return readPlayback();
      }}
      if (typeof st.syncPlayback === 'function') {{
        st.syncPlayback();
        return readPlayback();
      }}
      const videoEl = document.querySelector('#codex-switch-ag-theme-media > video');
      if (!videoEl) return null;
      if (paused) {{
        videoEl.pause();
      }} else {{
        const p = videoEl.play();
        if (p && typeof p.catch === 'function') p.catch(() => {{}});
      }}
      return readPlayback();
    }},
    seek: (position) => {{
      const videoEl = document.querySelector('#codex-switch-ag-theme-media > video');
      const st = window.__CODEX_SWITCH_AG_THEME_STATE__;
      if (!videoEl || !st || st.kind === 'web-frames') return readPlayback();
      const duration = Number(videoEl.duration);
      if (!Number.isFinite(duration) || duration <= 0) return readPlayback();
      const target = Math.max(0, Math.min(duration, Number(position) || 0));
      try {{ videoEl.currentTime = target; }} catch {{}}
      return readPlayback();
    }},
  }};

  if (typeof window.__CODEX_SWITCH_AG_SCROLL_DISPOSE__ === 'function') {{
    try {{ window.__CODEX_SWITCH_AG_SCROLL_DISPOSE__(); }} catch {{}}
  }}
  {settings_snapshot}
  const snapshot = {snapshot_init};
  const updateComposerOccluded = () => {{
    const vp = document.querySelector('[data-testid="autoscroll-viewport"]');
    const occluded = Boolean(vp && (vp.scrollHeight - vp.scrollTop - vp.clientHeight) > 24);
    if (occluded) {{
      document.documentElement.dataset.codexSwitchComposerOccluded = 'true';
    }} else {{
      delete document.documentElement.dataset.codexSwitchComposerOccluded;
    }}
  }};
  let scrollRaf = 0;
  const scheduleOccluded = () => {{
    if (scrollRaf) return;
    scrollRaf = requestAnimationFrame(() => {{
      scrollRaf = 0;
      updateComposerOccluded();
    }});
  }};
  document.addEventListener('scroll', scheduleOccluded, true);
  window.addEventListener('resize', scheduleOccluded, {{ passive: true }});
  const scrollObserver = new MutationObserver(records => {{
    snapshot?.sync(records);
    scheduleOccluded();
  }});
  scrollObserver.observe(document.body, {{ childList: true, subtree: true }});
  updateComposerOccluded();
  window.__CODEX_SWITCH_AG_SCROLL_DISPOSE__ = () => {{
    snapshot?.dispose();
    if (scrollRaf) cancelAnimationFrame(scrollRaf);
    document.removeEventListener('scroll', scheduleOccluded, true);
    window.removeEventListener('resize', scheduleOccluded);
    try {{ scrollObserver.disconnect(); }} catch {{}}
    delete document.documentElement.dataset.codexSwitchComposerOccluded;
    delete window.__CODEX_SWITCH_AG_SCROLL_DISPOSE__;
  }};

  window.__CODEX_SWITCH_AG_THEME_CLEANUP__ = () => {{
    if (typeof window.__CODEX_SWITCH_AG_SCROLL_DISPOSE__ === 'function') {{
      try {{ window.__CODEX_SWITCH_AG_SCROLL_DISPOSE__(); }} catch {{}}
    }}
    if (typeof window.__CODEX_SWITCH_AG_WEB_DISPOSE__ === 'function') {{
      try {{ window.__CODEX_SWITCH_AG_WEB_DISPOSE__(); }} catch {{}}
    }}
    if (typeof window.__CODEX_SWITCH_AG_VIDEO_DISPOSE__ === 'function') {{
      try {{ window.__CODEX_SWITCH_AG_VIDEO_DISPOSE__(); }} catch {{}}
    }}
    for (const id of [
      'codex-switch-ag-theme-style',
      'codex-switch-ag-theme-custom-css',
      'codex-switch-ag-theme-media',
    ]) {{
      const node = document.getElementById(id);
      if (node && node.parentNode) node.parentNode.removeChild(node);
    }}
    revokeHolder(window.__CODEX_SWITCH_AG_THEME_STATE__);
    revokeHolder(window.__CODEX_SWITCH_AG_VIDEO_STAGED__);
    delete window.__CODEX_SWITCH_AG_THEME_STATE__;
    delete window.__CODEX_SWITCH_AG_VIDEO_STAGED__;
    delete window.__CODEX_SWITCH_AG_THEME_INSTALLED__;
    delete window.__CODEX_SWITCH_AG_THEME_FP__;
    delete window.__CODEX_SWITCH_AG_THEME_CLEANUP__;
    delete window.__CODEX_SWITCH_AG_PLAYBACK__;
    delete window.__CODEX_SWITCH_AG_WEB_FRAMES__;
  }};
  window.__CODEX_SWITCH_AG_THEME_INSTALLED__ = true;
  window.__CODEX_SWITCH_AG_THEME_FP__ = fp;
  return true;
}})()"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_roundtrips_and_clamps_out_of_range_values() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("antigravity-theme-state.json");
        let original = AntigravityThemeState {
            selected: Some(AntigravityThemeSource::Image {
                path: temp.path().join("bg.png"),
                name: "Sky".into(),
            }),
            effects: AntigravityThemeEffects {
                transparency: 150,
                wallpaper_reveal: 140,
                wallpaper_blur: 99,
                composer_transparency: 200,
                composer_occluded_transparency: 150,
                full_ui: true,
                video_muted: true,
                video_volume: 120,
                video_speed_tenths: 99,
                global_muted: true,
                global_volume: 130,
                framing: Framing {
                    mode: FramingMode::Contain,
                    flip_horizontal: true,
                    zoom: 9.0,
                    x: -1.0,
                    y: 4.0,
                },
            },
        };

        save_state(&path, &original).unwrap();
        let loaded = load_state(&path).unwrap();
        assert_eq!(loaded.selected, original.selected);
        assert_eq!(loaded.effects.transparency, 100);
        assert_eq!(loaded.effects.wallpaper_reveal, 100);
        assert_eq!(loaded.effects.wallpaper_blur, MAX_BLUR_PX);
        assert_eq!(loaded.effects.composer_transparency, 100);
        assert_eq!(loaded.effects.composer_occluded_transparency, 100);
        assert!(loaded.effects.full_ui);
        assert_eq!(loaded.effects.video_volume, 100);
        assert_eq!(loaded.effects.video_speed_tenths, 10);
        assert_eq!(loaded.effects.global_volume, 100);
        assert!(loaded.effects.effective_muted());
        assert_eq!(loaded.effects.framing.mode, FramingMode::Contain);
        assert!(loaded.effects.framing.flip_horizontal);
        assert!((loaded.effects.framing.zoom - 3.0).abs() < f32::EPSILON);
        assert!((loaded.effects.framing.x - 0.0).abs() < f32::EPSILON);
        assert!((loaded.effects.framing.y - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn image_payload_changes_fingerprint_when_effects_change() {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("wall.png");
        fs::write(&image, b"\x89PNG\r\n\x1a\nfake-png").unwrap();

        let mut state = AntigravityThemeState {
            selected: Some(AntigravityThemeSource::Image {
                path: image,
                name: "Wall".into(),
            }),
            effects: AntigravityThemeEffects::default(),
        };
        let p1 = prepare_payload(&state, None).unwrap().unwrap();
        assert!(p1.direct_video.is_none());
        assert!(p1.install_script.contains("data:image/png;base64,"));
        assert!(p1.install_script.contains("codex-switch-ag-theme-media"));
        assert!(p1.install_script.contains("--shell-canvas"));

        let off = prepare_payload_with_options(
            &state,
            None,
            ThemeOptions {
                settings_theme: false,
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_ne!(p1.fingerprint, off.fingerprint);
        assert!(p1.install_script.contains("settingsSnapshot(host)"));
        assert!(!off.install_script.contains("settingsSnapshot(host)"));
        assert!(off.install_script.contains("data:image/png;base64,"));
        state.effects.transparency = 85;
        let p2 = prepare_payload(&state, None).unwrap().unwrap();
        assert_ne!(p1.fingerprint, p2.fingerprint);

        state.effects.wallpaper_reveal = 60;
        let p2b = prepare_payload(&state, None).unwrap().unwrap();
        assert_ne!(p2.fingerprint, p2b.fingerprint);
        assert!(p2b.install_script.contains("opacity: 0.600;"));

        state.effects.wallpaper_blur = 8;
        let p3 = prepare_payload(&state, None).unwrap().unwrap();
        assert_ne!(p2b.fingerprint, p3.fingerprint);
        assert!(p3.install_script.contains("blur(8px)"));
    }

    #[test]
    fn theme_package_reads_image_and_optional_css_and_blocks_traversal() {
        let temp = tempfile::tempdir().unwrap();
        let pkg = temp.path().join("my-theme");
        fs::create_dir_all(&pkg).unwrap();
        fs::write(pkg.join("bg.jpg"), b"fake-jpeg").unwrap();
        fs::write(pkg.join("theme.css"), ".custom-marker { opacity: 0.9; }").unwrap();
        fs::write(
            pkg.join("theme.json"),
            r#"{"name": "My Theme", "image": "bg.jpg"}"#,
        )
        .unwrap();

        let mut state = AntigravityThemeState {
            selected: Some(AntigravityThemeSource::ThemePackage {
                dir: pkg.clone(),
                name: "My Theme".into(),
            }),
            effects: AntigravityThemeEffects::default(),
        };
        let wallpaper_only = prepare_payload(&state, None).unwrap().unwrap();
        assert!(
            wallpaper_only
                .install_script
                .contains("data:image/jpeg;base64,")
        );
        assert!(!wallpaper_only.install_script.contains(".custom-marker"));

        state.effects.full_ui = true;
        let payload = prepare_payload(&state, None).unwrap().unwrap();
        assert!(payload.install_script.contains("data:image/jpeg;base64,"));
        assert!(payload.install_script.contains(".custom-marker"));

        // Path traversal outside theme directory is rejected.
        fs::write(temp.path().join("outside.png"), b"outside").unwrap();
        fs::write(
            pkg.join("theme.json"),
            r#"{"name": "Bad", "image": "../outside.png"}"#,
        )
        .unwrap();
        assert!(prepare_payload(&state, None).is_err());
    }

    #[test]
    fn media_full_style_injects_saved_colors_and_css_when_enabled() {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("art.png");
        fs::write(&image, b"\x89PNG\r\n\x1a\nfake-png").unwrap();
        let lib_path = temp.path().join("media-library.json");
        let library = MediaLibrary::new(lib_path.clone());
        library
            .save_style(
                &image,
                &json!({"colors": {"accent": "#ff5500"}}),
                ".media-custom { border-radius: 12px; }",
            )
            .unwrap();

        let mut state = AntigravityThemeState {
            selected: Some(AntigravityThemeSource::Image {
                path: image,
                name: "Art".into(),
            }),
            effects: AntigravityThemeEffects::default(),
        };
        let off = prepare_payload(&state, Some(&lib_path)).unwrap().unwrap();
        assert!(!off.install_script.contains(".media-custom"));
        assert!(!off.install_script.contains("rgb(255, 85, 0)"));

        state.effects.full_ui = true;
        let on = prepare_payload(&state, Some(&lib_path)).unwrap().unwrap();
        assert!(on.install_script.contains(".media-custom"));
        assert!(on.install_script.contains("rgb(255, 85, 0)"));
        assert_ne!(off.fingerprint, on.fingerprint);
    }

    #[test]
    fn video_and_wallpaper_engine_video_produce_direct_video_spec() {
        let temp = tempfile::tempdir().unwrap();
        let mp4 = temp.path().join("clip.mp4");
        fs::write(&mp4, b"fake-mp4-stream").unwrap();

        let video_state = AntigravityThemeState {
            selected: Some(AntigravityThemeSource::Video {
                path: mp4.clone(),
                name: "Clip".into(),
            }),
            effects: AntigravityThemeEffects {
                global_muted: true,
                ..AntigravityThemeEffects::default()
            },
        };
        let p = prepare_payload(&video_state, None).unwrap().unwrap();
        let spec = p.direct_video.expect("video should use DirectVideoSpec");
        assert_eq!(spec.path, mp4);
        assert_eq!(spec.size, 15);
        assert!(p.install_script.contains("\"muted\":true"));
        assert!(p.install_script.contains("\"volume\":0.5"));
        assert!(p.install_script.contains("\"playbackRate\":1.0"));
        assert!(p.install_script.contains("\"backgroundPlayback\":true"));
        assert!(
            p.install_script
                .contains("__CODEX_SWITCH_AG_VIDEO_DISPOSE__")
        );
        let paused_in_background = prepare_payload_with_options(
            &video_state,
            None,
            ThemeOptions {
                background_playback: false,
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert!(
            paused_in_background
                .install_script
                .contains("\"backgroundPlayback\":false")
        );
        assert!(
            paused_in_background
                .install_script
                .contains("document.hasFocus()")
        );
        assert!(p.install_script.contains("__CODEX_SWITCH_AG_PLAYBACK__"));

        // Global volume multiplies with Antigravity target video volume.
        let mut scaled = video_state.clone();
        scaled.effects.video_volume = 80;
        scaled.effects.global_volume = 50;
        let scaled_payload = prepare_payload(&scaled, None).unwrap().unwrap();
        assert!(scaled_payload.install_script.contains("\"volume\":0.4"));
        assert_ne!(p.fingerprint, scaled_payload.fingerprint);

        // Wallpaper Engine video project
        let proj = temp.path().join("we-proj");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("scene.mp4"), b"we-video-data").unwrap();
        fs::write(
            proj.join("project.json"),
            r#"{"title": "WE Video", "type": "video", "file": "scene.mp4"}"#,
        )
        .unwrap();
        let we_state = AntigravityThemeState {
            selected: Some(AntigravityThemeSource::WallpaperEngineVideo {
                project_dir: proj,
                name: "WE Video".into(),
            }),
            effects: AntigravityThemeEffects::default(),
        };
        let we_payload = prepare_payload(&we_state, None).unwrap().unwrap();
        assert!(we_payload.direct_video.is_some());
        assert!(we_payload.live_wallpaper.is_none());
    }

    #[test]
    fn live_web_and_scene_projects_roundtrip_and_build_canvas_frame_runtime() {
        let temp = tempfile::tempdir().unwrap();
        let web_proj = temp.path().join("we-web");
        fs::create_dir_all(&web_proj).unwrap();
        fs::write(web_proj.join("index.html"), "<html></html>").unwrap();
        fs::write(
            web_proj.join("project.json"),
            r#"{"title":"Web Live","type":"web","file":"index.html"}"#,
        )
        .unwrap();

        let scene_proj = temp.path().join("we-scene");
        fs::create_dir_all(&scene_proj).unwrap();
        fs::write(scene_proj.join("scene.pkg"), b"PKGV0001").unwrap();
        fs::write(
            scene_proj.join("project.json"),
            r#"{"title":"Scene Live","type":"scene","file":"scene.json"}"#,
        )
        .unwrap();

        for (proj, name, kind) in [
            (&web_proj, "Web Live", LiveWallpaperKind::Web),
            (&scene_proj, "Scene Live", LiveWallpaperKind::Scene),
        ] {
            let state_path = temp.path().join("state.json");
            let state = AntigravityThemeState {
                selected: Some(AntigravityThemeSource::WallpaperEngineLive {
                    project_dir: proj.clone(),
                    name: name.into(),
                    kind,
                }),
                effects: AntigravityThemeEffects::default(),
            };
            save_state(&state_path, &state).unwrap();
            let loaded = load_state(&state_path).unwrap();
            assert_eq!(loaded.selected, state.selected);

            let bg_on = prepare_payload_with_options(&loaded, None, ThemeOptions::default())
                .unwrap()
                .unwrap();
            let bg_off = prepare_payload_with_options(
                &loaded,
                None,
                ThemeOptions {
                    background_playback: false,
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap();
            let spec = bg_on
                .live_wallpaper
                .expect("live wallpaper should produce LiveWallpaperSpec");
            assert_eq!(spec.kind, kind);
            assert!(bg_on.direct_video.is_none());
            assert!(
                bg_on
                    .install_script
                    .contains("#codex-switch-ag-theme-media > canvas")
            );
            assert!(
                bg_on
                    .install_script
                    .contains("__CODEX_SWITCH_AG_WEB_FRAMES__")
            );
            assert!(bg_on.install_script.contains("\"kind\":\"web-frames\""));
            assert!(bg_off.install_script.contains("document.hasFocus()"));
            assert_ne!(bg_on.fingerprint, bg_off.fingerprint);
        }
    }

    #[test]
    fn probe_and_restore_expressions_parse_expected_outcomes() {
        let probe_js = probe_theme_expression(Some("abc123"), Some("vid456"));
        assert!(probe_js.contains("__CODEX_SWITCH_AG_THEME_FP__"));
        assert!(probe_js.contains("vid456"));
        let parsed = ThemeProbeState::from_cdp_value(&json!({
            "installed": true,
            "matches": true,
            "hasVideoBlob": true,
            "hasCleanup": true,
        }));
        assert!(parsed.installed && parsed.matches_fingerprint && parsed.has_video_blob);

        assert!(restore_theme_expression().contains("__CODEX_SWITCH_AG_THEME_CLEANUP__"));
        assert_eq!(
            parse_theme_restore_outcome(&json!("restored")),
            ThemeRestoreOutcome::Restored
        );
        assert_eq!(
            parse_theme_restore_outcome(&json!("clean")),
            ThemeRestoreOutcome::AlreadyClean
        );
    }
}
