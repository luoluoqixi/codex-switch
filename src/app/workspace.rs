use super::app_assets::{ANTIGRAVITY_ICON, CODEX_ICON};
use crate::media_library::ui::transport::{self, VolumeControlProps};
use crate::persistence::settings::{Settings, StartupPage, StartupPreferences};
use crate::targets::antigravity::AntigravityPanel;
use crate::targets::codex::view::Switcher;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Selectable, StyledExt, WindowExt,
    button::{Button, ButtonVariants},
    menu::{ContextMenuExt, PopupMenuItem},
    slider::{SliderEvent, SliderState},
    tab::Tab,
};
use gpui_kit::*;
use std::time::Duration;

/// Reusable inner-tab builder that attaches a right-click "Set as default tab"
/// context menu for any target panel (Codex, Antigravity, or future apps).
#[allow(clippy::too_many_arguments)]
pub(crate) fn default_tab_item(
    id: &'static str,
    label: &'static str,
    codex: WeakEntity<Switcher>,
    disabled: bool,
    prompt_open: bool,
    is_default: impl Fn(&Settings) -> bool + 'static,
    save_default: impl Fn(&mut Switcher, &mut Context<Switcher>) -> anyhow::Result<()> + 'static,
    on_saved: impl Fn(anyhow::Result<()>, &mut App) + 'static,
) -> Tab {
    let is_default = std::rc::Rc::new(is_default);
    let save_default = std::rc::Rc::new(save_default);
    let on_saved = std::rc::Rc::new(on_saved);
    Tab::new()
        .label(label)
        .disabled(prompt_open)
        .children((!disabled).then(|| {
            div()
                .absolute()
                .inset_0()
                .child(div().id(id).size_full().context_menu(move |menu, _, cx| {
                    let selected = codex
                        .upgrade()
                        .is_some_and(|owner| is_default(&owner.read(cx).current_settings()));
                    let codex = codex.clone();
                    let save_default = std::rc::Rc::clone(&save_default);
                    let on_saved = std::rc::Rc::clone(&on_saved);
                    menu.item(
                        PopupMenuItem::new(crate::tr!("view.set_default_tab"))
                            .checked(selected)
                            .disabled(selected)
                            .on_click(move |_, _, cx| {
                                let Some(owner) = codex.upgrade() else {
                                    return;
                                };
                                if owner.read(cx).operation_pending() {
                                    return;
                                }
                                let result = owner.update(cx, |this, cx| save_default(this, cx));
                                on_saved(result, cx);
                            }),
                    )
                }))
        }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Codex,
    Antigravity,
}

impl Target {
    const ALL: [Self; 2] = [Self::Codex, Self::Antigravity];

    fn icon_asset(self) -> &'static str {
        match self {
            Self::Codex => CODEX_ICON,
            Self::Antigravity => ANTIGRAVITY_ICON,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
        }
    }

    fn startup_page(self) -> StartupPage {
        match self {
            Self::Codex => StartupPage::Codex,
            Self::Antigravity => StartupPage::Antigravity,
        }
    }

    fn startup_menu_id(self) -> &'static str {
        match self {
            Self::Codex => "codex-startup-menu",
            Self::Antigravity => "antigravity-startup-menu",
        }
    }
}

pub(crate) struct Workspace {
    selected: Target,
    codex: Entity<Switcher>,
    antigravity: Entity<AntigravityPanel>,
    settings_window: Option<AnyWindowHandle>,
    global_volume_slider: Entity<SliderState>,
    global_volume_focus: FocusHandle,
    global_volume_adjusting: bool,
    global_volume_dirty: bool,
    global_volume_saving: bool,
    global_volume_synced: bool,
    global_volume_debounce: Option<Task<()>>,
    _observers: Vec<Subscription>,
}

impl Workspace {
    pub(crate) fn new(
        codex: Entity<Switcher>,
        startup: StartupPreferences,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected = match startup.startup_page {
            StartupPage::Antigravity => Target::Antigravity,
            StartupPage::Codex => Target::Codex,
        };
        let codex_weak = codex.downgrade();
        let antigravity =
            cx.new(|cx| AntigravityPanel::new(codex_weak, startup.antigravity_default_tab, cx));
        if selected == Target::Antigravity {
            antigravity.update(cx, |panel, cx| panel.refresh_status(cx));
        }
        let initial_global_volume = codex.read(cx).theme_snapshot().global_volume;
        let global_volume_slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(f32::from(initial_global_volume))
        });
        let volume_sub =
            cx.subscribe(
                &global_volume_slider,
                |this, _, event: &SliderEvent, cx| match event {
                    SliderEvent::Change(_) => {
                        this.global_volume_debounce = None;
                        this.global_volume_dirty = true;
                        this.global_volume_adjusting = true;
                        cx.notify();
                    }
                    SliderEvent::Release(_) => {
                        this.global_volume_adjusting = false;
                        this.flush_global_volume(cx);
                    }
                },
            );
        let mut codex_controls = Self::codex_control_state(codex.read(cx));
        let mut antigravity_sync = Self::antigravity_sync_state(codex.read(cx));
        let antigravity_for_sync = antigravity.clone();
        let codex_observer = cx.observe(&codex, move |this, codex, cx| {
            let codex_ref = codex.read(cx);
            let next = Self::codex_control_state(codex_ref);
            let next_ag = Self::antigravity_sync_state(codex_ref);
            if antigravity_sync != next_ag {
                antigravity_sync = next_ag;
                antigravity_for_sync.update(cx, |panel, cx| panel.sync_settings_from_codex(cx));
            }
            if codex_controls != next {
                if !next.0 && this.global_volume_saving {
                    this.global_volume_saving = false;
                    this.global_volume_synced = false;
                }
                if codex_controls.4 != next.4 {
                    this.global_volume_synced = false;
                }
                codex_controls = next;
                cx.notify();
            }
        });
        let mut antigravity_busy = antigravity.read(cx).operation_pending();
        let antigravity_observer = cx.observe(&antigravity, move |_, panel, cx| {
            let next = panel.read(cx).operation_pending();
            if antigravity_busy != next {
                antigravity_busy = next;
                cx.notify();
            }
        });
        Self {
            selected,
            codex,
            antigravity,
            settings_window: None,
            global_volume_slider,
            global_volume_focus: cx.focus_handle().tab_stop(true),
            global_volume_adjusting: false,
            global_volume_dirty: false,
            global_volume_saving: false,
            global_volume_synced: true,
            global_volume_debounce: None,
            _observers: vec![codex_observer, antigravity_observer, volume_sub],
        }
    }

    pub(crate) fn codex(&self) -> &Entity<Switcher> {
        &self.codex
    }

    pub(crate) fn antigravity(&self) -> &Entity<AntigravityPanel> {
        &self.antigravity
    }

    pub(crate) fn settings_window(&self) -> Option<AnyWindowHandle> {
        self.settings_window
    }

    pub(crate) fn set_settings_window(&mut self, handle: Option<AnyWindowHandle>) {
        self.settings_window = handle;
    }

    pub(crate) fn clear_settings_window(&mut self, handle: AnyWindowHandle) {
        if self.settings_window == Some(handle) {
            self.settings_window = None;
        }
    }

    pub(crate) fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.selected {
            Target::Codex => self.codex.read(cx).main_focus(),
            Target::Antigravity => self.antigravity.read(cx).focus_handle(),
        }
    }

    pub(crate) fn any_operation_pending(&self, cx: &App) -> bool {
        self.codex.read(cx).operation_pending() || self.antigravity.read(cx).operation_pending()
    }

    pub(crate) fn settings_available(&self, cx: &App) -> bool {
        self.codex.read(cx).settings_available() && !self.antigravity.read(cx).operation_pending()
    }

    pub(crate) fn can_toggle_global_mute(&self, cx: &App) -> bool {
        self.codex.read(cx).can_toggle_global_mute()
            && !self.antigravity.read(cx).operation_pending()
    }

    pub(crate) fn global_muted(&self, cx: &App) -> bool {
        self.codex.read(cx).theme_snapshot().global_muted
    }

    pub(crate) fn global_volume(&self, cx: &App) -> u8 {
        self.codex.read(cx).theme_snapshot().global_volume
    }

    fn flush_global_volume(&mut self, cx: &mut Context<Self>) {
        if self.global_volume_adjusting || self.global_volume_debounce.is_some() {
            return;
        }
        let volume = self.global_volume_slider.read(cx).value().start().round() as u8;
        self.global_volume_dirty = false;
        if volume != self.global_volume(cx) {
            if self.can_toggle_global_mute(cx) {
                self.global_volume_saving = true;
                let codex = self.codex.clone();
                codex.update(cx, |codex, cx| codex.set_global_volume(volume, cx));
            } else {
                self.global_volume_synced = false;
                cx.notify();
            }
        }
    }

    fn step_global_volume(
        &mut self,
        delta: i8,
        debounce: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_toggle_global_mute(cx) {
            return;
        }
        let current = self.global_volume_slider.read(cx).value().start().round() as u8;
        let volume = current.saturating_add_signed(delta).min(100);
        if volume != current {
            self.global_volume_slider.update(cx, |slider, cx| {
                slider.set_value(f32::from(volume), window, cx)
            });
            self.global_volume_dirty = true;
            cx.notify();
        }
        if !self.global_volume_dirty {
            return;
        }
        self.global_volume_debounce = None;
        if debounce {
            self.global_volume_debounce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.global_volume_debounce = None;
                    this.flush_global_volume(cx);
                });
            }));
        } else {
            self.flush_global_volume(cx);
        }
    }

    pub(crate) fn exit_on_close(&self, cx: &App) -> bool {
        self.codex.read(cx).exit_on_close()
    }

    pub(crate) fn exit_needs_confirmation(&self, cx: &App) -> bool {
        self.codex.read(cx).exit_needs_confirmation(cx)
    }

    pub(crate) fn show_settings(workspace: &Entity<Self>, cx: &mut App) {
        if !workspace.read(cx).settings_available(cx) {
            return;
        }
        crate::app::settings_window::open(workspace.clone(), cx);
    }

    pub(crate) fn toggle_global_mute(workspace: &Entity<Self>, cx: &mut App) {
        if !workspace.read(cx).can_toggle_global_mute(cx) {
            return;
        }
        let codex = workspace.read(cx).codex.clone();
        codex.update(cx, Switcher::toggle_global_mute);
    }

    pub(crate) fn request_exit(workspace: &Entity<Self>, window: &mut Window, cx: &mut App) {
        if workspace.read(cx).any_operation_pending(cx) {
            return;
        }
        let codex = workspace.read(cx).codex.clone();
        codex.update(cx, |codex, cx| codex.request_exit(window, cx));
    }

    pub(crate) fn shutdown_and_quit(workspace: &Entity<Self>, cx: &mut App) {
        if workspace.read(cx).any_operation_pending(cx) {
            return;
        }
        let codex = workspace.read(cx).codex.clone();
        codex.update(cx, Switcher::shutdown_and_quit);
    }

    pub(crate) fn report_shell_notice(workspace: &Entity<Self>, message: String, cx: &mut App) {
        let (selected, codex, antigravity) = {
            let view = workspace.read(cx);
            (view.selected, view.codex.clone(), view.antigravity.clone())
        };
        match selected {
            Target::Codex => codex.update(cx, |codex, cx| codex.report_shell_notice(message, cx)),
            Target::Antigravity => {
                antigravity.update(cx, |panel, cx| panel.report_shell_notice(message, cx))
            }
        }
    }

    pub(crate) fn report_shell_error(workspace: &Entity<Self>, message: String, cx: &mut App) {
        let (selected, codex, antigravity) = {
            let view = workspace.read(cx);
            (view.selected, view.codex.clone(), view.antigravity.clone())
        };
        match selected {
            Target::Codex => codex.update(cx, |codex, cx| codex.report_shell_error(message, cx)),
            Target::Antigravity => {
                antigravity.update(cx, |panel, cx| panel.report_shell_error(message, cx))
            }
        }
    }

    fn codex_control_state(codex: &Switcher) -> (bool, bool, bool, bool, u8) {
        (
            codex.operation_pending(),
            codex.settings_available(),
            codex.can_toggle_global_mute(),
            codex.theme_snapshot().global_muted,
            codex.theme_snapshot().global_volume,
        )
    }

    fn antigravity_sync_state(codex: &Switcher) -> AntigravitySyncState {
        let settings = codex.current_settings();
        AntigravitySyncState {
            loaded: codex.is_loaded(),
            themes_loaded: codex.themes_loaded(),
            antigravity_app_path: settings.antigravity_app_path,
            antigravity_localization_enabled: settings.antigravity_localization_enabled,
            antigravity_keep_english_labels: settings.antigravity_keep_english_labels,
            global_muted: codex.theme_snapshot().global_muted,
            global_volume: codex.theme_snapshot().global_volume,
            antigravity_settings_theme: settings.antigravity_settings_theme,
            background_playback: settings.background_playback,
            wallpaper_performance: settings.wallpaper_performance,
            theme_directory: settings.theme_directory,
            theme_image_directory: settings.theme_image_directory,
            theme_video_directory: settings.theme_video_directory,
            wallpaper_engine_directory: settings.wallpaper_engine_directory,
            media_sources: codex.media_sources_map(),
            catalog_version: codex.theme_catalog_version(),
        }
    }

    fn sidebar_actions(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let muted = self.global_muted(cx);
        let disabled = !self.can_toggle_global_mute(cx);
        let settings_label = crate::tr!("shell.settings");
        let mute_workspace = cx.entity().downgrade();
        let step_workspace = cx.entity().downgrade();
        let settings_workspace = cx.entity().downgrade();
        div()
            .v_flex()
            .gap_1()
            .child(transport::render_volume_popover(
                VolumeControlProps {
                    id_prefix: "global-",
                    trigger_id: Some("wallpaper-mute"),
                    slider: &self.global_volume_slider,
                    focus: &self.global_volume_focus,
                    anchor: Anchor::LeftCenter,
                    muted,
                    disabled,
                    wheel_enabled: (!disabled || self.global_volume_saving)
                        && !self.global_volume_adjusting,
                    compact: false,
                    mute_label: Some(crate::tr!("workspace.mute_wallpapers")),
                    unmute_label: Some(crate::tr!("workspace.unmute_wallpapers")),
                },
                move |_, cx| {
                    if let Some(workspace) = mute_workspace.upgrade() {
                        Self::toggle_global_mute(&workspace, cx);
                    }
                },
                move |step, debounce, window, cx| {
                    let _ = step_workspace.update(cx, |this, cx| {
                        this.step_global_volume(step, debounce, window, cx);
                    });
                },
                cx,
            ))
            .child(
                sidebar_action("workspace-settings", IconName::Settings, settings_label)
                    .disabled(!self.settings_available(cx))
                    .on_click(move |_, _, cx| {
                        if let Some(workspace) = settings_workspace.upgrade() {
                            Self::show_settings(&workspace, cx);
                        }
                    }),
            )
    }

    fn select_target(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != target
            && !self.any_operation_pending(cx)
            && !window.has_active_dialog(cx)
        {
            self.selected = target;
            if target == Target::Antigravity {
                self.antigravity
                    .update(cx, |panel, cx| panel.refresh_status(cx));
            }
            self.focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    fn target_button(&self, target: Target, cx: &Context<Self>) -> AnyElement {
        let page = target.startup_page();
        let codex = self.codex.downgrade();
        let workspace = cx.entity().downgrade();
        let button = Button::new(target.label())
            .ghost()
            .size_8()
            .px_0()
            .accessibility_label(target.label())
            .selected(self.selected == target)
            .disabled(self.any_operation_pending(cx))
            .tooltip(target.label())
            .child(
                img(target.icon_asset())
                    .size_8()
                    .object_fit(ObjectFit::Contain),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_target(target, window, cx);
            }));
        let wrapper = div().id(target.startup_menu_id()).child(button);
        if self.settings_available(cx) {
            wrapper
                .context_menu(move |menu, _, cx| {
                    let selected = codex.upgrade().is_some_and(|owner| {
                        owner.read(cx).current_settings().startup_page == page
                    });
                    let codex = codex.clone();
                    let workspace = workspace.clone();
                    menu.item(
                        PopupMenuItem::new(crate::tr!("view.set_startup_page"))
                            .checked(selected)
                            .disabled(selected)
                            .on_click(move |_, _, cx| {
                                let Some(owner) = codex.upgrade() else {
                                    return;
                                };
                                if owner.read(cx).operation_pending() {
                                    return;
                                }
                                let result =
                                    owner.update(cx, |this, cx| this.save_startup_page(page, cx));
                                if let Some(workspace) = workspace.upgrade() {
                                    match result {
                                        Ok(()) => Self::report_shell_notice(
                                            &workspace,
                                            crate::tr!("store.settings_saved").into(),
                                            cx,
                                        ),
                                        Err(error) => Self::report_shell_error(
                                            &workspace,
                                            format!("{error:#}"),
                                            cx,
                                        ),
                                    }
                                }
                            }),
                    )
                })
                .into_any_element()
        } else {
            wrapper.into_any_element()
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.global_volume_synced
            && !self.global_volume_adjusting
            && !self.global_volume_dirty
            && !self.global_volume_saving
        {
            self.global_volume_synced = true;
            let volume = self.global_volume(cx);
            self.global_volume_slider.update(cx, |slider, cx| {
                slider.set_value(f32::from(volume), window, cx)
            });
        }
        let sidebar = div()
            .id("workspace-targets")
            .test_support()
            .v_flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .p_2()
            .bg(cx.theme().tokens.sidebar)
            .text_color(cx.theme().sidebar_foreground)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .child(
                div()
                    .v_flex()
                    .children(Target::ALL.map(|target| self.target_button(target, cx))),
            )
            .child(self.sidebar_actions(cx));
        let panel = match self.selected {
            Target::Codex => self.codex.clone().into_any_element(),
            Target::Antigravity => self.antigravity.clone().into_any_element(),
        };
        div()
            .v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                crate::app::window::window_chrome::title_bar(crate::app_title()).on_close_window(
                    |_, window, cx| crate::app::shell::request_main_close(window, cx),
                ),
            )
            .child(
                div()
                    .h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .child(sidebar)
                    .child(div().v_flex().min_w_0().min_h_0().flex_1().child(panel)),
            )
    }
}

#[derive(PartialEq, Eq)]
struct AntigravitySyncState {
    loaded: bool,
    themes_loaded: bool,
    antigravity_app_path: String,
    antigravity_localization_enabled: bool,
    antigravity_keep_english_labels: bool,
    global_muted: bool,
    global_volume: u8,
    antigravity_settings_theme: bool,
    background_playback: bool,
    wallpaper_performance: crate::media_library::quality::WallpaperPerformance,
    theme_directory: String,
    theme_image_directory: String,
    theme_video_directory: String,
    wallpaper_engine_directory: String,
    media_sources: std::collections::BTreeMap<String, Vec<std::path::PathBuf>>,
    catalog_version: u64,
}

fn sidebar_action(id: &'static str, icon: IconName, label: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .icon(icon)
        .accessibility_label(label)
        .tooltip(label)
}
