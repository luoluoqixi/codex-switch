use crate::media_library::LiveWallpaperKind;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::RECT,
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, IStream},
        UI::WindowsAndMessaging::{
            DispatchMessageW, HWND_MESSAGE, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
        },
    },
    core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w},
};

mod interaction;
mod preview;
mod webwallgl;
use super::Audio;
use crate::media_library::quality::CaptureQuality;
use interaction::{AudioOutput, Pointer};
pub(crate) use preview::open as open_preview;

const HOST: &str = "wallpaper.test";
// Keep in sync with the DreamSkin frame receiver.
const MAX_FRAME: usize = 8 * 1024 * 1024;

type Latest = Arc<Mutex<Option<(u64, Arc<str>)>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Renderer {
    #[allow(dead_code)] // Available as a manual fallback.
    DirectWeb,
    WebWallGl(LiveWallpaperKind),
}

// Select DirectWeb here to restore the previous Web-only backend.
const WEB_RENDERER: Renderer = Renderer::WebWallGl(LiveWallpaperKind::Web);

impl Renderer {
    pub fn for_kind(kind: LiveWallpaperKind) -> Self {
        match kind {
            LiveWallpaperKind::Web => WEB_RENDERER,
            LiveWallpaperKind::Scene => Self::WebWallGl(kind),
        }
    }
}

#[derive(Default)]
struct CaptureStop {
    requested: AtomicBool,
    exiting: AtomicBool,
}

pub(crate) struct Capture {
    pub project: PathBuf,
    pub renderer: Renderer,
    pub quality: CaptureQuality,
    latest: Latest,
    stop: Arc<CaptureStop>,
    paused: Arc<AtomicBool>,
    audio: Arc<Mutex<Audio>>,
    input: Arc<Mutex<Vec<Value>>>,
    thread: Option<JoinHandle<Result<()>>>,
}

impl Capture {
    pub fn start(
        project: PathBuf,
        renderer: Renderer,
        prefs: Audio,
        quality: CaptureQuality,
    ) -> Result<Self> {
        let kind = match renderer {
            Renderer::DirectWeb => LiveWallpaperKind::Web,
            Renderer::WebWallGl(kind) => kind,
        };
        let entry = super::live_entry(kind, &project)?;
        let latest = Latest::default();
        let stop = Arc::new(CaptureStop::default());
        let audio = Arc::new(Mutex::new(prefs));
        let paused = Arc::new(AtomicBool::new(false));
        let input = Arc::new(Mutex::new(Vec::new()));
        let (ready, result) = mpsc::sync_channel(1);
        let thread = {
            let (project, latest, stop) = (project.clone(), latest.clone(), stop.clone());
            let (audio, input) = (audio.clone(), input.clone());
            let paused = paused.clone();
            thread::Builder::new()
                .name("web-wallpaper".into())
                .spawn(move || {
                    let mut ready = Some(ready);
                    let outcome = run(
                        (&project, &entry, renderer, quality),
                        &latest,
                        &stop,
                        &mut ready,
                        &audio,
                        &input,
                        &paused,
                    );
                    if let Some(ready) = ready {
                        let _ = ready.try_send(outcome);
                        Ok(())
                    } else {
                        outcome
                    }
                })?
        };
        let capture = Self {
            project,
            renderer,
            quality,
            latest,
            stop,
            paused,
            audio,
            input,
            thread: Some(thread),
        };
        match result
            .recv_timeout(Duration::from_secs(42))
            .context("WebView2 did not produce a wallpaper frame")?
        {
            Ok(()) => Ok(capture),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn request_shutdown(&self) {
        self.stop.exiting.store(true, Ordering::Relaxed);
        self.stop.requested.store(true, Ordering::Release);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn set_audio(&self, audio: Audio) {
        if let Ok(mut saved) = self.audio.lock() {
            *saved = audio;
        }
    }

    pub fn input(&self, events: Value) {
        if let Value::Array(events) = events
            && !events.is_empty()
            && let Ok(mut queue) = self.input.lock()
        {
            if queue.len() + events.len() > 96 {
                queue.clear();
                queue.push(json!({"type":"reset"}));
            } else {
                queue.extend(events);
            }
        }
    }

    pub fn latest(&mut self) -> Result<Option<(u64, Arc<str>)>> {
        if self.thread.as_ref().is_some_and(JoinHandle::is_finished) {
            self.thread
                .take()
                .unwrap()
                .join()
                .map_err(|_| anyhow::anyhow!("WebView2 thread panicked"))??;
            bail!("WebView2 capture stopped");
        }
        Ok(self.latest.lock().ok().and_then(|slot| slot.clone()))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.requested.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn pump() {
    let mut message = MSG::default();
    unsafe {
        for _ in 0..64 {
            if !PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn wait<T>(rx: mpsc::Receiver<T>, stop: &AtomicBool) -> Result<T> {
    let now = Instant::now();
    loop {
        pump();
        match rx.try_recv() {
            Ok(value) => return Ok(value),
            Err(mpsc::TryRecvError::Disconnected) => bail!("WebView2 callback was dropped"),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        ensure!(
            !stop.load(Ordering::Relaxed) && now.elapsed() < Duration::from_secs(8),
            "WebView2 operation timed out or stopped"
        );
        thread::sleep(Duration::from_millis(4));
    }
}

fn set_suspended(
    core: &ICoreWebView2,
    controller: &ICoreWebView2Controller,
    paused: bool,
    stop: &AtomicBool,
) -> Result<()> {
    let lifecycle = core.cast::<ICoreWebView2_3>()?;
    if !paused {
        unsafe {
            lifecycle.Resume()?;
            controller.SetIsVisible(true)?;
        }
    }
    let (tx, rx) = mpsc::channel();
    let script = if paused {
        "globalThis.wallpaperPlayer?.pause();"
    } else {
        "globalThis.wallpaperPlayer?.resume();"
    };
    unsafe {
        core.ExecuteScript(
            &HSTRING::from(script),
            &ExecuteScriptCompletedHandler::create(Box::new(move |status, _| {
                let _ = tx.send(status);
                Ok(())
            })),
        )?;
    }
    wait(rx, stop)??;
    if paused {
        let (tx, rx) = mpsc::channel();
        unsafe {
            controller.SetIsVisible(false)?;
            lifecycle.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(
                move |status, success| {
                    let _ = tx.send((status, success));
                    Ok(())
                },
            )))?;
        }
        let (status, success) = wait(rx, stop)?;
        status?;
        ensure!(success, "WebView2 could not suspend wallpaper playback");
    }
    Ok(())
}

fn run(
    (project, entry, renderer, quality): (&Path, &Path, Renderer, CaptureQuality),
    latest: &Latest,
    shutdown: &CaptureStop,
    ready: &mut Option<mpsc::SyncSender<Result<()>>>,
    audio: &Mutex<Audio>,
    input: &Mutex<Vec<Value>>,
    paused: &AtomicBool,
) -> Result<()> {
    let stop = &shutdown.requested;
    let frame_interval = quality.frame_interval();
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    struct Controller<'a> {
        inner: ICoreWebView2Controller,
        exiting: &'a AtomicBool,
        env: &'a ICoreWebView2Environment5,
        exit_token: i64,
        exited: &'a mpsc::Receiver<()>,
    }
    impl Drop for Controller<'_> {
        fn drop(&mut self) {
            let _ = unsafe { self.inner.Close() };
            // Leave time for the temporary profile to be removed before app exit.
            // Normal theme changes can wait longer for WebView2 to release files.
            let grace = if self.exiting.load(Ordering::Relaxed) {
                Duration::from_millis(75)
            } else {
                Duration::from_secs(1)
            };
            let deadline = Instant::now() + grace;
            while Instant::now() < deadline
                && matches!(self.exited.try_recv(), Err(mpsc::TryRecvError::Empty))
            {
                pump();
                thread::sleep(Duration::from_millis(4));
            }
            let _ = unsafe { self.env.remove_BrowserProcessExited(self.exit_token) };
        }
    }

    let profile = tempfile::Builder::new()
        .prefix("codex-switch-web-")
        .tempdir()?;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let _apartment = Apartment;
    let (tx, rx) = mpsc::channel();
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(profile.path().as_os_str()),
            None,
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |status, env| {
                let _ = tx.send((status, env));
                Ok(())
            })),
        )
        .context(super::WebView2Initialization)?;
    }
    let (status, env) = wait(rx, stop).context(super::WebView2Initialization)?;
    status.context(super::WebView2Initialization)?;
    let env = env.context(super::WebView2Initialization)?;
    let exit_env = env
        .cast::<ICoreWebView2Environment5>()
        .context(super::WebView2Initialization)?;
    let (exit_tx, exited) = mpsc::channel();
    let mut exit_token = 0;
    unsafe {
        exit_env.add_BrowserProcessExited(
            &BrowserProcessExitedEventHandler::create(Box::new(move |_, _| {
                let _ = exit_tx.send(());
                Ok(())
            })),
            &mut exit_token,
        )?;
    }
    let (tx, rx) = mpsc::channel();
    unsafe {
        env.CreateCoreWebView2Controller(
            HWND_MESSAGE,
            &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |status, controller| {
                    let _ = tx.send((status, controller));
                    Ok(())
                },
            )),
        )
        .context(super::WebView2Initialization)?;
    }
    let (status, controller) = wait(rx, stop).context(super::WebView2Initialization)?;
    status.context(super::WebView2Initialization)?;
    let controller = Controller {
        inner: controller.context(super::WebView2Initialization)?,
        exiting: &shutdown.exiting,
        env: &exit_env,
        exit_token,
        exited: &exited,
    };
    let core = unsafe {
        controller.inner.SetBounds(RECT {
            right: quality.width as i32,
            bottom: quality.height as i32,
            ..Default::default()
        })?;
        controller.inner.SetIsVisible(true)?;
        let scale = controller
            .inner
            .cast::<ICoreWebView2Controller3>()
            .context(super::WebView2Initialization)?;
        scale.SetShouldDetectMonitorScaleChanges(false)?;
        scale.SetRasterizationScale(1.)?;
        controller
            .inner
            .CoreWebView2()
            .context(super::WebView2Initialization)?
    };
    let failed = std::rc::Rc::new(std::cell::Cell::new(false));
    let mut failure_token = 0;
    unsafe {
        let failed = failed.clone();
        core.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    args.ProcessFailedKind(&mut kind)?;
                    if matches!(
                        kind,
                        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                            | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                    ) {
                        failed.set(true);
                    }
                }
                Ok(())
            })),
            &mut failure_token,
        )?;
    }
    let player = match renderer {
        Renderer::DirectWeb => None,
        Renderer::WebWallGl(kind) => Some(webwallgl::Player::stage(
            kind,
            entry.strip_prefix(project)?,
            &quality,
        )?),
    };
    core.cast::<ICoreWebView2_22>()
        .context(super::WebView2Initialization)?;
    configure(&env, &core, project, player.as_ref(), false)?;
    let mut audio_output = AudioOutput::new(&env, &core)?;
    let mut pointer = Pointer::default();
    let url = match &player {
        Some(player) => player.url.clone(),
        None => project_url(entry.strip_prefix(project)?)?,
    };
    let (tx, rx) = mpsc::channel();
    let mut navigation_token = 0;
    unsafe {
        core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                let mut success = BOOL(0);
                if let Some(args) = args {
                    args.IsSuccess(&mut success)?;
                }
                let _ = tx.send(success.as_bool());
                Ok(())
            })),
            &mut navigation_token,
        )?;
        core.Navigate(&HSTRING::from(url.as_str()))?;
    }
    ensure!(wait(rx, stop)?, "Web wallpaper navigation failed");
    unsafe {
        core.remove_NavigationCompleted(navigation_token)?;
    }
    if player.is_some() {
        webwallgl::wait_for_player(&core, stop)?;
    }

    let (tx, rx) = mpsc::channel();
    let mut token = 0;
    let listener = unsafe { core.GetDevToolsProtocolEventReceiver(w!("Page.screencastFrame"))? };
    let output = latest.clone();
    let mut last = None::<Instant>;
    let mut version = 0;
    unsafe {
        listener.add_DevToolsProtocolEventReceived(
            &DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |sender, args| {
                let (Some(sender), Some(args)) = (sender, args) else {
                    return Ok(());
                };
                let mut data = PWSTR::null();
                args.ParameterObjectAsJson(&mut data)?;
                let data = take_pwstr(data);
                if let Ok(frame) = serde_json::from_str::<Value>(&data) {
                    if let Some(id) = frame["sessionId"].as_u64() {
                        sender.CallDevToolsProtocolMethod(
                            w!("Page.screencastFrameAck"),
                            &HSTRING::from(json!({"sessionId": id}).to_string()),
                            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                                |_, _| Ok(()),
                            )),
                        )?;
                    }
                    if last.is_none_or(|at| at.elapsed() >= frame_interval)
                        && let Some(jpeg) = frame["data"]
                            .as_str()
                            .filter(|s| s.starts_with("/9j/") && s.len() <= MAX_FRAME)
                        && let Ok(mut output) = output.lock()
                    {
                        last = Some(Instant::now());
                        version += 1;
                        *output = Some((version, Arc::from(jpeg)));
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        let options = json!({"format":"jpeg", "quality":quality.jpeg, "maxWidth":quality.width,
            "maxHeight":quality.height, "everyNthFrame":1});
        core.CallDevToolsProtocolMethod(
            w!("Page.startScreencast"),
            &HSTRING::from(options.to_string()),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, _| {
                let _ = tx.send(status);
                Ok(())
            })),
        )?;
    }
    wait(rx, stop)??;
    let mut suspended = false;
    let mut announced = false;
    let started = Instant::now();
    while !stop.load(Ordering::Acquire) {
        pump();
        let events = input
            .lock()
            .map(|mut input| std::mem::take(&mut *input))
            .unwrap_or_default();
        let should_pause = paused.load(Ordering::Relaxed);
        if let Ok(mut value) = audio.lock().map(|value| *value) {
            value.muted |= should_pause;
            audio_output.update(value)?;
        }
        if suspended != should_pause {
            set_suspended(&core, &controller.inner, should_pause, stop)?;
            suspended = should_pause;
        }
        if !suspended {
            for event in events {
                pointer.dispatch(&core, &event, (quality.width, quality.height))?;
            }
        }
        ensure!(
            !failed.get(),
            "WebView2 wallpaper process exited unexpectedly"
        );
        if !announced && latest.lock().is_ok_and(|value| value.is_some()) {
            if let Some(ready) = ready.take() {
                let _ = ready.try_send(Ok(()));
            }
            announced = true;
        }
        ensure!(
            announced || started.elapsed() < Duration::from_secs(6),
            "WebView2 did not return a wallpaper frame"
        );
        thread::sleep(Duration::from_millis(4));
    }
    unsafe {
        listener.remove_DevToolsProtocolEventReceived(token)?;
        core.remove_ProcessFailed(failure_token)?;
    }
    Ok(())
}

fn allowed_url(uri: &str) -> bool {
    allowed_host(uri, HOST)
}

fn allowed_host(uri: &str, host: &str) -> bool {
    reqwest::Url::parse(uri).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some(host)
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

pub(super) fn project_url(relative: &Path) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse("https://wallpaper.test/")?;
    {
        let mut parts = url
            .path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Invalid wallpaper origin"))?;
        parts.pop_if_empty();
        for component in relative {
            parts.push(component.to_str().context("Invalid wallpaper file name")?);
        }
    }
    Ok(url)
}

fn map_folder(
    core: &ICoreWebView2,
    host: &str,
    folder: &Path,
    access: COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND,
) -> Result<()> {
    let folder = folder.to_str().context("Invalid wallpaper folder name")?;
    let folder = if let Some(path) = folder.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{path}")
    } else {
        folder.strip_prefix(r"\\?\").unwrap_or(folder).to_owned()
    };
    unsafe {
        core.cast::<ICoreWebView2_3>()?
            .SetVirtualHostNameToFolderMapping(
                &HSTRING::from(host),
                &HSTRING::from(folder),
                access,
            )?;
    }
    Ok(())
}

fn configure(
    env: &ICoreWebView2Environment,
    core: &ICoreWebView2,
    project: &Path,
    player: Option<&webwallgl::Player>,
    preview: bool,
) -> Result<()> {
    let mut token = 0;
    let has_player = player.is_some();
    unsafe {
        let settings = core.Settings()?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        core.cast::<ICoreWebView2_8>()?.SetIsMuted(true)?;
        core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    let allowed = if has_player {
                        allowed_host(&uri, webwallgl::HOST)
                    } else {
                        allowed_url(&uri)
                    };
                    args.SetCancel(!allowed)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    args.SetCancel(
                        uri != "about:blank"
                            && !allowed_url(&uri)
                            && !(has_player && webwallgl::is_player_blob(&uri)),
                    )?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                    args.PermissionKind(&mut kind)?;
                    if preview && kind == COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY {
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        let uri = take_pwstr(uri);
                        if allowed_url(&uri) || allowed_host(&uri, webwallgl::HOST) {
                            return args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW);
                        }
                    }
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?;
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.cast::<ICoreWebView2_18>()?
            .add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        if let Some(player) = player {
            map_folder(
                core,
                webwallgl::HOST,
                player.directory.path(),
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY,
            )?;
        }
        map_folder(
            core,
            HOST,
            project,
            if has_player {
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW
            } else {
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY
            },
        )?;
        core.cast::<ICoreWebView2_22>()?
            .AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
        let env = env.clone();
        core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Request()?.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    if !allowed_url(&uri)
                        && !(has_player
                            && (allowed_host(&uri, webwallgl::HOST)
                                || webwallgl::is_player_blob(&uri)))
                        && !uri.starts_with("data:")
                        && !uri.starts_with("blob:https://wallpaper.test/")
                    {
                        let response = env.CreateWebResourceResponse(
                            None::<&IStream>,
                            403,
                            w!("Forbidden"),
                            w!(""),
                        )?;
                        args.SetResponse(&response)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_library::quality::WallpaperPerformance;

    #[test]
    #[ignore = "Set CODEX_SWITCH_SCENE_TEST_PROJECT to a downloaded Workshop scene directory"]
    fn headless_scene_renders_a_workshop_package() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let project = std::env::var_os("CODEX_SWITCH_SCENE_TEST_PROJECT")
            .expect("A Workshop scene project directory is required");
        let mut capture = Capture::start(
            std::fs::canonicalize(project).unwrap(),
            Renderer::for_kind(LiveWallpaperKind::Scene),
            Audio::default(),
            WallpaperPerformance::default().capture(LiveWallpaperKind::Scene),
        )
        .unwrap();
        let cutoff = Instant::now() + Duration::from_secs(4);
        loop {
            let (_, jpeg) = capture.latest().unwrap().unwrap();
            let image = image::load_from_memory(&STANDARD.decode(jpeg.as_bytes()).unwrap())
                .unwrap()
                .to_rgb8();
            if image
                .pixels()
                .step_by(103)
                .any(|pixel| pixel.0.iter().any(|channel| *channel > 32))
            {
                break;
            }
            assert!(
                Instant::now() < cutoff,
                "Scene did not produce a visible frame"
            );
            thread::sleep(Duration::from_millis(40));
        }
    }

    #[test]
    #[ignore = "Requires the WebView2 runtime and an interactive Windows session"]
    fn headless_wallpaper_receives_hover_click_and_leave() {
        let fixture = tempfile::tempdir().unwrap();
        std::fs::write(
            fixture.path().join("project.json"),
            r#"{"type":"web","file":"index.html"}"#,
        )
        .unwrap();
        std::fs::write(fixture.path().join("index.html"), r#"<!doctype html><style>
          body { margin: 0; background: #000; }
          #tile { width: 640px; height: 360px; background: #f00; }
          #tile:hover { background: #0f0; }
          #tile.clicked:hover { background: #00f; }
          @keyframes paint { from { transform: translateX(0); } to { transform: translateX(20px); } }
          i { display: block; width: 12px; height: 12px; background: white; animation: paint 1s infinite; }
          </style><div id="tile" onclick="if(event.isTrusted) this.classList.add('clicked')"></div><i></i>"#).unwrap();
        let mut capture = Capture::start(
            std::fs::canonicalize(fixture.path()).unwrap(),
            Renderer::for_kind(LiveWallpaperKind::Web),
            Audio::default(),
            WallpaperPerformance::default().capture(LiveWallpaperKind::Web),
        )
        .unwrap();
        let await_color = |capture: &mut Capture, channel: usize, stage: &str| {
            use base64::{Engine, engine::general_purpose::STANDARD};
            let cutoff = Instant::now() + Duration::from_secs(4);
            loop {
                let (_, jpeg) = capture.latest().unwrap().unwrap();
                let image = image::load_from_memory(&STANDARD.decode(jpeg.as_bytes()).unwrap())
                    .unwrap()
                    .to_rgb8();
                let color = image.get_pixel(100, 100).0;
                if color[channel] > 220
                    && color
                        .iter()
                        .enumerate()
                        .all(|(i, value)| i == channel || *value < 30)
                {
                    break;
                }
                assert!(
                    Instant::now() < cutoff,
                    "{stage}: expected color channel {channel}, got {color:?}"
                );
                thread::sleep(Duration::from_millis(30));
            }
        };
        await_color(&mut capture, 0, "initial");
        capture.input(json!([{"type":"move","x":0.25,"y":0.25}]));
        await_color(&mut capture, 1, "hover");
        capture.input(json!([
            {"type":"down","x":0.25,"y":0.25,"button":0,"clicks":1},
            {"type":"up","x":0.25,"y":0.25,"button":0,"clicks":1}
        ]));
        await_color(&mut capture, 2, "click");
        capture.input(json!([{"type":"move","x":0.9,"y":0.9}]));
        await_color(&mut capture, 0, "move within iframe");
        capture.input(json!([{"type":"move","x":0.25,"y":0.25}]));
        await_color(&mut capture, 2, "hover again");
        capture.input(json!([{"type":"reset"}]));
        await_color(&mut capture, 0, "leave iframe");
    }

    #[test]
    #[ignore = "Requires the WebView2 runtime and an interactive Windows session"]
    fn headless_capture_delivers_changing_frames() {
        assert_headless_capture_delivers_changing_frames(Renderer::for_kind(
            LiveWallpaperKind::Web,
        ));
    }

    #[test]
    #[ignore = "Requires the WebView2 runtime and an interactive Windows session"]
    fn headless_legacy_web_capture_delivers_changing_frames() {
        assert_headless_capture_delivers_changing_frames(Renderer::DirectWeb);
    }

    fn assert_headless_capture_delivers_changing_frames(renderer: Renderer) {
        let fixture = tempfile::tempdir().unwrap();
        let project = if let Some(project) = std::env::var_os("CODEX_SWITCH_WEB_TEST_PROJECT") {
            PathBuf::from(project)
        } else {
            std::fs::write(
                fixture.path().join("project.json"),
                r#"{"type":"web","file":"index.html"}"#,
            )
            .unwrap();
            std::fs::write(
                fixture.path().join("index.html"),
                r#"<!doctype html><i></i><script src="theme.js"></script>"#,
            )
            .unwrap();
            std::fs::write(fixture.path().join("theme.js"), r#"document.querySelector('i').animate(
                [{transform:'translateX(0)'},{transform:'translateX(800px)'}],{duration:1000,iterations:Infinity});
                document.querySelector('i').style.cssText='display:block;background:#246;width:100px;height:100px';"#).unwrap();
            fixture.path().to_owned()
        };
        let mut capture = Capture::start(
            std::fs::canonicalize(project).unwrap(),
            renderer,
            Audio::default(),
            WallpaperPerformance::default().capture(match renderer {
                Renderer::WebWallGl(LiveWallpaperKind::Scene) => LiveWallpaperKind::Scene,
                _ => LiveWallpaperKind::Web,
            }),
        )
        .unwrap();
        let first = capture.latest().unwrap().unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut newest = first.clone();
        let mut changes = 0;
        while Instant::now() < deadline {
            if let Some((version, jpeg)) = capture.latest().unwrap()
                && version != newest.0
            {
                if jpeg != newest.1 {
                    changes += 1;
                }
                newest = (version, jpeg);
            }
            thread::sleep(Duration::from_millis(10));
        }
        let delivered = newest.0 - first.0;
        eprintln!("3 s: {delivered} captured frames, {changes} changing frames");
        assert!(
            delivered >= 20 && changes >= 15,
            "No continuous animated output"
        );
        assert!(
            delivered <= 93,
            "Capture exceeded the 30 FPS forwarding cap"
        );
    }
}
