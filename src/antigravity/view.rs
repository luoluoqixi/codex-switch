use super::app::{self, APP_NAME, AntigravityStatus, AppAction};
use crate::codex::view::Switcher;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    tab::{Tab, TabBar},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum AntigravityTab {
    #[default]
    Language,
    Themes,
}

pub(crate) struct AntigravityPanel {
    codex: WeakEntity<Switcher>,
    focus: FocusHandle,
    tab: AntigravityTab,
    status: Option<AntigravityStatus>,
    checking: bool,
    busy: bool,
    prompt_open: bool,
    revision: u64,
    message: String,
    is_error: bool,
}

impl AntigravityPanel {
    pub(crate) fn new(codex: WeakEntity<Switcher>, cx: &mut Context<Self>) -> Self {
        Self {
            codex,
            focus: cx.focus_handle().tab_stop(true),
            tab: AntigravityTab::Language,
            status: None,
            checking: false,
            busy: false,
            prompt_open: false,
            revision: 0,
            message: String::new(),
            is_error: false,
        }
    }

    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub(crate) fn operation_pending(&self) -> bool {
        self.busy || self.prompt_open
    }

    pub(crate) fn report_shell_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.message = message;
        self.is_error = true;
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn set_operation_pending_for_test(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    fn custom_app_path(&self, cx: &App) -> String {
        self.codex
            .upgrade()
            .map(|codex| codex.read(cx).current_settings().antigravity_app_path)
            .unwrap_or_default()
    }

    fn use_proxy(&self, cx: &App) -> bool {
        self.codex
            .upgrade()
            .is_some_and(|codex| codex.read(cx).current_settings().antigravity_use_proxy)
    }

    pub(crate) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.checking {
            return;
        }
        self.checking = true;
        let revision = self.revision;
        let custom_path = self.custom_app_path(cx);
        let job = cx.background_spawn(async move { app::inspect(&custom_path) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                if revision != this.revision || this.busy {
                    return;
                }
                match result {
                    Ok(status) => {
                        this.status = Some(status);
                        if this.is_error && this.message.is_empty() {
                            this.is_error = false;
                        }
                    }
                    Err(error) => {
                        this.status = None;
                        this.message = format!("{error:#}");
                        this.is_error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn request_action(&mut self, action: AppAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        match action {
            AppAction::Open => self.run_action(action, cx),
            AppAction::Close | AppAction::Restart => {
                let (title, detail) = match action {
                    AppAction::Close => (
                        crate::tr!("antigravity.close_confirm_title").to_owned(),
                        crate::tr!("antigravity.close_confirm_detail").to_owned(),
                    ),
                    AppAction::Restart => (
                        crate::tr!("antigravity.restart_confirm_title").to_owned(),
                        crate::tr!("antigravity.restart_confirm_detail").to_owned(),
                    ),
                    AppAction::Open => unreachable!(),
                };
                self.prompt_open = true;
                let view = cx.entity();
                let label = action.label().to_owned();
                let origin = Some(window.window_handle());
                cx.notify();
                cx.defer(move |cx| {
                    let prompt =
                        crate::platform::native_prompt::confirm(title, detail, label, origin, cx);
                    cx.spawn(async move |cx| {
                        let answer = prompt.await;
                        let confirmed = matches!(answer, Ok(true));
                        cx.update(|cx| {
                            view.update(cx, |this, cx| {
                                this.prompt_open = false;
                                if let Err(error) = &answer {
                                    this.message = crate::tr!(
                                        "dialogs.the_operation_was_not_performed";
                                        error = format!("{:#}", error)
                                    );
                                    this.is_error = true;
                                }
                                cx.notify();
                            });
                            if confirmed {
                                view.update(cx, |this, cx| this.run_action(action, cx));
                            }
                        });
                    })
                    .detach();
                });
            }
        }
    }

    fn run_action(&mut self, action: AppAction, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.revision += 1;
        self.message.clear();
        self.is_error = false;
        let custom_path = self.custom_app_path(cx);
        let use_proxy = self.use_proxy(cx);
        let job = cx.background_spawn(async move { app::perform(action, &custom_path, use_proxy) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(outcome) => {
                        this.status = Some(outcome.status);
                        this.message = match outcome.proxy_summary {
                            Some(proxy) => crate::tr!(
                                "antigravity.completed_with_proxy";
                                action = action.label(),
                                proxy = proxy
                            ),
                            None => crate::tr!(
                                "desktop.completed";
                                arg0 = action.label(),
                                arg1 = APP_NAME
                            ),
                        };
                        this.is_error = false;
                    }
                    Err(error) => {
                        this.message = format!("{error:#}");
                        this.is_error = true;
                        this.refresh_status(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_installation(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let custom_path = self.custom_app_path(cx);
        let job = cx.background_spawn(async move { app::installation_path(&custom_path) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(path) => cx.reveal_path(&path),
                    Err(error) => {
                        this.message = format!("{error:#}");
                        this.is_error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_status(&self, cx: &App) -> impl IntoElement {
        let (dot_color, label) = match &self.status {
            None if self.checking => (
                cx.theme().muted_foreground,
                crate::tr!("antigravity.status_checking").into(),
            ),
            None => (
                cx.theme().muted_foreground,
                crate::tr!("antigravity.status_stopped").into(),
            ),
            Some(status) if status.problem().is_some() => (
                cx.theme().warning,
                status.problem().unwrap_or_default().to_owned(),
            ),
            Some(status) if !status.is_installed() => (
                cx.theme().muted_foreground,
                crate::tr!("antigravity.status_not_installed").into(),
            ),
            Some(status) if status.is_running() => {
                if let Some(port) = status.debug_port() {
                    (
                        cx.theme().success,
                        crate::tr!("antigravity.status_running_debug"; port = port),
                    )
                } else {
                    (
                        cx.theme().warning,
                        crate::tr!("antigravity.status_running_no_debug").into(),
                    )
                }
            }
            Some(_) => (
                cx.theme().muted_foreground,
                crate::tr!("antigravity.status_stopped").into(),
            ),
        };
        div()
            .id("antigravity-status")
            .test_support()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(div().size_2().rounded_full().flex_shrink_0().bg(dot_color))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(div().text_sm().font_semibold().truncate().child(APP_NAME))
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    ),
            )
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.as_ref();
        let running = status.is_some_and(AntigravityStatus::is_running);
        let installed = status.is_some_and(AntigravityStatus::is_installed);
        let problem = status.and_then(AntigravityStatus::problem);
        let unavailable = self.busy || status.is_none() || problem.is_some();
        let actions: &[AppAction] = if running {
            &[AppAction::Close, AppAction::Restart]
        } else {
            &[AppAction::Open]
        };

        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap_1()
            .children(actions.iter().copied().map(|action| {
                let disabled = unavailable || (!matches!(action, AppAction::Close) && !installed);
                Button::new(SharedString::from(format!(
                    "antigravity:{}",
                    action.label()
                )))
                .ghost()
                .outline()
                .flex_shrink_0()
                .when(matches!(action, AppAction::Open), |button| {
                    button.icon(IconName::Play)
                })
                .when(matches!(action, AppAction::Close), |button| {
                    button.icon(IconName::Power)
                })
                .when(matches!(action, AppAction::Restart), |button| {
                    button.icon(IconName::RotateCw)
                })
                .disabled(disabled)
                .accessibility_label(format!("{} {}", action.label(), APP_NAME))
                .tooltip(problem.map(str::to_owned).unwrap_or_else(|| {
                    if !installed {
                        crate::tr!("antigravity.not_installed_hint").into()
                    } else {
                        match action {
                            AppAction::Open => {
                                crate::tr!("desktop_controls.open_the_desktop_app"; arg0 = APP_NAME)
                            }
                            AppAction::Close => {
                                crate::tr!("desktop_controls.close_app"; arg0 = APP_NAME)
                            }
                            AppAction::Restart => {
                                crate::tr!("desktop_controls.restart_app_debug"; arg0 = APP_NAME)
                            }
                        }
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.request_action(action, window, cx);
                }))
            }))
            .child(
                Button::new("open-antigravity-installation")
                    .ghost()
                    .icon(IconName::FolderOpen)
                    .accessibility_label(crate::tr!("antigravity.open_installation"))
                    .tooltip(crate::tr!("antigravity.open_installation"))
                    .disabled(
                        self.busy || !status.is_some_and(AntigravityStatus::has_installation_path),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.open_installation(cx))),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        TabBar::new("antigravity-panels")
            .pill()
            .large()
            .flex_shrink_0()
            .selected_index(match self.tab {
                AntigravityTab::Language => 0,
                AntigravityTab::Themes => 1,
            })
            .child(Tab::new().label(crate::tr!("antigravity.tab_language")))
            .child(Tab::new().label(crate::tr!("antigravity.tab_themes")))
            .on_click(cx.listener(|this, index, _, cx| {
                let next = match index {
                    0 => AntigravityTab::Language,
                    1 => AntigravityTab::Themes,
                    _ => return,
                };
                if this.tab != next {
                    this.tab = next;
                    cx.notify();
                }
            }))
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_3()
                            .child(self.render_status(cx))
                            .child(self.render_controls(cx)),
                    )
                    .child(self.render_tabs(cx))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_end()
                            .child(
                                Button::new("refresh-antigravity")
                                    .ghost()
                                    .icon(IconName::RefreshCw)
                                    .accessibility_label(crate::tr!("antigravity.refresh_status"))
                                    .tooltip(crate::tr!("antigravity.refresh_status"))
                                    .disabled(self.busy || self.checking)
                                    .loading(self.checking)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.refresh_status(cx)),
                                    ),
                            ),
                    ),
            )
    }
}

impl Render for AntigravityPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (heading, detail) = match self.tab {
            AntigravityTab::Language => (
                crate::tr!("antigravity.tab_language"),
                crate::tr!("antigravity.language_pending"),
            ),
            AntigravityTab::Themes => (
                crate::tr!("antigravity.tab_themes"),
                crate::tr!("antigravity.themes_pending"),
            ),
        };
        div()
            .id("antigravity-panel")
            .test_support()
            .track_focus(&self.focus)
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(self.render_header(cx))
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .justify_center()
                    .px_6()
                    .child(
                        div()
                            .v_flex()
                            .gap_2()
                            .mx_auto()
                            .max_w_96()
                            .child(div().text_lg().font_semibold().child(heading))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(detail),
                            ),
                    ),
            )
            .children((!self.message.is_empty()).then(|| {
                let color = if self.is_error {
                    cx.theme().danger
                } else {
                    cx.theme().muted_foreground
                };
                div()
                    .id("antigravity-shell-error")
                    .test_support()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(color)
                    .child(self.message.clone())
            }))
    }
}
