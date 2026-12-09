//! Shared chrome builders for the 4-library Theme page:
//! - Drag-and-drop import hint line
//! - Item size slider + List/Grid toggle button group
//! - 5-slider live effects bar (Panel, Theme, Composer, Scrolled Composer, Blur)
use super::view_prefs::ThemeLayout;
use crate::media_library::MediaMode;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Selectable, Sizable,
    button::{Button, ButtonGroup},
    slider::{Slider, SliderState},
    tooltip::Tooltip,
};
use gpui_kit::*;

/// Shared slider references for the 5 universal theme appearance controls.
pub(crate) struct EffectSliders<'a> {
    pub(crate) panel: &'a Entity<SliderState>,
    pub(crate) wallpaper: &'a Entity<SliderState>,
    pub(crate) composer: &'a Entity<SliderState>,
    pub(crate) composer_occluded: &'a Entity<SliderState>,
    pub(crate) blur: &'a Entity<SliderState>,
}

/// Renders the subtle drag-and-drop hint line directly below the sub-toolbar.
pub(crate) fn render_drop_hint(mode: MediaMode, cx: &App) -> Div {
    div()
        .px_3()
        .pb_2()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(match mode {
            MediaMode::Themes => crate::tr!("media.drop_themes"),
            MediaMode::Images => crate::tr!("media.drop_images"),
            MediaMode::Videos => crate::tr!("media.drop_videos"),
            MediaMode::WallpaperEngine => "",
        })
}

/// Renders the shared `大小` slider + `列表/宫格` `ButtonGroup`.
pub(crate) fn render_layout_controls(
    group_id: &'static str,
    list_btn_id: &'static str,
    grid_btn_id: &'static str,
    layout: ThemeLayout,
    list_slider: &Entity<SliderState>,
    grid_slider: &Entity<SliderState>,
    on_layout: impl Fn(ThemeLayout, &mut Window, &mut App) + 'static,
) -> Div {
    let on_layout = std::rc::Rc::new(on_layout);
    let buttons = ButtonGroup::new(group_id).outline().small().children(
        [ThemeLayout::List, ThemeLayout::Grid].map(|choice| {
            let (id, icon, label) = match choice {
                ThemeLayout::List => (
                    list_btn_id,
                    IconName::List,
                    crate::tr!("theme_panel.layout_list"),
                ),
                ThemeLayout::Grid => (
                    grid_btn_id,
                    IconName::LayoutGrid,
                    crate::tr!("theme_panel.layout_grid"),
                ),
            };
            let on_layout = std::rc::Rc::clone(&on_layout);
            Button::new(id)
                .icon(icon)
                .selected(layout == choice)
                .accessibility_label(label)
                .tooltip(label)
                .on_click(move |_, window, cx| on_layout(choice, window, cx))
        }),
    );
    let (slider, label) = match layout {
        ThemeLayout::List => (list_slider, crate::tr!("theme_panel.list_height")),
        ThemeLayout::Grid => (grid_slider, crate::tr!("theme_panel.grid_size")),
    };
    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .w_32()
                .child(
                    div()
                        .text_xs()
                        .flex_shrink_0()
                        .child(crate::tr!("theme_panel.item_size")),
                )
                .child(
                    Slider::new(slider)
                        .flex_1()
                        .min_w_0()
                        .accessibility_label(label),
                ),
        )
        .child(buttons)
}

/// Renders the unified 5-slider effects bar (Panel, Theme, Composer, Scrolled Composer, Blur)
/// used identically by Codex and Antigravity.
pub(crate) fn render_effects_bar(
    id_prefix: &'static str,
    inline: bool,
    disabled: bool,
    sliders: EffectSliders<'_>,
    cx: &App,
) -> Div {
    let controls = [
        (
            sliders.panel,
            "theme_controls.panel_transparency",
            "theme_controls.compact_panel",
            "theme_editor.panel_transparency",
            "%",
        ),
        (
            sliders.wallpaper,
            "theme_controls.theme_transparency",
            "theme_controls.compact_theme",
            "theme_editor.wallpaper_transparency",
            "%",
        ),
        (
            sliders.composer,
            "theme_controls.composer_transparency",
            "theme_controls.compact_composer",
            "theme_editor.composer_transparency",
            "%",
        ),
        (
            sliders.composer_occluded,
            "theme_controls.composer_occluded_transparency",
            "theme_controls.compact_composer_scrolled",
            "theme_editor.composer_occluded_transparency",
            "%",
        ),
        (
            sliders.blur,
            "antigravity.theme_blur",
            "antigravity.theme_compact_blur",
            "antigravity.theme_blur",
            "px",
        ),
    ];
    div().flex().gap_4().children(controls.into_iter().map(
        |(state, label, short_label, title, unit)| {
            let value = state.read(cx).value().start().round() as u8;
            let title = crate::app::i18n::text(title);
            let slider = Slider::new(state)
                .w_full()
                .disabled(disabled)
                .accessibility_label(title);
            if !inline {
                return if unit == "px" {
                    effect_px_slider_column(title, value, slider)
                } else {
                    effect_slider_column(label, value, slider)
                };
            }
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .id(SharedString::from(format!("{id_prefix}:{short_label}")))
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .gap_1()
                        .text_xs()
                        .tooltip(move |window, cx| Tooltip::new(title).build(window, cx))
                        .child(crate::app::i18n::text(short_label))
                        .child(div().w_9().text_right().child(format!("{value}{unit}"))),
                )
                .child(div().flex_1().min_w_0().child(slider))
        },
    ))
}

pub(crate) fn effect_slider_column(label: &str, value: u8, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(div().text_xs().truncate().child(crate::app::i18n::format(
            label,
            &[("arg0", value.to_string())],
        )))
        .child(control)
}

pub(crate) fn effect_px_slider_column(
    label: &'static str,
    value: u8,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_xs()
                .truncate()
                .child(format!("{label}: {value}px")),
        )
        .child(control)
}
