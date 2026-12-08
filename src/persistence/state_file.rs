//! Small JSON state files: bounded reads with a last-known-good fallback and
//! atomic writes that keep the previous valid document as `.bak`.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// Generous for preferences, yet finite so a damaged file cannot stall the UI.
pub(crate) const DEFAULT_MAX_BYTES: u64 = 16 * 1024 * 1024;

fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".bak");
    path.with_file_name(name)
}

fn read_bounded(path: &Path, max: u64) -> Result<Value> {
    let file = fs::File::open(path)?;
    ensure!(file.metadata()?.len() <= max, "File exceeds the size limit");
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "File exceeds the size limit");
    Ok(serde_json::from_slice(
        bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
    )?)
}

/// A missing file is an empty document. A damaged or oversized file falls back
/// to the last valid `.bak` copy, so a broken write never loses every setting.
pub(crate) fn read(path: &Path, max: u64) -> Result<Value> {
    if !path.exists() {
        return Ok(Value::Null);
    }
    match read_bounded(path, max) {
        Ok(value) => Ok(value),
        Err(error) => match read_bounded(&backup_path(path), max) {
            Ok(value) => {
                crate::log_warn!(
                    "{} could not be read ({}); the previous valid copy was restored",
                    path.display(),
                    format!("{error:#}")
                );
                Ok(value)
            }
            Err(_) => Err(error).with_context(|| {
                crate::tr!("state_file.could_not_read_the_saved_settings"; arg0 = path.display())
            }),
        },
    }
}

/// The replacement is atomic. Before writing, the current file is copied to
/// `.bak` only when it still parses, so the backup is always a valid document.
pub(crate) fn write(path: &Path, value: &Value) -> Result<()> {
    let parent = path
        .parent()
        .context(crate::tr!("state_file.invalid_state_file_path"))?;
    fs::create_dir_all(parent)?;
    if path.exists()
        && let Ok(previous) = fs::read(path)
        && serde_json::from_slice::<Value>(&previous).is_ok()
    {
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(&previous)?;
        staged.flush()?;
        staged.as_file().sync_all()?;
        staged
            .persist(backup_path(path))
            .map_err(|error| error.error)?;
    }
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut file, value)?;
    file.flush()?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error).context(
        crate::tr!("state_file.could_not_save_the_settings_file"; arg0 = path.display()),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_damaged_file_falls_back_to_the_last_valid_copy() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.json");
        write(&path, &json!({"a": 1})).unwrap();
        assert!(!backup_path(&path).exists());
        write(&path, &json!({"a": 2})).unwrap();
        assert_eq!(
            read(&backup_path(&path), DEFAULT_MAX_BYTES).unwrap(),
            json!({"a": 1})
        );
        fs::write(&path, b"{not json").unwrap();
        assert_eq!(read(&path, DEFAULT_MAX_BYTES).unwrap(), json!({"a": 1}));
        // The valid backup is never replaced by the damaged document.
        write(&path, &json!({"a": 3})).unwrap();
        assert_eq!(
            read(&backup_path(&path), DEFAULT_MAX_BYTES).unwrap(),
            json!({"a": 1})
        );
        assert_eq!(read(&path, DEFAULT_MAX_BYTES).unwrap(), json!({"a": 3}));
    }

    #[test]
    fn missing_oversized_and_unrecoverable_files_are_reported() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state.json");
        assert!(read(&path, DEFAULT_MAX_BYTES).unwrap().is_null());
        fs::write(&path, json!({"a": "x".repeat(64)}).to_string()).unwrap();
        assert!(read(&path, 32).is_err());
        write(&path, &json!({"a": 1})).unwrap();
        assert_eq!(read(&path, 32).unwrap(), json!({"a": 1}));
    }
}
