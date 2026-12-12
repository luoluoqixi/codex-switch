use super::MediaMode;
use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        menu::{DropdownMenu, PopupMenuItem},
        tab::{Tab, TabBar},
    },
    *,
};
use serde_json::{Value, json};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabSettings([(MediaMode, bool); 5]);
impl Default for TabSettings {
    fn default() -> Self {
        Self(MediaMode::TABS.map(|mode| (mode, true)))
    }
}
impl MediaMode {
    fn tab_key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Themes => "themes",
            Self::Images => "images",
            Self::Videos => "videos",
            Self::WallpaperEngine => "wallpaperEngine",
        }
    }
}
impl TabSettings {
    pub(crate) fn from_json(value: &Value) -> Self {
        let mut tabs = Self::default();
        let mut next = 0;
        for entry in value.as_array().into_iter().flatten() {
            let Some(index) = tabs
                .0
                .iter()
                .position(|(mode, _)| entry["id"].as_str() == Some(mode.tab_key()))
            else {
                continue;
            };
            if index < next {
                continue;
            }
            tabs.0[next..=index].rotate_right(1);
            let (mode, visible) = &mut tabs.0[next];
            *visible = *mode == MediaMode::All || entry["visible"].as_bool().unwrap_or(true);
            next += 1;
        }
        tabs
    }
    pub(crate) fn to_json(self) -> Value {
        Value::Array(
            self.0
                .map(|(mode, visible)| json!({"id":mode.tab_key(),"visible":visible}))
                .into(),
        )
    }
    pub(crate) fn resolve(self, mode: MediaMode) -> MediaMode {
        if self.0.contains(&(mode, true)) {
            mode
        } else {
            MediaMode::All
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TypeFilter {
    #[default]
    All,
    Theme,
    Image,
    Video,
    Scene,
    Web,
}
impl TypeFilter {
    const TYPES: [Self; 6] = [
        Self::All,
        Self::Theme,
        Self::Image,
        Self::Video,
        Self::Scene,
        Self::Web,
    ];
    const WORKSHOP: [Self; 4] = [Self::All, Self::Video, Self::Scene, Self::Web];
    fn workshop(kind: &str) -> Option<Self> {
        match kind {
            "video" => Some(Self::Video),
            "web" => Some(Self::Web),
            "scene" => Some(Self::Scene),
            _ => None,
        }
    }
    pub(crate) fn kind_label(kind: &str) -> &str {
        match Self::workshop(kind) {
            Some(filter) => filter.label(),
            None => kind,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::All => crate::tr!("media.workshop_filter_all"),
            Self::Theme => crate::tr!("media.type_theme"),
            Self::Image => crate::tr!("media.type_image"),
            Self::Video => crate::tr!("media.type_video"),
            Self::Scene => crate::tr!("media.type_scene"),
            Self::Web => crate::tr!("media.type_web"),
        }
    }
    pub(crate) fn matches(self, mode: MediaMode, kind: &str) -> bool {
        self == Self::All
            || match mode {
                MediaMode::Themes => self == Self::Theme,
                MediaMode::Images => self == Self::Image,
                MediaMode::Videos => self == Self::Video,
                MediaMode::WallpaperEngine => Self::workshop(kind) == Some(self),
                MediaMode::All => false,
            }
    }
    pub(crate) fn dropdown(
        self,
        id: &'static str,
        mode: MediaMode,
        disabled: bool,
        on_change: impl Fn(Self, &mut App) + 'static,
    ) -> impl IntoElement {
        let on_change = Rc::new(on_change);
        let choices: &[Self] = if mode == MediaMode::All {
            &Self::TYPES
        } else {
            &Self::WORKSHOP
        };
        Button::new(id)
            .outline()
            .small()
            .icon(IconName::ChevronDown)
            .label(crate::tr!("media.workshop_filter";kind=self.label()))
            .disabled(disabled)
            .dropdown_menu(move |mut menu, _, _| {
                for &choice in choices {
                    let on_change = on_change.clone();
                    menu = menu.item(
                        PopupMenuItem::new(choice.label())
                            .checked(choice == self)
                            .on_click(move |_, _, cx| {
                                if choice != self {
                                    on_change(choice, cx);
                                }
                            }),
                    );
                }
                menu
            })
    }
}

struct TabEditor(TabSettings);
impl Render for TabEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.0.0;
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(index, (mode, visible))| {
                        let move_button = |up: bool| {
                            let label = if up {
                                crate::tr!("media.tab_up"; name=mode.label())
                            } else {
                                crate::tr!("media.tab_down";name=mode.label())
                            };
                            Button::new(SharedString::from(format!(
                                "tab-{}-{}",
                                if up { "up" } else { "down" },
                                mode.tab_key()
                            )))
                            .ghost()
                            .small()
                            .icon(if up {
                                IconName::ChevronUp
                            } else {
                                IconName::ChevronDown
                            })
                            .tooltip(label.clone())
                            .accessibility_label(label)
                            .disabled(if up {
                                index == 0
                            } else {
                                index + 1 == rows.len()
                            })
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.0.0.swap(index, if up { index - 1 } else { index + 1 });
                                    cx.notify();
                                },
                            ))
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div().flex_1().child(
                                    Checkbox::new(SharedString::from(format!(
                                        "tab-visible-{}",
                                        mode.tab_key()
                                    )))
                                    .label(mode.label())
                                    .checked(visible)
                                    .disabled(mode == MediaMode::All)
                                    .on_change(cx.listener(move |this, checked, _, cx| {
                                        if mode != MediaMode::All {
                                            this.0.0[index].1 = *checked;
                                            cx.notify();
                                        }
                                    })),
                                ),
                            )
                            .child(move_button(true))
                            .child(move_button(false))
                    }),
            )
    }
}

pub(crate) fn render(
    id: impl Into<ElementId>,
    settings: TabSettings,
    selected: MediaMode,
    on_select: impl Fn(&MediaMode, &mut Window, &mut App) + 'static,
    on_save: impl Fn(TabSettings, &mut Window, &mut App) + 'static,
) -> TabBar {
    let modes: Vec<_> = settings
        .0
        .into_iter()
        .filter_map(|(m, visible)| visible.then_some(m))
        .collect();
    let save = Rc::new(on_save);
    TabBar::new(id)
        .segmented()
        .large()
        .selected_index(
            modes
                .iter()
                .position(|m| *m == selected)
                .unwrap_or_default(),
        )
        .children(modes.iter().map(|mode| Tab::new().label(mode.label())))
        .on_click(move |index, window, cx| {
            if let Some(mode) = modes.get(*index) {
                on_select(mode, window, cx);
            }
        })
        .suffix(
            Button::new("library-tab-settings")
                .ghost()
                .icon(IconName::Settings)
                .tooltip(crate::tr!("media.tab_settings"))
                .accessibility_label(crate::tr!("media.tab_settings"))
                .on_click(move |_, window, cx| {
                    if window.has_active_dialog(cx) {
                        return;
                    }
                    let editor = cx.new(|_| TabEditor(settings));
                    let save = save.clone();
                    window.open_dialog(cx, move |dialog, window, _| {
                        let editor = editor.clone();
                        let save = save.clone();
                        let content = editor.clone();
                        let confirm = editor.clone();
                        let accept = save.clone();
                        dialog
                            .title(crate::tr!("media.tab_settings"))
                            .centered()
                            .w(window.rem_size() * 24.)
                            .content(move |body, _, _| body.child(content.clone()))
                            .on_ok(move |_, window, cx| {
                                let settings = confirm.read(cx).0;
                                accept(settings, window, cx);
                                true
                            })
                            .footer(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        Button::new("tab-cancel")
                                            .outline()
                                            .label(crate::tr!("native_prompt.cancel"))
                                            .on_click(|_, window, cx| window.close_dialog(cx)),
                                    )
                                    .child(
                                        Button::new("tab-save")
                                            .primary()
                                            .label(crate::tr!("auxiliary_window.save"))
                                            .on_click(move |_, window, cx| {
                                                let settings = editor.read(cx).0;
                                                window.close_dialog(cx);
                                                save(settings, window, cx);
                                            }),
                                    ),
                            )
                    });
                }),
        )
}
