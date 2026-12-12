//! Shared media item (Images / Videos / Wallpaper Engine) card & list-row
//! presentation used identically by Codex and Antigravity.
//!
//! Enforces exact `h(rems(height))` geometry so grid cards preserve `0.5rem`
//! vertical breathing room (`grid_height - 0.5`) across every target.
use crate::media_library::{MediaEntry, thumbnail_view};
use gpui_kit::component::{
    ActiveTheme, Disableable, Selectable,
    button::{Button, ButtonVariants},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::Path;

pub(crate) struct MediaItemState {
    pub(crate) grid: bool,
    pub(crate) height: f32,
    pub(crate) active: bool,
    pub(crate) selected: bool,
    pub(crate) disabled: bool,
    pub(crate) supported: bool,
    pub(crate) animate_gif: bool,
    pub(crate) unsupported_badge: Option<&'static str>,
    pub(crate) unsupported_hint: Option<&'static str>,
}

/// Builds the unified media card / list-row button. Callers attach `.on_click`
/// and `.context_menu`, plus optional multi-select checkbox outside.
pub(crate) fn item_button(
    id_prefix: &'static str,
    entry: &MediaEntry,
    state: MediaItemState,
    cx: &App,
) -> Button {
    let path = &entry.path;
    let kind = crate::media_library::tabs::TypeFilter::kind_label(&entry.kind);
    let group = SharedString::from(format!("{id_prefix}-preview:{}", path.display()));
    let tooltip_text = if state.supported {
        format!(
            "{} · {}{}\n{}",
            entry.name,
            kind,
            video_details(entry),
            display_path(path)
        )
    } else if let Some(hint) = state.unsupported_hint {
        format!("{}\n{}", entry.name, hint)
    } else {
        format!("{} · {}\n{}", entry.name, kind, display_path(path))
    };

    Button::new(SharedString::from(format!(
        "{id_prefix}:{}",
        path.display()
    )))
    .ghost()
    .group(group.clone())
    .selected(state.selected)
    .w_full()
    .h(rems(state.height))
    .min_w_0()
    .p_0()
    .border_2()
    .when(state.active || state.selected, |b| b.border_4())
    .border_color(if state.active {
        cx.theme().success
    } else if state.selected {
        cx.theme().primary
    } else {
        cx.theme().border
    })
    .disabled(state.disabled)
    .when(!state.supported, |b| b.opacity(0.62))
    .accessibility_label(entry.name.clone())
    .tooltip(tooltip_text)
    .child(if state.grid {
        div()
            .relative()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .child(thumbnail_view::render_media(
                entry.preview.as_ref(),
                None,
                state.animate_gif,
                cx,
            ))
            .children(
                (!state.supported)
                    .then(|| {
                        state.unsupported_badge.map(|badge| {
                            div()
                                .absolute()
                                .top_1()
                                .right_10()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(cx.theme().popover)
                                .text_color(cx.theme().popover_foreground)
                                .text_xs()
                                .child(badge)
                        })
                    })
                    .flatten(),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .p_2()
                    .bg(cx.theme().background.opacity(0.9))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .child(
                        div()
                            .truncate()
                            .when(state.active, |s| s.text_color(cx.theme().success))
                            .child(entry.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(render_media_subtitle(entry, cx)),
                    ),
            )
            .into_any_element()
    } else {
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .size_full()
            .min_w_0()
            .child(thumbnail_view::render_media(
                entry.preview.as_ref(),
                Some(rems(state.height - 0.75)),
                state.animate_gif,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .when(state.active, |s| s.text_color(cx.theme().success))
                            .child(entry.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(render_media_subtitle(entry, cx)),
                    ),
            )
            .child(if !state.supported {
                if let Some(badge) = state.unsupported_badge {
                    div()
                        .flex_shrink_0()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(cx.theme().secondary)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(badge)
                        .into_any_element()
                } else {
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(kind.to_owned())
                        .into_any_element()
                }
            } else {
                div()
                    .text_xs()
                    .when(state.active, |s| s.text_color(cx.theme().success))
                    .child(
                        if state.active {
                            crate::tr!("history_window.in_use")
                        } else {
                            kind
                        }
                        .to_owned(),
                    )
                    .into_any_element()
            })
            .into_any_element()
    })
}

pub(crate) fn media_subtitle(entry: &MediaEntry) -> String {
    format!(
        "{} · {}",
        entry
            .path
            .parent()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy(),
        crate::media_library::tabs::TypeFilter::kind_label(&entry.kind)
    )
}

pub(crate) fn render_media_subtitle(entry: &MediaEntry, cx: &App) -> Div {
    let mut row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(media_subtitle(entry)),
        );
    if let Some((w, h)) = entry.dimensions {
        row = row.child(
            div()
                .flex_shrink_0()
                .text_color(cx.theme().muted_foreground)
                .child(format!("{w} × {h}")),
        );
    }
    if let Some(bytes) = entry.bytes {
        row = row.child(
            div()
                .flex_shrink_0()
                .text_color(cx.theme().muted_foreground)
                .child(format!("{:.1} MB", bytes as f64 / (1024. * 1024.))),
        );
    }
    row
}

pub(crate) fn video_details(entry: &MediaEntry) -> String {
    let dimensions = entry
        .dimensions
        .map(|(w, h)| format!(" · {w} × {h}"))
        .unwrap_or_default();
    let size = entry
        .bytes
        .map(|bytes| format!(" · {:.1} MB", bytes as f64 / (1024. * 1024.)))
        .unwrap_or_default();
    format!("{dimensions}{size}")
}

pub(crate) fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .unwrap_or_else(|| text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned())
}
