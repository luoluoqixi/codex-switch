use super::auxiliary_window::{AuxiliaryWindow, WindowContent};
use super::*;
mod about;
mod performance;
mod thumbnail_cache;
use crate::app::animation::AnimationEffects;
use crate::app::appearance::Appearance;
use crate::app::i18n::Language;
use crate::codex::themes::WallpaperPerformance;
use crate::media_library::wallpaper_app;
use gpui_kit::component::{
    radio::{Radio, RadioGroup},
    scroll::ScrollableElement,
    switch::Switch,
    tab::{Tab, TabBar},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Startup,
    Profiles,
    Media,
    Performance,
    Cache,
    About,
}

#[derive(Clone, Copy)]
enum SettingsPath {
    ThemeDirectory,
    ChatGptApp,
    WallpaperApp,
}

impl SettingsTab {
    const ALL: [Self; 7] = [
        Self::General,
        Self::Startup,
        Self::Profiles,
        Self::Media,
        Self::Performance,
        Self::Cache,
        Self::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => crate::tr!("settings_window.tab_general"),
            Self::Startup => crate::tr!("settings_window.tab_startup"),
            Self::Profiles => crate::tr!("settings_window.tab_profiles"),
            Self::Media => crate::tr!("settings_window.tab_media"),
            Self::Performance => crate::tr!("settings_window.tab_performance"),
            Self::Cache => crate::tr!("settings_window.tab_cache"),
            Self::About => crate::tr!("settings_window.tab_about"),
        }
    }

    fn page_id(self) -> &'static str {
        match self {
            Self::General => "settings-page-general",
            Self::Startup => "settings-page-startup",
            Self::Profiles => "settings-page-profiles",
            Self::Media => "settings-page-media",
            Self::Performance => "settings-page-performance",
            Self::Cache => "settings-page-cache",
            Self::About => "settings-page-about",
        }
    }
}

pub(super) struct SettingsForm {
    tab: SettingsTab,
    pub(super) version_limit: Entity<InputState>,
    video_progress_interval: Entity<InputState>,
    pub(super) app_path: Entity<InputState>,
    pub(super) theme_directory: Entity<InputState>,
    pub(super) image_directory: Entity<InputState>,
    pub(super) video_directory: Entity<InputState>,
    wallpaper_directory: Entity<InputState>,
    wallpaper_app_path: Entity<InputState>,
    wallpaper_preview_hover_only: bool,
    background_playback: bool,
    wallpaper_performance: WallpaperPerformance,
    launch_at_login: bool,
    launch_hidden_to_tray: bool,
    exit_on_close: bool,
    auto_check_updates: bool,
    language: Language,
    appearance: Appearance,
    animation_effects: AnimationEffects,
    startup_page: MainPanel,
    resetting_window_size: bool,
    cache_busy: bool,
    cache_usage: Option<u64>,
}

impl SettingsForm {
    pub(super) fn new(
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<AuxiliaryWindow>,
    ) -> Self {
        Self {
            tab: SettingsTab::General,
            background_playback: settings.background_playback,
            wallpaper_performance: settings.wallpaper_performance,
            launch_at_login: settings.launch_at_login,
            launch_hidden_to_tray: settings.launch_hidden_to_tray,
            exit_on_close: settings.exit_on_close,
            auto_check_updates: settings.auto_check_updates,
            language: settings.language,
            appearance: settings.appearance,
            animation_effects: settings.animation_effects,
            startup_page: settings.startup_page,
            resetting_window_size: false,
            cache_busy: false,
            cache_usage: None,
            image_directory: cx.new(|cx| {
                InputState::new(window, cx).default_value(settings.theme_image_directory)
            }),
            video_directory: cx.new(|cx| {
                InputState::new(window, cx).default_value(settings.theme_video_directory)
            }),
            wallpaper_directory: cx.new(|cx| {
                InputState::new(window, cx).default_value(settings.wallpaper_engine_directory)
            }),
            wallpaper_app_path: cx.new(|cx| {
                InputState::new(window, cx).default_value(settings.wallpaper_engine_app_path)
            }),
            wallpaper_preview_hover_only: settings.wallpaper_preview_hover_only,
            version_limit: cx.new(|cx| {
                InputState::new(window, cx).default_value(settings.max_versions.to_string())
            }),
            video_progress_interval: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(settings.video_progress_interval.as_secs_f64().to_string())
            }),
            app_path: cx
                .new(|cx| InputState::new(window, cx).default_value(settings.chatgpt_app_path)),
            theme_directory: cx
                .new(|cx| InputState::new(window, cx).default_value(settings.theme_directory)),
        }
    }
}

impl AuxiliaryWindow {
    fn choose_media_directory(
        &mut self,
        mode: crate::media_library::MediaMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.owner.read(cx).operation_pending() {
            return;
        }
        self.owner.update(cx, |owner, cx| {
            owner.prompt_open = true;
            cx.notify();
        });
        let owner = self.owner.clone();
        let child = cx.entity().downgrade();
        let origin = window.window_handle();
        cx.defer(move |cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(crate::tr!("media.choose_directory").into()),
            });
            cx.spawn(async move |cx| {
                let result = receiver.await;
                cx.update(|cx| {
                    owner.update(cx, |owner, cx| {
                        owner.prompt_open = false;
                        cx.notify();
                    });
                    let _ = cx.update_window(origin, |_, window, cx| {
                        let _ = child.update(cx, |child, cx| {
                            match result {
                                Ok(Ok(Some(paths))) => {
                                    if let Some(path) = paths.first()
                                        && let WindowContent::Settings(form) = &child.content
                                    {
                                        let input = match mode {
                                            crate::media_library::MediaMode::Videos => {
                                                &form.video_directory
                                            }
                                            crate::media_library::MediaMode::WallpaperEngine => {
                                                &form.wallpaper_directory
                                            }
                                            _ => &form.image_directory,
                                        };
                                        input.update(cx, |input, cx| {
                                            input.set_value(
                                                path.to_string_lossy().into_owned(),
                                                window,
                                                cx,
                                            )
                                        });
                                    }
                                }
                                Ok(Ok(None)) => {}
                                _ => child.error = crate::tr!("media.picker_failed").into(),
                            }
                            cx.notify();
                        });
                    });
                });
            })
            .detach();
        });
    }
    fn reset_main_window_size(&mut self, cx: &mut Context<Self>) {
        let WindowContent::Settings(form) = &mut self.content else {
            return;
        };
        if form.resetting_window_size || self.owner.read(cx).operation_pending() {
            return;
        }
        form.resetting_window_size = true;
        self.error.clear();
        self.message.clear();
        let view = cx.entity().downgrade();
        // Resizing the parent may synchronously render it. Release the settings
        // view lease first, while keeping native parent modality in place.
        cx.defer(move |cx| {
            let request =
                crate::app::shell::reset_main_window_size(cx).map_err(|error| format!("{error:#}"));
            cx.spawn(async move |cx| {
                let result = match request {
                    Ok(reply) => reply
                        .recv()
                        .await
                        .unwrap_or_else(|error| Err(error.to_string())),
                    Err(error) => Err(error),
                };
                let _ = view.update(cx, |this, cx| {
                    if let WindowContent::Settings(form) = &mut this.content {
                        form.resetting_window_size = false;
                    }
                    match result {
                        Ok(()) => {
                            this.message = crate::tr!("settings_window.window_size_reset").into()
                        }
                        Err(error) => {
                            this.error =
                                crate::tr!("settings_window.window_size_save_failed"; error = error)
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        });
        cx.notify();
    }

    pub(super) fn save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.owner.read(cx).operation_pending() {
            return;
        }
        let WindowContent::Settings(form) = &mut self.content else {
            return;
        };
        let interval = form.video_progress_interval.read(cx).value();
        let Some(video_progress_interval) = interval
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(Settings::parse_video_progress_interval)
        else {
            form.tab = SettingsTab::Media;
            form.video_progress_interval
                .focus_handle(cx)
                .focus(window, cx);
            self.error = crate::tr!("settings_window.video_progress_interval_invalid").into();
            cx.notify();
            return;
        };
        let count = form.version_limit.read(cx).value().trim().parse::<usize>();
        match count {
            Ok(max_versions) if (1..=1000).contains(&max_versions) => {
                let chatgpt_app_path = form
                    .app_path
                    .read(cx)
                    .value()
                    .trim()
                    .trim_matches('"')
                    .to_string();
                let settings = Settings {
                    language: form.language,
                    appearance: form.appearance,
                    animation_effects: form.animation_effects,
                    video_progress_interval,
                    background_playback: form.background_playback,
                    wallpaper_performance: form.wallpaper_performance,
                    startup_page: form.startup_page,
                    max_versions,
                    theme_image_directory: form
                        .image_directory
                        .read(cx)
                        .value()
                        .trim()
                        .trim_matches('"')
                        .to_string(),
                    theme_video_directory: form
                        .video_directory
                        .read(cx)
                        .value()
                        .trim()
                        .trim_matches('"')
                        .to_string(),
                    wallpaper_engine_directory: form
                        .wallpaper_directory
                        .read(cx)
                        .value()
                        .trim()
                        .trim_matches('"')
                        .to_string(),
                    wallpaper_preview_hover_only: form.wallpaper_preview_hover_only,
                    wallpaper_engine_app_path: form
                        .wallpaper_app_path
                        .read(cx)
                        .value()
                        .trim()
                        .trim_matches('"')
                        .to_string(),
                    chatgpt_app_path,
                    theme_directory: form
                        .theme_directory
                        .read(cx)
                        .value()
                        .trim()
                        .trim_matches('"')
                        .to_string(),
                    launch_at_login: form.launch_at_login,
                    launch_hidden_to_tray: form.launch_hidden_to_tray,
                    exit_on_close: form.exit_on_close,
                    auto_check_updates: form.auto_check_updates,
                };
                self.run(Operation::Settings(settings), window, cx);
            }
            _ => {
                form.tab = SettingsTab::Profiles;
                form.version_limit.focus_handle(cx).focus(window, cx);
                self.error =
                    crate::tr!("settings_window.enter_an_integer_between_1_and_1000").into();
                cx.notify();
            }
        }
    }

    fn choose_settings_path(
        &mut self,
        target: SettingsPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.owner.read(cx).operation_pending() {
            return;
        }
        self.owner.update(cx, |owner, cx| {
            owner.prompt_open = true;
            cx.notify();
        });
        let owner = self.owner.clone();
        let child = cx.entity().downgrade();
        let origin = window.window_handle();
        cx.defer(move |cx| {
            // .app bundles are selectable as files in NSOpenPanel; selecting a
            // parent folder is deliberately not accepted by path validation.
            let theme_directory = matches!(target, SettingsPath::ThemeDirectory);
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: !theme_directory,
                directories: theme_directory,
                multiple: false,
                prompt: Some(
                    if theme_directory {
                        crate::tr!("settings_window.choose_theme_directory")
                    } else if matches!(target, SettingsPath::WallpaperApp) {
                        crate::tr!("media.choose_wallpaper_app")
                    } else if cfg!(target_os = "macos") {
                        crate::tr!("settings_window.choose_chatgpt_app")
                    } else {
                        crate::tr!("settings_window.choose_chatgpt_exe")
                    }
                    .into(),
                ),
            });
            cx.spawn(async move |cx| {
                let result = receiver.await;
                cx.update(|cx| {
                    owner.update(cx, |owner, cx| {
                        owner.prompt_open = false;
                        cx.notify();
                    });
                    let _ = cx.update_window(origin, |_, window, cx| {
                        let _ = child.update(cx, |child, cx| {
                            match result {
                                Ok(Ok(Some(paths))) => {
                                    if let Some(path) = paths.first() {
                                        let text = path.to_string_lossy().to_string();
                                        match match target {
                                            SettingsPath::ThemeDirectory => Ok(()),
                                            SettingsPath::ChatGptApp => desktop::validate_paths(std::slice::from_ref(&text)),
                                            SettingsPath::WallpaperApp => wallpaper_app::validate_path(&text),
                                        } {
                                            Ok(()) => {
                                                if let WindowContent::Settings(form) =
                                                    &child.content
                                                {
                                                    let input = match target {
                                                        SettingsPath::ThemeDirectory => &form.theme_directory,
                                                        SettingsPath::ChatGptApp => &form.app_path,
                                                        SettingsPath::WallpaperApp => &form.wallpaper_app_path,
                                                    };
                                                    input.update(cx, |input, cx| {
                                                        input.set_value(text, window, cx)
                                                    });
                                                }
                                                child.error.clear();
                                            }
                                            Err(error) => child.error = format!("{error:#}"),
                                        }
                                    }
                                }
                                Ok(Ok(None)) => {}
                                Ok(Err(error)) => child.error = crate::tr!("settings_window.could_not_choose_the_path"; error = format!("{:#}", error)),
                                Err(_) => child.error = crate::tr!("settings_window.the_system_file_picker_returned_no_result_try_again").into(),
                            }
                            cx.notify();
                        });
                    });
                });
            })
            .detach();
        });
    }

    fn render_startup_page(
        &self,
        selected: MainPanel,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity().downgrade();
        Button::new("startup-page")
            .outline()
            .w_40()
            .justify_between()
            .label(startup_page_label(selected))
            .icon(IconName::ChevronDown)
            .accessibility_label(crate::tr!("settings_window.startup_page"))
            .disabled(busy)
            .dropdown_menu(move |mut menu, _, _| {
                for page in [MainPanel::Profiles, MainPanel::Themes] {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(startup_page_label(page))
                            .checked(page == selected)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    if this.owner.read(cx).operation_pending() {
                                        return;
                                    }
                                    if let WindowContent::Settings(form) = &mut this.content {
                                        form.startup_page = page;
                                    }
                                    this.error.clear();
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }

    pub(super) fn render_settings(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let WindowContent::Settings(form) = &self.content else {
            unreachable!()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                TabBar::new("settings-tabs")
                    .folder()
                    .small()
                    .menu(true)
                    .px_4()
                    .min_w_0()
                    .flex_shrink_0()
                    .selected_index(form.tab as usize)
                    .children(
                        SettingsTab::ALL.map(|tab| Tab::new().label(tab.label()).disabled(busy)),
                    )
                    .on_click(cx.listener(|this, index, _, cx| {
                        if let WindowContent::Settings(form) = &mut this.content
                            && let Some(&tab) = SettingsTab::ALL.get(*index)
                            && form.tab != tab
                        {
                            form.tab = tab;
                            cx.notify();
                        }
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id(form.tab.page_id())
                    .child(
                        match form.tab {
                            SettingsTab::General => self.render_general_settings(form, busy, cx),
                            SettingsTab::Startup => self.render_startup_settings(form, busy, cx),
                            SettingsTab::Profiles => self.render_profile_settings(form, busy, cx),
                            SettingsTab::Media => self.render_media_settings(form, busy, cx),
                            SettingsTab::Performance => {
                                self.render_performance_settings(form, busy, cx)
                            }
                            SettingsTab::Cache => self.render_cache_settings(form, busy, cx),
                            SettingsTab::About => self.render_about(cx),
                        }
                        .p_4(),
                    ),
            )
    }

    fn render_general_settings(&self, form: &SettingsForm, busy: bool, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_semibold()
                    .child(crate::tr!("settings_window.language")),
            )
            .child(
                RadioGroup::new("language")
                    .layout(Axis::Horizontal)
                    .selected_index(Some(if form.language == Language::English {
                        0
                    } else {
                        1
                    }))
                    .children([
                        Radio::new("language-en").label("English"),
                        Radio::new("language-zh-cn").label("简体中文"),
                    ])
                    .disabled(busy)
                    .on_change(cx.listener(|this, index, _, cx| {
                        if let WindowContent::Settings(form) = &mut this.content {
                            form.language = if *index == 0 {
                                Language::English
                            } else {
                                Language::SimplifiedChinese
                            };
                        }
                        this.error.clear();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("settings_window.language_help")),
            )
            .child(
                div()
                    .font_semibold()
                    .mt_2()
                    .child(crate::tr!("settings_window.appearance")),
            )
            .child(
                RadioGroup::new("appearance")
                    .layout(Axis::Horizontal)
                    .selected_index(Some(match form.appearance {
                        Appearance::System => 0,
                        Appearance::Light => 1,
                        Appearance::Dark => 2,
                    }))
                    .children([
                        Radio::new("appearance-system")
                            .label(crate::tr!("settings_window.appearance_system")),
                        Radio::new("appearance-light")
                            .label(crate::tr!("settings_window.appearance_light")),
                        Radio::new("appearance-dark")
                            .label(crate::tr!("settings_window.appearance_dark")),
                    ])
                    .disabled(busy)
                    .on_change(cx.listener(|this, index, _, cx| {
                        if let WindowContent::Settings(form) = &mut this.content {
                            form.appearance = match *index {
                                1 => Appearance::Light,
                                2 => Appearance::Dark,
                                _ => Appearance::System,
                            };
                        }
                        this.error.clear();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .font_semibold()
                    .mt_2()
                    .child(crate::tr!("settings_window.animation_effects")),
            )
            .child(
                RadioGroup::new("animation-effects")
                    .layout(Axis::Horizontal)
                    .selected_index(Some(match form.animation_effects {
                        AnimationEffects::System => 0,
                        AnimationEffects::Enabled => 1,
                        AnimationEffects::Disabled => 2,
                    }))
                    .children([
                        Radio::new("animation-system")
                            .label(crate::tr!("settings_window.animation_system")),
                        Radio::new("animation-enabled")
                            .label(crate::tr!("settings_window.animation_enabled")),
                        Radio::new("animation-disabled")
                            .label(crate::tr!("settings_window.animation_disabled")),
                    ])
                    .disabled(busy)
                    .on_change(cx.listener(|this, index, _, cx| {
                        if let WindowContent::Settings(form) = &mut this.content {
                            form.animation_effects = match *index {
                                1 => AnimationEffects::Enabled,
                                2 => AnimationEffects::Disabled,
                                _ => AnimationEffects::System,
                            };
                        }
                        this.error.clear();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("settings_window.animation_help")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .mt_2()
                    .child(
                        div()
                            .text_sm()
                            .child(crate::tr!("settings_window.window_size")),
                    )
                    .child(
                        Button::new("reset-main-window-size")
                            .outline()
                            .label(crate::tr!("settings_window.reset_window_size"))
                            .disabled(busy || form.resetting_window_size)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.reset_main_window_size(cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("settings_window.window_size_help")),
            )
            .child(self.render_log_settings(cx))
    }

    /// Log file location, with a shortcut to the newest file in Explorer/Finder.
    fn render_log_settings(&self, cx: &Context<Self>) -> Div {
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .mt_2()
                    .child(
                        div()
                            .text_sm()
                            .child(crate::tr!("settings_window.log_files")),
                    )
                    .child(
                        Button::new("open-log-directory")
                            .outline()
                            .icon(IconName::FolderOpen)
                            .label(crate::tr!("settings_window.open_log_directory"))
                            .disabled(crate::app::logging::directory().is_none())
                            .on_click(|_, _, cx| {
                                if let Some(directory) = crate::app::logging::directory() {
                                    let target = crate::app::logging::latest_file()
                                        .unwrap_or_else(|| directory.to_path_buf());
                                    cx.reveal_path(&target);
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!(
                        "settings_window.log_file_location";
                        path = crate::app::logging::directory()
                            .map(|directory| directory.display().to_string())
                            .unwrap_or_else(|| "-".into()),
                        days = crate::app::logging::RETAINED_DAYS
                    )),
            )
    }
    fn render_startup_settings(
        &self,
        form: &SettingsForm,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_semibold()
                    .child(crate::tr!("settings_window.startup_and_closing")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .child(crate::tr!("settings_window.startup_page")),
                    )
                    .child(self.render_startup_page(form.startup_page, busy, cx)),
            )
            .child(
                Switch::new("launch-at-login")
                    .label(crate::tr!("settings_window.launch_codex_switch_at_login"))
                    .checked(form.launch_at_login)
                    .disabled(busy)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        if let WindowContent::Settings(form) = &mut this.content {
                            form.launch_at_login = *checked;
                        }
                        this.error.clear();
                        cx.notify();
                    })),
            )
            .children(form.launch_at_login.then(|| {
                Switch::new("launch-hidden-to-tray")
                    .label(crate::tr!("settings_window.launch_hidden_to_tray"))
                    .checked(form.launch_hidden_to_tray)
                    .disabled(busy || !cfg!(any(target_os = "windows", target_os = "macos")))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        if let WindowContent::Settings(form) = &mut this.content {
                            form.launch_hidden_to_tray = *checked;
                        }
                        this.error.clear();
                        cx.notify();
                    }))
            }))
            .child(
                Switch::new("exit-on-close")
                    .label(crate::tr!(
                        "settings_window.quit_when_the_main_window_closes"
                    ))
                    .checked(form.exit_on_close)
                    .disabled(busy)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        if let WindowContent::Settings(form) = &mut this.content {
                            form.exit_on_close = *checked;
                        }
                        this.error.clear();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .font_semibold()
                    .mt_2()
                    .child(crate::tr!("update.settings_heading")),
            )
            .child(
                Switch::new("auto-check-updates")
                    .label(crate::tr!("update.auto_check_updates"))
                    .checked(form.auto_check_updates)
                    .disabled(busy)
                    .on_change(cx.listener(|this, checked, _, cx| {
                        if let WindowContent::Settings(form) = &mut this.content {
                            form.auto_check_updates = *checked;
                        }
                        this.error.clear();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("update.auto_check_help")),
            )
    }

    fn render_profile_settings(&self, form: &SettingsForm, busy: bool, cx: &Context<Self>) -> Div {
        div().flex().flex_col().gap_2()
                .child(div().font_semibold().child(crate::tr!("settings_window.back_up")))
                .child(div().text_sm().child(crate::tr!("settings_window.versions_to_keep_per_profile")))
                .child(Input::new(&form.version_limit).id("max-versions")
                    .aria_label(crate::tr!("settings_window.versions_to_keep_per_profile_1_to_1000")).disabled(busy))
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("settings_window.default_10_range_1_1000_applies_to_all_profiles")))
                .child(div().text_xs().text_color(cx.theme().warning)
                    .child(crate::tr!("settings_window.removed_versions_cannot_be_recovered_the_current_configuration_files")))
                .child(div().font_semibold().mt_2().child(crate::tr!("settings_window.desktop_app")))
                .child(div().text_sm().child(crate::tr!("settings_window.chatgpt_app_path_optional")))
                .child(div().flex().items_center().gap_2()
                    .child(Input::new(&form.app_path).id("chatgpt-app-path")
                        .flex_1().min_w_0().aria_label(crate::tr!("settings_window.chatgpt_app_path_leave_blank_to_detect_automatically")).disabled(busy))
                    .child(Button::new("choose-chatgpt-app").outline().icon(IconName::FolderOpen)
                        .label(crate::tr!("settings_window.choose")).disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| this.choose_settings_path(SettingsPath::ChatGptApp, window, cx)))))
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(if cfg!(target_os = "macos") { crate::tr!("settings_window.leave_blank_to_detect_automatically_or_select_chatgpt_app") } else { crate::tr!("settings_window.leave_blank_to_detect_automatically_or_select_chatgpt_exe") }))
    }

    fn render_media_settings(&self, form: &SettingsForm, busy: bool, cx: &Context<Self>) -> Div {
        use crate::media_library::MediaMode;
        div().flex().flex_col().gap_2()
                .child(div().flex().items_center().gap_3()
                    .child(div().text_sm().child(crate::tr!("settings_window.video_progress_interval")))
                    .child(Input::new(&form.video_progress_interval).id("video-progress-interval").w_24()
                        .aria_label(crate::tr!("settings_window.video_progress_interval")).disabled(busy)))
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("settings_window.video_progress_interval_help")))
                .children([
                    (MediaMode::Themes, &form.theme_directory, "theme-directory", crate::tr!("settings_window.theme_directory_optional")),
                    (MediaMode::Images, &form.image_directory, "image-directory", crate::tr!("media.image_directory")),
                    (MediaMode::Videos, &form.video_directory, "video-directory", crate::tr!("media.video_directory")),
                    (MediaMode::WallpaperEngine, &form.wallpaper_directory, "wallpaper-directory", crate::tr!("media.wallpaper_directory")),
                ].map(|(mode, input, id, label)| {
                    let value = input.read(cx).value().to_string();
                    let uses_default = value.trim().trim_matches('"').is_empty();
                    let help = if mode == MediaMode::WallpaperEngine {
                        Some(if cfg!(target_os = "macos") {
                            crate::tr!("media.wallpaper_directory_help_macos")
                        } else {
                            crate::tr!("media.wallpaper_directory_help")
                        }.into())
                    } else if uses_default {
                        settings_library_directory(mode, "").ok().map(|path| {
                            crate::tr!("settings_window.default_library_path"; path = path.display())
                        })
                    } else {
                        None
                    };
                    div().flex().flex_col().gap_2()
                        .child(div().text_sm().child(label))
                        .child(div().flex().items_center().gap_2()
                            .child(Input::new(input).id(id).flex_1().min_w_0().aria_label(label).disabled(busy))
                            .child(Button::new(format!("choose-{id}")).outline()
                                .icon(IconName::FolderOpen).label(crate::tr!("settings_window.choose")).disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if mode == MediaMode::Themes {
                                        this.choose_settings_path(SettingsPath::ThemeDirectory, window, cx);
                                    } else {
                                        this.choose_media_directory(mode, window, cx);
                                    }
                                })))
                            .children((mode != MediaMode::WallpaperEngine).then(|| {
                                Button::new(format!("open-{id}")).outline()
                                    .label(crate::tr!("settings_window.open_library_path"))
                                    .disabled(busy).on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_library_directory(mode, &value, cx);
                                    }))
                            })))
                        .children(help.map(|help| div().text_xs().text_color(cx.theme().muted_foreground).child(help)))
                }))
                .child(div().flex().flex_col().gap_2()
                    .child(div().text_sm().child(crate::tr!("media.wallpaper_app_path")))
                    .child(div().flex().items_center().gap_2()
                        .child(Input::new(&form.wallpaper_app_path).id("wallpaper-app-path")
                            .flex_1().min_w_0().aria_label(crate::tr!("media.wallpaper_app_path")).disabled(busy))
                        .child(Button::new("choose-wallpaper-app-path").outline()
                            .icon(IconName::FolderOpen).label(crate::tr!("settings_window.choose")).disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_settings_path(SettingsPath::WallpaperApp, window, cx);
                            }))))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground)
                        .child(if cfg!(target_os = "macos") {
                            crate::tr!("media.wallpaper_app_path_help_macos")
                        } else {
                            crate::tr!("media.wallpaper_app_path_help")
                        })))
    }

    fn open_library_directory(
        &mut self,
        mode: crate::media_library::MediaMode,
        value: &str,
        cx: &mut Context<Self>,
    ) {
        let directory = settings_library_directory(mode, value);
        let uses_default = value.trim().trim_matches('"').is_empty();
        let job = cx.background_spawn(async move {
            let path = directory?;
            if uses_default {
                std::fs::create_dir_all(&path)?;
            }
            anyhow::ensure!(
                path.is_dir(),
                crate::tr!("media.source_unavailable"; path = path.display())
            );
            Ok(path)
        });
        self.error.clear();
        cx.notify();
        cx.spawn(async move |this, cx| match job.await {
            Ok(path) => cx.update(|cx| cx.open_with_system(&path)),
            Err(error) => {
                let _ = this.update(cx, |this, cx| {
                    this.error = format!("{error:#}");
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn render_cache_settings(
        &self,
        form: &SettingsForm,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_semibold()
                    .child(crate::tr!("settings_window.thumbnail_cache")),
            )
            .child(
                Button::new("open-thumbnail-cache")
                    .outline()
                    .icon(IconName::FolderOpen)
                    .label(crate::tr!("media.cache_open"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.open_thumbnail_cache(cx))),
            )
            .child(self.render_thumbnail_cache_actions(form, busy, cx))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("media.cache_help")),
            )
    }

    fn open_thumbnail_cache(&mut self, cx: &mut Context<Self>) {
        let job = cx.background_spawn(async move {
            let path = crate::media_library::thumbnail_cache::directory()?;
            std::fs::create_dir_all(&path)?;
            anyhow::Ok(path)
        });
        cx.spawn(async move |this, cx| match job.await {
            Ok(path) => cx.update(|cx| cx.open_with_system(&path)),
            Err(error) => {
                let _ = this.update(cx, |this, cx| {
                    this.error = format!("{error:#}");
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

fn settings_library_directory(
    mode: crate::media_library::MediaMode,
    value: &str,
) -> anyhow::Result<PathBuf> {
    if mode == crate::media_library::MediaMode::Themes {
        crate::media_library::theme_catalog::directory(value)
    } else {
        crate::media_library::default_directory(mode, value)
    }
}

fn startup_page_label(page: MainPanel) -> &'static str {
    match page {
        MainPanel::Profiles => crate::tr!("view.profiles_tab"),
        MainPanel::Themes => crate::tr!("view.themes_tab"),
    }
}
