//! Application lifetime is independent of the main window. Native tray/menu
//! callbacks only enqueue commands; GPUI handles them on its foreground thread.
use crate::{
    app::window::window_state::MainWindowState,
    app::workspace::Workspace,
    media_library::{MediaMode, MediaSnapshot},
    persistence::settings::StartupPreferences,
    targets::codex::profile_store::Store,
    targets::codex::view::Switcher,
};
use gpui_kit::component::WindowExt;
use gpui_kit::*;
use std::path::PathBuf;

struct AppShell {
    workspace: Entity<Workspace>,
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
    tray_media: [Vec<TrayTheme>; 3],
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    tray_antigravity: TrayAntigravity,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    tray_antigravity_themes: Vec<TrayTheme>,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    tray_antigravity_media: [Vec<TrayTheme>; 3],
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    tray_audio: TrayAudio,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    _tray_observers: Vec<Subscription>,
}
impl Global for AppShell {}

enum Command {
    Show,
    Settings,
    RestartChatGpt,
    CloseChatGpt,
    OpenConfigDirectory,
    SwitchProfile(String),
    SwitchAgProfile(String),
    OpenAgDirectory,
    SwitchTheme(Option<String>),
    SwitchMedia(MediaMode, PathBuf),
    RestartAntigravity,
    CloseAntigravity,
    ToggleAntigravityLocalization,
    SwitchAntigravityTheme(Option<String>),
    SwitchAntigravityMedia(MediaMode, PathBuf),
    ToggleGlobalMute,
    Quit,
}

pub(crate) fn start(
    store: Store,
    launched_at_login: bool,
    startup: StartupPreferences,
    cx: &mut App,
) {
    let launch_hidden = cfg!(any(target_os = "windows", target_os = "macos"))
        && store
            .start_hidden_to_tray(launched_at_login)
            .unwrap_or(false);
    let window_state = cx.new(|cx| MainWindowState::new(store.state_file("window-state.json"), cx));
    let options = main_options(cx, !launch_hidden, window_state.read(cx));
    let (main_window, workspace) = open_window(options, cx, |window, cx| {
        let codex = cx.new(|cx| Switcher::new(store, startup.codex_default_tab, window, cx));
        cx.new(|cx| Workspace::new(codex, startup, cx))
    })
    .expect(crate::tr!("shell.could_not_open_the_codex_switch_window"));
    attach_main_close(main_window, &workspace, cx);
    attach_main_state(main_window, &window_state, cx);
    let error_workspace = workspace.downgrade();
    let window_state_errors = cx.subscribe(
        &window_state,
        move |_, event: &crate::app::window::window_state::SaveError, cx| {
            if let Some(workspace) = error_workspace.upgrade() {
                Workspace::report_shell_error(
                    &workspace,
                    crate::tr!("settings_window.window_size_save_failed"; error = event.0),
                    cx,
                );
            }
        },
    );
    cx.set_global(AppShell {
        workspace,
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
        tray_media: Default::default(),
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        tray_antigravity: TrayAntigravity::default(),
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        tray_antigravity_themes: Vec::new(),
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        tray_antigravity_media: Default::default(),
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        tray_audio: TrayAudio::default(),
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        _tray_observers: Vec::new(),
    });
    // On macOS NSStatusItem must be created after the app event loop starts.
    cx.defer(install_tray);
    cx.activate(!launch_hidden);
}

fn main_options(cx: &App, show: bool, state: &MainWindowState) -> WindowOptions {
    let display_id = crate::app::window::window_placement::current_display_id(cx);
    WindowOptions {
        show,
        focus: show,
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            display_id,
            state.size_for_display(display_id, cx),
            cx,
        ))),
        window_min_size: Some(crate::app::window::window_state::minimum_size()),
        display_id,
        ..crate::app::window::window_chrome::options(crate::app_title())
    }
}

// The handle may outlive the native window; callers validate it with update_window.
pub(crate) fn main_window_handle(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<AppShell>().map(|shell| shell.main_window)
}

pub(crate) fn operation_pending(cx: &App) -> bool {
    cx.try_global::<AppShell>()
        .is_some_and(|shell| shell.workspace.read(cx).any_operation_pending(cx))
}

fn attach_main_state(handle: AnyWindowHandle, state: &Entity<MainWindowState>, cx: &mut App) {
    let _ = cx.update_window(handle, |_, window, cx| {
        crate::app::appearance::watch(window, cx);
        state.update(cx, |state, cx| state.attach(window, cx));
    });
}

pub(crate) fn reset_main_window_size(
    cx: &mut App,
) -> Result<async_channel::Receiver<crate::app::window::window_state::SaveResult>> {
    let shell = cx.global::<AppShell>();
    let handle = shell.main_window;
    let state = shell.window_state.clone();
    cx.update_window(handle, |_, window, cx| {
        state.update(cx, |state, _| state.reset(window))
    })
}

fn attach_main_close(handle: AnyWindowHandle, workspace: &Entity<Workspace>, cx: &mut App) {
    let workspace = workspace.downgrade();
    let _ = cx.update_window(handle, |_, window, cx| {
        window.on_window_should_close(cx, move |window, cx| {
            allow_main_close(workspace.upgrade(), window, cx)
        });
    });
}

// Linux TitleBar controls are client-side callbacks. Windows and macOS use
// the platform close event above; both routes must honor the same policy.
pub(crate) fn request_main_close(window: &mut Window, cx: &mut App) {
    let workspace = cx
        .try_global::<AppShell>()
        .map(|shell| shell.workspace.clone());
    if allow_main_close(workspace, window, cx) {
        window.remove_window();
    }
}

fn allow_main_close(
    workspace: Option<Entity<Workspace>>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if crate::platform::native_modal::active(cx).is_some() {
        cx.defer(|cx| {
            crate::platform::native_modal::activate(cx);
        });
        return false;
    }
    if window.has_active_dialog(cx) {
        return false;
    }
    let Some(workspace) = workspace else {
        return true;
    };
    if workspace.read(cx).any_operation_pending(cx) {
        return false;
    }
    if workspace.read(cx).exit_on_close(cx) || !tray_available(cx) {
        Workspace::request_exit(&workspace, window, cx);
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
    let state = shell.window_state.clone();
    let workspace = shell.workspace.clone();
    if cx
        .update_window(handle, |_, window, _| window.activate_window())
        .is_ok()
    {
        crate::platform::native_modal::activate(cx);
        cx.activate(true);
        return Some(handle);
    }
    let options = main_options(cx, true, state.read(cx));
    let view = workspace.clone();
    // Opening a window renders synchronously; never call under an active entity update.
    match open_window(options, cx, move |window, cx| {
        let focus = view.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        view
    }) {
        Ok((handle, _)) => {
            attach_main_close(handle, &workspace, cx);
            attach_main_state(handle, &state, cx);
            cx.global_mut::<AppShell>().main_window = handle;
            cx.activate(true);
            Some(handle)
        }
        Err(error) => {
            crate::log_error!(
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
    if crate::platform::native_modal::activate(cx) {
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
    let workspace = cx.global::<AppShell>().workspace.clone();
    if matches!(command, Command::ToggleGlobalMute) {
        Workspace::toggle_global_mute(&workspace, cx);
        return;
    }
    if matches!(command, Command::Settings) {
        Workspace::show_settings(&workspace, cx);
        return;
    }
    let codex = workspace.read(cx).codex().clone();
    if matches!(
        command,
        Command::CloseChatGpt | Command::OpenConfigDirectory
    ) {
        codex.update(cx, |codex, cx| match command {
            Command::CloseChatGpt => codex.close_chatgpt_from_tray(cx),
            Command::OpenConfigDirectory => codex.open_config_directory(cx),
            _ => unreachable!(),
        });
        return;
    }
    if let Command::SwitchTheme(id) = command {
        if !workspace.read(cx).any_operation_pending(cx) {
            codex.update(cx, |codex, cx| codex.select_theme_from_tray(id, cx));
        }
        return;
    }
    if let Command::SwitchMedia(mode, path) = command {
        if !workspace.read(cx).any_operation_pending(cx) {
            codex.update(cx, |codex, cx| {
                codex.switch_media_from_tray(mode, &path, cx)
            });
        }
        return;
    }
    if matches!(
        command,
        Command::SwitchAgProfile(_) | Command::OpenAgDirectory
    ) {
        if workspace.read(cx).any_operation_pending(cx) {
            return;
        }
        let profiles = workspace.read(cx).antigravity().read(cx).profiles.clone();
        let origin = main_window_handle(cx).filter(|handle| {
            cx.update_window(*handle, |_, window, _| window.is_visible())
                .unwrap_or(false)
        });
        profiles.update(cx, |panel, cx| match command {
            Command::SwitchAgProfile(name) => panel.confirm_switch_at(name, None, origin, cx),
            _ => panel.open_config_directory(cx),
        });
        return;
    }
    if matches!(command, Command::RestartChatGpt | Command::SwitchProfile(_)) {
        if workspace.read(cx).any_operation_pending(cx) {
            return;
        }
        let origin = main_window_handle(cx).filter(|handle| {
            cx.update_window(*handle, |_, window, _| window.is_visible())
                .unwrap_or(false)
        });
        codex.update(cx, |codex, cx| match command {
            Command::RestartChatGpt => codex.request_desktop_action_at(
                crate::targets::codex::desktop::DesktopApp::ChatGpt,
                crate::targets::codex::desktop::AppAction::Restart,
                origin,
                cx,
            ),
            Command::SwitchProfile(name) => codex.confirm_switch_at(name, None, origin, cx),
            _ => unreachable!(),
        });
        return;
    }
    if matches!(command, Command::ToggleAntigravityLocalization) {
        if !workspace.read(cx).any_operation_pending(cx) {
            let antigravity = workspace.read(cx).antigravity().clone();
            antigravity.update(cx, |panel, cx| panel.toggle_localization_from_tray(cx));
        }
        return;
    }
    if let Command::SwitchAntigravityTheme(id) = command {
        if !workspace.read(cx).any_operation_pending(cx) {
            let antigravity = workspace.read(cx).antigravity().clone();
            antigravity.update(cx, |panel, cx| panel.select_theme_from_tray(id, cx));
        }
        return;
    }
    if let Command::SwitchAntigravityMedia(mode, path) = command {
        if !workspace.read(cx).any_operation_pending(cx) {
            let antigravity = workspace.read(cx).antigravity().clone();
            antigravity.update(cx, |panel, cx| {
                panel.switch_media_from_tray(mode, &path, cx)
            });
        }
        return;
    }
    if matches!(
        command,
        Command::RestartAntigravity | Command::CloseAntigravity
    ) {
        if workspace.read(cx).any_operation_pending(cx) {
            return;
        }
        let origin = main_window_handle(cx).filter(|handle| {
            cx.update_window(*handle, |_, window, _| window.is_visible())
                .unwrap_or(false)
        });
        let antigravity = workspace.read(cx).antigravity().clone();
        antigravity.update(cx, |panel, cx| match command {
            Command::RestartAntigravity => panel.restart_from_tray(origin, cx),
            Command::CloseAntigravity => panel.close_from_tray(origin, cx),
            _ => unreachable!(),
        });
        return;
    }
    if matches!(command, Command::Quit)
        && !workspace.read(cx).any_operation_pending(cx)
        && !workspace.read(cx).exit_needs_confirmation(cx)
    {
        Workspace::shutdown_and_quit(&workspace, cx);
        return;
    }
    let Some(handle) = show_main(cx) else {
        return;
    };
    let _ = cx.update_window(handle, |_, window, cx| match command {
        Command::Show => {}
        Command::Quit => Workspace::request_exit(&workspace, window, cx),
        Command::Settings
        | Command::RestartChatGpt
        | Command::SwitchProfile(_)
        | Command::SwitchAgProfile(_)
        | Command::OpenAgDirectory
        | Command::SwitchTheme(_)
        | Command::SwitchMedia(..)
        | Command::RestartAntigravity
        | Command::CloseAntigravity
        | Command::ToggleAntigravityLocalization
        | Command::SwitchAntigravityTheme(_)
        | Command::SwitchAntigravityMedia(..)
        | Command::ToggleGlobalMute
        | Command::CloseChatGpt
        | Command::OpenConfigDirectory => {
            unreachable!()
        }
    });
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
const SWITCH_PROFILE_PREFIX: &str = "switch-profile:";

#[cfg(any(target_os = "windows", target_os = "macos"))]
const SWITCH_THEME_PREFIX: &str = "switch-theme:";

#[cfg(any(target_os = "windows", target_os = "macos"))]
const ANTIGRAVITY_SWITCH_THEME_PREFIX: &str = "antigravity-switch-theme:";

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
    let workspace = cx.global::<AppShell>().workspace.read(cx);
    let codex = workspace.codex().read(cx);
    let snapshot = codex.theme_snapshot();
    let enabled = !workspace.any_operation_pending(cx);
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
const TRAY_MEDIA_MODES: [MediaMode; 3] = [
    MediaMode::Images,
    MediaMode::Videos,
    MediaMode::WallpaperEngine,
];

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn media_menu_prefix(mode: MediaMode) -> &'static str {
    match mode {
        MediaMode::Images => "switch-image:",
        MediaMode::Videos => "switch-video:",
        MediaMode::WallpaperEngine => "switch-wallpaper-engine:",
        MediaMode::Themes | MediaMode::All => unreachable!(),
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn antigravity_media_menu_prefix(mode: MediaMode) -> &'static str {
    match mode {
        MediaMode::Images => "antigravity-switch-image:",
        MediaMode::Videos => "antigravity-switch-video:",
        MediaMode::WallpaperEngine => "antigravity-switch-wallpaper-engine:",
        MediaMode::Themes | MediaMode::All => unreachable!(),
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn media_command(id: &str) -> Option<Command> {
    TRAY_MEDIA_MODES
        .into_iter()
        .find_map(|mode| {
            id.strip_prefix(media_menu_prefix(mode))
                .filter(|path| !path.is_empty())
                .map(|path| Command::SwitchMedia(mode, PathBuf::from(path)))
        })
        .or_else(|| {
            TRAY_MEDIA_MODES.into_iter().find_map(|mode| {
                id.strip_prefix(antigravity_media_menu_prefix(mode))
                    .filter(|path| !path.is_empty())
                    .map(|path| Command::SwitchAntigravityMedia(mode, PathBuf::from(path)))
            })
        })
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn media_choices(
    snapshot: &MediaSnapshot,
    active: &crate::targets::codex::themes::ThemeSnapshot,
    enabled: bool,
    message: Option<&str>,
) -> [Vec<TrayTheme>; 3] {
    TRAY_MEDIA_MODES.map(|mode| {
        let mut choices: Vec<_> = snapshot
            .entries(mode)
            .iter()
            .map(|entry| {
                let current =
                    crate::targets::codex::themes::mode_for_selection(active.selected.as_deref())
                        == mode
                        && active.media_path() == Some(entry.path.as_path());
                TrayTheme {
                    id: Some(entry.id()),
                    name: entry.name.clone(),
                    current,
                    enabled: enabled && !current && entry.can_apply(mode),
                }
            })
            .collect();
        if choices.is_empty() {
            choices.push(TrayTheme {
                id: None,
                name: message.unwrap_or(crate::tr!("media.empty")).into(),
                current: false,
                enabled: false,
            });
        }
        choices
    })
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn tray_media(cx: &App) -> [Vec<TrayTheme>; 3] {
    let workspace = cx.global::<AppShell>().workspace.read(cx);
    let codex = workspace.codex().read(cx);
    media_choices(
        codex.media_snapshot(),
        codex.theme_snapshot(),
        codex.can_switch_media() && !workspace.any_operation_pending(cx),
        codex.media_library_message(),
    )
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn media_menu(
    mode: MediaMode,
    prefix: &str,
    choices: &[TrayTheme],
) -> anyhow::Result<tray_icon::menu::Submenu> {
    use tray_icon::menu::{CheckMenuItem, MenuItem, Submenu};
    let label = match mode {
        MediaMode::Images => crate::tr!("shell.switch_image"),
        MediaMode::Videos => crate::tr!("shell.switch_video"),
        MediaMode::WallpaperEngine => crate::tr!("shell.switch_wallpaper_engine"),
        MediaMode::Themes | MediaMode::All => unreachable!(),
    };
    let menu = Submenu::with_id(prefix.trim_end_matches(':'), label, true);
    for choice in choices {
        let Some(path) = &choice.id else {
            menu.append(&MenuItem::new(&choice.name, false, None))?;
            continue;
        };
        let name = if cfg!(target_os = "windows") {
            choice.name.replace('&', "&&")
        } else {
            choice.name.clone()
        };
        menu.append(&CheckMenuItem::with_id(
            format!("{prefix}{path}"),
            name,
            choice.enabled,
            choice.current,
            None,
        ))?;
    }
    Ok(menu)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn theme_submenu(
    submenu_id: &str,
    off_id: &str,
    prefix: &str,
    themes: &[TrayTheme],
) -> anyhow::Result<tray_icon::menu::Submenu> {
    use tray_icon::menu::{CheckMenuItem, MenuItem, PredefinedMenuItem, Submenu};
    let theme_menu = Submenu::with_id(submenu_id, crate::tr!("shell.switch_theme"), true);
    for theme in themes {
        let id = theme
            .id
            .as_ref()
            .map(|id| format!("{prefix}{id}"))
            .unwrap_or_else(|| off_id.into());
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
    Ok(theme_menu)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(PartialEq, Eq)]
struct TrayProfile {
    antigravity: bool,
    key: String,
    name: String,
    current: bool,
    enabled: bool,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn tray_profiles(cx: &App) -> Vec<TrayProfile> {
    let workspace = cx.global::<AppShell>().workspace.read(cx);
    let codex = workspace.codex().read(cx);
    let busy = workspace.any_operation_pending(cx);
    let ag = workspace.antigravity().read(cx).profiles.read(cx);
    let mut profiles: Vec<_> = [(false, codex), (true, ag)]
        .into_iter()
        .flat_map(|(antigravity, panel)| {
            panel.profiles().iter().map(move |profile| TrayProfile {
                antigravity,
                key: profile.key.clone(),
                name: profile.name.clone(),
                current: profile.is_current,
                enabled: !busy && panel.can_switch_profile(&profile.key),
            })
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
struct TrayAntigravity {
    localization_enabled: bool,
    enabled: bool,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn tray_antigravity(cx: &App) -> TrayAntigravity {
    let workspace = cx.global::<AppShell>().workspace.read(cx);
    let antigravity = workspace.antigravity().read(cx);
    let (localization_enabled, _, ready) = antigravity.tray_state(cx);
    TrayAntigravity {
        localization_enabled,
        enabled: ready && !workspace.any_operation_pending(cx),
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn antigravity_theme_choices(
    entries: &[crate::media_library::theme_catalog::ThemeEntry],
    active: Option<&crate::targets::antigravity::themes::AntigravityThemeSource>,
    detected_external: bool,
    enabled: bool,
) -> Vec<TrayTheme> {
    use crate::targets::antigravity::themes::AntigravityThemeSource;
    let has_active = active.is_some() || detected_external;
    let mut themes = vec![TrayTheme {
        id: None,
        name: crate::tr!("shell.theme_off").into(),
        current: !has_active,
        enabled: enabled && has_active,
    }];
    themes.extend(entries.iter().map(|theme| {
        let current = matches!(
            active,
            Some(AntigravityThemeSource::ThemePackage { dir, .. })
                if dir.to_string_lossy() == theme.id
        );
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
fn tray_antigravity_themes(cx: &App) -> Vec<TrayTheme> {
    let workspace = cx.global::<AppShell>().workspace.read(cx);
    let codex = workspace.codex().read(cx);
    let antigravity = workspace.antigravity().read(cx);
    let (_, detected_external, _) = antigravity.tray_state(cx);
    let enabled = !workspace.any_operation_pending(cx);
    antigravity_theme_choices(
        &codex.theme_snapshot().themes,
        antigravity.active_theme_source(),
        detected_external,
        enabled,
    )
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn antigravity_media_choices(
    snapshot: &MediaSnapshot,
    active: Option<&crate::targets::antigravity::themes::AntigravityThemeSource>,
    can_apply: impl Fn(&crate::media_library::MediaEntry, MediaMode) -> bool,
    enabled: bool,
    message: Option<&str>,
) -> [Vec<TrayTheme>; 3] {
    use crate::targets::antigravity::themes::AntigravityThemeSource;
    TRAY_MEDIA_MODES.map(|mode| {
        let mut choices: Vec<_> = snapshot
            .entries(mode)
            .iter()
            .map(|entry| {
                let current = match (mode, active) {
                    (MediaMode::Images, Some(AntigravityThemeSource::Image { path, .. }))
                    | (MediaMode::Videos, Some(AntigravityThemeSource::Video { path, .. })) => {
                        path == &entry.path
                    }
                    (
                        MediaMode::WallpaperEngine,
                        Some(
                            AntigravityThemeSource::WallpaperEngineVideo { project_dir, .. }
                            | AntigravityThemeSource::WallpaperEngineLive { project_dir, .. },
                        ),
                    ) => project_dir == &entry.path,
                    _ => false,
                };
                TrayTheme {
                    id: Some(entry.id()),
                    name: entry.name.clone(),
                    current,
                    enabled: enabled && !current && can_apply(entry, mode),
                }
            })
            .collect();
        if choices.is_empty() {
            choices.push(TrayTheme {
                id: None,
                name: message.unwrap_or(crate::tr!("media.empty")).into(),
                current: false,
                enabled: false,
            });
        }
        choices
    })
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn tray_antigravity_media(cx: &App) -> [Vec<TrayTheme>; 3] {
    let workspace = cx.global::<AppShell>().workspace.read(cx);
    let codex = workspace.codex().read(cx);
    let antigravity = workspace.antigravity().read(cx);
    antigravity_media_choices(
        codex.media_snapshot(),
        antigravity.active_theme_source(),
        |entry, mode| antigravity.can_apply_media_entry(entry, mode),
        !workspace.any_operation_pending(cx),
        codex.media_library_message(),
    )
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct TrayAudio {
    muted: bool,
    enabled: bool,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn tray_audio(cx: &App) -> TrayAudio {
    let workspace = cx.global::<AppShell>().workspace.read(cx);
    TrayAudio {
        muted: workspace.global_muted(cx),
        enabled: workspace.can_toggle_global_mute(cx),
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn tray_menu(
    profiles: &[TrayProfile],
    themes: &[TrayTheme],
    media: &[Vec<TrayTheme>; 3],
    antigravity: TrayAntigravity,
    antigravity_themes: &[TrayTheme],
    antigravity_media: &[Vec<TrayTheme>; 3],
    audio: TrayAudio,
) -> anyhow::Result<tray_icon::menu::Menu> {
    use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

    let menu = Menu::new();
    let show = MenuItem::with_id("show", crate::tr!("shell.show_main_window"), true, None);
    let make_switch = |id: &'static str, prefix: &str, ag: bool| -> anyhow::Result<Submenu> {
        let switch = Submenu::with_id(id, crate::tr!("shell.switch_profile"), true);
        let mut profiles = profiles.iter().filter(|p| p.antigravity == ag).peekable();
        if profiles.peek().is_none() {
            switch.append(&MenuItem::new(crate::tr!("shell.no_profiles"), false, None))?;
        } else {
            for profile in profiles {
                let name = if cfg!(target_os = "windows") {
                    profile.name.replace('&', "&&")
                } else {
                    profile.name.clone()
                };
                switch.append(&CheckMenuItem::with_id(
                    format!("{prefix}{}", profile.key),
                    name,
                    profile.enabled,
                    profile.current,
                    None,
                ))?;
            }
        }
        Ok(switch)
    };
    let switch = make_switch("switch-profile", SWITCH_PROFILE_PREFIX, false)?;
    let ag_switch = make_switch("antigravity-switch-profile", "ag-profile:", true)?;
    let theme_menu = theme_submenu("switch-theme", "theme-off", SWITCH_THEME_PREFIX, themes)?;
    let images = media_menu(
        MediaMode::Images,
        media_menu_prefix(MediaMode::Images),
        &media[0],
    )?;
    let videos = media_menu(
        MediaMode::Videos,
        media_menu_prefix(MediaMode::Videos),
        &media[1],
    )?;
    let wallpapers = media_menu(
        MediaMode::WallpaperEngine,
        media_menu_prefix(MediaMode::WallpaperEngine),
        &media[2],
    )?;
    let codex_menu = Submenu::with_id("codex-menu", "Codex", true);
    codex_menu.append_items(&[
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
        &images,
        &videos,
        &wallpapers,
    ])?;
    let ag_theme_menu = theme_submenu(
        "antigravity-switch-theme",
        "antigravity-theme-off",
        ANTIGRAVITY_SWITCH_THEME_PREFIX,
        antigravity_themes,
    )?;
    let ag_images = media_menu(
        MediaMode::Images,
        antigravity_media_menu_prefix(MediaMode::Images),
        &antigravity_media[0],
    )?;
    let ag_videos = media_menu(
        MediaMode::Videos,
        antigravity_media_menu_prefix(MediaMode::Videos),
        &antigravity_media[1],
    )?;
    let ag_wallpapers = media_menu(
        MediaMode::WallpaperEngine,
        antigravity_media_menu_prefix(MediaMode::WallpaperEngine),
        &antigravity_media[2],
    )?;
    let antigravity_menu = Submenu::with_id("antigravity-menu", "Antigravity", true);
    antigravity_menu.append_items(&[
        &MenuItem::with_id(
            "antigravity-restart",
            crate::tr!("shell.restart_antigravity"),
            true,
            None,
        ),
        // Keep this available without querying processes when the menu opens.
        &MenuItem::with_id(
            "antigravity-close",
            crate::tr!("shell.close_antigravity"),
            true,
            None,
        ),
        &PredefinedMenuItem::separator(),
        &ag_switch,
        &MenuItem::with_id(
            "ag-directory",
            crate::tr!("view.open_the_directory_containing_config_toml"),
            true,
            None,
        ),
        &PredefinedMenuItem::separator(),
        &CheckMenuItem::with_id(
            "antigravity-localization",
            crate::tr!("shell.antigravity_localization"),
            antigravity.enabled,
            antigravity.localization_enabled,
            None,
        ),
        &PredefinedMenuItem::separator(),
        &ag_theme_menu,
        &ag_images,
        &ag_videos,
        &ag_wallpapers,
    ])?;
    menu.append_items(&[
        &show,
        &PredefinedMenuItem::separator(),
        &codex_menu,
        &antigravity_menu,
        &PredefinedMenuItem::separator(),
        &CheckMenuItem::with_id(
            "global-mute",
            crate::targets::codex::themes::global_mute_label(audio.muted),
            audio.enabled,
            audio.muted,
            None,
        ),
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
    let media = tray_media(cx);
    let antigravity = tray_antigravity(cx);
    let antigravity_themes = tray_antigravity_themes(cx);
    let antigravity_media = tray_antigravity_media(cx);
    let audio = tray_audio(cx);
    let shell = cx.global_mut::<AppShell>();
    if shell.tray_profiles == profiles
        && shell.tray_themes == themes
        && shell.tray_media == media
        && shell.tray_antigravity == antigravity
        && shell.tray_antigravity_themes == antigravity_themes
        && shell.tray_antigravity_media == antigravity_media
        && shell.tray_audio == audio
    {
        return;
    }
    if let Some(tray) = &shell.tray {
        match tray_menu(
            &profiles,
            &themes,
            &media,
            antigravity,
            &antigravity_themes,
            &antigravity_media,
            audio,
        ) {
            Ok(menu) => {
                tray.set_menu(Some(Box::new(menu)));
                shell.tray_profiles = profiles;
                shell.tray_themes = themes;
                shell.tray_media = media;
                shell.tray_antigravity = antigravity;
                shell.tray_antigravity_themes = antigravity_themes;
                shell.tray_antigravity_media = antigravity_media;
                shell.tray_audio = audio;
            }
            Err(error) => crate::log_error!(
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
    let media = tray_media(cx);
    let antigravity = tray_antigravity(cx);
    let antigravity_themes = tray_antigravity_themes(cx);
    let antigravity_media = tray_antigravity_media(cx);
    let audio = tray_audio(cx);
    let build = || -> anyhow::Result<_> {
        let menu = tray_menu(
            &profiles,
            &themes,
            &media,
            antigravity,
            &antigravity_themes,
            &antigravity_media,
            audio,
        )?;
        let image = image::load_from_memory(include_bytes!("../../assets/icon.png"))?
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
            cx.global_mut::<AppShell>().tray_media = media;
            cx.global_mut::<AppShell>().tray_antigravity = antigravity;
            cx.global_mut::<AppShell>().tray_antigravity_themes = antigravity_themes;
            cx.global_mut::<AppShell>().tray_antigravity_media = antigravity_media;
            cx.global_mut::<AppShell>().tray_audio = audio;
            let (codex, antigravity) = {
                let workspace = cx.global::<AppShell>().workspace.read(cx);
                (workspace.codex().clone(), workspace.antigravity().clone())
            };
            let observers = vec![
                cx.observe(&codex, |_, cx| refresh_tray_menu(cx)),
                cx.observe(&antigravity, |_, cx| refresh_tray_menu(cx)),
            ];
            cx.global_mut::<AppShell>()._tray_observers = observers;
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
                    "ag-directory" => Command::OpenAgDirectory,
                    id if id.starts_with("ag-profile:") => {
                        Command::SwitchAgProfile(id["ag-profile:".len()..].to_owned())
                    }
                    "antigravity-restart" => Command::RestartAntigravity,
                    "antigravity-close" => Command::CloseAntigravity,
                    "antigravity-localization" => Command::ToggleAntigravityLocalization,
                    "antigravity-theme-off" => Command::SwitchAntigravityTheme(None),
                    "quit" => Command::Quit,
                    "theme-off" => Command::SwitchTheme(None),
                    id if id.starts_with(ANTIGRAVITY_SWITCH_THEME_PREFIX) => {
                        Command::SwitchAntigravityTheme(Some(
                            id[ANTIGRAVITY_SWITCH_THEME_PREFIX.len()..].to_owned(),
                        ))
                    }
                    id if id.starts_with(SWITCH_THEME_PREFIX) => {
                        Command::SwitchTheme(Some(id[SWITCH_THEME_PREFIX.len()..].to_owned()))
                    }
                    id if id.starts_with(SWITCH_PROFILE_PREFIX) => {
                        Command::SwitchProfile(id[SWITCH_PROFILE_PREFIX.len()..].to_owned())
                    }
                    id => match media_command(id) {
                        Some(command) => command,
                        None => return,
                    },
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
            let workspace = cx.global::<AppShell>().workspace.clone();
            Workspace::report_shell_error(
                &workspace,
                crate::tr!("shell.the_tray_could_not_be_initialized_closing_the_main"; error = format!("{:#}", error)),
                cx,
            );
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
    use super::{
        Command, TRAY_MEDIA_MODES, TrayAntigravity, TrayAudio, antigravity_media_choices,
        antigravity_media_menu_prefix, antigravity_theme_choices, media_choices, media_command,
        media_menu_prefix, tray_menu,
    };
    use crate::{
        media_library::{MediaEntry, MediaMode, MediaSnapshot, theme_catalog::ThemeEntry},
        targets::{antigravity::themes::AntigravityThemeSource, codex::themes::ThemeSnapshot},
    };
    use std::path::PathBuf;
    use tray_icon::menu::MenuItemKind;

    #[test]
    fn tray_global_mute_reflects_shared_state_and_availability() {
        for (muted, enabled) in [(false, true), (true, true), (true, false)] {
            let menu = tray_menu(
                &[],
                &[],
                &Default::default(),
                TrayAntigravity::default(),
                &[],
                &Default::default(),
                TrayAudio { muted, enabled },
            )
            .unwrap();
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

    fn codex_submenu_items(menu: &tray_icon::menu::Menu) -> Vec<MenuItemKind> {
        let items = menu.items();
        let codex = items
            .iter()
            .find(|item| item.id().0 == "codex-menu")
            .expect("Expected Codex submenu");
        let MenuItemKind::Submenu(codex) = codex else {
            panic!("Expected Codex to be a submenu");
        };
        codex.items()
    }

    fn antigravity_submenu_items(menu: &tray_icon::menu::Menu) -> Vec<MenuItemKind> {
        let items = menu.items();
        let antigravity = items
            .iter()
            .find(|item| item.id().0 == "antigravity-menu")
            .expect("Expected Antigravity submenu");
        let MenuItemKind::Submenu(antigravity) = antigravity else {
            panic!("Expected Antigravity to be a submenu");
        };
        antigravity.items()
    }

    #[test]
    fn tray_commands_follow_the_requested_order_without_app_status() {
        let menu = tray_menu(
            &[],
            &[],
            &Default::default(),
            TrayAntigravity::default(),
            &[],
            &Default::default(),
            TrayAudio::default(),
        )
        .unwrap();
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
                "codex-menu",
                "antigravity-menu",
                "separator",
                "global-mute",
                "settings",
                "separator",
                "quit",
            ]
        );
        let codex_items = codex_submenu_items(&menu);
        let codex_order: Vec<_> = codex_items
            .iter()
            .map(|item| match item {
                MenuItemKind::Predefined(_) => "separator",
                _ => item.id().0.as_str(),
            })
            .collect();
        assert_eq!(
            codex_order,
            [
                "restart-chatgpt",
                "close-chatgpt",
                "separator",
                "switch-profile",
                "open-config-directory",
                "separator",
                "switch-theme",
                "switch-image",
                "switch-video",
                "switch-wallpaper-engine",
            ]
        );
        let close = codex_items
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

    #[test]
    fn tray_antigravity_submenu_reflects_state_and_order() {
        let state = TrayAntigravity {
            localization_enabled: true,
            enabled: true,
        };
        let theme_entries = vec![ThemeEntry {
            id: r"E:\Themes\Sakura".into(),
            name: "Sakura & Sky".into(),
            version: "1.0".into(),
            modified: 0,
            created: 0,
            preview: None,
        }];
        let active_theme = AntigravityThemeSource::ThemePackage {
            dir: PathBuf::from(r"E:\Themes\Sakura"),
            name: "Sakura & Sky".into(),
        };
        let ag_themes = antigravity_theme_choices(&theme_entries, Some(&active_theme), false, true);
        let mut snapshot = MediaSnapshot::default();
        snapshot.images = vec![entry(r"E:\图片\a & b.png", "image")];
        snapshot.videos = vec![entry(r"E:\视频\clip.mp4", "video")];
        snapshot.wallpapers = vec![entry(r"E:\SteamLibrary\431960\123", "video")];
        let ag_media = antigravity_media_choices(
            &snapshot,
            Some(&AntigravityThemeSource::Video {
                path: snapshot.videos[0].path.clone(),
                name: "clip".into(),
            }),
            |entry, mode| entry.can_apply(mode),
            true,
            None,
        );
        let menu = tray_menu(
            &[],
            &[],
            &Default::default(),
            state,
            &ag_themes,
            &ag_media,
            TrayAudio::default(),
        )
        .unwrap();
        let ag_items = antigravity_submenu_items(&menu);
        let ag_order: Vec<_> = ag_items
            .iter()
            .map(|item| match item {
                MenuItemKind::Predefined(_) => "separator",
                _ => item.id().0.as_str(),
            })
            .collect();
        assert_eq!(
            ag_order,
            [
                "antigravity-restart",
                "antigravity-close",
                "separator",
                "antigravity-switch-profile",
                "ag-directory",
                "separator",
                "antigravity-localization",
                "separator",
                "antigravity-switch-theme",
                "antigravity-switch-image",
                "antigravity-switch-video",
                "antigravity-switch-wallpaper-engine",
            ]
        );
        let MenuItemKind::Check(loc) = ag_items
            .iter()
            .find(|item| item.id().0 == "antigravity-localization")
            .unwrap()
        else {
            panic!("Expected localization check item");
        };
        assert!(loc.is_checked());
        assert!(loc.is_enabled());

        let MenuItemKind::Submenu(theme_sub) = ag_items
            .iter()
            .find(|item| item.id().0 == "antigravity-switch-theme")
            .unwrap()
        else {
            panic!("Expected Antigravity theme submenu");
        };
        let theme_items = theme_sub.items();
        assert_eq!(theme_items.len(), 2);
        let MenuItemKind::Check(off) = &theme_items[0] else {
            panic!("Expected theme off check item");
        };
        assert_eq!(off.id().0, "antigravity-theme-off");
        assert!(!off.is_checked());
        assert!(off.is_enabled());
        let MenuItemKind::Check(sakura) = &theme_items[1] else {
            panic!("Expected Sakura check item");
        };
        assert!(sakura.is_checked());
        assert!(!sakura.is_enabled());
        assert_eq!(sakura.text(), "Sakura && Sky");

        let MenuItemKind::Submenu(video_sub) = ag_items
            .iter()
            .find(|item| {
                item.id().0
                    == antigravity_media_menu_prefix(MediaMode::Videos).trim_end_matches(':')
            })
            .unwrap()
        else {
            panic!("Expected Antigravity video submenu");
        };
        let video_items = video_sub.items();
        let MenuItemKind::Check(video_item) = &video_items[0] else {
            panic!("Expected checked video item");
        };
        assert!(video_item.is_checked());
        assert!(!video_item.is_enabled());
        let Command::SwitchAntigravityMedia(cmd_mode, cmd_path) =
            media_command(video_item.id().0.as_str()).unwrap()
        else {
            panic!("Expected Antigravity media switch command");
        };
        assert_eq!(cmd_mode, MediaMode::Videos);
        assert_eq!(cmd_path, snapshot.videos[0].path);
    }

    fn entry(path: &str, kind: &str) -> MediaEntry {
        MediaEntry {
            path: PathBuf::from(path),
            name: "壁纸 & sample".into(),
            kind: kind.into(),
            preview: None,
            dimensions: None,
            bytes: None,
            modified: 0,
            created: 0,
        }
    }

    #[test]
    fn tray_media_submenus_preserve_paths_checked_state_and_command_kind() {
        let mut snapshot = MediaSnapshot::default();
        snapshot.images = vec![entry(r"E:\图片\a & b.png", "image")];
        snapshot.videos = vec![entry(r"E:\视频\clip.mp4", "video")];
        snapshot.wallpapers = vec![entry(r"E:\SteamLibrary\431960\123", "video")];
        for active_mode in TRAY_MEDIA_MODES {
            let active_path = snapshot.entries(active_mode)[0].path.clone();
            let selected = match active_mode {
                MediaMode::Images => format!("image:{}", active_path.display()),
                MediaMode::Videos => format!("video:{}", active_path.display()),
                MediaMode::WallpaperEngine => format!("wallpaper-engine:{}", active_path.display()),
                _ => unreachable!(),
            };
            let active = ThemeSnapshot {
                selected: Some(selected),
                image: (active_mode == MediaMode::Images).then_some(active_path.clone()),
                video: (active_mode != MediaMode::Images).then_some(active_path),
                ..Default::default()
            };
            let choices = media_choices(&snapshot, &active, true, None);
            let menu = tray_menu(
                &[],
                &[],
                &choices,
                TrayAntigravity::default(),
                &[],
                &Default::default(),
                TrayAudio::default(),
            )
            .unwrap();
            let codex_items = codex_submenu_items(&menu);
            for mode in TRAY_MEDIA_MODES {
                let prefix = media_menu_prefix(mode);
                let submenu = codex_items
                    .iter()
                    .find(|item| item.id().0 == prefix.trim_end_matches(':'))
                    .unwrap();
                let MenuItemKind::Submenu(submenu) = submenu else {
                    panic!("Expected a library submenu");
                };
                let entries = submenu.items();
                assert_eq!(entries.len(), 1);
                let MenuItemKind::Check(item) = &entries[0] else {
                    panic!("Expected checked wallpaper item");
                };
                assert_eq!(item.is_checked(), mode == active_mode);
                assert_eq!(item.is_enabled(), mode != active_mode);
                assert_eq!(item.text(), "壁纸 && sample");
                let Command::SwitchMedia(command_mode, path) =
                    media_command(item.id().0.as_str()).unwrap()
                else {
                    panic!("Expected a media switch command");
                };
                assert_eq!(command_mode, mode);
                assert_eq!(path, snapshot.entries(mode)[0].path);
            }
        }
        assert!(media_command("switch-video:").is_none());
        assert!(media_command("import-theme").is_none());
    }

    #[test]
    fn tray_media_choices_handle_loading_empty_busy_and_unsupported_wallpapers() {
        let active = ThemeSnapshot::default();
        for message in [
            None,
            Some(crate::tr!("media.loading")),
            Some("Cannot read library"),
        ] {
            let choices = media_choices(&MediaSnapshot::default(), &active, false, message);
            let menu = tray_menu(
                &[],
                &[],
                &choices,
                TrayAntigravity::default(),
                &[],
                &Default::default(),
                TrayAudio::default(),
            )
            .unwrap();
            let codex_items = codex_submenu_items(&menu);
            for mode in TRAY_MEDIA_MODES {
                let submenu = codex_items
                    .iter()
                    .find(|item| item.id().0 == media_menu_prefix(mode).trim_end_matches(':'))
                    .unwrap();
                let MenuItemKind::Submenu(submenu) = submenu else {
                    panic!("Expected a library submenu");
                };
                let entries = submenu.items();
                let MenuItemKind::MenuItem(item) = &entries[0] else {
                    panic!("Expected an unavailable message");
                };
                assert!(!item.is_enabled());
                assert_eq!(item.text(), message.unwrap_or(crate::tr!("media.empty")));
            }
        }
        let mut snapshot = MediaSnapshot::default();
        snapshot.images = vec![entry("a.png", "image")];
        snapshot.wallpapers = vec![entry("unsupported", "application")];
        let choices = media_choices(&snapshot, &active, true, None);
        assert!(choices[0][0].enabled);
        assert!(!choices[2][0].enabled);
        let choices = media_choices(&snapshot, &active, false, None);
        assert!(!choices[0][0].enabled);
    }
}
