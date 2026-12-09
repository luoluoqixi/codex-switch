use super::*;
use crate::targets::codex::themes::web_wallpaper::preview::{Page, Preview};
use std::{cell::Cell, rc::Rc, sync::OnceLock};
use windows::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow},
    System::LibraryLoader::GetModuleHandleW,
    UI::Input::KeyboardAndMouse::VK_ESCAPE,
    UI::WindowsAndMessaging::{
        CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_STYLE, GWLP_USERDATA,
        GetClientRect, GetForegroundWindow, GetWindowLongPtrW, GetWindowPlacement, IDC_ARROW,
        IsWindow, LoadCursorW, PostMessageW, RegisterClassW, SIZE_MINIMIZED, SW_SHOW,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW,
        SetWindowPlacement, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WINDOWPLACEMENT, WM_APP,
        WM_MOVE, WM_SIZE, WNDCLASSW, WS_CLIPCHILDREN, WS_MAXIMIZE, WS_OVERLAPPEDWINDOW,
    },
};

const WINDOW_CLASS: PCWSTR = w!("CodexSwitchMediaPreview");
const PREVIEW_FULLSCREEN: u32 = WM_APP + 1;

pub(crate) fn open(preview: Preview, title: &str, stop: &AtomicBool) -> Result<()> {
    run(
        preview,
        title,
        stop,
        #[cfg(test)]
        None,
    )
}

#[cfg(test)]
type Inspect =
    fn(HWND, &ICoreWebView2, &AtomicBool, Option<(&mut AudioOutput, &Cell<Audio>)>) -> Result<()>;

fn run(
    preview: Preview,
    title: &str,
    stop: &AtomicBool,
    #[cfg(test)] inspect: Option<Inspect>,
) -> Result<()> {
    let Preview::Page(Page {
        assets,
        project,
        url,
        live,
    }) = preview;
    let player = webwallgl::Player {
        directory: assets,
        url,
    };
    let video = player.url.query_pairs().any(|(key, _)| key == "video");
    let profile = tempfile::tempdir()?;
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _apartment = Apartment;
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();
    if live || video {
        // A dedicated preview starts playback with sound before the first click.
        unsafe {
            options
                .SetAdditionalBrowserArguments(w!("--autoplay-policy=no-user-gesture-required"))?
        };
    }
    let (tx, rx) = mpsc::channel();
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(profile.path().as_os_str()),
            &options,
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |status, env| {
                let _ = tx.send((status, env));
                Ok(())
            })),
        )?;
    }
    let (status, env) =
        wait(rx, stop).context(crate::targets::codex::themes::WebView2Initialization)?;
    status.context(crate::targets::codex::themes::WebView2Initialization)?;
    let env = env.context(crate::targets::codex::themes::WebView2Initialization)?;
    let window = PreviewWindow::new(title)?;
    let (tx, rx) = mpsc::channel();
    unsafe {
        env.CreateCoreWebView2Controller(
            window.0,
            &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |status, value| {
                    let _ = tx.send((status, value));
                    Ok(())
                },
            )),
        )?;
    }
    let (status, controller) = wait(rx, stop)?;
    status?;
    let controller = Controller::attach(
        &window,
        controller.context("Missing preview controller")?,
        live,
    );
    let core = unsafe { controller.data.controller.CoreWebView2()? };
    let root = project
        .as_deref()
        .unwrap_or_else(|| player.directory.path());
    configure(&env, &core, root, Some(&player), true)?;
    let initial_audio = Audio {
        muted: false,
        volume: 100,
    };
    let audio = Rc::new(Cell::new(initial_audio));
    if live {
        receive_controls(&core, player.url.as_str(), window.0, audio.clone())?;
        controller.bind_fullscreen_escape()?;
    } else if video {
        follow_video_fullscreen(&core, window.0)?;
    }
    let mut audio_output = if live {
        let mut output = AudioOutput::new(&env, &core)?;
        output.update(initial_audio)?;
        Some(output)
    } else {
        // The HTML video manages its own mute and volume.
        unsafe { core.cast::<ICoreWebView2_8>()?.SetIsMuted(false)? };
        None
    };

    unsafe {
        resize_controller(window.0, &controller.data.controller)?;
        core.Navigate(&HSTRING::from(player.url.as_str()))?;
        controller.data.controller.SetIsVisible(true)?;
        let _ = ShowWindow(window.0, SW_SHOW);
    }
    #[cfg(test)]
    if let Some(inspect) = inspect {
        inspect(
            window.0,
            &core,
            stop,
            audio_output.as_mut().map(|output| (output, audio.as_ref())),
        )
        .with_context(|| format!("Inspecting {title}"))?;
        return tests::verify_window_frame(window.0, &controller.data.controller);
    }
    while !stop.load(Ordering::Relaxed) {
        pump();
        if !unsafe { IsWindow(Some(window.0)).as_bool() } {
            break;
        }
        if let Some(output) = &mut audio_output {
            output.update(audio.get())?;
        }
        thread::sleep(Duration::from_millis(16));
    }
    Ok(())
}

fn receive_controls(
    core: &ICoreWebView2,
    url: &str,
    hwnd: HWND,
    audio: Rc<Cell<Audio>>,
) -> Result<()> {
    let url = url.to_owned();
    unsafe {
        core.Settings()?.SetIsWebMessageEnabled(true)?;
        core.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut source = PWSTR::null();
                args.Source(&mut source)?;
                if take_pwstr(source) != url || !IsWindow(Some(hwnd)).as_bool() {
                    return Ok(());
                }
                let mut message = PWSTR::null();
                args.WebMessageAsJson(&mut message)?;
                let Ok(data) = serde_json::from_str::<Value>(&take_pwstr(message)) else {
                    return Ok(());
                };
                if let Some(fullscreen) = data.as_bool() {
                    // Resize after the WebView2 callback has returned.
                    PostMessageW(
                        Some(hwnd),
                        PREVIEW_FULLSCREEN,
                        WPARAM(fullscreen as usize),
                        LPARAM(0),
                    )?;
                } else if let (Some(muted), Some(volume)) =
                    (data["muted"].as_bool(), data["volume"].as_u64())
                    && volume <= 100
                {
                    audio.set(Audio {
                        muted,
                        volume: volume as u8,
                    });
                }
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}

fn follow_video_fullscreen(core: &ICoreWebView2, hwnd: HWND) -> Result<()> {
    unsafe {
        core.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender
                    && IsWindow(Some(hwnd)).as_bool()
                {
                    let mut fullscreen = BOOL::default();
                    sender.ContainsFullScreenElement(&mut fullscreen)?;
                    PostMessageW(
                        Some(hwnd),
                        PREVIEW_FULLSCREEN,
                        WPARAM(fullscreen.as_bool() as usize),
                        LPARAM(0),
                    )?;
                }
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct WindowedFrame {
    style: isize,
    placement: WINDOWPLACEMENT,
}

impl WindowedFrame {
    fn read(hwnd: HWND) -> windows::core::Result<Self> {
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        unsafe {
            GetWindowPlacement(hwnd, &mut placement)?;
            Ok(Self {
                style: GetWindowLongPtrW(hwnd, GWL_STYLE),
                placement,
            })
        }
    }

    fn enter_fullscreen(self, hwnd: HWND) -> windows::core::Result<()> {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
            GetMonitorInfoW(monitor, &mut info).ok()?;
            let area = info.rcMonitor;
            let style = self.style & !((WS_OVERLAPPEDWINDOW | WS_MAXIMIZE).0 as isize);
            SetWindowLongPtrW(hwnd, GWL_STYLE, style);
            if let Err(error) = SetWindowPos(
                hwnd,
                None,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
            ) {
                let _ = self.restore(hwnd);
                return Err(error);
            }
        }
        Ok(())
    }

    fn restore(self, hwnd: HWND) -> windows::core::Result<()> {
        unsafe {
            // SetWindowPlacement restores the maximized state itself.
            SetWindowLongPtrW(hwnd, GWL_STYLE, self.style & !(WS_MAXIMIZE.0 as isize));
            SetWindowPlacement(hwnd, &self.placement)?;
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
    }
}

struct PreviewWindow(HWND);

impl PreviewWindow {
    fn new(title: &str) -> Result<Self> {
        let instance = HINSTANCE(unsafe { GetModuleHandleW(PCWSTR::null())? }.0);
        register_window_class(instance)?;
        let (x, y, width, height) = initial_window_bounds();
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                WINDOW_CLASS,
                &HSTRING::from(title),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                x,
                y,
                width,
                height,
                None,
                None,
                Some(instance),
                None,
            )?
        };
        Ok(Self(hwnd))
    }
}

impl Drop for PreviewWindow {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.0)).as_bool() {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

fn initial_window_bounds() -> (i32, i32, i32, i32) {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let valid = unsafe {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    if !valid {
        use windows::Win32::UI::WindowsAndMessaging::CW_USEDEFAULT;
        return (CW_USEDEFAULT, CW_USEDEFAULT, 1200, 800);
    }
    let area = info.rcWork;
    let (available_width, available_height) = (area.right - area.left, area.bottom - area.top);
    let (width, height) = (available_width * 4 / 5, available_height * 4 / 5);
    (
        area.left + (available_width - width) / 2,
        area.top + (available_height - height) / 2,
        width,
        height,
    )
}

fn register_window_class(instance: HINSTANCE) -> Result<()> {
    static REGISTERED: OnceLock<windows::core::Result<()>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| unsafe {
            let cursor = LoadCursorW(None, IDC_ARROW)?;
            let class = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: cursor,
                lpszClassName: WINDOW_CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(windows::core::Error::from_thread());
            }
            Ok(())
        })
        .clone()?;
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if matches!(message, WM_SIZE | WM_MOVE | PREVIEW_FULLSCREEN) {
        let data =
            unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowData).as_ref() };
        if let Some(data) = data {
            if message == PREVIEW_FULLSCREEN {
                if let Err(error) = data.fullscreen(hwnd, wparam.0 != 0) {
                    crate::log_warn!("preview fullscreen failed: {error}");
                }
                return LRESULT(0);
            }
            if message == WM_MOVE {
                let _ = unsafe { data.controller.NotifyParentWindowPositionChanged() };
            } else if wparam.0 != SIZE_MINIMIZED as usize {
                let _ = resize_controller(hwnd, &data.controller);
            }
        }
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn resize_controller(hwnd: HWND, controller: &ICoreWebView2Controller) -> Result<()> {
    let mut bounds = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut bounds)?;
        if bounds.right > 0 && bounds.bottom > 0 {
            controller.SetBounds(bounds)?;
        }
    }
    Ok(())
}

struct Controller<'a> {
    data: Box<WindowData>,
    window: &'a PreviewWindow,
}

struct WindowData {
    controller: ICoreWebView2Controller,
    windowed: Cell<Option<WindowedFrame>>,
    live: bool,
}

impl WindowData {
    fn fullscreen(&self, hwnd: HWND, enabled: bool) -> windows::core::Result<()> {
        match (enabled, self.windowed.get()) {
            (true, None) => {
                let frame = WindowedFrame::read(hwnd)?;
                frame.enter_fullscreen(hwnd)?;
                self.windowed.set(Some(frame));
            }
            (false, Some(frame)) => {
                frame.restore(hwnd)?;
                self.windowed.set(None);
            }
            _ => {}
        }
        if self.live {
            unsafe {
                self.controller.CoreWebView2()?.PostWebMessageAsJson(
                    if self.windowed.get().is_some() {
                        w!("true")
                    } else {
                        w!("false")
                    },
                )?;
            }
        }
        Ok(())
    }
}

impl<'a> Controller<'a> {
    fn attach(window: &'a PreviewWindow, inner: ICoreWebView2Controller, live: bool) -> Self {
        let data = Box::new(WindowData {
            controller: inner,
            windowed: Cell::new(None),
            live,
        });
        // The window procedure borrows the boxed state until Drop clears the pointer.
        unsafe {
            SetWindowLongPtrW(
                window.0,
                GWLP_USERDATA,
                &*data as *const WindowData as isize,
            )
        };
        Self { data, window }
    }

    fn bind_fullscreen_escape(&self) -> Result<()> {
        let hwnd = self.window.0;
        unsafe {
            self.data.controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut key = 0;
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    args.VirtualKey(&mut key)?;
                    args.KeyEventKind(&mut kind)?;
                    if key == u32::from(VK_ESCAPE.0) && kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    {
                        let data =
                            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowData).as_ref();
                        if data.is_some_and(|data| data.windowed.get().is_some()) {
                            args.SetHandled(true)?;
                            PostMessageW(Some(hwnd), PREVIEW_FULLSCREEN, WPARAM(0), LPARAM(0))?;
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
        }
        Ok(())
    }
}

impl Drop for Controller<'_> {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.window.0)).as_bool() {
                SetWindowLongPtrW(self.window.0, GWLP_USERDATA, 0);
            }
            let _ = self.data.controller.Close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        media_library::ThemePreview, targets::codex::themes::web_wallpaper::preview::Source,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, GetWindowRect, HTCAPTION, HTRIGHT, IsIconic, IsZoomed, SC_CLOSE,
        SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, SM_CYCAPTION, SM_CYSIZEFRAME, SW_MAXIMIZE,
        SW_RESTORE, SendMessageW, WM_NCHITTEST, WM_SYSCOMMAND,
    };

    pub(super) fn verify_window_frame(
        hwnd: HWND,
        controller: &ICoreWebView2Controller,
    ) -> Result<()> {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut rect)? };
        let hit_test = |x, y| {
            let position = LPARAM(((y as u16 as u32) << 16 | x as u16 as u32) as isize);
            unsafe { SendMessageW(hwnd, WM_NCHITTEST, None, Some(position)) }.0 as u32
        };
        let system = |command: u32| {
            unsafe { SendMessageW(hwnd, WM_SYSCOMMAND, Some(WPARAM(command as usize)), None) };
        };
        let caption_y = rect.top
            + unsafe { GetSystemMetrics(SM_CYSIZEFRAME) + GetSystemMetrics(SM_CYCAPTION) / 2 };
        assert_eq!(hit_test((rect.left + rect.right) / 2, caption_y), HTCAPTION);
        assert_eq!(
            hit_test(rect.right - 2, (rect.top + rect.bottom) / 2),
            HTRIGHT
        );
        system(SC_MAXIMIZE);
        assert!(unsafe { IsZoomed(hwnd).as_bool() });
        system(SC_RESTORE);
        assert!(!unsafe { IsZoomed(hwnd).as_bool() });
        system(SC_MINIMIZE);
        assert!(unsafe { IsIconic(hwnd).as_bool() });
        system(SC_RESTORE);
        assert!(!unsafe { IsIconic(hwnd).as_bool() });
        let mut client = RECT::default();
        let mut surface = RECT::default();
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                rect.left + 8,
                rect.top + 8,
                (rect.right - rect.left) * 3 / 4,
                (rect.bottom - rect.top) * 3 / 4,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
            GetClientRect(hwnd, &mut client)?;
            controller.Bounds(&mut surface)?;
        }
        assert_eq!(surface, client);
        system(SC_CLOSE);
        assert!(!unsafe { IsWindow(Some(hwnd)).as_bool() });
        Ok(())
    }

    fn evaluate(core: &ICoreWebView2, stop: &AtomicBool, script: &str) -> Result<Value> {
        let (send, receive) = mpsc::channel();
        unsafe {
            core.ExecuteScript(
                &HSTRING::from(script),
                &ExecuteScriptCompletedHandler::create(Box::new(move |status, value| {
                    let _ = send.send((status, value));
                    Ok(())
                })),
            )?;
        }
        let (status, value) = wait(receive, stop)?;
        status?;
        Ok(serde_json::from_str(&value)?)
    }

    fn wait_for(core: &ICoreWebView2, stop: &AtomicBool, script: &str) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(24);
        loop {
            let value = evaluate(core, stop, script)?;
            if value == true {
                return Ok(());
            }
            ensure!(
                value.is_boolean() || value.is_null(),
                "Preview failed: {value}"
            );
            ensure!(
                Instant::now() < deadline,
                "Preview did not reach the expected state: {script}"
            );
            thread::sleep(Duration::from_millis(35));
        }
    }

    fn verify_fullscreen(hwnd: HWND, core: &ICoreWebView2, stop: &AtomicBool) -> Result<()> {
        let bounds = || -> Result<RECT> {
            let mut rect = RECT::default();
            unsafe { GetWindowRect(hwnd, &mut rect)? };
            Ok(rect)
        };
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY),
                &mut monitor,
            )
            .ok()?;
        }
        for maximized in [false, true] {
            if maximized {
                let _ = unsafe { ShowWindow(hwnd, SW_MAXIMIZE) };
            }
            let before = bounds()?;
            let frame = WindowedFrame::read(hwnd)?;
            evaluate(core, stop, "document.querySelector('#fullscreen').click();")?;
            wait_for(
                core,
                stop,
                "!document.querySelector('#exit-fullscreen').hasAttribute('hidden')",
            )
            .with_context(|| format!("Entering fullscreen from maximized={maximized}"))?;
            assert_eq!(bounds()?, monitor.rcMonitor);
            assert_eq!(
                unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } & WS_OVERLAPPEDWINDOW.0 as isize,
                0
            );
            evaluate(
                core,
                stop,
                if maximized {
                    "document.querySelector('#fullscreen').click();"
                } else {
                    "window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));"
                },
            )?;
            wait_for(
                core,
                stop,
                "!document.querySelector('#enter-fullscreen').hasAttribute('hidden')",
            )?;
            assert_eq!(bounds()?, before);
            let restored = WindowedFrame::read(hwnd)?;
            assert_eq!(restored.style, frame.style);
            assert_eq!(
                restored.placement.rcNormalPosition,
                frame.placement.rcNormalPosition
            );
            assert_eq!(unsafe { IsZoomed(hwnd).as_bool() }, maximized);
        }
        let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
        Ok(())
    }

    #[test]
    #[ignore = "Set CODEX_SWITCH_SCENE_TEST_PROJECT to a Workshop scene with audible sound"]
    fn visible_scene_plays_workshop_audio() -> Result<()> {
        let scene =
            std::env::var_os("CODEX_SWITCH_SCENE_TEST_PROJECT").context("Missing audio Scene")?;
        run(
            Source::Live(scene.into(), LiveWallpaperKind::Scene).prepare()?,
            "Scene audio preview",
            &AtomicBool::new(false),
            Some(|_, core, stop, output| {
                wait_for(
                    core,
                    stop,
                    "globalThis.wallpaperStartResult?.error || !!globalThis.wallpaperStartResult?.ready",
                )?;
                let (output, audio) = output.context("Missing preview audio output")?;
                let deadline = Instant::now() + Duration::from_secs(8);
                loop {
                    pump();
                    output.update(audio.get())?;
                    if output.audible_peak() > 0.001 {
                        return Ok(());
                    }
                    ensure!(
                        Instant::now() < deadline,
                        "Scene produced no measurable audio at its Windows audio session"
                    );
                    thread::sleep(Duration::from_millis(35));
                }
            }),
        )
    }

    #[test]
    #[ignore = "Requires WebView2 and CODEX_SWITCH_PREVIEW_TEST_VIDEO with audio; optionally set CODEX_SWITCH_SCENE_TEST_PROJECT"]
    fn visible_previews_display_media_and_control_playback() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let image = fixture.path().join("test.png");
        image::RgbImage::from_pixel(32, 32, image::Rgb([18, 38, 220])).save(&image)?;
        let video = std::env::var_os("CODEX_SWITCH_PREVIEW_TEST_VIDEO")
            .context("Supply a short playable video")?;
        // Check that the project manifest, rather than the directory name, selects the video.
        let workshop = fixture.path().join("workshop");
        std::fs::create_dir(&workshop)?;
        let name = Path::new(&video)
            .file_name()
            .context("Missing sample video name")?;
        std::fs::copy(&video, workshop.join(name))?;
        std::fs::write(
            workshop.join("project.json"),
            json!({"type":"video","file":name.to_string_lossy()}).to_string(),
        )?;
        let web = fixture.path().join("web");
        std::fs::create_dir(&web)?;
        std::fs::write(
            web.join("project.json"),
            r#"{"type":"web","file":"index.html"}"#,
        )?;
        std::fs::write(
            web.join("index.html"),
            "<!doctype html><body style='background:#48f'>Preview</body>",
        )?;

        let stop = AtomicBool::new(false);
        run(
            Source::Image(ThemePreview::from_file(image)).prepare()?,
            "Image preview",
            &stop,
            Some(|_, core, stop, _| {
                wait_for(
                    core,
                    stop,
                    "document.querySelector('img')?.naturalWidth === 32 && document.querySelector('#status').hidden",
                )?;
                evaluate(
                    core,
                    stop,
                    r#"(() => {
                    const stage = document.querySelector('#wallpaper');
                    const rect = stage.getBoundingClientRect();
                    stage.dispatchEvent(new WheelEvent('wheel', { deltaY: -120, clientX: rect.width * .6, clientY: rect.height * .6, cancelable: true }));
                })()"#,
                )?;
                wait_for(
                    core,
                    stop,
                    "new DOMMatrix(getComputedStyle(document.querySelector('img')).transform).a > 1.2",
                )?;
                evaluate(
                    core,
                    stop,
                    "document.querySelector('#wallpaper').dispatchEvent(new MouseEvent('dblclick'));",
                )?;
                wait_for(
                    core,
                    stop,
                    "new DOMMatrix(getComputedStyle(document.querySelector('img')).transform).isIdentity",
                )
            }),
        )?;
        let video_check: Inspect = |_, core, stop, _| {
            wait_for(
                core,
                stop,
                r#"(() => {
                const video = document.querySelector('video');
                return video?.error?.message || !!(video?.videoWidth && !video.muted && video.controls
                    && video.webkitAudioDecodedByteCount > 0 && document.querySelector('#preview-controls').hidden
                    && !video.controlsList.contains('nofullscreen')
                    && Number.isFinite(video.duration) && !video.paused && video.currentTime > 0);
            })()"#,
            )?;
            let mut muted = BOOL::default();
            unsafe { core.cast::<ICoreWebView2_8>()?.IsMuted(&mut muted)? };
            assert!(!muted.as_bool());
            evaluate(
                core,
                stop,
                "const v = document.querySelector('video'); v.pause(); v.currentTime = v.duration / 2; v.volume = .4; v.muted = false;",
            )?;
            wait_for(
                core,
                stop,
                "v.paused && !v.seeking && Math.abs(v.currentTime - v.duration / 2) < .1 && v.volume === .4 && !v.muted",
            )
        };
        run(
            Source::Video(video.into()).prepare()?,
            "Video preview",
            &stop,
            Some(video_check),
        )?;
        run(
            Source::WorkshopVideo(workshop).prepare()?,
            "Workshop video preview",
            &stop,
            Some(video_check),
        )?;
        let live: Inspect = |hwnd, core, stop, _| {
            wait_for(
                core,
                stop,
                "globalThis.wallpaperStartResult?.error || !!(globalThis.wallpaperStartResult?.ready && document.querySelector('#status').hidden && !document.querySelector('#playback').disabled)",
            )?;
            evaluate(
                core,
                stop,
                "const icon = id => getComputedStyle(document.getElementById(id)).display !== 'none';",
            )?;
            wait_for(
                core,
                stop,
                "!icon('play') && icon('pause') && icon('volume-on') && !icon('volume-off')",
            )?;
            evaluate(
                core,
                stop,
                "document.querySelector('#playback').click(); document.querySelector('#sound').click();",
            )?;
            wait_for(
                core,
                stop,
                "wallpaperPlayer.paused && icon('play') && !icon('pause') && !icon('volume-on') && icon('volume-off')",
            )?;
            evaluate(
                core,
                stop,
                "document.querySelector('#playback').click(); const range = document.querySelector('#volume'); range.value = 40; range.dispatchEvent(new Event('input'));",
            )?;
            wait_for(
                core,
                stop,
                "!wallpaperPlayer.paused && !icon('play') && icon('pause') && icon('volume-on') && !icon('volume-off') && range.value === '40'",
            )?;
            evaluate(
                core,
                stop,
                "range.value = 0; range.dispatchEvent(new Event('input'));",
            )?;
            wait_for(core, stop, "!icon('volume-on') && icon('volume-off')")?;
            evaluate(core, stop, "document.querySelector('#sound').click();")?;
            wait_for(
                core,
                stop,
                "icon('volume-on') && !icon('volume-off') && range.value === '40'",
            )?;
            verify_fullscreen(hwnd, core, stop)
        };
        run(
            Source::Live(web, LiveWallpaperKind::Web).prepare()?,
            "Web preview",
            &stop,
            Some(live),
        )?;
        if let Some(scene) = std::env::var_os("CODEX_SWITCH_SCENE_TEST_PROJECT") {
            run(
                Source::Live(scene.into(), LiveWallpaperKind::Scene).prepare()?,
                "Scene preview",
                &stop,
                Some(live),
            )?;
        }
        Ok(())
    }
}
