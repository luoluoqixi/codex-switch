//! Read the existing theme package format and import theme archives.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs::{self, File},
    io,
    path::Path,
};

pub(crate) fn read_theme(dir: &Path) -> Result<Value> {
    let path = dir.join("theme.json");
    let source = fs::read_to_string(&path).with_context(
        || crate::tr!("payload.could_not_read_the_theme_configuration"; arg0 = path.display()),
    )?;
    serde_json::from_str(source.trim_start_matches('\u{feff}')).with_context(
        || crate::tr!("payload.could_not_parse_the_theme_json"; arg0 = path.display()),
    )
}

pub(crate) fn image_reference(theme: &Value) -> Option<&str> {
    [
        "image",
        "backgroundImage",
        "imagePath",
        "backgroundPath",
        "wallpaper",
    ]
    .into_iter()
    .find_map(|key| theme[key].as_str().filter(|s| !s.is_empty()))
    .or_else(|| theme["background"]["image"].as_str())
}

pub(crate) fn display_name(raw: &Value) -> Option<&str> {
    ["name", "displayName", "title"]
        .into_iter()
        .find_map(|key| raw[key].as_str().map(str::trim).filter(|s| !s.is_empty()))
}

pub(crate) fn folder_label(dir: &Path) -> String {
    dir.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.display().to_string())
}

pub(crate) fn extract_zip(path: &Path, root: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(
        File::open(path).context(crate::tr!("themes.could_not_open_the_zip_file"))?,
    )
    .context(crate::tr!("themes.could_not_extract_the_zip_file"))?;
    let mut names = Vec::with_capacity(archive.len());
    let mut first_directory = None;
    for ix in 0..archive.len() {
        let entry = archive
            .by_index(ix)
            .context(crate::tr!("themes.could_not_read_a_zip_entry"))?;
        let name = entry.name().replace('\\', "/");
        if first_directory.is_none()
            && let Some((directory, _)) = name.split_once('/')
            && !directory.is_empty()
            && !directory.starts_with('.')
        {
            first_directory = Some(format!("{directory}/"));
        }
        names.push(name);
    }
    let metadata = names
        .iter()
        .position(|name| name == "manifest.json")
        .map(|index| (String::new(), index, true))
        .or_else(|| {
            names
                .iter()
                .position(|name| name == "theme.json")
                .map(|index| (String::new(), index, false))
        })
        .or_else(|| {
            let prefix = first_directory?;
            let manifest = format!("{prefix}manifest.json");
            names
                .iter()
                .position(|name| name == &manifest)
                .map(|index| (prefix.clone(), index, true))
                .or_else(|| {
                    let theme = format!("{prefix}theme.json");
                    names
                        .iter()
                        .position(|name| name == &theme)
                        .map(|index| (prefix, index, false))
                })
        })
        .context(crate::tr!("themes.no_theme_metadata_was_found_in_the_zip"))?;
    let (prefix, metadata_index, is_manifest) = metadata;
    let metadata: Value = {
        let mut entry = archive.by_index(metadata_index)?;
        let mut bytes = Vec::new();
        io::Read::read_to_end(&mut entry, &mut bytes)
            .context(crate::tr!("themes.could_not_read_theme_metadata"))?;
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .context(crate::tr!("themes.theme_metadata_is_not_valid_json"))?
    };
    let name = if is_manifest {
        metadata["themeId"].as_str()
    } else {
        ["themeId", "id", "name", "displayName", "title"]
            .into_iter()
            .find_map(|key| metadata[key].as_str())
    }
    .map(str::trim)
    .filter(|name| !name.is_empty())
    .context(crate::tr!(
        "themes.theme_metadata_must_contain_a_nonempty_name_or_id"
    ))?;
    let folder = theme_folder_name(name)?;
    fs::create_dir_all(root).context(crate::tr!(
        "image_import.could_not_create_the_theme_directory"
    ))?;
    let root = fs::canonicalize(root)?;
    let target = root.join(folder);
    if target.exists() {
        ensure!(
            fs::canonicalize(&target)?.starts_with(&root),
            crate::tr!("themes.the_theme_folder_cannot_write_outside_the_theme_directory")
        );
    }
    fs::create_dir_all(&target).context(crate::tr!("themes.could_not_create_the_theme_folder"))?;
    let root = fs::canonicalize(target)?;
    for (ix, name) in names.iter().enumerate() {
        let Some(relative) = name.strip_prefix(&prefix) else {
            continue;
        };
        if relative.is_empty() {
            continue;
        }
        let mut entry = archive
            .by_index(ix)
            .context(crate::tr!("themes.could_not_read_a_zip_entry"))?;
        // These are ordinary extraction write boundaries, never theme validation.
        entry.enclosed_name().context(crate::tr!(
            "themes.a_zip_entry_cannot_write_outside_the_theme_directory"
        ))?;
        let relative = Path::new(relative);
        ensure!(
            relative.components().all(|part| matches!(
                part,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )),
            crate::tr!("themes.a_zip_entry_cannot_write_outside_its_theme_folder")
        );
        let destination = root.join(relative);
        let mut ancestor = destination.as_path();
        loop {
            if ancestor.exists() {
                ensure!(
                    fs::canonicalize(ancestor)?.starts_with(&root),
                    crate::tr!("themes.a_zip_entry_cannot_write_outside_the_theme_directory_2")
                );
            }
            if ancestor == root {
                break;
            }
            ancestor = ancestor
                .parent()
                .context(crate::tr!("themes.invalid_zip_entry_path"))?;
        }
        if entry.is_dir() {
            fs::create_dir_all(&destination)?;
        } else {
            fs::create_dir_all(
                destination
                    .parent()
                    .context(crate::tr!("themes.invalid_zip_entry_path"))?,
            )?;
            // Do not create archive-provided symlinks; extract their bytes like a file.
            let mut output = File::create(&destination)
                .context(crate::tr!("themes.could_not_write_an_extracted_file"))?;
            io::copy(&mut entry, &mut output)
                .context(crate::tr!("themes.zip_extraction_failed"))?;
        }
    }
    Ok(())
}

pub(crate) fn theme_folder_name(name: &str) -> Result<String> {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_end_matches(['.', ' ']);
    ensure!(
        !name.is_empty(),
        crate::tr!("themes.the_themeid_in_manifest_json_cannot_be_used_as")
    );
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            })
        });
    Ok(if reserved {
        format!("_{name}")
    } else {
        name.into()
    })
}
