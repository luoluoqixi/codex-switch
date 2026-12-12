//! Shared grid/list layout geometry, responsive column calculation, and
//! persisted view preferences (`layout`, `listSize`, `gridSize`, `sort`).
use crate::media_library::{
    LibraryItem, MediaSnapshot,
    library_order::LibraryOrder,
    tabs::TypeFilter,
    theme_catalog::{self, ThemeEntry},
};
use gpui_kit::{App, AppContext, Task};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::{collections::BTreeSet, sync::Arc};

/// Minimum viewport width (in rem) for rendering the 5 effect sliders inline
/// on a single row instead of stacked columns.
pub(crate) const INLINE_EFFECTS_MIN_REM: f32 = 48.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ThemeLayout {
    List,
    #[default]
    Grid,
}

impl ThemeLayout {
    pub(crate) fn list_id(self) -> &'static str {
        match self {
            Self::List => "theme-list",
            Self::Grid => "theme-grid",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThemeView {
    layout: ThemeLayout,
    list_size: u8,
    grid_size: u8,
    order: LibraryOrder,
    favorites: Arc<BTreeSet<String>>,
    pub(crate) applied_from_all: bool,
    pub(crate) tabs: crate::media_library::tabs::TabSettings,
}

impl Default for ThemeView {
    fn default() -> Self {
        Self {
            layout: ThemeLayout::Grid,
            list_size: 0,
            grid_size: 25,
            order: LibraryOrder::default(),
            favorites: Default::default(),
            applied_from_all: false,
            tabs: Default::default(),
        }
    }
}

impl ThemeView {
    pub(crate) fn is_favorite(&self, id: &str) -> bool {
        self.favorites.contains(id)
    }

    pub(crate) fn toggle_favorite(&mut self, id: &str) {
        let favorites = Arc::make_mut(&mut self.favorites);
        if !favorites.remove(id) {
            favorites.insert(id.to_owned());
        }
    }

    // Stable grouping preserves the chosen sort direction within both groups.
    fn pin_favorites<T>(&self, items: &mut [T], id: impl Fn(&T) -> &str) {
        if !self.favorites.is_empty() {
            items.sort_by_cached_key(|item| !self.is_favorite(id(item)));
        }
    }

    pub(crate) fn sort_themes(&self, themes: &mut [ThemeEntry]) {
        theme_catalog::sort_entries(self.order, themes);
        self.pin_favorites(themes, |t| &t.id);
    }

    pub(crate) fn sort_media(&self, media: &mut MediaSnapshot) {
        for entries in [&mut media.images, &mut media.videos, &mut media.wallpapers] {
            self.order.sort(entries, |entry| {
                (
                    &entry.name,
                    entry.path.to_str().unwrap_or_default(),
                    entry.modified,
                    entry.created,
                )
            });
            self.pin_favorites(entries, |entry| entry.path.to_str().unwrap_or_default());
        }
    }

    pub(crate) fn collect_items(
        &self,
        themes: &[ThemeEntry],
        media: &MediaSnapshot,
        filter: TypeFilter,
    ) -> Vec<LibraryItem> {
        let mut items = LibraryItem::collect(themes, media, self.order, filter);
        self.pin_favorites(&mut items, |item| &item.id);
        items
    }

    pub(crate) fn order(&self) -> LibraryOrder {
        self.order
    }

    pub(crate) fn set_order(&mut self, order: LibraryOrder) {
        self.order = order;
    }

    pub(crate) fn layout(&self) -> ThemeLayout {
        self.layout
    }

    pub(crate) fn set_layout(&mut self, layout: ThemeLayout) {
        self.layout = layout;
    }

    pub(crate) fn size(&self, layout: ThemeLayout) -> u8 {
        match layout {
            ThemeLayout::List => self.list_size,
            ThemeLayout::Grid => self.grid_size,
        }
    }

    pub(crate) fn set_size(&mut self, layout: ThemeLayout, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        let size = match layout {
            ThemeLayout::List => &mut self.list_size,
            ThemeLayout::Grid => &mut self.grid_size,
        };
        let value = value.round().clamp(0., 100.) as u8;
        let changed = *size != value;
        *size = value;
        changed
    }

    // The minimum keeps both text lines and the thumbnail readable.
    pub(crate) fn list_height(&self) -> f32 {
        3. + f32::from(self.list_size) * 0.04
    }

    pub(crate) fn grid_width(&self) -> f32 {
        8. + f32::from(self.grid_size) * 0.16
    }

    /// Total height of one virtualized grid row (including `py_1()` = 0.5rem vertical spacing).
    pub(crate) fn grid_height(&self) -> f32 {
        self.grid_width() * (2. / 3.) + 1.
    }

    /// Inner card height inside a grid row, preserving exact `0.5rem` row breathing room.
    pub(crate) fn grid_card_height(&self) -> f32 {
        self.grid_height() - 0.5
    }

    pub(crate) fn from_json(value: &Value) -> Self {
        let mut view = Self {
            order: LibraryOrder::from_key(value["sort"].as_str().unwrap_or_default()),
            favorites: Arc::new(
                value["favorites"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
            ),
            applied_from_all: value["appliedFromAll"].as_bool().unwrap_or(false),
            tabs: crate::media_library::tabs::TabSettings::from_json(&value["tabs"]),
            ..Self::default()
        };
        if value["layout"].as_str() == Some("list") {
            view.layout = ThemeLayout::List;
        }
        for (layout, key) in [
            (ThemeLayout::List, "listSize"),
            (ThemeLayout::Grid, "gridSize"),
        ] {
            if let Some(value) = value[key].as_f64() {
                view.set_size(layout, value as f32);
            }
        }
        view
    }

    pub(crate) fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map_or_else(Self::default, |value| Self::from_json(&value))
    }

    pub(crate) fn save(&self, path: &Path) -> anyhow::Result<()> {
        let mut value = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        value["layout"] = json!(match self.layout {
            ThemeLayout::List => "list",
            ThemeLayout::Grid => "grid",
        });
        value["listSize"] = json!(self.list_size);
        value["gridSize"] = json!(self.grid_size);
        value["sort"] = json!(self.order.key());
        value["favorites"] = json!(self.favorites.as_ref());
        value["appliedFromAll"] = json!(self.applied_from_all);
        value["tabs"] = self.tabs.to_json();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::persistence::files::replace_all(
            vec![(path.to_owned(), serde_json::to_vec_pretty(&value)?)],
            |_| Ok(()),
        )
    }
}

// Match the row's px_3 inset (1.5rem) and gap_2 (0.5rem). Work in rem so window
// zoom also changes the number of columns, keeping previews usable at narrow widths.
pub(crate) fn grid_columns(width_rem: f32, card_width: f32) -> usize {
    const INSET: f32 = 1.5;
    const GAP: f32 = 0.5;
    (((width_rem - INSET + GAP) / (card_width + GAP)).floor() as usize).clamp(1, u16::MAX as usize)
}

type SaveResult = Result<(), String>;
struct SaveRequest {
    view: ThemeView,
    reply: async_channel::Sender<SaveResult>,
}

pub(crate) struct PreferenceWriter {
    sender: async_channel::Sender<SaveRequest>,
    _task: Task<()>,
}

impl PreferenceWriter {
    pub(crate) fn new(path: PathBuf, cx: &App) -> (ThemeView, Self) {
        let initial = ThemeView::load(&path);
        let (sender, receiver) = async_channel::unbounded::<SaveRequest>();
        // Serialize writes so fast layout changes cannot restore an older value.
        let mut saved = initial.clone();
        let task = cx.background_spawn(async move {
            while let Ok(request) = receiver.recv().await {
                let result = if saved == request.view {
                    Ok(())
                } else {
                    request
                        .view
                        .save(&path)
                        .map_err(|error| format!("{error:#}"))
                };
                if result.is_ok() {
                    saved = request.view;
                }
                let _ = request.reply.try_send(result);
            }
        });
        (
            initial,
            Self {
                sender,
                _task: task,
            },
        )
    }

    pub(crate) fn save(&self, view: &ThemeView) -> async_channel::Receiver<SaveResult> {
        let (reply, receiver) = async_channel::bounded(1);
        let _ = self.sender.try_send(SaveRequest {
            view: view.clone(),
            reply,
        });
        receiver
    }
}

#[cfg(test)]
mod tests {
    use super::{ThemeLayout, ThemeView, grid_columns};
    use serde_json::{Value, json};

    #[test]
    fn layout_and_independent_sizes_survive_reopening() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("backups/theme-view.json");
        let mut view = ThemeView::load(&path);
        assert_eq!(view.layout(), ThemeLayout::Grid);
        assert_eq!(
            view.order(),
            crate::media_library::library_order::LibraryOrder::NameAsc
        );
        view.set_order(crate::media_library::library_order::LibraryOrder::CreatedDesc);
        view.applied_from_all = true;
        view.tabs = crate::media_library::tabs::TabSettings::from_json(
            &json!([{"id":"videos","visible":false},{"id":"videos"},{"id":"all","visible":false},{"id":"unknown"}]),
        );
        assert_eq!(
            view.tabs.to_json()[0],
            json!({"id":"videos","visible":false})
        );
        assert_eq!(view.tabs.to_json()[1], json!({"id":"all","visible":true}));
        view.set_size(ThemeLayout::Grid, 72.);
        view.set_layout(ThemeLayout::List);
        view.set_size(ThemeLayout::List, 38.);
        view.toggle_favorite("Sunset");
        view.save(&path).unwrap();
        assert_eq!(ThemeView::load(&path), view);
        view.toggle_favorite("Sunset");
        view.set_layout(ThemeLayout::Grid);
        assert_eq!(view.size(view.layout()), 72);
        view.save(&path).unwrap();
        let restored = ThemeView::load(&path);
        assert!(!restored.is_favorite("Sunset"));
        assert_eq!(restored.layout(), ThemeLayout::Grid);
        assert_eq!(
            restored.order(),
            crate::media_library::library_order::LibraryOrder::CreatedDesc
        );
        assert_eq!(restored.size(ThemeLayout::List), 38);
    }

    #[test]
    fn missing_invalid_and_out_of_range_preferences_recover() {
        for value in [
            json!(null),
            json!([]),
            json!({}),
            json!({"layout":"future", "gridSize":"large"}),
        ] {
            assert_eq!(ThemeView::from_json(&value), ThemeView::default());
        }
        let view = ThemeView::from_json(&json!({"layout":"list", "listSize":-9, "gridSize":900}));
        assert_eq!(view.layout(), ThemeLayout::List);
        assert_eq!(view.size(ThemeLayout::List), 0);
        assert_eq!(view.size(ThemeLayout::Grid), 100);
        let mut view = ThemeView::default();
        assert!(!view.set_size(ThemeLayout::Grid, f32::NAN));
        assert!(!view.set_size(ThemeLayout::Grid, f32::INFINITY));
        assert_eq!(view, ThemeView::default());
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("theme-view.json");
        std::fs::write(&path, b"broken json").unwrap();
        assert_eq!(ThemeView::load(&path), ThemeView::default());
        view.save(&path).unwrap();
        assert_eq!(ThemeView::load(&path), view);
    }

    #[test]
    fn saving_preferences_preserves_unrelated_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("theme-view.json");
        std::fs::write(&path, br#"{"future":{"keep":true}}"#).unwrap();
        ThemeView::default().save(&path).unwrap();
        let value: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(value["future"], json!({"keep":true}));
    }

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
    fn resizing_cards_reflows_columns_and_preserves_card_inset() {
        let mut view = ThemeView::default();
        assert_eq!(view.grid_width(), 12.);
        assert_eq!(view.grid_height(), 9.);
        assert_eq!(view.grid_card_height(), 8.5);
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
