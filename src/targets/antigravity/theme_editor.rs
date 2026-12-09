//! Antigravity adapter connecting [`AntigravityPanel`] to the unified 3-tab
//! [`crate::media_library::ui::theme_editor`].
use super::{themes::AntigravityThemeSource, view::AntigravityPanel};
use crate::media_library::{
    Framing, MediaLibrary,
    theme_document::{
        ComposerTransparency, EditorEffects, ThemeDocument, media_editor_json, media_style_key,
    },
    ui::theme_editor::{self, ThemeEditorBackend, ThemeEditorSaveRequest, ThemeEditorSaveResult},
};
use crate::targets::codex::view::Switcher;
use anyhow::{Context as _, Result, ensure};
use gpui_kit::*;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

pub(super) fn source_document_id(source: &AntigravityThemeSource) -> String {
    match source {
        AntigravityThemeSource::ThemePackage { dir, .. } => dir.to_string_lossy().into_owned(),
        AntigravityThemeSource::Image { path, .. } => format!("image:{}", path.display()),
        AntigravityThemeSource::Video { path, .. } => format!("video:{}", path.display()),
        AntigravityThemeSource::WallpaperEngineVideo { project_dir, .. } => {
            format!("wallpaper-engine:{}", project_dir.display())
        }
        AntigravityThemeSource::WallpaperEngineLive {
            project_dir, kind, ..
        } => crate::media_library::theme_document::live_selection_id(project_dir, *kind),
    }
}

fn ids_match(active_id: &str, target_id: &str) -> bool {
    if active_id == target_id {
        return true;
    }
    match (media_style_key(active_id), media_style_key(target_id)) {
        (Some(a), Some(b)) => {
            crate::media_library::framing_key(&a) == crate::media_library::framing_key(&b)
        }
        (None, None) => fs::canonicalize(active_id)
            .ok()
            .zip(fs::canonicalize(target_id).ok())
            .is_some_and(|(a, b)| a == b),
        _ => false,
    }
}

struct AntigravityThemeEditorBackend {
    panel: Entity<AntigravityPanel>,
    codex: WeakEntity<Switcher>,
}

impl AntigravityThemeEditorBackend {
    fn active_document_id(&self, cx: &App) -> Option<String> {
        self.panel
            .read(cx)
            .theme_state
            .selected
            .as_ref()
            .map(source_document_id)
    }
}

impl ThemeEditorBackend for AntigravityThemeEditorBackend {
    fn initial_framing(&self, document: &ThemeDocument, cx: &App) -> Framing {
        if let Some(path) = document.media_path() {
            self.panel.read(cx).media_snapshot.framing(&path)
        } else {
            let raw: Value = serde_json::from_str(document.json.trim_start_matches('\u{feff}'))
                .unwrap_or_default();
            Framing::from_json(&raw["wallpaperFraming"])
        }
    }

    fn initial_effects(&self, cx: &App) -> EditorEffects {
        let eff = &self.panel.read(cx).theme_state.effects;
        EditorEffects {
            panel: eff.transparency,
            wallpaper: eff.wallpaper_reveal,
            blur: eff.wallpaper_blur,
            composer: ComposerTransparency {
                normal: eff.composer_transparency,
                occluded: eff.composer_occluded_transparency,
            },
            volume: eff.video_volume,
            muted: eff.video_muted,
            global_muted: eff.global_muted,
        }
    }

    fn is_active_document(&self, id: &str, cx: &App) -> bool {
        self.active_document_id(cx)
            .is_some_and(|active| ids_match(&active, id))
    }

    fn save_task(
        &self,
        request: ThemeEditorSaveRequest,
        cx: &App,
    ) -> Box<dyn FnOnce() -> Result<ThemeEditorSaveResult> + Send> {
        let media_library_path = self.panel.read(cx).media_library_path.clone();
        let codex_service = self.codex.upgrade().map(|c| {
            let c_ref = c.read(cx);
            (
                c_ref.theme_service(),
                c_ref.current_settings().theme_directory,
            )
        });
        Box::new(move || {
            let (document, message) = if let Some(key) = request.original.media_path() {
                let lib_path =
                    media_library_path.context("Media library path is not initialized")?;
                save_media_document(&lib_path, key, &request)?
            } else {
                let (service, directory) =
                    codex_service.context("Theme library service is unavailable")?;
                // Pass `full_ui = None` so Antigravity toggling full_ui never
                // overwrites Codex's own package full_ui preference.
                let (doc, msg) = service.save_editor_document(
                    &directory,
                    &request.original,
                    &request.json,
                    &request.css,
                    (None, None),
                )?;
                let doc = doc.map(|mut d| {
                    if let Some(full_ui) = request.full_ui {
                        d.full_ui = full_ui;
                    }
                    d
                });
                (doc, msg)
            };
            Ok(ThemeEditorSaveResult {
                document,
                message,
                effects_result: Ok(()),
            })
        })
    }

    fn on_saved(
        &self,
        document: &ThemeDocument,
        media_framing: Option<Framing>,
        full_ui: Option<bool>,
        effects: Option<EditorEffects>,
        message: String,
        cx: &mut App,
    ) {
        let doc_id = document.id.clone();
        let media_path = document.media_path();
        let is_media = document.is_media();
        let mut unmute_global = false;
        self.panel.update(cx, |panel, cx| {
            if let Some((path, framing)) = media_path.as_ref().zip(media_framing) {
                panel.media_snapshot.remember_framing(path, framing);
            }
            let is_active = panel
                .theme_state
                .selected
                .as_ref()
                .map(source_document_id)
                .is_some_and(|active| ids_match(&active, &doc_id));
            if is_active {
                if let Some(framing) = media_framing {
                    panel.theme_state.effects.framing = framing;
                }
                if let Some(full_ui) = full_ui {
                    panel.theme_state.effects.full_ui = full_ui;
                }
                if let Some(next) = effects {
                    if panel.theme_state.effects.global_muted && !next.global_muted {
                        unmute_global = true;
                        panel.theme_state.effects.global_muted = false;
                    }
                    panel.theme_state.effects.transparency = next.panel;
                    panel.theme_state.effects.wallpaper_reveal = next.wallpaper;
                    panel.theme_state.effects.wallpaper_blur = next.blur;
                    panel.theme_state.effects.composer_transparency = next.composer.normal;
                    panel.theme_state.effects.composer_occluded_transparency =
                        next.composer.occluded;
                    panel.theme_state.effects.video_volume = next.volume;
                    panel.theme_state.effects.video_muted = next.muted;
                }
                panel.sliders_need_sync = true;
            }
            panel.message = message;
            panel.is_error = false;
            panel.persist_and_sync_theme(cx);
            panel.session.probe_now();
            if !is_media {
                panel.refresh_libraries(cx);
            }
            cx.notify();
        });
        if let Some(codex) = self.codex.upgrade() {
            codex.update(cx, |codex, cx| {
                if unmute_global && codex.theme_snapshot().global_muted {
                    codex.toggle_global_mute(cx);
                }
                codex.notify_external_theme_edit(media_path.zip(media_framing), !is_media, cx);
            });
        }
    }

    fn on_closed(&self, parent: AnyWindowHandle, cx: &mut App) {
        let weak_panel = self.panel.downgrade();
        let _ = weak_panel.update(cx, |panel, cx| {
            panel.clear_editor_closed();
            panel.refresh_libraries(cx);
            cx.notify();
        });
        let _ = cx.update_window(parent, |_, window, cx| {
            if let Some(panel) = weak_panel.upgrade() {
                panel.read(cx).focus_handle().focus(window, cx);
            }
        });
    }
}

fn save_media_document(
    media_library_path: &Path,
    key: PathBuf,
    request: &ThemeEditorSaveRequest,
) -> Result<(Option<ThemeDocument>, String)> {
    let library = MediaLibrary::new(media_library_path.to_owned());
    let stored = library.style(&key)?;
    let current_json = media_editor_json(stored.as_ref())?;
    ensure!(
        current_json == request.original.json
            && stored.as_ref().and_then(|s| s.css.as_deref()) == request.original.css.as_deref(),
        crate::tr!("theme_editor.changed_on_disk")
    );
    let mut raw: Value = serde_json::from_str(request.json.trim_start_matches('\u{feff}'))
        .context(crate::tr!("theme_editor.invalid_json"))?;
    ensure!(raw.is_object(), crate::tr!("theme_editor.json_object"));
    if let Some(object) = raw.as_object_mut() {
        for derived in ["id", "image", "name", "wallpaperFraming"] {
            object.remove(derived);
        }
    }
    let style_changed = raw != serde_json::from_str::<Value>(&current_json)?
        || request.css != request.original.css.as_deref().unwrap_or_default();
    let css = if style_changed {
        let trimmed = request.css.trim();
        library.save_style(&key, &raw, trimmed)?;
        trimmed
    } else {
        request.original.css.as_deref().unwrap_or_default()
    };
    if let Some(framing) = request.media_framing {
        library.save_framing(&key, framing)?;
    }
    let mode_changed = request
        .full_ui
        .is_some_and(|value| value != request.original.full_ui);
    if let Some(full_ui) = request.full_ui.filter(|_| mode_changed) {
        library.save_full_ui(&key, full_ui)?;
    }
    let document = ThemeDocument {
        id: request.original.id.clone(),
        json: media_editor_json(library.style(&key)?.as_ref())?,
        css: (!css.is_empty()).then(|| css.to_owned()),
        full_ui: request.full_ui.unwrap_or(request.original.full_ui),
    };
    Ok((Some(document), crate::tr!("theme_editor.saved").into()))
}

fn read_document(
    codex_service: Option<(crate::targets::codex::themes::ThemeService, String)>,
    media_library_path: Option<PathBuf>,
    id: &str,
    package_full_ui: bool,
) -> Result<ThemeDocument> {
    if let Some(key) = media_style_key(id) {
        let lib_path = media_library_path.context("Media library path is not initialized")?;
        let style = MediaLibrary::new(lib_path).style(&key)?;
        return Ok(ThemeDocument {
            id: id.into(),
            json: media_editor_json(style.as_ref())?,
            full_ui: style.as_ref().is_some_and(|s| s.full_ui),
            css: style.and_then(|s| s.css),
        });
    }
    let (service, directory) = codex_service.context("Theme library service is unavailable")?;
    let mut doc = service.read_document(&directory, id)?;
    doc.full_ui = package_full_ui;
    Ok(doc)
}

impl AntigravityPanel {
    pub(super) fn open_unified_theme_editor(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending()
            || self.has_editor_open()
            || crate::platform::native_modal::active(cx).is_some()
        {
            return;
        }
        let codex_service = self.codex.upgrade().map(|c| {
            let c_ref = c.read(cx);
            (
                c_ref.theme_service(),
                c_ref.current_settings().theme_directory,
            )
        });
        let media_library_path = self.media_library_path.clone();
        let package_full_ui = self.theme_state.effects.full_ui;
        let origin = window.window_handle();
        let codex_weak = self.codex.clone();
        let job = cx.background_spawn(async move {
            read_document(codex_service, media_library_path, &id, package_full_ui)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(document) => {
                    let panel = cx.entity();
                    let codex = codex_weak.clone();
                    cx.defer(move |cx| {
                        let backend: Rc<dyn ThemeEditorBackend> =
                            Rc::new(AntigravityThemeEditorBackend {
                                panel: panel.clone(),
                                codex,
                            });
                        let opened = theme_editor::open(backend, document, origin, cx);
                        panel.update(cx, |panel, cx| {
                            match opened {
                                Ok(subscription) => panel.set_editor_closed(subscription),
                                Err(error) => panel.report_shell_error(format!("{error:#}"), cx),
                            }
                            cx.notify();
                        });
                    });
                }
                Err(error) => {
                    this.report_shell_error(format!("{error:#}"), cx);
                }
            });
        })
        .detach();
    }
}
