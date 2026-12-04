use gpui_kit::{App, Global};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum AnimationEffects {
    #[default]
    System,
    Enabled,
    Disabled,
}

impl AnimationEffects {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
        }
    }

    pub(crate) fn from_code(code: &str) -> Self {
        match code {
            "enabled" => Self::Enabled,
            "disabled" => Self::Disabled,
            _ => Self::System,
        }
    }

    fn reduce_motion(self, system: bool) -> bool {
        match self {
            Self::System => system,
            Self::Enabled => false,
            Self::Disabled => true,
        }
    }
}

struct SystemMotion(bool);
impl Global for SystemMotion {}

/// Call after Kit initialization, before opening the first application window.
pub(crate) fn apply(effects: AnimationEffects, cx: &mut App) {
    // Base re-reads the OS preference only while the flag still matches its
    // last reading. Restore that value before releasing an explicit override.
    let system = cx
        .try_global::<SystemMotion>()
        .map_or_else(|| cx.reduce_motion(), |state| state.0);
    cx.set_reduce_motion(system);
    gpui_kit::base::apply_system_reduce_motion(cx);
    let system = cx.reduce_motion();
    cx.set_global(SystemMotion(system));
    cx.set_reduce_motion(effects.reduce_motion(system));
}

#[cfg(test)]
mod tests {
    use super::AnimationEffects;

    #[test]
    fn unknown_and_missing_preferences_follow_the_system() {
        assert_eq!(AnimationEffects::default(), AnimationEffects::System);
        for code in ["", "system", "unknown", "true"] {
            assert_eq!(AnimationEffects::from_code(code), AnimationEffects::System);
        }
        for effects in [
            AnimationEffects::System,
            AnimationEffects::Enabled,
            AnimationEffects::Disabled,
        ] {
            assert_eq!(AnimationEffects::from_code(effects.code()), effects);
        }
    }

    #[test]
    fn explicit_preferences_override_both_system_states() {
        for system in [false, true] {
            assert_eq!(AnimationEffects::System.reduce_motion(system), system);
            assert!(!AnimationEffects::Enabled.reduce_motion(system));
            assert!(AnimationEffects::Disabled.reduce_motion(system));
        }
    }
}
