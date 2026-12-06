use super::*;
use crate::media_library::LiveWallpaperKind;

fn selection_prefix(kind: LiveWallpaperKind) -> &'static str {
    match kind {
        LiveWallpaperKind::Web => "wallpaper-engine-live-web:",
        LiveWallpaperKind::Scene => "wallpaper-engine-live-scene:",
    }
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
    #[cfg(windows)]
    fn entry(self, project: &Path) -> Result<PathBuf> {
        match self {
            Self::Web => crate::media_library::wallpaper_web(project),
            Self::Scene => crate::media_library::wallpaper_scene(project),
        }
    }
}

#[cfg(windows)]
pub(super) const SCRIPT_PREFIX: &str = "// codex-switch-web-wallpaper:";

pub(super) fn is_payload(script: &str) -> bool {
    #[cfg(windows)]
    {
        script.starts_with(SCRIPT_PREFIX)
    }
    #[cfg(not(windows))]
    {
        let _ = script;
        false
    }
}

pub(super) fn is_selection(id: &str) -> bool {
    cfg!(windows)
        && live_wallpaper_selection(id).is_some_and(|(_, path)| Path::new(path).is_absolute())
}

pub(super) fn build(
    project: &Path,
    kind: LiveWallpaperKind,
    framing: crate::media_library::Framing,
    effects: Effects,
) -> Result<String> {
    #[cfg(windows)]
    {
        kind.entry(project)?;
        let id = format!("{}{}", selection_prefix(kind), project.display());
        let script = payload::build_source(
            project,
            json!({
                "id": id, "name": project.file_name().unwrap_or_default().to_string_lossy(),
                "appearance": "auto", "image": payload::transparent_art()?,
                "media": {"type": "web-frames"}, "wallpaperFraming": framing.json()
            }),
            Effects {
                full_ui: false,
                ..effects
            },
            None,
        )?;
        Ok(format!(
            "{SCRIPT_PREFIX}{}\n{script}",
            json!({"project": project, "scene": kind == LiveWallpaperKind::Scene,
                "muted": effects.video_muted, "volume": effects.video_volume})
        ))
    }
    #[cfg(not(windows))]
    {
        let _ = (project, kind, framing, effects);
        anyhow::bail!("Web and Scene wallpapers are only available on Windows")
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
        let script = build(&project, kind, framing, library.effects)?;
        let previous_framing = std::mem::replace(&mut library.web_framing, framing);
        let previous_id = library.selected.clone();
        let previous_image = library.image.take();
        let previous_video = library.video.take();
        match library.activate(
            format!("{}{}", selection_prefix(kind), project.display()),
            script,
        ) {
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
pub(super) use capture::{Audio, Capture, Renderer};
