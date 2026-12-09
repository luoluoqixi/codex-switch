use super::*;
use crate::{
    media_library::{MediaEntry, MediaMode, theme_catalog::ThemeEntry},
    targets::codex::themes::media_preview::{self, Source},
};

pub(super) fn theme_source(theme: &ThemeEntry) -> Option<Source> {
    theme.preview.clone().map(Source::Image)
}

pub(super) fn media_source(entry: &MediaEntry, mode: MediaMode) -> Option<Source> {
    match mode {
        MediaMode::Images => entry.preview.clone().map(Source::Image),
        MediaMode::Videos => Some(Source::Video(entry.path.clone())),
        MediaMode::WallpaperEngine if entry.kind == "video" => {
            Some(Source::WorkshopVideo(entry.path.clone()))
        }
        MediaMode::WallpaperEngine => entry
            .live_kind(mode)
            .map(|kind| Source::Live(entry.path.clone(), kind)),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Session {
    task: Option<Task<()>>,
    #[cfg(windows)]
    stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(target_os = "macos")]
    window: Option<media_preview::PreviewWindow>,
}

impl Drop for Session {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(stop) = &self.stop {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

impl Switcher {
    pub(crate) fn preview_theme_entry(&mut self, theme: &ThemeEntry, cx: &mut Context<Self>) {
        if let Some(source) = theme_source(theme) {
            self.open_media_preview(&theme.name, source, cx);
        }
    }

    pub(crate) fn preview_media_entry(
        &mut self,
        entry: &MediaEntry,
        mode: MediaMode,
        cx: &mut Context<Self>,
    ) {
        if let Some(source) = media_source(entry, mode) {
            self.open_media_preview(&entry.name, source, cx);
        }
    }

    pub(super) fn open_media_preview(
        &mut self,
        title: &str,
        source: Source,
        cx: &mut Context<Self>,
    ) {
        if !self.loaded || self.operation_pending() {
            return;
        }
        self.preview = Session::default();
        let title = crate::tr!("media.preview_title"; name = title);
        #[cfg(windows)]
        {
            use std::sync::{
                Arc,
                atomic::{AtomicBool, Ordering},
            };
            let stop = Arc::new(AtomicBool::new(false));
            self.preview.stop = Some(stop.clone());
            let (send, receive) = async_channel::bounded(1);
            let worker = std::thread::Builder::new()
                .name("media-preview".into())
                .spawn(move || {
                    let result = source.prepare().and_then(|preview| {
                        if stop.load(Ordering::Relaxed) {
                            return Ok(());
                        }
                        media_preview::open_windows(preview, &title, &stop)
                    });
                    if !stop.load(Ordering::Relaxed) {
                        let _ = send.try_send(result);
                    }
                });
            if let Err(error) = worker {
                self.report_preview_error(error, cx);
                return;
            }
            self.preview.task = Some(cx.spawn(async move |this, cx| {
                if let Ok(Err(error)) = receive.recv().await {
                    let _ = this.update(cx, |this, cx| this.report_preview_error(error, cx));
                }
            }));
        }
        #[cfg(target_os = "macos")]
        {
            let prepare = cx.background_spawn(async move { source.prepare() });
            self.preview.task = Some(cx.spawn(async move |this, cx| {
                let result = prepare.await;
                let closed = this.update(cx, |this, cx| {
                    match result
                        .and_then(|preview| media_preview::PreviewWindow::open(preview, &title))
                    {
                        Ok((window, closed)) => {
                            this.preview.window = Some(window);
                            Some(closed)
                        }
                        Err(error) => {
                            this.report_preview_error(error, cx);
                            None
                        }
                    }
                });
                if let Ok(Some(closed)) = closed {
                    let _ = closed.recv().await;
                    let _ = this.update(cx, |this, _| {
                        this.preview.window.take();
                    });
                }
            }));
        }
    }

    fn report_preview_error(&mut self, error: impl std::fmt::Display, cx: &mut Context<Self>) {
        crate::log_warn!("media preview failed: {error:#}");
        self.report_shell_error(crate::tr!("media.preview_failed").into(), cx);
    }
}
