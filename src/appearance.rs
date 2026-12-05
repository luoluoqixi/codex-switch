use gpui_kit::component::{ActiveTheme, Theme, ThemeMode};
use gpui_kit::{App, Global, Window, WindowAppearance};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Global for Appearance {}

impl Appearance {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub(crate) fn from_code(code: &str) -> Self {
        match code {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }

    fn theme_mode(self, system: WindowAppearance) -> ThemeMode {
        match self {
            Self::System => system.into(),
            Self::Light => ThemeMode::Light,
            Self::Dark => ThemeMode::Dark,
        }
    }
}

pub(crate) fn apply(appearance: Appearance, cx: &mut App) {
    cx.set_global(appearance);
    set_theme(appearance.theme_mode(cx.window_appearance()), cx);
}

pub(crate) fn watch(window: &mut Window, cx: &mut App) {
    sync_window(window, cx);
    // The window owns the observer and drops it when the window closes.
    window.observe_window_appearance(sync_window).detach();
}

fn sync_window(window: &mut Window, cx: &mut App) {
    if cx.try_global::<Appearance>() == Some(&Appearance::System) {
        set_theme(Appearance::System.theme_mode(window.appearance()), cx);
    }
}

fn set_theme(mode: ThemeMode, cx: &mut App) {
    if cx.theme().mode != mode {
        Theme::change(mode, None, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_appearance_and_explicit_modes_resolve_independently() {
        for (system, expected) in [
            (WindowAppearance::Light, ThemeMode::Light),
            (WindowAppearance::Dark, ThemeMode::Dark),
            (WindowAppearance::VibrantDark, ThemeMode::Dark),
        ] {
            assert_eq!(Appearance::System.theme_mode(system), expected);
            assert_eq!(Appearance::Light.theme_mode(system), ThemeMode::Light);
            assert_eq!(Appearance::Dark.theme_mode(system), ThemeMode::Dark);
        }
    }
}
