use super::*;
use crate::media_library::{MediaLibrary, MediaMode, theme_catalog, thumbnail_cache};

impl SettingsWindow {
    pub(super) fn render_thumbnail_cache_actions(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        Button::new("open-thumbnail-cache")
                            .outline()
                            .icon(IconName::FolderOpen)
                            .label(crate::tr!("media.cache_open"))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.open_thumbnail_cache(cx))),
                    )
                    .child(
                        Button::new("rebuild-all-thumbnail-cache")
                            .outline()
                            .icon(IconName::RotateCcw)
                            .label(crate::tr!("media.cache_rebuild_all"))
                            .disabled(busy || self.cache_busy)
                            .loading(self.cache_busy)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.rebuild_all_thumbnail_caches(cx)),
                            ),
                    )
                    .child(
                        Button::new("clear-thumbnail-cache")
                            .outline()
                            .icon(IconName::Trash)
                            .label(crate::tr!("media.cache_clear_all"))
                            .disabled(busy || self.cache_busy)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.manage_thumbnail_cache(true, cx)),
                            ),
                    )
                    .child(
                        Button::new("measure-thumbnail-cache")
                            .outline()
                            .label(crate::tr!("media.cache_measure"))
                            .disabled(busy || self.cache_busy)
                            .on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.manage_thumbnail_cache(false, cx)
                                }),
                            ),
                    ),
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

    fn notify_thumbnail_cache_updated(&self, cx: &mut App) {
        self.codex
            .update(cx, |codex, cx| codex.thumbnail_cache_cleared(cx));
        let ag = self.workspace.read(cx).antigravity().clone();
        ag.update(cx, |ag, cx| ag.thumbnail_cache_cleared(cx));
    }

    fn rebuild_all_thumbnail_caches(&mut self, cx: &mut Context<Self>) {
        if self.cache_busy || self.operation_pending(cx) {
            return;
        }
        self.cache_busy = true;
        self.cache_usage = None;
        self.error.clear();
        self.message.clear();
        let settings = self.codex.read(cx).current_settings();
        let media_path = self
            .workspace
            .read(cx)
            .antigravity()
            .read(cx)
            .media_library_path_cloned();
        let job = cx.background_spawn(async move {
            let mut total_generated = 0usize;
            let mut total_failed = 0usize;

            let theme_previews: Vec<_> = theme_catalog::directory(&settings.theme_directory)
                .and_then(|root| theme_catalog::scan(&root))?
                .into_iter()
                .filter_map(|entry| entry.preview)
                .collect();
            let (gen_t, fail_t) = thumbnail_cache::rebuild(MediaMode::Themes, &theme_previews)?;
            total_generated += gen_t;
            total_failed += fail_t;

            if let Some(lib_path) = media_path {
                let snapshot = MediaLibrary::new(lib_path).scan(
                    &settings.theme_image_directory,
                    &settings.theme_video_directory,
                    "",
                )?;
                let image_previews: Vec<_> = snapshot
                    .images
                    .into_iter()
                    .filter_map(|e| e.preview)
                    .collect();
                let (gen_i, fail_i) = thumbnail_cache::rebuild(MediaMode::Images, &image_previews)?;
                total_generated += gen_i;
                total_failed += fail_i;

                let video_previews: Vec<_> = snapshot
                    .videos
                    .into_iter()
                    .filter_map(|e| e.preview)
                    .collect();
                let (gen_v, fail_v) = thumbnail_cache::rebuild(MediaMode::Videos, &video_previews)?;
                total_generated += gen_v;
                total_failed += fail_v;
            }
            anyhow::Ok((total_generated, total_failed))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.cache_busy = false;
                this.notify_thumbnail_cache_updated(cx);
                match result {
                    Ok((generated, failed)) => {
                        this.message = crate::tr!(
                            "media.cache_rebuilt_all";
                            generated = generated,
                            failed = failed
                        );
                    }
                    Err(error) => this.error = format!("{error:#}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn manage_thumbnail_cache(&mut self, clear: bool, cx: &mut Context<Self>) {
        if self.cache_busy || self.operation_pending(cx) {
            return;
        }
        self.cache_busy = true;
        self.cache_usage = None;
        self.error.clear();
        self.message.clear();
        let job = cx.background_spawn(async move {
            if clear {
                thumbnail_cache::clear_all().map(|_| None)
            } else {
                thumbnail_cache::usage().map(Some)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.cache_busy = false;
                // Also refresh after a partial failure; some namespaces may be gone.
                if clear {
                    this.notify_thumbnail_cache_updated(cx);
                }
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
