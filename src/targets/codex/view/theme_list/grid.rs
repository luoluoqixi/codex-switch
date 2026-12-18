use super::*;
use crate::media_library::ui::{
    chrome,
    view_prefs::{INLINE_EFFECTS_MIN_REM, grid_columns},
};

impl Switcher {
    pub(in crate::targets::codex::view) fn theme_columns(&self) -> usize {
        match self.theme_ui.view.layout() {
            ThemeLayout::List => 1,
            ThemeLayout::Grid => self.theme_ui.grid_columns,
        }
    }

    pub(in crate::targets::codex::view) fn theme_grid_observer(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let view = cx.entity().downgrade();
        move |bounds, window, cx| {
            let Some(bounds) = bounds.first() else { return };
            #[cfg(all(test, target_os = "windows"))]
            crate::targets::codex::view::media_panel::drop_tests::record_viewport(*bounds);
            let Some(owner) = view.upgrade() else { return };
            let width_rem = bounds.size.width / window.rem_size();
            let inline_effects = width_rem >= INLINE_EFFECTS_MIN_REM;
            let ui = &owner.read(cx).theme_ui;
            if (ui.last_viewport_width_rem - width_rem).abs() < 0.05
                && ui.grid_columns == grid_columns(width_rem, ui.view.grid_width())
                && ui.inline_effects == inline_effects
            {
                return;
            }
            // Observe the real list viewport, then reflow outside prepaint.
            let view = view.clone();
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| {
                    this.theme_ui.last_viewport_width_rem = width_rem;
                    let columns = grid_columns(width_rem, this.theme_ui.view.grid_width());
                    if this.theme_ui.inline_effects != inline_effects {
                        this.theme_ui.inline_effects = inline_effects;
                        cx.notify();
                    }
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

    pub(in crate::targets::codex::view) fn render_theme_layout(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        chrome::render_layout_controls(
            "theme-layout",
            "theme-layout-list",
            "theme-layout-grid",
            self.theme_ui.view.layout(),
            &self.theme_ui.list_size_slider,
            &self.theme_ui.grid_size_slider,
            move |layout, window, cx| {
                let _ = entity.update(cx, |this, cx| {
                    if this.theme_ui.view.layout() == layout {
                        return;
                    }
                    this.theme_ui.view.set_layout(layout);
                    this.theme_ui.scroll = UniformListScrollHandle::new();
                    this.scroll_to_selected_theme();
                    this.save_theme_view(cx);
                    window.focus(&this.theme_focus, cx);
                    cx.notify();
                });
            },
        )
    }

    pub(in crate::targets::codex::view) fn save_theme_view(&self, cx: &mut Context<Self>) {
        let Some(writer) = &self.theme_ui.preference_writer else {
            return;
        };
        let reply = writer.save(&self.theme_ui.view);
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
        let card_height = self.theme_ui.view.grid_card_height();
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
            .children(themes.iter().take(columns).map(|theme| {
                div()
                    .w_full()
                    .min_w_0()
                    .h(rems(card_height))
                    .child(self.render_theme_card(theme, cx))
                    .into_any_element()
            }))
    }

    pub(in crate::targets::codex::view) fn render_theme_card(
        &self,
        theme: &ThemeEntry,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let key = theme.id.clone();
        let card = theme_items::card_button(theme, self.theme_item_state(&key), cx).on_click(
            cx.listener(move |this, event, window, cx| {
                this.click_theme(&key, event, window, cx);
            }),
        );
        div()
            .group(theme_items::FAVORITE_GROUP)
            .relative()
            .size_full()
            .child(card.context_menu(theme_context_menu(
                theme.id.clone(),
                cx.entity().downgrade(),
            )))
            .child(self.render_favorite(&theme.id, &theme.name, true, cx))
    }
}
