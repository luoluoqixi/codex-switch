use super::*;
use gpui_kit::component::{
    WindowExt,
    dialog::DialogButtonProps,
    select::{Select, SelectItem},
    slider::{Slider, SliderState},
};

#[derive(Clone)]
pub(super) struct ThemeChoice {
    id: String,
    name: SharedString,
}

impl ThemeChoice {
    pub(super) fn off() -> Self {
        Self {
            id: String::new(),
            name: crate::tr!("shell.theme_off").into(),
        }
    }
}

impl SelectItem for ThemeChoice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.name.clone()
    }
    fn value(&self) -> &Self::Value {
        &self.id
    }
}

struct ThemeEffectsControl {
    slider: Entity<SliderState>,
    wallpaper_slider: Entity<SliderState>,
    full_ui: bool,
    _subscriptions: [Subscription; 2],
}

impl ThemeEffectsControl {
    fn new(initial: u8, wallpaper_reveal: u8, full_ui: bool, cx: &mut Context<Self>) -> Self {
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(initial as f32)
        });
        let wallpaper_slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(wallpaper_reveal as f32)
        });
        let subscriptions = [
            cx.observe(&slider, |_, _, cx| cx.notify()),
            cx.observe(&wallpaper_slider, |_, _, cx| cx.notify()),
        ];
        Self {
            slider,
            wallpaper_slider,
            full_ui,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for ThemeEffectsControl {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .py_2()
            .child(
                Checkbox::new("full-theme-ui")
                    .label(crate::tr!("theme_controls.full_ui"))
                    .checked(self.full_ui)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        this.full_ui = *checked;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("theme_controls.mode_help")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(crate::tr!("theme_controls.wallpaper_reveal"; arg0 = self.wallpaper_slider.read(cx).value().start().round() as u8))
                    .child(Slider::new(&self.wallpaper_slider).accessibility_label(crate::tr!("theme_controls.wallpaper_reveal_0_to_100")))
                    .child(
                        div().flex().justify_between().text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(crate::tr!("theme_controls.0_hidden"))
                            .child(crate::tr!("theme_controls.100_original_wallpaper")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(crate::tr!("theme_controls.panel_transparency"; arg0 = self.slider.read(cx).value().start().round() as u8))
                    .child(Slider::new(&self.slider).accessibility_label(crate::tr!("theme_controls.panel_transparency_0_to_100")))
                    .child(
                        div().flex().justify_between().text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(crate::tr!("theme_controls.0_opaque"))
                            .child(crate::tr!("theme_controls.100_transparent")),
                    ),
            )
    }
}

impl Switcher {
    pub(crate) fn theme_snapshot(&self) -> &ThemeSnapshot {
        &self.themes
    }

    pub(crate) fn select_theme_from_tray(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.loaded && !self.operation_pending() {
            self.run_with_origin(Operation::SelectTheme(id), None, cx);
        }
    }

    pub(super) fn refresh_themes(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || self.operation_pending() || self.checking_themes {
            return;
        }
        self.checking_themes = true;
        let directory = self.snapshot.settings.theme_directory.clone();
        let revision = self.app_revision;
        let service = self.theme_service.clone();
        let job = cx.background_spawn(async move { service.snapshot(&directory) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.checking_themes = false;
                if this.operation_pending() {
                    return;
                }
                if revision != this.app_revision {
                    this.refresh_themes(cx);
                    return;
                }
                match result {
                    Ok(snapshot) => {
                        let unchanged = this.themes.selected == snapshot.selected
                            && this.themes.status == snapshot.status
                            && this.themes.transparency == snapshot.transparency
                            && this.themes.wallpaper_reveal == snapshot.wallpaper_reveal
                            && this.themes.full_ui == snapshot.full_ui
                            && this.themes.themes.len() == snapshot.themes.len()
                            && this
                                .themes
                                .themes
                                .iter()
                                .zip(&snapshot.themes)
                                .all(|(old, new)| old.id == new.id && old.name == new.name);
                        if unchanged && this.theme_select_synced {
                            return;
                        }
                        if this.themes.status != snapshot.status && snapshot.selected.is_some() {
                            this.message = snapshot.status.message();
                            this.is_error =
                                matches!(snapshot.status, crate::themes::ThemeStatus::Failed(_));
                        }
                        let mut choices = vec![ThemeChoice::off()];
                        choices.extend(snapshot.themes.iter().map(|theme| ThemeChoice {
                            id: theme.id.clone(),
                            name: theme.name.clone().into(),
                        }));
                        let selected = snapshot.selected.clone().unwrap_or_default();
                        this.themes = snapshot;
                        this.theme_select_synced = false;
                        let select = this.theme_select.clone();
                        let owner = cx.entity().downgrade();
                        // Updating the select needs its native window, and must happen
                        // after releasing the Switcher entity lease.
                        cx.defer(move |cx| {
                            let Some(window) = crate::shell::main_window_handle(cx) else {
                                return;
                            };
                            if cx
                                .update_window(window, |_, window, cx| {
                                    select.update(cx, |select, cx| {
                                        select.set_items(choices, window, cx);
                                        select.set_selected_value(&selected, window, cx);
                                    });
                                })
                                .is_ok()
                            {
                                let _ = owner.update(cx, |this, _| {
                                    if revision == this.app_revision {
                                        this.theme_select_synced = true;
                                    }
                                });
                            }
                        });
                        cx.notify();
                    }
                    Err(error) => this.show_theme_error(crate::tr!("theme_controls.could_not_read_the_theme_directory"; error = format!("{:#}", error)), cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn show_theme_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.message = message.clone();
        self.is_error = true;
        cx.notify();
        if self.last_theme_error.as_ref() == Some(&message) {
            return;
        }
        if self.prompt_open {
            self.pending_theme_error = Some(message);
            return;
        }
        let Some(origin) = crate::shell::main_window_handle(cx) else {
            self.pending_theme_error = Some(message);
            return;
        };
        self.prompt_open = true;
        self.last_theme_error = Some(message.clone());
        let owner = cx.entity().downgrade();
        cx.defer(move |cx| {
            let failed_owner = owner.clone();
            let failed_message = message.clone();
            // Tray commands may run after the main native window was closed.
            let origin = crate::shell::show_main(cx).unwrap_or(origin);
            if cx
                .update_window(origin, |_, window, cx| {
                    window.open_alert_dialog(cx, move |alert, _, _| {
                        let owner = owner.clone();
                        alert
                            .title(crate::tr!(
                                "theme_controls.could_not_complete_the_theme_operation"
                            ))
                            .description(message.clone())
                            .button_props(
                                DialogButtonProps::default()
                                    .ok_text(crate::tr!("theme_controls.ok")),
                            )
                            .on_close(move |_, _, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    this.prompt_open = false;
                                    cx.notify();
                                });
                            })
                    });
                })
                .is_err()
            {
                let _ = failed_owner.update(cx, |this, cx| {
                    this.prompt_open = false;
                    this.last_theme_error = None;
                    this.pending_theme_error = Some(failed_message);
                    cx.notify();
                });
            }
        });
    }

    fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() || !self.loaded {
            return;
        }
        self.prompt_open = true;
        let owner = cx.entity().downgrade();
        let origin = window.window_handle();
        cx.notify();
        cx.defer(move |cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some(crate::tr!("theme_controls.choose_zips_or_images").into()),
            });
            cx.spawn(async move |cx| {
                let result = receiver.await;
                cx.update(|cx| {
                    let _ =
                        owner.update(cx, |this, cx| {
                            this.prompt_open = false;
                            match result {
                                Ok(Ok(Some(paths))) => {
                                    if !paths.is_empty() {
                                        this.run_with_origin(
                                            Operation::ImportThemes(paths),
                                            Some(origin),
                                            cx,
                                        );
                                    }
                                }
                                Ok(Ok(None)) => {}
                                Ok(Err(error)) => this
                                    .show_theme_error(crate::tr!("theme_controls.could_not_select_theme_files"; error = format!("{:#}", error)), cx),
                                Err(_) => this
                                    .show_theme_error(crate::tr!("theme_controls.the_file_picker_returned_no_result_try_again").into(), cx),
                            }
                            cx.notify();
                        });
                });
            })
            .detach();
        });
    }

    fn show_theme_effects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() || self.themes.selected.is_none() {
            return;
        }
        self.prompt_open = true;
        let initial = self.themes.transparency;
        let wallpaper_reveal = self.themes.wallpaper_reveal;
        let full_ui = self.themes.full_ui;
        let owner = cx.entity().downgrade();
        let origin = window.window_handle();
        cx.notify();
        cx.defer(move |cx| {
            let failed_owner = owner.clone();
            if cx
                .update_window(origin, |_, window, cx| {
                    let control = cx.new(|cx| ThemeEffectsControl::new(initial, wallpaper_reveal, full_ui, cx));
                    window.open_alert_dialog(cx, move |alert, _, cx| {
                        let commit_owner = owner.clone();
                        let close_owner = owner.clone();
                        let mode_value = control.clone();
                        let busy = owner.upgrade().is_none_or(|owner| owner.read(cx).busy);
                        alert
                            .title(crate::tr!("theme_controls.theme_effects"))
                            .description(crate::tr!("theme_controls.adjust_the_interface_background_transparency_higher_values_make_the"))
                            .confirm()
                            .button_props(
                                DialogButtonProps::default()
                                    .ok_text(if busy { crate::tr!("theme_controls.applying") } else { crate::tr!("theme_controls.apply") })
                                    .cancel_text(crate::tr!("desktop.close")),
                            )
                            .child(control.clone())
                            .on_ok(move |_, window, cx| {
                                let value = mode_value.read(cx).slider.read(cx).value().start().round() as u8;
                                let _ = commit_owner.update(cx, |this, cx| {
                                    if this.themes.selected.is_some() {
                                        let full_ui = mode_value.read(cx).full_ui;
                                        let wallpaper_reveal = mode_value.read(cx).wallpaper_slider.read(cx).value().start().round() as u8;
                                        this.run(Operation::ThemeEffects(value, wallpaper_reveal, full_ui), window, cx);
                                    }
                                });
                                false
                            })
                            .on_close(move |_, _, cx| {
                                let _ = close_owner.update(cx, |this, cx| {
                                    this.prompt_open = false;
                                    cx.notify();
                                });
                            })
                    });
                })
                .is_err()
            {
                let _ = failed_owner.update(cx, |this, cx| {
                    this.prompt_open = false;
                    cx.notify();
                });
            }
        });
    }

    pub(super) fn render_theme_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.operation_pending() || !self.loaded;
        div()
            .flex()
            .items_center()
            .gap_2()
            .ml_4()
            .min_w_0()
            .mr_0()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("theme_controls.theme_label")),
            )
            .child(
                Select::new(&self.theme_select)
                    .id("theme-select")
                    .w_40()
                    .min_w_24()
                    .flex_shrink(1.)
                    .small()
                    .accessibility_label(crate::tr!("theme_controls.current_theme"))
                    .disabled(disabled),
            )
            .child(
                Button::new("import-theme")
                    .outline()
                    .small()
                    .icon(IconName::FileUp)
                    .label(crate::tr!("theme_controls.import"))
                    .accessibility_label(crate::tr!("theme_controls.import_theme_zips_or_background_images_multiple_selection_supported"))
                    .tooltip(crate::tr!("theme_controls.import_theme_zips_or_background_images_multiple_files"))
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, window, cx| this.import_theme(window, cx))),
            )
            .child(
                Button::new("theme-effects")
                    .outline()
                    .small()
                    .icon(IconName::SlidersHorizontal)
                    .label(crate::tr!("theme_controls.effects"))
                    .accessibility_label(crate::tr!("theme_controls.theme_effects"))
                    .disabled(disabled || self.themes.selected.is_none())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_theme_effects(window, cx)),
                    ),
            )
            .child(
                Button::new("open-theme-gallery")
                    .outline()
                    .small()
                    .icon(IconName::ExternalLink)
                    .accessibility_label(crate::tr!("theme_controls.open_the_dreamskin_theme_gallery"))
                    .tooltip(crate::tr!("theme_controls.browse_the_dreamskin_theme_gallery"))
                    .disabled(disabled)
                    .on_click(|_, _, cx| cx.open_url("https://dreamskin.cc/gallery")),
            )
            .child(
                Button::new("open-themes-directory")
                    .outline()
                    .small()
                    .icon(IconName::FolderOpen)
                    .accessibility_label(crate::tr!("theme_controls.open_theme_folder"))
                    .tooltip(crate::tr!("theme_controls.open_theme_folder"))
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run(Operation::OpenThemes, window, cx)
                    })),
            )
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::ThemeEffectsControl;
    use gpui_kit::component::{WindowExt, dialog::DialogButtonProps};
    use gpui_kit::{
        AppContext, Bounds, Context, IntoElement, ParentElement, Render, TitlebarOptions, Window,
        WindowBounds, WindowOptions, div, px, size,
    };

    struct Preview;
    impl Render for Preview {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[test]
    #[ignore = "opens an isolated effects dialog for native visual QA; no CDP or user configuration"]
    fn theme_effects_dialog_visual_smoke() {
        crate::i18n::set_language(crate::i18n::Language::SimplifiedChinese);
        gpui_kit::application().with_assets(crate::app_assets::AppAssets).run(|cx| {
            gpui_kit::init(cx);
            let (handle, _) = gpui_kit::open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None, size(px(800.), px(480.)), cx,
                ))),
                window_min_size: Some(size(px(640.), px(380.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Theme effects preview (isolated)".into()),
                    ..Default::default()
                }),
                ..Default::default()
            }, cx, |_, cx| cx.new(|_| Preview)).unwrap();
            cx.defer(move |cx| {
                cx.update_window(handle, |_, window, cx| {
                    let control = cx.new(|cx| ThemeEffectsControl::new(30, 100, false, cx));
                    window.open_alert_dialog(cx, move |alert, _, _| {
                        let values = control.clone();
                        alert.title(crate::tr!("theme_controls.theme_effects"))
                            .description(crate::tr!("theme_controls.adjust_the_interface_background_transparency_higher_values_make_the"))
                            .confirm()
                            .button_props(DialogButtonProps::default()
                                .ok_text(crate::tr!("theme_controls.apply"))
                                .cancel_text(crate::tr!("desktop.close")))
                            .child(control.clone())
                            .on_ok(move |_, _, cx| {
                                let control = values.read(cx);
                                eprintln!("Preview: panel={}, wallpaper={}, full_ui={}",
                                    control.slider.read(cx).value().start(),
                                    control.wallpaper_slider.read(cx).value().start(), control.full_ui);
                                false
                            })
                            .on_close(|_, _, cx| cx.quit())
                    });
                    window.activate_window();
                }).unwrap();
            });
        });
    }
}
