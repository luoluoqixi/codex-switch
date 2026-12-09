use super::app_assets::{ANTIGRAVITY_ICON, CODEX_ICON};
use crate::antigravity::AntigravityPanel;
use crate::codex::view::Switcher;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Selectable, StyledExt, WindowExt,
    button::{Button, ButtonVariants},
};
use gpui_kit::*;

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
}

pub(crate) struct Workspace {
    selected: Target,
    codex: Entity<Switcher>,
    antigravity: Entity<AntigravityPanel>,
    settings_window: Option<AnyWindowHandle>,
    _observers: Vec<Subscription>,
}

impl Workspace {
    pub(crate) fn new(codex: Entity<Switcher>, cx: &mut Context<Self>) -> Self {
        let codex_weak = codex.downgrade();
        let antigravity = cx.new(|cx| AntigravityPanel::new(codex_weak, cx));
        let mut codex_controls = Self::codex_control_state(codex.read(cx));
        let codex_observer = cx.observe(&codex, move |_, codex, cx| {
            let next = Self::codex_control_state(codex.read(cx));
            if codex_controls != next {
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
            selected: Target::Codex,
            codex,
            antigravity,
            settings_window: None,
            _observers: vec![codex_observer, antigravity_observer],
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

    fn codex_control_state(codex: &Switcher) -> (bool, bool, bool, bool) {
        (
            codex.operation_pending(),
            codex.settings_available(),
            codex.can_toggle_global_mute(),
            codex.theme_snapshot().global_muted,
        )
    }

    fn sidebar_actions(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let muted = self.global_muted(cx);
        let mute_label = if muted {
            crate::tr!("workspace.unmute_wallpapers")
        } else {
            crate::tr!("workspace.mute_wallpapers")
        };
        let settings_label = crate::tr!("shell.settings");
        let mute_workspace = cx.entity().downgrade();
        let settings_workspace = cx.entity().downgrade();
        div()
            .v_flex()
            .gap_1()
            .child(
                sidebar_action(
                    "wallpaper-mute",
                    if muted {
                        IconName::VolumeX
                    } else {
                        IconName::Volume2
                    },
                    mute_label,
                )
                .disabled(!self.can_toggle_global_mute(cx))
                .on_click(move |_, _, cx| {
                    if let Some(workspace) = mute_workspace.upgrade() {
                        Self::toggle_global_mute(&workspace, cx);
                    }
                }),
            )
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

    fn target_button(&self, target: Target, cx: &Context<Self>) -> Button {
        Button::new(target.label())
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
            }))
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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

fn sidebar_action(id: &'static str, icon: IconName, label: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .icon(icon)
        .accessibility_label(label)
        .tooltip(label)
}
