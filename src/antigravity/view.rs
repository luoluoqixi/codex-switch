use gpui_kit::component::{ActiveTheme, StyledExt};
use gpui_kit::*;

pub(crate) fn panel(focus: &FocusHandle, cx: &App) -> impl IntoElement + use<> {
    div()
        .id("antigravity-panel")
        .track_focus(focus)
        .v_flex()
        .flex_1()
        .min_h_0()
        .justify_center()
        .px_6()
        .child(
            div()
                .v_flex()
                .gap_2()
                .mx_auto()
                .max_w_96()
                .child(
                    div()
                        .text_lg()
                        .font_semibold()
                        .child(crate::tr!("antigravity.desktop")),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::tr!("antigravity.pending_features")),
                ),
        )
}
