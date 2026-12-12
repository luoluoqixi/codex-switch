//! Desktop application discovery and lifecycle. All subprocesses run off the UI thread.
#[cfg(any(windows, target_os = "macos"))]
use crate::platform::system_command::output;
use anyhow::{Context, Result, bail};
use std::{
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "windows")]
#[path = "desktop/windows.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "desktop/macos.rs"]
mod platform;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DesktopApp {
    ChatGpt,
}

impl DesktopApp {
    pub const ALL: [Self; 1] = [Self::ChatGpt];

    pub fn name(self) -> &'static str {
        match self {
            Self::ChatGpt => "ChatGPT",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::ChatGpt => 0,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum AppAction {
    Open,
    Close,
    Restart,
}

impl AppAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => crate::tr!("desktop.open"),
            Self::Close => crate::tr!("desktop.close"),
            Self::Restart => crate::tr!("desktop.reopen"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppStatus {
    app: DesktopApp,
    pids: Vec<u32>,
    path: Option<PathBuf>,
    #[cfg(target_os = "windows")]
    registered_id: Option<String>,
    problem: Option<String>,
    debug_port: Option<u16>,
}

impl AppStatus {
    pub fn app(&self) -> DesktopApp {
        self.app
    }
    pub fn is_running(&self) -> bool {
        !self.pids.is_empty()
    }
    pub fn is_installed(&self) -> bool {
        #[cfg(target_os = "windows")]
        if self.registered_id.is_some() {
            return true;
        }
        self.path.is_some()
    }
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }
    pub fn has_installation_path(&self) -> bool {
        self.path.is_some() && self.problem.is_none()
    }
    #[cfg(all(test, target_os = "windows"))]
    pub fn has_debug_endpoint(&self) -> bool {
        self.debug_port.is_some()
    }
    pub fn debug_port(&self) -> Option<u16> {
        self.debug_port
    }
}

pub(crate) fn installation_path(app: DesktopApp, paths: &[String; 1]) -> Result<PathBuf> {
    let status = inspect(paths)?
        .into_iter()
        .find(|status| status.app == app)
        .context(crate::tr!("desktop.could_not_read_the_app_status"))?;
    if let Some(problem) = status.problem() {
        bail!("{problem}");
    }
    let path = status.path.as_deref().context(crate::tr!(
        "desktop.could_not_locate_the_app_set_the_chatgpt_app"
    ))?;
    anyhow::ensure!(
        path.exists(),
        crate::tr!("desktop.the_app_path_no_longer_exists_refresh_or_check")
    );
    // Reveal the application itself: the .exe on Windows or the .app bundle on macOS.
    Ok(path.to_path_buf())
}

pub(crate) fn validate_paths(paths: &[String]) -> Result<()> {
    for (app, value) in DesktopApp::ALL.into_iter().zip(paths) {
        if value.is_empty() {
            continue;
        }
        let path = Path::new(value);
        anyhow::ensure!(
            path.is_absolute(),
            crate::tr!("desktop.the_app_path_must_be_absolute"; arg0 = app.name())
        );
        #[cfg(target_os = "windows")]
        anyhow::ensure!(
            path.is_file()
                && path.file_name().is_some_and(|name| name
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&format!("{}.exe", app.name()))),
            crate::tr!("desktop.select_the_full_path_to_exe"; arg0 = app.name())
        );
        #[cfg(target_os = "macos")]
        anyhow::ensure!(
            path.is_dir() && path.extension().is_some_and(|ext| ext == "app"),
            crate::tr!("desktop.select_the_app_directory"; arg0 = app.name())
        );
    }
    Ok(())
}

pub(crate) fn inspect(paths: &[String; 1]) -> Result<Vec<AppStatus>> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let mut statuses = platform::inspect(paths)?;
        crate::targets::codex::themes::set_expected_executable(
            statuses.first().and_then(|status| status.path.clone()),
        );
        for status in &mut statuses {
            status.debug_port = if status.is_running() && status.problem.is_none() {
                crate::targets::codex::themes::debug_port()
            } else {
                None
            };
        }
        Ok(statuses)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = paths;
        bail!(crate::tr!(
            "desktop.app_launch_controls_are_supported_on_windows_and_macos"
        ))
    }
}

// Query only after a tray click; a missing process is a silent no-op.
pub(crate) fn is_running_for_close(app: DesktopApp, paths: &[String; 1]) -> Result<bool> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        // This deliberately avoids inspect(), which also probes the debugging endpoint.
        platform::inspect(paths)?
            .iter()
            .find(|status| status.app() == app)
            .map(AppStatus::is_running)
            .context(crate::tr!("desktop.could_not_read_the_app_status"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, paths);
        bail!(crate::tr!(
            "desktop.app_launch_controls_are_supported_on_windows_and_macos"
        ))
    }
}

pub(crate) fn close_if_running(app: DesktopApp, paths: &[String; 1]) -> Result<bool> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let statuses = platform::inspect(paths)?;
        let status = statuses
            .iter()
            .find(|status| status.app() == app)
            .context(crate::tr!("desktop.could_not_read_the_app_status"))?;
        close_running_status(status, || {
            platform::close(status, paths)?;
            wait_for(app, paths, false)
        })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, paths);
        bail!(crate::tr!(
            "desktop.app_launch_controls_are_supported_on_windows_and_macos"
        ))
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn close_running_status(status: &AppStatus, close: impl FnOnce() -> Result<()>) -> Result<bool> {
    if !status.is_running() {
        return Ok(false);
    }
    if let Some(problem) = status.problem() {
        bail!("{problem}");
    }
    close()?;
    Ok(true)
}

pub(crate) fn perform(
    app: DesktopApp,
    action: AppAction,
    paths: &[String; 1],
    background_playback: bool,
) -> Result<String> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let before = inspect(paths)?
            .into_iter()
            .find(|status| status.app == app)
            .context(crate::tr!("desktop.could_not_read_the_app_status"))?;
        if let Some(problem) = &before.problem {
            bail!("{problem}");
        }
        if matches!(action, AppAction::Open) && before.is_running() {
            anyhow::ensure!(
                crate::targets::codex::themes::has_debug_endpoint(),
                crate::tr!("desktop.codex_is_running_without_a_theme_debugging_connection_click")
            );
            return Ok(
                crate::tr!("desktop.is_running_with_a_theme_debugging_connection"; arg0 = app.name()),
            );
        }
        if !matches!(action, AppAction::Close) {
            anyhow::ensure!(
                before.is_installed(),
                crate::tr!("desktop.was_not_found_set_its_app_path_in_settings"; arg0 = app.name())
            );
        }
        if !matches!(action, AppAction::Open) && before.is_running() {
            platform::close(&before, paths)?;
            wait_for(app, paths, false).with_context(|| {
                if cfg!(target_os = "windows") {
                    crate::tr!(
                        "desktop.some_app_processes_are_still_running_check_system_permissions"
                    )
                } else {
                    crate::tr!("desktop.the_app_has_not_quit_yet_handle_its_prompts")
                }
            })?;
        }
        if !matches!(action, AppAction::Close) {
            let arguments = crate::targets::codex::themes::launch_arguments(background_playback)?;
            platform::launch(&before, &arguments)?;
            wait_for(app, paths, true).context(crate::tr!(
                "desktop.the_open_request_was_sent_but_the_app_is"
            ))?;
            crate::targets::codex::themes::verify_launch_endpoint()?;
        }
        Ok(crate::tr!("desktop.completed"; arg0 = action.label(), arg1 = app.name()))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, action, paths, background_playback);
        bail!(crate::tr!(
            "desktop.app_launch_controls_are_supported_on_windows_and_macos"
        ))
    }
}

fn wait_for(app: DesktopApp, paths: &[String; 1], running: bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let statuses = inspect(paths)?;
        let status = statuses
            .iter()
            .find(|s| s.app == app)
            .context(crate::tr!("desktop.could_not_read_the_app_status"))?;
        if let Some(problem) = &status.problem {
            bail!("{problem}");
        }
        if status.is_running() == running {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!(
                crate::tr!("desktop.timed_out_waiting_for_the_status_to_update"; arg0 = app.name())
            );
        }
        thread::sleep(Duration::from_millis(400));
    }
}

fn optional_path(value: &serde_json::Value) -> Option<PathBuf> {
    value.as_str().filter(|s| !s.is_empty()).map(PathBuf::from)
}

fn pids(value: &serde_json::Value) -> Vec<u32> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pid| pid.as_u64().and_then(|p| u32::try_from(p).ok()))
        .collect()
}

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod tests {
    use super::{AppStatus, DesktopApp, close_running_status};

    fn status(running: bool, problem: Option<&str>) -> AppStatus {
        AppStatus {
            app: DesktopApp::ChatGpt,
            pids: if running { vec![123] } else { Vec::new() },
            path: None,
            #[cfg(target_os = "windows")]
            registered_id: None,
            problem: problem.map(str::to_owned),
            debug_port: None,
        }
    }

    #[test]
    fn closing_an_absent_app_is_a_noop_even_with_an_invalid_installation() {
        for problem in [None, Some("invalid installation")] {
            assert!(
                !close_running_status(&status(false, problem), || {
                    panic!("an absent app must not receive a close command");
                })
                .unwrap()
            );
        }
    }

    #[test]
    fn closing_a_running_app_executes_the_close_and_propagates_failure() {
        let mut calls = 0;
        assert!(
            close_running_status(&status(true, None), || {
                calls += 1;
                Ok(())
            })
            .unwrap()
        );
        assert_eq!(calls, 1);
        let result = close_running_status(&status(true, None), || {
            anyhow::bail!("close failed");
        });
        assert_eq!(result.unwrap_err().to_string(), "close failed");
    }

    #[test]
    fn an_unverified_running_app_is_not_closed() {
        let result = close_running_status(&status(true, Some("unverified process")), || {
            panic!("an unverified process must not receive a close command");
        });
        assert_eq!(result.unwrap_err().to_string(), "unverified process");
    }
}
