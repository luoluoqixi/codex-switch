//! Shared GPUI chrome for every standalone application window.
use gpui_kit::component::TitleBar;
use gpui_kit::*;

pub(crate) fn options(title: impl Into<SharedString>) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            // Retain the native title for task switching and accessibility.
            title: Some(title.into()),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    }
}

pub(crate) fn title_bar(title: impl Into<SharedString>) -> TitleBar {
    TitleBar::new().child(div().min_w_0().text_sm().truncate().child(title.into()))
}

pub(crate) fn modal_title_bar(title: impl Into<SharedString>) -> TitleBar {
    let title_bar = title_bar(title);
    if cfg!(target_os = "macos") {
        // AppKit sheets have no traffic lights to reserve space for. Match the
        // content inset instead of the ordinary window title bar's left padding.
        title_bar.pl_4()
    } else {
        title_bar
    }
}
