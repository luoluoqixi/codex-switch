//! File replacement and removal with rollback on ordinary write errors.
use anyhow::{Context, Result, bail};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(crate) enum FileChange {
    Write(PathBuf, Vec<u8>),
    Remove(PathBuf),
}

impl FileChange {
    fn path(&self) -> &Path {
        match self {
            Self::Write(path, _) | Self::Remove(path) => path,
        }
    }
}

pub(crate) fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => {
            Err(error).with_context(|| crate::tr!("store.could_not_read"; arg0 = path.display()))
        }
    }
}

pub(crate) fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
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

// Each write/removal is applied sequentially; an ordinary commit error restores
// earlier files. This is not crash-atomic across files: the automatic backup is
// recovery.
pub(crate) fn apply_all(
    changes: Vec<FileChange>,
    mut before_commit: impl FnMut(usize) -> io::Result<()>,
) -> Result<()> {
    let mut originals = Vec::with_capacity(changes.len());
    let mut staged = Vec::with_capacity(changes.len());
    for change in &changes {
        originals.push(read_optional(change.path())?);
        staged.push(match change {
            FileChange::Write(path, bytes) => Some(stage(path, bytes)?),
            FileChange::Remove(_) => None,
        });
    }
    for (ix, temp) in staged.into_iter().enumerate() {
        let result = before_commit(ix).and_then(|_| match (&changes[ix], temp) {
            (FileChange::Write(path, _), Some(temp)) => {
                temp.persist(path).map(|_| ()).map_err(|error| error.error)
            }
            (FileChange::Remove(path), None) => {
                if originals[ix].is_some() {
                    match fs::remove_file(path) {
                        Ok(()) => Ok(()),
                        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                        Err(error) => Err(error),
                    }
                } else {
                    Ok(())
                }
            }
            _ => unreachable!(),
        });
        if let Err(error) = result {
            let mut rollback_errors = Vec::new();
            for previous in (0..ix).rev() {
                let path = changes[previous].path();
                let restored = match &originals[previous] {
                    Some(bytes) => stage(path, bytes).and_then(|temp| {
                        temp.persist(path).map(|_| ()).map_err(|e| e.error.into())
                    }),
                    None => match fs::remove_file(path) {
                        Ok(()) => Ok(()),
                        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                        Err(e) => Err(e.into()),
                    },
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

pub(crate) fn replace_all(
    changes: Vec<(PathBuf, Vec<u8>)>,
    before_commit: impl FnMut(usize) -> io::Result<()>,
) -> Result<()> {
    apply_all(
        changes
            .into_iter()
            .map(|(path, bytes)| FileChange::Write(path, bytes))
            .collect(),
        before_commit,
    )
}
