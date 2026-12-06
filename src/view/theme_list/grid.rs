use super::*;
use gpui_kit::component::button::ButtonGroup;

// Match the row's px_3 inset and gap_2. Work in rem so window zoom also
// changes the number of columns, keeping previews usable at narrow widths.
fn grid_columns(width_rem: f32, card_width: f32) -> usize {
    const INSET: f32 = 1.5;
    const GAP: f32 = 0.5;
    (((width_rem - INSET + GAP) / (card_width + GAP)).floor() as usize).clamp(1, u16::MAX as usize)
}

impl Switcher {
    pub(in crate::view) fn theme_columns(&self) -> usize {
        match self.theme_ui.view.layout() {
            ThemeLayout::List => 1,
            ThemeLayout::Grid => self.theme_ui.grid_columns,
        }
    }

    pub(in crate::view) fn theme_grid_observer(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let view = cx.entity().downgrade();
        move |bounds, window, cx| {
            let Some(bounds) = bounds.first() else { return };
            #[cfg(all(test, target_os = "windows"))]
            crate::view::media_panel::drop_tests::record_viewport(*bounds);
            let Some(owner) = view.upgrade() else { return };
            let width_rem = bounds.size.width / window.rem_size();
            let columns = grid_columns(width_rem, owner.read(cx).theme_ui.view.grid_width());
            if owner.read(cx).theme_ui.grid_columns == columns {
                return;
            }
            // Observe the real list viewport, then reflow outside prepaint.
            // Only a column-count change needs a new frame.
            let view = view.clone();
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| {
                    let columns = grid_columns(width_rem, this.theme_ui.view.grid_width());
                    if this.theme_ui.grid_columns != columns {
                        this.theme_ui.grid_columns = columns;
                        if this.theme_ui.view.layout() == ThemeLayout::Grid {
                            this.scroll_to_selected_theme();
                            cx.notify();
                        }
                    }
                });
            });
        }
    }

    pub(in crate::view) fn render_theme_layout(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = ButtonGroup::new("theme-layout").outline().small().children(
            [ThemeLayout::List, ThemeLayout::Grid].map(|layout| {
                let (id, icon, label) = match layout {
                    ThemeLayout::List => (
                        "theme-layout-list",
                        IconName::List,
                        crate::tr!("theme_panel.layout_list"),
                    ),
                    ThemeLayout::Grid => (
                        "theme-layout-grid",
                        IconName::LayoutGrid,
                        crate::tr!("theme_panel.layout_grid"),
                    ),
                };
                Button::new(id)
                    .icon(icon)
                    .selected(self.theme_ui.view.layout() == layout)
                    .accessibility_label(label)
                    .tooltip(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.theme_ui.view.layout() == layout {
                            return;
                        }
                        this.theme_ui.view.set_layout(layout);
                        this.theme_ui.scroll = UniformListScrollHandle::new();
                        this.scroll_to_selected_theme();
                        this.save_theme_view(cx);
                        window.focus(&this.theme_focus, cx);
                        cx.notify();
                    }))
            }),
        );
        let layout = self.theme_ui.view.layout();
        let (slider, label) = match layout {
            ThemeLayout::List => (
                &self.theme_ui.list_size_slider,
                crate::tr!("theme_panel.list_height"),
            ),
            ThemeLayout::Grid => (
                &self.theme_ui.grid_size_slider,
                crate::tr!("theme_panel.grid_size"),
            ),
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

    pub(super) fn save_theme_view(&self, cx: &mut Context<Self>) {
        let reply = self.theme_ui.preference_writer.save(self.theme_ui.view);
        cx.spawn(async move |this, cx| {
            if let Ok(Err(error)) = reply.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.report_shell_error(
                        crate::tr!("theme_panel.could_not_save_view"; error = error),
                        cx,
                    )
                });
            }
        })
        .detach();
    }

    pub(super) fn render_theme_grid_row(
        &self,
        row: usize,
        columns: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let themes = &self.themes.themes[row * columns..];
        // The virtual list measures rows, while selection remains in theme
        // coordinates. Every row has the same height, including the last one.
        div()
            .id(SharedString::from(format!(
                "theme-grid-row:{}",
                themes[0].id
            )))
            .grid()
            .grid_cols(columns as u16)
            .gap_2()
            .px_3()
            .py_1()
            .h(rems(self.theme_ui.view.grid_height()))
            .w_full()
            .min_w_0()
            .children(
                themes
                    .iter()
                    .take(columns)
                    .map(|theme| self.render_theme_card(theme, cx).into_any_element()),
            )
    }

    fn render_theme_card(&self, theme: &ThemeEntry, cx: &mut Context<Self>) -> impl IntoElement {
        let key = theme.id.clone();
        let active = self.themes.selected.as_ref() == Some(&key);
        let selected = if self.theme_ui.multi_select {
            self.theme_ui.checked.contains(&key)
        } else {
            self.theme_ui.selected.as_ref() == Some(&key)
        };
        let disabled = !self.loaded || self.operation_pending();
        let status = if active {
            crate::tr!("history_window.in_use")
        } else {
            crate::tr!("view.ready_to_switch")
        };
        let group = SharedString::from(format!("theme-preview:{key}"));
        let card = Button::new(SharedString::from(format!("theme-card:{key}")))
            .ghost()
            .group(group.clone())
            .size_full()
            .min_w_0()
            .p_0()
            .border_2()
            .when(active || selected, |this| this.border_4())
            .border_color(if active {
                cx.theme().success
            } else if selected {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .selected(selected)
            .disabled(disabled)
            .when(disabled, |this| this.opacity(0.5))
            .accessibility_label(
                crate::tr!("theme_panel.row_label"; name = theme.name, status = status),
            )
            .tooltip(format!(
                "{} · {}\n{}",
                theme.name,
                status,
                theme_folder_name(&key)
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
                                            .when(active, |this| {
                                                this.text_color(cx.theme().success)
                                            })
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
                                    .child(theme_folder_name(&key)),
                            ),
                    )
                    .children((self.theme_ui.multi_select && selected).then(|| {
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
            .on_click(cx.listener(move |this, event, window, cx| {
                this.click_theme(&key, event, window, cx);
            }));
        card.context_menu(theme_context_menu(
            theme.id.clone(),
            cx.entity().downgrade(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{ThemeLayout, ThemeView, grid_columns};

    #[test]
    fn grid_columns_fit_the_viewport_including_insets_and_gaps() {
        assert_eq!(grid_columns(0., 12.), 1);
        assert_eq!(grid_columns(12., 12.), 1);
        assert_eq!(grid_columns(25.99, 12.), 1);
        assert_eq!(grid_columns(26., 12.), 2);
        assert_eq!(grid_columns(40., 12.), 3);
        assert_eq!(grid_columns(60., 12.), 4);
        for width in [26., 40., 60., 90.] {
            let columns = grid_columns(width, 12.) as f32;
            let occupied = columns * 12. + (columns - 1.) * 0.5 + 1.5;
            assert!(occupied <= width);
            assert!(occupied + 12.5 > width);
        }
    }

    #[test]
    fn resizing_cards_reflows_columns_without_changing_list_geometry() {
        let mut view = ThemeView::default();
        assert_eq!(view.grid_width(), 12.);
        assert_eq!(view.grid_height(), 9.);
        let list_height = view.list_height();
        view.set_size(ThemeLayout::Grid, 0.);
        let small_columns = grid_columns(48., view.grid_width());
        let small_height = view.grid_height();
        view.set_size(ThemeLayout::Grid, 100.);
        assert!(grid_columns(48., view.grid_width()) < small_columns);
        assert!(view.grid_height() > small_height);
        assert_eq!(view.list_height(), list_height);
        assert_eq!(grid_columns(2., view.grid_width()), 1);
        let grid_width = view.grid_width();
        view.set_size(ThemeLayout::List, 100.);
        assert!(view.list_height() > list_height);
        assert_eq!(view.grid_width(), grid_width);
    }
}
