//! Copy dropped media into the default library without overwriting existing files.
use super::*;

pub(crate) fn import_files(mode: MediaMode, configured: &str, paths: &[PathBuf]) -> Result<String> {
    ensure!(matches!(mode, MediaMode::Images | MediaMode::Videos));
    ensure!(!paths.is_empty(), crate::tr!("media.import_unsupported"));
    let root = default_directory(mode, configured)?;
    fs::create_dir_all(&root).context(crate::tr!("media.import_directory_failed"))?;
    let mut seen = BTreeSet::new();
    let mut imported = 0;
    let mut skipped = 0;
    let mut failures = Vec::new();
    for path in paths {
        if !seen.insert(path_key(path)) {
            skipped += 1;
            continue;
        }
        match copy_file(mode, path, &root) {
            Ok(true) => imported += 1,
            Ok(false) => skipped += 1,
            Err(error) => failures.push(format!("{}: {error:#}", path.display())),
        }
    }
    let summary = crate::tr!("media.import_result"; imported = imported, skipped = skipped);
    ensure!(
        failures.is_empty(),
        "{}",
        crate::tr!("media.import_failed"; summary = summary, count = failures.len(), detail = failures.iter().take(10).cloned().collect::<Vec<_>>().join("\n"))
    );
    Ok(summary)
}

fn copy_file(mode: MediaMode, source: &Path, root: &Path) -> Result<bool> {
    ensure!(
        fs::symlink_metadata(source)?.is_file()
            && match mode {
                MediaMode::Images => image_extension(source),
                MediaMode::Videos => video_extension(source),
                _ => false,
            },
        crate::tr!("media.import_unsupported")
    );
    let name = source
        .file_name()
        .context(crate::tr!("media.import_unsupported"))?;
    let mut destination = root.join(name);
    if Path::new(&path_key(source)).starts_with(Path::new(&path_key(root))) {
        return Ok(false);
    }
    // A temporary file on the destination volume avoids exposing partial videos.
    let mut staged = tempfile::Builder::new()
        .prefix(".import-")
        .suffix(".tmp")
        .tempfile_in(root)?;
    let mut input = fs::File::open(source)?;
    std::io::copy(&mut input, staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    for number in 1..=10000 {
        match staged.persist_noclobber(&destination) {
            Ok(_) => return Ok(true),
            Err(error) => {
                let exists = error.error.kind() == std::io::ErrorKind::AlreadyExists;
                staged = error.file;
                if !exists {
                    return Err(error.error.into());
                }
                if same_contents(staged.path(), &destination)? {
                    return Ok(false);
                }
            }
        }
        let mut name = source.file_stem().unwrap_or_default().to_os_string();
        name.push(format!(" ({number})"));
        if let Some(extension) = source.extension() {
            name.push(".");
            name.push(extension);
        }
        destination = root.join(name);
    }
    anyhow::bail!(crate::tr!("media.import_name_exhausted"))
}

fn same_contents(left: &Path, right: &Path) -> Result<bool> {
    // Do not follow existing symlinks or treat a directory as an imported file.
    let metadata = fs::symlink_metadata(right)?;
    if !metadata.is_file() || fs::metadata(left)?.len() != metadata.len() {
        return Ok(false);
    }
    let mut left = std::io::BufReader::new(fs::File::open(left)?);
    let mut right = std::io::BufReader::new(fs::File::open(right)?);
    let mut a = [0; 65536];
    let mut b = [0; 65536];
    loop {
        let length = left.read(&mut a)?;
        right.read_exact(&mut b[..length])?;
        if a[..length] != b[..length] {
            return Ok(false);
        }
        if length == 0 {
            return Ok(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_without_overwriting_and_skips_repeated_sources_and_contents() {
        let source = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        let path = source.path().join("风景.PNG");
        fs::write(&path, b"new image").unwrap();
        fs::write(library.path().join("风景.PNG"), b"old image").unwrap();
        let configured = library.path().to_str().unwrap();
        import_files(MediaMode::Images, configured, &[path.clone(), path.clone()]).unwrap();
        assert_eq!(
            fs::read(library.path().join("风景.PNG")).unwrap(),
            b"old image"
        );
        assert_eq!(
            fs::read(library.path().join("风景 (1).PNG")).unwrap(),
            b"new image"
        );
        import_files(MediaMode::Images, configured, std::slice::from_ref(&path)).unwrap();
        import_files(
            MediaMode::Images,
            configured,
            &[library.path().join("风景 (1).PNG")],
        )
        .unwrap();
        assert_eq!(fs::read_dir(library.path()).unwrap().count(), 2);
        assert_eq!(fs::read(path).unwrap(), b"new image");
    }

    #[test]
    fn partial_failure_keeps_valid_videos_and_cleans_staging_files() {
        let source = tempfile::tempdir().unwrap();
        let library = tempfile::tempdir().unwrap();
        let video = source.path().join("clip.MP4");
        let image = source.path().join("image.png");
        fs::write(&video, b"video").unwrap();
        fs::write(&image, b"image").unwrap();
        assert!(
            import_files(
                MediaMode::Videos,
                library.path().to_str().unwrap(),
                &[
                    image,
                    source.path().to_owned(),
                    source.path().join("missing.mp4"),
                    video
                ]
            )
            .is_err()
        );
        assert_eq!(fs::read(library.path().join("clip.MP4")).unwrap(), b"video");
        assert_eq!(fs::read_dir(library.path()).unwrap().count(), 1);
    }

    #[test]
    fn files_already_in_a_library_subfolder_are_not_duplicated() {
        let library = tempfile::tempdir().unwrap();
        let nested = library.path().join("nested");
        fs::create_dir(&nested).unwrap();
        let image = nested.join("photo.jpg");
        fs::write(&image, b"image").unwrap();
        import_files(
            MediaMode::Images,
            library.path().to_str().unwrap(),
            &[image],
        )
        .unwrap();
        assert!(!library.path().join("photo.jpg").exists());
    }
}
