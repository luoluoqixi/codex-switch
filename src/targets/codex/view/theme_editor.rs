//! Codex adapter connecting [`Switcher`] and [`ThemeService`] to the shared
//! 3-tab [`crate::media_library::ui::theme_editor`].
use super::*;
use crate::media_library::{
    Framing,
    ui::theme_editor::{self, ThemeEditorBackend, ThemeEditorSaveRequest, ThemeEditorSaveResult},
};
use crate::targets::codex::themes::{EditorEffects, ThemeDocument};
use serde_json::Value;
use std::rc::Rc;

struct CodexThemeEditorBackend {
    owner: Entity<Switcher>,
}

impl ThemeEditorBackend for CodexThemeEditorBackend {
    fn initial_framing(&self, document: &ThemeDocument, cx: &App) -> Framing {
        if let Some(path) = document.media_path() {
            self.owner.read(cx).theme_ui.media.snapshot.framing(&path)
        } else {
            let raw: Value = serde_json::from_str(document.json.trim_start_matches('\u{feff}'))
                .unwrap_or_default();
            Framing::from_json(&raw["wallpaperFraming"])
        }
    }

    fn initial_effects(&self, cx: &App) -> EditorEffects {
        EditorEffects::from(self.owner.read(cx).theme_snapshot())
    }

    fn is_active_document(&self, id: &str, cx: &App) -> bool {
        self.owner.read(cx).theme_snapshot().selected.as_deref() == Some(id)
    }

    fn save_task(
        &self,
        request: ThemeEditorSaveRequest,
        cx: &App,
    ) -> Box<dyn FnOnce() -> anyhow::Result<ThemeEditorSaveResult> + Send> {
        let owner = self.owner.read(cx);
        let service = owner.theme_service.clone();
        let directory = owner.snapshot.settings.theme_directory.clone();
        Box::new(move || {
            let (document, message) = service.save_editor_document(
                &directory,
                &request.original,
                &request.json,
                &request.css,
                (request.media_framing, request.full_ui),
            )?;
            let effects_result = if request.saved_effects != request.draft_effects {
                service.save_editor_effects(
                    &request.original.id,
                    request.saved_effects,
                    request.draft_effects,
                )
            } else {
                Ok(())
            };
            Ok(ThemeEditorSaveResult {
                document,
                message,
                effects_result,
            })
        })
    }

    fn on_saved(
        &self,
        document: &ThemeDocument,
        media_framing: Option<Framing>,
        _full_ui: Option<bool>,
        _effects: Option<EditorEffects>,
        message: String,
        cx: &mut App,
    ) {
        let media_path = document.media_path();
        self.owner.update(cx, |owner, cx| {
            if let Some((path, framing)) = media_path.zip(media_framing) {
                owner
                    .theme_ui
                    .media
                    .snapshot
                    .remember_framing(&path, framing);
            }
            owner.message = message;
            owner.is_error = false;
            owner.app_revision += 1;
            owner.refresh_themes(cx);
            cx.notify();
        });
    }

    fn on_closed(&self, parent: AnyWindowHandle, cx: &mut App) {
        let weak_owner = self.owner.downgrade();
        let _ = weak_owner.update(cx, |owner, cx| {
            owner.theme_ui.editor_closed.take();
            owner.flush_theme_effects(cx);
            owner.refresh_themes(cx);
            cx.notify();
        });
        let _ = cx.update_window(parent, |_, window, cx| {
            if let Some(owner) = weak_owner.upgrade() {
                owner.read(cx).main_focus().focus(window, cx);
            }
        });
    }
}

impl Switcher {
    pub(crate) fn edit_theme(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.loaded
            || self.operation_pending()
            || self.theme_ui.editor_closed.is_some()
            || crate::platform::native_modal::active(cx).is_some()
        {
            return;
        }
        self.busy = true;
        self.app_revision += 1;
        let service = self.theme_service.clone();
        let directory = self.snapshot.settings.theme_directory.clone();
        let origin = window.window_handle();
        let job = cx.background_spawn(async move { service.read_document(&directory, &id) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(document) => {
                        let owner = cx.entity();
                        cx.defer(move |cx| {
                            let backend: Rc<dyn ThemeEditorBackend> =
                                Rc::new(CodexThemeEditorBackend {
                                    owner: owner.clone(),
                                });
                            let result = theme_editor::open(backend, document, origin, cx);
                            owner.update(cx, |owner, cx| {
                                owner.busy = false;
                                match result {
                                    Ok(subscription) => {
                                        owner.theme_ui.editor_closed = Some(subscription);
                                    }
                                    Err(error) => owner.show_theme_error(format!("{error:#}"), cx),
                                }
                                cx.notify();
                            });
                        });
                    }
                    Err(error) => {
                        this.busy = false;
                        this.show_theme_error(format!("{error:#}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
