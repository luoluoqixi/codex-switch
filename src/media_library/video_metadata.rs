//! Original frame dimensions; never infer them from a resized preview.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::SystemTime,
};
type Cached = (u64, Option<SystemTime>, Option<(u32, u32)>);
static CACHE: OnceLock<Mutex<HashMap<PathBuf, Cached>>> = OnceLock::new();

pub(super) fn dimensions(path: &Path) -> Option<(u32, u32)> {
    let metadata = std::fs::metadata(path).ok()?;
    let stamp = (metadata.len(), metadata.modified().ok());
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some(&(len, modified, dimensions)) = cache.lock().ok()?.get(path)
        && (len, modified) == stamp
    {
        return dimensions;
    }
    let dimensions = read(path).filter(|&(w, h)| w > 0 && h > 0);
    if let Ok(mut cache) = cache.lock() {
        if cache.len() >= 50_000 {
            cache.clear();
        }
        cache.insert(path.to_owned(), (stamp.0, stamp.1, dimensions));
    }
    dimensions
}

#[cfg(windows)]
fn read(path: &Path) -> Option<(u32, u32)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::{Foundation::PROPERTYKEY, System::Com::*, UI::Shell::*},
        core::{GUID, PCWSTR},
    };
    struct Apartment(bool);
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() }
            }
        }
    }
    // Shell properties read container metadata without decoding the whole video.
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_MULTITHREADED);
        // A pool thread may already own a different COM apartment; use it.
        if initialized.is_err() && initialized.0 != 0x80010106_u32 as i32 {
            return None;
        }
        let _apartment = Apartment(initialized.is_ok());
        let display = path.to_string_lossy();
        let path = if let Some(unc) = display.strip_prefix(r"\\?\UNC\") {
            PathBuf::from(format!(r"\\{unc}"))
        } else {
            PathBuf::from(display.strip_prefix(r"\\?\").unwrap_or(&display))
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let item: IShellItem2 =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>).ok()?;
        let key = |pid| PROPERTYKEY {
            fmtid: GUID::from_u128(0x64440491_4c8b_11d1_8b70_080036b11a03),
            pid,
        };
        Some((item.GetUInt32(&key(3)).ok()?, item.GetUInt32(&key(4)).ok()?))
    }
}

#[cfg(target_os = "macos")]
fn read(path: &Path) -> Option<(u32, u32)> {
    let output = std::process::Command::new("/usr/bin/mdls")
        .args([
            "-raw",
            "-name",
            "kMDItemPixelWidth",
            "-name",
            "kMDItemPixelHeight",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let mut values = text.split_whitespace().map(str::parse::<u32>);
    Some((values.next()?.ok()?, values.next()?.ok()?))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn read(_: &Path) -> Option<(u32, u32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replaced_files_invalidate_dimensions_and_bad_files_are_optional() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("unreadable.mp4");
        std::fs::write(&path, b"bad video").unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        CACHE.get_or_init(Mutex::default).lock().unwrap().insert(
            path.clone(),
            (meta.len(), meta.modified().ok(), Some((3840, 2160))),
        );
        assert_eq!(dimensions(&path), Some((3840, 2160)));
        std::fs::write(&path, b"replacement invalid container").unwrap();
        assert_eq!(dimensions(&path), None);
        assert_eq!(dimensions(&temp.path().join("missing.mp4")), None);
    }
}
