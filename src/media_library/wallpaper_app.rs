//! The launch target is independent of wallpaper library discovery.
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LaunchOutcome {
    Opened,
    NotInstalled,
}

pub(crate) fn validate_path(configured: &str) -> Result<()> {
    let configured = configured.trim().trim_matches('"');
    if configured.is_empty() {
        return Ok(());
    }
    let path = Path::new(configured);
    #[cfg(target_os = "macos")]
    let valid = path.is_dir()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        && path.join("Contents/Info.plist").is_file();
    #[cfg(windows)]
    let valid = path.is_file()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let valid = path.is_file();
    ensure!(
        path.is_absolute() && valid,
        crate::tr!("media.wallpaper_app_path_invalid")
    );
    Ok(())
}

fn resolve_with(
    configured: &str,
    discover: impl FnOnce() -> Result<Option<PathBuf>>,
) -> Result<Option<PathBuf>> {
    let configured = configured.trim().trim_matches('"');
    if configured.is_empty() {
        discover()
    } else {
        validate_path(configured)?;
        Ok(Some(PathBuf::from(configured)))
    }
}

pub(crate) fn launch(configured: &str) -> Result<LaunchOutcome> {
    let Some(path) = resolve_with(configured, discover)? else {
        return Ok(LaunchOutcome::NotInstalled);
    };
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("/usr/bin/open");
        command.arg("-a").arg(&path);
        crate::platform::system_command::output(command)
            .context(crate::tr!("media.wallpaper_engine_launch_failed"))?;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut command = Command::new(&path);
        if let Some(directory) = path.parent() {
            command.current_dir(directory);
        }
        command
            .spawn()
            .context(crate::tr!("media.wallpaper_engine_launch_failed"))?;
    }
    Ok(LaunchOutcome::Opened)
}

#[cfg(windows)]
fn discover() -> Result<Option<PathBuf>> {
    Ok(crate::media_library::wallpaper_engine_executable())
}

#[cfg(target_os = "macos")]
fn discover() -> Result<Option<PathBuf>> {
    // Use the registered bundle identity so renamed or relocated installations
    // work too. Standard installation paths cover unregistered app bundles.
    const SCRIPT: &str = r#"ObjC.import('AppKit');
function run() {
    const url = $.NSWorkspace.sharedWorkspace.URLForApplicationWithBundleIdentifier('app.wallpapermachine');
    return url ? ObjC.unwrap(url.path) : '';
}"#;
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-l", "JavaScript", "-e", SCRIPT]);
    let registered = crate::platform::system_command::output(command);
    let mut candidates = Vec::new();
    if let Ok(bytes) = &registered {
        let path = String::from_utf8_lossy(bytes).trim().to_owned();
        if !path.is_empty() {
            candidates.push(PathBuf::from(path));
        }
    }
    candidates.push(PathBuf::from("/Applications/WallpaperMachine.app"));
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home).join("Applications/WallpaperMachine.app"));
    }
    if let Some(path) = candidates
        .into_iter()
        .find(|path| validate_path(&path.to_string_lossy()).is_ok())
    {
        return Ok(Some(path));
    }
    registered?;
    Ok(None)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn discover() -> Result<Option<PathBuf>> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_target_bypasses_discovery_and_invalid_target_does_not_fall_back() {
        let temp = tempfile::tempdir().unwrap();
        #[cfg(target_os = "macos")]
        let path = {
            let path = temp.path().join("My Wallpaper App.app");
            std::fs::create_dir_all(path.join("Contents")).unwrap();
            std::fs::write(path.join("Contents/Info.plist"), b"plist").unwrap();
            path
        };
        #[cfg(not(target_os = "macos"))]
        let path = {
            let path = temp.path().join("wallpaper.exe");
            std::fs::write(&path, b"app").unwrap();
            path
        };
        let configured = format!("  \"{}\"  ", path.display());
        assert_eq!(
            resolve_with(&configured, || panic!("must not auto-discover")).unwrap(),
            Some(path)
        );
        for invalid in [
            "missing.app",
            "/nonexistent/wallpaper.app",
            temp.path().to_str().unwrap(),
        ] {
            assert!(resolve_with(invalid, || panic!("must not fall back")).is_err());
        }
    }

    #[test]
    fn blank_target_uses_discovery_and_preserves_not_installed() {
        let path = PathBuf::from("discovered-app");
        assert_eq!(
            resolve_with(" ", || Ok(Some(path.clone()))).unwrap(),
            Some(path)
        );
        assert_eq!(resolve_with("", || Ok(None)).unwrap(), None);
        assert!(resolve_with("", || anyhow::bail!("discovery failed")).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires a locally installed Wallpaper Machine application"]
    fn installed_wallpaper_machine_is_discovered() {
        let path = discover().unwrap().expect("Wallpaper Machine is installed");
        println!("Wallpaper application: {}", path.display());
        validate_path(&path.to_string_lossy()).unwrap();
    }
}
