use super::*;
use crate::media_library::Framing;

pub(super) struct ImageWallpaper {
    pub path: PathBuf,
    framing: Framing,
}
impl ImageWallpaper {
    pub(super) fn from_saved(saved: &Value) -> Option<Self> {
        let path = PathBuf::from(saved["image"]["path"].as_str()?);
        if !path.is_absolute() || saved["selected"].as_str()? != format!("image:{}", path.display())
        {
            return None;
        }
        Some(Self {
            path,
            framing: Framing::from_json(&saved["image"]["framing"]),
        })
    }
    pub(super) fn saved(&self) -> Value {
        json!({"path": self.path, "framing": self.framing.json()})
    }
}
impl Library {
    pub(super) fn build_package(&self, id: &str, effects: Effects) -> Result<String> {
        if let Some(document) = &self.unsaved_theme
            && document.id == id
        {
            document.build(effects)
        } else {
            payload::build_with_effects(Path::new(id), effects)
        }
    }

    pub(super) fn build_active(&self, id: &str, effects: Effects) -> Result<String> {
        if let Some(image) = &self.image {
            payload::build_image(&image.path, image.framing, effects)
        } else if let Some(video) = &self.video {
            video.build(effects)
        } else if let Some((kind, project)) = live_wallpaper_selection(id) {
            web_wallpaper::build(
                Path::new(project),
                kind,
                self.web_framing,
                effects,
                self.wallpaper_performance,
            )
        } else {
            self.build_package(id, effects)
        }
    }
}
impl ThemeService {
    pub(crate) fn apply_image(&self, path: PathBuf, framing: Framing) -> Result<String> {
        ensure!(
            crate::media_library::image_extension(&path),
            "Unsupported static image format"
        );
        let path = fs::canonicalize(path)?;
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("Could not update image state"))?;
        let saved = if !library.restored {
            library.load_saved()?
        } else {
            Value::Null
        };
        let script = payload::build_image(&path, framing, library.effects)?;
        let id = format!("image:{}", path.display());
        let previous_id = library
            .selected
            .clone()
            .or_else(|| saved["selected"].as_str().map(str::to_owned));
        let previous = library
            .image
            .take()
            .or_else(|| ImageWallpaper::from_saved(&saved));
        let previous_video = library
            .video
            .take()
            .or_else(|| super::video_wallpaper::VideoWallpaper::from_saved(&saved));
        library.image = Some(ImageWallpaper { path, framing });
        match library.activate(id, script) {
            Ok(status) => {
                library.restored = true;
                Ok(status.message())
            }
            Err(error) => {
                library.image = previous;
                library.video = previous_video;
                library.selected = previous_id;
                library.save()?;
                Err(error)
            }
        }
    }
}
