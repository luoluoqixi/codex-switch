//! Main-window geometry is independent of the editable application settings.
use gpui_kit::{
    App, AppContext, Context, DisplayId, EventEmitter, Pixels, Size, Subscription, Task, Window,
    WindowBounds, px, size,
};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};

pub(crate) type SaveResult = Result<(), String>;

pub(crate) struct SaveError(pub(crate) String);

struct SaveRequest {
    size: Size<Pixels>,
    reply: async_channel::Sender<SaveResult>,
}

pub(crate) fn default_size() -> Size<Pixels> {
    size(px(1000.), px(650.))
}

pub(crate) fn minimum_size() -> Size<Pixels> {
    size(px(640.), px(380.))
}

fn valid_size(size: Size<Pixels>) -> bool {
    let (width, height) = (f32::from(size.width), f32::from(size.height));
    width.is_finite() && height.is_finite() && width > 0. && height > 0.
}

fn normal_size(bounds: WindowBounds) -> Option<Size<Pixels>> {
    match bounds {
        WindowBounds::Windowed(bounds) if valid_size(bounds.size) => Some(bounds.size),
        _ => None,
    }
}

fn fit_size(requested: Size<Pixels>, available: Size<Pixels>) -> Size<Pixels> {
    let minimum = minimum_size();
    size(
        requested.width.max(minimum.width).min(available.width),
        requested.height.max(minimum.height).min(available.height),
    )
}

struct SizeStore {
    path: PathBuf,
    saved: Option<Size<Pixels>>,
}

impl SizeStore {
    fn new(path: PathBuf) -> Self {
        let saved = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|value| {
                let value = &value["mainWindowSize"];
                let size = size(
                    px(value["width"].as_f64()? as f32),
                    px(value["height"].as_f64()? as f32),
                );
                valid_size(size).then_some(size)
            });
        Self { path, saved }
    }

    fn persist(&mut self, size: Size<Pixels>) -> anyhow::Result<bool> {
        anyhow::ensure!(valid_size(size), "Invalid main window size");
        if self.saved == Some(size) {
            return Ok(false);
        }
        let parent = self
            .path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Invalid window state path"))?;
        std::fs::create_dir_all(parent)?;
        // Window state is recoverable UI metadata. A damaged file falls back
        // to defaults and can be repaired by resizing or resetting the window.
        let mut value = std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        value["mainWindowSize"] = json!({
            "width": f32::from(size.width),
            "height": f32::from(size.height),
        });
        crate::persistence::files::replace_all(
            vec![(self.path.clone(), serde_json::to_vec_pretty(&value)?)],
            |_| Ok(()),
        )?;
        self.saved = Some(size);
        Ok(true)
    }
}

pub(crate) struct MainWindowState {
    preferred_size: Size<Pixels>,
    observed_size: Option<Size<Pixels>>,
    sender: async_channel::Sender<SaveRequest>,
    debounce: Option<Task<()>>,
    _bounds: Option<Subscription>,
    _writer: Task<()>,
    _quit: Subscription,
}

impl EventEmitter<SaveError> for MainWindowState {}

impl MainWindowState {
    pub(crate) fn new(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut store = SizeStore::new(path);
        let preferred_size = store.saved.unwrap_or_else(default_size);
        let (sender, receiver) = async_channel::unbounded::<SaveRequest>();
        // One writer preserves request order, including a reset arriving while
        // a previous resize is being saved. No application-settings lock needed.
        let writer = cx.background_spawn(async move {
            while let Ok(request) = receiver.recv().await {
                let result = store
                    .persist(request.size)
                    .map(|_| ())
                    .map_err(|error| format!("{error:#}"));
                let _ = request.reply.try_send(result);
            }
        });
        let quit = cx.on_app_quit(|this, _| {
            this.debounce = None;
            let reply = this.enqueue_save();
            async move {
                if let Ok(Err(error)) = reply.recv().await {
                    crate::log_warn!("Could not save main window size: {error}");
                }
            }
        });
        Self {
            preferred_size,
            observed_size: None,
            sender,
            debounce: None,
            _bounds: None,
            _writer: writer,
            _quit: quit,
        }
    }

    pub(crate) fn size_for_display(&self, display: Option<DisplayId>, cx: &App) -> Size<Pixels> {
        display
            .and_then(|id| cx.find_display(id))
            .or_else(|| cx.primary_display())
            .map_or(self.preferred_size, |display| {
                fit_size(self.preferred_size, display.visible_bounds().size)
            })
    }

    pub(crate) fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.debounce = None;
        self.observed_size = normal_size(window.window_bounds());
        if let Some(size) = self.observed_size {
            self.preferred_size = size;
        }
        self._bounds = Some(cx.observe_window_bounds(window, |this, window, cx| {
            let Some(size) = normal_size(window.window_bounds()) else {
                return;
            };
            if this.observed_size == Some(size) {
                return;
            }
            this.observed_size = Some(size);
            this.preferred_size = size;
            this.debounce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                // A pause while holding the resize border must not write a
                // partial size. Windows exposes the native move/size loop.
                while native_resize_in_progress() {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                }
                let Ok(reply) = this.update(cx, |this, _| this.enqueue_save()) else {
                    return;
                };
                if let Ok(Err(error)) = reply.recv().await {
                    let _ = this.update(cx, |_, cx| cx.emit(SaveError(error)));
                }
            }));
        }));
    }

    pub(crate) fn reset(&mut self, window: &mut Window) -> async_channel::Receiver<SaveResult> {
        self.debounce = None;
        self.preferred_size = default_size();
        self.observed_size = Some(self.preferred_size);
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        if window.is_maximized() {
            window.zoom_window();
        }
        window.resize(self.preferred_size);
        self.enqueue_save()
    }

    fn enqueue_save(&self) -> async_channel::Receiver<SaveResult> {
        let (reply, receiver) = async_channel::bounded(1);
        let _ = self.sender.try_send(SaveRequest {
            size: self.preferred_size,
            reply,
        });
        receiver
    }
}

#[cfg(target_os = "windows")]
fn native_resize_in_progress() -> bool {
    use windows::Win32::{
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{GUI_INMOVESIZE, GUITHREADINFO, GetGUIThreadInfo},
    };
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // Read only the calling GPUI thread; never inspect another application's UI.
    unsafe {
        GetGUIThreadInfo(GetCurrentThreadId(), &mut info).is_ok()
            && info.flags.contains(GUI_INMOVESIZE)
    }
}

#[cfg(not(target_os = "windows"))]
fn native_resize_in_progress() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, point};

    #[test]
    fn saved_size_survives_reopening_and_reset_preserves_other_data() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("backups/window-state.json");
        let mut store = SizeStore::new(path.clone());
        assert!(store.saved.is_none());
        let resized = size(px(1140.), px(720.));
        assert!(store.persist(resized).unwrap());
        assert!(!store.persist(resized).unwrap());
        assert_eq!(SizeStore::new(path.clone()).saved, Some(resized));
        let mut value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        value["otherWindow"] = json!({"keep": true});
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(store.persist(default_size()).unwrap());
        assert!(!store.persist(default_size()).unwrap());
        let loaded = SizeStore::new(path.clone());
        assert_eq!(loaded.saved, Some(default_size()));
        let value: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(value["otherWindow"], json!({"keep": true}));
    }

    #[test]
    fn invalid_geometry_falls_back_and_can_be_repaired() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("window-state.json");
        for bytes in [
            "broken json",
            "[]",
            "{}",
            r#"{"mainWindowSize":{"width":0,"height":500}}"#,
            r#"{"mainWindowSize":{"width":800,"height":-1}}"#,
            r#"{"mainWindowSize":{"width":"800","height":500}}"#,
            r#"{"mainWindowSize":{"width":1e100,"height":500}}"#,
        ] {
            std::fs::write(&path, bytes).unwrap();
            let mut store = SizeStore::new(path.clone());
            assert!(store.saved.is_none(), "{bytes}");
            store.persist(default_size()).unwrap();
            assert_eq!(SizeStore::new(path.clone()).saved, Some(default_size()));
        }
    }

    #[test]
    fn restore_respects_minimum_size_and_the_current_display() {
        assert_eq!(
            fit_size(size(px(300.), px(200.)), size(px(1920.), px(1080.))),
            minimum_size()
        );
        assert_eq!(
            fit_size(size(px(3840.), px(2160.)), size(px(1280.), px(800.))),
            size(px(1280.), px(800.))
        );
        assert_eq!(
            fit_size(default_size(), size(px(1920.), px(1080.))),
            default_size()
        );
    }

    #[test]
    fn transient_window_states_do_not_replace_normal_size() {
        let bounds = Bounds::new(point(px(10.), px(10.)), size(px(1000.), px(700.)));
        assert_eq!(
            normal_size(WindowBounds::Windowed(bounds)),
            Some(bounds.size)
        );
        assert!(normal_size(WindowBounds::Maximized(bounds)).is_none());
        assert!(normal_size(WindowBounds::Fullscreen(bounds)).is_none());
        assert!(normal_size(WindowBounds::Windowed(Bounds::default())).is_none());
    }
}
