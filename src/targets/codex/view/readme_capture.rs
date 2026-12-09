use crate::media_library::MediaMode;
use crate::targets::antigravity::AntigravityPanel;
use crate::targets::codex::view::Switcher;
use gpui_kit::{AnyWindowHandle, App, Entity};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{path::PathBuf, time::Duration};
use windows_capture::{
    capture::{Context, GraphicsCaptureApiHandler},
    frame::{Frame, ImageFormat},
    graphics_capture_api::InternalCaptureControl,
    settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    },
    window::Window,
};

struct Screenshot(PathBuf);

impl GraphicsCaptureApiHandler for Screenshot {
    type Flags = PathBuf;
    type Error = anyhow::Error;

    fn new(cx: Context<PathBuf>) -> anyhow::Result<Self> {
        Ok(Self(cx.flags))
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        control: InternalCaptureControl,
    ) -> anyhow::Result<()> {
        frame.save_as_image(&self.0, ImageFormat::Png)?;
        control.stop();
        Ok(())
    }
}

pub(super) fn save(
    owner: Entity<Switcher>,
    antigravity: Entity<AntigravityPanel>,
    handle: AnyWindowHandle,
    png: PathBuf,
    cx: &App,
) {
    let workshop = std::env::var_os("CODEX_SWITCH_PREVIEW_WORKSHOP_DIR").is_some();
    let themes = std::env::var_os("CODEX_SWITCH_PREVIEW_THEMES_DIR").is_some();
    // `Some(None)` is the Antigravity language tab; `Some(Some(mode))` a library.
    let antigravity_mode =
        (std::env::var("CODEX_SWITCH_PREVIEW_TARGET").as_deref() == Ok("antigravity")).then(|| {
            match std::env::var("CODEX_SWITCH_PREVIEW_AG_MODE").as_deref() {
                Ok("themes") => Some(MediaMode::Themes),
                Ok("wallpaper-engine") => Some(MediaMode::WallpaperEngine),
                _ => None,
            }
        });
    let row = std::env::var("CODEX_SWITCH_PREVIEW_WORKSHOP_ROW")
        .ok()
        .map(|value| value.parse::<usize>().expect("invalid workshop row"))
        .unwrap_or(0);
    cx.spawn(async move |cx| {
        let mut ready = false;
        for _ in 0..100 {
            if let Some(mode) = antigravity_mode {
                ready = antigravity.update(cx, |this, cx| this.preview_prepare(mode, row, cx));
                if ready {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                continue;
            }
            ready = owner.update(cx, |this, cx| {
                if workshop {
                    let count = this
                        .theme_ui
                        .media
                        .snapshot
                        .entries(MediaMode::WallpaperEngine)
                        .len();
                    if count == 0 {
                        return false;
                    }
                    if row > 0 {
                        assert!(
                            row < count.div_ceil(this.theme_columns()),
                            "workshop row {row} is out of range"
                        );
                        this.scroll_to_workshop_preview_row(row);
                        cx.notify();
                    }
                }
                !themes || !this.themes.themes.is_empty()
            });
            if ready {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
        assert!(
            ready,
            "No library items found. Check the input directories."
        );
        // Let newly visible thumbnails decode and paint before starting capture.
        cx.background_executor()
            .timer(Duration::from_millis(850))
            .await;
        if let Some(mode) = antigravity_mode {
            // Re-assert the fixture state, then give it one frame to paint.
            antigravity.update(cx, |this, cx| this.preview_prepare(mode, row, cx));
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
        }
        let hwnd = handle
            .update(cx, |_, window, _| {
                match window.window_handle().unwrap().as_raw() {
                    RawWindowHandle::Win32(hwnd) => hwnd.hwnd.get(),
                    _ => unreachable!("expected a Win32 window"),
                }
            })
            .unwrap();
        let output = png.clone();
        println!("Capturing the isolated preview window");
        cx.background_executor()
            .spawn(async move {
                let settings = Settings::new(
                    Window::from_raw_hwnd(hwnd as *mut _),
                    CursorCaptureSettings::WithoutCursor,
                    DrawBorderSettings::Default,
                    SecondaryWindowSettings::Default,
                    MinimumUpdateIntervalSettings::Default,
                    DirtyRegionSettings::Default,
                    ColorFormat::Rgba8,
                    output,
                );
                Screenshot::start(settings)
            })
            .await
            .expect("could not capture the preview window");

        let image = image::open(&png)
            .expect("preview did not produce a PNG")
            .into_rgb8();
        assert!(
            image.width() >= 640 && image.height() >= 380,
            "preview PNG is too small"
        );
        let first = *image.get_pixel(image.width() / 2, image.height() / 2);
        assert!(
            image.pixels().any(|pixel| *pixel != first),
            "preview PNG is blank"
        );
        cx.update(|cx| cx.quit());
    })
    .detach();
}
