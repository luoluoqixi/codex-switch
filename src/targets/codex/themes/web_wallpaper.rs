use super::*;
use crate::media_library::LiveWallpaperKind;

pub(crate) const WEBVIEW2_DOWNLOAD: &str =
    "https://developer.microsoft.com/microsoft-edge/webview2/#download";

#[cfg(any(windows, target_os = "macos"))]
pub(crate) const WALLPAPER_THIRD_PARTY_NOTICES: &str = concat!(
    "WebWallGL 3.1.1 - MIT\n",
    include_str!("../../../../assets/webwallgl/LICENSE"),
    "\n\nMediabunny 1.56.0 - MPL-2.0\n",
    "Source Code Form: https://github.com/Vanilagy/mediabunny/tree/533c857a313b15f98af24ad916eeda27204c38ce\n\n",
    include_str!("../../../../assets/webwallgl/LICENSE-Mediabunny.txt"),
    "\n\nwe-scene - MIT\n",
    include_str!("../../../../assets/webwallgl/LICENSE-we-scene.txt"),
);

#[derive(Debug)]
pub(crate) struct WebView2Initialization;

impl std::fmt::Display for WebView2Initialization {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(crate::tr!("media.webview2_initialization_failed"))
    }
}

impl std::error::Error for WebView2Initialization {}

fn selection_prefix(kind: LiveWallpaperKind) -> &'static str {
    match kind {
        LiveWallpaperKind::Web => "wallpaper-engine-live-web:",
        LiveWallpaperKind::Scene => "wallpaper-engine-live-scene:",
    }
}

/// The selection id of a web or scene project.
pub(crate) fn live_selection_id(project: &Path, kind: LiveWallpaperKind) -> String {
    format!("{}{}", selection_prefix(kind), project.display())
}

pub(crate) fn live_wallpaper_selection(id: &str) -> Option<(LiveWallpaperKind, &str)> {
    [LiveWallpaperKind::Web, LiveWallpaperKind::Scene]
        .into_iter()
        .find_map(|kind| {
            id.strip_prefix(selection_prefix(kind))
                .map(|path| (kind, path))
        })
}

impl LiveWallpaperKind {
    #[cfg(any(windows, target_os = "macos"))]
    fn entry(self, project: &Path) -> Result<PathBuf> {
        match self {
            Self::Web => crate::media_library::wallpaper_web(project),
            Self::Scene => crate::media_library::wallpaper_scene(project),
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) const SCRIPT_PREFIX: &str = "// codex-switch-web-wallpaper:";

pub(super) fn is_payload(script: &str) -> bool {
    #[cfg(any(windows, target_os = "macos"))]
    {
        script.starts_with(SCRIPT_PREFIX)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = script;
        false
    }
}

pub(super) fn is_selection(id: &str) -> bool {
    cfg!(any(windows, target_os = "macos"))
        && live_wallpaper_selection(id).is_some_and(|(_, path)| Path::new(path).is_absolute())
}

pub(super) fn build(
    project: &Path,
    kind: LiveWallpaperKind,
    framing: crate::media_library::Framing,
    effects: Effects,
    performance: WallpaperPerformance,
    style: Option<&crate::media_library::MediaStyle>,
) -> Result<String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        kind.entry(project)?;
        let id = live_selection_id(project, kind);
        let script = payload::build_media_source(
            project,
            payload::merge_style(
                &json!({
                    "id": id, "name": project.file_name().unwrap_or_default().to_string_lossy(),
                    "appearance": "auto", "image": payload::transparent_art()?,
                    "media": {"type": "web-frames"}, "wallpaperFraming": framing.json()
                }),
                style,
            ),
            payload::styled_effects(effects, style),
            None,
            style.and_then(|style| style.css.as_deref()),
        )?;
        Ok(format!(
            "{SCRIPT_PREFIX}{}\n{script}",
            json!({"project": project, "scene": kind == LiveWallpaperKind::Scene,
                "muted": effects.global_muted || effects.video_muted, "volume": effects.effective_volume_percent(),
                "quality": performance.quality.code(), "overrides": performance.overrides_json()})
        ))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (project, kind, framing, effects, performance, style);
        anyhow::bail!("Web and Scene wallpapers require Windows or macOS")
    }
}

impl ThemeService {
    pub(crate) fn apply_live_wallpaper(
        &self,
        project: PathBuf,
        kind: LiveWallpaperKind,
        framing: crate::media_library::Framing,
    ) -> Result<String> {
        let project = fs::canonicalize(project)?;
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("Could not update live wallpaper state"))?;
        if !library.restored {
            let saved = library.load_saved()?;
            library.selected = saved["selected"].as_str().map(str::to_owned);
            library.image = image_wallpaper::ImageWallpaper::from_saved(&saved);
            library.video = video_wallpaper::VideoWallpaper::from_saved(&saved);
        }
        let style = library.media.style(&project)?;
        let script = build(
            &project,
            kind,
            framing,
            library.effects,
            library.wallpaper_performance,
            style.as_ref(),
        )?;
        let previous_framing = std::mem::replace(&mut library.web_framing, framing);
        let previous_id = library.selected.clone();
        let previous_image = library.image.take();
        let previous_video = library.video.take();
        match library.activate(live_selection_id(&project, kind), script) {
            Ok(status) => {
                library.restored = true;
                Ok(status.message())
            }
            Err(error) => {
                library.selected = previous_id;
                library.web_framing = previous_framing;
                library.image = previous_image;
                library.video = previous_video;
                library.save()?;
                Err(error)
            }
        }
    }
}

#[cfg(windows)]
mod capture;
#[cfg(windows)]
pub(super) use capture::{Capture, Renderer};
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(super) use macos::{Capture, Renderer};
#[cfg(any(windows, target_os = "macos"))]
pub(crate) mod preview;

#[cfg(any(windows, target_os = "macos"))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Audio {
    pub muted: bool,
    pub volume: u8,
}

#[cfg(any(windows, target_os = "macos"))]
impl Default for Audio {
    fn default() -> Self {
        Self {
            muted: true,
            volume: 100,
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn stage_player() -> Result<tempfile::TempDir> {
    let directory = tempfile::Builder::new()
        .prefix("codex-switch-player-")
        .tempdir()?;
    for (name, contents) in [
        (
            "index.html",
            include_bytes!("web_wallpaper/capture/webwallgl.html").as_slice(),
        ),
        (
            "player.js",
            include_bytes!("web_wallpaper/capture/webwallgl.mjs").as_slice(),
        ),
        (
            "webwallgl.js",
            include_bytes!("../../../../assets/webwallgl/webwallgl.global.min.js").as_slice(),
        ),
        (
            "THIRD-PARTY-NOTICES.txt",
            WALLPAPER_THIRD_PARTY_NOTICES.as_bytes(),
        ),
    ] {
        fs::write(directory.path().join(name), contents)?;
    }
    Ok(directory)
}
