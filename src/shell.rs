//! Application lifetime is independent of the main window. Native tray/menu
//! callbacks only enqueue commands; GPUI handles them on its foreground thread.
use crate::{
    store::{StartupPage, Store},
    view::Switcher,
    window_state::MainWindowState,
};
use gpui_kit::component::WindowExt;
use gpui_kit::*;

struct AppShell {
    owner: Entity<Switcher>,
    main_window: AnyWindowHandle,
    window_state: Entity<MainWindowState>,
    _window_state_errors: Subscription,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    tray: Option<tray_icon::TrayIcon>,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    tray_profiles: Vec<TrayProfile>,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    tray_themes: Vec<TrayTheme>,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    tray_audio: TrayAudio,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    _tray_observer: Option<Subscription>,
}
impl Global for AppShell {}

enum Command {
    Show,
    Settings,
    RestartChatGpt,
    CloseChatGpt,
    OpenConfigDirectory,
    ImportTheme,
    OpenThemeGallery,
    SwitchProfile(String),
    SwitchTheme(Option<String>),
    ToggleGlobalMute,
    Quit,
}

pub(crate) fn start(
    store: Store,
    launched_at_login: bool,
    startup_page: StartupPage,
    cx: &mut App,
) {
    let launch_hidden = cfg!(any(target_os = "windows", target_os = "macos"))
        && store
            .start_hidden_to_tray(launched_at_login)
            .unwrap_or(false);
    let window_state =
        cx.new(|cx| MainWindowState::new(store.root().join("backups/window-state.json"), cx));
    let options = main_options(cx, !launch_hidden, window_state.read(cx));
    let (main_window, owner) = open_window(options, cx, |window, cx| {
        cx.new(|cx| Switcher::new(store, startup_page, window, cx))
    })
    .expect(crate::tr!("shell.could_not_open_the_codex_switch_window"));
    attach_main_close(main_window, &owner, cx);
    attach_main_state(main_window, &window_state, cx);
    let error_owner = owner.downgrade();
    let window_state_errors = cx.subscribe(
        &window_state,
        move |_, event: &crate::window_state::SaveError, cx| {
            let _ = error_owner.update(cx, |owner, cx| {
                owner.report_shell_error(
                    crate::tr!("settings_window.window_size_save_failed"; error = event.0),
                    cx,
                )
            });
        },
    );
    cx.set_global(AppShell {
        owner,
        main_window,
        window_state,
        _window_state_errors: window_state_errors,
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        tray: None,
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        tray_profiles: Vec::new(),
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        tray_themes: Vec::new(),
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        tray_audio: TrayAudio::default(),
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        _tray_observer: None,
    });
    // On macOS NSStatusItem must be created after the app event loop starts.
    cx.defer(install_tray);
    cx.activate(!launch_hidden);
}

fn main_options(cx: &App, show: bool, state: &MainWindowState) -> WindowOptions {
    let display_id = crate::window_placement::current_display_id(cx);
    WindowOptions {
        show,
        focus: show,
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            display_id,
            state.size_for_display(display_id, cx),
            cx,
        ))),
        window_min_size: Some(crate::window_state::minimum_size()),
        display_id,
        ..crate::window_chrome::options(crate::app_title())
    }
}

// The handle may outlive the native window; callers validate it with update_window.
pub(crate) fn main_window_handle(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<AppShell>().map(|shell| shell.main_window)
}

fn attach_main_state(handle: AnyWindowHandle, state: &Entity<MainWindowState>, cx: &mut App) {
    let _ = cx.update_window(handle, |_, window, cx| {
        crate::appearance::watch(window, cx);
        state.update(cx, |state, cx| state.attach(window, cx));
    });
}

pub(crate) fn reset_main_window_size(
    cx: &mut App,
) -> Result<async_channel::Receiver<crate::window_state::SaveResult>> {
    let shell = cx.global::<AppShell>();
    let handle = shell.main_window;
    let state = shell.window_state.clone();
    cx.update_window(handle, |_, window, cx| {
        state.update(cx, |state, _| state.reset(window))
    })
}

fn attach_main_close(handle: AnyWindowHandle, owner: &Entity<Switcher>, cx: &mut App) {
    let owner = owner.downgrade();
    let _ = cx.update_window(handle, |_, window, cx| {
        window.on_window_should_close(cx, move |window, cx| {
            allow_main_close(owner.upgrade(), window, cx)
        });
    });
}

// Linux TitleBar controls are client-side callbacks. Windows and macOS use
// the platform close event above; both routes must honor the same policy.
pub(crate) fn request_main_close(window: &mut Window, cx: &mut App) {
    let owner = cx.try_global::<AppShell>().map(|shell| shell.owner.clone());
    if allow_main_close(owner, window, cx) {
        window.remove_window();
    }
}

fn allow_main_close(owner: Option<Entity<Switcher>>, window: &mut Window, cx: &mut App) -> bool {
    if crate::native_modal::active(cx).is_some() {
        cx.defer(|cx| {
            crate::native_modal::activate(cx);
        });
        return false;
    }
    if window.has_active_dialog(cx) {
        return false;
    }
    let Some(owner) = owner else {
        return true;
    };
    if owner.read(cx).operation_pending() {
        return false;
    }
    if owner.read(cx).exit_on_close() || !tray_available(cx) {
        owner.update(cx, |owner, cx| owner.request_exit(window, cx));
        false
    } else {
        true
    }
}

fn tray_available(cx: &App) -> bool {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        cx.try_global::<AppShell>()
            .is_some_and(|shell| shell.tray.is_some())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = cx;
        false
    }
}

pub(crate) fn show_main(cx: &mut App) -> Option<AnyWindowHandle> {
    let shell = cx.try_global::<AppShell>()?;
    let handle = shell.main_window;
    let owner = shell.owner.clone();
    let state = shell.window_state.clone();
    if cx
        .update_window(handle, |_, window, _| window.activate_window())
        .is_ok()
    {
        crate::native_modal::activate(cx);
        cx.activate(true);
        return Some(handle);
    }
    let view = owner.clone();
    let options = main_options(cx, true, state.read(cx));
    // Opening a window renders synchronously; never call under owner.update.
    match open_window(options, cx, move |window, cx| {
        let focus = view.read(cx).main_focus();
        focus.focus(window, cx);
        view
    }) {
        Ok((handle, _)) => {
            attach_main_close(handle, &owner, cx);
            attach_main_state(handle, &state, cx);
            cx.global_mut::<AppShell>().main_window = handle;
            cx.activate(true);
            Some(handle)
        }
        Err(error) => {
            eprintln!(
                "{}",
                crate::tr!("shell.could_not_show_the_main_window"; error = format!("{:#}", error))
            );
            None
        }
    }
}

fn dispatch(command: Command, cx: &mut App) {
    // Tray commands must not bypass the disabled main window or stack dialogs.
    // The config editor remains an independent, non-modal window.
    if crate::native_modal::activate(cx) {
        cx.activate(true);
        return;
    }
    if main_window_handle(cx).is_some_and(|handle| {
        cx.update_window(handle, |_, window, cx| window.has_active_dialog(cx))
            .unwrap_or(false)
    }) {
        show_main(cx);
        return;
    }
    let owner = cx.global::<AppShell>().owner.clone();
    if matches!(command, Command::ToggleGlobalMute) {
        owner.update(cx, |owner, cx| owner.toggle_global_mute(cx));
        return;
    }
    if matches!(
        command,
        Command::CloseChatGpt | Command::OpenConfigDirectory | Command::OpenThemeGallery
    ) {
        owner.update(cx, |owner, cx| match command {
            Command::CloseChatGpt => owner.close_chatgpt_from_tray(cx),
            Command::OpenConfigDirectory => owner.open_config_directory(cx),
            Command::OpenThemeGallery => owner.open_theme_gallery(cx),
            _ => unreachable!(),
        });
        return;
    }
    if matches!(command, Command::Settings) {
        owner.update(cx, |owner, cx| owner.show_settings(cx));
        return;
    }
    if let Command::SwitchTheme(id) = command {
        owner.update(cx, |owner, cx| owner.select_theme_from_tray(id, cx));
        return;
    }
    if matches!(command, Command::RestartChatGpt | Command::SwitchProfile(_)) {
        let origin = main_window_handle(cx).filter(|handle| {
            cx.update_window(*handle, |_, window, _| window.is_visible())
                .unwrap_or(false)
        });
        owner.update(cx, |owner, cx| match command {
            Command::RestartChatGpt => owner.request_desktop_action_at(
                crate::desktop::DesktopApp::ChatGpt,
                crate::desktop::AppAction::Restart,
                origin,
                cx,
            ),
            Command::SwitchProfile(name) => owner.confirm_switch_at(name, None, origin, cx),
            _ => unreachable!(),
        });
        return;
    }
    if matches!(command, Command::Quit)
        && !owner.read(cx).operation_pending()
        && !owner.read(cx).exit_needs_confirmation(cx)
    {
        owner.update(cx, |owner, cx| owner.shutdown_and_quit(cx));
        return;
    }
    let Some(handle) = show_main(cx) else {
        return;
    };
    let _ = cx.update_window(handle, |_, window, cx| {
        owner.update(cx, |owner, cx| match command {
            Command::Show => {}
            Command::Settings => owner.show_settings(cx),
            Command::ImportTheme => owner.import_theme(window, cx),
            Command::RestartChatGpt
            | Command::SwitchProfile(_)
            | Command::SwitchTheme(_)
            | Command::ToggleGlobalMute => {
                unreachable!()
            }
            Command::CloseChatGpt | Command::OpenConfigDirectory | Command::OpenThemeGallery => {
                unreachable!()
            }
            Command::Quit => owner.request_exit(window, cx),
        });
    });
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
const SWITCH_PROFILE_PREFIX: &str = "switch-profile:";

#[cfg(any(target_os = "windows", target_os = "macos"))]
const SWITCH_THEME_PREFIX: &str = "switch-theme:";

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(PartialEq, Eq)]
struct TrayTheme {
    id: Option<String>,
    name: String,
    current: bool,
    enabled: bool,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn tray_themes(cx: &App) -> Vec<TrayTheme> {
    let owner = cx.global::<AppShell>().owner.read(cx);
    let snapshot = owner.theme_snapshot();
    let enabled = !owner.operation_pending();
    let mut themes = vec![TrayTheme {
        id: None,
        name: crate::tr!("shell.theme_off").into(),
        current: snapshot.selected.is_none(),
        enabled: enabled && snapshot.selected.is_some(),
    }];
    themes.extend(snapshot.themes.iter().map(|theme| {
        let current = snapshot.selected.as_ref() == Some(&theme.id);
        TrayTheme {
            id: Some(theme.id.clone()),
            name: theme.name.clone(),
            current,
            enabled: enabled && !current,
        }
    }));
    themes
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(PartialEq, Eq)]
struct TrayProfile {
    key: String,
    name: String,
    current: bool,
    enabled: bool,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn tray_profiles(cx: &App) -> Vec<TrayProfile> {
    let owner = cx.global::<AppShell>().owner.read(cx);
    let mut profiles: Vec<_> = owner
        .profiles()
        .iter()
        .map(|profile| TrayProfile {
            key: profile.key.clone(),
            name: profile.name.clone(),
            current: profile.is_current,
            enabled: owner.can_switch_profile(&profile.key),
        })
        .collect();
    profiles.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.key.cmp(&b.key))
    });
    profiles
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct TrayAudio {
    muted: bool,
    enabled: bool,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn tray_audio(cx: &App) -> TrayAudio {
    let owner = cx.global::<AppShell>().owner.read(cx);
    TrayAudio {
        muted: owner.theme_snapshot().global_muted,
        enabled: owner.can_toggle_global_mute(),
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn tray_menu(
    profiles: &[TrayProfile],
    themes: &[TrayTheme],
    audio: TrayAudio,
) -> anyhow::Result<tray_icon::menu::Menu> {
    use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

    let menu = Menu::new();
    let show = MenuItem::with_id("show", crate::tr!("shell.show_main_window"), true, None);
    let switch = Submenu::with_id("switch-profile", crate::tr!("shell.switch_profile"), true);
    if profiles.is_empty() {
        switch.append(&MenuItem::new(crate::tr!("shell.no_profiles"), false, None))?;
    } else {
        for profile in profiles {
            let name = if cfg!(target_os = "windows") {
                profile.name.replace('&', "&&")
            } else {
                profile.name.clone()
            };
            switch.append(&CheckMenuItem::with_id(
                format!("{SWITCH_PROFILE_PREFIX}{}", profile.key),
                name,
                profile.enabled,
                profile.current,
                None,
            ))?;
        }
    }
    let theme_menu = Submenu::with_id("switch-theme", crate::tr!("shell.switch_theme"), true);
    for theme in themes {
        let id = theme
            .id
            .as_ref()
            .map(|id| format!("{SWITCH_THEME_PREFIX}{id}"))
            .unwrap_or_else(|| "theme-off".into());
        let name = if cfg!(target_os = "windows") {
            theme.name.replace('&', "&&")
        } else {
            theme.name.clone()
        };
        theme_menu.append(&CheckMenuItem::with_id(
            id,
            name,
            theme.enabled,
            theme.current,
            None,
        ))?;
    }
    if themes.iter().all(|theme| theme.id.is_none()) {
        theme_menu.append(&PredefinedMenuItem::separator())?;
        theme_menu.append(&MenuItem::new(crate::tr!("shell.no_themes"), false, None))?;
    }
    menu.append_items(&[
        &show,
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id(
            "restart-chatgpt",
            crate::tr!("shell.restart_chatgpt"),
            true,
            None,
        ),
        // Keep this available without querying processes when the menu opens.
        &MenuItem::with_id(
            "close-chatgpt",
            crate::tr!("shell.close_chatgpt"),
            true,
            None,
        ),
        &PredefinedMenuItem::separator(),
        &switch,
        &MenuItem::with_id(
            "open-config-directory",
            crate::tr!("shell.open_config_directory"),
            true,
            None,
        ),
        &PredefinedMenuItem::separator(),
        &theme_menu,
        &CheckMenuItem::with_id(
            "global-mute",
            crate::themes::global_mute_label(audio.muted),
            audio.enabled,
            audio.muted,
            None,
        ),
        &MenuItem::with_id("import-theme", crate::tr!("shell.import_theme"), true, None),
        &MenuItem::with_id(
            "open-theme-gallery",
            crate::tr!("shell.open_theme_gallery"),
            true,
            None,
        ),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("settings", crate::tr!("shell.settings"), true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("quit", crate::tr!("shell.quit_codex_switch"), true, None),
    ])?;
    Ok(menu)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn refresh_tray_menu(cx: &mut App) {
    let profiles = tray_profiles(cx);
    let themes = tray_themes(cx);
    let audio = tray_audio(cx);
    let shell = cx.global_mut::<AppShell>();
    if shell.tray_profiles == profiles && shell.tray_themes == themes && shell.tray_audio == audio {
        return;
    }
    if let Some(tray) = &shell.tray {
        match tray_menu(&profiles, &themes, audio) {
            Ok(menu) => {
                tray.set_menu(Some(Box::new(menu)));
                shell.tray_profiles = profiles;
                shell.tray_themes = themes;
                shell.tray_audio = audio;
            }
            Err(error) => eprintln!(
                "{}",
                crate::tr!("shell.could_not_update_the_tray_menu"; error = format!("{:#}", error))
            ),
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn install_tray(cx: &mut App) {
    use tray_icon::{
        MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent, menu::MenuEvent,
    };
    let profiles = tray_profiles(cx);
    let themes = tray_themes(cx);
    let audio = tray_audio(cx);
    let build = || -> anyhow::Result<_> {
        let menu = tray_menu(&profiles, &themes, audio)?;
        let image = image::load_from_memory(include_bytes!("../assets/icon.png"))?
            .resize(32, 32, image::imageops::FilterType::Lanczos3)
            .into_rgba8();
        let icon = tray_icon::Icon::from_rgba(image.into_raw(), 32, 32)?;
        Ok(TrayIconBuilder::new()
            .with_id("codex-switch")
            .with_tooltip(crate::app_title())
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true)
            .build()?)
    };
    match build() {
        Ok(tray) => {
            cx.global_mut::<AppShell>().tray = Some(tray);
            cx.global_mut::<AppShell>().tray_profiles = profiles;
            cx.global_mut::<AppShell>().tray_themes = themes;
            cx.global_mut::<AppShell>().tray_audio = audio;
            let owner = cx.global::<AppShell>().owner.clone();
            let observer = cx.observe(&owner, |_, cx| refresh_tray_menu(cx));
            cx.global_mut::<AppShell>()._tray_observer = Some(observer);
            let (sender, receiver) = async_channel::unbounded();
            let click_sender = sender.clone();
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                if matches!(event, TrayIconEvent::Click {
                    ref id,
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } if id.0 == "codex-switch")
                {
                    // Dispatch once on release, outside the native callback and
                    // any view lease, using the same path as “显示主窗口”.
                    let _ = click_sender.try_send(Command::Show);
                }
            }));
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                let command = match event.id.0.as_str() {
                    "show" => Command::Show,
                    "settings" => Command::Settings,
                    "global-mute" => Command::ToggleGlobalMute,
                    "restart-chatgpt" => Command::RestartChatGpt,
                    "close-chatgpt" => Command::CloseChatGpt,
                    "open-config-directory" => Command::OpenConfigDirectory,
                    "import-theme" => Command::ImportTheme,
                    "open-theme-gallery" => Command::OpenThemeGallery,
                    "quit" => Command::Quit,
                    "theme-off" => Command::SwitchTheme(None),
                    id if id.starts_with(SWITCH_THEME_PREFIX) => {
                        Command::SwitchTheme(Some(id[SWITCH_THEME_PREFIX.len()..].to_owned()))
                    }
                    id if id.starts_with(SWITCH_PROFILE_PREFIX) => {
                        Command::SwitchProfile(id[SWITCH_PROFILE_PREFIX.len()..].to_owned())
                    }
                    _ => return,
                };
                let _ = sender.try_send(command);
            }));
            cx.spawn(async move |cx| {
                while let Ok(command) = receiver.recv().await {
                    cx.update(|cx| dispatch(command, cx));
                }
            })
            .detach();
        }
        Err(error) => {
            let owner = cx.global::<AppShell>().owner.clone();
            owner.update(cx, |owner, cx| {
                owner.report_shell_error(
                    crate::tr!("shell.the_tray_could_not_be_initialized_closing_the_main"; error = format!("{:#}", error)),
                    cx,
                )
            });
            let handle = cx.global::<AppShell>().main_window;
            let visible = cx
                .update_window(handle, |_, window, _| window.is_visible())
                .unwrap_or(false);
            if !visible {
                show_main(cx);
            }
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn install_tray(_: &mut App) {}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::{TrayAudio, tray_menu};
    use tray_icon::menu::MenuItemKind;

    #[test]
    fn tray_global_mute_reflects_shared_state_and_availability() {
        for (muted, enabled) in [(false, true), (true, true), (true, false)] {
            let menu = tray_menu(&[], &[], TrayAudio { muted, enabled }).unwrap();
            let items = menu.items();
            let item = items
                .iter()
                .find(|item| item.id().0 == "global-mute")
                .unwrap();
            let MenuItemKind::Check(item) = item else {
                panic!("Global mute must expose its checked state");
            };
            assert_eq!(item.is_checked(), muted);
            assert_eq!(item.is_enabled(), enabled);
            assert_eq!(
                item.text(),
                if muted {
                    crate::tr!("media.global_muted_label_on")
                } else {
                    crate::tr!("media.global_muted_label_off")
                }
            );
        }
    }

    #[test]
    fn tray_commands_follow_the_requested_order_without_app_status() {
        let menu = tray_menu(&[], &[], TrayAudio::default()).unwrap();
        let items = menu.items();
        let order: Vec<_> = items
            .iter()
            .map(|item| match item {
                MenuItemKind::Predefined(_) => "separator",
                _ => item.id().0.as_str(),
            })
            .collect();
        assert_eq!(
            order,
            [
                "show",
                "separator",
                "restart-chatgpt",
                "close-chatgpt",
                "separator",
                "switch-profile",
                "open-config-directory",
                "separator",
                "switch-theme",
                "global-mute",
                "import-theme",
                "open-theme-gallery",
                "separator",
                "settings",
                "separator",
                "quit",
            ]
        );
        let close = items
            .iter()
            .find(|item| item.id().0 == "close-chatgpt")
            .unwrap();
        let MenuItemKind::MenuItem(close) = close else {
            panic!("Close ChatGPT must be an ordinary menu command");
        };
        assert!(
            close.is_enabled(),
            "process detection belongs to the click handler"
        );
    }
}
