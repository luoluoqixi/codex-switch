//! Local theme editing and deletion. These operations never launch ChatGPT.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub(crate) struct ThemeDocument {
    pub id: String,
    pub json: String,
    pub css: Option<String>,
}

fn managed_theme(root: &Path, id: &str) -> Result<PathBuf> {
    let root = fs::canonicalize(root)?;
    let path = fs::canonicalize(id)?;
    ensure!(
        path.starts_with(&root),
        crate::tr!("theme_editor.outside_library")
    );
    ensure!(
        scan(&root)?
            .iter()
            .any(|entry| { fs::canonicalize(&entry.id).is_ok_and(|entry| entry == path) }),
        crate::tr!("themes.the_theme_directory_no_longer_exists_refresh_and_try")
    );
    for name in ["theme.json", "theme.css"] {
        let file = path.join(name);
        if fs::symlink_metadata(&file).is_ok() {
            ensure!(
                !fs::symlink_metadata(&file)?.file_type().is_symlink()
                    && fs::canonicalize(&file)?.starts_with(&path),
                crate::tr!("theme_editor.linked_file")
            );
        }
    }
    Ok(path)
}

fn optional_css(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path.join("theme.css")) {
        Ok(css) => Ok(Some(css)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

impl ThemeService {
    pub(crate) fn delete_media(
        &self,
        media: &crate::media_library::MediaLibrary,
        mode: crate::media_library::MediaMode,
        configured: &str,
        paths: &[PathBuf],
    ) -> Result<String> {
        let paths = media.deletion_paths(mode, configured, paths)?;
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_update_theme_state")))?;
        let active = library
            .image
            .as_ref()
            .map(|image| &image.path)
            .or_else(|| library.video.as_ref().map(|video| &video.path))
            .and_then(|path| fs::canonicalize(path).ok());
        if active.is_some_and(|active| paths.contains(&active)) {
            library.disable()?;
            library.save()?;
        }
        for path in &paths {
            fs::remove_file(path)
                .with_context(|| crate::tr!("media.delete_failed"; path = path.display()))?;
        }
        Ok(crate::tr!("media.deleted"; count = paths.len()))
    }

    pub(crate) fn theme_path(&self, directory: &str, id: &str) -> Result<PathBuf> {
        managed_theme(&self.directory(directory)?, id)
    }

    pub(crate) fn read_document(&self, directory: &str, id: &str) -> Result<ThemeDocument> {
        let _library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_read_theme_state")))?;
        let path = self.theme_path(directory, id)?;
        let json = fs::read_to_string(path.join("theme.json"))?;
        let raw: Value = serde_json::from_str(json.trim_start_matches('\u{feff}'))?;
        ensure!(raw.is_object(), crate::tr!("theme_editor.json_object"));
        Ok(ThemeDocument {
            id: id.into(),
            json,
            css: optional_css(&path)?,
        })
    }

    pub(crate) fn save_document(
        &self,
        directory: &str,
        original: &ThemeDocument,
        json: &str,
        css: &str,
    ) -> Result<(ThemeDocument, String)> {
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_update_theme_state")))?;
        let path = self.theme_path(directory, &original.id)?;
        ensure!(
            fs::read_to_string(path.join("theme.json"))? == original.json
                && optional_css(&path)? == original.css,
            crate::tr!("theme_editor.changed_on_disk")
        );
        let mut raw: Value = serde_json::from_str(json.trim_start_matches('\u{feff}'))
            .context(crate::tr!("theme_editor.invalid_json"))?;
        ensure!(raw.is_object(), crate::tr!("theme_editor.json_object"));
        ensure!(
            raw["name"]
                .as_str()
                .is_some_and(|name| !name.trim().is_empty()),
            crate::tr!("theme_editor.name_required")
        );
        payload::compile_css(css)?;
        let image = payload::image_reference(&raw)
            .context(crate::tr!("theme_editor.image_required"))?
            .to_owned();
        let mut changes = Vec::new();
        if !image.starts_with("data:image/") {
            let source = path.join(image.replace('\\', "/"));
            ensure!(source.is_file(), crate::tr!("theme_editor.image_missing"));
            let source_path = fs::canonicalize(&source)?;
            if let Ok(relative) = source_path.strip_prefix(&path) {
                // A file chosen from this package stays portable when the library moves.
                if Path::new(&image).is_absolute() {
                    raw["image"] = Value::String(relative.to_string_lossy().replace('\\', "/"));
                }
            } else {
                let extension = source
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                ensure!(
                    matches!(
                        extension.as_str(),
                        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "avif"
                    ),
                    crate::tr!("image_import.select_a_zip_or_a_png_jpg_jpeg_webp")
                );
                let bytes = fs::read(&source)?;
                let name = format!("background-{:x}.{extension}", Sha256::digest(&bytes));
                let destination = path.join(&name);
                if fs::symlink_metadata(&destination).is_ok() {
                    ensure!(
                        !fs::symlink_metadata(&destination)?.file_type().is_symlink(),
                        crate::tr!("theme_editor.linked_file")
                    );
                    ensure!(
                        fs::read(&destination)? == bytes,
                        crate::tr!("theme_editor.background_conflict")
                    );
                } else {
                    changes.push((destination, bytes));
                }
                raw["image"] = Value::String(name);
            }
        }
        let document = ThemeDocument {
            id: original.id.clone(),
            json: serde_json::to_string_pretty(&raw)?,
            css: (original.css.is_some() || !css.is_empty()).then(|| css.to_owned()),
        };
        changes.push((path.join("theme.json"), document.json.as_bytes().to_vec()));
        if document.css.is_some() {
            changes.push((path.join("theme.css"), css.as_bytes().to_vec()));
        }
        crate::store::replace_all(changes, |_| Ok(()))?;
        // A renderer failure must not imply that the successfully saved files were lost.
        if library.selected.as_deref() == Some(original.id.as_str()) {
            let result = payload::build_with_effects(&path, library.effects)
                .and_then(|script| library.activate(original.id.clone(), script));
            if let Err(error) = result {
                let message =
                    crate::tr!("theme_editor.saved_apply_failed"; error = format!("{error:#}"));
                library.report(message.clone());
                return Ok((document, message));
            }
        }
        Ok((document, crate::tr!("theme_editor.saved").into()))
    }

    pub(crate) fn delete_themes(&self, directory: &str, ids: &[String]) -> Result<String> {
        ensure!(!ids.is_empty(), crate::tr!("theme_panel.select_first"));
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_update_theme_state")))?;
        let root = fs::canonicalize(self.directory(directory)?)?;
        let mut paths = Vec::new();
        for id in ids {
            let path = managed_theme(&root, id)?;
            ensure!(path != root, crate::tr!("theme_editor.cannot_delete_root"));
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        // Do not silently delete another nested theme that was not selected.
        for entry in scan(&root)? {
            let path = fs::canonicalize(&entry.id)?;
            ensure!(
                !paths
                    .iter()
                    .any(|parent| path != *parent && path.starts_with(parent))
                    || paths.contains(&path),
                crate::tr!("theme_editor.nested_themes")
            );
        }
        if library.selected.as_ref().is_some_and(|id| {
            fs::canonicalize(id)
                .is_ok_and(|path| paths.iter().any(|parent| path.starts_with(parent)))
        }) {
            library.disable()?;
            library.save()?;
        }
        let top: Vec<_> = paths
            .iter()
            .filter(|path| {
                !paths
                    .iter()
                    .any(|parent| *path != parent && path.starts_with(parent))
            })
            .collect();
        // Validate every path before starting the irreversible part.
        for path in top {
            fs::remove_dir_all(path)
                .with_context(|| crate::tr!("theme_editor.delete_failed"; path = path.display()))?;
        }
        Ok(crate::tr!("theme_editor.deleted"; count = paths.len()))
    }
}
