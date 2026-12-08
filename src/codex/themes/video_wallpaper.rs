use super::*;
use crate::media_library::Framing;

pub(super) struct VideoWallpaper {
    pub path: PathBuf,
    project: Option<PathBuf>,
    pub(super) framing: Framing,
}
impl VideoWallpaper {
    pub(super) fn from_saved(saved: &Value) -> Option<Self> {
        let path = PathBuf::from(saved["video"]["path"].as_str()?);
        let project = match saved["video"].get("project").filter(|v| !v.is_null()) {
            Some(value) => Some(PathBuf::from(value.as_str()?)),
            None => None,
        };
        if !path.is_absolute() || project.as_ref().is_some_and(|p| !p.is_absolute()) {
            return None;
        }
        let video = Self {
            path,
            project,
            framing: Framing::from_json(&saved["video"]["framing"]),
        };
        (saved["selected"].as_str()? == video.id()).then_some(video)
    }
    fn id(&self) -> String {
        self.project.as_ref().map_or_else(
            || format!("video:{}", self.path.display()),
            |project| format!("wallpaper-engine:{}", project.display()),
        )
    }
    pub(super) fn saved(&self) -> Value {
        json!({"path": self.path, "project": self.project, "framing": self.framing.json()})
    }
    pub(super) fn build(
        &self,
        effects: Effects,
        style: Option<&crate::media_library::MediaStyle>,
    ) -> Result<String> {
        if let Some(project) = &self.project {
            ensure!(
                crate::media_library::wallpaper_video(project)? == self.path,
                "Wallpaper Engine project video has changed; select the project again"
            );
        }
        ensure!(
            crate::media_library::video_extension(&self.path),
            "Unsupported video format"
        );
        payload::build_video(&self.path, &self.id(), self.framing, effects, style)
    }
}
impl ThemeService {
    #[cfg(test)]
    pub(crate) fn apply_video(&self, path: PathBuf, framing: Framing) -> Result<String> {
        self.apply_video_source(path, framing, None)
    }

    #[cfg(test)]
    pub(crate) fn apply_video_source(
        &self,
        path: PathBuf,
        framing: Framing,
        project: Option<PathBuf>,
    ) -> Result<String> {
        self.apply_video_controlled(path, framing, project, None)
    }

    pub(crate) fn apply_video_controlled(
        &self,
        path: PathBuf,
        framing: Framing,
        project: Option<PathBuf>,
        control: Option<VideoApply>,
    ) -> Result<String> {
        if let Some(control) = &control {
            control.check()?;
        }
        ensure!(
            crate::media_library::video_extension(&path),
            "Unsupported video format"
        );
        let path = fs::canonicalize(path)?;
        let project = project.map(fs::canonicalize).transpose()?;
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("Could not update video state"))?;
        let saved = if !library.restored {
            library.load_saved()?
        } else {
            Value::Null
        };
        let video = VideoWallpaper {
            path,
            project,
            framing,
        };
        let style = library.media.style(&video.path)?;
        let script = video.build(library.effects, style.as_ref())?;
        let id = video.id();
        let previous_id = library
            .selected
            .clone()
            .or_else(|| saved["selected"].as_str().map(str::to_owned));
        let previous_image = library
            .image
            .take()
            .or_else(|| image_wallpaper::ImageWallpaper::from_saved(&saved));
        let previous_video = library
            .video
            .replace(video)
            .or_else(|| VideoWallpaper::from_saved(&saved));
        match library.activate_controlled(id, script, control) {
            Ok(status) => {
                library.restored = true;
                Ok(status.message())
            }
            Err(error) => {
                library.image = previous_image;
                library.video = previous_video;
                library.selected = previous_id;
                library.save()?;
                Err(error)
            }
        }
    }
}
