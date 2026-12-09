//! Standalone native modal editor for Antigravity custom translation rules
//! (`antigravity-custom-translations.txt`), mirroring Codex's `config.toml` editor.
use super::AntigravityPanel;
use super::localization::{
    custom_translation_stats, parse_custom_translations, save_custom_translations_text,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, StyledExt,
    button::{Button, ButtonVariants},
    input::{Editor, EditorState},
};
use gpui_kit::*;
use std::path::PathBuf;

actions!(custom_rules_window, [SaveCustomRules, CloseCustomRules]);

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-s"
            } else {
                "ctrl-s"
            },
            SaveCustomRules,
            Some("CustomRulesWindow"),
        ),
        KeyBinding::new("escape", CloseCustomRules, Some("CustomRulesWindow")),
    ]);
}

pub(crate) fn open(
    panel: Entity<AntigravityPanel>,
    parent: AnyWindowHandle,
    path: PathBuf,
    initial_text: String,
    cx: &mut App,
) {
    cx.defer(move |cx| {
        if crate::platform::native_modal::activate(cx) {
            return;
        }
        if activate_existing(&panel, cx).is_some() {
            return;
        }
        let default_size = size(px(640.), px(520.));
        let minimum_size = size(px(480.), px(360.));
        let (bounds, display_id) =
            crate::app::window::window_placement::centered_on_main(default_size, cx);
        let title = crate::tr!("antigravity.custom_rules_editor_title");
        let options = WindowOptions {
            show: false,
            focus: false,
            is_minimizable: false,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            window_min_size: Some(minimum_size),
            ..crate::app::window::window_chrome::options(title)
        };
        let child_panel = panel.clone();
        let opened = open_window(options, cx, move |window, cx| {
            crate::app::appearance::watch(window, cx);
            cx.new(|cx| CustomRulesWindow::new(child_panel, path, initial_text, window, cx))
        })
        .and_then(|(handle, _)| {
            let result = crate::platform::native_modal::attach(parent, handle, cx);
            if let Err(error) = result {
                let _ = cx.update_window(handle, |_, window, _| window.remove_window());
                return Err(error);
            }
            let _ = cx.update_window(handle, |_, window, _| window.activate_window());
            Ok(handle)
        });
        match opened {
            Ok(handle) => {
                panel.update(cx, |panel, _| panel.set_rules_window(Some(handle)));
            }
            Err(error) => {
                panel.update(cx, |panel, cx| {
                    panel.report_shell_error(
                        crate::tr!(
                            "auxiliary_window.could_not_open_the_window";
                            error = format!("{:#}", error)
                        ),
                        cx,
                    );
                });
            }
        }
    });
}

fn activate_existing(panel: &Entity<AntigravityPanel>, cx: &mut App) -> Option<AnyWindowHandle> {
    let handle = panel.read(cx).rules_window()?;
    if cx
        .update_window(handle, |_, window, _| window.activate_window())
        .is_ok()
    {
        return Some(handle);
    }
    panel.update(cx, |panel, _| panel.clear_rules_window(handle));
    None
}

pub(crate) struct CustomRulesWindow {
    panel: Entity<AntigravityPanel>,
    path: PathBuf,
    editor: Entity<EditorState>,
    original: String,
    discard_pending: bool,
    error: String,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl CustomRulesWindow {
    pub(crate) fn new(
        panel: Entity<AntigravityPanel>,
        path: PathBuf,
        original: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.new(|cx| EditorState::new(window, cx).default_value(original.clone()));
        let editor_observer = cx.observe(&editor, |this, _, cx| {
            this.discard_pending = false;
            this.error.clear();
            cx.notify();
        });
        let view = cx.entity().downgrade();
        let close_panel = panel.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let allow = view
                .update(cx, |this, cx| this.can_close(cx))
                .unwrap_or(true);
            if allow {
                let handle = window.window_handle();
                if let Some(panel) = close_panel.upgrade() {
                    panel.update(cx, |panel, _| panel.clear_rules_window(handle));
                }
                crate::platform::native_modal::release(handle, cx);
            }
            allow
        });
        let focus = cx.focus_handle().tab_stop(true);
        Self {
            panel,
            path,
            editor,
            original,
            discard_pending: false,
            error: String::new(),
            focus,
            _subscriptions: vec![editor_observer],
        }
    }

    fn is_dirty(&self, cx: &App) -> bool {
        self.editor.read(cx).value().as_ref() != self.original
    }

    fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_dirty(cx) && !self.discard_pending {
            self.discard_pending = true;
            cx.notify();
            return false;
        }
        true
    }

    fn close_window(&self, window: &mut Window, cx: &mut App) {
        let handle = window.window_handle();
        self.panel
            .update(cx, |panel, _| panel.clear_rules_window(handle));
        crate::platform::native_modal::release(handle, cx);
        window.remove_window();
    }

    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_close(cx) {
            self.close_window(window, cx);
        }
    }

    fn save_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).value().to_string();
        match save_custom_translations_text(&self.path, &text) {
            Ok(()) => {
                let normalized = text.replace("\r\n", "\n");
                self.original = normalized.clone();
                self.discard_pending = false;
                self.error.clear();
                self.panel.update(cx, |panel, cx| {
                    panel.apply_saved_custom_rules(normalized, cx);
                });
                self.close_window(window, cx);
            }
            Err(error) => {
                self.error = format!("{error:#}");
                cx.notify();
            }
        }
    }

    fn ensure_file_exists_for_external(&mut self) -> bool {
        if self.path.exists() {
            return true;
        }
        let template = format!("{}\n", crate::tr!("antigravity.custom_rules_placeholder"));
        if let Err(error) = save_custom_translations_text(&self.path, &template) {
            self.error = format!("{error:#}");
            return false;
        }
        true
    }
}

impl Render for CustomRulesWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.is_dirty(cx);
        let rules = parse_custom_translations(self.editor.read(cx).value().as_ref());
        let stats = custom_translation_stats(&rules);
        let summary = if stats.total == 0 {
            crate::tr!("antigravity.custom_rules_empty").to_owned()
        } else {
            crate::tr!(
                "antigravity.custom_rules_count";
                total = stats.total,
                translated = stats.translated,
                kept = stats.kept_english
            )
        };
        let filename = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "antigravity-custom-translations.txt".into());
        let heading = if dirty {
            format!("{filename} *")
        } else {
            filename
        };
        let title = crate::tr!("antigravity.custom_rules_editor_title");
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;

        div()
            .id("antigravity-custom-rules-window")
            .test_support()
            .track_focus(&self.focus)
            .key_context("CustomRulesWindow")
            .on_action(cx.listener(|this, _: &SaveCustomRules, window, cx| {
                this.save_and_close(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseCustomRules, window, cx| {
                this.request_close(window, cx);
            }))
            .v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_sm()
            .child(
                crate::app::window::window_chrome::title_bar(title).on_close_window(cx.listener(
                    |this, _, window, cx| {
                        this.request_close(window, cx);
                    },
                )),
            )
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().font_semibold().truncate().child(heading))
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .text_color(muted)
                                            .child(summary),
                                    ),
                            )
                            .child(
                                Button::new("custom-rules-open-folder")
                                    .outline()
                                    .icon(IconName::FolderOpen)
                                    .flex_shrink_0()
                                    .accessibility_label(crate::tr!(
                                        "antigravity.custom_rules_open_dir"
                                    ))
                                    .tooltip(crate::tr!("antigravity.custom_rules_open_dir"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.ensure_file_exists_for_external() {
                                            let path = this.path.clone();
                                            cx.defer(move |cx| cx.reveal_path(&path));
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("custom-rules-open-externally")
                                    .outline()
                                    .icon(IconName::ExternalLink)
                                    .flex_shrink_0()
                                    .accessibility_label(crate::tr!(
                                        "antigravity.custom_rules_open_file"
                                    ))
                                    .tooltip(crate::tr!("antigravity.custom_rules_open_file"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.ensure_file_exists_for_external() {
                                            let path = this.path.clone();
                                            cx.defer(move |cx| cx.open_with_system(&path));
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .v_flex()
                            .flex_shrink_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(muted)
                                    .child(self.path.display().to_string()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(crate::tr!("antigravity.custom_rules_help")),
                            ),
                    )
                    .child(
                        Editor::new(&self.editor)
                            .h(relative(1.))
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .aria_label(crate::tr!("antigravity.custom_rules_title")),
                    )
                    .children(self.discard_pending.then(|| {
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(cx.theme().warning)
                            .child(crate::tr!(
                                "config_editor.you_have_unsaved_changes_save_before_closing_or_choose"
                            ))
                    }))
                    .children((!self.error.is_empty()).then(|| {
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .child(self.error.clone())
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        Button::new("custom-rules-cancel")
                            .outline()
                            .label(if self.discard_pending {
                                crate::tr!("auxiliary_window.discard_changes")
                            } else {
                                crate::tr!("native_prompt.cancel")
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_close(window, cx);
                            })),
                    )
                    .child(
                        Button::new("custom-rules-save")
                            .primary()
                            .icon(IconName::Save)
                            .label(crate::tr!("antigravity.custom_rules_save_apply"))
                            .disabled(!dirty)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_and_close(window, cx);
                            })),
                    ),
            )
    }
}
