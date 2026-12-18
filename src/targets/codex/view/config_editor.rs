mod discovery;
mod draft;
mod visual;
use super::auxiliary_window::{AuxiliaryWindow, WindowContent};
use super::*;
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::tab::{Tab, TabBar};

pub(super) struct ConfigEditor {
    pub(super) documents: Vec<Document>,
    form: Result<visual::Form, String>,
    visual_focus: FocusHandle,
    generation: u64,
    active: usize,
    pub(super) discard_pending: bool,
}

pub(super) struct Document {
    pub(super) file: ConfigFile,
    pub(super) state: Entity<EditorState>,
    original: Option<String>,
    read_error: Option<String>,
}

impl Document {
    fn is_dirty(&self, cx: &App) -> bool {
        self.read_error.is_none()
            && self.state.read(cx).value().as_ref() != self.original.as_deref().unwrap_or("{}")
    }

    pub(super) fn can_save(&self, cx: &App) -> bool {
        self.read_error.is_none() && (self.original.is_none() || self.is_dirty(cx))
    }
}

impl ConfigEditor {
    pub(super) fn new(
        files: EditorFiles,
        window: &mut Window,
        cx: &mut Context<AuxiliaryWindow>,
    ) -> Self {
        let mut document =
            |file, language, original: Option<String>, read_error: Option<String>| {
                let initial = if read_error.is_some() {
                    ""
                } else {
                    original.as_deref().unwrap_or("{}")
                };
                let state = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language(language)
                        .default_value(initial.to_owned())
                });
                Document {
                    file,
                    state,
                    original,
                    read_error,
                }
            };
        let (auth, error) = match files.auth.transpose() {
            Ok(auth) => (auth, None),
            Err(error) => (None, Some(error)),
        };
        let documents = if files.json {
            vec![document(
                ConfigFile::Json,
                "json",
                (!files.missing).then_some(files.config),
                None,
            )]
        } else {
            vec![
                document(ConfigFile::Config, "toml", Some(files.config), None),
                document(ConfigFile::Auth, "json", auth, error),
            ]
        };
        let mut editor = Self {
            documents,
            form: Err(String::new()),
            generation: 0,
            visual_focus: cx.focus_handle().tab_stop(true),
            active: 0,
            discard_pending: false,
        };
        editor.rebuild(None, window, cx);
        editor
    }

    pub(super) fn is_dirty(&self, cx: &App) -> bool {
        self.documents.iter().any(|doc| doc.is_dirty(cx)) || self.visual_dirty(cx)
    }

    fn visual_dirty(&self, cx: &App) -> bool {
        self.active == 0 && self.form.as_ref().is_ok_and(|f| f.dirty(cx))
    }
    pub(super) fn can_save(&self, cx: &App) -> bool {
        self.current().can_save(cx) || self.visual_dirty(cx)
    }
    pub(super) fn current(&self) -> &Document {
        &self.documents[self.active.saturating_sub(1)]
    }

    pub(super) fn mark_saved(&mut self, file: ConfigFile, contents: String) {
        if let Some(doc) = self.documents.iter_mut().find(|doc| doc.file == file) {
            doc.original = Some(contents);
        }
        self.discard_pending = false;
    }
}

impl AuxiliaryWindow {
    pub(super) fn save_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let WindowContent::Editor(editor) = &mut self.content else {
            return;
        };
        if self.owner.read(cx).operation_pending() {
            return;
        }
        if let Err(error) = editor.sync(window, cx) {
            self.error = error.to_string();
            cx.notify();
            return;
        }
        let doc = editor.current();
        if !doc.can_save(cx) || self.owner.read(cx).operation_pending() {
            return;
        }
        let operation = Operation::SaveConfig(
            doc.file,
            doc.original.clone(),
            doc.state.read(cx).value().to_string(),
        );
        self.run(operation, window, cx);
    }

    pub(super) fn render_editor(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let WindowContent::Editor(editor) = &self.content else {
            unreachable!()
        };
        let doc = editor.current();
        let file = doc.file.name();
        let root = self.owner.read(cx).store.root().join(file);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_2()
            .key_context("ConfigEditor")
            .on_action(
                cx.listener(|this, _: &SaveConfigFile, window, cx| this.save_editor(window, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        TabBar::new("config-files")
                            .segmented()
                            .selected_index(editor.active)
                            .child(Tab::new().label(crate::tr!("visual.tab")))
                            .children(editor.documents.iter().enumerate().map(|(i, document)| {
                                let name = document.file.name();
                                Tab::new().label(
                                    if document.is_dirty(cx) || (i == 0 && editor.visual_dirty(cx))
                                    {
                                        format!("{name} *")
                                    } else {
                                        name.to_string()
                                    },
                                )
                            }))
                            .on_click(cx.listener(|this, index, window, cx| {
                                if let WindowContent::Editor(editor) = &mut this.content
                                    && editor.active != *index
                                    && !this.owner.read(cx).operation_pending()
                                {
                                    if let Err(error) = editor.sync(window, cx) {
                                        this.error = error.to_string();
                                        cx.notify();
                                        return;
                                    }
                                    if *index == 0 {
                                        editor.rebuild(None, window, cx);
                                    }
                                    editor.active = *index;
                                    this.message.clear();
                                    this.error.clear();
                                    editor.focus(cx).focus(window, cx);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("editor-open-folder")
                            .outline()
                            .icon(IconName::FolderOpen)
                            .flex_shrink_0()
                            .tooltip(crate::tr!(
                                "config_editor.open_the_folder_containing_config_toml"
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let folder = this.owner.read(cx).store.root().to_path_buf();
                                cx.defer(move |cx| {
                                    let path = folder.join(file);
                                    if path.is_file() {
                                        cx.reveal_path(&path);
                                    } else {
                                        cx.open_with_system(&folder);
                                    }
                                });
                            })),
                    )
                    .child(
                        Button::new("editor-open-externally")
                            .outline()
                            .icon(IconName::ExternalLink)
                            .flex_shrink_0()
                            .disabled(busy || doc.original.is_none())
                            .tooltip(crate::tr!("config_editor.open_file"; file = file))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let path = this.owner.read(cx).store.root().join(file);
                                cx.defer(move |cx| cx.open_with_system(&path));
                            })),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(root.display().to_string()),
            )
            .children(doc.original.is_none().then(|| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(doc.read_error.clone().unwrap_or_else(|| {
                        if doc.file == ConfigFile::Json {
                            crate::tr!("ag.create")
                        } else {
                            crate::tr!("config_editor.create_auth")
                        }
                        .into()
                    }))
            }))
            .child(if editor.active == 0 {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .track_focus(&editor.visual_focus)
                    .child(match &editor.form {
                        Ok(form) => form.render(busy, cx),
                        Err(error) => div()
                            .p_3()
                            .text_color(cx.theme().danger)
                            .child(error.clone())
                            .into_any_element(),
                    })
                    .into_any_element()
            } else {
                Editor::new(&doc.state)
                    .h(relative(1.))
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .readonly(busy || doc.read_error.is_some())
                    .aria_label(file)
                    .into_any_element()
            })
            .children(editor.discard_pending.then(|| {
                div()
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(cx.theme().warning)
                    .child(crate::tr!(
                        "config_editor.you_have_unsaved_changes_save_before_closing_or_choose"
                    ))
            }))
    }
}
