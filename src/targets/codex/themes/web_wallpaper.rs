use super::*;
use crate::media_library::LiveWallpaperKind;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use crate::media_library::live_wallpaper::{Audio, Capture, Renderer, preview};
pub(crate) use crate::media_library::live_wallpaper::{WEBVIEW2_DOWNLOAD, WebView2Initialization};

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
        crate::media_library::live_wallpaper::live_entry(kind, project)?;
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
