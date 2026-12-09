use gpui_kit::component::{ActiveTheme, StyledExt};
use gpui_kit::*;

pub(crate) struct AntigravityPanel {
    focus: FocusHandle,
    busy: bool,
    shell_error: Option<String>,
}

impl AntigravityPanel {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            busy: false,
            shell_error: None,
        }
    }

    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub(crate) fn operation_pending(&self) -> bool {
        self.busy
    }

    pub(crate) fn report_shell_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.shell_error = Some(message);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn set_operation_pending_for_test(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }
}

impl Render for AntigravityPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("antigravity-panel")
            .test_support()
            .track_focus(&self.focus)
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
                    )
                    .children(self.shell_error.clone().map(|error| {
                        div()
                            .id("antigravity-shell-error")
                            .test_support()
                            .text_sm()
                            .text_color(cx.theme().danger)
                            .child(error)
                    })),
            )
    }
}
