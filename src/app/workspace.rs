use super::app_assets::{ANTIGRAVITY_ICON, CODEX_ICON};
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
    antigravity_focus: FocusHandle,
    _codex_observer: Subscription,
}

impl Workspace {
    pub(crate) fn new(codex: Entity<Switcher>, cx: &mut Context<Self>) -> Self {
        let mut controls = Self::control_state(codex.read(cx));
        let codex_observer = cx.observe(&codex, move |_, codex, cx| {
            let next = Self::control_state(codex.read(cx));
            if controls != next {
                controls = next;
                cx.notify();
            }
        });
        Self {
            selected: Target::Codex,
            codex,
            antigravity_focus: cx.focus_handle().tab_stop(true),
            _codex_observer: codex_observer,
        }
    }

    pub(crate) fn codex(&self) -> &Entity<Switcher> {
        &self.codex
    }

    pub(crate) fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.selected {
            Target::Codex => self.codex.read(cx).main_focus(),
            Target::Antigravity => self.antigravity_focus.clone(),
        }
    }

    fn control_state(codex: &Switcher) -> (bool, bool, bool, bool) {
        (
            codex.operation_pending(),
            codex.settings_available(),
            codex.can_toggle_global_mute(),
            codex.theme_snapshot().global_muted,
        )
    }

    fn sidebar_actions(&self, cx: &App) -> impl IntoElement + use<> {
        let codex = self.codex.read(cx);
        let muted = codex.theme_snapshot().global_muted;
        let mute_label = if muted {
            crate::tr!("workspace.unmute_wallpapers")
        } else {
            crate::tr!("workspace.mute_wallpapers")
        };
        let settings_label = crate::tr!("shell.settings");
        let mute_owner = self.codex.downgrade();
        let settings_owner = self.codex.downgrade();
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
                .disabled(!codex.can_toggle_global_mute())
                .on_click(move |_, _, cx| {
                    let _ = mute_owner.update(cx, Switcher::toggle_global_mute);
                }),
            )
            .child(
                sidebar_action("workspace-settings", IconName::Settings, settings_label)
                    .disabled(!codex.settings_available())
                    .on_click(move |_, _, cx| {
                        let _ = settings_owner.update(cx, Switcher::show_settings);
                    }),
            )
    }

    fn select_target(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != target
            && !self.codex.read(cx).operation_pending()
            && !window.has_active_dialog(cx)
        {
            self.selected = target;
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
            .disabled(self.codex.read(cx).operation_pending())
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
            Target::Antigravity => {
                crate::antigravity::panel(&self.antigravity_focus, cx).into_any_element()
            }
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
