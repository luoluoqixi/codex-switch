//! Shared disk cache for bounded, static library previews. All callers run off the UI thread.
use crate::media_library::{MediaMode, ThemePreview};
use anyhow::{Context, Result, ensure};
use image::ImageDecoder as _;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

static LOCKS: [Mutex<()>; 4] = [const { Mutex::new(()) }; 4];
static REVISIONS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub(crate) fn directory() -> Result<PathBuf> {
    #[cfg(target_os = "windows")]
    let root =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is unavailable")?)
            .join("codex-switch/Cache");
    #[cfg(target_os = "macos")]
    let root = PathBuf::from(std::env::var_os("HOME").context("HOME is unavailable")?)
        .join("Library/Caches/codex-switch");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .context("Cache directory is unavailable")?
        .join("codex-switch");
    Ok(root.join("thumbnails"))
}
fn namespace(mode: MediaMode) -> &'static str {
    match mode {
        MediaMode::All => unreachable!("thumbnails belong to source libraries"),
        MediaMode::Themes => "themes",
        MediaMode::Images => "images",
        MediaMode::Videos => "videos",
        MediaMode::WallpaperEngine => "wallpaper-engine",
    }
}
pub(crate) fn revision(mode: MediaMode) -> u64 {
    REVISIONS[mode as usize].load(Ordering::Acquire)
}

pub(crate) fn clear_all() -> Result<()> {
    let result = clear_all_at(&directory()?);
    // Even partial deletion must invalidate in-memory preview keys.
    for revision in &REVISIONS {
        revision.fetch_add(1, Ordering::AcqRel);
    }
    result
}

fn clear_all_at(root: &Path) -> Result<()> {
    let _guards = LOCKS
        .iter()
        .map(|lock| {
            lock.lock()
                .map_err(|_| anyhow::anyhow!("Thumbnail cache is busy"))
        })
        .collect::<Result<Vec<_>>>()?;
    if !cache_directory(root)? {
        return Ok(());
    }
    let mut failure = None;
    for mode in MediaMode::ALL {
        let dir = root.join(namespace(mode));
        let result = cache_directory(&dir).and_then(|exists| {
            if exists {
                fs::remove_dir_all(&dir)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

pub(crate) fn usage() -> Result<u64> {
    let _guards = LOCKS
        .iter()
        .map(|lock| {
            lock.lock()
                .map_err(|_| anyhow::anyhow!("Thumbnail cache is busy"))
        })
        .collect::<Result<Vec<_>>>()?;
    usage_at(&directory()?)
}

fn linked(metadata: &fs::Metadata) -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt as _;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(target_os = "windows"))]
    {
        metadata.file_type().is_symlink()
    }
}

fn cache_directory(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                !linked(&metadata) && metadata.is_dir(),
                "Invalid thumbnail cache directory: {}",
                path.display()
            );
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn usage_at(root: &Path) -> Result<u64> {
    if !cache_directory(root)? {
        return Ok(0);
    }
    let mut pending = vec![root.to_owned()];
    let mut size = 0_u64;
    while let Some(path) = pending.pop() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let metadata = fs::symlink_metadata(entry.path())?;
            if linked(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if metadata.is_file() {
                size = size
                    .checked_add(metadata.len())
                    .context("Thumbnail cache size overflow")?;
            }
        }
    }
    Ok(size)
}

pub(crate) fn read(preview: &ThemePreview) -> Result<Vec<u8>> {
    let _guard = LOCKS[preview.library() as usize]
        .lock()
        .map_err(|_| anyhow::anyhow!("Thumbnail cache is busy"))?;
    cached(&directory()?, preview)
}

fn cached(root: &Path, preview: &ThemePreview) -> Result<Vec<u8>> {
    ensure!(
        preview.library() != MediaMode::WallpaperEngine,
        "Wallpaper Engine uses original previews"
    );
    // Keys include path, metadata, embedded/video source kind, and a format version.
    let key = format!(
        "{:x}",
        Sha256::digest(format!("v1:{}", preview.cache_identity()).as_bytes())
    );
    let dir = root.join(namespace(preview.library()));
    let path = dir.join(format!("{key}.png"));
    if let Ok(bytes) = read_cached(&path) {
        return Ok(bytes);
    }
    let mut picture = if preview.is_video() {
        video_frame(preview.path())?
    } else {
        let bytes = preview.read_bytes()?;
        let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(32768);
        limits.max_image_height = Some(32768);
        limits.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader.into_decoder()?;
        let orientation = decoder.orientation()?;
        let mut image = image::DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        image
    };
    picture = picture.thumbnail(480, 320);
    let mut bytes = Cursor::new(Vec::new());
    picture.write_to(&mut bytes, image::ImageFormat::Png)?;
    let bytes = bytes.into_inner();
    fs::create_dir_all(&dir)?;
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(&bytes)?;
    file.flush()?;
    file.persist(&path).map_err(|e| e.error)?;
    Ok(bytes)
}

fn read_cached(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read as _;
    let file = fs::File::open(path)?;
    ensure!(
        file.metadata()?.len() <= 2 * 1024 * 1024,
        "Invalid cached thumbnail size"
    );
    let mut bytes = Vec::new();
    file.take(2 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 2 * 1024 * 1024,
        "Invalid cached thumbnail size"
    );
    let (width, height) = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()?
        .into_dimensions()?;
    ensure!(
        width > 0 && height > 0 && width <= 480 && height <= 320,
        "Invalid cached thumbnail dimensions"
    );
    image::load_from_memory(&bytes)?;
    Ok(bytes)
}

pub(crate) fn rebuild(mode: MediaMode, previews: &[ThemePreview]) -> Result<(usize, usize)> {
    let result = rebuild_at(&directory()?, mode, previews);
    if result.is_ok() {
        REVISIONS[mode as usize].fetch_add(1, Ordering::AcqRel);
    }
    result
}
fn rebuild_at(root: &Path, mode: MediaMode, previews: &[ThemePreview]) -> Result<(usize, usize)> {
    let _guard = LOCKS[mode as usize]
        .lock()
        .map_err(|_| anyhow::anyhow!("Thumbnail cache is busy"))?;
    let dir = root.join(namespace(mode));
    // Only the fixed namespace below our cache root is removed; originals and
    // other libraries are never deletion targets.
    match fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let mut generated = 0;
    let mut failed = 0;
    for preview in previews
        .iter()
        .filter(|p| mode != MediaMode::WallpaperEngine && p.library() == mode)
    {
        if cached(root, preview).is_ok() {
            generated += 1;
        } else {
            failed += 1;
        }
    }
    Ok((generated, failed))
}

#[cfg(target_os = "windows")]
fn video_frame(path: &Path) -> Result<image::DynamicImage> {
    let path = path.to_owned();
    std::thread::Builder::new()
        .name("video-thumbnail".into())
        .spawn(move || video_frame_windows(&path))?
        .join()
        .map_err(|_| anyhow::anyhow!("Video thumbnail worker stopped"))?
}

#[cfg(target_os = "windows")]
fn video_frame_windows(path: &Path) -> Result<image::DynamicImage> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::{Foundation::SIZE, Graphics::Gdi::*, System::Com::*, UI::Shell::*},
        core::PCWSTR,
    };
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    struct Bitmap(HBITMAP);
    impl Drop for Bitmap {
        fn drop(&mut self) {
            unsafe {
                let _ = DeleteObject(self.0.into());
            }
        }
    }
    struct Dc(HDC);
    impl Drop for Dc {
        fn drop(&mut self) {
            unsafe {
                let _ = ReleaseDC(None, self.0);
            }
        }
    }
    // Each extraction owns its COM apartment on a dedicated background thread.
    // THUMBNAILONLY deliberately rejects generic file icons.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _com = Com;
        // Shell thumbnail handlers do not consistently accept extended-length
        // canonical paths. Keep UNC semantics when removing the Win32 prefix.
        let shell_path = path.to_string_lossy();
        let shell_path = if let Some(unc) = shell_path.strip_prefix(r"\\?\UNC\") {
            PathBuf::from(format!(r"\\{unc}"))
        } else {
            PathBuf::from(shell_path.strip_prefix(r"\\?\").unwrap_or(&shell_path))
        };
        let wide: Vec<u16> = shell_path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>)?;
        let bitmap = Bitmap(factory.GetImage(
            SIZE { cx: 480, cy: 320 },
            SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
        )?);
        let mut object = BITMAP::default();
        ensure!(
            GetObjectW(
                bitmap.0.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut object as *mut BITMAP).cast())
            ) != 0,
            "Could not read video thumbnail"
        );
        let width = object.bmWidth.unsigned_abs();
        let height = object.bmHeight.unsigned_abs();
        ensure!(
            width > 0 && height > 0 && width <= 8192 && height <= 8192,
            "Invalid video thumbnail size"
        );
        let dc = Dc(GetDC(None));
        ensure!(!dc.0.is_invalid(), "Could not create thumbnail context");
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bytes = vec![0; (width * height * 4) as usize];
        ensure!(
            GetDIBits(
                dc.0,
                bitmap.0,
                0,
                height,
                Some(bytes.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS
            ) == height as i32,
            "Could not copy video thumbnail"
        );
        for pixel in bytes.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        Ok(image::DynamicImage::ImageRgba8(
            image::RgbaImage::from_raw(width, height, bytes).context("Invalid thumbnail pixels")?,
        ))
    }
}

#[cfg(target_os = "macos")]
fn video_frame(path: &Path) -> Result<image::DynamicImage> {
    let temp = tempfile::tempdir()?;
    let output = std::process::Command::new("/usr/bin/qlmanage")
        .args(["-t", "-s", "480", "-o"])
        .arg(temp.path())
        .arg(path)
        .output()?;
    ensure!(output.status.success(), "Could not extract video thumbnail");
    let name = format!(
        "{}.png",
        path.file_name()
            .context("Missing video filename")?
            .to_string_lossy()
    );
    Ok(image::open(temp.path().join(name))?)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn video_frame(_: &Path) -> Result<image::DynamicImage> {
    anyhow::bail!("Video thumbnails are unavailable on this platform")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_all_libraries_keeps_originals_and_can_regenerate() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("cache");
        assert_eq!(usage_at(&root).unwrap(), 0);
        clear_all_at(&root).unwrap();
        let original = temp.path().join("original.png");
        image::RgbImage::new(20, 10).save(&original).unwrap();
        let preview = ThemePreview::from_file(original.clone());
        let first = cached(&root, &preview).unwrap();
        for mode in [
            MediaMode::Themes,
            MediaMode::Videos,
            MediaMode::WallpaperEngine,
        ] {
            fs::create_dir_all(root.join(namespace(mode))).unwrap();
            fs::write(root.join(namespace(mode)).join("old.png"), b"old").unwrap();
        }
        assert_eq!(usage_at(&root).unwrap(), first.len() as u64 + 9);
        clear_all_at(&root).unwrap();
        assert_eq!(usage_at(&root).unwrap(), 0);
        for mode in MediaMode::ALL {
            assert!(!root.join(namespace(mode)).exists());
        }
        assert!(original.is_file());
        assert_eq!(cached(&root, &preview).unwrap(), first);
        clear_all_at(&root).unwrap();
        clear_all_at(&root).unwrap();
    }

    #[test]
    fn usage_counts_nested_files_but_clear_is_scoped_to_known_namespaces() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("images/nested")).unwrap();
        fs::write(root.join("images/nested/thumb.png"), b"thumbnail").unwrap();
        fs::write(root.join("unrelated.txt"), b"keep").unwrap();
        assert_eq!(usage_at(root).unwrap(), 13);
        clear_all_at(root).unwrap();
        assert_eq!(fs::read(root.join("unrelated.txt")).unwrap(), b"keep");
        assert_eq!(usage_at(root).unwrap(), 4);
    }

    #[test]
    fn workshop_previews_do_not_generate_disk_cache() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("cache");
        let original = temp.path().join("preview.png");
        image::RgbImage::new(20, 10).save(&original).unwrap();
        let mode = MediaMode::WallpaperEngine;
        let preview = ThemePreview::from_file(original.clone()).for_library(mode);
        assert!(cached(&root, &preview).is_err());
        assert_eq!(rebuild_at(&root, mode, &[preview]).unwrap(), (0, 0));
        assert!(!root.exists());
        assert!(original.is_file());
    }
    #[test]
    fn cache_is_small_persistent_and_rebuild_is_isolated() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.png");
        image::RgbImage::from_pixel(1920, 1080, image::Rgb([10, 20, 30]))
            .save(&source)
            .unwrap();
        let preview = ThemePreview::from_file(source.clone());
        let root = temp.path().join("cache");
        let bytes = cached(&root, &preview).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (480, 270));
        fs::create_dir_all(root.join("videos")).unwrap();
        fs::write(root.join("videos/keep"), b"keep").unwrap();
        fs::write(root.join("images/old"), b"stale").unwrap();
        assert_eq!(
            rebuild_at(&root, MediaMode::Images, std::slice::from_ref(&preview)).unwrap(),
            (1, 0)
        );
        assert!(!root.join("images/old").exists());
        assert!(root.join("videos/keep").exists());
        let cache_file = fs::read_dir(root.join("images"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::write(&cache_file, b"damaged cache").unwrap();
        assert_eq!(
            cached(&root, &preview).unwrap(),
            bytes,
            "A damaged cache should regenerate from the original"
        );
        fs::remove_file(&source).unwrap();
        // A cached preview remains readable without decoding its original again.
        assert_eq!(cached(&root, &preview).unwrap(), bytes);
        assert_eq!(
            rebuild_at(&root, MediaMode::Images, &[preview]).unwrap(),
            (0, 1)
        );
        assert!(root.join("videos/keep").exists());
    }

    #[test]
    fn replaced_originals_invalidate_previews_and_rebuild_removes_obsolete_files() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("image.png");
        let root = temp.path().join("cache");
        image::RgbImage::from_pixel(20, 10, image::Rgb([250, 0, 0]))
            .save(&source)
            .unwrap();
        let first = cached(&root, &ThemePreview::from_file(source.clone())).unwrap();
        image::RgbImage::from_pixel(25, 15, image::Rgb([0, 0, 250]))
            .save(&source)
            .unwrap();
        let preview = ThemePreview::from_file(source.clone());
        let second = cached(&root, &preview).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read_dir(root.join("images")).unwrap().count(), 2);
        rebuild_at(&root, MediaMode::Images, &[preview]).unwrap();
        assert_eq!(fs::read_dir(root.join("images")).unwrap().count(), 1);
        assert!(source.exists());
    }
}
