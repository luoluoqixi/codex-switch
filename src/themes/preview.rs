use super::payload;
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// A small asset key, refreshed during theme scans instead of reading files in render.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ThemePreview {
    path: PathBuf,
    modified: Option<SystemTime>,
    length: Option<u64>,
    embedded: bool,
    library: crate::media_library::MediaMode,
    video: bool,
    revision: u64,
}

impl ThemePreview {
    pub(crate) fn from_file(path: PathBuf) -> Self {
        let metadata = fs::metadata(&path).ok();
        Self {
            path,
            modified: metadata.as_ref().and_then(|m| m.modified().ok()),
            length: metadata.map(|m| m.len()),
            embedded: false,
            library: crate::media_library::MediaMode::Images,
            video: false,
            revision: crate::thumbnail_cache::revision(crate::media_library::MediaMode::Images),
        }
    }
    pub(crate) fn for_library(mut self, library: crate::media_library::MediaMode) -> Self {
        self.library = library;
        self.video = library == crate::media_library::MediaMode::Videos;
        self.revision = crate::thumbnail_cache::revision(library);
        self
    }
    pub(crate) fn library(&self) -> crate::media_library::MediaMode {
        self.library
    }
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
    pub(crate) fn is_video(&self) -> bool {
        self.video
    }
    pub(crate) fn thumbnail_bytes(&self) -> Result<Vec<u8>> {
        crate::thumbnail_cache::read(self)
    }
    pub(crate) fn refresh_revision(&mut self) {
        self.revision = crate::thumbnail_cache::revision(self.library);
    }
    pub(crate) fn cache_identity(&self) -> String {
        format!(
            "{:?}:{:?}:{:?}:{}:{}",
            self.path, self.modified, self.length, self.embedded, self.video
        )
    }
    pub(super) fn from_theme(dir: &Path, raw: &Value) -> Option<Self> {
        let reference = payload::image_reference(raw).filter(|image| !image.is_empty())?;
        let embedded = reference.starts_with("data:image/");
        let path = if embedded {
            dir.join("theme.json")
        } else {
            dir.join(reference.replace('\\', "/"))
        };
        // Keep missing files in the key too, so a later scan can retry once repaired.
        let metadata = fs::metadata(&path).ok();
        Some(Self {
            path,
            modified: metadata
                .as_ref()
                .and_then(|metadata| metadata.modified().ok()),
            length: metadata.map(|metadata| metadata.len()),
            embedded,
            library: crate::media_library::MediaMode::Themes,
            video: false,
            revision: crate::thumbnail_cache::revision(crate::media_library::MediaMode::Themes),
        })
    }

    pub(crate) fn read_bytes(&self) -> Result<Vec<u8>> {
        if !self.embedded {
            let file = fs::File::open(&self.path).context("Could not read theme preview")?;
            ensure!(file.metadata()?.is_file(), "Invalid preview file");
            ensure!(
                file.metadata()?.len() <= 64 * 1024 * 1024,
                "Preview exceeds 64 MiB"
            );
            let mut bytes = Vec::new();
            file.take(64 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= 64 * 1024 * 1024, "Preview exceeds 64 MiB");
            return Ok(bytes);
        }
        let raw = payload::read_theme(self.path.parent().context("Missing theme directory")?)?;
        let reference = payload::image_reference(&raw).context("Missing embedded theme image")?;
        let (header, data) = reference
            .split_once(',')
            .context("Invalid embedded theme image")?;
        ensure!(
            header.starts_with("data:image/") && header.ends_with(";base64"),
            "Unsupported embedded theme image encoding"
        );
        STANDARD
            .decode(data)
            .context("Invalid embedded theme image data")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs::File;

    #[test]
    fn local_preview_uses_the_same_image_aliases_and_paths_as_the_theme() {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("背景.png");
        fs::write(&image, b"image").unwrap();
        for raw in [
            json!({"image": "背景.png"}),
            json!({"backgroundImage": "背景.png"}),
            json!({"imagePath": "背景.png"}),
            json!({"backgroundPath": "背景.png"}),
            json!({"wallpaper": "背景.png"}),
            json!({"background": {"image": "背景.png"}}),
            json!({"image": image}),
        ] {
            let preview = ThemePreview::from_theme(temp.path(), &raw).unwrap();
            assert_eq!(preview.read_bytes().unwrap(), b"image");
        }
        assert!(ThemePreview::from_theme(temp.path(), &json!({})).is_none());
        fs::create_dir(temp.path().join("images")).unwrap();
        fs::write(temp.path().join("images/背景.png"), b"nested").unwrap();
        let preview =
            ThemePreview::from_theme(temp.path(), &json!({"image": "images\\背景.png"})).unwrap();
        assert_eq!(preview.read_bytes().unwrap(), b"nested");
    }

    #[test]
    fn replacing_or_repairing_a_background_changes_the_cache_key() {
        let temp = tempfile::tempdir().unwrap();
        let raw = json!({"image": "background.png"});
        let preview = || ThemePreview::from_theme(temp.path(), &raw).unwrap();
        let missing = preview();
        assert!(missing.read_bytes().is_err());
        let path = temp.path().join("background.png");
        fs::write(&path, b"first").unwrap();
        let first = preview();
        assert_ne!(missing, first);
        assert_eq!(first, preview());
        fs::write(&path, b"replacement").unwrap();
        assert_ne!(first, preview());
        let previous = preview();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified + std::time::Duration::from_secs(2))
            .unwrap();
        assert_ne!(previous, preview());
    }

    #[test]
    fn embedded_preview_tracks_json_changes_and_rejects_invalid_data() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("theme.json");
        let raw = json!({"image": "data:image/png;base64,aW1hZ2U="});
        fs::write(&path, format!("\u{feff}{raw}")).unwrap();
        let first = ThemePreview::from_theme(temp.path(), &raw).unwrap();
        assert_eq!(first.read_bytes().unwrap(), b"image");
        let invalid = json!({"image": "data:image/png;base64,invalid!"});
        fs::write(&path, invalid.to_string()).unwrap();
        let preview = ThemePreview::from_theme(temp.path(), &invalid).unwrap();
        assert_ne!(first, preview);
        assert!(preview.read_bytes().is_err());
    }
}
