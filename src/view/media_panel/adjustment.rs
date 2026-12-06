use super::*;
use crate::media_library::{Framing, FramingMode, LiveWallpaperKind};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};

struct ImageAdjustment {
    owner: Entity<Switcher>,
    path: PathBuf,
    source: AdjustmentSource,
    mode: FramingMode,
    flip_horizontal: bool,
    x: Entity<SliderState>,
    y: Entity<SliderState>,
    zoom: Entity<SliderState>,
    focus: FocusHandle,
    pending: Option<Framing>,
    _subscriptions: Vec<Subscription>,
}

enum AdjustmentSource {
    Image,
    Video(Option<PathBuf>),
    Live(LiveWallpaperKind),
}

fn is_active(
    snapshot: &crate::themes::ThemeSnapshot,
    path: &Path,
    video: bool,
    project: Option<&Path>,
) -> bool {
    let (mode, selection_path) = match project {
        Some(project_dir) => (MediaMode::WallpaperEngine, project_dir),
        None if video => (MediaMode::Videos, path),
        None => (MediaMode::Images, path),
    };
    let active_file = if video {
        snapshot.video.as_deref()
    } else {
        snapshot.image.as_deref()
    };

    MediaMode::from_selection(snapshot.selected.as_deref()) == mode
        && snapshot
            .media_path()
            .is_some_and(|active_path| active_path == selection_path)
        && active_file.is_some_and(|active_path| active_path == path)
}

impl Switcher {
    pub(super) fn adjust_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() || self.theme_ui.editor_closed.is_some() {
            return;
        }
        let Some(entry) = self.theme_ui.media.selected() else {
            return;
        };
        let mode = self.theme_ui.media.mode;
        if !entry.can_adjust(mode) {
            return;
        }
        let path = match entry.playback_path(mode) {
            Ok(path) => path,
            Err(error) => {
                self.report_shell_error(format!("{error:#}"), cx);
                return;
            }
        };
        let source = if let Some(kind) = entry.live_kind(mode) {
            AdjustmentSource::Live(kind)
        } else if mode != MediaMode::Images {
            AdjustmentSource::Video(
                (mode == MediaMode::WallpaperEngine).then(|| entry.path.clone()),
            )
        } else {
            AdjustmentSource::Image
        };
        let framing = self.theme_ui.media.snapshot.framing(&path);
        let parent = window.window_handle();
        let owner = cx.entity();
        cx.defer(move |cx| {
            let result = open_adjustment(owner.clone(), path, source, framing, parent, cx);
            if let Err(error) = result {
                owner.update(cx, |this, cx| {
                    this.report_shell_error(format!("{error:#}"), cx)
                });
            }
        });
    }
}
fn open_adjustment(
    owner: Entity<Switcher>,
    path: PathBuf,
    source: AdjustmentSource,
    framing: Framing,
    parent: AnyWindowHandle,
    cx: &mut App,
) -> anyhow::Result<()> {
    let (bounds, display_id) =
        crate::window_placement::centered_on_main(size(px(520.), px(560.)), cx);
    let child_owner = owner.clone();
    let (handle, _) = open_window(
        WindowOptions {
            show: false,
            focus: false,
            is_minimizable: false,
            display_id,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(440.), px(420.))),
            ..crate::window_chrome::options(crate::tr!("media.adjust"))
        },
        cx,
        move |window, cx| {
            cx.new(|cx: &mut Context<ImageAdjustment>| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                let x = cx.new(|_| {
                    SliderState::new()
                        .min(0.)
                        .max(100.)
                        .step(1.)
                        .default_value(framing.x * 100.)
                });
                let y = cx.new(|_| {
                    SliderState::new()
                        .min(0.)
                        .max(100.)
                        .step(1.)
                        .default_value(framing.y * 100.)
                });
                let zoom = cx.new(|_| {
                    SliderState::new()
                        .min(100.)
                        .max(300.)
                        .step(1.)
                        .default_value(framing.zoom * 100.)
                });
                let mut subscriptions: Vec<_> = [&x, &y, &zoom]
                    .into_iter()
                    .map(|slider| {
                        cx.subscribe_in(
                            slider,
                            window,
                            |this, _, event: &SliderEvent, window, cx| {
                                if matches!(event, SliderEvent::Release(_)) {
                                    this.save_and_apply(window, cx);
                                }
                                cx.notify();
                            },
                        )
                    })
                    .collect();
                subscriptions.push(cx.observe(&child_owner, |_, _, cx| cx.notify()));
                subscriptions.push(cx.subscribe_in(
                    &child_owner,
                    window,
                    |this, _, event: &OperationFinished, window, cx| {
                        if event.success {
                            this.flush_pending(window, cx);
                        } else {
                            this.pending = None;
                        }
                        cx.notify();
                    },
                ));
                let weak = cx.entity().downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    let allow = weak.upgrade().is_none_or(|this| {
                        let this = this.read(cx);
                        this.pending.is_none() && !this.owner.read(cx).operation_pending()
                    });
                    if allow {
                        crate::native_modal::release(window.window_handle(), cx);
                    }
                    allow
                });
                ImageAdjustment {
                    owner: child_owner,
                    path,
                    source,
                    mode: framing.mode,
                    flip_horizontal: framing.flip_horizontal,
                    x,
                    y,
                    zoom,
                    focus,
                    pending: None,
                    _subscriptions: subscriptions,
                }
            })
        },
    )?;
    if let Err(error) = crate::native_modal::attach(parent, handle, cx) {
        let _ = cx.update_window(handle, |_, window, _| window.remove_window());
        return Err(error);
    }
    let weak_owner = owner.downgrade();
    let closed = cx.on_window_closed(move |cx, id| {
        if id != handle.window_id() {
            return;
        }
        crate::native_modal::release(handle, cx);
        let weak_owner = weak_owner.clone();
        cx.defer(move |cx| {
            let _ = weak_owner.update(cx, |this, cx| {
                this.theme_ui.editor_closed.take();
                cx.notify();
            });
            let _ = cx.update_window(parent, |_, window, cx| {
                if let Some(owner) = weak_owner.upgrade() {
                    owner.read(cx).main_focus().focus(window, cx);
                }
            });
        });
    });
    owner.update(cx, |this, _| this.theme_ui.editor_closed = Some(closed));
    cx.update_window(handle, |_, window, _| window.activate_window())?;
    Ok(())
}
impl ImageAdjustment {
    fn active(&self, owner: &Switcher) -> bool {
        let snapshot = &owner.themes;
        match &self.source {
            AdjustmentSource::Live(_) => {
                snapshot.web_active() && snapshot.media_path() == Some(&self.path)
            }
            AdjustmentSource::Image => is_active(snapshot, &self.path, false, None),
            AdjustmentSource::Video(project) => {
                is_active(snapshot, &self.path, true, project.as_deref())
            }
        }
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_none() && !self.owner.read(cx).operation_pending() {
            crate::native_modal::release(window.window_handle(), cx);
            window.remove_window();
        }
    }

    fn save_and_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending = Some(self.framing(cx));
        self.flush_pending(window, cx);
    }
    fn flush_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.owner.read(cx).operation_pending() {
            return;
        }
        let Some(framing) = self.pending.take() else {
            return;
        };
        let path = self.path.clone();
        let active = self.active(self.owner.read(cx));
        let operation = if !active {
            Operation::SaveFraming(path, framing)
        } else {
            match &self.source {
                AdjustmentSource::Image => Operation::ApplyImage(path, framing),
                AdjustmentSource::Video(project) => {
                    Operation::ApplyVideo(path, framing, project.clone())
                }
                AdjustmentSource::Live(kind) => Operation::ApplyLiveWallpaper(path, framing, *kind),
            }
        };
        self.owner.update(cx, |owner, cx| {
            owner.run(operation, window, cx);
        });
    }
    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = FramingMode::Cover;
        self.flip_horizontal = false;
        for (slider, value) in [(&self.x, 50.), (&self.y, 50.), (&self.zoom, 100.)] {
            slider.update(cx, |slider, cx| slider.set_value(value, window, cx));
        }
        // A default framing removes this path's record instead of writing a placeholder.
        self.save_and_apply(window, cx);
        cx.notify();
    }
    fn framing(&self, cx: &App) -> Framing {
        Framing {
            mode: self.mode,
            flip_horizontal: self.flip_horizontal,
            x: self.x.read(cx).value().start() / 100.,
            y: self.y.read(cx).value().start() / 100.,
            zoom: self.zoom.read(cx).value().start() / 100.,
        }
    }
}
impl Render for ImageAdjustment {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.owner.read(cx).operation_pending();
        let owner = self.owner.read(cx);
        let active = self.active(owner);
        let message = owner.message.clone();
        let error = owner.is_error;
        let cancelling = owner
            .video_apply
            .as_ref()
            .map(crate::themes::VideoApply::cancelled);
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context("ImageAdjustment")
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &CloseAuxiliary, window, cx| {
                this.request_close(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &SaveTheme, window, cx| this.save_and_apply(window, cx)),
            )
            .child(
                crate::window_chrome::modal_title_bar(crate::tr!("media.adjust")).on_close_window(
                    cx.listener(|this, _, window, cx| {
                        this.request_close(window, cx);
                    }),
                ),
            )
            .child(
                div().flex_1().min_h_0().overflow_y_scrollbar().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .p_4()
                        .child(
                            div().font_semibold().truncate().child(
                                self.path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned(),
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(div().w_24().text_sm().child(crate::tr!("media.fit")))
                                .child(
                                    RadioGroup::new("image-fit")
                                        .layout(Axis::Horizontal)
                                        .selected_index(
                                            FramingMode::ALL
                                                .iter()
                                                .position(|mode| *mode == self.mode),
                                        )
                                        .children([
                                            Radio::new("image-cover")
                                                .label(crate::tr!("media.cover")),
                                            Radio::new("image-contain")
                                                .label(crate::tr!("media.contain")),
                                            Radio::new("image-stretch")
                                                .label(crate::tr!("media.stretch")),
                                        ])
                                        .on_change(cx.listener(|this, ix, window, cx| {
                                            let Some(&mode) = FramingMode::ALL.get(*ix) else {
                                                return;
                                            };
                                            if this.mode == mode {
                                                return;
                                            }
                                            this.mode = mode;
                                            this.save_and_apply(window, cx);
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(crate::tr!("media.viewport_help")),
                        )
                        .children(
                            [
                                (&self.zoom, crate::tr!("media.zoom")),
                                (&self.x, crate::tr!("media.focus_x")),
                                (&self.y, crate::tr!("media.focus_y")),
                            ]
                            .map(|(slider, label)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(div().w_24().text_sm().child(label))
                                    .child(
                                        Slider::new(slider)
                                            .flex_1()
                                            .min_w_0()
                                            .accessibility_label(label),
                                    )
                                    .child(
                                        div().w_12().text_xs().child(format!(
                                            "{:.0}%",
                                            slider.read(cx).value().start()
                                        )),
                                    )
                            }),
                        )
                        .child(
                            Checkbox::new("media-flip-horizontal")
                                .label(crate::tr!("media.flip_horizontal"))
                                .checked(self.flip_horizontal)
                                .on_click(cx.listener(|this, checked, window, cx| {
                                    this.flip_horizontal = *checked;
                                    this.save_and_apply(window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(crate::tr!("media.adjust_help")),
                        )
                        .children((!active).then(|| {
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(crate::tr!("media.adjust_inactive"))
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(if error {
                                    cx.theme().danger
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(message),
                        ),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .gap_2()
                    .p_4()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("reset-framing")
                            .outline()
                            .label(crate::tr!("media.reset"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset(window, cx);
                            })),
                    )
                    .child(div().flex_1())
                    .children(cancelling.map(|cancelling| {
                        Button::new("cancel-video-apply")
                            .outline()
                            .label(crate::tr!("media.cancel_apply"))
                            .disabled(cancelling)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pending = None;
                                this.owner
                                    .update(cx, |owner, cx| owner.cancel_video_apply(cx));
                            }))
                    }))
                    .child(
                        Button::new("close-adjustment")
                            .outline()
                            .label(crate::tr!("media.close"))
                            .disabled(busy || self.pending.is_some())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_close(window, cx);
                            })),
                    )
                    .children(error.then(|| {
                        Button::new("apply-framing")
                            .outline()
                            .label(if active {
                                crate::tr!("media.retry_apply")
                            } else {
                                crate::tr!("media.retry_save")
                            })
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_and_apply(window, cx);
                            }))
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::is_active;
    use std::path::{Path, PathBuf};

    #[test]
    fn framing_updates_only_the_applied_item_in_the_same_library() {
        let image = PathBuf::from("art.png");
        let video = PathBuf::from("movie.mp4");
        let project = PathBuf::from("12345");
        let image_snapshot = crate::themes::ThemeSnapshot {
            selected: Some("image:art.png".into()),
            image: Some(image.clone()),
            ..Default::default()
        };
        assert!(is_active(&image_snapshot, &image, false, None));
        assert!(!is_active(
            &image_snapshot,
            Path::new("other.png"),
            false,
            None
        ));
        assert!(!is_active(&image_snapshot, &video, true, None));
        let video_snapshot = crate::themes::ThemeSnapshot {
            selected: Some("video:movie.mp4".into()),
            video: Some(video.clone()),
            ..Default::default()
        };
        assert!(is_active(&video_snapshot, &video, true, None));
        assert!(!is_active(&video_snapshot, &video, true, Some(&project)));
        let wallpaper = crate::themes::ThemeSnapshot {
            selected: Some("wallpaper-engine:12345".into()),
            ..video_snapshot
        };
        assert!(is_active(&wallpaper, &video, true, Some(&project)));
        assert!(!is_active(&wallpaper, &video, true, None));
        assert!(!is_active(
            &wallpaper,
            &video,
            true,
            Some(Path::new("67890"))
        ));
        assert!(!is_active(
            &crate::themes::ThemeSnapshot::default(),
            &image,
            false,
            None
        ));
    }
}
