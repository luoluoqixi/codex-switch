use super::*;
use crate::media_library::Framing;

pub(super) struct ImageWallpaper {
    pub path: PathBuf,
    pub(super) framing: Framing,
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
            editor::build_document(document, effects)
        } else {
            payload::build_with_effects(Path::new(id), effects)
        }
    }

    pub(super) fn build_active(&self, id: &str, effects: Effects) -> Result<String> {
        if let Some(image) = &self.image {
            let style = self.media_style(Some(id))?;
            payload::build_image(&image.path, image.framing, effects, style.as_ref())
        } else if let Some(video) = &self.video {
            let style = self.media_style(Some(id))?;
            video.build(effects, style.as_ref())
        } else if let Some((kind, project)) = live_wallpaper_selection(id) {
            let style = self.media_style(Some(id))?;
            web_wallpaper::build(
                Path::new(project),
                kind,
                self.web_framing,
                effects,
                self.wallpaper_performance,
                style.as_ref(),
            )
        } else {
            self.build_package(id, effects)
        }
    }

    /// Media preferences are keyed exactly like "Adjust picture", so a style
    /// expires with its framing when the file moves or is renamed.
    /// `id` is the selection being built. Restoring a live wallpaper calls
    /// this before `selected` is set, so the id must come from the caller.
    pub(super) fn media_style_key(&self, id: Option<&str>) -> Option<PathBuf> {
        if let Some(image) = &self.image {
            return Some(image.path.clone());
        }
        if let Some(video) = &self.video {
            return Some(video.path.clone());
        }
        id.and_then(live_wallpaper_selection)
            .map(|(_, project)| PathBuf::from(project))
    }
    pub(super) fn media_style(
        &self,
        id: Option<&str>,
    ) -> Result<Option<crate::media_library::MediaStyle>> {
        self.media_style_key(id)
            .map(|key| self.media.style(&key))
            .transpose()
            .map(Option::flatten)
    }
    /// The switch shown for the current selection: shared for themes, stored
    /// per item for media.
    pub(super) fn full_ui(&self) -> Result<bool> {
        Ok(
            if self.media_style_key(self.selected.as_deref()).is_some() {
                self.media_style(self.selected.as_deref())?
                    .is_some_and(|style| style.full_ui)
            } else {
                self.effects.full_ui
            },
        )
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
        let style = library.media.style(&path)?;
        let script = payload::build_image(&path, framing, library.effects, style.as_ref())?;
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
