use crate::media_library::library_order::LibraryOrder;
use gpui_kit::{AppContext, Context, Task};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ThemeLayout {
    List,
    #[default]
    Grid,
}

impl ThemeLayout {
    pub(super) fn list_id(self) -> &'static str {
        match self {
            Self::List => "theme-list",
            Self::Grid => "theme-grid",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ThemeView {
    layout: ThemeLayout,
    list_size: u8,
    grid_size: u8,
    order: LibraryOrder,
}

impl Default for ThemeView {
    fn default() -> Self {
        Self {
            layout: ThemeLayout::Grid,
            list_size: 0,
            grid_size: 25,
            order: LibraryOrder::default(),
        }
    }
}

impl ThemeView {
    pub(super) fn order(self) -> LibraryOrder {
        self.order
    }

    pub(super) fn set_order(&mut self, order: LibraryOrder) {
        self.order = order;
    }

    pub(super) fn layout(self) -> ThemeLayout {
        self.layout
    }

    pub(super) fn set_layout(&mut self, layout: ThemeLayout) {
        self.layout = layout;
    }

    pub(super) fn size(self, layout: ThemeLayout) -> u8 {
        match layout {
            ThemeLayout::List => self.list_size,
            ThemeLayout::Grid => self.grid_size,
        }
    }

    pub(super) fn set_size(&mut self, layout: ThemeLayout, value: f32) -> bool {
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
    pub(super) fn list_height(self) -> f32 {
        3. + f32::from(self.list_size) * 0.04
    }

    pub(super) fn grid_width(self) -> f32 {
        8. + f32::from(self.grid_size) * 0.16
    }

    pub(super) fn grid_height(self) -> f32 {
        self.grid_width() * (2. / 3.) + 1.
    }

    fn from_json(value: &Value) -> Self {
        let mut view = Self {
            order: LibraryOrder::from_key(value["sort"].as_str().unwrap_or_default()),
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

    fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map_or_else(Self::default, |value| Self::from_json(&value))
    }

    fn save(self, path: &Path) -> anyhow::Result<()> {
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
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::persistence::files::replace_all(
            vec![(path.to_owned(), serde_json::to_vec_pretty(&value)?)],
            |_| Ok(()),
        )
    }
}

type SaveResult = Result<(), String>;
struct SaveRequest {
    view: ThemeView,
    reply: async_channel::Sender<SaveResult>,
}

pub(super) struct PreferenceWriter {
    sender: async_channel::Sender<SaveRequest>,
    _task: Task<()>,
}

impl PreferenceWriter {
    pub(super) fn new(path: PathBuf, cx: &Context<super::Switcher>) -> (ThemeView, Self) {
        let initial = ThemeView::load(&path);
        let (sender, receiver) = async_channel::unbounded::<SaveRequest>();
        // Serialize writes so fast layout changes cannot restore an older value.
        let task = cx.background_spawn(async move {
            let mut saved = initial;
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

    pub(super) fn save(&self, view: ThemeView) -> async_channel::Receiver<SaveResult> {
        let (reply, receiver) = async_channel::bounded(1);
        let _ = self.sender.try_send(SaveRequest { view, reply });
        receiver
    }
}

#[cfg(test)]
mod tests {
    use super::{ThemeLayout, ThemeView};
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
        view.set_size(ThemeLayout::Grid, 72.);
        view.set_layout(ThemeLayout::List);
        view.set_size(ThemeLayout::List, 38.);
        view.save(&path).unwrap();
        assert_eq!(ThemeView::load(&path), view);
        view.set_layout(ThemeLayout::Grid);
        assert_eq!(view.size(view.layout()), 72);
        view.save(&path).unwrap();
        let restored = ThemeView::load(&path);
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
}
