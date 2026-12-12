mod about;
mod performance;
mod thumbnail_cache;

use crate::app::animation::AnimationEffects;
use crate::app::appearance::Appearance;
use crate::app::i18n::Language;
use crate::app::workspace::Workspace;
use crate::media_library::quality::WallpaperPerformance;
use crate::media_library::wallpaper_app;
use crate::persistence::settings::{AntigravityDefaultTab, CodexDefaultTab, Settings, StartupPage};
use crate::targets::codex::desktop;
use crate::targets::codex::view::{OperationFinished, Switcher};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    radio::{Radio, RadioGroup},
    scroll::ScrollableElement,
    switch::Switch,
    tab::{Tab, TabBar},
};
use gpui_kit::*;
use std::path::PathBuf;

actions!(settings_window, [SaveSettings, CloseSettings]);

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-s"
            } else {
                "ctrl-s"
            },
            SaveSettings,
            Some("SettingsWindow"),
        ),
        KeyBinding::new("escape", CloseSettings, Some("SettingsWindow")),
    ]);
}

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
    AntigravityApp,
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

pub(crate) struct SettingsWindow {
    workspace: Entity<Workspace>,
    codex: Entity<Switcher>,
    tab: SettingsTab,
    version_limit: Entity<InputState>,
    video_progress_interval: Entity<InputState>,
    app_path: Entity<InputState>,
    antigravity_app_path: Entity<InputState>,
    antigravity_use_proxy: bool,
    theme_directory: Entity<InputState>,
    image_directory: Entity<InputState>,
    video_directory: Entity<InputState>,
    wallpaper_directory: Entity<InputState>,
    wallpaper_app_path: Entity<InputState>,
    antigravity_settings_theme: bool,
    gif_fps: u8,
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
    startup_page: StartupPage,
    codex_default_tab: CodexDefaultTab,
    antigravity_default_tab: AntigravityDefaultTab,
    resetting_window_size: bool,
    cache_busy: bool,
    cache_usage: Option<u64>,
    error: String,
    message: String,
    rendered_language: Language,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

pub(crate) fn open(workspace: Entity<Workspace>, cx: &mut App) {
    cx.defer(move |cx| {
        if crate::platform::native_modal::activate(cx) {
            return;
        }
        if activate_existing(&workspace, cx).is_some() {
            return;
        }
        // Tray actions can open Settings while the main window is hidden/closed.
        // Show its parent first, then create the owned dialog outside any entity lease.
        let parent = crate::app::shell::show_main(cx);
        open_at(workspace, parent, cx);
    });
}

pub(crate) fn open_at(
    workspace: Entity<Workspace>,
    parent: Option<AnyWindowHandle>,
    cx: &mut App,
) -> Option<AnyWindowHandle> {
    if let Some(existing) = activate_existing(&workspace, cx) {
        return Some(existing);
    }
    let default_size = size(px(600.), px(520.));
    let minimum_size = size(px(460.), px(380.));
    let (bounds, display_id) =
        crate::app::window::window_placement::centered_on_main(default_size, cx);
    let options = WindowOptions {
        show: false,
        focus: false,
        is_minimizable: false,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        window_min_size: Some(minimum_size),
        ..crate::app::window::window_chrome::options(window_title())
    };
    let settings = workspace.read(cx).codex().read(cx).current_settings();
    let child_workspace = workspace.clone();
    let opened = open_window(options, cx, move |window, cx| {
        crate::app::appearance::watch(window, cx);
        cx.new(|cx| SettingsWindow::new(child_workspace, settings, window, cx))
    })
    .and_then(|(handle, _)| {
        let result = parent
            .ok_or_else(|| anyhow::anyhow!("Could not find the modal parent window"))
            .and_then(|parent| crate::platform::native_modal::attach(parent, handle, cx));
        if let Err(error) = result {
            let _ = cx.update_window(handle, |_, window, _| window.remove_window());
            return Err(error);
        }
        let _ = cx.update_window(handle, |_, window, _| window.activate_window());
        Ok(handle)
    });
    match opened {
        Ok(handle) => {
            workspace.update(cx, |workspace, _| {
                workspace.set_settings_window(Some(handle));
            });
            Some(handle)
        }
        Err(error) => {
            Workspace::report_shell_error(
                &workspace,
                crate::tr!("auxiliary_window.could_not_open_the_window"; error = format!("{:#}", error)),
                cx,
            );
            None
        }
    }
}

fn activate_existing(workspace: &Entity<Workspace>, cx: &mut App) -> Option<AnyWindowHandle> {
    let handle = workspace.read(cx).settings_window()?;
    if cx
        .update_window(handle, |_, window, _| window.activate_window())
        .is_ok()
    {
        return Some(handle);
    }
    workspace.update(cx, |workspace, _| {
        workspace.clear_settings_window(handle);
    });
    None
}

fn window_title() -> String {
    crate::tr!("auxiliary_window.settings").into()
}

impl SettingsWindow {
    pub(crate) fn new(
        workspace: Entity<Workspace>,
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let codex = workspace.read(cx).codex().clone();
        let antigravity = workspace.read(cx).antigravity().clone();
        let focus = cx.focus_handle();
        focus.focus(window, cx);

        let image_directory =
            cx.new(|cx| InputState::new(window, cx).default_value(settings.theme_image_directory));
        let video_directory =
            cx.new(|cx| InputState::new(window, cx).default_value(settings.theme_video_directory));
        let wallpaper_directory = cx.new(|cx| {
            InputState::new(window, cx).default_value(settings.wallpaper_engine_directory)
        });
        let wallpaper_app_path = cx.new(|cx| {
            InputState::new(window, cx).default_value(settings.wallpaper_engine_app_path)
        });
        let version_limit = cx
            .new(|cx| InputState::new(window, cx).default_value(settings.max_versions.to_string()));
        let video_progress_interval = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(settings.video_progress_interval.as_secs_f64().to_string())
        });
        let app_path =
            cx.new(|cx| InputState::new(window, cx).default_value(settings.chatgpt_app_path));
        let antigravity_app_path =
            cx.new(|cx| InputState::new(window, cx).default_value(settings.antigravity_app_path));
        let theme_directory =
            cx.new(|cx| InputState::new(window, cx).default_value(settings.theme_directory));

        let mut subscriptions = vec![
            cx.observe_in(&codex, window, |this, _, window, cx| {
                let language = crate::app::i18n::language();
                if this.rendered_language != language {
                    this.rendered_language = language;
                    window.set_window_title(&window_title());
                    this.error.clear();
                    this.message.clear();
                }
                cx.notify();
            }),
            cx.observe(&antigravity, |_, _, cx| {
                cx.notify();
            }),
            cx.subscribe_in(
                &codex,
                window,
                |this, _, event: &OperationFinished, window, cx| {
                    if event.origin != Some(window.window_handle()) {
                        return;
                    }
                    if event.success {
                        this.error.clear();
                        this.message = event.message.clone();
                    } else {
                        this.error = event.message.clone();
                    }
                    cx.notify();
                },
            ),
        ];

        for input in [
            &version_limit,
            &app_path,
            &antigravity_app_path,
            &theme_directory,
            &image_directory,
            &video_directory,
        ] {
            subscriptions.push(
                cx.subscribe_in(input, window, |this, _, event, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.error.clear();
                        cx.notify();
                    }
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_settings(window, cx);
                    }
                }),
            );
        }

        let view = cx.entity().downgrade();
        let close_workspace = workspace.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let allow = view
                .update(cx, |this, cx| this.allow_close(cx))
                .unwrap_or(true);
            if allow {
                let handle = window.window_handle();
                if let Some(workspace) = close_workspace.upgrade() {
                    workspace.update(cx, |workspace, _| workspace.clear_settings_window(handle));
                }
                crate::platform::native_modal::release(handle, cx);
            }
            allow
        });

        Self {
            workspace,
            codex,
            tab: SettingsTab::General,
            version_limit,
            video_progress_interval,
            app_path,
            antigravity_app_path,
            antigravity_use_proxy: settings.antigravity_use_proxy,
            theme_directory,
            image_directory,
            video_directory,
            wallpaper_directory,
            wallpaper_app_path,
            antigravity_settings_theme: settings.antigravity_settings_theme,
            gif_fps: settings.gif_fps,
            wallpaper_preview_hover_only: settings.wallpaper_preview_hover_only,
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
            codex_default_tab: settings.codex_default_tab,
            antigravity_default_tab: settings.antigravity_default_tab,
            resetting_window_size: false,
            cache_busy: false,
            cache_usage: None,
            error: String::new(),
            message: String::new(),
            rendered_language: crate::app::i18n::language(),
            focus,
            _subscriptions: subscriptions,
        }
    }

    fn operation_pending(&self, cx: &App) -> bool {
        self.workspace.read(cx).any_operation_pending(cx)
    }

    fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.operation_pending(cx) {
            self.error =
                crate::tr!("auxiliary_window.an_operation_is_in_progress_wait_for_it_to").into();
            cx.notify();
            return false;
        }
        true
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.allow_close(cx) {
            let handle = window.window_handle();
            self.workspace
                .update(cx, |workspace, _| workspace.clear_settings_window(handle));
            crate::platform::native_modal::release(handle, cx);
            window.remove_window();
        }
    }

    fn choose_media_directory(
        &mut self,
        mode: crate::media_library::MediaMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending(cx) {
            return;
        }
        self.codex
            .update(cx, |codex, cx| codex.set_prompt_open(true, cx));
        let codex = self.codex.clone();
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
                    codex.update(cx, |codex, cx| codex.set_prompt_open(false, cx));
                    let _ = cx.update_window(origin, |_, window, cx| {
                        let _ = child.update(cx, |child, cx| {
                            match result {
                                Ok(Ok(Some(paths))) => {
                                    if let Some(path) = paths.first() {
                                        let input = match mode {
                                            crate::media_library::MediaMode::Videos => {
                                                &child.video_directory
                                            }
                                            crate::media_library::MediaMode::WallpaperEngine => {
                                                &child.wallpaper_directory
                                            }
                                            _ => &child.image_directory,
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
        if self.resetting_window_size || self.operation_pending(cx) {
            return;
        }
        self.resetting_window_size = true;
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
                    this.resetting_window_size = false;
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

    fn save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending(cx) {
            return;
        }
        let interval = self.video_progress_interval.read(cx).value();
        let Some(video_progress_interval) = interval
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(Settings::parse_video_progress_interval)
        else {
            self.tab = SettingsTab::Media;
            self.video_progress_interval
                .focus_handle(cx)
                .focus(window, cx);
            self.error = crate::tr!("settings_window.video_progress_interval_invalid").into();
            cx.notify();
            return;
        };
        let count = self.version_limit.read(cx).value().trim().parse::<usize>();
        match count {
            Ok(max_versions) if (1..=1000).contains(&max_versions) => {
                let chatgpt_app_path = self
                    .app_path
                    .read(cx)
                    .value()
                    .trim()
                    .trim_matches('"')
                    .to_string();
                let antigravity_app_path = self
                    .antigravity_app_path
                    .read(cx)
                    .value()
                    .trim()
                    .trim_matches('"')
                    .to_string();
                let settings = Settings {
                    language: self.language,
                    appearance: self.appearance,
                    animation_effects: self.animation_effects,
                    video_progress_interval,
                    background_playback: self.background_playback,
                    wallpaper_performance: self.wallpaper_performance,
                    startup_page: self.startup_page,
                    codex_default_tab: self.codex_default_tab,
                    antigravity_default_tab: self.antigravity_default_tab,
                    max_versions,
                    theme_image_directory: self
                        .image_directory
                        .read(cx)
                        .value()
                        .trim()
                        .trim_matches('"')
                        .to_string(),
                    theme_video_directory: self
                        .video_directory
                        .read(cx)
                        .value()
                        .trim()
                        .trim_matches('"')
                        .to_string(),
                    wallpaper_engine_directory: self
                        .wallpaper_directory
                        .read(cx)
                        .value()
                        .trim()
                        .trim_matches('"')
                        .to_string(),
                    antigravity_settings_theme: self.antigravity_settings_theme,
                    gif_fps: self.gif_fps,
                    wallpaper_preview_hover_only: self.wallpaper_preview_hover_only,
                    wallpaper_engine_app_path: self
                        .wallpaper_app_path
                        .read(cx)
                        .value()
                        .trim()
                        .trim_matches('"')
                        .to_string(),
                    chatgpt_app_path,
                    antigravity_app_path,
                    antigravity_use_proxy: self.antigravity_use_proxy,
                    antigravity_localization_enabled: self
                        .codex
                        .read(cx)
                        .current_settings()
                        .antigravity_localization_enabled,
                    antigravity_keep_english_labels: self
                        .codex
                        .read(cx)
                        .current_settings()
                        .antigravity_keep_english_labels,
                    theme_directory: self
                        .theme_directory
                        .read(cx)
                        .value()
                        .trim()
                        .trim_matches('"')
                        .to_string(),
                    launch_at_login: self.launch_at_login,
                    launch_hidden_to_tray: self.launch_hidden_to_tray,
                    exit_on_close: self.exit_on_close,
                    auto_check_updates: self.auto_check_updates,
                };
                self.error.clear();
                self.message = self
                    .codex
                    .update(cx, |codex, cx| codex.save_settings(settings, window, cx));
                cx.notify();
            }
            _ => {
                self.tab = SettingsTab::Profiles;
                self.version_limit.focus_handle(cx).focus(window, cx);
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
        if self.operation_pending(cx) {
            return;
        }
        self.codex
            .update(cx, |codex, cx| codex.set_prompt_open(true, cx));
        let codex = self.codex.clone();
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
                    } else if matches!(target, SettingsPath::AntigravityApp) {
                        if cfg!(target_os = "macos") {
                            crate::tr!("antigravity.choose_app_macos")
                        } else {
                            crate::tr!("antigravity.choose_app_windows")
                        }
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
                    codex.update(cx, |codex, cx| codex.set_prompt_open(false, cx));
                    let _ = cx.update_window(origin, |_, window, cx| {
                        let _ = child.update(cx, |child, cx| {
                            match result {
                                Ok(Ok(Some(paths))) => {
                                    if let Some(path) = paths.first() {
                                        let text = path.to_string_lossy().to_string();
                                        match match target {
                                            SettingsPath::ThemeDirectory => Ok(()),
                                            SettingsPath::ChatGptApp => desktop::validate_paths(std::slice::from_ref(&text)),
                                            SettingsPath::AntigravityApp => {
                                                crate::targets::antigravity::app::validate_path(&text)
                                            }
                                            SettingsPath::WallpaperApp => wallpaper_app::validate_path(&text),
                                        } {
                                            Ok(()) => {
                                                let input = match target {
                                                    SettingsPath::ThemeDirectory => &child.theme_directory,
                                                    SettingsPath::ChatGptApp => &child.app_path,
                                                    SettingsPath::AntigravityApp => {
                                                        &child.antigravity_app_path
                                                    }
                                                    SettingsPath::WallpaperApp => &child.wallpaper_app_path,
                                                };
                                                input.update(cx, |input, cx| {
                                                    input.set_value(text, window, cx)
                                                });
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
        selected: StartupPage,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity().downgrade();
        Button::new("startup-page")
            .outline()
            .w_56()
            .justify_between()
            .label(selected.label())
            .icon(IconName::ChevronDown)
            .accessibility_label(crate::tr!("settings_window.startup_page"))
            .disabled(busy)
            .dropdown_menu(move |mut menu, _, _| {
                for page in StartupPage::ALL {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(page.label())
                            .checked(page == selected)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    if this.operation_pending(cx) {
                                        return;
                                    }
                                    this.startup_page = page;
                                    this.error.clear();
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }

    fn render_codex_default_tab(
        &self,
        selected: CodexDefaultTab,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity().downgrade();
        Button::new("codex-default-tab")
            .outline()
            .w_56()
            .justify_between()
            .label(selected.label())
            .icon(IconName::ChevronDown)
            .accessibility_label(crate::tr!("settings_window.codex_default_tab"))
            .disabled(busy)
            .dropdown_menu(move |mut menu, _, _| {
                for tab in CodexDefaultTab::ALL {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(tab.label())
                            .checked(tab == selected)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    if this.operation_pending(cx) {
                                        return;
                                    }
                                    this.codex_default_tab = tab;
                                    this.error.clear();
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }

    fn render_antigravity_default_tab(
        &self,
        selected: AntigravityDefaultTab,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity().downgrade();
        Button::new("antigravity-default-tab")
            .outline()
            .w_56()
            .justify_between()
            .label(selected.label())
            .icon(IconName::ChevronDown)
            .accessibility_label(crate::tr!("settings_window.antigravity_default_tab"))
            .disabled(busy)
            .dropdown_menu(move |mut menu, _, _| {
                for tab in AntigravityDefaultTab::ALL {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(tab.label())
                            .checked(tab == selected)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    if this.operation_pending(cx) {
                                        return;
                                    }
                                    this.antigravity_default_tab = tab;
                                    this.error.clear();
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }

    fn render_settings(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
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
                    .selected_index(self.tab as usize)
                    .children(
                        SettingsTab::ALL.map(|tab| Tab::new().label(tab.label()).disabled(busy)),
                    )
                    .on_click(cx.listener(|this, index, _, cx| {
                        if let Some(&tab) = SettingsTab::ALL.get(*index)
                            && this.tab != tab
                        {
                            this.tab = tab;
                            cx.notify();
                        }
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id(self.tab.page_id())
                    .child(
                        match self.tab {
                            SettingsTab::General => self.render_general_settings(busy, cx),
                            SettingsTab::Startup => self.render_startup_settings(busy, cx),
                            SettingsTab::Profiles => self.render_profile_settings(busy, cx),
                            SettingsTab::Media => self.render_media_settings(busy, cx),
                            SettingsTab::Performance => self.render_performance_settings(busy, cx),
                            SettingsTab::Cache => self.render_cache_settings(busy, cx),
                            SettingsTab::About => self.render_about(cx),
                        }
                        .p_4(),
                    ),
            )
    }

    fn render_general_settings(&self, busy: bool, cx: &Context<Self>) -> Div {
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
                    .selected_index(Some(if self.language == Language::English {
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
                        this.language = if *index == 0 {
                            Language::English
                        } else {
                            Language::SimplifiedChinese
                        };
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
                    .selected_index(Some(match self.appearance {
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
                        this.appearance = match *index {
                            1 => Appearance::Light,
                            2 => Appearance::Dark,
                            _ => Appearance::System,
                        };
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
                    .selected_index(Some(match self.animation_effects {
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
                        this.animation_effects = match *index {
                            1 => AnimationEffects::Enabled,
                            2 => AnimationEffects::Disabled,
                            _ => AnimationEffects::System,
                        };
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
                            .disabled(busy || self.resetting_window_size)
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

    fn render_startup_settings(&self, busy: bool, cx: &mut Context<Self>) -> Div {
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
                            .w_40()
                            .flex_shrink_0()
                            .text_sm()
                            .child(crate::tr!("settings_window.startup_page")),
                    )
                    .child(self.render_startup_page(self.startup_page, busy, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w_40()
                            .flex_shrink_0()
                            .text_sm()
                            .child(crate::tr!("settings_window.codex_default_tab")),
                    )
                    .child(self.render_codex_default_tab(self.codex_default_tab, busy, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w_40()
                            .flex_shrink_0()
                            .text_sm()
                            .child(crate::tr!("settings_window.antigravity_default_tab")),
                    )
                    .child(self.render_antigravity_default_tab(
                        self.antigravity_default_tab,
                        busy,
                        cx,
                    )),
            )
            .child(
                Switch::new("launch-at-login")
                    .label(crate::tr!("settings_window.launch_codex_switch_at_login"))
                    .checked(self.launch_at_login)
                    .disabled(busy)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.launch_at_login = *checked;
                        this.error.clear();
                        cx.notify();
                    })),
            )
            .children(self.launch_at_login.then(|| {
                Switch::new("launch-hidden-to-tray")
                    .label(crate::tr!("settings_window.launch_hidden_to_tray"))
                    .checked(self.launch_hidden_to_tray)
                    .disabled(busy || !cfg!(any(target_os = "windows", target_os = "macos")))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.launch_hidden_to_tray = *checked;
                        this.error.clear();
                        cx.notify();
                    }))
            }))
            .child(
                Switch::new("exit-on-close")
                    .label(crate::tr!(
                        "settings_window.quit_when_the_main_window_closes"
                    ))
                    .checked(self.exit_on_close)
                    .disabled(busy)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.exit_on_close = *checked;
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
                    .checked(self.auto_check_updates)
                    .disabled(busy)
                    .on_change(cx.listener(|this, checked, _, cx| {
                        this.auto_check_updates = *checked;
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

    fn render_profile_settings(&self, busy: bool, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_semibold().child(crate::tr!("settings_window.back_up")))
            .child(div().text_sm().child(crate::tr!("settings_window.versions_to_keep_per_profile")))
            .child(
                Input::new(&self.version_limit)
                    .id("max-versions")
                    .aria_label(crate::tr!("settings_window.versions_to_keep_per_profile_1_to_1000"))
                    .disabled(busy),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("settings_window.default_10_range_1_1000_applies_to_all_profiles")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child(crate::tr!("settings_window.removed_versions_cannot_be_recovered_the_current_configuration_files")),
            )
            .child(div().font_semibold().mt_2().child(crate::tr!("settings_window.desktop_app")))
            .child(div().text_sm().child(crate::tr!("settings_window.chatgpt_app_path_optional")))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Input::new(&self.app_path)
                            .id("chatgpt-app-path")
                            .flex_1()
                            .min_w_0()
                            .aria_label(crate::tr!(
                                "settings_window.chatgpt_app_path_leave_blank_to_detect_automatically"
                            ))
                            .disabled(busy),
                    )
                    .child(
                        Button::new("choose-chatgpt-app")
                            .outline()
                            .icon(IconName::FolderOpen)
                            .label(crate::tr!("settings_window.choose"))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_settings_path(SettingsPath::ChatGptApp, window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if cfg!(target_os = "macos") {
                        crate::tr!("settings_window.leave_blank_to_detect_automatically_or_select_chatgpt_app")
                    } else {
                        crate::tr!("settings_window.leave_blank_to_detect_automatically_or_select_chatgpt_exe")
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .mt_2()
                    .child(crate::tr!("antigravity.app_path_optional")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Input::new(&self.antigravity_app_path)
                            .id("antigravity-app-path")
                            .flex_1()
                            .min_w_0()
                            .aria_label(crate::tr!("antigravity.app_path_placeholder"))
                            .disabled(busy),
                    )
                    .child(
                        Button::new("choose-antigravity-app")
                            .outline()
                            .icon(IconName::FolderOpen)
                            .label(crate::tr!("settings_window.choose"))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_settings_path(SettingsPath::AntigravityApp, window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if cfg!(target_os = "macos") {
                        crate::tr!("antigravity.app_path_help_macos")
                    } else {
                        crate::tr!("antigravity.app_path_help_windows")
                    }),
            )
            .child(
                Switch::new("antigravity-use-proxy")
                    .label(crate::tr!("antigravity.use_proxy_label"))
                    .checked(self.antigravity_use_proxy)
                    .disabled(busy)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.antigravity_use_proxy = *checked;
                        this.error.clear();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("antigravity.use_proxy_help")),
            )
    }

    fn render_media_settings(&self, busy: bool, cx: &Context<Self>) -> Div {
        use crate::media_library::MediaMode;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().text_sm().child(crate::tr!("settings_window.video_progress_interval")))
                    .child(
                        Input::new(&self.video_progress_interval)
                            .id("video-progress-interval")
                            .w_24()
                            .aria_label(crate::tr!("settings_window.video_progress_interval"))
                            .disabled(busy),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::tr!("settings_window.video_progress_interval_help")),
            )
            .child(
                Switch::new("antigravity-settings-theme")
                    .label(crate::tr!("settings_window.antigravity_settings_theme"))
                    .checked(self.antigravity_settings_theme)
                    .disabled(busy)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.antigravity_settings_theme = *checked;
                        this.error.clear();
                        cx.notify();
                    })),
            )
            .children(
                [
                    (
                        MediaMode::Themes,
                        &self.theme_directory,
                        "theme-directory",
                        crate::tr!("settings_window.theme_directory_optional"),
                    ),
                    (
                        MediaMode::Images,
                        &self.image_directory,
                        "image-directory",
                        crate::tr!("media.image_directory"),
                    ),
                    (
                        MediaMode::Videos,
                        &self.video_directory,
                        "video-directory",
                        crate::tr!("media.video_directory"),
                    ),
                    (
                        MediaMode::WallpaperEngine,
                        &self.wallpaper_directory,
                        "wallpaper-directory",
                        crate::tr!("media.wallpaper_directory"),
                    ),
                ]
                .map(|(mode, input, id, label)| {
                    let value = input.read(cx).value().to_string();
                    let uses_default = value.trim().trim_matches('"').is_empty();
                    let help = if mode == MediaMode::WallpaperEngine {
                        Some(
                            if cfg!(target_os = "macos") {
                                crate::tr!("media.wallpaper_directory_help_macos")
                            } else {
                                crate::tr!("media.wallpaper_directory_help")
                            }
                            .into(),
                        )
                    } else if uses_default {
                        settings_library_directory(mode, "").ok().map(|path| {
                            crate::tr!("settings_window.default_library_path"; path = path.display())
                        })
                    } else {
                        None
                    };
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(div().text_sm().child(label))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Input::new(input)
                                        .id(id)
                                        .flex_1()
                                        .min_w_0()
                                        .aria_label(label)
                                        .disabled(busy),
                                )
                                .child(
                                    Button::new(format!("choose-{id}"))
                                        .outline()
                                        .icon(IconName::FolderOpen)
                                        .label(crate::tr!("settings_window.choose"))
                                        .disabled(busy)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if mode == MediaMode::Themes {
                                                this.choose_settings_path(
                                                    SettingsPath::ThemeDirectory,
                                                    window,
                                                    cx,
                                                );
                                            } else {
                                                this.choose_media_directory(mode, window, cx);
                                            }
                                        })),
                                )
                                .children((mode != MediaMode::WallpaperEngine).then(|| {
                                    Button::new(format!("open-{id}"))
                                        .outline()
                                        .label(crate::tr!("settings_window.open_library_path"))
                                        .disabled(busy)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_library_directory(mode, &value, cx);
                                        }))
                                })),
                        )
                        .children(help.map(|help| {
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(help)
                        }))
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().child(crate::tr!("media.wallpaper_app_path")))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Input::new(&self.wallpaper_app_path)
                                    .id("wallpaper-app-path")
                                    .flex_1()
                                    .min_w_0()
                                    .aria_label(crate::tr!("media.wallpaper_app_path"))
                                    .disabled(busy),
                            )
                            .child(
                                Button::new("choose-wallpaper-app-path")
                                    .outline()
                                    .icon(IconName::FolderOpen)
                                    .label(crate::tr!("settings_window.choose"))
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.choose_settings_path(
                                            SettingsPath::WallpaperApp,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if cfg!(target_os = "macos") {
                                crate::tr!("media.wallpaper_app_path_help_macos")
                            } else {
                                crate::tr!("media.wallpaper_app_path_help")
                            }),
                    ),
            )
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

    fn render_cache_settings(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .font_semibold()
                    .child(crate::tr!("settings_window.thumbnail_cache")),
            )
            .child(self.render_thumbnail_cache_actions(busy, cx))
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

    fn render_footer(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .p_3()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            // AppKit sheets hide the native traffic lights, so Settings needs
            // an explicit dismiss action alongside Save, like the media editors.
            .children(cfg!(target_os = "macos").then(|| {
                Button::new("close-settings")
                    .outline()
                    .label(crate::tr!("desktop.close"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.request_close(window, cx);
                    }))
            }))
            .child(
                Button::new("save-settings")
                    .primary()
                    .icon(IconName::Save)
                    .label(crate::tr!("auxiliary_window.save_settings"))
                    .tooltip(if cfg!(target_os = "macos") {
                        "⌘S"
                    } else {
                        "Ctrl+S"
                    })
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.save_settings(window, cx))),
            )
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.operation_pending(cx);
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .text_sm()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .key_context("SettingsWindow")
            .on_action(
                cx.listener(|this, _: &SaveSettings, window, cx| this.save_settings(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CloseSettings, window, cx| this.request_close(window, cx)),
            )
            .child(
                crate::app::window::window_chrome::modal_title_bar(window_title()).on_close_window(
                    cx.listener(|this, _, window, cx| {
                        this.request_close(window, cx);
                    }),
                ),
            )
            .child(self.render_settings(busy, cx))
            .children((!self.error.is_empty()).then(|| {
                div()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .flex_shrink_0()
                    .text_color(cx.theme().danger)
                    .child(self.error.clone())
            }))
            .children(
                (self.error.is_empty() && !self.message.is_empty()).then(|| {
                    div()
                        .px_3()
                        .py_2()
                        .text_xs()
                        .flex_shrink_0()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.message.clone())
                }),
            )
            .child(self.render_footer(busy, cx))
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
