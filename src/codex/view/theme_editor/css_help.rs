use super::*;
use gpui_kit::component::{clipboard::Clipboard, text::TextView};

const EXAMPLE: &str = include_str!("../../../../assets/dreamskin/theme-css-example.css");

pub(super) fn button(disabled: bool) -> impl IntoElement {
    let label = crate::tr!("theme_editor.css_help_title");
    Button::new("theme-css-help")
        .ghost()
        .small()
        .icon(IconName::CircleQuestionMark)
        .tooltip(label)
        .accessibility_label(label)
        .disabled(disabled)
        .on_click(|_, window, cx| open(window, cx))
}

fn open(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let title = crate::tr!("theme_editor.css_help_title");
    let reference = crate::tr!("theme_editor.css_help_reference");
    let example_label = crate::tr!("theme_editor.css_help_example");
    let copy_label = crate::tr!("theme_editor.css_help_copy");
    let code = EXAMPLE.trim_end();
    let markdown: SharedString =
        format!("{reference}\n\n### {example_label}\n\n~~~css\n{code}\n~~~").into();
    window.open_dialog(cx, move |dialog, window, _| {
        let markdown = markdown.clone();
        dialog
            .title(title)
            .w(window.rem_size() * 34.)
            .centered()
            .overlay_closable(true)
            .on_ok(|_, _, _| false)
            .content(move |body, window, _| {
                let height = (window.rem_size() * 28.).min(window.viewport_size().height * 0.65);
                body.h(height).min_h_0().child(
                    div()
                        .id("theme-css-help-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .child(
                            div().pr_3().child(
                                TextView::markdown("theme-css-reference", markdown.clone())
                                    .selectable(true),
                            ),
                        ),
                )
            })
            .footer(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_sm()
                            .child(
                                Clipboard::new("copy-theme-css-example")
                                    .value(EXAMPLE)
                                    .tooltip(copy_label)
                                    .accessibility_label(copy_label),
                            )
                            .child(copy_label),
                    )
                    .child(
                        Button::new("close-theme-css-help")
                            .outline()
                            .label(crate::tr!("desktop.close"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}
