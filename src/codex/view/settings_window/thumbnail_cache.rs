use super::*;

impl AuxiliaryWindow {
    pub(super) fn render_thumbnail_cache_actions(
        &self,
        form: &SettingsForm,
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
                    .disabled(busy || form.cache_busy)
                    .on_click(cx.listener(|this, _, _, cx| this.manage_thumbnail_cache(true, cx))),
            )
            .child(
                Button::new("measure-thumbnail-cache")
                    .outline()
                    .label(crate::tr!("media.cache_measure"))
                    .disabled(busy || form.cache_busy)
                    .on_click(cx.listener(|this, _, _, cx| this.manage_thumbnail_cache(false, cx))),
            )
            .children(form.cache_usage.map(|bytes| {
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("media.cache_usage"; size = format_cache_size(bytes)))
            }))
            .children(form.cache_busy.then(|| {
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("media.cache_working"))
            }))
    }

    fn manage_thumbnail_cache(&mut self, clear: bool, cx: &mut Context<Self>) {
        let WindowContent::Settings(form) = &mut self.content else {
            return;
        };
        if form.cache_busy || self.owner.read(cx).operation_pending() {
            return;
        }
        form.cache_busy = true;
        form.cache_usage = None;
        self.error.clear();
        self.message.clear();
        let owner = self.owner.clone();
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
                owner.update(cx, |owner, cx| owner.thumbnail_cache_cleared(cx));
            }
            let _ = this.update(cx, |this, cx| {
                if let WindowContent::Settings(form) = &mut this.content {
                    form.cache_busy = false;
                    if let Ok(size) = &result {
                        form.cache_usage = *size;
                    }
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
