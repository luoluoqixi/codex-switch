use super::*;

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
        && id
            .strip_prefix(WEB_SELECTION_PREFIX)
            .is_some_and(|p| Path::new(p).is_absolute())
}

pub(super) fn build(
    project: &Path,
    framing: crate::media_library::Framing,
    effects: Effects,
) -> Result<String> {
    #[cfg(windows)]
    {
        crate::media_library::wallpaper_web(project)?;
        let id = format!("{WEB_SELECTION_PREFIX}{}", project.display());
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
            json!({"project": project, "muted": effects.video_muted, "volume": effects.video_volume})
        ))
    }
    #[cfg(not(windows))]
    {
        let _ = (project, framing, effects);
        anyhow::bail!("Web wallpapers are only available on Windows")
    }
}

impl ThemeService {
    pub(crate) fn apply_web(
        &self,
        project: PathBuf,
        framing: crate::media_library::Framing,
    ) -> Result<String> {
        let project = fs::canonicalize(project)?;
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("Could not update Web wallpaper state"))?;
        if !library.restored {
            let saved = library.load_saved()?;
            library.selected = saved["selected"].as_str().map(str::to_owned);
            library.image = image_wallpaper::ImageWallpaper::from_saved(&saved);
            library.video = video_wallpaper::VideoWallpaper::from_saved(&saved);
        }
        let script = build(&project, framing, library.effects)?;
        let previous_framing = std::mem::replace(&mut library.web_framing, framing);
        let previous_id = library.selected.clone();
        let previous_image = library.image.take();
        let previous_video = library.video.take();
        match library.activate(
            format!("{WEB_SELECTION_PREFIX}{}", project.display()),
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
pub(super) use capture::{Audio, Capture};
