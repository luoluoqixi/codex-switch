use super::*;
use gpui_kit::component::{WindowExt, scroll::ScrollableElement};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct FolderFilter {
    selected: Option<PathBuf>,
    matches: Vec<usize>,
}

impl FolderFilter {
    pub(super) fn matches(&self) -> Option<&[usize]> {
        self.selected.as_ref().map(|_| self.matches.as_slice())
    }

    pub(super) fn update(&mut self, snapshot: &MediaSnapshot, mode: MediaMode) {
        self.matches.clear();
        let Some(root) = &self.selected else { return };
        if !snapshot.file_sources(mode).contains(root) {
            self.selected = None;
            return;
        }
        self.matches.extend(
            snapshot
                .entries(mode)
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| entry.path.starts_with(root).then_some(index)),
        );
    }
}

fn folder_labels(paths: &[PathBuf]) -> Vec<String> {
    let names: Vec<_> = paths
        .iter()
        .map(|path| {
            path.file_name().map_or_else(
                || display_path(path),
                |name| name.to_string_lossy().into_owned(),
            )
        })
        .collect();
    let mut counts = BTreeMap::new();
    for name in &names {
        *counts.entry(name.to_lowercase()).or_insert(0) += 1;
    }
    let mut used: BTreeSet<_> = counts.keys().cloned().collect();
    let mut numbers = BTreeMap::new();
    names
        .into_iter()
        .map(|name| {
            let key = name.to_lowercase();
            if counts[&key] == 1 {
                return name;
            }
            let number = numbers.entry(key).or_insert(0);
            loop {
                *number += 1;
                let label = format!("{name} ({number})");
                if used.insert(label.to_lowercase()) {
                    return label;
                }
            }
        })
        .collect()
}

impl MediaPanel {
    pub(super) fn source_filter(&self, mode: MediaMode) -> Option<&Path> {
        match mode {
            MediaMode::Images => self.image_sources.selected.as_deref(),
            MediaMode::Videos => self.video_sources.selected.as_deref(),
            _ => None,
        }
    }

    pub(super) fn set_source_filter(&mut self, mode: MediaMode, source: Option<PathBuf>) {
        let filter = match mode {
            MediaMode::Images => &mut self.image_sources,
            MediaMode::Videos => &mut self.video_sources,
            _ => return,
        };
        filter.selected = source;
        filter.update(&self.snapshot, mode);
        self.checked.clear();
    }
}

#[derive(Clone)]
enum SourceTarget {
    Default,
    Additional(PathBuf),
    New,
}

struct SourceManager {
    owner: Entity<Switcher>,
    mode: MediaMode,
    _subscription: Subscription,
}

impl Switcher {
    pub(super) fn render_source_filter(
        &self,
        mode: MediaMode,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let media = &self.theme_ui.media;
        let paths = media.snapshot.file_sources(mode);
        let labels = folder_labels(paths);
        let selected = media.source_filter(mode);
        let all = crate::tr!("media.source_filter_all");
        let folder = paths
            .iter()
            .position(|path| Some(path.as_path()) == selected)
            .map_or(all, |index| labels[index].as_str());
        let label = crate::tr!("media.source_filter"; folder = folder);
        let tooltip = selected.map_or_else(|| label.clone(), display_path);
        let choices: Vec<_> = std::iter::once((None, all.to_owned()))
            .chain(paths.iter().cloned().map(Some).zip(labels))
            .collect();
        let selected = selected.map(Path::to_path_buf);
        let owner = cx.entity().downgrade();
        Button::new("media-source-filter")
            .outline()
            .small()
            .max_w_48()
            .label(label)
            .tooltip(tooltip)
            .icon(IconName::ChevronDown)
            .disabled(disabled || paths.is_empty())
            .dropdown_menu(move |mut menu, _, _| {
                for (source, label) in &choices {
                    let checked = source == &selected;
                    let item = if let Some(path) = source {
                        let detail = display_path(path);
                        let text = label.clone();
                        PopupMenuItem::element(move |_, _| {
                            let detail = detail.clone();
                            div()
                                .id("source-filter-label")
                                .flex_1()
                                .min_w_0()
                                .max_w(rems(15.))
                                .truncate()
                                .tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(detail.clone())
                                        .build(window, cx)
                                })
                                .child(text.clone())
                        })
                    } else {
                        PopupMenuItem::new(label.clone())
                    };
                    let owner = owner.clone();
                    let source = source.clone();
                    menu = menu.item(item.checked(checked).on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.operation_pending() || this.theme_ui.media.busy {
                                return;
                            }
                            let media = &mut this.theme_ui.media;
                            if media.mode == mode && media.source_filter(mode) != source.as_deref()
                            {
                                media.set_source_filter(mode, source.clone());
                                this.media_filter_changed(cx);
                            }
                        });
                    }));
                }
                menu
            })
    }

    pub(super) fn manage_media_sources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.manage_media_sources_for(self.theme_ui.media.mode, window, cx);
    }

    pub(crate) fn manage_media_sources_for(
        &mut self,
        mode: MediaMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() || self.theme_ui.media.busy || window.has_active_dialog(cx) {
            return;
        }
        let owner = cx.entity();
        let content = cx.new(|cx| SourceManager {
            _subscription: cx.observe(&owner, |_, _, cx| cx.notify()),
            owner: owner.clone(),
            mode,
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            let content = content.clone();
            let cancel_owner = owner.clone();
            let busy = owner.read(cx).operation_pending() || owner.read(cx).theme_ui.media.busy;
            dialog
                .title(crate::tr!("media.sources_title"; library = mode.label()))
                .w(window.rem_size() * 43.)
                .centered()
                .overlay_closable(true)
                .on_cancel(move |_, _, cx| {
                    !cancel_owner.read(cx).operation_pending()
                        && !cancel_owner.read(cx).theme_ui.media.busy
                })
                .on_ok(|_, _, _| false)
                .content(move |body, window, _| {
                    let height = (window.rem_size() * 24.).min(window.viewport_size().height * 0.6);
                    body.px_0().h(height).min_h_0().child(content.clone())
                })
                .footer(
                    Button::new("close-source-manager")
                        .outline()
                        .label(crate::tr!("media.close"))
                        .disabled(busy)
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
        });
    }

    fn change_media_source(
        &mut self,
        mode: MediaMode,
        target: SourceTarget,
        path: PathBuf,
        origin: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() || self.theme_ui.media.busy {
            return;
        }
        if matches!(target, SourceTarget::Default) {
            let mut settings = self.snapshot.settings.clone();
            let value = path.to_string_lossy().into_owned();
            match mode {
                MediaMode::Images => settings.theme_image_directory = value,
                MediaMode::Videos => settings.theme_video_directory = value,
                MediaMode::WallpaperEngine => settings.wallpaper_engine_directory = value,
                MediaMode::All | MediaMode::Themes => return,
            }
            self.theme_ui.media.error.clear();
            self.run_with_origin(Operation::Settings(settings), Some(origin), cx);
            return;
        }
        self.theme_ui.media.busy = true;
        self.theme_ui.media.error.clear();
        let library = self.theme_ui.media.library.clone();
        let job = cx.background_spawn(async move {
            match target {
                SourceTarget::New => library.set_source(mode, path, true),
                SourceTarget::Additional(previous) => library.replace_source(mode, &previous, path),
                SourceTarget::Default => unreachable!(),
            }
        });
        self.finish_media_sources(job, cx);
    }

    fn remove_media_source(&mut self, mode: MediaMode, path: PathBuf, cx: &mut Context<Self>) {
        if self.operation_pending() || self.theme_ui.media.busy {
            return;
        }
        self.theme_ui.media.busy = true;
        self.theme_ui.media.error.clear();
        let library = self.theme_ui.media.library.clone();
        let job = cx.background_spawn(async move { library.set_source(mode, path, false) });
        self.finish_media_sources(job, cx);
    }

    fn finish_media_sources(&self, job: Task<anyhow::Result<()>>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.theme_ui.media.busy = false;
                match result {
                    Ok(()) => {
                        this.invalidate_media();
                        this.refresh_media(cx);
                    }
                    Err(error) => this.theme_ui.media.error = format!("{error:#}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl SourceManager {
    fn choose_source(&self, target: SourceTarget, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        let mode = self.mode;
        if owner.read(cx).operation_pending() || owner.read(cx).theme_ui.media.busy {
            return;
        }
        let origin = window.window_handle();
        owner.update(cx, |owner, cx| {
            owner.prompt_open = true;
            cx.notify();
        });
        // The native picker may synchronously paint its owner. Release the dialog lease first.
        cx.defer(move |cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(crate::tr!("media.choose_directory").into()),
            });
            cx.spawn(async move |cx| {
                let result = receiver.await;
                owner.update(cx, |owner, cx| {
                    owner.prompt_open = false;
                    match result {
                        Ok(Ok(Some(paths))) => {
                            if let Some(path) = paths.into_iter().next() {
                                owner.change_media_source(mode, target, path, origin, cx);
                            }
                        }
                        Ok(Ok(None)) => {}
                        _ => owner.theme_ui.media.error = crate::tr!("media.picker_failed").into(),
                    }
                    cx.notify();
                });
            })
            .detach();
        });
    }

    fn render_source(
        &self,
        path: Option<&Path>,
        default: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = self.owner.read(cx);
        let disabled = owner.operation_pending() || owner.theme_ui.media.busy;
        let target = if default {
            SourceTarget::Default
        } else {
            SourceTarget::Additional(path.expect("additional source has a path").to_path_buf())
        };
        let label = path.map_or_else(
            || {
                if cfg!(target_os = "macos") {
                    crate::tr!("media.auto_wallpaper_macos")
                } else {
                    crate::tr!("media.auto_steam")
                }
                .to_owned()
            },
            display_path,
        );
        let id: ElementId = SharedString::from(format!("source:{default}:{label}")).into();
        div()
            .id(id.clone())
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap_2()
            .py_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().text_sm().font_semibold().child(if default {
                crate::tr!("media.default_source")
            } else {
                crate::tr!("media.additional_source")
            }))
            .child(div().text_xs().min_w_0().truncate().child(label))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new((id.clone(), "change"))
                            .outline()
                            .small()
                            .label(crate::tr!("media.change_source"))
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose_source(target.clone(), window, cx)
                            })),
                    )
                    .children(path.map(|path| {
                        let folder = path.to_path_buf();
                        Button::new((id.clone(), "open"))
                            .outline()
                            .small()
                            .icon(IconName::FolderOpen)
                            .label(crate::tr!("media.open_source"))
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.owner.update(cx, |owner, cx| {
                                    owner.open_media_folder(folder.clone(), cx)
                                });
                            }))
                    }))
                    .children((!default).then(|| {
                        let path = path.expect("additional source has a path").to_path_buf();
                        Button::new((id, "remove"))
                            .outline()
                            .small()
                            .label(crate::tr!("media.remove_source_button"))
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.owner.update(cx, |owner, cx| {
                                    owner.remove_media_source(this.mode, path.clone(), cx)
                                });
                            }))
                    })),
            )
            .into_any_element()
    }
}

impl Render for SourceManager {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.owner.read(cx);
        let media = &owner.theme_ui.media;
        let disabled = owner.operation_pending() || media.busy;
        let defaults = media.snapshot.default_sources(self.mode).to_vec();
        let sources = media.snapshot.sources(self.mode).to_vec();
        let error = if !media.error.is_empty() {
            media.error.clone()
        } else if owner.is_error {
            owner.message.clone()
        } else {
            media.snapshot.warnings(self.mode).join("\n")
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .pb_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(crate::tr!("media.sources_help")),
                    )
                    .child(
                        Button::new("add-media-source")
                            .outline()
                            .small()
                            .icon(IconName::Plus)
                            .label(crate::tr!("media.add_source"))
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_source(SourceTarget::New, window, cx)
                            })),
                    ),
            )
            .child(
                div().flex_1().min_h_0().overflow_y_scrollbar().child(
                    div()
                        .flex()
                        .flex_col()
                        .px_4()
                        .children(
                            defaults
                                .iter()
                                .map(|path| self.render_source(Some(path), true, cx)),
                        )
                        .children(
                            defaults
                                .is_empty()
                                .then(|| self.render_source(None, true, cx)),
                        )
                        .children(
                            sources
                                .iter()
                                .map(|path| self.render_source(Some(path), false, cx)),
                        )
                        .children((!error.is_empty()).then(|| {
                            div()
                                .py_2()
                                .text_xs()
                                .text_color(cx.theme().warning)
                                .child(error)
                        })),
                ),
            )
    }
}
