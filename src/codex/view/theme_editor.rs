mod autosave;
mod css_help;
mod history;
mod parameters;

use super::*;
use crate::codex::themes::{EditorEffects, ThemeDocument};
use crate::media_library::{Framing, FramingMode};
use autosave::Autosave;
use gpui_kit::component::{
    Colorize as _, WindowExt,
    color_picker::{ColorPickerEvent, ColorPickerState, ColorSelect},
    input::{Editor, EditorState},
    radio::{Radio, RadioGroup},
    scroll::ScrollableElement,
    slider::{Slider, SliderEvent, SliderState},
    tab::{Tab, TabBar},
};
use history::{EditField, History};
use parameters::{ParameterKind, ThemeParameters};
use serde_json::Value;

struct ThemeEditor {
    owner: Entity<Switcher>,
    original: ThemeDocument,
    full_ui: bool,
    saved_full_ui: bool,
    effects: EditorEffects,
    saved_effects: EditorEffects,
    effect_sliders: [Entity<SliderState>; 6],
    history: History<EditorForm>,
    name: Entity<InputState>,
    image: Entity<InputState>,
    parameters: ThemeParameters,
    focus_x: Entity<SliderState>,
    focus_y: Entity<SliderState>,
    zoom: Entity<SliderState>,
    framing: Framing,
    saved_media_framing: Framing,
    focus_values: [String; 2],
    dragging_slider: bool,
    reset_theme_framing: bool,
    colors: Vec<Entity<ColorPickerState>>,
    css: Entity<EditorState>,
    tab: usize,
    busy: bool,
    picking: bool,
    autosave: Autosave,
    autosave_timer: Option<Task<()>>,
    close_requested: bool,
    message: String,
    error: String,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, PartialEq)]
struct EditorForm {
    name: String,
    image: String,
    parameters: ThemeParameters,
    framing: Framing,
    focus_values: [String; 2],
    reset_theme_framing: bool,
    colors: Vec<Option<Hsla>>,
    css: String,
    full_ui: bool,
    effects: EditorEffects,
}

/// The renderer's palette keys and their labels. Values are optional; an empty
/// field keeps the key out of `colors` so the renderer derives it from the art.
const COLOR_KEYS: [(&str, &str); 10] = [
    ("background", "theme_editor.color_background"),
    ("panel", "theme_editor.color_panel"),
    ("panelAlt", "theme_editor.color_panel_alt"),
    ("accent", "theme_editor.color_accent"),
    ("accentAlt", "theme_editor.color_accent_alt"),
    ("secondary", "theme_editor.color_secondary"),
    ("highlight", "theme_editor.color_highlight"),
    ("text", "theme_editor.color_text"),
    ("muted", "theme_editor.color_muted"),
    ("line", "theme_editor.color_line"),
];

fn color_value(raw: &Value, key: &str) -> Option<Hsla> {
    raw["colors"][key].as_str().and_then(parse_color)
}

/// Themes may store `#rgb`, `#rrggbbaa`, `rgb()` or `rgba()`; the picker
/// works in HSLA, so every form is converted first.
fn parse_color(value: &str) -> Option<Hsla> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        let expanded = match hex.len() {
            3 => format!("{0}{0}{1}{1}{2}{2}", &hex[0..1], &hex[1..2], &hex[2..3]),
            _ => hex.to_owned(),
        };
        return Hsla::parse_hex(&expanded).ok();
    }
    let channels: Vec<f32> = value
        .trim_start_matches("rgba")
        .trim_start_matches("rgb")
        .trim_matches(|c| c == '(' || c == ')' || c == ' ')
        .split(',')
        .map(|part| part.trim().parse::<f32>().ok())
        .collect::<Option<_>>()?;
    let channel = |index: usize, scale: f32| {
        channels
            .get(index)
            .map_or(1., |v| (v / scale).clamp(0., 1.))
    };
    let [r, g, b] = [channel(0, 255.), channel(1, 255.), channel(2, 255.)];
    let a = channel(3, 1.);
    Some(gpui::Rgba { r, g, b, a }.into())
}

/// Write the palette fields back, preserving any author keys the form does not
/// show. `None` leaves a key out so the renderer derives it from the artwork.
fn apply_colors(raw: &mut Value, values: &[Option<Hsla>]) {
    let mut colors = raw["colors"].as_object().cloned().unwrap_or_default();
    for ((key, _), value) in COLOR_KEYS.iter().zip(values) {
        match value {
            None => {
                colors.remove(*key);
            }
            Some(color) => {
                colors.insert(
                    (*key).to_owned(),
                    Value::String(color.to_hex().to_ascii_lowercase()),
                );
            }
        }
    }
    if colors.is_empty() {
        if let Some(object) = raw.as_object_mut() {
            object.remove("colors");
        }
    } else {
        raw["colors"] = Value::Object(colors);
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
                            let result = open_editor(owner.clone(), document, origin, cx);
                            owner.update(cx, |owner, cx| {
                                owner.busy = false;
                                if let Err(error) = result {
                                    owner.show_theme_error(format!("{error:#}"), cx);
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

fn editor_title(document: &ThemeDocument) -> &'static str {
    if document.is_media() {
        crate::tr!("media.adjust")
    } else {
        crate::tr!("theme_panel.edit")
    }
}

fn open_editor(
    owner: Entity<Switcher>,
    original: ThemeDocument,
    parent: AnyWindowHandle,
    cx: &mut App,
) -> anyhow::Result<()> {
    let (bounds, display_id) =
        crate::app::window::window_placement::centered_on_main(size(px(620.), px(700.)), cx);
    let child_owner = owner.clone();
    let title = editor_title(&original);
    let (handle, _) = open_window(
        WindowOptions {
            show: false,
            focus: false,
            is_minimizable: false,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            window_min_size: Some(size(px(580.), px(460.))),
            ..crate::app::window::window_chrome::options(title)
        },
        cx,
        move |window, cx| cx.new(|cx| ThemeEditor::new(child_owner, original, window, cx)),
    )?;
    if let Err(error) = crate::platform::native_modal::attach(parent, handle, cx) {
        let _ = cx.update_window(handle, |_, window, _| window.remove_window());
        return Err(error);
    }
    // WindowState::close_dialog does not invoke Dialog::on_close for a
    // programmatic dismissal. A native window owns its cleanup independently
    // of the save, Close, Escape, or system-close path.
    let weak_owner = owner.downgrade();
    let closed = cx.on_window_closed(move |cx, id| {
        if id != handle.window_id() {
            return;
        }
        crate::platform::native_modal::release(handle, cx);
        let weak_owner = weak_owner.clone();
        cx.defer(move |cx| {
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
        });
    });
    owner.update(cx, |owner, _| owner.theme_ui.editor_closed = Some(closed));
    cx.update_window(handle, |_, window, _| window.activate_window())?;
    Ok(())
}

impl ThemeEditor {
    fn new(
        owner: Entity<Switcher>,
        original: ThemeDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let raw: Value =
            serde_json::from_str(original.json.trim_start_matches('\u{feff}')).unwrap_or_default();
        let name = cx.new(|cx| {
            InputState::new(window, cx).default_value(
                raw["name"]
                    .as_str()
                    .or_else(|| raw["displayName"].as_str())
                    .or_else(|| raw["title"].as_str())
                    .unwrap_or_default(),
            )
        });
        let image = cx.new(|cx| InputState::new(window, cx).default_value(image_reference(&raw)));
        let parameters = ThemeParameters::from_json(&raw);
        let framing = if let Some(path) = original.media_path() {
            owner.read(cx).theme_ui.media.snapshot.framing(&path)
        } else {
            Framing::from_json(&raw["wallpaperFraming"])
        };
        let focus_values = if original.is_media() {
            [framing.x.to_string(), framing.y.to_string()]
        } else {
            theme_focus(&raw)
        };
        let slider = |value: &str| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(focus_percentage(value))
        };
        let focus_x = cx.new(|_| slider(&focus_values[0]));
        let focus_y = cx.new(|_| slider(&focus_values[1]));
        let zoom = cx.new(|_| {
            SliderState::new()
                .min(100.)
                .max(300.)
                .step(1.)
                .default_value(framing.zoom * 100.)
        });
        let effects = EditorEffects::from(owner.read(cx).theme_snapshot());
        let effect_sliders = [
            (effects.panel, 100.),
            (effects.wallpaper, 100.),
            (effects.volume, 100.),
            (effects.composer.normal, 100.),
            (effects.composer.occluded, 100.),
            (effects.blur, 24.),
        ]
        .map(|(value, max)| {
            cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(max)
                    .step(1.)
                    .default_value(f32::from(value))
            })
        });
        let colors: Vec<_> = COLOR_KEYS
            .iter()
            .map(|(key, _)| {
                let value = color_value(&raw, key);
                cx.new(|cx| {
                    let mut state = ColorPickerState::new(window, cx);
                    if let Some(value) = value {
                        state = state.default_value(value);
                    }
                    state
                })
            })
            .collect();
        let css = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("css")
                .default_value(original.css.clone().unwrap_or_default())
        });
        let mut subscriptions = [(&name, EditField::Name), (&image, EditField::Image)]
            .into_iter()
            .map(|(state, field)| {
                cx.subscribe_in(state, window, move |this, _, event, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.changed_field(Some(field), window, cx);
                    }
                })
            })
            .collect::<Vec<_>>();
        subscriptions.extend(colors.iter().enumerate().map(|(index, state)| {
            cx.subscribe_in(
                state,
                window,
                move |this, _, _: &ColorPickerEvent, window, cx| {
                    this.changed_field(Some(EditField::Color(index)), window, cx);
                },
            )
        }));
        subscriptions.push(cx.subscribe_in(&css, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.changed_field(Some(EditField::Css), window, cx);
            }
        }));
        for (axis, state) in [&focus_x, &focus_y, &zoom].into_iter().enumerate() {
            subscriptions.push(cx.subscribe_in(
                state,
                window,
                move |this, _, event, window, cx| match event {
                    SliderEvent::Change(value) => {
                        if !this.dragging_slider {
                            this.finish_slider(axis, value.start(), window, cx);
                        }
                        cx.notify();
                    }
                    SliderEvent::Release(value) => {
                        this.dragging_slider = false;
                        this.finish_slider(axis, value.start(), window, cx)
                    }
                },
            ));
        }
        for (index, state) in effect_sliders.iter().enumerate() {
            subscriptions.push(cx.subscribe_in(
                state,
                window,
                move |this, _, event, window, cx| {
                    let value = match event {
                        SliderEvent::Change(value) if !this.dragging_slider => value,
                        SliderEvent::Release(value) => {
                            this.dragging_slider = false;
                            value
                        }
                        _ => {
                            cx.notify();
                            return;
                        }
                    };
                    let target = match index {
                        0 => &mut this.effects.panel,
                        1 => &mut this.effects.wallpaper,
                        2 => &mut this.effects.volume,
                        3 => &mut this.effects.composer.normal,
                        4 => &mut this.effects.composer.occluded,
                        _ => &mut this.effects.blur,
                    };
                    *target = value.start().round() as u8;
                    this.changed(false, window, cx);
                },
            ));
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let editor = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let allow = editor
                .update(cx, |editor, cx| editor.allow_close(window, cx))
                .unwrap_or(true);
            if allow {
                crate::platform::native_modal::release(window.window_handle(), cx);
            }
            allow
        });
        let full_ui = original.full_ui;
        let mut editor = Self {
            owner,
            original,
            full_ui,
            saved_full_ui: full_ui,
            effects,
            saved_effects: effects,
            effect_sliders,
            history: History::default(),
            name,
            image,
            parameters,
            focus_x,
            focus_y,
            zoom,
            framing,
            saved_media_framing: framing,
            focus_values,
            dragging_slider: false,
            reset_theme_framing: false,
            colors,
            css,
            tab: 0,
            busy: false,
            picking: false,
            autosave: Autosave::default(),
            autosave_timer: None,
            close_requested: false,
            message: String::new(),
            error: String::new(),
            focus,
            _subscriptions: subscriptions,
        };
        editor.history.replace_current(editor.capture_form(cx));
        editor
    }

    fn capture_form(&self, cx: &App) -> EditorForm {
        EditorForm {
            name: self.name.read(cx).value().to_string(),
            image: self.image.read(cx).value().to_string(),
            parameters: self.parameters.clone(),
            framing: self.framing,
            focus_values: self.focus_values.clone(),
            reset_theme_framing: self.reset_theme_framing,
            colors: self
                .colors
                .iter()
                .map(|picker| picker.read(cx).value())
                .collect(),
            css: self.css.read(cx).value().to_string(),
            full_ui: self.full_ui,
            effects: self.effects,
        }
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.history.undo() else {
            return;
        };
        if self.name.read(cx).value().as_str() != form.name {
            self.name
                .update(cx, |state, cx| state.set_value(form.name, window, cx));
        }
        if self.image.read(cx).value().as_str() != form.image {
            self.image
                .update(cx, |state, cx| state.set_value(form.image, window, cx));
        }
        if self.css.read(cx).value().as_str() != form.css {
            self.css
                .update(cx, |state, cx| state.set_value(form.css, window, cx));
        }
        for (state, value) in self.colors.iter().zip(form.colors) {
            if state.read(cx).value() != value {
                state.update(cx, |state, cx| match value {
                    Some(value) => state.set_value(value, window, cx),
                    None => state.clear_value(window, cx),
                });
            }
        }
        self.parameters = form.parameters;
        self.framing = form.framing;
        self.focus_values = form.focus_values;
        self.reset_theme_framing = form.reset_theme_framing;
        self.full_ui = form.full_ui;
        self.effects = form.effects;
        for (state, value) in self.effect_sliders.iter().zip([
            self.effects.panel,
            self.effects.wallpaper,
            self.effects.volume,
            self.effects.composer.normal,
            self.effects.composer.occluded,
            self.effects.blur,
        ]) {
            state.update(cx, |state, cx| {
                state.set_value(f32::from(value), window, cx)
            });
        }
        for (state, value) in [
            (&self.focus_x, focus_percentage(&self.focus_values[0])),
            (&self.focus_y, focus_percentage(&self.focus_values[1])),
            (&self.zoom, self.framing.zoom * 100.),
        ] {
            state.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        self.mark_changed(false, window, cx);
    }

    fn form_json(&self, cx: &App) -> anyhow::Result<String> {
        let mut raw: Value =
            serde_json::from_str(self.original.json.trim_start_matches('\u{feff}'))?;
        anyhow::ensure!(raw.is_object(), crate::tr!("theme_editor.json_object"));
        // A media style never stores the derived name or background.
        if !self.original.is_media() {
            raw["name"] = Value::String(self.name.read(cx).value().trim().into());
            raw["image"] = Value::String(self.image.read(cx).value().trim().into());
        }
        self.parameters.apply(&mut raw)?;
        if !self.original.is_media() {
            update_theme_framing(
                &mut raw,
                self.framing,
                &self.focus_values,
                self.reset_theme_framing,
            );
        }
        let colors: Vec<_> = self
            .colors
            .iter()
            .map(|picker| picker.read(cx).value())
            .collect();
        if COLOR_KEYS
            .iter()
            .zip(&colors)
            .any(|((key, _), value)| color_value(&raw, key) != *value)
        {
            apply_colors(&mut raw, &colors);
        }
        Ok(serde_json::to_string_pretty(&raw)?)
    }

    fn set_tab(&mut self, next: usize, _: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.picking || self.tab == next || next > 2 {
            return;
        }
        self.tab = next;
        cx.notify();
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.picking || (self.tab != 0 && !self.original.is_media()) {
            return;
        }
        match self.tab {
            0 => {
                self.framing = Framing::default();
                self.reset_theme_framing = !self.original.is_media();
                self.focus_values = if self.original.is_media() {
                    ["0.5".into(), "0.5".into()]
                } else {
                    Default::default()
                };
                for (state, value) in [
                    (&self.focus_x, 50.),
                    (&self.focus_y, 50.),
                    (&self.zoom, 100.),
                ] {
                    state.update(cx, |state, cx| state.set_value(value, window, cx));
                }
            }
            1 => {
                for kind in [
                    ParameterKind::Appearance,
                    ParameterKind::SafeArea,
                    ParameterKind::TaskMode,
                ] {
                    self.parameters.set_selected(kind, None);
                }
                for state in &self.colors {
                    state.update(cx, |state, cx| state.clear_value(window, cx));
                }
            }
            _ => self
                .css
                .update(cx, |state, cx| state.set_value("", window, cx)),
        }
        self.changed(false, window, cx);
    }

    fn changed(&mut self, debounce: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .history
            .record(self.capture_form(cx), None, std::time::Instant::now())
        {
            self.mark_changed(debounce, window, cx);
        }
    }

    fn changed_field(
        &mut self,
        field: Option<EditField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .history
            .record(self.capture_form(cx), field, std::time::Instant::now())
        {
            self.mark_changed(true, window, cx);
        }
    }

    fn mark_changed(&mut self, debounce: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.autosave.changed();
        self.error.clear();
        self.message.clear();
        self.schedule_autosave(debounce, window, cx);
        cx.notify();
    }

    fn schedule_autosave(&mut self, debounce: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.autosave_timer = None;
        if !self.autosave.enabled() || !self.autosave.dirty() {
            return;
        }
        if !debounce {
            self.autosave.make_ready();
            self.try_autosave(window, cx);
            return;
        }
        let revision = self.autosave.revision();
        let origin = window.window_handle();
        self.autosave_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            cx.update(|cx| {
                let _ = cx.update_window(origin, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        if this.autosave.revision() == revision {
                            this.autosave.make_ready();
                            this.try_autosave(window, cx);
                        }
                    });
                });
            });
        }));
    }

    fn try_autosave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.autosave.can_save() && !self.busy && !self.picking {
            self.start_save(window, cx);
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        self.close_requested = true;
        if !self.busy {
            self.start_save(window, cx);
        }
        cx.notify();
    }

    fn start_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.picking {
            return;
        }
        self.autosave_timer = None;
        self.autosave.stop_retrying();
        let json = self.form_json(cx);
        let json = match json {
            Ok(json) => json,
            Err(error) => {
                self.error = format!("{error:#}");
                self.close_requested = false;
                self.autosave.stop_retrying();
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error.clear();
        self.message.clear();
        let revision = self.autosave.revision();
        let image_before = self.image.read(cx).value();
        let service = self.owner.read(cx).theme_service.clone();
        let directory = self
            .owner
            .read(cx)
            .snapshot
            .settings
            .theme_directory
            .clone();
        let original = self.original.clone();
        let full_ui = (self.full_ui != self.saved_full_ui).then_some(self.full_ui);
        let media_framing = (original.is_media() && self.framing != self.saved_media_framing)
            .then_some(self.framing);
        let css = self.css.read(cx).value().to_string();
        let origin = window.window_handle();
        let saved_effects = self.saved_effects;
        let effects = self.effects;
        let job = cx.background_spawn(async move {
            let (document, message) = service.save_editor_document(
                &directory,
                &original,
                &json,
                &css,
                (media_framing, full_ui),
            )?;
            let effects_result = if saved_effects != effects {
                service.save_editor_effects(&original.id, saved_effects, effects)
            } else {
                Ok(())
            };
            anyhow::Ok((document, message, effects_result))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            cx.update(|cx| {
                let _ = cx.update_window(origin, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.busy = false;
                        match result {
                            Ok((document, message, effects_result)) => {
                                if let Some(document) = &document {
                                    // Keep the form's own values; only mirror a
                                    // background path the save may have rewritten.
                                    if this.image.read(cx).value() == image_before
                                        && let Ok(raw) =
                                            serde_json::from_str::<Value>(&document.json)
                                    {
                                        let image = image_reference(&raw);
                                        if image != image_before.as_str() {
                                            this.image.update(cx, |state, cx| {
                                                state.set_value(image, window, cx)
                                            });
                                        }
                                    }
                                }
                                if let Some(document) = document {
                                    this.original = document;
                                    if revision == this.autosave.revision() {
                                        this.reset_theme_framing = false;
                                    }
                                }
                                if let Some(full_ui) = full_ui {
                                    this.saved_full_ui = full_ui;
                                }
                                this.history.replace_current(this.capture_form(cx));
                                if let Some(framing) = media_framing {
                                    this.saved_media_framing = framing;
                                }
                                let media_path = this.original.media_path();
                                if effects_result.is_ok() {
                                    this.saved_effects = effects;
                                    this.autosave.mark_saved(revision);
                                }
                                this.message = message.clone();
                                this.owner.update(cx, |owner, cx| {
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
                                if let Err(error) = effects_result {
                                    this.error = format!("{error:#}");
                                    this.close_requested = false;
                                    this.autosave.stop_retrying();
                                } else if this.close_requested {
                                    if this.autosave.dirty() {
                                        this.start_save(window, cx);
                                    } else {
                                        crate::platform::native_modal::release(origin, cx);
                                        window.remove_window();
                                    }
                                } else {
                                    this.try_autosave(window, cx);
                                }
                            }
                            Err(error) => {
                                this.error = format!("{error:#}");
                                this.close_requested = false;
                                this.autosave_timer = None;
                                this.autosave.stop_retrying();
                            }
                        }
                        cx.notify();
                    });
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn allow_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picking {
            return false;
        }
        if self.busy || (self.autosave.enabled() && self.autosave.dirty()) {
            self.close_requested = true;
            if !self.busy {
                self.start_save(window, cx);
            }
            cx.notify();
            return false;
        }
        true
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.allow_close(window, cx) {
            crate::platform::native_modal::release(window.window_handle(), cx);
            window.remove_window();
        }
    }

    fn finish_slider(
        &mut self,
        axis: usize,
        value: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if axis == 2 {
            if self.framing.zoom == value / 100. {
                return;
            }
            self.framing.zoom = value / 100.;
        } else {
            let position = value / 100.;
            if self.focus_values[axis].parse::<f32>().ok() == Some(position) {
                return;
            }
            self.focus_values[axis] = position.to_string();
            if axis == 0 {
                self.framing.x = position;
            } else {
                self.framing.y = position;
            }
        }
        self.changed(false, window, cx);
    }

    fn render_parameter(
        &self,
        kind: ParameterKind,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.parameters.selected(kind).map(str::to_owned);
        let owner = cx.entity().downgrade();
        Button::new(SharedString::from(format!(
            "theme-parameter:{}",
            kind.key()
        )))
        .outline()
        .w_full()
        .justify_between()
        .label(parameter_value_label(selected.as_deref()))
        .icon(IconName::ChevronDown)
        .accessibility_label(parameter_label(kind))
        .disabled(disabled)
        .dropdown_menu(move |mut menu, _, _| {
            for value in std::iter::once(None).chain(kind.values().iter().copied().map(Some)) {
                let owner = owner.clone();
                menu = menu.item(
                    PopupMenuItem::new(parameter_value_label(value))
                        .checked(value == selected.as_deref())
                        .on_click(move |_, window, cx| {
                            let _ = owner.update(cx, |editor, cx| {
                                if !editor.close_requested && !editor.picking {
                                    if editor.parameters.selected(kind) == value {
                                        return;
                                    }
                                    editor
                                        .parameters
                                        .set_selected(kind, value.map(str::to_owned));
                                    editor.changed(false, window, cx);
                                }
                            });
                        }),
                );
            }
            menu
        })
        .into_any_element()
    }

    fn render_framing(&self, disabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let effects_disabled = disabled
            || self.owner.read(cx).theme_snapshot().selected.as_deref()
                != Some(self.original.id.as_str());
        let supports_audio = self.original.id.starts_with("video:")
            || self.original.id.starts_with("wallpaper-engine:")
            || self.original.id.starts_with("wallpaper-engine-live-");
        div().flex_1().min_h_0().overflow_y_scrollbar().child(
            div()
                .flex()
                .flex_col()
                .gap_4()
                .p_3()
                // Name and background come from the media file itself.
                .children((!self.original.is_media()).then(|| {
                    form_field(
                        crate::tr!("theme_editor.name"),
                        Input::new(&self.name)
                            .id("theme-name")
                            .aria_label(crate::tr!("theme_editor.name"))
                            .disabled(disabled),
                    )
                }))
                .children((!self.original.is_media()).then(|| {
                    form_field(
                        crate::tr!("theme_editor.image"),
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Input::new(&self.image)
                                    .id("theme-background")
                                    .aria_label(crate::tr!("theme_editor.image"))
                                    .flex_1()
                                    .min_w_0()
                                    .disabled(disabled),
                            )
                            .child(
                                Button::new("choose-theme-background")
                                    .outline()
                                    .icon(IconName::FolderOpen)
                                    .label(crate::tr!("theme_editor.browse"))
                                    .disabled(disabled || self.busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.choose_background(window, cx)
                                    })),
                            ),
                    )
                }))
                .child(form_field(
                    crate::tr!("media.fit"),
                    RadioGroup::new("wallpaper-fit")
                        .layout(Axis::Horizontal)
                        .selected_index(
                            FramingMode::ALL
                                .iter()
                                .position(|mode| *mode == self.framing.mode),
                        )
                        .children([
                            Radio::new("fit-cover").label(crate::tr!("media.cover")),
                            Radio::new("fit-contain").label(crate::tr!("media.contain")),
                            Radio::new("fit-stretch").label(crate::tr!("media.stretch")),
                        ])
                        .on_change(cx.listener(|this, index, window, cx| {
                            let Some(&mode) = FramingMode::ALL.get(*index) else {
                                return;
                            };
                            if this.framing.mode != mode {
                                this.framing.mode = mode;
                                this.changed(false, window, cx);
                            }
                        })),
                ))
                .child(self.render_focus(2, disabled, cx))
                .child(self.render_focus(0, disabled, cx))
                .child(self.render_focus(1, disabled, cx))
                .child(form_field(
                    crate::tr!("media.flip_horizontal"),
                    Checkbox::new("wallpaper-flip")
                        .accessibility_label(crate::tr!("media.flip_horizontal"))
                        .checked(self.framing.flip_horizontal)
                        .disabled(disabled)
                        .on_click(cx.listener(|this, checked, window, cx| {
                            this.framing.flip_horizontal = *checked;
                            this.changed(false, window, cx);
                        })),
                ))
                .child(
                    div()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .pt_4()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .gap_4()
                                .children(
                                    [
                                        (
                                            0,
                                            "theme_controls.panel_transparency",
                                            "theme_controls.panel_transparency_0_to_100",
                                        ),
                                        (
                                            1,
                                            "theme_controls.theme_transparency",
                                            "theme_controls.wallpaper_reveal_0_to_100",
                                        ),
                                        (
                                            3,
                                            "theme_controls.composer_transparency",
                                            "theme_editor.composer_transparency",
                                        ),
                                        (
                                            4,
                                            "theme_controls.composer_occluded_transparency",
                                            "theme_editor.composer_occluded_transparency",
                                        ),
                                    ]
                                    .into_iter()
                                    .map(
                                        |(index, label, accessibility)| {
                                            let state = &self.effect_sliders[index];
                                            super::theme_list::effect_slider_column(
                                                label,
                                                state.read(cx).value().start().round() as u8,
                                                self.render_percent_slider_track(
                                                    state,
                                                    crate::app::i18n::text(accessibility),
                                                    effects_disabled,
                                                    cx,
                                                ),
                                            )
                                        },
                                    ),
                                )
                                .child({
                                    let state = &self.effect_sliders[5];
                                    let title = crate::tr!("antigravity.theme_blur");
                                    super::theme_list::effect_px_slider_column(
                                        title,
                                        state.read(cx).value().start().round() as u8,
                                        self.render_percent_slider_track(
                                            state,
                                            title,
                                            effects_disabled,
                                            cx,
                                        ),
                                    )
                                }),
                        )
                        .children(supports_audio.then(|| {
                            form_field(
                                crate::tr!("media.video_muted"),
                                Checkbox::new("theme-editor-muted")
                                    .accessibility_label(crate::tr!("media.video_muted"))
                                    .checked(self.effects.muted)
                                    .disabled(effects_disabled)
                                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                                        if this.effects.muted && !*checked {
                                            this.effects.global_muted = false;
                                        }
                                        this.effects.muted = *checked;
                                        this.changed(false, window, cx);
                                    })),
                            )
                        }))
                        .children(supports_audio.then(|| {
                            form_field(
                                crate::tr!("theme_editor.volume"),
                                self.render_percent_slider(
                                    &self.effect_sliders[2],
                                    crate::tr!("media.video_volume_range"),
                                    effects_disabled,
                                    cx,
                                ),
                            )
                        })),
                ),
        )
    }

    fn render_style(&self, disabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        div().flex_1().min_h_0().overflow_y_scrollbar().child(
            div()
                .flex()
                .flex_col()
                .gap_4()
                .p_3()
                .child(form_field(
                    crate::tr!("theme_controls.full_ui"),
                    Checkbox::new("theme-editor-full-style")
                        .accessibility_label(crate::tr!("theme_controls.full_ui"))
                        .tooltip(if self.original.is_media() {
                            crate::tr!("theme_panel.media_effects_help")
                        } else {
                            crate::tr!("theme_panel.effects_help")
                        })
                        .checked(self.full_ui)
                        .disabled(disabled)
                        .on_click(cx.listener(|this, checked, window, cx| {
                            this.full_ui = *checked;
                            this.changed(false, window, cx);
                        })),
                ))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::tr!("theme_editor.full_style_only")),
                )
                .children(
                    [
                        ParameterKind::Appearance,
                        ParameterKind::SafeArea,
                        ParameterKind::TaskMode,
                    ]
                    .into_iter()
                    .map(|kind| {
                        form_field(
                            parameter_label(kind),
                            self.render_parameter(kind, disabled, cx),
                        )
                    }),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::tr!("theme_editor.colors")),
                )
                .children(COLOR_KEYS.iter().enumerate().map(|(index, (_, label))| {
                    form_field(
                        crate::app::i18n::text(label),
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                ColorSelect::new(&self.colors[index])
                                    .flex_1()
                                    .min_w_0()
                                    .accessibility_label(crate::app::i18n::text(label))
                                    .placeholder(crate::tr!("theme_editor.color_auto")),
                            )
                            // Back to a color derived from the wallpaper.
                            .child(
                                Button::new(SharedString::from(format!(
                                    "theme-color-auto-{index}"
                                )))
                                .ghost()
                                .small()
                                .icon(IconName::X)
                                .tooltip(crate::tr!("theme_editor.color_auto_help"))
                                .disabled(disabled)
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.colors[index]
                                            .update(cx, |state, cx| state.clear_value(window, cx));
                                        this.changed(true, window, cx);
                                    },
                                )),
                            ),
                    )
                }))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::tr!("theme_editor.colors_help")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::tr!("theme_editor.help")),
                ),
        )
    }

    fn render_focus(
        &self,
        axis: usize,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (state, label, id) = match axis {
            0 => (
                &self.focus_x,
                crate::tr!("media.focus_x"),
                "theme-focus-x-auto",
            ),
            1 => (
                &self.focus_y,
                crate::tr!("media.focus_y"),
                "theme-focus-y-auto",
            ),
            _ => (&self.zoom, crate::tr!("media.zoom"), "theme-zoom"),
        };
        let auto = !self.original.is_media() && axis < 2;
        form_field(
            label,
            self.render_percent_slider(state, label, disabled, cx)
                .children(auto.then(|| {
                    Checkbox::new(id)
                        .label(crate::tr!("theme_editor.option_auto"))
                        .checked(self.focus_values[axis].is_empty())
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, checked, window, cx| {
                            this.focus_values[axis] = if *checked {
                                String::new()
                            } else {
                                let state = if axis == 0 {
                                    &this.focus_x
                                } else {
                                    &this.focus_y
                                };
                                (state.read(cx).value().start() / 100.).to_string()
                            };
                            this.changed(false, window, cx);
                        }))
                })),
        )
    }

    fn render_percent_slider(
        &self,
        state: &Entity<SliderState>,
        label: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                self.render_percent_slider_track(state, label, disabled, cx)
                    .flex_1()
                    .min_w_0(),
            )
            .child(
                div()
                    .w_12()
                    .text_right()
                    .child(format!("{:.0}%", state.read(cx).value().start())),
            )
    }

    fn render_percent_slider_track(
        &self,
        state: &Entity<SliderState>,
        label: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, _, _| {
                if !disabled && event.button == MouseButton::Left {
                    this.dragging_slider = true;
                }
            }))
            .capture_any_mouse_up(cx.listener(|this, event: &MouseUpEvent, _, _| {
                if event.button == MouseButton::Left {
                    this.dragging_slider = false;
                }
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.dragging_slider = false;
                }),
            )
            .child(
                Slider::new(state)
                    .w_full()
                    .accessibility_label(label)
                    .disabled(disabled),
            )
    }

    fn choose_background(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.picking {
            return;
        }
        self.picking = true;
        let editor = cx.entity().downgrade();
        let origin = window.window_handle();
        cx.defer(move |cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(crate::tr!("theme_editor.choose_image").into()),
            });
            cx.spawn(async move |cx| {
                let result = receiver.await;
                cx.update(|cx| {
                    let _ = cx.update_window(origin, |_, window, cx| {
                        let _ = editor.update(cx, |this, cx| {
                            this.picking = false;
                            match result {
                                Ok(Ok(Some(paths))) => {
                                    if let Some(path) = paths.first() {
                                        this.image.update(cx, |input, cx| {
                                            input.set_value(
                                                path.to_string_lossy().to_string(),
                                                window,
                                                cx,
                                            )
                                        });
                                        this.changed(false, window, cx);
                                    }
                                }
                                Ok(Ok(None)) => {}
                                Ok(Err(error)) => this.error = format!("{error:#}"),
                                Err(error) => this.error = format!("{error:#}"),
                            }
                            this.try_autosave(window, cx);
                            cx.notify();
                        });
                    });
                });
            })
            .detach();
        });
        cx.notify();
    }
}

fn image_reference(raw: &Value) -> &str {
    [
        "image",
        "backgroundImage",
        "imagePath",
        "backgroundPath",
        "wallpaper",
    ]
    .into_iter()
    .find_map(|key| raw[key].as_str().filter(|value| !value.is_empty()))
    .or_else(|| raw["background"]["image"].as_str())
    .unwrap_or_default()
}

fn form_field(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .w_full()
        .min_w_0()
        .gap_3()
        .child(div().w(rems(11.)).flex_shrink_0().text_sm().child(label))
        .child(div().flex_1().min_w_0().child(control))
}

fn focus_percentage(value: &str) -> f32 {
    value
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
        .unwrap_or(0.5)
        * 100.
}

fn theme_focus(raw: &Value) -> [String; 2] {
    [("x", "focusX"), ("y", "focusY")].map(|(axis, legacy)| {
        match raw["wallpaperFraming"]
            .get(axis)
            .unwrap_or(&raw["art"][legacy])
        {
            Value::Number(value) => value.to_string(),
            Value::String(value) => value.clone(),
            _ => String::new(),
        }
    })
}

fn update_theme_framing(raw: &mut Value, frame: Framing, focus: &[String; 2], reset: bool) {
    let old_focus = theme_focus(raw);
    let old = Framing::from_json(&raw["wallpaperFraming"]);
    if !reset
        && *focus == old_focus
        && old.mode == frame.mode
        && old.zoom == frame.zoom
        && old.flip_horizontal == frame.flip_horizontal
    {
        return;
    }
    let mut output = raw["wallpaperFraming"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let next = frame.json();
    for (key, changed) in [
        ("mode", old.mode != frame.mode),
        ("zoom", old.zoom != frame.zoom),
        (
            "flipHorizontal",
            old.flip_horizontal != frame.flip_horizontal,
        ),
    ] {
        if reset {
            output.remove(key);
        }
        if changed && (!reset || next[key] != Framing::default().json()[key]) {
            output.insert(key.into(), next[key].clone());
        }
    }
    for (index, (axis, legacy)) in [("x", "focusX"), ("y", "focusY")].into_iter().enumerate() {
        if reset || focus[index] != old_focus[index] {
            if let Some(value) = focus[index]
                .parse::<f64>()
                .ok()
                .filter(|value| (0.0..=1.0).contains(value))
            {
                output.insert(axis.into(), serde_json::json!(value));
            } else {
                output.remove(axis);
                if let Some(art) = raw["art"].as_object_mut() {
                    art.remove(legacy);
                }
            }
        }
    }
    if !output.is_empty() {
        raw["wallpaperFraming"] = Value::Object(output);
    } else if let Some(object) = raw.as_object_mut() {
        object.remove("wallpaperFraming");
    }
}

fn parameter_label(kind: ParameterKind) -> &'static str {
    match kind {
        ParameterKind::Appearance => crate::tr!("theme_editor.appearance"),
        ParameterKind::SafeArea => crate::tr!("theme_editor.safe_area"),
        ParameterKind::TaskMode => crate::tr!("theme_editor.task_mode"),
    }
}

fn parameter_value_label(value: Option<&str>) -> String {
    let label = match value {
        None => return crate::tr!("theme_editor.option_default").into(),
        Some("auto") => crate::tr!("theme_editor.option_auto"),
        Some("light") => crate::tr!("theme_editor.option_light"),
        Some("dark") => crate::tr!("theme_editor.option_dark"),
        Some("left") => crate::tr!("theme_editor.option_left"),
        Some("right") => crate::tr!("theme_editor.option_right"),
        Some("center") => crate::tr!("theme_editor.option_center"),
        Some("none") => crate::tr!("theme_editor.option_none"),
        Some("full") => crate::tr!("theme_editor.option_full"),
        Some("ambient") => crate::tr!("theme_editor.option_ambient"),
        Some("banner") => crate::tr!("theme_editor.option_banner"),
        Some("off") => crate::tr!("theme_editor.option_off"),
        Some(value) => return value.into(),
    };
    format!("{label} ({})", value.unwrap())
}

impl Render for ThemeEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.close_requested || self.picking;
        let media = self.original.is_media();
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .text_sm()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .key_context("ThemeEditor")
            .on_action(cx.listener(|this, _: &SaveTheme, window, cx| {
                if !window.has_active_dialog(cx) {
                    this.save(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseAuxiliary, window, cx| {
                if !window.has_active_dialog(cx) {
                    this.request_close(window, cx);
                }
            }))
            .child(
                crate::app::window::window_chrome::modal_title_bar(editor_title(&self.original))
                    .on_close_window(cx.listener(|this, _, window, cx| {
                        this.request_close(window, cx);
                    })),
            )
            .child(
                TabBar::new("theme-editor-tabs")
                    .folder()
                    .px_3()
                    .flex_shrink_0()
                    .selected_index(self.tab)
                    .child(
                        Tab::new()
                            .label(crate::tr!("media.adjust"))
                            .disabled(disabled || self.busy),
                    )
                    .child(
                        Tab::new()
                            .label(crate::tr!("theme_editor.full_style_tab"))
                            .disabled(disabled || self.busy),
                    )
                    .child(
                        Tab::new()
                            .label("theme.css")
                            .disabled(disabled || self.busy),
                    )
                    .on_click(
                        cx.listener(|this, index, window, cx| this.set_tab(*index, window, cx)),
                    ),
            )
            .child(match self.tab {
                0 => self.render_framing(disabled, cx).into_any_element(),
                1 => self.render_style(disabled, cx).into_any_element(),
                _ => div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .py_1()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(crate::tr!("theme_editor.full_style_only")),
                            )
                            .child(css_help::button(disabled)),
                    )
                    .child(
                        Editor::new(&self.css)
                            .w_full()
                            .flex_1()
                            .h(relative(1.))
                            .min_h_0()
                            .readonly(disabled)
                            .aria_label("theme.css"),
                    )
                    .into_any_element(),
            })
            .children((!self.error.is_empty()).then(|| {
                div()
                    .px_3()
                    .py_2()
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(self.error.clone())
            }))
            .children(
                (self.error.is_empty()
                    && (self.busy || self.autosave.dirty() || !self.message.is_empty()))
                .then(|| {
                    div()
                        .px_3()
                        .py_1()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(if self.busy {
                            crate::tr!("theme_editor.saving").to_owned()
                        } else if self.autosave.dirty() {
                            crate::tr!("theme_editor.unsaved").to_owned()
                        } else {
                            self.message.clone()
                        })
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .flex_shrink_0()
                    .child(
                        Button::new("undo-theme-editor")
                            .outline()
                            .icon(IconName::Undo2)
                            .tooltip(crate::tr!("theme_editor.undo"))
                            .accessibility_label(crate::tr!("theme_editor.undo"))
                            .disabled(disabled || !self.history.can_undo())
                            .on_click(cx.listener(|this, _, window, cx| this.undo(window, cx))),
                    )
                    .children((media || self.tab == 0).then(|| {
                        Button::new("reset-editor-theme")
                            .outline()
                            .icon(IconName::RotateCcw)
                            .label(crate::tr!("theme_editor.reset_tab"))
                            .disabled(disabled || self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.reset(window, cx)))
                    }))
                    // A media style has no theme folder to reveal.
                    .children((!media).then(|| {
                        Button::new("open-editor-theme-folder")
                            .outline()
                            .icon(IconName::FolderOpen)
                            .label(crate::tr!("theme_controls.open_theme_folder"))
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.open_with_system(&PathBuf::from(&this.original.id))
                            }))
                    }))
                    .child(div().flex_1())
                    .child(
                        Checkbox::new("theme-editor-autosave")
                            .label(crate::tr!("theme_editor.autosave"))
                            .checked(self.autosave.enabled())
                            .disabled(disabled)
                            .on_click(cx.listener(|this, checked, window, cx| {
                                this.autosave.set_enabled(*checked);
                                this.schedule_autosave(true, window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cancel-theme-editor")
                            .outline()
                            .label(crate::tr!("desktop.close"))
                            .disabled(disabled)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.request_close(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("save-theme-editor")
                            .primary()
                            .icon(IconName::Save)
                            .label(if self.busy {
                                crate::tr!("theme_editor.saving")
                            } else {
                                crate::tr!("theme_editor.save")
                            })
                            .disabled(disabled || self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Framing, theme_focus, update_theme_framing};
    use serde_json::json;

    #[test]
    fn changing_or_resetting_theme_framing_preserves_unrelated_theme_fields() {
        let mut raw = json!({
            "name": "Existing", "image": "background.png",
            "art": {"focusX": 0.2, "safeArea": "left", "taskMode": "banner"},
            "colors": {"accent": "#123456"}
        });
        let focus = theme_focus(&raw);
        update_theme_framing(
            &mut raw,
            Framing {
                zoom: 2.,
                ..Framing::default()
            },
            &focus,
            false,
        );
        assert_eq!(raw["wallpaperFraming"], json!({"zoom": 2.}));
        assert_eq!(theme_focus(&raw), focus);
        update_theme_framing(&mut raw, Framing::default(), &Default::default(), true);
        assert_eq!(
            raw,
            json!({
                "name": "Existing", "image": "background.png",
                "art": {"safeArea": "left", "taskMode": "banner"},
                "colors": {"accent": "#123456"}
            })
        );
    }
}
