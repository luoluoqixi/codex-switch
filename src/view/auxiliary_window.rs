use super::config_editor::ConfigEditor;
use super::history_window::VersionHistory;
use super::new_backup_window::BackupForm;
use super::settings_window::SettingsForm;
use super::*;
use gpui_kit::component::WindowExt;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum WindowKind {
    Editor,
    Settings,
    Versions(String),
    NewBackup,
    About,
}

impl WindowKind {
    fn is_modal(&self) -> bool {
        matches!(self, Self::Settings)
    }

    fn is_dialog(&self) -> bool {
        matches!(self, Self::About | Self::NewBackup | Self::Versions(_))
    }

    fn title(&self) -> String {
        match self {
            Self::About => crate::tr!("auxiliary_window.about"; arg0 = crate::APP_NAME),
            Self::NewBackup => crate::tr!("auxiliary_window.new_backup").into(),
            Self::Editor => crate::tr!("auxiliary_window.edit_config_toml").into(),
            Self::Settings => crate::tr!("auxiliary_window.settings").into(),
            Self::Versions(name) => crate::tr!("auxiliary_window.version_history"; name = name),
        }
    }
}

pub(super) enum WindowContent {
    Editor(ConfigEditor),
    Settings(Box<SettingsForm>),
    Versions(VersionHistory),
    NewBackup(BackupForm),
    About,
}

pub(super) struct AuxiliaryWindow {
    pub(super) owner: Entity<Switcher>,
    pub(super) content: WindowContent,
    pub(super) error: String,
    pub(super) message: String,
    kind: WindowKind,
    language: crate::i18n::Language,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

// Opening or activating a native window can synchronously render its content.
// Call this from an App callback, outside any update of the shared owner.
fn activate_auxiliary(owner: &Entity<Switcher>, kind: &WindowKind, cx: &mut App) -> bool {
    let handle = owner
        .read(cx)
        .auxiliary_windows
        .iter()
        .find(|(key, _)| key == kind)
        .map(|(_, handle)| *handle);
    let Some(handle) = handle else {
        return false;
    };
    if cx
        .update_window(handle, |_, window, _| window.activate_window())
        .is_ok()
    {
        return true;
    }
    owner.update(cx, |owner, _| {
        owner
            .auxiliary_windows
            .retain(|(_, existing)| *existing != handle);
    });
    false
}

impl Switcher {
    pub(super) fn open_config_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.entity();
        let origin = window.window_handle();
        cx.defer(move |cx| {
            if !activate_auxiliary(&owner, &WindowKind::Editor, cx) {
                let _ = cx.update_window(origin, |_, window, cx| {
                    owner.update(cx, |owner, cx| owner.run(Operation::ReadConfig, window, cx));
                });
            }
        });
    }

    pub(super) fn show_auxiliary_window(
        &mut self,
        kind: WindowKind,
        config: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.entity();
        // App::defer releases the Switcher lease before open_window draws the
        // child. defer_in would lease Switcher again and retain the panic.
        cx.defer(move |cx| open_auxiliary_window(owner, kind, config, cx));
    }
}

fn open_auxiliary_window(
    owner: Entity<Switcher>,
    kind: WindowKind,
    config: Option<String>,
    cx: &mut App,
) {
    if (kind.is_modal() || kind.is_dialog()) && crate::native_modal::activate(cx) {
        return;
    }
    if activate_auxiliary(&owner, &kind, cx) {
        return;
    }
    // Tray actions can open Settings while the main window is hidden/closed.
    // Show its parent first, then create the owned dialog outside any entity lease.
    let parent = (kind.is_modal() || kind.is_dialog())
        .then(|| crate::shell::show_main(cx))
        .flatten();
    open_auxiliary_window_at(owner, kind, config, parent, cx);
}

pub(super) fn open_auxiliary_window_at(
    owner: Entity<Switcher>,
    kind: WindowKind,
    config: Option<String>,
    parent: Option<AnyWindowHandle>,
    cx: &mut App,
) {
    if kind.is_dialog() {
        let result = parent
            .ok_or_else(|| anyhow::anyhow!("Could not find the dialog parent window"))
            .and_then(|parent| {
                cx.update_window(parent, |_, window, cx| {
                    open_in_app_dialog(owner.clone(), kind, window, cx);
                })
            });
        if let Err(error) = result {
            owner.update(cx, |owner, cx| {
                owner.message = crate::tr!("auxiliary_window.could_not_open_the_window"; error = format!("{:#}", error));
                owner.is_error = true;
                cx.notify();
            });
        }
        return;
    }
    let (default_size, minimum_size) = match &kind {
        WindowKind::Editor => (size(px(880.), px(640.)), size(px(560.), px(380.))),
        WindowKind::Settings => (size(px(600.), px(520.)), size(px(460.), px(380.))),
        _ => unreachable!("in-app dialogs do not create native windows"),
    };
    let (bounds, display_id) = crate::window_placement::centered_on_main(default_size, cx);
    let options = WindowOptions {
        show: !kind.is_modal(),
        focus: !kind.is_modal(),
        is_minimizable: !kind.is_modal(),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        window_min_size: Some(minimum_size),
        ..crate::window_chrome::options(kind.title())
    };
    let settings = owner.read(cx).snapshot.settings.clone();
    let child_owner = owner.clone();
    let window_kind = kind.clone();
    let opened = open_window(options, cx, move |window, cx| {
        crate::appearance::watch(window, cx);
        cx.new(|cx| AuxiliaryWindow::new(child_owner, window_kind, config, settings, window, cx))
    })
    .and_then(|(handle, child)| {
        if kind.is_modal() {
            let result = parent
                .ok_or_else(|| anyhow::anyhow!("Could not find the modal parent window"))
                .and_then(|parent| crate::native_modal::attach(parent, handle, cx));
            if let Err(error) = result {
                let _ = cx.update_window(handle, |_, window, _| window.remove_window());
                return Err(error);
            }
            let _ = cx.update_window(handle, |_, window, _| window.activate_window());
        }
        Ok((handle, child))
    });
    match opened {
        Ok((handle, child)) => owner.update(cx, |owner, _| {
            if kind == WindowKind::Editor {
                owner.editor_window = Some(child.downgrade());
            }
            owner.auxiliary_windows.push((kind, handle));
        }),
        Err(error) => {
            owner.update(cx, |owner, cx| {
                owner.message = crate::tr!("auxiliary_window.could_not_open_the_window"; error = format!("{:#}", error));
                owner.is_error = true;
                cx.notify();
            });
        }
    }
}

fn open_in_app_dialog(
    owner: Entity<Switcher>,
    kind: WindowKind,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<AuxiliaryWindow>> {
    if window.has_active_dialog(cx) {
        return None;
    }
    let settings = owner.read(cx).snapshot.settings.clone();
    let child = cx.new(|cx| AuxiliaryWindow::new(owner, kind.clone(), None, settings, window, cx));
    let content = child.clone();
    window.open_dialog(cx, move |dialog, window, _| {
        let child = content.clone();
        let cancel = content.clone();
        let confirm = content.clone();
        let (width, height) = match &kind {
            WindowKind::About => (window.rem_size() * 32., window.rem_size() * 19.),
            WindowKind::NewBackup => (window.rem_size() * 30., window.rem_size() * 13.),
            WindowKind::Versions(_) => (window.rem_size() * 43., window.rem_size() * 24.),
            _ => unreachable!("only utility views use in-app dialogs"),
        };
        let height = height.min(window.viewport_size().height * 0.65);
        dialog
            .title(kind.title())
            .w(width)
            .centered()
            .pb_0()
            .overlay_closable(true)
            .on_cancel(move |_, _, cx| cancel.update(cx, |this, cx| this.allow_close(false, cx)))
            .on_ok(move |_, window, cx| {
                confirm.update(cx, |this, cx| {
                    if matches!(this.content, WindowContent::NewBackup(_)) {
                        this.create_backup(window, cx);
                    }
                });
                false
            })
            .content(move |body, _, _| body.px_0().min_h_0().h(height).child(child.clone()))
    });
    // Let Dialog capture the trigger's focus before moving it into the form.
    child.read(cx).initial_focus(cx).focus(window, cx);
    Some(child)
}

impl AuxiliaryWindow {
    fn initial_focus(&self, cx: &App) -> FocusHandle {
        match &self.content {
            WindowContent::Editor(editor) => editor.state.focus_handle(cx),
            WindowContent::NewBackup(form) => form.name.focus_handle(cx),
            WindowContent::Settings(_) | WindowContent::Versions(_) | WindowContent::About => {
                self.focus.clone()
            }
        }
    }

    pub(super) fn has_unsaved_config(&self, cx: &App) -> bool {
        matches!(&self.content, WindowContent::Editor(editor) if editor.is_dirty(cx))
    }

    fn new(
        owner: Entity<Switcher>,
        kind: WindowKind,
        config: Option<String>,
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let content = match &kind {
            WindowKind::About => WindowContent::About,
            WindowKind::NewBackup => WindowContent::NewBackup(BackupForm::new(window, cx)),
            WindowKind::Editor => {
                WindowContent::Editor(ConfigEditor::new(config.unwrap_or_default(), window, cx))
            }
            WindowKind::Settings => {
                WindowContent::Settings(Box::new(SettingsForm::new(settings, window, cx)))
            }
            WindowKind::Versions(name) => {
                WindowContent::Versions(VersionHistory::new(name.clone()))
            }
        };
        let focus = cx.focus_handle();
        let initial_focus = match &content {
            WindowContent::Editor(editor) => editor.state.focus_handle(cx),
            WindowContent::Settings(_) | WindowContent::Versions(_) | WindowContent::About => {
                focus.clone()
            }
            WindowContent::NewBackup(form) => form.name.focus_handle(cx),
        };
        if !kind.is_dialog() {
            initial_focus.focus(window, cx);
        }
        let mut subscriptions = vec![cx.observe_in(&owner, window, |this, _, window, cx| {
            let language = crate::i18n::language();
            if this.language != language {
                this.language = language;
                if !this.kind.is_dialog() {
                    window.set_window_title(&this.kind.title());
                }
                this.error.clear();
                this.message.clear();
                if let WindowContent::NewBackup(form) = &this.content {
                    form.name.update(cx, |input, cx| {
                        input.set_placeholder(
                            crate::tr!("new_backup_window.for_example_personal_work_backup"),
                            window,
                            cx,
                        );
                    });
                }
            }
            cx.notify();
        })];
        subscriptions.push(cx.subscribe_in(
            &owner,
            window,
            |this, _, event: &OperationFinished, window, cx| {
                if event.origin != Some(window.window_handle()) {
                    return;
                }
                if event.success {
                    if let WindowContent::Editor(editor) = &mut this.content
                        && let Some(config) = &event.saved_config
                    {
                        editor.mark_saved(config.clone());
                    }
                    this.error.clear();
                    this.message = event.message.clone();
                    if event.close_window && matches!(this.content, WindowContent::NewBackup(_)) {
                        this.close(window, cx);
                    }
                } else {
                    this.error = event.message.clone();
                }
                cx.notify();
            },
        ));
        match &content {
            WindowContent::NewBackup(form) => subscriptions.push(cx.subscribe_in(
                &form.name,
                window,
                |this, _, event, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.error.clear();
                        cx.notify();
                    }
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.create_backup(window, cx);
                    }
                },
            )),
            WindowContent::Editor(editor) => subscriptions.push(cx.subscribe_in(
                &editor.state,
                window,
                |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.error.clear();
                        if let WindowContent::Editor(editor) = &mut this.content {
                            editor.discard_pending = false;
                        }
                        cx.notify();
                    }
                },
            )),
            WindowContent::Settings(form) => {
                for input in [
                    &form.version_limit,
                    &form.app_path,
                    &form.theme_directory,
                    &form.image_directory,
                    &form.video_directory,
                ] {
                    subscriptions.push(cx.subscribe_in(
                        input,
                        window,
                        |this, _, event, window, cx| {
                            if matches!(event, InputEvent::Change) {
                                this.error.clear();
                                cx.notify();
                            }
                            if matches!(event, InputEvent::PressEnter { .. }) {
                                this.save_settings(window, cx);
                            }
                        },
                    ));
                }
            }
            _ => {}
        }
        if !kind.is_dialog() {
            let view = cx.entity().downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                let allow = view
                    .update(cx, |this, cx| this.allow_close(false, cx))
                    .unwrap_or(true);
                if allow {
                    crate::native_modal::release(window.window_handle(), cx);
                }
                allow
            });
        }
        Self {
            owner,
            content,
            error: String::new(),
            message: String::new(),
            kind,
            language: crate::i18n::language(),
            focus,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn run(
        &mut self,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.owner.read(cx).operation_pending() {
            return;
        }
        self.error.clear();
        self.message.clear();
        self.owner
            .update(cx, |owner, cx| owner.run(operation, window, cx));
        self.message = self.owner.read(cx).message.clone();
        cx.notify();
    }

    fn allow_close(&mut self, discard: bool, cx: &mut Context<Self>) -> bool {
        if self.owner.read(cx).operation_pending() {
            self.error =
                crate::tr!("auxiliary_window.an_operation_is_in_progress_wait_for_it_to").into();
            cx.notify();
            return false;
        }
        if let WindowContent::Editor(editor) = &mut self.content
            && editor.is_dirty(cx)
            && !discard
        {
            editor.discard_pending = true;
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn request_close(
        &mut self,
        discard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.allow_close(discard, cx) {
            self.close(window, cx);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kind.is_dialog() {
            window.close_dialog(cx);
        } else {
            crate::native_modal::release(window.window_handle(), cx);
            window.remove_window();
        }
    }

    pub(super) fn render_footer(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (dirty, pending) = match &self.content {
            WindowContent::Editor(editor) => (editor.is_dirty(cx), editor.discard_pending),
            _ => (false, false),
        };
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .p_3()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            // AppKit sheets hide the native traffic lights, so Settings needs
            // an explicit dismiss action alongside Save, like the media editors.
            .children(
                (cfg!(target_os = "macos") && self.kind.is_modal()).then(|| {
                    Button::new("close-settings")
                        .outline()
                        .label(crate::tr!("desktop.close"))
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.request_close(false, window, cx);
                        }))
                }),
            )
            .children(pending.then(|| {
                Button::new("continue-editing")
                    .label(crate::tr!("auxiliary_window.keep_editing"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let WindowContent::Editor(editor) = &mut this.content {
                            editor.discard_pending = false;
                            editor.state.focus_handle(cx).focus(window, cx);
                        }
                        cx.notify();
                    }))
            }))
            .children(pending.then(|| {
                Button::new("discard-changes")
                    .label(crate::tr!("auxiliary_window.discard_changes"))
                    .danger()
                    .disabled(busy)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.request_close(true, window, cx)),
                    )
            }))
            .children(match &self.content {
                WindowContent::NewBackup(form) => Some(
                    Button::new("create-backup")
                        .primary()
                        .icon(IconName::Save)
                        .label(crate::tr!("auxiliary_window.create_and_save"))
                        .disabled(
                            !self.owner.read(cx).can_backup()
                                || form.name.read(cx).value().trim().is_empty(),
                        )
                        .loading(busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.create_backup(window, cx)),
                        ),
                ),
                WindowContent::Editor(_) => Some(
                    Button::new("save-config")
                        .primary()
                        .icon(IconName::Save)
                        .label(crate::tr!("auxiliary_window.save"))
                        .disabled(busy || !dirty)
                        .on_click(cx.listener(|this, _, window, cx| this.save_editor(window, cx))),
                ),
                WindowContent::Settings(_) => Some(
                    Button::new("save-settings")
                        .primary()
                        .icon(IconName::Save)
                        .label(crate::tr!("auxiliary_window.save_settings"))
                        .tooltip(if cfg!(target_os = "macos") {
                            "⌘S"
                        } else {
                            "Ctrl+S"
                        })
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.save_settings(window, cx)),
                        ),
                ),
                WindowContent::Versions(_) | WindowContent::About => None,
            })
    }
}

impl Render for AuxiliaryWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.owner.read(cx).operation_pending();
        let body = match &self.content {
            WindowContent::Editor(_) => self.render_editor(busy, cx).into_any_element(),
            WindowContent::Settings(_) => self.render_settings(busy, cx).into_any_element(),
            WindowContent::Versions(_) => self.render_history(busy, cx).into_any_element(),
            WindowContent::NewBackup(_) => self.render_new_backup(busy, cx).into_any_element(),
            WindowContent::About => self.render_about(cx).into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .text_sm()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .key_context(if matches!(self.content, WindowContent::Settings(_)) {
                "AuxiliaryWindow SettingsWindow"
            } else {
                "AuxiliaryWindow"
            })
            .on_action(
                cx.listener(|this, _: &SaveSettings, window, cx| this.save_settings(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CloseAuxiliary, window, cx| {
                this.request_close(false, window, cx)
            }))
            .children((!self.kind.is_dialog()).then(|| {
                let title_bar = if self.kind.is_modal() {
                    crate::window_chrome::modal_title_bar(self.kind.title())
                } else {
                    crate::window_chrome::title_bar(self.kind.title())
                };
                title_bar.on_close_window(cx.listener(|this, _, window, cx| {
                    this.request_close(false, window, cx);
                }))
            }))
            .child(body)
            .children((!self.error.is_empty()).then(|| {
                div()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .flex_shrink_0()
                    .text_color(cx.theme().danger)
                    .child(self.error.clone())
            }))
            .children(
                (self.error.is_empty() && !self.message.is_empty()).then(|| {
                    div()
                        .px_3()
                        .py_2()
                        .text_xs()
                        .flex_shrink_0()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.message.clone())
                }),
            )
            .children(
                (!matches!(
                    self.content,
                    WindowContent::Versions(_) | WindowContent::About
                ))
                .then(|| self.render_footer(busy, cx)),
            )
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::WindowKind;

    #[test]
    fn utility_views_use_in_app_dialogs_and_only_settings_is_native_modal() {
        for kind in [
            WindowKind::About,
            WindowKind::Versions("example".into()),
            WindowKind::NewBackup,
        ] {
            assert!(kind.is_dialog());
            assert!(!kind.is_modal());
        }
        assert!(WindowKind::Settings.is_modal());
        assert!(!WindowKind::Settings.is_dialog());
        assert!(!WindowKind::Editor.is_modal());
        assert!(!WindowKind::Editor.is_dialog());
    }

    #[cfg(target_os = "windows")]
    pub(in crate::view) fn verify_native_lifecycle(
        owner: gpui_kit::Entity<super::Switcher>,
        parent: gpui_kit::AnyWindowHandle,
        step: usize,
        cx: &mut gpui_kit::App,
    ) {
        use super::{CloseAuxiliary, open_auxiliary_window_at};
        use gpui_kit::AppContext;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::Win32::{
            Foundation::HWND,
            UI::{
                Input::KeyboardAndMouse::IsWindowEnabled,
                WindowsAndMessaging::{GWLP_HWNDPARENT, GetWindowLongPtrW},
            },
        };

        fn hwnd(handle: gpui_kit::AnyWindowHandle, cx: &mut gpui_kit::App) -> HWND {
            cx.update_window(handle, |_, window, _| {
                let RawWindowHandle::Win32(handle) =
                    HasWindowHandle::window_handle(window).unwrap().as_raw()
                else {
                    panic!("Expected a Win32 preview")
                };
                HWND(handle.hwnd.get() as *mut _)
            })
            .unwrap()
        }

        let cases = [
            WindowKind::Settings,
            WindowKind::Settings,
            WindowKind::Editor,
        ];
        let Some(kind) = cases.get(step).cloned() else {
            verify_in_app_lifecycle(owner, parent, 0, cx);
            return;
        };
        let modal = kind.is_modal();
        open_auxiliary_window_at(owner.clone(), kind, Some(String::new()), Some(parent), cx);
        let child = owner.read(cx).auxiliary_windows.last().unwrap().1;
        let parent_hwnd = hwnd(parent, cx);
        let child_hwnd = hwnd(child, cx);
        assert_eq!(unsafe { IsWindowEnabled(parent_hwnd).as_bool() }, !modal);
        assert!(unsafe { IsWindowEnabled(child_hwnd).as_bool() });
        assert_eq!(crate::native_modal::active(cx), modal.then_some(child));
        assert!(
            !owner.read(cx).operation_pending(),
            "Modality must not block dialog actions"
        );
        if modal {
            assert_eq!(
                unsafe { GetWindowLongPtrW(child_hwnd, GWLP_HWNDPARENT) },
                parent_hwnd.0 as isize
            );
            // A second modal request only activates the existing dialog.
            let count = owner.read(cx).auxiliary_windows.len();
            super::open_auxiliary_window(owner.clone(), WindowKind::Settings, None, cx);
            assert_eq!(owner.read(cx).auxiliary_windows.len(), count);
            assert_eq!(crate::native_modal::active(cx), Some(child));
        }
        if step == 0 {
            owner.update(cx, |owner, _| owner.busy = true);
            cx.update_window(child, |_, window, cx| {
                window.dispatch_action(Box::new(CloseAuxiliary), cx);
            })
            .unwrap();
        }
        // Dispatch and subscription callbacks run after the current update.
        cx.defer(move |cx| {
            assert_eq!(unsafe { IsWindowEnabled(parent_hwnd).as_bool() }, !modal);
            owner.update(cx, |owner, _| owner.busy = false);
            match step {
                1 => cx
                    .update_window(child, |_, window, _| window.remove_window())
                    .unwrap(),
                _ => cx
                    .update_window(child, |_, window, cx| {
                        window.dispatch_action(Box::new(CloseAuxiliary), cx);
                    })
                    .unwrap(),
            }
            cx.defer(move |cx| {
                assert!(cx.update_window(child, |_, _, _| ()).is_err());
                assert!(crate::native_modal::active(cx).is_none());
                assert!(unsafe { IsWindowEnabled(parent_hwnd).as_bool() });
                eprintln!("Native auxiliary modality case {step} passed");
                verify_native_lifecycle(owner, parent, step + 1, cx);
            });
        });
    }

    #[cfg(target_os = "windows")]
    fn verify_in_app_lifecycle(
        owner: gpui_kit::Entity<super::Switcher>,
        parent: gpui_kit::AnyWindowHandle,
        step: usize,
        cx: &mut gpui_kit::App,
    ) {
        use super::{CloseAuxiliary, OperationFinished};
        use gpui_kit::{AppContext, component::WindowExt};

        let cases = [
            WindowKind::About,
            WindowKind::NewBackup,
            WindowKind::Versions("个人配置".into()),
        ];
        let Some(kind) = cases.get(step).cloned() else {
            cx.update_window(parent, |_, window, _| window.remove_window())
                .unwrap();
            return;
        };
        // Keep lifecycle assertions independent of entrance/exit timing.
        cx.set_reduce_motion(true);
        let window_count = cx.windows().len();
        let (child, previous_focus) = cx
            .update_window(parent, |_, window, cx| {
                let previous = owner.read(cx).main_focus();
                previous.focus(window, cx);
                let child =
                    super::open_in_app_dialog(owner.clone(), kind.clone(), window, cx).unwrap();
                assert!(window.has_active_dialog(cx));
                assert!(super::open_in_app_dialog(owner.clone(), kind, window, cx).is_none());
                (child, previous)
            })
            .unwrap();
        assert_eq!(
            cx.windows().len(),
            window_count,
            "utility dialogs must not open OS windows"
        );
        assert!(crate::native_modal::active(cx).is_none());
        assert!(!owner.read(cx).operation_pending());
        cx.spawn(async move |cx| {
            // Wait for the real dialog and its action dispatch path to render.
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            cx.update(|cx| {
                owner.update(cx, |owner, _| owner.busy = true);
                cx.update_window(parent, |_, window, cx| {
                    window.dispatch_action(Box::new(gpui_kit::base::actions::Cancel), cx);
                })
                .unwrap();
                cx.defer(move |cx| {
                    cx.update_window(parent, |_, window, cx| {
                        assert!(window.has_active_dialog(cx))
                    })
                    .unwrap();
                    assert!(
                        !child.read(cx).error.is_empty(),
                        "busy dialogs must reject dismissal"
                    );
                    owner.update(cx, |owner, _| owner.busy = false);
                    if step == 1 {
                        owner.update(cx, |_, cx| {
                            cx.emit(OperationFinished {
                                origin: Some(parent),
                                success: false,
                                close_window: false,
                                message: "preview backup failure".into(),
                                saved_config: None,
                            })
                        });
                    }
                    cx.defer(move |cx| {
                        cx.update_window(parent, |_, window, cx| {
                            assert!(window.has_active_dialog(cx))
                        })
                        .unwrap();
                        if step == 1 {
                            assert_eq!(child.read(cx).error, "preview backup failure");
                            owner.update(cx, |_, cx| {
                                cx.emit(OperationFinished {
                                    origin: Some(parent),
                                    success: true,
                                    close_window: true,
                                    message: String::new(),
                                    saved_config: None,
                                })
                            });
                        } else {
                            cx.update_window(parent, |_, window, cx| {
                                window.dispatch_action(Box::new(CloseAuxiliary), cx)
                            })
                            .unwrap();
                        }
                        cx.defer(move |cx| {
                            cx.update_window(parent, |_, window, cx| {
                                assert!(!window.has_active_dialog(cx));
                                assert!(
                                    previous_focus.is_focused(window),
                                    "closing restores main-window focus"
                                );
                            })
                            .unwrap();
                            assert_eq!(
                                cx.windows().len(),
                                window_count,
                                "closing a dialog must preserve its parent"
                            );
                            eprintln!("In-app dialog lifecycle case {step} passed");
                            verify_in_app_lifecycle(owner, parent, step + 1, cx);
                        });
                    });
                });
            });
        })
        .detach();
    }
}
