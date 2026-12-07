//! Local theme editing and deletion. These operations never launch ChatGPT.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub(crate) struct ThemeDocument {
    pub id: String,
    pub json: String,
    pub css: Option<String>,
}

/// Starting documents for a media item that has no stored style yet: the
/// palette keys the renderer understands and a short sheet using its variables.
/// Every other setting is adjusted on the Basic tab or through "Adjust framing".
pub(crate) const DEFAULT_MEDIA_JSON: &str = r##"{
  "colors": {
    "background": "#da98c2",
    "panel": "#e8d6ec",
    "panelAlt": "#e9d8e9",
    "accent": "#3b44c4",
    "accentAlt": "#40479b",
    "secondary": "#8d3069",
    "highlight": "#383e87",
    "text": "#353361",
    "muted": "#696869",
    "line": "#d3d3d3"
  }
}"##;

pub(crate) const DEFAULT_MEDIA_CSS: &str = r#"[data-ds-part="sidebar"] {
  background-color: var(--ds-theme-color-panel);
  border-radius: var(--ds-theme-surface-radius);
  backdrop-filter: blur(var(--ds-theme-surface-blur));
}

[data-ds-part="composer"]:focus-visible {
  border-color: var(--ds-theme-color-accent);
}"#;

/// Resolve a media selection to the preferences key it shares with framing.
/// Theme folders are absolute paths and never match these prefixes.
pub(crate) fn media_style_key(id: &str) -> Option<PathBuf> {
    let path = id
        .strip_prefix("image:")
        .or_else(|| id.strip_prefix("video:"))
        .map(PathBuf::from)
        .or_else(|| super::live_wallpaper_selection(id).map(|(_, project)| PathBuf::from(project)))
        .or_else(|| {
            id.strip_prefix("wallpaper-engine:")
                .and_then(|project| crate::media_library::wallpaper_video(Path::new(project)).ok())
        })?;
    path.is_absolute().then_some(path)
}

impl ThemeDocument {
    /// Media has no theme folder: its document is a stored style instead.
    pub(crate) fn is_media(&self) -> bool {
        media_style_key(&self.id).is_some()
    }
    pub(super) fn build(&self, effects: Effects) -> Result<String> {
        payload::build_edited(
            Path::new(&self.id),
            serde_json::from_str(self.json.trim_start_matches('\u{feff}'))?,
            effects,
            self.css.as_deref().unwrap_or_default(),
        )
    }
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

/// Persist a media style outside the media folder and refresh an active item.
fn save_media_document(
    library: &mut Library,
    key: PathBuf,
    original: &ThemeDocument,
    json: &str,
    css: &str,
) -> Result<(Option<ThemeDocument>, String)> {
    let stored = library.media.style(&key)?;
    let current_json = stored
        .as_ref()
        .map(|style| serde_json::to_string_pretty(&style.json))
        .transpose()?
        .unwrap_or_else(|| DEFAULT_MEDIA_JSON.to_owned());
    ensure!(
        current_json == original.json
            && stored
                .as_ref()
                .and_then(|style| style.css.clone())
                .or_else(|| Some(DEFAULT_MEDIA_CSS.to_owned()))
                == original.css,
        crate::tr!("theme_editor.changed_on_disk")
    );
    let mut raw: Value = serde_json::from_str(json.trim_start_matches('\u{feff}'))
        .context(crate::tr!("theme_editor.invalid_json"))?;
    ensure!(raw.is_object(), crate::tr!("theme_editor.json_object"));
    // The loader derives these from the media file; never store stale copies.
    if let Some(object) = raw.as_object_mut() {
        for key in ["id", "image", "name", "wallpaperFraming"] {
            object.remove(key);
        }
    }
    payload::compile_css(css)?;
    library.media.save_style(&key, &raw, css)?;
    let css = css.trim().to_owned();
    let document = ThemeDocument {
        id: original.id.clone(),
        json: serde_json::to_string_pretty(&raw)?,
        css: (!css.is_empty()).then_some(css),
    };
    let active = library
        .media_style_key(library.selected.as_deref())
        .is_some_and(|active| {
            crate::media_library::framing_key(&active) == crate::media_library::framing_key(&key)
        });
    if active && let Some(id) = library.selected.clone() {
        library.unsaved_theme = None;
        let result = library
            .build_active(&id, library.effects)
            .and_then(|script| library.activate(id, script));
        if let Err(error) = result {
            let message =
                crate::tr!("theme_editor.saved_apply_failed"; error = format!("{error:#}"));
            library.report(message.clone());
            return Ok((Some(document), message));
        }
    }
    Ok((Some(document), crate::tr!("theme_editor.saved").into()))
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
        // A deleted file never returns under the same path, so its stored
        // framing and style would only be stale preferences.
        if let Err(error) = media.forget_styles(&paths) {
            crate::log_warn!("could not forget the deleted media styles: {error:#}");
        }
        Ok(crate::tr!("media.deleted"; count = paths.len()))
    }

    pub(crate) fn theme_path(&self, directory: &str, id: &str) -> Result<PathBuf> {
        let root = self.directory(directory)?;
        let path = fs::canonicalize(id)?;
        for legacy in compatibility_roots("Themes", &root) {
            if in_compatibility_root(&path, std::slice::from_ref(&legacy)) {
                return managed_theme(&legacy, id);
            }
        }
        managed_theme(&root, id)
    }

    pub(crate) fn read_document(&self, directory: &str, id: &str) -> Result<ThemeDocument> {
        let library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_read_theme_state")))?;
        if let Some(key) = media_style_key(id) {
            let style = library.media.style(&key)?;
            return Ok(ThemeDocument {
                id: id.into(),
                json: style
                    .as_ref()
                    .map(|style| serde_json::to_string_pretty(&style.json))
                    .transpose()?
                    .unwrap_or_else(|| DEFAULT_MEDIA_JSON.to_owned()),
                css: style
                    .and_then(|style| style.css)
                    .or_else(|| Some(DEFAULT_MEDIA_CSS.to_owned())),
            });
        }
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
    ) -> Result<(Option<ThemeDocument>, String)> {
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_update_theme_state")))?;
        if let Some(key) = media_style_key(&original.id) {
            return save_media_document(&mut library, key, original, json, css);
        }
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
        let temporary = ThemeDocument {
            id: original.id.clone(),
            json: serde_json::to_string_pretty(&raw)?,
            css: Some(css.to_owned()),
        };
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
        let root = self.directory(directory)?;
        let read_only = in_compatibility_root(&path, &compatibility_roots("Themes", &root));
        let write = if read_only {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                crate::tr!("theme_editor.read_only_library"),
            )
            .into())
        } else {
            crate::store::replace_all(changes, |_| Ok(()))
        };
        if let Err(error) = write {
            let permission_denied = error.chain().any(|cause| {
                cause.downcast_ref::<io::Error>().is_some_and(|error| {
                    matches!(
                        error.kind(),
                        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
                    )
                })
            });
            if permission_denied && library.selected.as_deref() == Some(original.id.as_str()) {
                let script = temporary.build(library.effects)?;
                let status = library.activate(original.id.clone(), script)?;
                library.unsaved_theme = Some(temporary);
                return Ok((
                    None,
                    crate::tr!("theme_editor.temporary_apply"; status = status.message()),
                ));
            }
            return Err(error);
        }
        // A renderer failure must not imply that the successfully saved files were lost.
        if library.selected.as_deref() == Some(original.id.as_str()) {
            library.unsaved_theme = None;
            let result = payload::build_with_effects(&path, library.effects)
                .and_then(|script| library.activate(original.id.clone(), script));
            if let Err(error) = result {
                let message =
                    crate::tr!("theme_editor.saved_apply_failed"; error = format!("{error:#}"));
                library.report(message.clone());
                return Ok((Some(document), message));
            }
        }
        Ok((Some(document), crate::tr!("theme_editor.saved").into()))
    }

    /// Return a media item to the built-in palette and sheet, forgetting the
    /// stored style. An active item is reapplied with the defaults.
    pub(crate) fn reset_media_style(&self, id: &str) -> Result<ThemeDocument> {
        let key = media_style_key(id).context("Not a media selection")?;
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_update_theme_state")))?;
        library.media.forget_styles(std::slice::from_ref(&key))?;
        let active = library
            .media_style_key(library.selected.as_deref())
            .is_some_and(|active| {
                crate::media_library::framing_key(&active)
                    == crate::media_library::framing_key(&key)
            });
        if active && let Some(id) = library.selected.clone() {
            library.unsaved_theme = None;
            let result = library
                .build_active(&id, library.effects)
                .and_then(|script| library.activate(id, script));
            if let Err(error) = result {
                library.report(format!("{error:#}"));
            }
        }
        Ok(ThemeDocument {
            id: id.into(),
            json: DEFAULT_MEDIA_JSON.to_owned(),
            css: Some(DEFAULT_MEDIA_CSS.to_owned()),
        })
    }

    pub(crate) fn delete_themes(&self, directory: &str, ids: &[String]) -> Result<String> {
        ensure!(!ids.is_empty(), crate::tr!("theme_panel.select_first"));
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_update_theme_state")))?;
        let root = fs::canonicalize(self.directory(directory)?)?;
        let legacy = compatibility_roots("Themes", &root);
        let mut paths = Vec::new();
        for id in ids {
            let path = managed_theme(&root, id)?;
            ensure!(path != root, crate::tr!("theme_editor.cannot_delete_root"));
            ensure!(
                !legacy.iter().any(|legacy| fs::canonicalize(legacy)
                    .is_ok_and(|legacy| path.starts_with(&legacy) || legacy.starts_with(&path))),
                crate::tr!("theme_editor.read_only_library")
            );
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
