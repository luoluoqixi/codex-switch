use anyhow::Result;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) fn resource_directory(folder: &str, configured: &str) -> Result<PathBuf> {
    let configured = configured.trim().trim_matches('"');
    if configured.is_empty() {
        Ok(crate::persistence::paths::application_directory()?.join(folder))
    } else {
        Ok(std::path::absolute(configured)?)
    }
}

pub(crate) fn compatibility_roots(folder: &str, primary: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(windows)]
    if let Ok(executable) = std::env::current_exe()
        && let Some(parent) = executable.parent()
    {
        roots.push(parent.join(folder));
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::home_dir() {
        roots.push(
            home.join("Library/Application Support/Codex Switch")
                .join(folder),
        );
    }
    let canonical_primary = fs::canonicalize(primary).ok();
    roots.retain(|root| {
        root.is_dir()
            && fs::canonicalize(root).is_ok_and(|path| Some(&path) != canonical_primary.as_ref())
    });
    roots
}

pub(crate) fn in_compatibility_root(path: &Path, roots: &[PathBuf]) -> bool {
    roots
        .iter()
        .any(|root| fs::canonicalize(root).is_ok_and(|root| path.starts_with(root)))
}
