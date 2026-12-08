//! File replacement with rollback on ordinary write errors.
use anyhow::{Context, Result, bail};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(crate) fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => {
            Err(error).with_context(|| crate::tr!("store.could_not_read"; arg0 = path.display()))
        }
    }
}

pub(super) fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let parent = path
        .parent()
        .context(crate::tr!("store.invalid_file_path"))?;
    let mut file = NamedTempFile::new_in(parent)
        .context(crate::tr!("store.could_not_create_a_temporary_file"))?;
    file.write_all(bytes)
        .context(crate::tr!("store.could_not_write_the_temporary_file"))?;
    file.as_file()
        .sync_all()
        .context(crate::tr!("store.could_not_sync_the_temporary_file"))?;
    Ok(file)
}

// Each replacement is atomic; an ordinary commit error restores earlier files.
// This is not crash-atomic across three files: the automatic backup is recovery.
pub(crate) fn replace_all(
    changes: Vec<(PathBuf, Vec<u8>)>,
    mut before_commit: impl FnMut(usize) -> io::Result<()>,
) -> Result<()> {
    let mut originals = Vec::new();
    let mut staged = Vec::new();
    for (path, bytes) in &changes {
        originals.push(read_optional(path)?);
        staged.push(stage(path, bytes)?);
    }
    for (ix, temp) in staged.into_iter().enumerate() {
        let result = before_commit(ix).and_then(|_| {
            temp.persist(&changes[ix].0)
                .map(|_| ())
                .map_err(|error| error.error)
        });
        if let Err(error) = result {
            let mut rollback_errors = Vec::new();
            for previous in (0..ix).rev() {
                let path = &changes[previous].0;
                let restored = match &originals[previous] {
                    Some(bytes) => stage(path, bytes).and_then(|temp| {
                        temp.persist(path).map(|_| ()).map_err(|e| e.error.into())
                    }),
                    None => fs::remove_file(path).map_err(Into::into),
                };
                if restored.is_err() {
                    rollback_errors.push(path.display().to_string());
                }
            }
            if !rollback_errors.is_empty() {
                bail!(
                    crate::tr!("store.the_write_failed_and_could_not_be_restored_recover"; arg0 = rollback_errors.join("、"))
                );
            }
            return Err(error).context(crate::tr!(
                "store.the_write_failed_the_changes_were_rolled_back"
            ));
        }
    }
    Ok(())
}
