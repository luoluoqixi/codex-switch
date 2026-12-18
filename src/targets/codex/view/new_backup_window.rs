use super::auxiliary_window::{AuxiliaryWindow, WindowContent};
use super::*;

pub(super) struct ProfileNameForm {
    pub(super) name: Entity<InputState>,
}

impl ProfileNameForm {
    pub(super) fn new(
        original: Option<&str>,
        window: &mut Window,
        cx: &mut Context<AuxiliaryWindow>,
    ) -> Self {
        Self {
            name: cx.new(|cx| {
                let mut input = InputState::new(window, cx).placeholder(crate::tr!(
                    "new_backup_window.for_example_personal_work_backup"
                ));
                if let Some(name) = original {
                    input = input.default_value(name.to_owned());
                    input.select_all(window, cx);
                }
                input
            }),
        }
    }
}

impl AuxiliaryWindow {
    pub(super) fn can_submit_name(&self, name: &str, cx: &App) -> bool {
        let owner = self.owner.read(cx);
        !name.is_empty()
            && match self.rename_from() {
                Some(original) => name != original && owner.can_rename_profile(original),
                None => owner.can_backup(),
            }
    }

    pub(super) fn submit_profile_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let WindowContent::ProfileName(form) = &self.content else {
            return;
        };
        let name = form.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.error = crate::tr!("new_backup_window.enter_a_profile_name").into();
            cx.notify();
            return;
        }
        if self.can_submit_name(&name, cx) {
            let operation = match self.rename_from() {
                Some(original) => Operation::RenameProfile(original.to_owned(), name),
                None => Operation::Create(name),
            };
            self.run(operation, window, cx);
        }
    }

    pub(super) fn render_profile_name(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let WindowContent::ProfileName(form) = &self.content else {
            unreachable!()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .child(crate::tr!("new_backup_window.profile_name")),
            )
            .child(
                Input::new(&form.name)
                    .id(if self.rename_from().is_some() {
                        "rename-profile-name"
                    } else {
                        "new-backup-name"
                    })
                    .aria_label(crate::tr!("new_backup_window.profile_name"))
                    .disabled(busy),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if self.rename_from().is_some() {
                        crate::tr!("new_backup_window.rename_hint")
                    } else if self.owner.read(cx).store.is_antigravity() {
                        crate::tr!("ag.new_backup")
                    } else {
                        crate::tr!(
                            "new_backup_window.create_a_directory_with_this_name_and_save_the"
                        )
                    }),
            )
    }
}
