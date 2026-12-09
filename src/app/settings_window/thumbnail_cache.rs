use super::*;

impl SettingsWindow {
    pub(super) fn render_thumbnail_cache_actions(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                Button::new("clear-thumbnail-cache")
                    .outline()
                    .label(crate::tr!("media.cache_clear_all"))
                    .disabled(busy || self.cache_busy)
                    .on_click(cx.listener(|this, _, _, cx| this.manage_thumbnail_cache(true, cx))),
            )
            .child(
                Button::new("measure-thumbnail-cache")
                    .outline()
                    .label(crate::tr!("media.cache_measure"))
                    .disabled(busy || self.cache_busy)
                    .on_click(cx.listener(|this, _, _, cx| this.manage_thumbnail_cache(false, cx))),
            )
            .children(self.cache_usage.map(|bytes| {
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("media.cache_usage"; size = format_cache_size(bytes)))
            }))
            .children(self.cache_busy.then(|| {
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("media.cache_working"))
            }))
    }

    fn manage_thumbnail_cache(&mut self, clear: bool, cx: &mut Context<Self>) {
        if self.cache_busy || self.operation_pending(cx) {
            return;
        }
        self.cache_busy = true;
        self.cache_usage = None;
        self.error.clear();
        self.message.clear();
        let codex = self.codex.clone();
        let job = cx.background_spawn(async move {
            if clear {
                crate::media_library::thumbnail_cache::clear_all().map(|_| None)
            } else {
                crate::media_library::thumbnail_cache::usage().map(Some)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            // Also refresh after a partial failure; some namespaces may be gone.
            if clear {
                codex.update(cx, |codex, cx| codex.thumbnail_cache_cleared(cx));
            }
            let _ = this.update(cx, |this, cx| {
                this.cache_busy = false;
                if let Ok(size) = &result {
                    this.cache_usage = *size;
                }
                match result {
                    Ok(_) if clear => this.message = crate::tr!("media.cache_cleared").into(),
                    Ok(_) => {}
                    Err(error) => this.error = format!("{error:#}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn format_cache_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}
