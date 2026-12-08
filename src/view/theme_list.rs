use super::*;
use crate::library_order::LibraryOrder as ThemeOrder;
use crate::themes::ThemeEntry;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::tooltip::Tooltip;
use preferences::{PreferenceWriter, ThemeLayout, ThemeView};
mod grid;
mod preferences;
pub(super) mod thumbnail;

fn sort_themes(order: ThemeOrder, themes: &mut [ThemeEntry]) {
    order.sort(themes, |entry| {
        (&entry.name, &entry.id, entry.modified, entry.created)
    });
}

pub(super) struct ThemePanel {
    pub(super) media: super::media_panel::MediaPanel,
    pub(super) playback: super::video_playback::PlaybackControls,
    selected: Option<String>,
    multi_select: bool,
    checked: BTreeSet<String>,
    pub(super) order: ThemeOrder,
    view: ThemeView,
    preference_writer: PreferenceWriter,
    list_size_slider: Entity<SliderState>,
    grid_size_slider: Entity<SliderState>,
    grid_columns: usize,
    scroll: UniformListScrollHandle,
    panel_slider: Entity<SliderState>,
    wallpaper_slider: Entity<SliderState>,
    composer_slider: Entity<SliderState>,
    composer_occluded_slider: Entity<SliderState>,
    video_volume_slider: Entity<SliderState>,
    video_volume_focus: FocusHandle,
    video_volume_dirty: bool,
    video_volume_adjusting: bool,
    video_volume_saving: bool,
    video_volume_debounce: Option<Task<()>>,
    pub(super) full_ui: bool,
    pub(super) dirty: bool,
    adjusting: bool,
    pub(super) synced: bool,
    pub(super) editor_closed: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl ThemePanel {
    pub(super) fn new(path: PathBuf, cx: &mut Context<Switcher>) -> Self {
        let media = super::media_panel::MediaPanel::new(path.with_file_name("media-library.json"));
        let (view, preference_writer) = PreferenceWriter::new(path, cx);
        let slider = |value| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(value)
        };
        let panel_slider = cx.new(|_| slider(30.));
        let wallpaper_slider = cx.new(|_| slider(100.));
        let composer = ComposerTransparency::default();
        let composer_slider = cx.new(|_| slider(f32::from(composer.normal)));
        let composer_occluded_slider = cx.new(|_| slider(f32::from(composer.occluded)));
        let video_volume_slider = cx.new(|_| slider(100.));
        let list_size_slider = cx.new(|_| slider(f32::from(view.size(ThemeLayout::List))));
        let grid_size_slider = cx.new(|_| slider(f32::from(view.size(ThemeLayout::Grid))));
        let mut subscriptions: Vec<_> = [
            &panel_slider,
            &wallpaper_slider,
            &composer_slider,
            &composer_occluded_slider,
        ]
        .into_iter()
        .map(|state| {
            cx.subscribe(state, |this, _, event: &SliderEvent, cx| {
                if matches!(event, SliderEvent::Change(_)) {
                    this.theme_ui.dirty = true;
                    this.theme_ui.adjusting = true;
                    cx.notify();
                } else if matches!(event, SliderEvent::Release(_)) {
                    this.theme_ui.adjusting = false;
                    this.flush_theme_effects(cx);
                }
            })
        })
        .collect();
        subscriptions.push(cx.subscribe(
            &video_volume_slider,
            |this, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(_) => {
                    this.theme_ui.video_volume_debounce = None;
                    this.theme_ui.video_volume_dirty = true;
                    this.theme_ui.video_volume_adjusting = true;
                    cx.notify();
                }
                SliderEvent::Release(_) => {
                    this.theme_ui.video_volume_adjusting = false;
                    this.flush_video_volume(cx);
                }
            },
        ));
        for (layout, slider) in [
            (ThemeLayout::List, &list_size_slider),
            (ThemeLayout::Grid, &grid_size_slider),
        ] {
            subscriptions.push(
                cx.subscribe(
                    slider,
                    move |this, _, event: &SliderEvent, cx| match event {
                        SliderEvent::Change(value) => {
                            if this.theme_ui.view.set_size(layout, value.start()) {
                                this.theme_ui.scroll = UniformListScrollHandle::new();
                                this.scroll_to_selected_theme();
                                cx.notify();
                            }
                        }
                        SliderEvent::Release(_) => this.save_theme_view(cx),
                    },
                ),
            );
        }
        subscriptions.push(cx.on_app_quit(|this, _| {
            let reply = this.theme_ui.preference_writer.save(this.theme_ui.view);
            async move {
                if let Ok(Err(error)) = reply.recv().await {
                    crate::log_warn!("Could not save theme view preferences: {error}");
                }
            }
        }));
        Self {
            media,
            playback: super::video_playback::PlaybackControls::new(cx),
            selected: None,
            multi_select: false,
            checked: BTreeSet::new(),
            order: view.order(),
            view,
            preference_writer,
            list_size_slider,
            grid_size_slider,
            grid_columns: 1,
            scroll: UniformListScrollHandle::new(),
            panel_slider,
            wallpaper_slider,
            composer_slider,
            composer_occluded_slider,
            video_volume_slider,
            video_volume_focus: cx.focus_handle().tab_stop(true),
            video_volume_dirty: false,
            video_volume_adjusting: false,
            video_volume_saving: false,
            video_volume_debounce: None,
            full_ui: false,
            dirty: false,
            adjusting: false,
            synced: false,
            editor_closed: None,
            _subscriptions: subscriptions,
        }
    }
}

impl Switcher {
    pub(super) fn media_geometry(&self) -> (bool, usize, f32, f32, u8) {
        let grid = self.theme_ui.view.layout() == ThemeLayout::Grid;
        (
            grid,
            self.theme_columns(),
            self.theme_ui.view.list_height(),
            self.theme_ui.view.grid_height(),
            self.theme_ui.view.size(self.theme_ui.view.layout()),
        )
    }
    pub(super) fn accept_theme_snapshot(
        &mut self,
        mut snapshot: ThemeSnapshot,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        sort_themes(self.theme_ui.order, &mut snapshot.themes);
        let unchanged = self.themes.selected == snapshot.selected
            && self.themes.image == snapshot.image
            && self.themes.video == snapshot.video
            && self.themes.library_error == snapshot.library_error
            && self.themes.status == snapshot.status
            && self.themes.transparency == snapshot.transparency
            && self.themes.wallpaper_reveal == snapshot.wallpaper_reveal
            && self.themes.composer == snapshot.composer
            && self.themes.full_ui == snapshot.full_ui
            && self.themes.global_muted == snapshot.global_muted
            && self.themes.video_muted == snapshot.video_muted
            && self.themes.video_volume == snapshot.video_volume
            && self.themes.video_speed_tenths == snapshot.video_speed_tenths
            && self.themes.themes == snapshot.themes;
        if unchanged && self.theme_ui.synced {
            return;
        }
        if self.themes.status != snapshot.status && snapshot.selected.is_some() {
            self.message = snapshot.status.message();
            self.is_error = matches!(snapshot.status, crate::themes::ThemeStatus::Failed(_));
        }
        let selection_changed = !snapshot
            .themes
            .iter()
            .any(|theme| Some(&theme.id) == self.theme_ui.selected.as_ref());
        if selection_changed {
            self.theme_ui.selected = snapshot
                .selected
                .clone()
                .or_else(|| snapshot.themes.first().map(|theme| theme.id.clone()));
        }
        self.theme_ui
            .checked
            .retain(|id| snapshot.themes.iter().any(|theme| &theme.id == id));
        if self.themes.video != snapshot.video || self.themes.selected != snapshot.selected {
            self.theme_ui.playback.reset();
        }
        self.themes = snapshot;
        self.initialize_media_mode(cx);
        if selection_changed {
            self.scroll_to_selected_theme();
        }
        self.theme_ui.synced = false;
        let owner = cx.entity().downgrade();
        cx.defer(move |cx| {
            let Some(window) = crate::shell::main_window_handle(cx) else {
                return;
            };
            let _ = cx.update_window(window, |_, window, cx| {
                let _ = owner.update(cx, |this, cx| {
                    if revision != this.app_revision || this.operation_pending() {
                        return;
                    }
                    if !this.theme_ui.dirty {
                        this.theme_ui.panel_slider.update(cx, |slider, cx| {
                            slider.set_value(this.themes.transparency as f32, window, cx)
                        });
                        this.theme_ui.wallpaper_slider.update(cx, |slider, cx| {
                            slider.set_value(this.themes.wallpaper_reveal as f32, window, cx)
                        });
                        this.theme_ui.composer_slider.update(cx, |slider, cx| {
                            slider.set_value(f32::from(this.themes.composer.normal), window, cx)
                        });
                        this.theme_ui
                            .composer_occluded_slider
                            .update(cx, |slider, cx| {
                                slider.set_value(
                                    f32::from(this.themes.composer.occluded),
                                    window,
                                    cx,
                                )
                            });
                        this.theme_ui.full_ui = this.themes.full_ui;
                    }
                    if !this.theme_ui.video_volume_dirty && !this.theme_ui.video_volume_adjusting {
                        this.theme_ui.video_volume_slider.update(cx, |slider, cx| {
                            slider.set_value(this.themes.video_volume as f32, window, cx)
                        });
                    }
                    this.theme_ui
                        .playback
                        .sync_speed(this.themes.video_speed_tenths, window, cx);
                    this.theme_ui.video_volume_saving = false;
                    this.theme_ui.synced = true;
                    cx.notify();
                });
            });
        });
        cx.notify();
    }

    pub(super) fn flush_theme_effects(&mut self, cx: &mut Context<Self>) {
        if self.operation_pending() || !self.loaded {
            return;
        }
        let Some((panel, wallpaper, composer, full_ui)) = self.take_pending_theme_effects(cx)
        else {
            self.flush_video_volume(cx);
            self.flush_video_speed(cx);
            return;
        };
        self.run_with_origin(
            Operation::ThemeEffects(panel, wallpaper, composer, full_ui),
            None,
            cx,
        );
    }

    fn flush_video_volume(&mut self, cx: &mut Context<Self>) {
        if self.operation_pending()
            || !self.loaded
            || !self.theme_ui.video_volume_dirty
            || self.theme_ui.video_volume_adjusting
            || self.theme_ui.video_volume_debounce.is_some()
        {
            return;
        }
        let volume = self
            .theme_ui
            .video_volume_slider
            .read(cx)
            .value()
            .start()
            .round() as u8;
        self.theme_ui.video_volume_dirty = false;
        if volume != self.themes.video_volume {
            self.theme_ui.synced = false;
            self.theme_ui.video_volume_saving = true;
            self.run_with_origin(Operation::VideoVolume(volume), None, cx);
        }
    }

    fn step_video_volume(
        &mut self,
        delta: i8,
        debounce: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let slider = &self.theme_ui.video_volume_slider;
        let current = slider.read(cx).value().start().round() as u8;
        let volume = current.saturating_add_signed(delta).min(100);
        if volume != current {
            slider.update(cx, |slider, cx| {
                slider.set_value(f32::from(volume), window, cx)
            });
            self.theme_ui.video_volume_dirty = true;
            cx.notify();
        }
        if !self.theme_ui.video_volume_dirty {
            return;
        }
        // Retaining the timer also prevents other flush paths from applying
        // an intermediate wheel value before scrolling has stopped.
        self.theme_ui.video_volume_debounce = None;
        if debounce {
            self.theme_ui.video_volume_debounce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.theme_ui.video_volume_debounce = None;
                    this.flush_video_volume(cx);
                });
            }));
        } else {
            self.flush_video_volume(cx);
        }
    }

    pub(super) fn render_video_volume(
        &self,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let slider = &self.theme_ui.video_volume_slider;
        let focus = &self.theme_ui.video_volume_focus;
        let value = slider.read(cx).value().start().round() as u8;
        let volume_label = crate::tr!("media.video_volume"; value = value);
        let muted = self.themes.video_muted || self.themes.global_muted;
        let icon = if muted || value == 0 {
            IconName::VolumeX
        } else {
            IconName::Volume2
        };
        let mute_label = if muted {
            crate::tr!("media.video_unmute")
        } else {
            crate::tr!("media.video_muted")
        };
        let ring = cx.theme().ring;
        let tooltip_slider = slider.clone();
        let mut trigger = Button::new("wallpaper-volume-trigger")
            .ghost()
            .small()
            .icon(icon)
            .accessibility_label(volume_label);
        // Ordinary GPUI tooltips dismiss on scroll; keep this one visible so
        // the percentage can follow the wheel without moving the pointer.
        trigger.interactivity().hoverable_tooltip(move |_, cx| {
            let slider = tooltip_slider.clone();
            cx.new(|cx| {
                // A visible tooltip owns its observation until dismissed.
                cx.observe(&slider, |_, _, cx| cx.notify()).detach();
                Tooltip::element(move |_, cx| {
                    let value = slider.read(cx).value().start().round() as u8;
                    div().child(crate::tr!("media.video_volume"; value = value))
                })
            })
            .into()
        });
        let popover = Popover::new("wallpaper-volume")
            .anchor(Anchor::BottomCenter)
            .trigger(trigger)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .child(format!("{value}%"))
                    .child(
                        div()
                            .id("wallpaper-volume-slider")
                            .track_focus(focus)
                            .key_context("VideoVolume")
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().transparent)
                            .focus_visible(move |style| style.border_color(ring))
                            .when(!disabled, |this| {
                                this.on_action(cx.listener(
                                    |this, _: &DecreaseVideoVolume, window, cx| {
                                        this.step_video_volume(-1, false, window, cx);
                                    },
                                ))
                                .on_action(cx.listener(
                                    |this, _: &IncreaseVideoVolume, window, cx| {
                                        this.step_video_volume(1, false, window, cx);
                                    },
                                ))
                            })
                            .child(
                                Slider::new(slider)
                                    .vertical()
                                    .disabled(disabled)
                                    .accessibility_label(crate::tr!("media.video_volume_range")),
                            ),
                    )
                    .child(
                        Button::new("wallpaper-mute")
                            .ghost()
                            .small()
                            .icon(if muted {
                                IconName::VolumeX
                            } else {
                                IconName::Volume2
                            })
                            .selected(muted)
                            .tooltip(mute_label)
                            .accessibility_label(mute_label)
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let operation =
                                    if this.themes.global_muted && !this.themes.video_muted {
                                        Operation::GlobalMuted(false)
                                    } else {
                                        Operation::VideoMuted(!this.themes.video_muted)
                                    };
                                this.run(operation, window, cx);
                            })),
                    ),
            );
        div()
            .id("wallpaper-volume-wheel")
            .flex_shrink_0()
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                if !this.loaded
                    || this.theme_ui.video_volume_adjusting
                    || (disabled && !this.theme_ui.video_volume_saving)
                {
                    return;
                }
                let delta = event.delta.pixel_delta(px(1.)).y;
                let step = match delta.partial_cmp(&px(0.)) {
                    Some(std::cmp::Ordering::Greater) => 5,
                    Some(std::cmp::Ordering::Less) => -5,
                    _ => return,
                };
                cx.stop_propagation();
                this.step_video_volume(step, true, window, cx);
            }))
            .child(popover)
    }

    pub(super) fn take_pending_theme_effects(
        &mut self,
        cx: &App,
    ) -> Option<(u8, u8, ComposerTransparency, bool)> {
        if !self.theme_ui.dirty || self.theme_ui.adjusting {
            return None;
        }
        self.theme_ui.dirty = false;
        self.theme_ui.synced = false;
        self.themes.selected.as_ref()?;
        let panel = self.theme_ui.panel_slider.read(cx).value().start().round() as u8;
        let wallpaper = self
            .theme_ui
            .wallpaper_slider
            .read(cx)
            .value()
            .start()
            .round() as u8;
        let percent = |slider: &Entity<SliderState>| slider.read(cx).value().start().round() as u8;
        let composer = ComposerTransparency {
            normal: percent(&self.theme_ui.composer_slider),
            occluded: percent(&self.theme_ui.composer_occluded_slider),
        };
        Some((panel, wallpaper, composer, self.theme_ui.full_ui))
    }

    fn theme_targets(&self) -> Vec<String> {
        if self.theme_ui.multi_select {
            self.theme_ui.checked.iter().cloned().collect()
        } else {
            self.theme_ui.selected.iter().cloned().collect()
        }
    }

    fn switch_selected_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.theme_ui.multi_select
            && self.loaded
            && !self.operation_pending()
            && self.theme_ui.selected.is_some()
            && self.theme_ui.selected != self.themes.selected
        {
            self.run(
                Operation::SelectTheme(self.theme_ui.selected.clone()),
                window,
                cx,
            );
        }
    }

    pub(super) fn select_applied_theme(&mut self) {
        self.theme_ui.multi_select = false;
        self.theme_ui.selected = self.themes.selected.clone();
    }

    pub(super) fn scroll_to_selected_theme(&self) {
        if self.theme_ui.media.mode != crate::media_library::MediaMode::Themes {
            self.scroll_to_selected_media();
            return;
        }
        if let Some(index) = self
            .themes
            .themes
            .iter()
            .position(|theme| Some(&theme.id) == self.theme_ui.selected.as_ref())
        {
            self.theme_ui
                .scroll
                .scroll_to_item(index / self.theme_columns(), ScrollStrategy::Nearest);
        }
    }

    fn move_theme_selection(&mut self, direction: isize, cx: &mut Context<Self>) {
        if !self.loaded || self.operation_pending() || self.themes.themes.is_empty() {
            return;
        }
        let current = self
            .themes
            .themes
            .iter()
            .position(|theme| Some(&theme.id) == self.theme_ui.selected.as_ref())
            .unwrap_or(0);
        let next = current
            .saturating_add_signed(direction)
            .min(self.themes.themes.len() - 1);
        self.theme_ui.selected = Some(self.themes.themes[next].id.clone());
        self.scroll_to_selected_theme();
        cx.notify();
    }

    fn click_theme(
        &mut self,
        key: &str,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.loaded || self.operation_pending() {
            return;
        }
        window.focus(&self.theme_focus, cx);
        if self.theme_ui.multi_select {
            self.toggle_theme_checked(key, cx);
            return;
        }
        self.theme_ui.selected = Some(key.into());
        cx.notify();
        if event.click_count() == 2 {
            self.switch_selected_theme(window, cx);
        }
    }

    fn toggle_theme_checked(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.loaded || self.operation_pending() {
            return;
        }
        self.theme_ui.selected = Some(id.into());
        if !self.theme_ui.checked.remove(id) {
            self.theme_ui.checked.insert(id.into());
        }
        cx.notify();
    }

    fn select_all_themes(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || self.operation_pending() {
            return;
        }
        self.theme_ui.multi_select = true;
        self.theme_ui.checked = self
            .themes
            .themes
            .iter()
            .map(|theme| theme.id.clone())
            .collect();
        cx.notify();
    }

    pub(super) fn render_theme_sort(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let order = self.theme_ui.order;
        Button::new("theme-order")
            .outline()
            .small()
            .label(order.label())
            .icon(IconName::ChevronDown)
            .accessibility_label(crate::tr!("theme_panel.sort"))
            .disabled(!self.loaded || self.operation_pending())
            .dropdown_menu(move |mut menu, _, _| {
                for choice in ThemeOrder::ALL {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(choice.label())
                            .checked(choice == order)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    if this.operation_pending() {
                                        return;
                                    }
                                    this.theme_ui.order = choice;
                                    this.theme_ui.view.set_order(choice);
                                    sort_themes(choice, &mut this.themes.themes);
                                    this.theme_ui.media.sort(choice);
                                    this.save_theme_view(cx);
                                    this.scroll_to_selected_theme();
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }

    fn render_theme_row(&self, theme: &ThemeEntry, cx: &mut Context<Self>) -> impl IntoElement {
        let key = theme.id.clone();
        let check_key = key.clone();
        let folder_key = key.clone();
        let edit_key = key.clone();
        let context_key = key.clone();
        let view = cx.entity().downgrade();
        let active = self.themes.selected.as_ref() == Some(&key);
        let disabled = !self.loaded || self.operation_pending();
        let status = if active {
            crate::tr!("history_window.in_use")
        } else {
            crate::tr!("view.ready_to_switch")
        };
        div()
            .id(SharedString::from(format!("theme-row:{key}")))
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .min_w_0()
            .px_3()
            .py_0p5()
            .h(rems(self.theme_ui.view.list_height() + 0.25))
            .children(self.theme_ui.multi_select.then(|| {
                Checkbox::new(SharedString::from(format!("check-theme:{check_key}")))
                    .checked(self.theme_ui.checked.contains(&check_key))
                    .disabled(disabled)
                    .accessibility_label(crate::tr!("theme_panel.select_named"; name = theme.name))
                    .on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.toggle_theme_checked(&check_key, cx)
                        }),
                    )
            }))
            .child(
                Button::new(SharedString::from(format!("theme:{key}")))
                    .ghost()
                    .small()
                    .selected(if self.theme_ui.multi_select {
                        self.theme_ui.checked.contains(&key)
                    } else {
                        self.theme_ui.selected.as_ref() == Some(&key)
                    })
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .disabled(disabled)
                    .accessibility_label(
                        crate::tr!("theme_panel.row_label"; name = theme.name, status = status),
                    )
                    .tooltip(crate::tr!("theme_panel.row_help"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .w_full()
                            .h_full()
                            .min_w_0()
                            .child(thumbnail::render(
                                theme.preview.as_ref(),
                                rems(self.theme_ui.view.list_height() - 0.75),
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .font_semibold()
                                            .truncate()
                                            .w_full()
                                            .when(active, |this| {
                                                this.text_color(cx.theme().success)
                                            })
                                            .child(theme.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .w_full()
                                            .child(theme_folder_name(&theme.id)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_end()
                                    .h_full()
                                    .justify_center()
                                    .gap_0p5()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if active {
                                                cx.theme().success
                                            } else {
                                                cx.theme().muted_foreground
                                            })
                                            .child(status),
                                    )
                                    .children((!theme.version.is_empty()).then(|| {
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!("v{}", theme.version))
                                    })),
                            ),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.click_theme(&key, event, window, cx);
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("edit-theme:{edit_key}")))
                    .ghost()
                    .icon(IconName::FilePen)
                    .accessibility_label(crate::tr!("theme_panel.edit"))
                    .tooltip(crate::tr!("theme_panel.edit"))
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_theme(edit_key.clone(), window, cx)
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("theme-folder:{folder_key}")))
                    .ghost()
                    .icon(IconName::FolderOpen)
                    .accessibility_label(crate::tr!("theme_controls.open_theme_folder"))
                    .tooltip(crate::tr!("theme_controls.open_theme_folder"))
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run(Operation::OpenTheme(folder_key.clone()), window, cx)
                    })),
            )
            .context_menu(theme_context_menu(context_key, view))
    }

    pub(super) fn render_theme_panel(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let inline_effects = window.viewport_size().width >= window.rem_size() * 48.;
        if self.theme_ui.media.mode != crate::media_library::MediaMode::Themes {
            return self
                .render_media_panel(inline_effects, cx)
                .into_any_element();
        }
        let disabled = self.operation_pending() || !self.loaded;
        let count = self.themes.themes.len();
        let loading = self.checking_themes || (!self.loaded && self.operation_pending());
        let entity = cx.entity();
        let grid_observer = self.theme_grid_observer(cx);
        let columns = self.theme_columns();
        let layout = self.theme_ui.view.layout();
        // Size is part of the measurement identity, not the theme's identity.
        // GPUI Fast can cache virtual-list geometry between frames.
        let list_id = (
            layout.list_id(),
            usize::from(self.theme_ui.view.size(layout)),
        );
        div().id("themes-panel").flex().flex_col().flex_1().min_w_0().min_h_0()
            .child(self.render_library_header(cx))
            .child(div().flex().items_center().flex_shrink_0().flex_wrap().gap_2().px_3().py_2()
                .child(div().font_semibold().flex_1().child(crate::tr!("theme_panel.themes"; count = count)))
                .child(self.render_theme_layout(cx))
                .child(Button::new("theme-multi-select").outline().small().selected(self.theme_ui.multi_select)
                    .label(if self.theme_ui.multi_select { crate::tr!("view.done") } else { crate::tr!("view.select") })
                    .disabled(disabled || count == 0)
                    .on_click(cx.listener(|this, _, _, cx| { this.theme_ui.multi_select = !this.theme_ui.multi_select; this.theme_ui.checked.clear(); cx.notify(); })))
                .children(self.theme_ui.multi_select.then(|| Button::new("select-all-themes").ghost().small().label(crate::tr!("view.select_all"))
                    .disabled(disabled || self.theme_ui.checked.len() == count).on_click(cx.listener(|this, _, _, cx| this.select_all_themes(cx)))))
                .children(self.theme_ui.multi_select.then(|| Button::new("clear-theme-selection").ghost().small().label(crate::tr!("view.deselect_all"))
                    .disabled(disabled || self.theme_ui.checked.is_empty()).on_click(cx.listener(|this, _, _, cx| { this.theme_ui.checked.clear(); cx.notify(); }))))
                .child(self.render_theme_sort(cx))
                .child(Button::new("import-theme").outline().small().icon(IconName::FileUp).label(crate::tr!("theme_controls.import"))
                    .tooltip(crate::tr!("theme_controls.import_theme_zips_or_background_images_multiple_files")).disabled(disabled)
                    .on_click(cx.listener(|this, _, window, cx| this.import_theme(window, cx))))
                .child(self.render_gallery_button(disabled, cx))
                .child(self.render_library_folder_button(disabled, cx))
                .child(self.render_thumbnail_cache_button(cx)))
            .child(self.render_drop_hint(crate::media_library::MediaMode::Themes, cx))
            .child(div().on_children_prepainted(grid_observer).id("theme-drop-target").flex().flex_col().flex_1().min_h_0().relative().track_focus(&self.theme_focus).key_context("Themes")
                .can_drop(move |value, _, _| !disabled && value.is::<ExternalPaths>())
                .drag_over::<ExternalPaths>(move |style, _, _, cx| if !disabled { style.bg(cx.theme().muted) } else { style })
                .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| this.import_dropped_files(files, window, cx)))
                .on_action(cx.listener(|this, _: &PreviousProfile, _, cx| this.move_theme_selection(-(this.theme_columns() as isize), cx)))
                .on_action(cx.listener(|this, _: &NextProfile, _, cx| this.move_theme_selection(this.theme_columns() as isize, cx)))
                .on_action(cx.listener(|this, _: &PreviousTheme, _, cx| this.move_theme_selection(-1, cx)))
                .on_action(cx.listener(|this, _: &NextTheme, _, cx| this.move_theme_selection(1, cx)))
                .on_action(cx.listener(|this, _: &FirstTheme, _, cx| this.move_theme_selection(isize::MIN, cx)))
                .on_action(cx.listener(|this, _: &LastTheme, _, cx| this.move_theme_selection(isize::MAX, cx)))
                .on_action(cx.listener(|this, _: &SwitchProfile, window, cx| this.switch_selected_theme(window, cx)))
                .on_action(cx.listener(|this, _: &DeleteThemes, window, cx| this.confirm_delete_themes(this.theme_targets(), window, cx)))
                .on_action(cx.listener(|this, _: &SelectAllThemes, _, cx| this.select_all_themes(cx)))
                .on_action(cx.listener(|this, _: &ToggleThemeSelection, _, cx| {
                    if this.theme_ui.multi_select && let Some(id) = this.theme_ui.selected.clone() {
                        this.toggle_theme_checked(&id, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &EditSelectedTheme, window, cx| {
                    if let Some(id) = this.theme_ui.selected.clone() { this.edit_theme(id, window, cx); }
                }))
                .child(if count == 0 {
                    div().flex().flex_col().flex_1().items_center().justify_center().gap_2().p_4()
                        .child(div().font_semibold().child(if loading { crate::tr!("theme_panel.loading") } else { crate::tr!("theme_panel.empty") }))
                        .children((!loading).then(|| div().text_xs().text_color(cx.theme().muted_foreground).child(self.themes.library_error.clone().unwrap_or_else(|| crate::tr!("theme_panel.empty_help").into())))).into_any_element()
                } else {
                    uniform_list(list_id, count.div_ceil(columns), move |range, _, cx| entity.update(cx, |this, cx| {
                        range.map(|ix| match layout {
                            ThemeLayout::List => this.render_theme_row(&this.themes.themes[ix], cx).into_any_element(),
                            ThemeLayout::Grid => this.render_theme_grid_row(ix, columns, cx).into_any_element(),
                        }).collect()
                    })).track_scroll(&self.theme_ui.scroll).w_full().flex_1().min_h_0().into_any_element()
                }).child(Scrollbar::vertical(&self.theme_ui.scroll).viewport_from_layout()))
            .child(self.render_theme_actions(inline_effects, cx)).into_any_element()
    }

    fn selected_theme(&self) -> Option<&ThemeEntry> {
        self.themes
            .themes
            .iter()
            .find(|theme| Some(&theme.id) == self.theme_ui.selected.as_ref())
    }

    pub(super) fn theme_selection_status(&self) -> String {
        let media = &self.theme_ui.media;
        if media.mode != crate::media_library::MediaMode::Themes {
            return media.selected().map_or_else(
                || crate::tr!("media.select_first").into(),
                |entry| crate::tr!("theme_panel.selected"; name = entry.name),
            );
        }
        if self.theme_ui.multi_select {
            return crate::tr!("theme_panel.selected_count"; count = self.theme_ui.checked.len());
        }
        self.selected_theme().map_or_else(
            || crate::tr!("theme_panel.select_first").into(),
            |theme| crate::tr!("theme_panel.selected"; name = theme.name),
        )
    }

    fn render_theme_actions(
        &self,
        inline_effects: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let disabled = self.operation_pending() || !self.loaded;
        let effects_disabled = disabled || self.themes.selected.is_none() || !self.theme_ui.synced;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("switch-theme")
                            .primary()
                            .icon(IconName::ArrowLeftRight)
                            .label(crate::tr!("theme_panel.switch"))
                            .disabled(
                                disabled
                                    || self.theme_ui.multi_select
                                    || self.selected_theme().is_none()
                                    || self.theme_ui.selected == self.themes.selected,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.switch_selected_theme(window, cx)
                            })),
                    )
                    .children(cfg!(any(windows, target_os = "macos")).then(|| {
                        #[cfg(any(windows, target_os = "macos"))]
                        return Button::new("preview-selected-theme")
                            .outline()
                            .icon(IconName::Eye)
                            .label(crate::tr!("media.preview"))
                            .disabled(
                                disabled
                                    || self.theme_ui.multi_select
                                    || self
                                        .selected_theme()
                                        .is_none_or(|theme| theme.preview.is_none()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(theme) = this.selected_theme()
                                    && let Some(source) = super::preview_window::theme_source(theme)
                                {
                                    this.open_media_preview(&theme.name.clone(), source, cx);
                                }
                            }));
                        #[cfg(not(any(windows, target_os = "macos")))]
                        unreachable!()
                    }))
                    .child(
                        Button::new("edit-selected-theme")
                            .outline()
                            .icon(IconName::FilePen)
                            .label(crate::tr!("theme_panel.edit"))
                            .disabled(
                                disabled
                                    || self.theme_ui.multi_select
                                    || self.selected_theme().is_none(),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(id) =
                                    this.selected_theme().map(|theme| theme.id.clone())
                                {
                                    this.edit_theme(id, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("disable-theme")
                            .outline()
                            .label(crate::tr!("shell.theme_off"))
                            .disabled(disabled || self.themes.selected.is_none())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run(Operation::SelectTheme(None), window, cx)
                            })),
                    )
                    .child(
                        Checkbox::new("full-theme-ui")
                            .ml_2()
                            .flex_shrink_0()
                            .label(crate::tr!("theme_controls.full_ui"))
                            // Media keeps its own switch per item; themes share one.
                            .tooltip(format!(
                                "{}\n{}",
                                crate::tr!("theme_controls.mode_help"),
                                if self.themes.media_path().is_some() {
                                    crate::tr!("theme_panel.media_effects_help")
                                } else {
                                    crate::tr!("theme_panel.effects_help")
                                },
                            ))
                            .checked(self.theme_ui.full_ui)
                            .disabled(effects_disabled)
                            .on_click(cx.listener(|this, value, _, cx| {
                                this.theme_ui.full_ui = *value;
                                this.theme_ui.dirty = true;
                                this.flush_theme_effects(cx);
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("delete-theme")
                            .danger()
                            .small()
                            .icon(IconName::Trash)
                            .label(if self.theme_ui.multi_select {
                                crate::tr!("view.delete"; arg0 = self.theme_ui.checked.len())
                            } else {
                                crate::tr!("view.delete_2").into()
                            })
                            .disabled(disabled || self.theme_targets().is_empty())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_delete_themes(this.theme_targets(), window, cx)
                            })),
                    ),
            )
            .child(self.render_effect_sliders(inline_effects, effects_disabled, cx))
    }

    pub(super) fn render_effect_sliders(
        &self,
        inline: bool,
        disabled: bool,
        cx: &App,
    ) -> impl IntoElement {
        let panel = &self.theme_ui;
        let controls = [
            (
                &panel.panel_slider,
                "theme_controls.panel_transparency",
                "theme_controls.compact_panel",
                "theme_editor.panel_transparency",
            ),
            (
                &panel.wallpaper_slider,
                "theme_controls.theme_transparency",
                "theme_controls.compact_theme",
                "theme_editor.wallpaper_transparency",
            ),
            (
                &panel.composer_slider,
                "theme_controls.composer_transparency",
                "theme_controls.compact_composer",
                "theme_editor.composer_transparency",
            ),
            (
                &panel.composer_occluded_slider,
                "theme_controls.composer_occluded_transparency",
                "theme_controls.compact_composer_scrolled",
                "theme_editor.composer_occluded_transparency",
            ),
        ];
        div().flex().gap_4().children(controls.into_iter().map(
            |(state, label, short_label, title)| {
                let value = state.read(cx).value().start().round() as u8;
                let title = crate::i18n::text(title);
                let slider = Slider::new(state)
                    .w_full()
                    .disabled(disabled)
                    .accessibility_label(title);
                if !inline {
                    return effect_slider_column(label, value, slider);
                }
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .id(short_label)
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .gap_1()
                            .text_xs()
                            .tooltip(move |window, cx| Tooltip::new(title).build(window, cx))
                            .child(crate::i18n::text(short_label))
                            .child(div().w_8().text_right().child(format!("{value}%"))),
                    )
                    .child(div().flex_1().min_w_0().child(slider))
            },
        ))
    }
}

pub(super) fn effect_slider_column(label: &str, value: u8, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_xs()
                .truncate()
                .child(crate::i18n::format(label, &[("arg0", value.to_string())])),
        )
        .child(control)
}

fn theme_folder_name(id: &str) -> String {
    std::path::Path::new(id)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(id)
        .to_owned()
}

fn theme_context_menu(
    key: String,
    view: WeakEntity<Switcher>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu {
    move |mut menu, _, cx| {
        let Some(owner) = view.upgrade() else {
            return menu;
        };
        let disabled = !owner.read(cx).loaded || owner.read(cx).operation_pending();
        let active = owner.read(cx).themes.selected.as_ref() == Some(&key);
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(theme) = owner
            .read(cx)
            .themes
            .themes
            .iter()
            .find(|theme| theme.id == key)
            && theme.preview.is_some()
        {
            let owner = view.clone();
            let id = key.clone();
            menu = menu.item(
                PopupMenuItem::new(crate::tr!("media.preview"))
                    .icon(IconName::Eye)
                    .disabled(disabled)
                    .on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if let Some(theme) =
                                this.themes.themes.iter().find(|theme| theme.id == id)
                                && let Some(source) = super::preview_window::theme_source(theme)
                            {
                                this.open_media_preview(&theme.name.clone(), source, cx);
                            }
                        });
                    }),
            );
        }
        for (label, icon, command) in [
            (
                crate::tr!("theme_panel.switch"),
                IconName::ArrowLeftRight,
                0,
            ),
            (crate::tr!("theme_panel.edit"), IconName::FilePen, 1),
            (
                crate::tr!("theme_controls.open_theme_folder"),
                IconName::FolderOpen,
                2,
            ),
            (crate::tr!("view.delete_2"), IconName::Trash, 3),
        ] {
            if command == 3 {
                menu = menu.separator();
            }
            let view = view.clone();
            let id = key.clone();
            menu = menu.item(
                PopupMenuItem::new(label)
                    .icon(icon)
                    .disabled(disabled || (command == 0 && active))
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| match command {
                            0 => this.run(Operation::SelectTheme(Some(id.clone())), window, cx),
                            1 => this.edit_theme(id.clone(), window, cx),
                            2 => this.run(Operation::OpenTheme(id.clone()), window, cx),
                            _ => {
                                let ids = if this.theme_ui.multi_select
                                    && this.theme_ui.checked.contains(&id)
                                {
                                    this.theme_targets()
                                } else {
                                    vec![id.clone()]
                                };
                                this.confirm_delete_themes(ids, window, cx);
                            }
                        });
                    }),
            );
        }
        menu
    }
}

#[cfg(test)]
mod tests {
    use super::{ThemeEntry, ThemeOrder, sort_themes, theme_folder_name};

    #[test]
    fn subtitle_only_shows_the_theme_folder_name() {
        let path = std::path::Path::new("Themes").join("雪山-theme");
        assert_eq!(theme_folder_name(path.to_str().unwrap()), "雪山-theme");
        assert_eq!(theme_folder_name("/theme-library/same-name/"), "same-name");
        #[cfg(target_os = "windows")]
        assert_eq!(
            theme_folder_name(r"E:\project\Themes\emilia-moonlight"),
            "emilia-moonlight"
        );
    }

    #[test]
    fn theme_sort_is_stable_by_identity_and_uses_modification_time() {
        let mut themes = vec![
            ThemeEntry {
                id: "b".into(),
                name: "Same".into(),
                version: String::new(),
                modified: 20,
                created: 5,
                preview: None,
            },
            ThemeEntry {
                id: "a".into(),
                name: "same".into(),
                version: String::new(),
                modified: 10,
                created: 15,
                preview: None,
            },
        ];
        sort_themes(ThemeOrder::NameAsc, &mut themes);
        assert_eq!(themes[0].id, "a");
        sort_themes(ThemeOrder::ModifiedDesc, &mut themes);
        assert_eq!(themes[0].id, "b");
        sort_themes(ThemeOrder::ModifiedAsc, &mut themes);
        assert_eq!(themes[0].id, "a");
    }
}
