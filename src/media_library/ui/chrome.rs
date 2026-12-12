//! Shared chrome builders for the 4-library Theme page:
//! - Active-theme header action icons (Locate active + Turn off theme)
//! - Library heading with hoverable drag-and-drop hint icon
//! - Wallpaper Engine app icon launcher button
//! - Item size slider + List/Grid toggle button group
//! - 5-slider live effects bar (Panel, Theme, Composer, Scrolled Composer, Blur)
use super::view_prefs::ThemeLayout;
use crate::media_library::MediaMode;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt,
    button::{Button, ButtonGroup, ButtonVariants},
    popover::Popover,
    slider::{Slider, SliderState},
    tooltip::Tooltip,
};
use gpui_kit::*;
use std::rc::Rc;

/// Shared slider references for the 5 universal theme appearance controls.
pub(crate) struct EffectSliders<'a> {
    pub(crate) panel: &'a Entity<SliderState>,
    pub(crate) wallpaper: &'a Entity<SliderState>,
    pub(crate) composer: &'a Entity<SliderState>,
    pub(crate) composer_occluded: &'a Entity<SliderState>,
    pub(crate) blur: &'a Entity<SliderState>,
}

/// Renders the compact `[Locate active] [Turn off theme]` icon group placed
/// beside the active theme summary in the top band of the Themes page.
pub(crate) fn render_active_theme_actions(
    locate_id: &'static str,
    off_id: &'static str,
    locate_disabled: bool,
    off_disabled: bool,
    on_locate: impl Fn(&mut Window, &mut App) + 'static,
    on_off: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .gap_1()
        .child(
            Button::new(off_id)
                .ghost()
                .icon(IconName::X)
                .accessibility_label(crate::tr!("shell.theme_off"))
                .tooltip(crate::tr!("shell.theme_off"))
                .disabled(off_disabled)
                .on_click(move |_, window, cx| on_off(window, cx)),
        )
        .child(
            Button::new(locate_id)
                .ghost()
                .icon(IconName::LocateFixed)
                .accessibility_label(crate::tr!("media.locate_active"))
                .tooltip(crate::tr!("media.locate_active"))
                .disabled(locate_disabled)
                .on_click(move |_, window, cx| on_locate(window, cx)),
        )
}

/// Renders the library count heading with an optional hoverable drag-and-drop
/// help icon immediately to its right (omitted for Wallpaper Engine).
pub(crate) fn render_library_heading(
    id_prefix: &'static str,
    heading: impl Into<SharedString>,
    mode: MediaMode,
    cx: &App,
) -> Div {
    let hint = match mode {
        MediaMode::Themes => Some(crate::tr!("media.drop_themes")),
        MediaMode::Images => Some(crate::tr!("media.drop_images")),
        MediaMode::Videos => Some(crate::tr!("media.drop_videos")),
        MediaMode::All | MediaMode::WallpaperEngine => None,
    };
    let muted = cx.theme().muted_foreground;
    let foreground = cx.theme().foreground;
    div()
        .flex()
        .items_center()
        .flex_1()
        .min_w_0()
        .gap_1p5()
        .child(div().font_semibold().truncate().child(heading.into()))
        .children(hint.map(|hint| {
            div()
                .id(SharedString::from(format!("{id_prefix}-drop-hint")))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .size_5()
                .rounded_sm()
                .text_color(muted)
                .hover(move |style| style.text_color(foreground))
                .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                .child(Icon::new(IconName::CircleQuestionMark).size_3p5())
        }))
}

/// Renders the compact icon-only button that launches Wallpaper Engine using
/// its embedded app icon.
pub(crate) fn render_open_wallpaper_engine_button(
    id: &'static str,
    disabled: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id)
        .outline()
        .small()
        .tooltip(crate::tr!("media.open_wallpaper_engine"))
        .accessibility_label(crate::tr!("media.open_wallpaper_engine"))
        .disabled(disabled)
        .child(
            img(crate::app::app_assets::WALLPAPER_ENGINE_ICON)
                .size_4()
                .object_fit(ObjectFit::Contain),
        )
        .on_click(move |_, window, cx| on_click(window, cx))
}

/// Renders the "Download themes" button with the embedded dreamskin.cc site icon.
pub(crate) fn render_download_themes_button(
    id: &'static str,
    disabled: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id)
        .outline()
        .small()
        .tooltip(crate::tr!(
            "theme_controls.browse_the_dreamskin_theme_gallery"
        ))
        .accessibility_label(crate::tr!("theme_panel.gallery"))
        .disabled(disabled)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    img(crate::app::app_assets::DREAMSKIN_ICON)
                        .size_4()
                        .object_fit(ObjectFit::Contain),
                )
                .child(crate::tr!("theme_panel.gallery")),
        )
        .on_click(move |_, window, cx| on_click(window, cx))
}

/// Renders the shared "Import…" button for Themes, Images, and Videos libraries.
pub(crate) fn render_import_button(
    id: &'static str,
    mode: MediaMode,
    disabled: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Button {
    let tooltip = match mode {
        MediaMode::Themes => {
            crate::tr!("theme_controls.import_theme_zips_or_background_images_multiple_files")
        }
        MediaMode::Images => crate::tr!("media.drop_images"),
        MediaMode::Videos => crate::tr!("media.drop_videos"),
        MediaMode::All | MediaMode::WallpaperEngine => crate::tr!("media.import"),
    };
    Button::new(id)
        .outline()
        .small()
        .icon(IconName::FileUp)
        .label(crate::tr!("media.import"))
        .tooltip(tooltip)
        .accessibility_label(crate::tr!("media.import"))
        .disabled(disabled)
        .on_click(move |_, window, cx| on_click(window, cx))
}

/// Renders the compact multi-select icon toggle (`ListChecks` -> `Check` when active)
/// and a single shared Select All / Deselect All button directly to the left of
/// the size controls.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_selection_controls(
    id_prefix: &'static str,
    multi_select: bool,
    checked_count: usize,
    total_count: usize,
    disabled: bool,
    on_toggle_mode: impl Fn(&mut Window, &mut App) + 'static,
    on_select_all: impl Fn(&mut Window, &mut App) + 'static,
    on_deselect_all: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let toggle_id = SharedString::from(format!("{id_prefix}-multi-select"));
    let all_toggle_id = SharedString::from(format!("{id_prefix}-select-all-toggle"));
    let all_selected = total_count > 0 && checked_count >= total_count;
    let toggle_label = if multi_select {
        crate::tr!("view.done")
    } else {
        crate::tr!("view.select")
    };
    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .gap_1p5()
        .child(
            Button::new(toggle_id)
                .outline()
                .small()
                .selected(multi_select)
                .icon(if multi_select {
                    IconName::Check
                } else {
                    IconName::ListChecks
                })
                .tooltip(toggle_label)
                .accessibility_label(toggle_label)
                .disabled(disabled || (!multi_select && total_count == 0))
                .on_click(move |_, window, cx| on_toggle_mode(window, cx)),
        )
        .children(multi_select.then(|| {
            if all_selected {
                Button::new(all_toggle_id)
                    .ghost()
                    .small()
                    .label(crate::tr!("view.deselect_all"))
                    .disabled(disabled)
                    .on_click(move |_, window, cx| on_deselect_all(window, cx))
            } else {
                Button::new(all_toggle_id)
                    .ghost()
                    .small()
                    .label(crate::tr!("view.select_all"))
                    .disabled(disabled || total_count == 0)
                    .on_click(move |_, window, cx| on_select_all(window, cx))
            }
        }))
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffectKind {
    Panel,
    Wallpaper,
    Blur,
}

/// Renders the unified effects bar as compact Popover buttons (Panel, Theme,
/// Blur showing their current values with scroll-wheel stepping, plus Composer
/// transparency) used identically by Codex and Antigravity.
pub(crate) fn render_effects_bar(
    id_prefix: &'static str,
    _inline: bool,
    disabled: bool,
    sliders: EffectSliders<'_>,
    on_step: impl Fn(EffectKind, i8, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let on_step = Rc::new(on_step);
    let controls = [
        (
            EffectKind::Panel,
            "panel",
            sliders.panel,
            "theme_controls.panel_transparency",
            "theme_controls.compact_panel",
            "theme_editor.panel_transparency",
            "%",
            5i8,
            Anchor::BottomLeft,
        ),
        (
            EffectKind::Wallpaper,
            "wallpaper",
            sliders.wallpaper,
            "theme_controls.theme_transparency",
            "theme_controls.compact_theme",
            "theme_editor.wallpaper_transparency",
            "%",
            5i8,
            Anchor::BottomCenter,
        ),
        (
            EffectKind::Blur,
            "blur",
            sliders.blur,
            "antigravity.theme_blur",
            "antigravity.theme_compact_blur",
            "antigravity.theme_blur",
            "px",
            1i8,
            Anchor::BottomCenter,
        ),
    ];

    let composer_val = sliders.composer.read(cx).value().start().round() as u8;
    let composer_occluded_val = sliders.composer_occluded.read(cx).value().start().round() as u8;
    let composer_trigger = Button::new(SharedString::from(format!("{id_prefix}-composer-trigger")))
        .outline()
        .small()
        .icon(IconName::MessageSquare)
        .label(crate::tr!("theme_controls.compact_composer"))
        .tooltip(crate::tr!("theme_editor.composer_transparency"))
        .accessibility_label(crate::tr!("theme_editor.composer_transparency"))
        .disabled(disabled);
    let composer_popover =
        Popover::new(SharedString::from(format!("{id_prefix}-composer-popover")))
            .anchor(Anchor::BottomCenter)
            .trigger(composer_trigger)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .w(rems(16.))
                    .p_1()
                    .child(effect_slider_column(
                        "theme_controls.composer_transparency",
                        composer_val,
                        Slider::new(sliders.composer)
                            .w_full()
                            .disabled(disabled)
                            .accessibility_label(crate::tr!("theme_editor.composer_transparency")),
                    ))
                    .child(effect_slider_column(
                        "theme_controls.composer_occluded_transparency",
                        composer_occluded_val,
                        Slider::new(sliders.composer_occluded)
                            .w_full()
                            .disabled(disabled)
                            .accessibility_label(crate::tr!(
                                "theme_editor.composer_occluded_transparency"
                            )),
                    )),
            );

    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap_2()
        .children(controls.into_iter().map(
            |(kind, key, state, label, short_label, title, unit, step_size, anchor)| {
                let value = state.read(cx).value().start().round() as u8;
                let title = crate::app::i18n::text(title);
                let short = crate::app::i18n::text(short_label);
                let trigger_label = format!("{short} {value}{unit}");
                let slider = Slider::new(state)
                    .w_full()
                    .disabled(disabled)
                    .accessibility_label(title);
                let content = if unit == "px" {
                    effect_px_slider_column(title, value, slider)
                } else {
                    effect_slider_column(label, value, slider)
                };
                let trigger = Button::new(SharedString::from(format!("{id_prefix}-{key}-trigger")))
                    .outline()
                    .small()
                    .label(trigger_label)
                    .tooltip(title)
                    .accessibility_label(title)
                    .disabled(disabled);
                let on_wheel_trigger = Rc::clone(&on_step);
                let on_wheel_content = Rc::clone(&on_step);
                div()
                    .id(SharedString::from(format!("{id_prefix}-{key}-wheel")))
                    .flex_shrink_0()
                    .on_scroll(move |event: &ScrollEvent, window, cx| {
                        if disabled {
                            return;
                        }
                        let delta = event.delta.pixel_delta(px(1.)).y;
                        let step = match delta.partial_cmp(&px(0.)) {
                            Some(std::cmp::Ordering::Greater) => step_size,
                            Some(std::cmp::Ordering::Less) => -step_size,
                            _ => return,
                        };
                        cx.stop_propagation();
                        on_wheel_trigger(kind, step, window, cx);
                    })
                    .child(
                        Popover::new(SharedString::from(format!("{id_prefix}-{key}-popover")))
                            .anchor(anchor)
                            .trigger(trigger)
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "{id_prefix}-{key}-popover-wheel"
                                    )))
                                    .w(rems(15.))
                                    .p_1()
                                    .on_scroll(move |event: &ScrollEvent, window, cx| {
                                        if disabled {
                                            return;
                                        }
                                        let delta = event.delta.pixel_delta(px(1.)).y;
                                        let step = match delta.partial_cmp(&px(0.)) {
                                            Some(std::cmp::Ordering::Greater) => step_size,
                                            Some(std::cmp::Ordering::Less) => -step_size,
                                            _ => return,
                                        };
                                        cx.stop_propagation();
                                        on_wheel_content(kind, step, window, cx);
                                    })
                                    .child(content),
                            ),
                    )
            },
        ))
        .child(div().flex_shrink_0().child(composer_popover))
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
