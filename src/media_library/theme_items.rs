//! Theme package row and card presentation. The caller supplies user actions.
use super::{theme_catalog::ThemeEntry, thumbnail_view as thumbnail};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt,
        button::{Button, ButtonVariants},
    },
    *,
};

pub(crate) const FAVORITE_GROUP: &str = "favorite-item";

pub(crate) fn favorite_button<T: 'static>(
    id: &str,
    name: &str,
    grid: bool,
    favorite: bool,
    cx: &Context<T>,
    toggle: fn(&mut T, &str, &mut Context<T>),
) -> AnyElement {
    let label = if favorite {
        crate::tr!("theme_panel.unfavorite"; name = name)
    } else {
        crate::tr!("theme_panel.favorite"; name = name)
    };
    let key = id.to_owned();
    let yellow = if cx.theme().is_dark() {
        rgb(0xffd43b)
    } else {
        rgb(0xc28b00)
    };
    let button = Button::new(SharedString::from(format!("favorite:{id}")))
        .ghost()
        .small()
        .icon(
            Icon::new(if favorite {
                IconName::StarFill
            } else {
                IconName::Star
            })
            .text_color(yellow),
        )
        .accessibility_label(label.clone())
        .tooltip(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            toggle(this, &key, cx)
        }));
    div()
        .flex_shrink_0()
        .when(grid, |slot| {
            slot.absolute()
                .top_1()
                .right_1()
                .rounded_md()
                .bg(cx.theme().popover)
        })
        .when(!favorite, |slot| {
            slot.invisible()
                .group_hover(FAVORITE_GROUP, |slot| slot.visible())
        })
        .child(button)
        .into_any_element()
}

pub(crate) struct ThemeItemState {
    pub(crate) active: bool,
    pub(crate) disabled: bool,
    pub(crate) multi_select: bool,
    pub(crate) selected: bool,
}

impl ThemeItemState {
    fn status(&self) -> &'static str {
        if self.active {
            crate::tr!("history_window.in_use")
        } else {
            crate::tr!("view.ready_to_switch")
        }
    }
}

pub(crate) fn row_button(
    theme: &ThemeEntry,
    state: ThemeItemState,
    height: f32,
    cx: &App,
) -> Button {
    let key = &theme.id;
    let status = state.status();
    let ThemeItemState {
        active, disabled, ..
    } = state;
    Button::new(SharedString::from(format!("theme:{key}")))
        .ghost()
        .small()
        .selected(state.selected)
        .flex_1()
        .min_w_0()
        .h_full()
        .disabled(disabled)
        .accessibility_label(
            crate::tr!("theme_panel.row_label"; name = theme.name, status = status),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .w_full()
                .h_full()
                .min_w_0()
                .child(thumbnail::render(
                    theme.preview.as_ref(),
                    rems(height - 0.75),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .items_start()
                        .gap_0p5()
                        .child(
                            div()
                                .font_semibold()
                                .truncate()
                                .w_full()
                                .when(active, |this| this.text_color(cx.theme().success))
                                .child(theme.name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .truncate()
                                .w_full()
                                .child(theme_folder_name(&theme.id)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .h_full()
                        .justify_center()
                        .gap_0p5()
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_xs()
                                .text_color(if active {
                                    cx.theme().success
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(status),
                        )
                        .children((!theme.version.is_empty()).then(|| {
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("v{}", theme.version))
                        })),
                ),
        )
}

pub(crate) fn card_button(theme: &ThemeEntry, state: ThemeItemState, cx: &App) -> Button {
    let key = &theme.id;
    let status = state.status();
    let ThemeItemState {
        active, disabled, ..
    } = state;
    let group = SharedString::from(format!("theme-preview:{key}"));
    Button::new(SharedString::from(format!("theme-card:{key}")))
        .ghost()
        .group(group.clone())
        .size_full()
        .min_w_0()
        .p_0()
        .border_2()
        .when(active || state.selected, |this| this.border_4())
        .border_color(if active {
            cx.theme().success
        } else if state.selected {
            cx.theme().primary
        } else {
            cx.theme().border
        })
        .selected(state.selected)
        .disabled(disabled)
        .when(disabled, |this| this.opacity(0.5))
        .accessibility_label(
            crate::tr!("theme_panel.row_label"; name = theme.name, status = status),
        )
        .tooltip(format!(
            "{} · {}\n{}",
            theme.name,
            status,
            theme_folder_name(key)
        ))
        .child(
            div()
                .relative()
                .size_full()
                .min_w_0()
                .child(thumbnail::render_grid(theme.preview.as_ref(), cx))
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .px_2()
                        .py_1()
                        .rounded_b(cx.theme().radius)
                        .bg(cx.theme().popover)
                        .text_color(cx.theme().popover_foreground)
                        .invisible()
                        .group_hover(group, |this| this.visible())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_semibold()
                                        .when(active, |this| this.text_color(cx.theme().success))
                                        .child(theme.name.clone()),
                                )
                                .children(active.then(|| {
                                    div().text_xs().text_color(cx.theme().success).child(status)
                                })),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(theme_folder_name(key)),
                        ),
                )
                .children((state.multi_select && state.selected).then(|| {
                    div()
                        .absolute()
                        .top_1()
                        .left_1()
                        .size_5()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(cx.theme().radius)
                        .bg(cx.theme().primary)
                        .text_color(cx.theme().primary_foreground)
                        .child(IconName::Check)
                })),
        )
}

fn theme_folder_name(id: &str) -> String {
    std::path::Path::new(id)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(id)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::theme_folder_name;

    #[test]
    fn subtitle_only_shows_the_theme_folder_name() {
        let path = std::path::Path::new("Themes").join("雪山-theme");
        assert_eq!(theme_folder_name(path.to_str().unwrap()), "雪山-theme");
        assert_eq!(theme_folder_name("/theme-library/same-name/"), "same-name");
        #[cfg(target_os = "windows")]
        assert_eq!(
            theme_folder_name(r"E:\project\Themes\emilia-moonlight"),
            "emilia-moonlight"
        );
    }
}
