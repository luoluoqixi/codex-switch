mod autosave;
mod parameters;

use super::*;
use crate::themes::ThemeDocument;
use autosave::Autosave;
use gpui_kit::component::{
    Colorize as _,
    color_picker::{ColorPickerEvent, ColorPickerState, ColorSelect},
    input::{Editor, EditorState},
    scroll::ScrollableElement,
    slider::{Slider, SliderEvent, SliderState},
    tab::{Tab, TabBar},
};
use parameters::{ParameterKind, ThemeParameters};
use serde_json::Value;

struct ThemeEditor {
    owner: Entity<Switcher>,
    original: ThemeDocument,
    name: Entity<InputState>,
    image: Entity<InputState>,
    parameters: ThemeParameters,
    focus_x: Entity<SliderState>,
    focus_y: Entity<SliderState>,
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
    pub(super) fn edit_theme(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.loaded
            || self.operation_pending()
            || self.theme_ui.editor_closed.is_some()
            || crate::native_modal::active(cx).is_some()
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
        crate::tr!("media.edit_style")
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
        crate::window_placement::centered_on_main(size(px(620.), px(700.)), cx);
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
            ..crate::window_chrome::options(title)
        },
        cx,
        move |window, cx| cx.new(|cx| ThemeEditor::new(child_owner, original, window, cx)),
    )?;
    if let Err(error) = crate::native_modal::attach(parent, handle, cx) {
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
        crate::native_modal::release(handle, cx);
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
        let slider = |value: &str| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(focus_percentage(value))
        };
        let focus_x = cx.new(|_| slider(&parameters.focus_x));
        let focus_y = cx.new(|_| slider(&parameters.focus_y));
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
        let mut subscriptions = [&name, &image]
            .into_iter()
            .map(|state| {
                cx.subscribe_in(state, window, |this, _, event, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.changed(true, window, cx);
                    }
                })
            })
            .collect::<Vec<_>>();
        subscriptions.extend(colors.iter().map(|state| {
            cx.subscribe_in(
                state,
                window,
                |this, _, _: &ColorPickerEvent, window, cx| {
                    this.changed(true, window, cx);
                },
            )
        }));
        subscriptions.push(cx.subscribe_in(&css, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.changed(true, window, cx);
            }
        }));
        for (horizontal, state) in [(true, &focus_x), (false, &focus_y)] {
            subscriptions.push(cx.subscribe_in(
                state,
                window,
                move |this, _, event, window, cx| match event {
                    SliderEvent::Change(value) => {
                        let value = format!("{:.2}", value.start() / 100.);
                        let focus = if horizontal {
                            &mut this.parameters.focus_x
                        } else {
                            &mut this.parameters.focus_y
                        };
                        if *focus != value {
                            *focus = value;
                            this.changed(true, window, cx);
                        }
                    }
                    SliderEvent::Release(_) => {
                        this.release_focus(window, cx);
                    }
                },
            ));
        }
        let focus = cx.focus_handle();
        name.focus_handle(cx).focus(window, cx);
        let editor = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let allow = editor
                .update(cx, |editor, cx| editor.allow_close(window, cx))
                .unwrap_or(true);
            if allow {
                crate::native_modal::release(window.window_handle(), cx);
            }
            allow
        });
        Self {
            owner,
            original,
            name,
            image,
            parameters,
            focus_x,
            focus_y,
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
        }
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
        let colors: Vec<_> = self
            .colors
            .iter()
            .map(|picker| picker.read(cx).value())
            .collect();
        apply_colors(&mut raw, &colors);
        Ok(serde_json::to_string_pretty(&raw)?)
    }

    fn set_tab(&mut self, next: usize, _: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.picking || self.tab == next || next > 1 {
            return;
        }
        self.tab = next;
        cx.notify();
    }

    /// Discard every edit: a theme returns to its saved files, a media style to
    /// the built-in defaults. Media resets are persisted and reapplied at once.
    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.picking {
            return;
        }
        self.busy = true;
        self.autosave_timer = None;
        self.autosave.stop_retrying();
        self.error.clear();
        self.message.clear();
        let service = self.owner.read(cx).theme_service.clone();
        let directory = self
            .owner
            .read(cx)
            .snapshot
            .settings
            .theme_directory
            .clone();
        let id = self.original.id.clone();
        let origin = window.window_handle();
        let job = cx.background_spawn(async move {
            if crate::themes::media_style_key(&id).is_some() {
                service.reset_media_style(&id)
            } else {
                service.read_document(&directory, &id)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            cx.update(|cx| {
                let _ = cx.update_window(origin, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.busy = false;
                        match result {
                            Ok(document) => {
                                this.apply_document(document, window, cx);
                                this.autosave.mark_saved(this.autosave.revision());
                                this.message = crate::tr!("theme_editor.reset_done").into();
                                this.owner.update(cx, |owner, cx| {
                                    owner.message = crate::tr!("theme_editor.reset_done").into();
                                    owner.is_error = false;
                                    owner.app_revision += 1;
                                    owner.refresh_themes(cx);
                                    cx.notify();
                                });
                            }
                            Err(error) => this.error = format!("{error:#}"),
                        }
                        cx.notify();
                    });
                });
            });
        })
        .detach();
        cx.notify();
    }

    /// Replace every field with a document; used when the editor opens or resets.
    fn apply_document(
        &mut self,
        document: ThemeDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw: Value =
            serde_json::from_str(document.json.trim_start_matches('\u{feff}')).unwrap_or_default();
        let name = raw["name"]
            .as_str()
            .or_else(|| raw["displayName"].as_str())
            .or_else(|| raw["title"].as_str())
            .unwrap_or_default();
        self.name
            .update(cx, |state, cx| state.set_value(name, window, cx));
        self.image.update(cx, |state, cx| {
            state.set_value(image_reference(&raw), window, cx)
        });
        for (index, (key, _)) in COLOR_KEYS.iter().enumerate() {
            let value = color_value(&raw, key);
            self.colors[index].update(cx, |state, cx| match value {
                Some(value) => state.set_value(value, window, cx),
                None => state.clear_value(window, cx),
            });
        }
        self.css.update(cx, |state, cx| {
            state.set_value(document.css.clone().unwrap_or_default(), window, cx)
        });
        self.parameters = ThemeParameters::from_json(&raw);
        self.sync_focus_sliders(window, cx);
        self.original = document;
    }

    fn changed(&mut self, debounce: bool, window: &mut Window, cx: &mut Context<Self>) {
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
        let css = self.css.read(cx).value().to_string();
        let origin = window.window_handle();
        let job = cx.background_spawn(async move {
            service.save_document(&directory, &original, &json, &css)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            cx.update(|cx| {
                let _ = cx.update_window(origin, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.busy = false;
                        match result {
                            Ok((document, message)) => {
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
                                }
                                this.autosave.mark_saved(revision);
                                this.message = message.clone();
                                this.owner.update(cx, |owner, cx| {
                                    owner.message = message;
                                    owner.is_error = false;
                                    owner.app_revision += 1;
                                    owner.refresh_themes(cx);
                                    cx.notify();
                                });
                                if this.close_requested {
                                    if this.autosave.dirty() {
                                        this.start_save(window, cx);
                                    } else {
                                        crate::native_modal::release(origin, cx);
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
            crate::native_modal::release(window.window_handle(), cx);
            window.remove_window();
        }
    }

    fn sync_focus_sliders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (state, value) in [
            (&self.focus_x, &self.parameters.focus_x),
            (&self.focus_y, &self.parameters.focus_y),
        ] {
            state.update(cx, |state, cx| {
                state.set_value(focus_percentage(value), window, cx)
            });
        }
    }

    fn release_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.autosave.set_adjusting(false);
        self.autosave_timer = None;
        self.autosave.make_ready();
        self.try_autosave(window, cx);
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

    fn render_basic(&self, disabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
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
                // Focus follows "Adjust framing", which every media item has.
                .children(
                    (!self.original.is_media()).then(|| self.render_focus(true, disabled, cx)),
                )
                .children(
                    (!self.original.is_media()).then(|| self.render_focus(false, disabled, cx)),
                )
                .children((!self.original.is_media()).then(|| {
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::tr!("theme_editor.focus_help"))
                }))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::tr!("theme_editor.colors")),
                )
                .children(COLOR_KEYS.iter().enumerate().map(|(index, (_, label))| {
                    form_field(
                        crate::i18n::text(label),
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                ColorSelect::new(&self.colors[index])
                                    .flex_1()
                                    .min_w_0()
                                    .accessibility_label(crate::i18n::text(label))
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
        horizontal: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (state, value, label, id) = if horizontal {
            (
                &self.focus_x,
                &self.parameters.focus_x,
                crate::tr!("theme_editor.focus_x"),
                "theme-focus-x-auto",
            )
        } else {
            (
                &self.focus_y,
                &self.parameters.focus_y,
                crate::tr!("theme_editor.focus_y"),
                "theme-focus-y-auto",
            )
        };
        form_field(
            label,
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .capture_any_mouse_down(cx.listener(
                            move |this, event: &MouseDownEvent, _, _| {
                                if !disabled && event.button == MouseButton::Left {
                                    this.autosave.set_adjusting(true);
                                }
                            },
                        ))
                        .capture_any_mouse_up(cx.listener(
                            |this, event: &MouseUpEvent, window, cx| {
                                if event.button == MouseButton::Left && this.autosave.adjusting() {
                                    this.release_focus(window, cx);
                                }
                            },
                        ))
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if this.autosave.adjusting() {
                                    this.release_focus(window, cx);
                                }
                            }),
                        )
                        .child(
                            Slider::new(state)
                                .accessibility_label(label)
                                .disabled(disabled),
                        ),
                )
                .child(div().w_12().text_right().child(if value.is_empty() {
                    "—".to_owned()
                } else {
                    value.clone()
                }))
                .child(
                    Checkbox::new(id)
                        .label(crate::tr!("theme_editor.option_auto"))
                        .checked(value.is_empty())
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, checked, window, cx| {
                            let state = if horizontal {
                                &this.focus_x
                            } else {
                                &this.focus_y
                            };
                            let value = if *checked {
                                String::new()
                            } else {
                                format!("{:.2}", state.read(cx).value().start() / 100.)
                            };
                            if horizontal {
                                this.parameters.focus_x = value;
                            } else {
                                this.parameters.focus_y = value;
                            }
                            this.changed(false, window, cx);
                        })),
                ),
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
            .on_action(cx.listener(|this, _: &SaveTheme, window, cx| this.save(window, cx)))
            .on_action(
                cx.listener(|this, _: &CloseAuxiliary, window, cx| this.request_close(window, cx)),
            )
            .child(
                crate::window_chrome::modal_title_bar(editor_title(&self.original))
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
                            .label(crate::tr!("theme_editor.basic"))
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
                0 => self.render_basic(disabled, cx).into_any_element(),
                _ => Editor::new(&self.css)
                    .w_full()
                    .flex_1()
                    .h(relative(1.))
                    .min_h_0()
                    .readonly(disabled)
                    .aria_label("theme.css")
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
                        Button::new("reset-editor-theme")
                            .outline()
                            .icon(IconName::RotateCcw)
                            .label(crate::tr!("theme_editor.reset"))
                            .tooltip(if self.original.is_media() {
                                crate::tr!("theme_editor.reset_help_media")
                            } else {
                                crate::tr!("theme_editor.reset_help_theme")
                            })
                            .disabled(disabled || self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.reset(window, cx))),
                    )
                    // A media style has no theme folder to reveal.
                    .children((!self.original.is_media()).then(|| {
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
