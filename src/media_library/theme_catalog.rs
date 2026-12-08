//! Discover theme packages independently of the application applying them.
use super::{
    ThemePreview,
    library_order::{LibraryOrder, timestamp},
    paths::{compatibility_roots, resource_directory},
    theme_package::{display_name, folder_label, read_theme},
};
use anyhow::{Context, Result};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ThemeEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub modified: u128,
    pub created: u128,
    pub preview: Option<ThemePreview>,
}

pub(crate) fn directory(configured: &str) -> Result<PathBuf> {
    resource_directory("Themes", configured)
}

pub(crate) fn scan(root: &Path) -> Result<Vec<ThemeEntry>> {
    let mut themes = scan_root(root)?;
    let mut seen: HashSet<_> = themes
        .iter()
        .filter_map(|theme| fs::canonicalize(&theme.id).ok())
        .collect();
    for legacy in compatibility_roots("Themes", root) {
        // Unreadable optional sources must not prevent loading the primary library.
        if let Ok(entries) = scan_root(&legacy) {
            themes.extend(
                entries.into_iter().filter(|entry| {
                    fs::canonicalize(&entry.id).is_ok_and(|path| seen.insert(path))
                }),
            );
        }
    }
    Ok(themes)
}

pub(crate) fn scan_root(root: &Path) -> Result<Vec<ThemeEntry>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut pending = vec![root.to_path_buf()];
    let mut seen = HashSet::new();
    let mut themes = Vec::new();
    while let Some(path) = pending.pop() {
        let canonical = fs::canonicalize(&path)
            .context(crate::tr!("themes.could_not_read_the_theme_directory"))?;
        if !seen.insert(canonical) {
            continue;
        }
        if path.join("theme.json").is_file() {
            let raw = read_theme(&path).ok();
            themes.push(ThemeEntry {
                id: std::path::absolute(&path)?.to_string_lossy().into_owned(),
                name: raw
                    .as_ref()
                    .and_then(display_name)
                    .map(str::to_owned)
                    .unwrap_or_else(|| folder_label(&path)),
                version: raw
                    .as_ref()
                    .and_then(|raw| raw["version"].as_str().map(str::to_owned))
                    .unwrap_or_default(),
                modified: timestamp(
                    fs::metadata(path.join("theme.json")).and_then(|metadata| metadata.modified()),
                ),
                created: timestamp(fs::metadata(&path).and_then(|metadata| metadata.created())),
                preview: raw
                    .as_ref()
                    .and_then(|raw| ThemePreview::from_theme(&path, raw)),
            });
        }
        for entry in
            fs::read_dir(&path).context(crate::tr!("themes.could_not_list_the_theme_directory"))?
        {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    let mut counts = BTreeMap::<String, usize>::new();
    for entry in &themes {
        *counts.entry(entry.name.clone()).or_default() += 1;
    }
    for entry in &mut themes {
        if counts[&entry.name] > 1 {
            let relative = Path::new(&entry.id)
                .strip_prefix(root)
                .unwrap_or(Path::new(&entry.id));
            entry.name = format!("{} · {}", entry.name, relative.display());
        }
    }
    sort_entries(LibraryOrder::NameAsc, &mut themes);
    Ok(themes)
}

pub(crate) fn sort_entries(order: LibraryOrder, themes: &mut [ThemeEntry]) {
    order.sort(themes, |entry| {
        (&entry.name, &entry.id, entry.modified, entry.created)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_sort_is_stable_by_identity_and_uses_modification_time() {
        let mut themes = vec![
            ThemeEntry {
                id: "b".into(),
                name: "Same".into(),
                version: String::new(),
                modified: 20,
                created: 5,
                preview: None,
            },
            ThemeEntry {
                id: "a".into(),
                name: "same".into(),
                version: String::new(),
                modified: 10,
                created: 15,
                preview: None,
            },
        ];
        sort_entries(LibraryOrder::NameAsc, &mut themes);
        assert_eq!(themes[0].id, "a");
        sort_entries(LibraryOrder::ModifiedDesc, &mut themes);
        assert_eq!(themes[0].id, "b");
        sort_entries(LibraryOrder::ModifiedAsc, &mut themes);
        assert_eq!(themes[0].id, "a");
    }
}
