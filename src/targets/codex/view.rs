mod auxiliary_window;
mod config_editor;
mod desktop_controls;
mod dialogs;
mod history_window;
mod media_panel;
mod new_backup_window;
#[cfg(any(windows, target_os = "macos"))]
mod preview_window;
mod theme_controls;
mod theme_editor;
mod theme_list;
mod update_controls;
mod video_playback;
#[cfg(test)]
#[path = "../../../tests/ui/workspace.rs"]
mod workspace_tests;

use crate::media_library::LiveWallpaperKind;
use crate::persistence::settings::{AntigravityDefaultTab, CodexDefaultTab, Settings, StartupPage};
use crate::targets::codex::desktop::{self, AppAction, AppStatus, DesktopApp};
use crate::targets::codex::profile_store::{ConfigFile, EditorFiles, Profile, Snapshot, Store};
use crate::targets::codex::themes::{ComposerTransparency, ThemeService, ThemeSnapshot};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MainPanel {
    #[default]
    Profiles,
    Themes,
}

impl MainPanel {
    pub(crate) fn from_default_tab(tab: CodexDefaultTab) -> Self {
        match tab {
            CodexDefaultTab::Themes => Self::Themes,
            CodexDefaultTab::Profiles => Self::Profiles,
        }
    }
}
use auxiliary_window::WindowKind;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Selectable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
    scroll::Scrollbar,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::{collections::BTreeSet, path::PathBuf, time::Duration};
use theme_list::ThemePanel;

#[cfg(target_os = "macos")]
const COMMAND_KEYS: [&str; 3] = ["cmd-r", "cmd-b", "cmd-n"];
#[cfg(not(target_os = "macos"))]
const COMMAND_KEYS: [&str; 3] = ["ctrl-r", "ctrl-b", "ctrl-n"];

actions!(
    switcher,
    [
        Refresh,
        SaveBackup,
        NewBackup,
        RenameProfile,
        PreviousProfile,
        NextProfile,
        SwitchProfile,
        DeleteThemes,
        SelectAllThemes,
        FirstTheme,
        LastTheme,
        PreviousTheme,
        NextTheme,
        ToggleThemeSelection,
        EditSelectedTheme,
        SaveConfigFile,
        CloseAuxiliary
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    crate::media_library::ui::transport::bind_keys(cx);
    crate::media_library::ui::theme_editor::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new(COMMAND_KEYS[0], Refresh, Some("Switcher")),
        KeyBinding::new("f5", Refresh, Some("Switcher")),
        KeyBinding::new(COMMAND_KEYS[0], Refresh, Some("AntigravityPanel")),
        KeyBinding::new("f5", Refresh, Some("AntigravityPanel")),
        KeyBinding::new(COMMAND_KEYS[1], SaveBackup, Some("Switcher")),
        KeyBinding::new(COMMAND_KEYS[2], NewBackup, Some("Switcher")),
        KeyBinding::new("up", PreviousProfile, Some("Profiles")),
        KeyBinding::new("down", NextProfile, Some("Profiles")),
        KeyBinding::new("enter", SwitchProfile, Some("Profiles")),
        KeyBinding::new("f2", RenameProfile, Some("Profiles")),
        KeyBinding::new("up", PreviousProfile, Some("Themes")),
        KeyBinding::new("down", NextProfile, Some("Themes")),
        KeyBinding::new("left", PreviousTheme, Some("Themes")),
        KeyBinding::new("right", NextTheme, Some("Themes")),
        KeyBinding::new("home", FirstTheme, Some("Themes")),
        KeyBinding::new("end", LastTheme, Some("Themes")),
        KeyBinding::new("enter", SwitchProfile, Some("Themes")),
        KeyBinding::new("delete", DeleteThemes, Some("Themes")),
        KeyBinding::new("space", ToggleThemeSelection, Some("Themes")),
        KeyBinding::new("f2", EditSelectedTheme, Some("Themes")),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
            SelectAllThemes,
            Some("Themes"),
        ),
        KeyBinding::new("escape", CloseAuxiliary, Some("AuxiliaryWindow")),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-s"
            } else {
                "ctrl-s"
            },
            SaveConfigFile,
            Some("ConfigEditor"),
        ),
    ]);
}

enum Operation {
    Refresh,
    Backup(String),
    Create(String),
    RenameProfile(String, String),
    Switch(String),
    Open(String),
    OpenVersion(String, String),
    Settings(Settings),
    SwitchVersion(String, String),
    DeleteVersion(String, String),
    DeleteProfiles(Vec<String>),
    Desktop(DesktopApp, AppAction),
    OpenInstallation(DesktopApp),
    ReadConfig,
    SaveConfig(ConfigFile, Option<String>, String),
    SelectTheme(Option<String>),
    ImportThemes(Vec<PathBuf>),
    ImportMedia(crate::media_library::MediaMode, Vec<PathBuf>),
    ThemeEffects(u8, u8, ComposerTransparency, u8, bool),
    GlobalMuted(bool),
    GlobalVolume(u8),
    VideoMuted(bool),
    VideoVolume(u8),
    VideoSpeed(u8),
    ApplyImage(PathBuf, crate::media_library::Framing),
    ApplyVideo(PathBuf, crate::media_library::Framing, Option<PathBuf>),
    ApplyLiveWallpaper(PathBuf, crate::media_library::Framing, LiveWallpaperKind),
    DeleteMedia(crate::media_library::MediaMode, Vec<PathBuf>),
    OpenThemes,
    OpenTheme(String),
    DeleteThemes(Vec<String>),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ProfileOrder {
    Newest,
    Oldest,
    #[default]
    Name,
}

impl ProfileOrder {
    fn label(self) -> &'static str {
        match self {
            Self::Newest => crate::tr!("view.newest_backup_first"),
            Self::Oldest => crate::tr!("view.oldest_backup_first"),
            Self::Name => crate::tr!("view.name_a_z"),
        }
    }

    fn apply(self, profiles: &mut [Profile]) {
        profiles.sort_by(|a, b| {
            let time = match self {
                Self::Newest => b.latest_stamp.cmp(&a.latest_stamp),
                Self::Oldest => match (a.latest_stamp, b.latest_stamp) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                },
                Self::Name => std::cmp::Ordering::Equal,
            };
            time.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.key.cmp(&b.key))
        });
    }
}

pub(crate) struct OperationFinished {
    pub(crate) origin: Option<AnyWindowHandle>,
    pub(crate) success: bool,
    pub(crate) close_window: bool,
    pub(crate) message: String,
    pub(crate) saved_config: Option<(ConfigFile, String)>,
}

impl EventEmitter<OperationFinished> for Switcher {}

#[derive(Default)]
struct Outcome {
    message: String,
    selected: Option<String>,
    reveal: Option<PathBuf>,
    open_path: Option<PathBuf>,
    config: Option<EditorFiles>,
    saved_config: Option<(ConfigFile, String)>,
}

pub(crate) struct Switcher {
    main_panel: MainPanel,
    other_profiles: Option<WeakEntity<Switcher>>,
    store: Store,
    snapshot: Snapshot,
    theme_service: ThemeService,
    themes: ThemeSnapshot,
    theme_ui: ThemePanel,
    checking_themes: bool,
    last_theme_error: Option<String>,
    pending_theme_error: Option<(String, bool)>,
    loaded: bool,
    busy: bool,
    video_apply: Option<crate::targets::codex::themes::VideoApply>,
    #[cfg(any(windows, target_os = "macos"))]
    preview: preview_window::Session,
    selected: Option<String>,
    profile_order: ProfileOrder,
    auxiliary_windows: Vec<(WindowKind, AnyWindowHandle)>,
    app_statuses: Vec<AppStatus>,
    app_error: String,
    checking_apps: bool,
    app_revision: u64,
    _app_monitor: Option<Task<()>>,
    prompt_open: bool,
    multi_select: bool,
    checked_profiles: BTreeSet<String>,
    editor_window: Option<WeakEntity<auxiliary_window::AuxiliaryWindow>>,
    list_focus: FocusHandle,
    theme_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    message: String,
    is_error: bool,
    updates: crate::app::update::UpdateChecker,
    pending_update_notice: Option<update_controls::UpdateNotice>,
    update_download: Option<AnyWindowHandle>,
}

impl Switcher {
    pub(crate) fn operation_pending(&self) -> bool {
        self.busy || self.prompt_open
    }

    pub(crate) fn exit_on_close(&self) -> bool {
        self.snapshot.settings.exit_on_close
    }

    pub(crate) fn main_focus(&self) -> FocusHandle {
        match self.main_panel {
            MainPanel::Profiles => self.list_focus.clone(),
            MainPanel::Themes => self.theme_focus.clone(),
        }
    }

    pub(crate) fn profiles(&self) -> &[Profile] {
        &self.snapshot.profiles
    }

    pub(crate) fn current_settings(&self) -> Settings {
        self.snapshot.settings.clone()
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.loaded
    }

    #[cfg(test)]
    pub(crate) fn store_root(&self) -> &std::path::Path {
        self.store.root()
    }

    pub(crate) fn save_startup_page(
        &mut self,
        page: StartupPage,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.store.save_startup_page(page)?;
        self.snapshot.settings.startup_page = page;
        cx.notify();
        Ok(())
    }

    pub(crate) fn save_codex_default_tab(
        &mut self,
        tab: CodexDefaultTab,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.store.save_codex_default_tab(tab)?;
        self.snapshot.settings.codex_default_tab = tab;
        cx.notify();
        Ok(())
    }

    pub(crate) fn save_antigravity_default_tab(
        &mut self,
        tab: AntigravityDefaultTab,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.store.save_antigravity_default_tab(tab)?;
        self.snapshot.settings.antigravity_default_tab = tab;
        cx.notify();
        Ok(())
    }

    pub(crate) fn save_antigravity_localization(
        &mut self,
        enabled: bool,
        keep_english_labels: bool,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        self.store
            .save_antigravity_localization(enabled, keep_english_labels)?;
        self.snapshot.settings.antigravity_localization_enabled = enabled;
        self.snapshot.settings.antigravity_keep_english_labels = keep_english_labels;
        cx.notify();
        Ok(())
    }

    pub(crate) fn save_settings(
        &mut self,
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.run(Operation::Settings(settings), window, cx);
        self.message.clone()
    }

    pub(crate) fn set_prompt_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.prompt_open = open;
        cx.notify();
    }

    pub(crate) fn is_checking_updates(&self) -> bool {
        self.updates.is_checking()
    }

    pub(crate) fn update_download(&self) -> Option<AnyWindowHandle> {
        self.update_download
    }

    pub(crate) fn settings_available(&self) -> bool {
        self.loaded && !self.operation_pending()
    }

    pub(crate) fn report_shell_notice(&mut self, message: String, cx: &mut Context<Self>) {
        self.message = message;
        self.is_error = false;
        cx.notify();
    }

    pub(crate) fn report_shell_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.message = message;
        self.is_error = true;
        cx.notify();
    }

    pub(crate) fn open_config_directory(&self, cx: &mut App) {
        let path = self.store.root().join(if self.store.is_antigravity() {
            "config.json"
        } else {
            "config.toml"
        });
        if path.is_file() {
            cx.reveal_path(&path);
        } else if let Some(folder) = path.ancestors().find(|p| p.is_dir()) {
            cx.open_with_system(folder);
        }
    }

    pub fn new(
        store: Store,
        default_tab: CodexDefaultTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let main_panel = MainPanel::from_default_tab(default_tab);
        let theme_view_path = store.state_file("theme-view.json");
        let theme_service = ThemeService::with_legacy_profile(
            store.state_file("theme-state.json"),
            Some(store.root().to_path_buf()),
        );
        let mut this = Self::with_theme_state(
            store,
            main_panel,
            theme_view_path,
            theme_service,
            window,
            cx,
        );
        this._app_monitor = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                if this
                    .update(cx, |this, cx| {
                        this.flush_theme_effects(cx);
                        this.refresh_apps(cx);
                        this.refresh_themes(cx);
                        if let Some(error) = this.theme_service.take_error() {
                            this.show_theme_error(error, cx);
                        }
                        if !this.prompt_open
                            && let Some((error, webview2)) = this.pending_theme_error.take()
                        {
                            this.show_theme_error_with_recovery(error, webview2, cx);
                        }
                        this.show_pending_update_notice(cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
        this.start_video_playback_monitor(cx);
        this.run(Operation::Refresh, window, cx);
        this
    }

    fn with_theme_state(
        store: Store,
        main_panel: MainPanel,
        theme_view_path: PathBuf,
        theme_service: ThemeService,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = Self::build(store, main_panel, Some(theme_view_path), theme_service, cx);
        window.focus(&this.main_focus(), cx);
        this
    }

    pub(crate) fn profile_operation_pending(&self) -> bool {
        self.loaded && self.operation_pending()
    }

    pub(crate) fn antigravity_profiles(&mut self, cx: &mut Context<Self>) -> Entity<Self> {
        let store = self.store.antigravity();
        let service = self.theme_service.clone();
        let profiles = cx.new(|cx| {
            let mut this = Self::build(store, MainPanel::Profiles, None, service, cx);
            this.refresh_profiles(cx);
            this
        });
        self.other_profiles = Some(profiles.downgrade());
        profiles
    }

    pub(crate) fn refresh_profiles(&mut self, cx: &mut Context<Self>) {
        self.run_with_origin(Operation::Refresh, None, cx);
    }

    fn build(
        store: Store,
        main_panel: MainPanel,
        theme_view_path: Option<PathBuf>,
        theme_service: ThemeService,
        cx: &mut Context<Self>,
    ) -> Self {
        let list_focus = cx.focus_handle().tab_stop(true);
        let theme_focus = cx.focus_handle().tab_stop(true);
        let theme_ui = ThemePanel::new(theme_view_path, cx);
        Self {
            main_panel,
            other_profiles: None,
            store,
            snapshot: Snapshot::default(),
            theme_service,
            themes: ThemeSnapshot::default(),
            theme_ui,
            checking_themes: false,
            last_theme_error: None,
            pending_theme_error: None,
            loaded: false,
            busy: false,
            video_apply: None,
            selected: None,
            profile_order: ProfileOrder::default(),
            auxiliary_windows: Vec::new(),
            #[cfg(any(windows, target_os = "macos"))]
            preview: Default::default(),
            app_statuses: Vec::new(),
            app_error: String::new(),
            checking_apps: false,
            app_revision: 0,
            _app_monitor: None,
            prompt_open: false,
            multi_select: false,
            checked_profiles: BTreeSet::new(),
            editor_window: None,
            list_focus,
            theme_focus,
            scroll: UniformListScrollHandle::new(),
            message: crate::tr!("view.loading_configuration").into(),
            is_error: false,
            updates: crate::app::update::UpdateChecker::default(),
            pending_update_notice: None,
            update_download: None,
        }
    }

    fn run(&mut self, operation: Operation, window: &mut Window, cx: &mut Context<Self>) {
        self.run_with_origin(operation, Some(window.window_handle()), cx);
    }

    fn cancel_video_apply(&mut self, cx: &mut Context<Self>) {
        if let Some(control) = &self.video_apply {
            control.cancel();
            if control.cancelled() {
                self.message = crate::tr!("media.video_cancelling").into();
            }
            cx.notify();
            cx.refresh_windows();
        }
    }

    fn run_with_origin(
        &mut self,
        operation: Operation,
        origin: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() {
            return;
        }
        if let Operation::ApplyVideo(path, _, _) = &operation
            && self.themes.video.as_ref() != Some(path)
            && let Some(threshold) = crate::targets::codex::themes::video_confirmation_threshold()
        {
            self.prepare_video_operation(operation, threshold, origin, cx);
            return;
        }
        self.run_approved_operation(operation, origin, cx);
    }

    fn run_approved_operation(
        &mut self,
        operation: Operation,
        origin: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() {
            return;
        }
        self.video_apply = matches!(operation, Operation::ApplyVideo(_, _, _))
            .then(crate::targets::codex::themes::VideoApply::default);
        let video_apply = self.video_apply.clone();
        if !self.store.is_antigravity()
            && matches!(
                operation,
                Operation::Refresh | Operation::DeleteMedia(_, _) | Operation::ImportMedia(_, _)
            )
        {
            self.invalidate_media();
        }
        // A quick switch/off/delete must not discard a just-adjusted slider value.
        let pending_effects = if matches!(
            operation,
            Operation::SelectTheme(_)
                | Operation::DeleteThemes(_)
                | Operation::DeleteMedia(_, _)
                | Operation::ApplyImage(_, _)
                | Operation::ApplyVideo(_, _, _)
                | Operation::ApplyLiveWallpaper(..)
        ) {
            self.take_pending_theme_effects(cx)
        } else {
            None
        };
        self.busy = true;
        if matches!(
            operation,
            Operation::Refresh
                | Operation::Settings(_)
                | Operation::SelectTheme(_)
                | Operation::ApplyImage(_, _)
                | Operation::ApplyVideo(_, _, _)
                | Operation::ApplyLiveWallpaper(..)
                | Operation::ImportThemes(_)
                | Operation::ImportMedia(_, _)
                | Operation::ThemeEffects(..)
                | Operation::GlobalMuted(_)
                | Operation::GlobalVolume(_)
                | Operation::VideoMuted(_)
                | Operation::VideoVolume(_)
                | Operation::VideoSpeed(_)
                | Operation::OpenThemes
                | Operation::OpenTheme(_)
                | Operation::DeleteThemes(_)
                | Operation::DeleteMedia(_, _)
                | Operation::Desktop(_, AppAction::Open | AppAction::Restart)
        ) {
            self.last_theme_error = None;
            self.pending_theme_error = None;
        }
        self.app_revision += 1;
        self.is_error = false;
        let mute_update = match &operation {
            Operation::GlobalMuted(muted) => Some((Some(*muted), None)),
            Operation::VideoMuted(muted) => Some((
                (self.themes.video_muted && !muted).then_some(false),
                Some(*muted),
            )),
            _ => None,
        };
        let volume_update = match &operation {
            Operation::VideoVolume(volume) => Some(*volume),
            _ => None,
        };
        let global_volume_update = match &operation {
            Operation::GlobalVolume(volume) => Some(*volume),
            _ => None,
        };
        let refresh_other = matches!(operation, Operation::Settings(_));
        let close_auxiliary = matches!(
            operation,
            Operation::Create(_) | Operation::RenameProfile(..)
        );
        self.message = match &operation {
            Operation::Refresh => crate::tr!("view.loading_configuration").into(),
            Operation::Backup(name) => crate::tr!("view.saving_to"; name = name),
            Operation::Create(_) => crate::tr!("view.creating_backup").into(),
            Operation::RenameProfile(..) => crate::tr!("view.renaming_profile").into(),
            Operation::Switch(_) => crate::tr!("view.backing_up_and_switching_profile").into(),
            Operation::Open(_) => crate::tr!("view.opening_directory").into(),
            Operation::OpenVersion(_, _) => crate::tr!("view.opening_version_directory").into(),
            Operation::Settings(_) => {
                crate::tr!("view.saving_settings_and_removing_old_versions").into()
            }
            Operation::SwitchVersion(_, _) => {
                crate::tr!("view.backing_up_and_switching_to_the_selected_version").into()
            }
            Operation::DeleteVersion(_, _) => crate::tr!("view.deleting_backup_version").into(),
            Operation::DeleteProfiles(_) => crate::tr!("view.deleting_backup_directory").into(),
            Operation::Desktop(app, action) => {
                crate::tr!("view."; arg0 = action.label(), arg1 = app.name())
            }
            Operation::OpenInstallation(_) => crate::tr!("view.locating_chatgpt").into(),
            Operation::ReadConfig => crate::tr!("view.reading_config_toml").into(),
            Operation::SaveConfig(file, _, _) => crate::tr!("view.saving_file"; file = file.name()),
            Operation::SelectTheme(_) => crate::tr!("view.switching_theme").into(),
            Operation::ApplyImage(_, _) => crate::tr!("media.applying_image").into(),
            Operation::ApplyVideo(_, _, _) => crate::tr!("media.applying_video").into(),
            Operation::ApplyLiveWallpaper(_, _, LiveWallpaperKind::Web) => {
                crate::tr!("media.applying_web").into()
            }
            Operation::ApplyLiveWallpaper(_, _, LiveWallpaperKind::Scene) => {
                crate::tr!("media.applying_scene").into()
            }
            Operation::DeleteMedia(_, _) => crate::tr!("media.deleting").into(),
            Operation::GlobalMuted(_)
            | Operation::GlobalVolume(_)
            | Operation::VideoMuted(_)
            | Operation::VideoVolume(_) => crate::tr!("media.video_sound_saving").into(),
            Operation::VideoSpeed(_) => crate::tr!("media.video_speed_saving").into(),
            Operation::ImportThemes(_) => crate::tr!("view.importing_themes").into(),
            Operation::ImportMedia(_, _) => crate::tr!("media.importing").into(),
            Operation::ThemeEffects(..) => crate::tr!("view.adjusting_theme_transparency").into(),
            Operation::OpenThemes => crate::tr!("view.opening_theme_directory").into(),
            Operation::OpenTheme(_) => crate::tr!("view.opening_theme_directory").into(),
            Operation::DeleteThemes(_) => crate::tr!("theme_panel.deleting").into(),
        };
        let store = self.store.clone();

        let app_paths = self.snapshot.settings.app_paths();
        let theme_service = self.theme_service.clone();
        let theme_directory = self.snapshot.settings.theme_directory.clone();
        let image_directory = self.snapshot.settings.theme_image_directory.clone();
        let video_directory = self.snapshot.settings.theme_video_directory.clone();
        let previous_background_playback = self.snapshot.settings.background_playback;
        let previous_wallpaper_performance = self.snapshot.settings.wallpaper_performance;
        let applied_from_all = matches!(
            operation,
            Operation::SelectTheme(_)
                | Operation::ApplyImage(..)
                | Operation::ApplyVideo(..)
                | Operation::ApplyLiveWallpaper(..)
        )
        .then_some(
            origin.is_some() && self.theme_ui.media.mode == crate::media_library::MediaMode::All,
        );
        let applied_image = match &operation {
            Operation::ApplyImage(path, framing)
            | Operation::ApplyVideo(path, framing, _)
            | Operation::ApplyLiveWallpaper(path, framing, _) => Some((path.clone(), *framing)),
            _ => None,
        };
        let theme_operation = matches!(
            operation,
            Operation::SelectTheme(_)
                | Operation::ApplyImage(_, _)
                | Operation::ApplyVideo(_, _, _)
                | Operation::ApplyLiveWallpaper(..)
                | Operation::ImportThemes(_)
                | Operation::ImportMedia(_, _)
                | Operation::ThemeEffects(..)
                | Operation::GlobalMuted(_)
                | Operation::GlobalVolume(_)
                | Operation::VideoMuted(_)
                | Operation::VideoVolume(_)
                | Operation::VideoSpeed(_)
                | Operation::OpenThemes
                | Operation::OpenTheme(_)
                | Operation::DeleteThemes(_)
                | Operation::DeleteMedia(_, _)
        );
        let debug_launch = matches!(
            operation,
            Operation::Desktop(_, AppAction::Open | AppAction::Restart)
        );
        let job = cx.background_spawn(async move {
            if let Some((panel, wallpaper, composer, blur, full_ui)) = pending_effects
                && let Err(error) = theme_service.set_theme_effects_with_blur(
                    panel,
                    wallpaper,
                    Some(composer),
                    Some(blur),
                    full_ui,
                )
            {
                return (Err(error), store.load(), false);
            }
            let media_library =
                || crate::media_library::MediaLibrary::new(store.state_file("media-library.json"));
            let mut image_framing_saved = false;
            let result = match operation {
                Operation::Refresh => Ok(Outcome::default()),
                Operation::Backup(name) => store.backup(&name).map(|message| Outcome {
                    message,
                    selected: Some(name),
                    ..Default::default()
                }),
                Operation::Create(name) => store.create_profile(&name).map(|message| Outcome {
                    message,
                    selected: Some(name.trim().into()),
                    ..Default::default()
                }),
                Operation::RenameProfile(name, new_name) => store
                    .rename_profile(&name, &new_name)
                    .map(|message| Outcome {
                        message,
                        selected: Some(new_name),
                        ..Default::default()
                    }),
                Operation::Switch(name) => store.switch(&name).map(|message| Outcome {
                    message,
                    selected: Some(name),
                    ..Default::default()
                }),
                Operation::Open(name) => store.profile_directory(&name).map(|path| Outcome {
                    open_path: Some(path),
                    ..Default::default()
                }),
                Operation::OpenVersion(name, id) => {
                    store.version_directory(&name, &id).map(|path| Outcome {
                        open_path: Some(path),
                        ..Default::default()
                    })
                }
                Operation::Settings(settings) => {
                    let result = theme_service
                        .set_background_playback(settings.background_playback)
                        .and_then(|()| {
                            theme_service.set_wallpaper_performance(settings.wallpaper_performance)
                        })
                        .and_then(|()| store.save_settings(&settings));
                    match result {
                        Ok(message) => Ok(Outcome {
                            message,
                            ..Default::default()
                        }),
                        Err(error) => {
                            let _ = theme_service
                                .set_wallpaper_performance(previous_wallpaper_performance);
                            let _ =
                                theme_service.set_background_playback(previous_background_playback);
                            Err(error)
                        }
                    }
                }
                Operation::SwitchVersion(name, id) => {
                    store.switch_version(&name, &id).map(|message| Outcome {
                        message,
                        selected: Some(name),
                        ..Default::default()
                    })
                }
                Operation::DeleteVersion(name, id) => {
                    store.delete_version(&name, &id).map(|message| Outcome {
                        message,
                        selected: Some(name),
                        ..Default::default()
                    })
                }
                Operation::DeleteProfiles(names) => {
                    store.delete_profiles(&names).map(|message| Outcome {
                        message,
                        ..Default::default()
                    })
                }
                Operation::Desktop(app, action) => {
                    desktop::perform(app, action, &app_paths, previous_background_playback).map(
                        |message| Outcome {
                            message,
                            ..Default::default()
                        },
                    )
                }
                Operation::OpenInstallation(app) => desktop::installation_path(app, &app_paths)
                    .map(|path| Outcome {
                        reveal: Some(path),
                        ..Default::default()
                    }),
                Operation::ReadConfig => store.read_config().map(|config| Outcome {
                    config: Some(config),
                    ..Default::default()
                }),
                Operation::SaveConfig(file, original, edited) => match file {
                    ConfigFile::Config => store.save_config(
                        original.as_deref().expect("config.toml is required"),
                        &edited,
                    ),
                    ConfigFile::Json => store.save_json(original.as_deref(), &edited),
                    ConfigFile::Auth => store.save_auth(original.as_deref(), &edited),
                }
                .map(|message| Outcome {
                    message,
                    saved_config: Some((file, edited)),
                    ..Default::default()
                }),
                Operation::SelectTheme(id) => {
                    theme_service
                        .select(&theme_directory, id)
                        .map(|message| Outcome {
                            message,
                            ..Default::default()
                        })
                }
                Operation::ApplyImage(path, framing) => media_library()
                    .save_framing(&path, framing)
                    .and_then(|_| {
                        image_framing_saved = true;
                        theme_service.apply_image(path, framing)
                    })
                    .map(|message| Outcome {
                        message,
                        ..Default::default()
                    }),
                Operation::DeleteMedia(mode, paths) => {
                    let media = media_library();
                    let configured = if mode == crate::media_library::MediaMode::Images {
                        &image_directory
                    } else {
                        &video_directory
                    };
                    theme_service
                        .delete_media(&media, mode, configured, &paths)
                        .map(|message| Outcome {
                            message,
                            ..Default::default()
                        })
                }
                Operation::ApplyVideo(path, framing, project) => media_library()
                    .save_framing(&path, framing)
                    .and_then(|_| {
                        image_framing_saved = true;
                        theme_service.apply_video_controlled(path, framing, project, video_apply)
                    })
                    .map(|message| Outcome {
                        message,
                        ..Default::default()
                    }),
                Operation::ApplyLiveWallpaper(project, framing, kind) => media_library()
                    .save_framing(&project, framing)
                    .and_then(|_| {
                        image_framing_saved = true;
                        theme_service.apply_live_wallpaper(project, kind, framing)
                    })
                    .map(|message| Outcome {
                        message,
                        ..Default::default()
                    }),
                Operation::ImportMedia(mode, paths) => crate::media_library::import::import_files(
                    mode,
                    if mode == crate::media_library::MediaMode::Images {
                        &image_directory
                    } else {
                        &video_directory
                    },
                    &paths,
                )
                .map(|message| Outcome {
                    message,
                    ..Default::default()
                }),
                Operation::ImportThemes(paths) => theme_service
                    .import_files(&theme_directory, &paths)
                    .map(|message| Outcome {
                        message,
                        ..Default::default()
                    }),
                Operation::ThemeEffects(value, wallpaper_reveal, composer, blur, full_ui) => {
                    theme_service
                        .set_theme_effects_with_blur(
                            value,
                            wallpaper_reveal,
                            Some(composer),
                            Some(blur),
                            full_ui,
                        )
                        .map(|message| Outcome {
                            message,
                            ..Default::default()
                        })
                }
                Operation::GlobalMuted(muted) => {
                    theme_service
                        .set_global_muted(muted)
                        .map(|message| Outcome {
                            message,
                            ..Default::default()
                        })
                }
                Operation::GlobalVolume(volume) => {
                    theme_service
                        .set_global_volume(volume)
                        .map(|message| Outcome {
                            message,
                            ..Default::default()
                        })
                }
                Operation::VideoMuted(muted) => {
                    theme_service.set_video_muted(muted).map(|message| Outcome {
                        message,
                        ..Default::default()
                    })
                }
                Operation::VideoVolume(volume) => {
                    theme_service
                        .set_video_volume(volume)
                        .map(|message| Outcome {
                            message,
                            ..Default::default()
                        })
                }
                Operation::VideoSpeed(speed) => {
                    theme_service.set_video_speed(speed).map(|message| Outcome {
                        message,
                        ..Default::default()
                    })
                }
                Operation::OpenThemes => {
                    theme_service.directory(&theme_directory).and_then(|path| {
                        std::fs::create_dir_all(&path)?;
                        Ok(Outcome {
                            open_path: Some(path),
                            ..Default::default()
                        })
                    })
                }
                Operation::OpenTheme(id) => {
                    theme_service
                        .theme_path(&theme_directory, &id)
                        .map(|path| Outcome {
                            open_path: Some(path),
                            ..Default::default()
                        })
                }
                Operation::DeleteThemes(ids) => theme_service
                    .delete_themes(&theme_directory, &ids)
                    .map(|message| Outcome {
                        message,
                        ..Default::default()
                    }),
            };
            (result, store.load(), image_framing_saved)
        });
        // Tray actions can outlive all windows. Complete against the retained
        // application state instead of binding this task to a native window.
        cx.spawn(async move |this, cx| {
            let (result, snapshot, image_framing_saved) = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.snapshot.settings.language != crate::app::i18n::language() {
                    this.theme_ui.synced = false;
                    this.app_error.clear();
                }
                this.busy = false;
                this.video_apply = None;
                let cancelled = result.as_ref().is_err_and(|error| error.is::<crate::targets::codex::themes::VideoApplyCancelled>());
                let success = result.is_ok();
if success && let Some(all) = applied_from_all && this.theme_ui.view.applied_from_all != all {this.theme_ui.view.applied_from_all = all;this.save_theme_view(cx);}
                if success && let Some((global_muted, video_muted)) = mute_update {
                    if let Some(muted) = global_muted {
                        this.themes.global_muted = muted;
                    }
                    if let Some(muted) = video_muted {
                        this.themes.video_muted = muted;
                    }
                }
                if success && let Some(volume) = volume_update {
                    this.themes.video_volume = volume;
                }
                if success && let Some(volume) = global_volume_update {
                    this.themes.global_volume = volume;
                }
                let webview2 = result.as_ref().is_err_and(|error| error.is::<crate::targets::codex::themes::WebView2Initialization>());
                if image_framing_saved && let Some((path, framing)) = applied_image {
                    this.remember_image_framing(path, framing);
                }
                let mut saved_config = None;
                match result {
                    Ok(outcome) => {
                        this.message = outcome.message;
                        saved_config = outcome.saved_config;
                        if let Some(selected) = outcome.selected {
                            this.selected = Some(selected);
                        }
                        if let Some(path) = outcome.reveal {
                            cx.reveal_path(&path);
                        }
                        if let Some(path) = outcome.open_path {
                            cx.open_with_system(&path);
                        }
                        if let Some(config) = outcome.config {
                            this.show_auxiliary_window(WindowKind::Editor, Some(config), cx);
                        }
                    }
                    Err(error) => {
                        this.is_error = !cancelled;
                        this.message = format!("{error:#}");
                    }
                }
                match snapshot {
                    Ok(mut snapshot) => {
                        if !this.store.is_antigravity() && (!this.loaded
                            || this.snapshot.settings.animation_effects != snapshot.settings.animation_effects)
                        {
                            crate::app::animation::apply(snapshot.settings.animation_effects, cx);
                        }
                        if !this.store.is_antigravity() && (!this.loaded
                            || this.snapshot.settings.appearance != snapshot.settings.appearance)
                        {
                            crate::app::appearance::apply(snapshot.settings.appearance, cx);
                        }
                        this.profile_order.apply(&mut snapshot.profiles);
                        if !snapshot
                            .profiles
                            .iter()
                            .any(|p| Some(&p.key) == this.selected.as_ref())
                        {
                            this.selected = snapshot
                                .profiles
                                .iter()
                                .find(|p| p.is_current)
                                .or_else(|| snapshot.profiles.first())
                                .map(|p| p.key.clone());
                        }
                        this.checked_profiles
                            .retain(|name| snapshot.profiles.iter().any(|p| &p.key == name));
                        let playback_interval_changed = this.snapshot.settings.video_progress_interval
                            != snapshot.settings.video_progress_interval;
                        if !this.store.is_antigravity() && (!this.loaded || this.snapshot.settings.gif_fps != snapshot.settings.gif_fps) {
                            crate::media_library::thumbnail_view::set_gif_fps(snapshot.settings.gif_fps, cx);
                        }
                        if !this.store.is_antigravity() && this.snapshot.settings.wallpaper_preview_hover_only
                            != snapshot.settings.wallpaper_preview_hover_only
                        {
                            this.clear_workshop_preview_hover();
                        }
                        this.snapshot = snapshot;
                        if playback_interval_changed && !this.store.is_antigravity() {
                            this.start_video_playback_monitor(cx);
                        }
                        this.scroll_to_selected();
                        this.loaded = true;
                    }
                    Err(error) => {
                        this.is_error = true;
                        this.message.push_str(&crate::tr!("view.could_not_refresh_the_list"; error = format!("{:#}", error)));
                        this.loaded = false;
                    }
                }
                cx.notify();
                cx.refresh_windows();
                if !this.store.is_antigravity() {
                    if refresh_other
                        && let Some(other) = this.other_profiles.as_ref().and_then(WeakEntity::upgrade)
                    {
                        other.update(cx, Switcher::refresh_profiles);
                    }
                    this.flush_theme_effects(cx);
                    this.refresh_apps(cx);
                    this.refresh_themes(cx);
                    this.refresh_media(cx);
                    this.check_updates_on_startup(cx);
                    this.show_pending_update_notice(cx);
                    if (theme_operation || debug_launch) && !success && !cancelled {
                        this.show_theme_error_with_recovery(this.message.clone(), webview2, cx);
                    }
                }
                cx.emit(OperationFinished {
                    origin,
                    success,
                    close_window: success && close_auxiliary,
                    message: this.message.clone(),
                    saved_config,
                });
            });
        })
        .detach();
        cx.notify();
        cx.refresh_windows();
    }

    fn selected_profile(&self) -> Option<&Profile> {
        self.snapshot
            .profiles
            .iter()
            .find(|p| Some(&p.key) == self.selected.as_ref())
    }

    fn scroll_to_selected(&self) {
        if let Some(index) = self
            .snapshot
            .profiles
            .iter()
            .position(|profile| Some(&profile.key) == self.selected.as_ref())
        {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    fn render_sort_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let order = self.profile_order;
        Button::new("profile-order")
            .outline()
            .small()
            .label(order.label())
            .icon(IconName::ChevronDown)
            .accessibility_label(crate::tr!("view.profile_sort_order"))
            .disabled(!self.loaded || self.operation_pending())
            .dropdown_menu(move |mut menu, _, _| {
                for choice in [
                    ProfileOrder::Name,
                    ProfileOrder::Newest,
                    ProfileOrder::Oldest,
                ] {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(choice.label())
                            .checked(choice == order)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.profile_order = choice;
                                    choice.apply(&mut this.snapshot.profiles);
                                    this.scroll_to_selected();
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }

    fn can_backup(&self) -> bool {
        self.loaded
            && !self.busy
            && !self.prompt_open
            && (self.snapshot.has_config || self.snapshot.has_auth)
    }

    fn backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_backup() || self.multi_select {
            return;
        }
        if let Some(name) = self.selected.clone() {
            self.request_backup(name, window, cx);
        }
    }

    pub(crate) fn can_switch_profile(&self, name: &str) -> bool {
        self.loaded
            && !self.operation_pending()
            && self.snapshot.profiles.iter().any(|profile| {
                profile.key == name
                    && profile.problem.is_none()
                    && (!profile.is_current || profile.is_dirty)
            })
    }

    fn switch_to(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_switch_profile(name) {
            self.confirm_switch(name.to_string(), None, window, cx);
        }
    }

    fn switch_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.multi_select {
            return;
        }
        if let Some(name) = self.selected.clone() {
            self.switch_to(&name, window, cx);
        }
    }

    fn show_new_window(&mut self, cx: &mut Context<Self>) {
        if self.can_backup() && !self.prompt_open {
            self.show_auxiliary_window(WindowKind::NewBackup, None, cx);
        }
    }

    fn can_rename_profile(&self, name: &str) -> bool {
        self.loaded
            && !self.operation_pending()
            && !self.multi_select
            && self
                .snapshot
                .profiles
                .iter()
                .any(|profile| profile.key == name)
    }

    fn show_rename_window(&self, name: &str, window: &Window, cx: &mut Context<Self>) {
        if !self.can_rename_profile(name) {
            return;
        }
        let owner = cx.entity();
        let parent = window.window_handle();
        let kind = WindowKind::RenameProfile(name.to_owned());
        cx.defer(move |cx| {
            auxiliary_window::open_auxiliary_window_at(owner, kind, None, Some(parent), cx);
        });
    }

    fn rename_selected(&self, window: &Window, cx: &mut Context<Self>) {
        if let Some(name) = self.selected.as_deref() {
            self.show_rename_window(name, window, cx);
        }
    }

    fn move_selection(&mut self, direction: isize, cx: &mut Context<Self>) {
        if self.busy || self.prompt_open || self.snapshot.profiles.is_empty() {
            return;
        }
        let current = self
            .snapshot
            .profiles
            .iter()
            .position(|p| Some(&p.key) == self.selected.as_ref())
            .unwrap_or(0);
        let next = current
            .saturating_add_signed(direction)
            .min(self.snapshot.profiles.len() - 1);
        self.selected = Some(self.snapshot.profiles[next].key.clone());
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn toggle_checked(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        if !self.checked_profiles.remove(name) {
            self.checked_profiles.insert(name.to_string());
        }
        cx.notify();
    }

    fn render_profile(&self, profile: &Profile, cx: &mut Context<Self>) -> impl IntoElement {
        let key = profile.key.clone();
        let folder_key = key.clone();
        let checkbox_key = key.clone();
        let context_key = key.clone();
        let view = cx.entity().downgrade();
        let status = if profile.is_current {
            if profile.is_dirty {
                crate::tr!("view.in_use_differs_from_latest")
            } else {
                crate::tr!("history_window.in_use")
            }
        } else {
            profile
                .problem
                .as_deref()
                .unwrap_or(crate::tr!("view.ready_to_switch"))
        };
        let status_color = if profile.is_current {
            cx.theme().success
        } else if profile.problem.is_some() {
            cx.theme().warning
        } else {
            cx.theme().muted_foreground
        };
        div()
            .id(SharedString::from(format!("profile-row:{key}")))
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .min_w_0()
            .px_3()
            .py_0p5()
            .children(self.multi_select.then(|| {
                Checkbox::new(SharedString::from(format!("check-profile:{checkbox_key}")))
                    .checked(self.checked_profiles.contains(&checkbox_key))
                    .accessibility_label(crate::tr!("view.select_backup_directory"; arg0 = profile.name))
                    .disabled(self.operation_pending())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.toggle_checked(&checkbox_key, cx)),
                    )
            }))
            .child(
                Button::new(SharedString::from(format!("profile:{key}")))
                    .ghost()
                    .small()
                    .selected(if self.multi_select {
                        self.checked_profiles.contains(&key)
                    } else {
                        self.selected.as_ref() == Some(&key)
                    })
                    .flex_1()
                    .min_w_0()
                    .h_12()
                    .disabled(self.operation_pending())
                    .accessibility_label(crate::tr!("view.select_versions"; arg0 = profile.name, arg1 = profile.version_count, arg2 = status))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .w_full()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .w_full()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .font_semibold()
                                                    .truncate()
                                                    .when(profile.is_current, |this| {
                                                        this.text_color(cx.theme().success)
                                                    })
                                                    .child(profile.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .flex_shrink_0()
                                                    .child(crate::tr!("view.versions"; arg0 = profile.version_count)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .w_full()
                                            .child(format!(
                                                "{} · {}",
                                                profile.summary.provider, profile.summary.model
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .items_end()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(status_color)
                                            .child(status.to_string()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(profile.time.clone()),
                                    ),
                            ),
                    )
                    .tooltip(if self.multi_select {
                        crate::tr!("view.select_or_deselect_this_backup_directory")
                    } else {
                        crate::tr!("view.click_to_select_double_click_to_switch_to_the")
                    })
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if this.busy || this.prompt_open {
                            return;
                        }
                        if this.multi_select {
                            this.toggle_checked(&key, cx);
                            return;
                        }
                        this.selected = Some(key.clone());
                        window.focus(&this.list_focus, cx);
                        cx.notify();
                        if event.click_count() == 2 {
                            this.switch_selected(window, cx);
                        }
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("folder:{folder_key}")))
                    .ghost()
                    .icon(IconName::FolderOpen)
                    .accessibility_label(crate::tr!("view.open_the_backup_directory_for"; arg0 = profile.name))
                    .tooltip(crate::tr!("view.open_the_backup_directory_for"; arg0 = profile.name))
                    .disabled(self.operation_pending())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run(Operation::Open(folder_key.clone()), window, cx)
                    })),
            )
            .context_menu(move |menu, window, cx| {
                let Some(owner) = view.upgrade() else {
                    return menu;
                };
                let unavailable = owner.read(cx).operation_pending();
                let backup_disabled = !owner.read(cx).can_backup();
                let switch_disabled = !owner.read(cx).can_switch_profile(&context_key);
                let rename_disabled = !owner.read(cx).can_rename_profile(&context_key);
                let backup_owner = view.clone();
                let switch_owner = view.clone();
                let history_owner = view.clone();
                let folder_owner = view.clone();
                let rename_owner = view.clone();
                let delete_owner = view.clone();
                let backup = context_key.clone();
                let switch = context_key.clone();
                let history = context_key.clone();
                let folder = context_key.clone();
                let rename = context_key.clone();
                let delete = context_key.clone();
                let menu = menu.min_w(window.rem_size() * 10.);
                menu.item(
                    PopupMenuItem::new(crate::tr!("view.save_backup"))
                        .icon(IconName::Save)
                        .disabled(backup_disabled)
                        .on_click(move |_, window, cx| {
                            let _ = backup_owner.update(cx, |this, cx| {
                                this.request_backup(backup.clone(), window, cx)
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(crate::tr!("view.switch_profile"))
                        .icon(IconName::ArrowLeftRight)
                        .disabled(switch_disabled)
                        .on_click(move |_, window, cx| {
                            let _ = switch_owner
                                .update(cx, |this, cx| this.switch_to(&switch, window, cx));
                        }),
                )
                .item(
                    PopupMenuItem::new(crate::tr!("view.version_history"))
                        .icon(IconName::FolderClock)
                        .disabled(unavailable)
                        .on_click(move |_, _, cx| {
                            let _ = history_owner.update(cx, |this, cx| {
                                if !this.operation_pending() {
                                    this.show_auxiliary_window(
                                        WindowKind::Versions(history.clone()),
                                        None,
                                        cx,
                                    );
                                }
                            });
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(crate::tr!("view.rename_profile"))
                        .icon(IconName::FolderPen)
                        .disabled(rename_disabled)
                        .on_click(move |_, window, cx| {
                            let _ = rename_owner.update(cx, |this, cx| {
                                this.show_rename_window(&rename, window, cx)
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new(crate::tr!("view.open_directory"))
                        .icon(IconName::FolderOpen)
                        .disabled(unavailable)
                        .on_click(move |_, window, cx| {
                            let _ = folder_owner.update(cx, |this, cx| {
                                this.run(Operation::Open(folder.clone()), window, cx)
                            });
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(crate::tr!("view.delete_backups"))
                        .icon(IconName::Trash)
                        .disabled(unavailable)
                        .on_click(move |_, window, cx| {
                            let _ = delete_owner.update(cx, |this, cx| {
                                this.confirm_delete_profiles(vec![delete.clone()], window, cx)
                            });
                        }),
                )
            })
    }
}

impl Switcher {
    fn render_profiles_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let selected = if self.multi_select {
            None
        } else {
            self.selected_profile()
        };
        let switch_disabled = self.operation_pending()
            || !self.loaded
            || selected.is_none_or(|p| p.problem.is_some() || (p.is_current && !p.is_dirty));
        let backup_disabled = !self.can_backup() || selected.is_none();
        let problem = selected.and_then(|p| p.problem.clone());
        let current = if !self.loaded {
            crate::tr!("view.configuration_not_loaded").into()
        } else if !self.snapshot.has_config {
            if self.store.is_antigravity() {
                crate::tr!("ag.missing")
            } else {
                crate::tr!("view.no_config_toml_yet")
            }
            .into()
        } else {
            crate::tr!("view.current"; arg0 = self.snapshot.current_name)
        };
        let current_detail = if self.snapshot.has_config {
            format!(
                "{} · {}",
                self.snapshot.current.provider, self.snapshot.current.model
            )
        } else {
            if self.store.is_antigravity() {
                crate::tr!("ag.create")
            } else {
                crate::tr!("view.create_a_configuration_in_codex_then_create_a_backup")
            }
            .into()
        };
        let count = self.snapshot.profiles.len();
        let entity = cx.entity();
        div()
            .id("profiles-panel")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .max_w_56()
                                    .gap_0p5()
                                    .child(div().font_semibold().truncate().child(current))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .truncate()
                                            .child(current_detail),
                                    ),
                            )
                            .child(
                                Button::new("edit-current-config")
                                    .outline()
                                    .icon(IconName::FilePen)
                                    .tooltip(if self.store.is_antigravity(){crate::tr!("ag.edit")}else{crate::tr!("view.edit_the_current_config_toml")})
                                    .flex_shrink_0()
                                    .disabled(
                                        self.operation_pending()
                                            || !self.loaded
                                            || (!self.snapshot.has_config && !self.store.is_antigravity()),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if !this.prompt_open {
                                            this.open_config_window(window, cx);
                                        }
                                    })),
                            )
                            .child(
                                Button::new("open-current-config-directory")
                                    .outline()
                                    .icon(IconName::FolderOpen)
                                    .flex_shrink_0()
                                    .accessibility_label(crate::tr!("view.open_the_directory_containing_config_toml"))
                                    .tooltip(crate::tr!("view.open_the_directory_containing_config_toml"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_config_directory(cx)
                                    })),
                            )
                            .child(div().flex_1()),
                    )
                    .children(self.snapshot.warning.clone().map(|warning| {
                        div().text_xs().text_color(cx.theme().danger).child(warning)
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .font_semibold()
                            .flex_1()
                            .child(crate::tr!("view.profiles"; count = count)),
                    )
                    .child(
                        Button::new("multi-select")
                            .outline()
                            .small()
                            .label(if self.multi_select {
                                crate::tr!("view.done")
                            } else {
                                crate::tr!("view.select")
                            })
                            .selected(self.multi_select)
                            .disabled(
                                self.operation_pending() || (!self.multi_select && count == 0),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.multi_select = !this.multi_select;
                                this.checked_profiles.clear();
                                cx.notify();
                            })),
                    )
                    .children(self.multi_select.then(|| {
                        Button::new("select-all-profiles")
                            .ghost()
                            .small()
                            .label(crate::tr!("view.select_all"))
                            .disabled(
                                self.operation_pending()
                                    || count == 0
                                    || self.checked_profiles.len() == count,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.checked_profiles = this
                                    .snapshot
                                    .profiles
                                    .iter()
                                    .map(|p| p.key.clone())
                                    .collect();
                                cx.notify();
                            }))
                    }))
                    .children(self.multi_select.then(|| {
                        Button::new("deselect-all-profiles")
                            .ghost()
                            .small()
                            .label(crate::tr!("view.deselect_all"))
                            .disabled(self.operation_pending() || self.checked_profiles.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.checked_profiles.clear();
                                cx.notify();
                            }))
                    }))
                    .child(self.render_sort_menu(cx))
                    .child(
                        Button::new("rename-selected-profile")
                            .outline()
                            .small()
                            .icon(IconName::FolderPen)
                            .accessibility_label(crate::tr!("auxiliary_window.rename_profile"))
                            .tooltip(crate::tr!("view.rename_profile_shortcut"))
                            .disabled(selected.is_none_or(|profile| !self.can_rename_profile(&profile.key)))
                            .on_click(cx.listener(|this, _, window, cx| this.rename_selected(window, cx))),
                    )
                    .child(
                        Button::new("new-backup")
                            .outline()
                            .small()
                            .tooltip(crate::tr!("view.new_backup"))
                            .icon(IconName::Plus)
                            .disabled(!self.can_backup())
                            .on_click(cx.listener(|this, _, _, cx| this.show_new_window(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .track_focus(&self.list_focus)
                    .key_context("Profiles")
                    .on_action(
                        cx.listener(|this, _: &PreviousProfile, _, cx| this.move_selection(-1, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &NextProfile, _, cx| this.move_selection(1, cx)),
                    )
                    .on_action(cx.listener(|this, _: &SwitchProfile, window, cx| {
                        this.switch_selected(window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &RenameProfile, window, cx| {
                        this.rename_selected(window, cx);
                    }))
                    .child(if count == 0 {
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .p_4()
                            .child(div().font_semibold().child(if self.busy {
                                crate::tr!("view.loading_configuration")
                            } else {
                                crate::tr!("view.no_profile_directories_yet")
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(crate::tr!("view.choose_new_backup_to_name_and_save_the_current")),
                            )
                            .into_any_element()
                    } else {
                        uniform_list("profiles", count, move |range, _, cx| {
                            entity.update(cx, |this, cx| {
                                range
                                    .map(|ix| {
                                        this.render_profile(&this.snapshot.profiles[ix], cx)
                                            .into_any_element()
                                    })
                                    .collect()
                            })
                        })
                        .track_scroll(&self.scroll)
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .into_any_element()
                    })
                    .child(Scrollbar::vertical(&self.scroll).viewport_from_layout()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(border)
                    .children(problem.map(|problem| {
                        div()
                            .text_xs()
                            .text_color(cx.theme().warning)
                            .child(problem)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .w_full()
                            .child(
                                Button::new("backup")
                                    .outline()
                                    .icon(IconName::Save)
                                    .label(crate::tr!("settings_window.back_up"))
                                    .tooltip(crate::tr!("view.save_the_current_configuration_to_the_selected_profile_directory"))
                                    .disabled(backup_disabled)
                                    .tooltip(if cfg!(target_os = "macos") {
                                        crate::tr!("view.save_the_current_files_to_the_selected_profile_directory")
                                    } else {
                                        crate::tr!("view.save_the_current_files_to_the_selected_profile_directory_2")
                                    })
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.backup(window, cx)),
                                    ),
                            )
                            .child(
                                Button::new("switch")
                                    .primary()
                                    .icon(IconName::ArrowLeftRight)
                                    .label(crate::tr!("view.switch"))
                                    .tooltip(crate::tr!("view.switch_to_the_latest_version_and_automatically_back_up"))
                                    .disabled(switch_disabled)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.switch_selected(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("versions")
                                    .outline()
                                    .icon(IconName::FolderClock)
                                    .label(crate::tr!("view.history"))
                                    .tooltip(crate::tr!("view.open_version_history"))
                                    .disabled(
                                        self.operation_pending()
                                            || !self.loaded
                                            || selected.is_none(),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(name) = this.selected.clone() {
                                            this.show_auxiliary_window(
                                                WindowKind::Versions(name),
                                                None,
                                                cx,
                                            );
                                        }
                                    })),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new("delete-profile")
                                    .danger()
                                    .small()
                                    .icon(IconName::Trash)
                                    .label(if self.multi_select {
                                        crate::tr!("view.delete"; arg0 = self.checked_profiles.len())
                                    } else {
                                        crate::tr!("view.delete_2").into()
                                    })
                                    .tooltip(crate::tr!("view.delete_the_selected_profile_directories_and_all_their_versions"))
                                    .disabled(
                                        self.operation_pending()
                                            || !self.loaded
                                            || self.deletion_targets().is_empty(),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_delete_profiles(
                                            this.deletion_targets(),
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
    }
}

impl Render for Switcher {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selection_status = match self.main_panel {
            MainPanel::Themes => self.theme_selection_status(),
            MainPanel::Profiles if self.multi_select => {
                crate::tr!("view.profile_directories_selected"; arg0 = self.checked_profiles.len())
            }
            MainPanel::Profiles => self.selected_profile().map_or_else(
                || crate::tr!("view.select_a_directory_or_create_a_backup").into(),
                |profile| crate::tr!("view.save_to"; arg0 = profile.name),
            ),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .text_sm()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .key_context("Switcher")
            .on_action(cx.listener(|this, _: &Refresh, window, cx| {
                if !this.prompt_open {
                    if this.store.is_antigravity() {
                        this.refresh_profiles(cx)
                    } else {
                        this.refresh_current_panel(window, cx);
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &SaveBackup, window, cx| {
                if this.main_panel == MainPanel::Profiles {
                    this.backup(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewBackup, _, cx| {
                if this.main_panel == MainPanel::Profiles {
                    this.show_new_window(cx);
                }
            }))
            .when(!self.store.is_antigravity(), |element| {
                element.child(self.render_header(cx))
            })
            .child(match self.main_panel {
                MainPanel::Profiles => self.render_profiles_panel(cx).into_any_element(),
                MainPanel::Themes => self.render_theme_panel(cx).into_any_element(),
            })
            .child(
                div()
                    .id("feedback")
                    .flex()
                    .items_center()
                    .gap_2()
                    .role(Role::Status)
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(if self.is_error {
                        cx.theme().danger
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(div().flex_1().min_w_0().child(self.message.clone()))
                    .children(self.video_apply.as_ref().map(|control| {
                        Button::new("cancel-video-apply")
                            .outline()
                            .small()
                            .label(crate::tr!("media.cancel_apply"))
                            .disabled(control.cancelled())
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_video_apply(cx)))
                    }))
                    .child({
                        let detail = selection_status.clone();
                        div()
                            .id("selection-status")
                            .min_w_0()
                            .max_w(relative(0.45))
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(detail.clone())
                                    .build(window, cx)
                            })
                            .child(selection_status)
                    }),
            )
    }
}
