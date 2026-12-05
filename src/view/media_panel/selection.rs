use super::*;

impl Switcher {
    pub(super) fn media_targets(&self) -> Vec<PathBuf> {
        let media = &self.theme_ui.media;
        if !matches!(media.mode, MediaMode::Images | MediaMode::Videos) {
            return Vec::new();
        }
        let selected = media.selected().map(|entry| &entry.path);
        media
            .entries()
            .iter()
            .filter(|entry| {
                if media.multi_select {
                    media.checked.contains(&entry.id())
                } else {
                    selected == Some(&entry.path)
                }
            })
            .map(|entry| entry.path.clone())
            .collect()
    }

    pub(super) fn toggle_media_checked(&mut self, id: String, cx: &mut Context<Self>) {
        if self.operation_pending()
            || self.theme_ui.media.busy
            || !matches!(
                self.theme_ui.media.mode,
                MediaMode::Images | MediaMode::Videos
            )
        {
            return;
        }
        let media = &mut self.theme_ui.media;
        media.selected.insert(media.mode as u8, id.clone());
        if !media.checked.remove(&id) {
            media.checked.insert(id);
        }
        cx.notify();
    }

    pub(super) fn select_all_media(&mut self, cx: &mut Context<Self>) {
        if self.operation_pending()
            || self.theme_ui.media.busy
            || !matches!(
                self.theme_ui.media.mode,
                MediaMode::Images | MediaMode::Videos
            )
        {
            return;
        }
        let media = &mut self.theme_ui.media;
        media.multi_select = true;
        media.checked = media.entries().iter().map(MediaEntry::id).collect();
        cx.notify();
    }

    pub(super) fn render_media_selection(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let media = &self.theme_ui.media;
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Button::new("media-multi-select")
                    .outline()
                    .small()
                    .selected(media.multi_select)
                    .label(if media.multi_select {
                        crate::tr!("view.done")
                    } else {
                        crate::tr!("view.select")
                    })
                    .disabled(disabled || (!media.multi_select && media.entries().is_empty()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.theme_ui.media.multi_select = !this.theme_ui.media.multi_select;
                        this.theme_ui.media.checked.clear();
                        cx.notify();
                    })),
            )
            .children(media.multi_select.then(|| {
                Button::new("select-all-media")
                    .ghost()
                    .small()
                    .label(crate::tr!("view.select_all"))
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.select_all_media(cx)))
            }))
            .children(media.multi_select.then(|| {
                Button::new("clear-media-selection")
                    .ghost()
                    .small()
                    .label(crate::tr!("view.deselect_all"))
                    .disabled(disabled || media.checked.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.theme_ui.media.checked.clear();
                        cx.notify();
                    }))
            }))
            .children(media.multi_select.then(|| {
                div()
                    .text_xs()
                    .child(crate::tr!("media.selected_count"; count = media.checked.len()))
            }))
    }

    pub(super) fn render_media_checkbox(
        &self,
        entry: &MediaEntry,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = entry.id();
        Checkbox::new(SharedString::from(format!("media-check:{id}")))
            .checked(self.theme_ui.media.checked.contains(&id))
            .disabled(self.operation_pending() || self.theme_ui.media.busy)
            .accessibility_label(crate::tr!("theme_panel.select_named"; name = entry.name))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_media_checked(id.clone(), cx)))
    }
}
