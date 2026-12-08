use super::MediaMode;
use gpui_kit::{
    App, ElementId, Window,
    component::{
        Sizable,
        tab::{Tab, TabBar},
    },
};

pub(crate) fn render(
    id: impl Into<ElementId>,
    modes: &'static [MediaMode],
    selected: MediaMode,
    on_select: impl Fn(&MediaMode, &mut Window, &mut App) + 'static,
) -> TabBar {
    TabBar::new(id)
        .segmented()
        .large()
        .selected_index(
            modes
                .iter()
                .position(|mode| *mode == selected)
                .unwrap_or_default(),
        )
        .children(modes.iter().map(|mode| Tab::new().label(mode.label())))
        .on_click(move |index, window, cx| {
            if let Some(mode) = modes.get(*index) {
                on_select(mode, window, cx);
            }
        })
}
