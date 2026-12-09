use anyhow::{Context, Result};
use std::path::PathBuf;

/// The application's own directory, which also holds the default resource libraries.
pub(crate) fn application_directory() -> Result<PathBuf> {
    std::env::home_dir()
        .context(crate::tr!(
            "single_instance.could_not_find_your_home_directory"
        ))
        .map(|home| home.join(".codex-switch"))
}

pub(crate) fn antigravity_custom_translations_path() -> Result<PathBuf> {
    Ok(application_directory()?.join("antigravity-custom-translations.txt"))
}

pub(crate) fn antigravity_theme_state_path() -> Result<PathBuf> {
    Ok(application_directory()?.join("antigravity-theme-state.json"))
}
