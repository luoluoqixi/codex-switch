use super::{
    app::{self, APP_NAME, AntigravityStatus, AppAction},
    custom_rules_window,
    localization::{
        LocalizationConfig, UpstreamInfo, custom_translation_stats, load_custom_translations_text,
        parse_custom_translations, save_custom_translations_text, upstream_info,
    },
    session::{AntigravitySession, LocalizationState, SessionConfig},
};
use crate::codex::view::Switcher;
use crate::persistence::settings::StartupPage;
use gpui_kit::assets::IconName;
use gpui_kit::base::Link;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    scroll::ScrollableElement,
    switch::Switch,
    tab::TabBar,
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::PathBuf;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum AntigravityTab {
    #[default]
    Language,
    Themes,
}

impl AntigravityTab {
    fn from_startup_page(page: StartupPage) -> Self {
        match page {
            StartupPage::AntigravityThemes => Self::Themes,
            _ => Self::Language,
        }
    }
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
    session: AntigravitySession,
    upstream: UpstreamInfo,
    custom_rules_path: Option<PathBuf>,
    saved_custom_text: String,
    rules_window: Option<AnyWindowHandle>,
    _session_task: Task<()>,
}

impl AntigravityPanel {
    pub(crate) fn new(
        codex: WeakEntity<Switcher>,
        startup_page: StartupPage,
        cx: &mut Context<Self>,
    ) -> Self {
        let custom_rules_path = Self::resolve_custom_rules_path(&codex, cx);
        let saved_custom_text = custom_rules_path
            .as_deref()
            .and_then(|path| load_custom_translations_text(path).ok())
            .unwrap_or_default();
        let initial_config = Self::build_session_config(&codex, &saved_custom_text, cx);

        let session = if cfg!(test) {
            let _ = initial_config;
            #[cfg(test)]
            {
                AntigravitySession::inert()
            }
            #[cfg(not(test))]
            {
                unreachable!()
            }
        } else {
            AntigravitySession::new(initial_config)
        };

        let updates = session.updates();
        let session_task = cx.spawn(async move |this, cx| {
            while updates.recv().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });

        Self {
            codex,
            focus: cx.focus_handle().tab_stop(true),
            tab: AntigravityTab::from_startup_page(startup_page),
            status: None,
            checking: false,
            busy: false,
            prompt_open: false,
            revision: 0,
            message: String::new(),
            is_error: false,
            session,
            upstream: upstream_info(),
            custom_rules_path,
            saved_custom_text,
            rules_window: None,
            _session_task: session_task,
        }
    }

    fn resolve_custom_rules_path(codex: &WeakEntity<Switcher>, cx: &App) -> Option<PathBuf> {
        if cfg!(test) {
            #[cfg(test)]
            {
                codex.upgrade().map(|c| {
                    c.read(cx)
                        .store_root()
                        .join("antigravity-custom-translations.txt")
                })
            }
            #[cfg(not(test))]
            {
                let _ = (codex, cx);
                unreachable!()
            }
        } else {
            let _ = (codex, cx);
            crate::persistence::paths::antigravity_custom_translations_path().ok()
        }
    }

    fn build_session_config(
        codex: &WeakEntity<Switcher>,
        custom_text: &str,
        cx: &App,
    ) -> SessionConfig {
        let Some(codex) = codex.upgrade() else {
            return SessionConfig::default();
        };
        let codex_ref = codex.read(cx);
        let settings = codex_ref.current_settings();
        SessionConfig {
            localization_enabled: codex_ref.is_loaded()
                && settings.antigravity_localization_enabled,
            localization: LocalizationConfig {
                keep_english_labels: settings.antigravity_keep_english_labels,
                custom_rules: parse_custom_translations(custom_text),
            },
            custom_app_path: settings.antigravity_app_path,
        }
    }

    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub(crate) fn operation_pending(&self) -> bool {
        self.busy || self.prompt_open
    }

    pub(crate) fn rules_window(&self) -> Option<AnyWindowHandle> {
        self.rules_window
    }

    pub(crate) fn set_rules_window(&mut self, handle: Option<AnyWindowHandle>) {
        self.rules_window = handle;
    }

    pub(crate) fn clear_rules_window(&mut self, handle: AnyWindowHandle) {
        if self.rules_window == Some(handle) {
            self.rules_window = None;
        }
    }

    pub(crate) fn apply_saved_custom_rules(&mut self, text: String, cx: &mut Context<Self>) {
        self.saved_custom_text = text;
        let count = parse_custom_translations(&self.saved_custom_text).len();
        self.message = crate::tr!("antigravity.custom_rules_saved"; total = count);
        self.is_error = false;
        self.sync_settings_from_codex(cx);
    }

    pub(crate) fn report_shell_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.message = message;
        self.is_error = true;
        cx.notify();
    }

    pub(crate) fn sync_settings_from_codex(&mut self, cx: &mut Context<Self>) {
        let config = Self::build_session_config(&self.codex, &self.saved_custom_text, cx);
        self.session.configure(config);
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

    fn localization_enabled(&self, cx: &App) -> bool {
        self.codex.upgrade().is_some_and(|codex| {
            codex
                .read(cx)
                .current_settings()
                .antigravity_localization_enabled
        })
    }

    fn keep_english_labels(&self, cx: &App) -> bool {
        self.codex.upgrade().is_some_and(|codex| {
            codex
                .read(cx)
                .current_settings()
                .antigravity_keep_english_labels
        })
    }

    fn settings_ready(&self, cx: &App) -> bool {
        self.codex
            .upgrade()
            .is_some_and(|codex| codex.read(cx).is_loaded())
    }

    fn reload_custom_rules_from_disk(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.custom_rules_path.as_deref() else {
            return;
        };
        let Ok(disk_text) = load_custom_translations_text(path) else {
            return;
        };
        if disk_text == self.saved_custom_text {
            return;
        }
        self.saved_custom_text = disk_text;
        self.sync_settings_from_codex(cx);
    }

    fn set_localization_options(
        &mut self,
        enabled: bool,
        keep_english_labels: bool,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() || !self.settings_ready(cx) {
            return;
        }
        let Some(codex) = self.codex.upgrade() else {
            return;
        };
        let result = codex.update(cx, |codex, cx| {
            codex.save_antigravity_localization(enabled, keep_english_labels, cx)
        });
        match result {
            Ok(()) => {
                self.message.clear();
                self.is_error = false;
                self.sync_settings_from_codex(cx);
            }
            Err(error) => {
                self.message = format!("{error:#}");
                self.is_error = true;
            }
        }
        cx.notify();
    }

    fn restore_originals_now(&mut self, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        self.message.clear();
        self.is_error = false;
        self.session.restore_now();
        cx.notify();
    }

    fn ensure_custom_rules_file_exists(&mut self, path: &std::path::Path) -> bool {
        if path.exists() {
            return true;
        }
        let template = format!("{}\n", crate::tr!("antigravity.custom_rules_placeholder"));
        match save_custom_translations_text(path, &template) {
            Ok(()) => {
                self.saved_custom_text = template;
                true
            }
            Err(error) => {
                self.message = format!("{error:#}");
                self.is_error = true;
                false
            }
        }
    }

    fn open_custom_rules_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        let Some(path) = self.custom_rules_path.clone() else {
            return;
        };
        let initial = match load_custom_translations_text(&path) {
            Ok(text) => {
                if text != self.saved_custom_text {
                    self.saved_custom_text = text.clone();
                }
                if text.is_empty() {
                    format!("{}\n", crate::tr!("antigravity.custom_rules_placeholder"))
                } else {
                    text
                }
            }
            Err(error) => {
                self.message = format!("{error:#}");
                self.is_error = true;
                cx.notify();
                return;
            }
        };
        custom_rules_window::open(cx.entity(), window.window_handle(), path, initial, cx);
    }

    fn reveal_custom_rules_directory(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.custom_rules_path.clone() else {
            return;
        };
        if !self.ensure_custom_rules_file_exists(&path) {
            cx.notify();
            return;
        }
        cx.defer(move |cx| cx.reveal_path(&path));
    }

    pub(crate) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        self.reload_custom_rules_from_disk(cx);
        self.session.probe_now();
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
                        this.session.probe_now();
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
        let disabled = self.operation_pending() || !self.settings_ready(cx);
        let tab = |page, id, label| {
            let panel = cx.entity().downgrade();
            crate::app::workspace::startup_page_tab(
                page,
                id,
                label,
                self.codex.clone(),
                disabled,
                self.prompt_open,
                move |result, cx| {
                    let _ = panel.update(cx, |this, cx| match result {
                        Ok(()) => {
                            this.message = crate::tr!("store.settings_saved").into();
                            this.is_error = false;
                            cx.notify();
                        }
                        Err(error) => this.report_shell_error(format!("{error:#}"), cx),
                    });
                },
            )
        };
        TabBar::new("antigravity-panels")
            .pill()
            .large()
            .flex_shrink_0()
            .selected_index(match self.tab {
                AntigravityTab::Language => 0,
                AntigravityTab::Themes => 1,
            })
            .child(tab(
                StartupPage::AntigravityLanguage,
                "antigravity-language-startup-menu",
                crate::tr!("antigravity.tab_language"),
            ))
            .child(tab(
                StartupPage::AntigravityThemes,
                "antigravity-themes-startup-menu",
                crate::tr!("antigravity.tab_themes"),
            ))
            .on_click(cx.listener(|this, index, _, cx| {
                if this.prompt_open {
                    return;
                }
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
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_status(cx);
                                    })),
                            ),
                    ),
            )
    }

    fn render_language_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.localization_enabled(cx);
        let keep_english = self.keep_english_labels(cx);
        let disabled = self.operation_pending() || !self.settings_ready(cx);
        let snap = self.session.snapshot();

        let (state_dot, state_text, show_restore_btn) = match &snap.state {
            LocalizationState::Off => (
                cx.theme().muted_foreground,
                crate::tr!("antigravity.localization_status_off").to_owned(),
                false,
            ),
            LocalizationState::DetectedExternal { port, windows } => (
                cx.theme().warning,
                crate::tr!(
                    "antigravity.localization_status_detected";
                    windows = windows,
                    port = port
                ),
                true,
            ),
            LocalizationState::WaitingForConnection => (
                cx.theme().warning,
                crate::tr!("antigravity.localization_status_waiting_connection").to_owned(),
                false,
            ),
            LocalizationState::WaitingForWindow { port } => (
                cx.theme().warning,
                crate::tr!("antigravity.localization_status_waiting_window"; port = port),
                false,
            ),
            LocalizationState::Applied { port, windows } => (
                cx.theme().success,
                crate::tr!(
                    "antigravity.localization_status_applied";
                    windows = windows,
                    port = port
                ),
                false,
            ),
            LocalizationState::PartiallyApplied { port, windows, .. } => (
                cx.theme().warning,
                crate::tr!(
                    "antigravity.localization_status_partial";
                    windows = windows,
                    port = port
                ),
                false,
            ),
            LocalizationState::Failed(error) => (
                cx.theme().danger,
                crate::tr!("antigravity.localization_status_failed"; error = error),
                false,
            ),
        };

        let rules = parse_custom_translations(&self.saved_custom_text);
        let stats = custom_translation_stats(&rules);
        let rules_summary = if stats.total == 0 {
            crate::tr!("antigravity.custom_rules_empty").to_owned()
        } else {
            crate::tr!(
                "antigravity.custom_rules_count";
                total = stats.total,
                translated = stats.translated,
                kept = stats.kept_english
            )
        };
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let secondary = cx.theme().secondary;
        let version_line = crate::tr!(
            "antigravity.about_hans_version";
            version = self.upstream.version,
            commit = self.upstream.commit_short,
            fingerprint = self.upstream.overlay_fingerprint
        );
        let repo_url = self.upstream.repository.clone();
        let subtitle = crate::tr!("antigravity.localization_summary_hint");

        let rules_body = if rules.is_empty() {
            div().flex_1().min_h_0().into_any_element()
        } else {
            div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .px_3()
                .pb_2()
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .overflow_y_scrollbar()
                        .id("antigravity-custom-rules-list")
                        .children(rules.into_iter().enumerate().map(|(index, rule)| {
                            let is_keep = rule.target.is_empty();
                            div()
                                .id(("custom-rule-row", index))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_3()
                                .py_1p5()
                                .when(index > 0, |row| row.border_t_1().border_color(border))
                                .hover(move |style| style.bg(secondary.opacity(0.45)))
                                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                    if event.click_count() == 2 {
                                        this.open_custom_rules_editor(window, cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .truncate()
                                        .child(rule.source),
                                )
                                .child(if is_keep {
                                    div()
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(secondary)
                                        .text_xs()
                                        .text_color(muted)
                                        .child(crate::tr!(
                                            "antigravity.custom_rules_keep_english_badge"
                                        ))
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .truncate()
                                        .text_color(muted)
                                        .text_right()
                                        .child(rule.target)
                                        .into_any_element()
                                })
                        })),
                )
                .into_any_element()
        };

        div()
            .id("antigravity-language-tab")
            .test_support()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            // Full-bleed top summary & switches bar (matches Codex Profiles / Themes rhythm)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(div().font_semibold().flex_shrink_0().child(crate::tr!(
                                        "antigravity.localization_section_title"
                                    )))
                                    .child(
                                        div()
                                            .id("antigravity-localization-status")
                                            .test_support()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .size_2()
                                                    .rounded_full()
                                                    .flex_shrink_0()
                                                    .bg(state_dot),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .truncate()
                                                    .text_color(muted)
                                                    .child(state_text),
                                            ),
                                    )
                                    .when(show_restore_btn, |row| {
                                        row.child(
                                            Button::new("antigravity-restore-now")
                                                .outline()
                                                .small()
                                                .flex_shrink_0()
                                                .disabled(disabled)
                                                .label(crate::tr!(
                                                    "antigravity.restore_originals_button"
                                                ))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.restore_originals_now(cx);
                                                })),
                                        )
                                    }),
                            )
                            .child(div().text_xs().truncate().text_color(muted).child(subtitle)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .gap_4()
                            .child(
                                div()
                                    .id("antigravity-localization-enabled-wrap")
                                    .tooltip(|window, cx| {
                                        Tooltip::new(crate::tr!(
                                            "antigravity.localization_enable_help"
                                        ))
                                        .build(window, cx)
                                    })
                                    .child(
                                        Switch::new("antigravity-localization-enabled")
                                            .label(crate::tr!(
                                                "antigravity.localization_enable_label"
                                            ))
                                            .checked(enabled)
                                            .disabled(disabled)
                                            .on_click(cx.listener(move |this, checked, _, cx| {
                                                this.set_localization_options(
                                                    *checked,
                                                    keep_english,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .id("antigravity-keep-english-labels-wrap")
                                    .tooltip(|window, cx| {
                                        Tooltip::new(crate::tr!(
                                            "antigravity.keep_english_labels_help"
                                        ))
                                        .build(window, cx)
                                    })
                                    .child(
                                        Switch::new("antigravity-keep-english-labels")
                                            .label(crate::tr!(
                                                "antigravity.keep_english_labels_label"
                                            ))
                                            .checked(keep_english)
                                            .disabled(disabled)
                                            .on_click(cx.listener(move |this, checked, _, cx| {
                                                this.set_localization_options(
                                                    enabled, *checked, cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
            // Custom translations list + modal editor triggers (mirrors Codex config.toml UX)
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .flex_shrink_0()
                            .px_3()
                            .py_2()
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .min_w_0()
                                            .child(div().font_semibold().flex_shrink_0().child(
                                                crate::tr!("antigravity.custom_rules_title"),
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .truncate()
                                                    .text_color(muted)
                                                    .child(rules_summary),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .text_color(muted)
                                            .child(crate::tr!("antigravity.custom_rules_help")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_shrink_0()
                                    .child(
                                        Button::new("antigravity-edit-custom-rules")
                                            .outline()
                                            .icon(IconName::FilePen)
                                            .accessibility_label(crate::tr!(
                                                "antigravity.custom_rules_edit"
                                            ))
                                            .tooltip(crate::tr!("antigravity.custom_rules_edit"))
                                            .disabled(disabled || self.custom_rules_path.is_none())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_custom_rules_editor(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("antigravity-open-custom-rules-dir")
                                            .outline()
                                            .icon(IconName::FolderOpen)
                                            .accessibility_label(crate::tr!(
                                                "antigravity.custom_rules_open_dir"
                                            ))
                                            .tooltip(crate::tr!(
                                                "antigravity.custom_rules_open_dir"
                                            ))
                                            .disabled(disabled || self.custom_rules_path.is_none())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.reveal_custom_rules_directory(cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(rules_body),
            )
            // Compact in-page attribution row below the rules area
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_shrink_0()
                    .px_3()
                    .pb_2()
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(muted)
                            .child(version_line),
                    )
                    .child(
                        div()
                            .id("antigravity-hans-repository")
                            .test_support()
                            .flex_shrink_0()
                            .child(
                                Link::new("antigravity-hans-github")
                                    .href(repo_url)
                                    .open_with(|url, _, _, cx| cx.open_url(url))
                                    .accessibility_label(crate::tr!(
                                        "antigravity.about_hans_github"
                                    ))
                                    .text_xs()
                                    .text_color(cx.theme().link)
                                    .text_decoration_1()
                                    .text_decoration_color(cx.theme().link)
                                    .cursor_pointer()
                                    .rounded_sm()
                                    .px_1()
                                    .py_0p5()
                                    .hover(|style| style.bg(cx.theme().muted))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(IconName::Github)
                                            .child("yuexps/Antigravity-Hans"),
                                    ),
                            ),
                    ),
            )
    }

    fn render_themes_placeholder(&self, cx: &App) -> impl IntoElement {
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
                    .child(
                        div()
                            .text_lg()
                            .font_semibold()
                            .child(crate::tr!("antigravity.tab_themes")),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(crate::tr!("antigravity.themes_pending")),
                    ),
            )
    }
}

impl Render for AntigravityPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.session.snapshot();
        let (status_text, status_is_error) = if !self.message.is_empty() {
            (self.message.clone(), self.is_error)
        } else if let LocalizationState::Failed(error) = &snap.state {
            (
                crate::tr!("antigravity.localization_status_failed"; error = error),
                true,
            )
        } else if let Some(notice) = &snap.last_restore_notice {
            (notice.clone(), false)
        } else {
            (String::new(), false)
        };
        let status_color = if status_is_error {
            cx.theme().danger
        } else {
            cx.theme().muted_foreground
        };
        let body = match self.tab {
            AntigravityTab::Language => self.render_language_tab(cx).into_any_element(),
            AntigravityTab::Themes => self.render_themes_placeholder(cx).into_any_element(),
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
            .child(body)
            .child(
                div()
                    .id("antigravity-shell-error")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap_2()
                    .role(Role::Status)
                    .min_h(px(26.))
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(status_color)
                    .child(div().flex_1().min_w_0().truncate().child(status_text)),
            )
    }
}
