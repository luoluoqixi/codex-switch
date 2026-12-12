use super::*;

impl Switcher {
    pub(super) fn media_targets(&self) -> Vec<PathBuf> {
        let media = &self.theme_ui.media;
        if media.mode == MediaMode::All {
            return media
                .selected()
                .filter(|_| matches!(media.selected_mode(), MediaMode::Images | MediaMode::Videos))
                .map(|e| e.path.clone())
                .into_iter()
                .collect();
        }
        if !matches!(media.mode, MediaMode::Images | MediaMode::Videos) {
            return Vec::new();
        }
        let selected = media.selected().map(|entry| &entry.path);
        media
            .entries()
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
        media.checked = media.entries().map(MediaEntry::id).collect();
        cx.notify();
    }

    pub(super) fn render_media_selection(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let media = &self.theme_ui.media;
        let toggle_view = cx.entity().downgrade();
        let all_view = toggle_view.clone();
        let clear_view = toggle_view.clone();
        crate::media_library::ui::chrome::render_selection_controls(
            "codex-media",
            media.multi_select,
            media.checked.len(),
            media.entries().len(),
            disabled,
            move |_, cx| {
                let _ = toggle_view.update(cx, |this, cx| {
                    this.theme_ui.media.multi_select = !this.theme_ui.media.multi_select;
                    this.theme_ui.media.checked.clear();
                    cx.notify();
                });
            },
            move |_, cx| {
                let _ = all_view.update(cx, |this, cx| this.select_all_media(cx));
            },
            move |_, cx| {
                let _ = clear_view.update(cx, |this, cx| {
                    this.theme_ui.media.checked.clear();
                    cx.notify();
                });
            },
        )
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
