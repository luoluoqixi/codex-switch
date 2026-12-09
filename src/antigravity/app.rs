//! Antigravity desktop application discovery, CDP port verification, and
//! process lifecycle management. All subprocesses run off the UI thread.
use anyhow::{Context, Result, bail};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
#[path = "app/macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "app/windows.rs"]
mod platform;

pub(crate) const APP_NAME: &str = "Antigravity";
pub(crate) const DEBUG_PORT: u16 = 9349;
// Includes our dedicated port, Antigravity-Hans default (58321), and common DevTools ports.
const PREFERRED_PORTS: [u16; 4] = [DEBUG_PORT, 58321, 9222, 9229];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppAction {
    Open,
    Close,
    Restart,
}

impl AppAction {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Open => crate::tr!("desktop.open"),
            Self::Close => crate::tr!("desktop.close"),
            Self::Restart => crate::tr!("desktop.reopen"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AntigravityStatus {
    pub(super) pids: Vec<u32>,
    pub(super) path: Option<PathBuf>,
    pub(super) problem: Option<String>,
    pub(super) debug_port: Option<u16>,
}

impl AntigravityStatus {
    pub(crate) fn is_running(&self) -> bool {
        !self.pids.is_empty()
    }

    pub(crate) fn is_installed(&self) -> bool {
        self.path.is_some()
    }

    pub(crate) fn has_installation_path(&self) -> bool {
        self.path.is_some() && self.problem.is_none()
    }

    pub(crate) fn debug_port(&self) -> Option<u16> {
        self.debug_port
    }

    #[allow(dead_code)]
    pub(crate) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(crate) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }
}

/// Launch flags passed when starting Antigravity with local loopback debugging.
/// Deliberately omits `--user-data-dir` so Antigravity keeps the user's real
/// profile, Google sign-in, and workspaces intact.
pub(crate) fn debug_arguments() -> Vec<OsString> {
    vec![
        "--remote-debugging-address=127.0.0.1".into(),
        format!("--remote-debugging-port={DEBUG_PORT}").into(),
    ]
}

pub(crate) fn validate_path(value: &str) -> Result<()> {
    if value.is_empty() {
        return Ok(());
    }
    let path = Path::new(value);
    anyhow::ensure!(
        path.is_absolute(),
        crate::tr!("desktop.the_app_path_must_be_absolute"; arg0 = APP_NAME)
    );
    #[cfg(target_os = "windows")]
    anyhow::ensure!(
        path.is_file()
            && path.file_name().is_some_and(|name| name
                .to_string_lossy()
                .eq_ignore_ascii_case("Antigravity.exe")),
        crate::tr!("desktop.select_the_full_path_to_exe"; arg0 = APP_NAME)
    );
    #[cfg(target_os = "macos")]
    anyhow::ensure!(
        path.is_dir() && path.extension().is_some_and(|ext| ext == "app"),
        crate::tr!("desktop.select_the_app_directory"; arg0 = APP_NAME)
    );
    Ok(())
}

pub(crate) fn looks_like_antigravity(path: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        path.file_name().is_some_and(|name| {
            name.to_string_lossy()
                .eq_ignore_ascii_case("Antigravity.exe")
        }) && path
            .parent()
            .is_some_and(|dir| dir.join("resources/app.asar").is_file())
    }
    #[cfg(target_os = "macos")]
    {
        path.to_string_lossy()
            .contains("/Antigravity.app/Contents/")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = path;
        false
    }
}

pub(crate) fn discover_debug_endpoint(
    expected: Option<&Path>,
) -> Result<Option<crate::cdp::CdpEndpoint>> {
    let ports =
        crate::platform::process_port::loopback_listener_ports(expected, looks_like_antigravity)?;
    if ports.is_empty() {
        return Ok(None);
    }
    crate::cdp::discover_endpoint(&PREFERRED_PORTS, &ports, |port| {
        crate::platform::process_port::verify_loopback_listener(
            port,
            expected,
            looks_like_antigravity,
        )
    })
}

pub(crate) fn inspect(custom_path: &str) -> Result<AntigravityStatus> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let mut status = platform::inspect(custom_path)?;
        if status.is_running() && status.problem.is_none() {
            status.debug_port = discover_debug_endpoint(status.path.as_deref())
                .ok()
                .flatten()
                .map(|endpoint| endpoint.port);
        }
        Ok(status)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = custom_path;
        bail!(crate::tr!(
            "desktop.app_launch_controls_are_supported_on_windows_and_macos"
        ))
    }
}

pub(crate) fn installation_path(custom_path: &str) -> Result<PathBuf> {
    let status = inspect(custom_path)?;
    if let Some(problem) = status.problem() {
        bail!("{problem}");
    }
    let path = status
        .path
        .as_deref()
        .context(crate::tr!("antigravity.not_installed_hint"))?;
    anyhow::ensure!(
        path.exists(),
        crate::tr!("desktop.the_app_path_no_longer_exists_refresh_or_check")
    );
    Ok(path.to_path_buf())
}

pub(crate) struct PerformResult {
    pub(crate) status: AntigravityStatus,
    pub(crate) proxy_summary: Option<String>,
}

pub(crate) fn perform(
    action: AppAction,
    custom_path: &str,
    use_proxy: bool,
) -> Result<PerformResult> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let status = inspect(custom_path)?;
        if let Some(problem) = status.problem() {
            bail!("{problem}");
        }
        // Detect and verify proxy reachability BEFORE closing any running instance.
        let proxy = if use_proxy && matches!(action, AppAction::Open | AppAction::Restart) {
            Some(super::proxy::detect_launch_proxy()?)
        } else {
            None
        };
        let proxy_summary = proxy.as_ref().map(super::proxy::LaunchProxy::summary);
        let status = match action {
            AppAction::Open => {
                if status.is_running() {
                    return Ok(PerformResult {
                        status,
                        proxy_summary: None,
                    });
                }
                platform::launch(&status, proxy.as_ref())?;
                wait_for_debug_endpoint(custom_path, status.path.as_deref())?
            }
            AppAction::Close => {
                if !status.is_running() {
                    return Ok(PerformResult {
                        status,
                        proxy_summary: None,
                    });
                }
                platform::close(&status, custom_path)?;
                wait_until_stopped(custom_path)?
            }
            AppAction::Restart => {
                let mut current = status;
                if current.is_running() {
                    platform::close(&current, custom_path)?;
                    current = wait_until_stopped(custom_path)?;
                }
                platform::launch(&current, proxy.as_ref())?;
                wait_for_debug_endpoint(custom_path, current.path.as_deref())?
            }
        };
        Ok(PerformResult {
            status,
            proxy_summary,
        })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (action, custom_path, use_proxy);
        bail!(crate::tr!(
            "desktop.app_launch_controls_are_supported_on_windows_and_macos"
        ))
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn wait_until_stopped(custom_path: &str) -> Result<AntigravityStatus> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let status = platform::inspect(custom_path)?;
        if !status.is_running() {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            bail!(crate::tr!(
                "desktop.did_not_finish_closing_check_for_unsaved_prompts";
                arg0 = APP_NAME
            ));
        }
        thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn wait_for_debug_endpoint(
    custom_path: &str,
    expected: Option<&Path>,
) -> Result<AntigravityStatus> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(Some(_)) = discover_debug_endpoint(expected) {
            return inspect(custom_path);
        }
        if Instant::now() >= deadline {
            bail!(crate::tr!("antigravity.launch_debug_timeout"));
        }
        thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_arguments_preserve_user_data_dir_and_bind_loopback_only() {
        let args: Vec<_> = debug_arguments()
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(
            args.iter()
                .any(|arg| arg == "--remote-debugging-address=127.0.0.1")
        );
        assert!(
            args.iter()
                .any(|arg| arg == &format!("--remote-debugging-port={DEBUG_PORT}"))
        );
        assert!(
            !args.iter().any(|arg| arg.starts_with("--user-data-dir")),
            "Antigravity must keep its original user-data-dir"
        );
    }

    #[test]
    fn validate_path_accepts_blank_and_rejects_relative_or_wrong_targets() {
        assert!(validate_path("").is_ok());
        assert!(validate_path("Antigravity.exe").is_err());
        let temp = tempfile::tempdir().unwrap();
        let wrong = temp.path().join("Other.exe");
        std::fs::write(&wrong, b"").unwrap();
        assert!(validate_path(&wrong.to_string_lossy()).is_err());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn fallback_matcher_requires_electron_asar_layout() {
        let temp = tempfile::tempdir().unwrap();
        let bare = temp.path().join("Antigravity.exe");
        std::fs::write(&bare, b"").unwrap();
        assert!(!looks_like_antigravity(&bare));

        std::fs::create_dir_all(temp.path().join("resources")).unwrap();
        std::fs::write(temp.path().join("resources/app.asar"), b"asar").unwrap();
        assert!(looks_like_antigravity(&bare));
    }
}
