use super::*;
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::prelude::FluentBuilder;

impl Switcher {
    pub(super) fn refresh_current_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.loaded || self.operation_pending() || self.prompt_open {
            return;
        }
        match self.main_panel {
            MainPanel::Profiles => self.run(Operation::Refresh, window, cx),
            MainPanel::Themes => {
                if self.theme_ui.media.mode == crate::media_library::MediaMode::Themes {
                    self.refresh_themes(cx);
                } else {
                    self.invalidate_media();
                    self.refresh_media(cx);
                }
            }
        }
    }

    pub(crate) fn close_chatgpt_from_tray(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || self.operation_pending() {
            return;
        }
        self.busy = true;
        let paths = self.snapshot.settings.app_paths();
        let job = cx.background_spawn(async move {
            desktop::is_running_for_close(DesktopApp::ChatGpt, &paths)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(true) => this.confirm_close_chatgpt_from_tray(cx),
                    Ok(false) => {}
                    Err(error) => this.report_shell_error(format!("{error:#}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn close_chatgpt_if_running(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || self.operation_pending() {
            return;
        }
        self.busy = true;
        self.app_revision += 1;
        let paths = self.snapshot.settings.app_paths();
        let job =
            cx.background_spawn(
                async move { desktop::close_if_running(DesktopApp::ChatGpt, &paths) },
            );
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    // Preserve the current message when there was nothing to close.
                    Ok(false) => {}
                    Ok(true) => {
                        this.message = crate::tr!("desktop.completed"; arg0 = AppAction::Close.label(), arg1 = DesktopApp::ChatGpt.name());
                        this.is_error = false;
                        this.refresh_apps(cx);
                    }
                    Err(error) => {
                        this.report_shell_error(format!("{error:#}"), cx);
                        this.refresh_apps(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn refresh_apps(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || self.busy || self.checking_apps {
            return;
        }
        self.checking_apps = true;
        let revision = self.app_revision;
        let paths = self.snapshot.settings.app_paths();
        let job = cx.background_spawn(async move { desktop::inspect(&paths) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.checking_apps = false;
                if revision != this.app_revision || this.busy {
                    this.refresh_apps(cx);
                    return;
                }
                match result {
                    Ok(statuses) => {
                        this.app_statuses = statuses;
                        this.app_error.clear();
                    }
                    Err(error) => {
                        this.app_statuses.clear();
                        this.app_error = format!("{error:#}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_0p5()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_lg()
                                    .font_semibold()
                                    .truncate()
                                    .child(crate::app_title()),
                            )
                            .child(self.render_app_status(DesktopApp::ChatGpt, cx)),
                    )
                    .child(self.render_app_controls(DesktopApp::ChatGpt, cx))
                    .child(self.render_main_tabs(cx))
                    .child(self.render_header_actions(cx)),
            )
            .children((!self.app_error.is_empty()).then(|| {
                div()
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child(self.app_error.clone())
            }))
    }

    fn render_main_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |page, id, label| {
            let owner = cx.entity().downgrade();
            let disabled = self.prompt_open || !self.loaded || self.operation_pending();
            Tab::new()
                .label(label)
                .disabled(self.prompt_open)
                .children((!disabled).then(|| {
                    div()
                        .absolute()
                        .inset_0()
                        .child(div().id(id).size_full().context_menu(move |menu, _, cx| {
                            let selected = owner.upgrade().is_some_and(|owner| {
                                owner.read(cx).snapshot.settings.startup_page == page
                            });
                            let owner = owner.clone();
                            menu.item(
                                PopupMenuItem::new(crate::tr!("view.set_startup_page"))
                                    .checked(selected)
                                    .disabled(selected)
                                    .on_click(move |_, _, cx| {
                                        let _ = owner.update(cx, |this, cx| {
                                            if this.operation_pending() || this.prompt_open {
                                                return;
                                            }
                                            match this.store.save_startup_page(page) {
                                                Ok(()) => {
                                                    this.snapshot.settings.startup_page = page;
                                                    this.message =
                                                        crate::tr!("store.settings_saved").into();
                                                    this.is_error = false;
                                                    cx.notify();
                                                }
                                                Err(error) => this
                                                    .report_shell_error(format!("{error:#}"), cx),
                                            }
                                        });
                                    }),
                            )
                        }))
                }))
        };
        TabBar::new("main-panels")
            .pill()
            .large()
            .ml_16()
            .mr_auto()
            .flex_shrink_0()
            .selected_index(match self.main_panel {
                MainPanel::Profiles => 0,
                MainPanel::Themes => 1,
            })
            .child(tab(
                MainPanel::Profiles,
                "profiles-startup-menu",
                crate::tr!("view.profiles_tab"),
            ))
            .child(tab(
                MainPanel::Themes,
                "themes-startup-menu",
                crate::tr!("view.themes_tab"),
            ))
            .on_click(cx.listener(|this, index, _, cx| {
                if this.prompt_open {
                    return;
                }
                let panel = match index {
                    0 => MainPanel::Profiles,
                    1 => MainPanel::Themes,
                    _ => return,
                };
                if this.main_panel != panel {
                    this.main_panel = panel;
                    match panel {
                        MainPanel::Profiles => this.scroll_to_selected(),
                        MainPanel::Themes => this.scroll_to_selected_theme(),
                    }
                    cx.notify();
                }
            }))
    }

    fn render_header_actions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap_2()
            .children(
                self.updates
                    .available()
                    .map(|_| self.render_update_button(cx)),
            )
            .child(
                Button::new("refresh")
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .accessibility_label(crate::tr!("desktop_controls.refresh_current_panel"))
                    .tooltip(if cfg!(target_os = "macos") {
                        crate::tr!("desktop_controls.refresh_current_panel_r_f5")
                    } else {
                        crate::tr!("desktop_controls.refresh_current_panel_ctrl_r_f5")
                    })
                    .disabled(self.busy || self.prompt_open)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.prompt_open {
                            this.refresh_current_panel(window, cx);
                        }
                    })),
            )
            .child(self.render_app_menu(cx))
    }

    fn render_app_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        Button::new("app-menu")
            .ghost()
            .icon(IconName::Menu)
            .accessibility_label(crate::tr!(
                "desktop_controls.application_menu_settings_and_about"
            ))
            .dropdown_menu(move |menu, _, cx| {
                let Some(owner) = view.upgrade() else {
                    return menu;
                };
                let owner = owner.read(cx);
                let settings_disabled = owner.busy || !owner.loaded || owner.prompt_open;
                let mute_disabled = !owner.can_toggle_global_mute();
                let global_muted = owner.themes.global_muted;
                let mute = view.clone();
                let settings = view.clone();
                let about = view.clone();
                menu.item(
                    PopupMenuItem::new(crate::tr!("shell.settings"))
                        .disabled(settings_disabled)
                        .on_click(move |_, _, cx| {
                            let _ = settings.update(cx, |this, cx| {
                                if !this.busy && this.loaded && !this.prompt_open {
                                    this.show_auxiliary_window(WindowKind::Settings, None, cx);
                                }
                            });
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(crate::themes::global_mute_label(global_muted))
                        .checked(global_muted)
                        .disabled(mute_disabled)
                        .on_click(move |_, _, cx| {
                            let _ = mute.update(cx, |this, cx| this.toggle_global_mute(cx));
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(crate::tr!("desktop_controls.about")).on_click(
                        move |_, _, cx| {
                            let _ = about.update(cx, |this, cx| {
                                this.show_auxiliary_window(WindowKind::About, None, cx);
                            });
                        },
                    ),
                )
            })
    }

    fn render_app_controls(&self, app: DesktopApp, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.app_statuses.iter().find(|status| status.app() == app);
        let running = status.is_some_and(AppStatus::is_running);
        let problem = status.and_then(AppStatus::problem);
        let unavailable =
            self.operation_pending() || !self.loaded || status.is_none() || problem.is_some();
        let actions: &[AppAction] = if running {
            &[AppAction::Close, AppAction::Restart]
        } else {
            &[AppAction::Open]
        };
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .min_w_32()
            .gap_1()
            .children(actions.iter().copied().map(|action| {
                let disabled = unavailable
                    || (!matches!(action, AppAction::Close)
                        && !status.is_some_and(AppStatus::is_installed));
                Button::new(SharedString::from(format!(
                    "desktop:{}:{}",
                    app.name(),
                    action.label()
                )))
                .ghost()
                .outline()
                // .small()
                .flex_shrink_0()
                .when(matches!(action, AppAction::Open), |button| {
                    button.label(action.label())
                })
                .when(matches!(action, AppAction::Close), |button| {
                    button.icon(IconName::Power)
                })
                .when(matches!(action, AppAction::Restart), |button| {
                    button.icon(IconName::RotateCw)
                })
                .disabled(disabled)
                .accessibility_label(format!("{} {}", action.label(), app.name()))
                .tooltip(problem.map(str::to_owned).unwrap_or_else(|| {
                    if !status.is_some_and(AppStatus::is_installed) {
                        crate::tr!("desktop_controls.app_not_found_set_its_path_in_settings").into()
                    } else {
                        match action {
                            AppAction::Open => crate::tr!("desktop_controls.open_the_desktop_app"; arg0 = app.name()),
                            AppAction::Close => {
                                if cfg!(target_os = "windows") {
                                    crate::tr!("desktop_controls.close_force_stop_the_app_and_its_child_processes"; arg0 = app.name())
                                } else {
                                    crate::tr!("desktop_controls.close_quit_all_desktop_app_windows"; arg0 = app.name())
                                }
                            }
                            AppAction::Restart => {
                                if cfg!(target_os = "windows") {
                                    crate::tr!("desktop_controls.reopen_force_stop_the_app_and_its_child_processes"; arg0 = app.name())
                                } else {
                                    crate::tr!("desktop_controls.reopen_quit_and_relaunch_the_desktop_app"; arg0 = app.name())
                                }
                            }
                        }
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.prompt_open {
                        this.request_desktop_action(app, action, window, cx);
                    }
                }))
            }))
            .child(
                Button::new("open-chatgpt-installation")
                    .ghost()
                    // .small()
                    .flex_shrink_0()
                    .icon(IconName::FolderOpen)
                    .accessibility_label(crate::tr!("desktop_controls.reveal_chatgpt_in_its_installation_directory"))
                    .tooltip(if status.is_some_and(AppStatus::has_installation_path) {
                        if cfg!(target_os = "macos") {
                            crate::tr!("desktop_controls.reveal_chatgpt_app_in_finder")
                        } else {
                            crate::tr!("desktop_controls.reveal_chatgpt_exe_in_file_explorer")
                        }
                    } else {
                        crate::tr!("desktop_controls.installation_path_not_found_set_the_chatgpt_app_path")
                    })
                    .disabled(unavailable || !status.is_some_and(AppStatus::has_installation_path))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.prompt_open {
                            this.run(Operation::OpenInstallation(app), window, cx);
                        }
                    })),
            )
    }

    fn render_app_status(&self, app: DesktopApp, cx: &Context<Self>) -> impl IntoElement {
        let status = self.app_statuses.iter().find(|status| status.app() == app);
        let running = status.is_some_and(AppStatus::is_running);
        let problem = status.and_then(AppStatus::problem);
        let label = if problem.is_some() {
            crate::tr!("desktop_controls.invalid_path")
        } else if running {
            crate::tr!("desktop_controls.running")
        } else if status.is_some_and(AppStatus::is_installed) {
            crate::tr!("desktop_controls.not_running")
        } else if status.is_some() {
            crate::tr!("desktop_controls.not_found")
        } else if self.checking_apps || !self.loaded {
            crate::tr!("desktop_controls.checking")
        } else {
            crate::tr!("desktop_controls.unknown_status")
        };
        div()
            .min_w_0()
            .text_xs()
            .truncate()
            .text_color(if problem.is_some() {
                cx.theme().warning
            } else {
                cx.theme().muted_foreground
            })
            .child(if running && problem.is_none() {
                crate::tr!("desktop_controls.debugging"; arg0 = app.name(), label = label, arg1 = if status.is_some_and(AppStatus::has_debug_endpoint) {
                        crate::tr!("desktop_controls.on")
                    } else {
                        crate::tr!("desktop_controls.off")
                    })
            } else {
                format!("{} · {label}", app.name())
            })
    }
}
