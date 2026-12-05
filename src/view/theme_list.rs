use super::*;
use crate::themes::ThemeEntry;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::menu::PopupMenu;
use preferences::{PreferenceWriter, ThemeLayout, ThemeView};
mod grid;
mod preferences;
mod thumbnail;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ThemeOrder {
    #[default]
    Name,
    Newest,
    Oldest,
}

impl ThemeOrder {
    fn label(self) -> &'static str {
        match self {
            Self::Name => crate::tr!("view.name_a_z"),
            Self::Newest => crate::tr!("theme_panel.newest"),
            Self::Oldest => crate::tr!("theme_panel.oldest"),
        }
    }

    fn apply(self, themes: &mut [ThemeEntry]) {
        themes.sort_by(|a, b| {
            let time = match self {
                Self::Name => std::cmp::Ordering::Equal,
                Self::Newest => b.modified.cmp(&a.modified),
                Self::Oldest => a.modified.cmp(&b.modified),
            };
            time.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
    }
}

pub(super) struct ThemePanel {
    selected: Option<String>,
    multi_select: bool,
    checked: BTreeSet<String>,
    order: ThemeOrder,
    view: ThemeView,
    preference_writer: PreferenceWriter,
    list_size_slider: Entity<SliderState>,
    grid_size_slider: Entity<SliderState>,
    grid_columns: usize,
    scroll: UniformListScrollHandle,
    panel_slider: Entity<SliderState>,
    wallpaper_slider: Entity<SliderState>,
    full_ui: bool,
    dirty: bool,
    adjusting: bool,
    pub(super) synced: bool,
    pub(super) editor_closed: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl ThemePanel {
    pub(super) fn new(path: PathBuf, cx: &mut Context<Switcher>) -> Self {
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
        let list_size_slider = cx.new(|_| slider(f32::from(view.size(ThemeLayout::List))));
        let grid_size_slider = cx.new(|_| slider(f32::from(view.size(ThemeLayout::Grid))));
        let mut subscriptions: Vec<_> = [&panel_slider, &wallpaper_slider]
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
        for (layout, slider) in [(ThemeLayout::List, &list_size_slider), (ThemeLayout::Grid, &grid_size_slider)] {
            subscriptions.push(cx.subscribe(slider, move |this, _, event: &SliderEvent, cx| {
                match event {
                    SliderEvent::Change(value) => {
                        if this.theme_ui.view.set_size(layout, value.start()) {
                            this.theme_ui.scroll = UniformListScrollHandle::new();
                            this.scroll_to_selected_theme();
                            cx.notify();
                        }
                    }
                    SliderEvent::Release(_) => this.save_theme_view(cx),
                }
            }));
        }
        subscriptions.push(cx.on_app_quit(|this, _| {
            let reply = this.theme_ui.preference_writer.save(this.theme_ui.view);
            async move {
                if let Ok(Err(error)) = reply.recv().await {
                    eprintln!("Could not save theme view preferences: {error}");
                }
            }
        }));
        Self {
            selected: None,
            multi_select: false,
            checked: BTreeSet::new(),
            order: ThemeOrder::default(),
            view,
            preference_writer,
            list_size_slider,
            grid_size_slider,
            grid_columns: 1,
            scroll: UniformListScrollHandle::new(),
            panel_slider,
            wallpaper_slider,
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
    pub(super) fn accept_theme_snapshot(
        &mut self,
        mut snapshot: ThemeSnapshot,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        self.theme_ui.order.apply(&mut snapshot.themes);
        let unchanged = self.themes.selected == snapshot.selected
            && self.themes.status == snapshot.status
            && self.themes.transparency == snapshot.transparency
            && self.themes.wallpaper_reveal == snapshot.wallpaper_reveal
            && self.themes.full_ui == snapshot.full_ui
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
        self.themes = snapshot;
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
                        this.theme_ui.full_ui = this.themes.full_ui;
                    }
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
        let Some((panel, wallpaper, full_ui)) = self.take_pending_theme_effects(cx) else {
            return;
        };
        self.run_with_origin(Operation::ThemeEffects(panel, wallpaper, full_ui), None, cx);
    }

    pub(super) fn take_pending_theme_effects(&mut self, cx: &App) -> Option<(u8, u8, bool)> {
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
        Some((panel, wallpaper, self.theme_ui.full_ui))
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

    pub(super) fn scroll_to_selected_theme(&self) {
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

    fn click_theme(&mut self, key: &str, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    fn render_theme_sort(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
                for choice in [ThemeOrder::Name, ThemeOrder::Newest, ThemeOrder::Oldest] {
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
                                    choice.apply(&mut this.themes.themes);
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

    pub(super) fn render_theme_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.operation_pending() || !self.loaded;
        let count = self.themes.themes.len();
        let current = self
            .themes
            .themes
            .iter()
            .find(|theme| Some(&theme.id) == self.themes.selected.as_ref());
        let entity = cx.entity();
        let grid_observer = self.theme_grid_observer(cx);
        let columns = self.theme_columns();
        let layout = self.theme_ui.view.layout();
        // Size is part of the measurement identity, not the theme's identity.
        // GPUI Fast can cache virtual-list geometry between frames.
        let list_id = (layout.list_id(), usize::from(self.theme_ui.view.size(layout)));
        div().id("themes-panel").flex().flex_col().flex_1().min_w_0().min_h_0()
            .child(div().flex().items_center().flex_shrink_0().gap_3().px_3().py_2().border_b_1().border_color(cx.theme().border)
                .child(div().flex().flex_col().flex_1().min_w_0().gap_0p5()
                    .child(div().font_semibold().truncate().child(crate::tr!("theme_panel.current"; name = current.map_or(crate::tr!("shell.theme_off"), |theme| theme.name.as_str()))))
                    .child(div().text_xs().truncate().text_color(cx.theme().muted_foreground).child(self.themes.status.message())))
                .child(Button::new("theme-gallery").outline().icon(IconName::ExternalLink).label(crate::tr!("theme_panel.gallery"))
                    .disabled(disabled).on_click(cx.listener(|this, _, _, cx| this.open_theme_gallery(cx))))
                .child(Button::new("theme-library-folder").outline().icon(IconName::FolderOpen).label(crate::tr!("theme_panel.library_folder_btn_label"))
                    .tooltip(crate::tr!("theme_panel.library_folder_tooltip")).accessibility_label(crate::tr!("theme_panel.library_folder_tooltip"))
                    .disabled(disabled).on_click(cx.listener(|this, _, window, cx| this.run(Operation::OpenThemes, window, cx)))))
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
                    .on_click(cx.listener(|this, _, window, cx| this.import_theme(window, cx)))))
            .child(div().flex().flex_col().flex_1().min_h_0().relative().track_focus(&self.theme_focus).key_context("Themes")
                .on_children_prepainted(grid_observer)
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
                        .child(div().font_semibold().child(crate::tr!("theme_panel.empty")))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(crate::tr!("theme_panel.empty_help"))).into_any_element()
                } else {
                    uniform_list(list_id, count.div_ceil(columns), move |range, _, cx| entity.update(cx, |this, cx| {
                        range.map(|ix| match layout {
                            ThemeLayout::List => this.render_theme_row(&this.themes.themes[ix], cx).into_any_element(),
                            ThemeLayout::Grid => this.render_theme_grid_row(ix, columns, cx).into_any_element(),
                        }).collect()
                    })).track_scroll(&self.theme_ui.scroll).w_full().flex_1().min_h_0().into_any_element()
                }).child(Scrollbar::vertical(&self.theme_ui.scroll).viewport_from_layout()))
            .child(self.render_theme_actions(cx))
    }

    fn render_theme_actions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.operation_pending() || !self.loaded;
        let effects_disabled = disabled || self.themes.selected.is_none() || !self.theme_ui.synced;
        let selected = self
            .themes
            .themes
            .iter()
            .find(|theme| Some(&theme.id) == self.theme_ui.selected.as_ref());
        div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(div().truncate().child(if self.theme_ui.multi_select {
                crate::tr!("theme_panel.selected_count"; count = self.theme_ui.checked.len())
            } else {
                selected.map_or_else(
                    || crate::tr!("theme_panel.select_first").into(),
                    |theme| crate::tr!("theme_panel.selected"; name = theme.name),
                )
            }))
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
                                    || selected.is_none()
                                    || self.theme_ui.selected == self.themes.selected,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.switch_selected_theme(window, cx)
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
                            .tooltip(format!(
                                "{}\n{}",
                                crate::tr!("theme_controls.mode_help"),
                                crate::tr!("theme_panel.effects_help"),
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(self.render_effect_slider(false, effects_disabled, cx))
                    .child(self.render_effect_slider(true, effects_disabled, cx)),
            )
    }

    fn render_effect_slider(&self, wallpaper: bool, disabled: bool, cx: &App) -> impl IntoElement {
        let slider = if wallpaper {
            &self.theme_ui.wallpaper_slider
        } else {
            &self.theme_ui.panel_slider
        };
        let value = slider.read(cx).value().start().round() as u8;
        div()
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(div().text_xs().flex_shrink_0().child(if wallpaper {
                crate::tr!("theme_controls.theme_transparency"; arg0 = value)
            } else {
                crate::tr!("theme_controls.panel_transparency"; arg0 = value)
            }))
            .child(
                Slider::new(slider)
                    .flex_1()
                    .min_w_0()
                    .disabled(disabled)
                    .accessibility_label(if wallpaper {
                        crate::tr!("theme_controls.wallpaper_reveal_0_to_100")
                    } else {
                        crate::tr!("theme_controls.panel_transparency_0_to_100")
                    }),
            )
    }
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
        for (label, icon, command) in [
            (crate::tr!("theme_panel.switch"), IconName::ArrowLeftRight, 0),
            (crate::tr!("theme_panel.edit"), IconName::FilePen, 1),
            (crate::tr!("theme_controls.open_theme_folder"), IconName::FolderOpen, 2),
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
                                let ids = if this.theme_ui.multi_select && this.theme_ui.checked.contains(&id) {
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
    use super::{ThemeEntry, ThemeOrder, theme_folder_name};

    #[test]
    fn subtitle_only_shows_the_theme_folder_name() {
        let path = std::path::Path::new("Themes").join("雪山-theme");
        assert_eq!(theme_folder_name(path.to_str().unwrap()), "雪山-theme");
        assert_eq!(theme_folder_name("/theme-library/same-name/"), "same-name");
        #[cfg(target_os = "windows")]
        assert_eq!(theme_folder_name(r"E:\project\Themes\emilia-moonlight"), "emilia-moonlight");
    }

    #[test]
    fn theme_sort_is_stable_by_identity_and_uses_modification_time() {
        let mut themes = vec![
            ThemeEntry {
                id: "b".into(),
                name: "Same".into(),
                version: String::new(),
                modified: 20,
                preview: None,
            },
            ThemeEntry {
                id: "a".into(),
                name: "same".into(),
                version: String::new(),
                modified: 10,
                preview: None,
            },
        ];
        ThemeOrder::Name.apply(&mut themes);
        assert_eq!(themes[0].id, "a");
        ThemeOrder::Newest.apply(&mut themes);
        assert_eq!(themes[0].id, "b");
        ThemeOrder::Oldest.apply(&mut themes);
        assert_eq!(themes[0].id, "a");
    }
}
