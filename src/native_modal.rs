//! Parent-scoped native modality. Keep it separate from operation_pending so
//! the auxiliary window can still save, prompt, and close normally.
use anyhow::Result;
use gpui_kit::*;

struct ModalSession {
    parent: AnyWindowHandle,
    child: AnyWindowHandle,
    _native: platform::ModalParent,
}

struct ModalWindows {
    session: Option<ModalSession>,
    _closed: Subscription,
}
impl Global for ModalWindows {}

pub(crate) fn active(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<ModalWindows>()?
        .session
        .as_ref()
        .map(|session| session.child)
}

// Called outside entity updates: activation can synchronously draw either view.
pub(crate) fn activate(cx: &mut App) -> bool {
    let Some(child) = active(cx) else {
        return false;
    };
    if cx
        .update_window(child, |_, window, _| window.activate_window())
        .is_ok()
    {
        return true;
    }
    release(child, cx);
    false
}

pub(crate) fn attach(parent: AnyWindowHandle, child: AnyWindowHandle, cx: &mut App) -> Result<()> {
    anyhow::ensure!(active(cx).is_none(), "A modal window is already open");
    let parent_native = cx.update_window(parent, |_, window, _| platform::handle(window))??;
    let child_native = cx.update_window(child, |_, window, _| platform::handle(window))??;
    let native = platform::ModalParent::attach(parent_native, child_native)?;
    if cx.try_global::<ModalWindows>().is_none() {
        // This also handles programmatic removal and unexpected native closure,
        // which do not necessarily invoke on_window_should_close.
        let closed = cx.on_window_closed(|cx, id| {
            let Some(session) = cx
                .try_global::<ModalWindows>()
                .and_then(|state| state.session.as_ref())
            else {
                return;
            };
            let child = session.child;
            if id == child.window_id() {
                release(child, cx);
            } else if id == session.parent.window_id() {
                // The parent normally cannot close while disabled. If it is
                // removed by application code, do not leave an orphan dialog.
                let session = cx.global_mut::<ModalWindows>().session.take();
                drop(session);
                cx.defer(move |cx| {
                    let _ = cx.update_window(child, |_, window, _| window.remove_window());
                });
            }
        });
        cx.set_global(ModalWindows {
            session: None,
            _closed: closed,
        });
    }
    cx.global_mut::<ModalWindows>().session = Some(ModalSession {
        parent,
        child,
        _native: native,
    });
    Ok(())
}

pub(crate) fn release(child: AnyWindowHandle, cx: &mut App) {
    if active(cx) != Some(child) {
        return;
    }
    let session = cx.global_mut::<ModalWindows>().session.take().unwrap();
    let parent = session.parent;
    // Restore native input before destroying the dialog so Windows can return
    // activation to its owner. Drop outside the global borrow (native messages
    // can synchronously re-enter GPUI).
    drop(session);
    cx.defer(move |cx| {
        let _ = cx.update_window(parent, |_, window, _| window.activate_window());
    });
}

#[cfg(target_os = "windows")]
mod platform {
    use anyhow::{Context as _, Result, ensure};
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{
        Foundation::{GetLastError, HWND, SetLastError, WIN32_ERROR},
        UI::{
            Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled},
            WindowsAndMessaging::{
                GWLP_HWNDPARENT, GetWindowLongPtrW, IsWindow, SetWindowLongPtrW,
            },
        },
    };

    pub(super) fn handle(window: &Window) -> Result<HWND> {
        let handle = HasWindowHandle::window_handle(window)
            .map_err(|error| anyhow::anyhow!("Could not get the native window handle: {error}"))?;
        match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Ok(HWND(handle.hwnd.get() as *mut _)),
            _ => anyhow::bail!("Expected a Win32 window"),
        }
    }

    pub(super) struct ModalParent {
        parent: HWND,
        child: HWND,
        previous_owner: isize,
        restore_input: bool,
    }

    impl ModalParent {
        pub(super) fn attach(parent: HWND, child: HWND) -> Result<Self> {
            // Both handles are live GPUI windows on the foreground thread. An
            // owned top-level window stays above its parent without becoming a
            // topmost window over unrelated applications.
            unsafe {
                ensure!(parent != child && IsWindow(Some(parent)).as_bool());
                ensure!(IsWindow(Some(child)).as_bool());
                SetLastError(WIN32_ERROR(0));
                let previous_owner = SetWindowLongPtrW(child, GWLP_HWNDPARENT, parent.0 as isize);
                if previous_owner == 0 && GetLastError() != WIN32_ERROR(0) {
                    return Err(windows::core::Error::from_thread())
                        .context("Could not set the modal window owner");
                }
                let restore_input = IsWindowEnabled(parent).as_bool();
                let guard = Self {
                    parent,
                    child,
                    previous_owner,
                    restore_input,
                };
                let _ = EnableWindow(parent, false);
                ensure!(
                    !IsWindowEnabled(parent).as_bool(),
                    "Could not disable the parent window"
                );
                Ok(guard)
            }
        }
    }

    impl Drop for ModalParent {
        fn drop(&mut self) {
            unsafe {
                if self.restore_input && IsWindow(Some(self.parent)).as_bool() {
                    let _ = EnableWindow(self.parent, true);
                }
                if IsWindow(Some(self.child)).as_bool()
                    && GetWindowLongPtrW(self.child, GWLP_HWNDPARENT) == self.parent.0 as isize
                {
                    SetWindowLongPtrW(self.child, GWLP_HWNDPARENT, self.previous_owner);
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::ModalParent;
        use windows::{
            Win32::{
                Foundation::HWND,
                UI::{
                    Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled},
                    WindowsAndMessaging::{
                        CreateWindowExW, DestroyWindow, GWLP_HWNDPARENT, GetWindowLongPtrW,
                        WINDOW_EX_STYLE, WS_OVERLAPPED,
                    },
                },
            },
            core::w,
        };

        struct TestWindow(HWND);

        impl TestWindow {
            fn new() -> Self {
                // Hidden windows created on this test thread, never the user's UI.
                Self(unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        w!("STATIC"),
                        w!("modal lifecycle test"),
                        WS_OVERLAPPED,
                        0,
                        0,
                        100,
                        100,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap()
                })
            }
        }

        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe { DestroyWindow(self.0).unwrap() };
            }
        }

        #[test]
        fn modal_guard_restores_input_and_previous_owner() {
            let parent = TestWindow::new();
            let child = TestWindow::new();
            for _ in 0..2 {
                let guard = ModalParent::attach(parent.0, child.0).unwrap();
                unsafe {
                    assert!(!IsWindowEnabled(parent.0).as_bool());
                    assert!(IsWindowEnabled(child.0).as_bool());
                    assert_eq!(
                        GetWindowLongPtrW(child.0, GWLP_HWNDPARENT),
                        parent.0.0 as isize
                    );
                }
                drop(guard);
                unsafe {
                    assert!(IsWindowEnabled(parent.0).as_bool());
                    assert_eq!(GetWindowLongPtrW(child.0, GWLP_HWNDPARENT), 0);
                }
            }
        }

        #[test]
        fn closing_modal_does_not_enable_a_previously_disabled_parent() {
            let parent = TestWindow::new();
            let child = TestWindow::new();
            let _ = unsafe { EnableWindow(parent.0, false) };
            drop(ModalParent::attach(parent.0, child.0).unwrap());
            assert!(!unsafe { IsWindowEnabled(parent.0) }.as_bool());
        }

        #[test]
        fn failed_attachment_leaves_parent_interactive() {
            let parent = TestWindow::new();
            assert!(ModalParent::attach(parent.0, HWND::default()).is_err());
            assert!(unsafe { IsWindowEnabled(parent.0) }.as_bool());
            assert_eq!(unsafe { GetWindowLongPtrW(parent.0, GWLP_HWNDPARENT) }, 0);
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use anyhow::{Context as _, Result, ensure};
    use gpui_kit::Window;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSView, NSWindow};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub(super) fn handle(window: &Window) -> Result<Retained<NSWindow>> {
        let handle = HasWindowHandle::window_handle(window)
            .map_err(|error| anyhow::anyhow!("Could not get the native window handle: {error}"))?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            anyhow::bail!("Expected an AppKit window");
        };
        // GPUI supplies a live NSView on the main thread; retain its NSWindow
        // for the sheet lifecycle, including unexpected programmatic removal.
        unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() }
            .window()
            .context("Could not find the AppKit parent window")
    }

    pub(super) struct ModalParent {
        parent: Retained<NSWindow>,
        child: Retained<NSWindow>,
    }

    impl ModalParent {
        pub(super) fn attach(
            parent: Retained<NSWindow>,
            child: Retained<NSWindow>,
        ) -> Result<Self> {
            ensure!(parent != child && child.sheetParent().is_none());
            parent.beginSheet_completionHandler(&child, None);
            Ok(Self { parent, child })
        }
    }

    impl Drop for ModalParent {
        fn drop(&mut self) {
            self.parent.endSheet(&self.child);
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod platform {
    use anyhow::Result;
    use gpui_kit::Window;

    pub(super) fn handle(_: &Window) -> Result<()> {
        anyhow::bail!("Native modal windows are only supported on Windows and macOS")
    }

    pub(super) struct ModalParent;
    impl ModalParent {
        pub(super) fn attach(_: (), _: ()) -> Result<Self> {
            anyhow::bail!("Native modal windows are only supported on Windows and macOS")
        }
    }
}
