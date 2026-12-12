use super::*;
use crate::media_library::{
    LibraryItem, MediaEntry, MediaLibrary, MediaMode, MediaSnapshot, ui::media_items::display_path,
};
use gpui_kit::base::Link;
use gpui_kit::component::{
    WindowExt, dialog::DialogButtonProps, menu::PopupMenu, scroll::ScrollableElement,
};
use std::path::Path;
#[cfg(all(test, target_os = "windows"))]
pub(super) mod drop_tests;
mod selection;
mod sources;

use crate::media_library::tabs::TypeFilter;

pub(super) struct MediaPanel {
    pub(super) mode: MediaMode,
    library: MediaLibrary,
    all: Vec<LibraryItem>,
    pub(super) snapshot: MediaSnapshot,
    selected: std::collections::BTreeMap<u8, String>,
    scroll: UniformListScrollHandle,
    busy: bool,
    loaded: bool,
    directories: (String, String, String),
    error: String,
    visited_images: bool,
    refresh_again: bool,
    initial_mode_pending: bool,
    hovered_workshop_preview: Option<PathBuf>,
    workshop_filter: TypeFilter,
    all_filter: TypeFilter,
    workshop_matches: Vec<usize>,
    image_sources: sources::FolderFilter,
    video_sources: sources::FolderFilter,
    multi_select: bool,
    checked: BTreeSet<String>,
}
impl MediaPanel {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            mode: MediaMode::All,
            all: Vec::new(),
            library: MediaLibrary::new(path),
            snapshot: MediaSnapshot::default(),
            selected: Default::default(),
            scroll: UniformListScrollHandle::new(),
            busy: false,
            loaded: false,
            directories: Default::default(),
            error: String::new(),
            visited_images: false,
            refresh_again: false,
            initial_mode_pending: true,
            hovered_workshop_preview: None,
            workshop_filter: TypeFilter::All,
            all_filter: TypeFilter::All,
            workshop_matches: Vec::new(),
            image_sources: Default::default(),
            video_sources: Default::default(),
            multi_select: false,
            checked: BTreeSet::new(),
        }
    }
    fn entries(&self) -> impl ExactSizeIterator<Item = &MediaEntry> {
        let entries = self.snapshot.entries(self.mode);
        let matches = match self.mode {
            MediaMode::Images => self.image_sources.matches(),
            MediaMode::Videos => self.video_sources.matches(),
            MediaMode::WallpaperEngine if self.workshop_filter != TypeFilter::All => {
                Some(self.workshop_matches.as_slice())
            }
            _ => None,
        };
        (0..matches.map_or(entries.len(), <[usize]>::len))
            .map(move |index| &entries[matches.map_or(index, |matches| matches[index])])
    }
    pub(super) fn rebuild_all(
        &mut self,
        themes: &[crate::media_library::theme_catalog::ThemeEntry],
        view: &crate::media_library::ui::view_prefs::ThemeView,
    ) {
        self.all = view.collect_items(themes, &self.snapshot, self.all_filter);
    }
    pub(super) fn select_all_item(&mut self, id: String) {
        self.selected.insert(MediaMode::All as u8, id);
    }
    pub(super) fn all_id(&self) -> Option<&str> {
        self.selected
            .get(&(MediaMode::All as u8))
            .map(String::as_str)
    }
    pub(super) fn mode_for_id(&self, id: &str) -> MediaMode {
        self.all
            .iter()
            .find(|i| i.id == id)
            .map_or(MediaMode::All, |i| i.mode)
    }
    pub(super) fn selected_mode(&self) -> MediaMode {
        if self.mode == MediaMode::All {
            self.all_id()
                .map_or(MediaMode::All, |id| self.mode_for_id(id))
        } else {
            self.mode
        }
    }
    fn selected_index(&self) -> Option<usize> {
        if self.mode == MediaMode::All {
            let id = self.all_id()?;
            self.all.iter().position(|i| i.id == id)
        } else {
            let entry = self.selected()?;
            self.entries().position(|e| e.path == entry.path)
        }
    }
    fn count(&self) -> usize {
        if self.mode == MediaMode::All {
            self.all.len()
        } else {
            self.entries().len()
        }
    }
    pub(super) fn selected(&self) -> Option<&MediaEntry> {
        if self.mode == MediaMode::All {
            let item = self.all.get(self.selected_index()?)?;
            return self.snapshot.entries(item.mode).get(item.index);
        }
        let selected = self.selected.get(&(self.mode as u8))?;
        self.entries()
            .find(|entry| entry.path.to_string_lossy() == selected.as_str())
    }

    fn wallpaper_neighbors(
        &self,
        active: Option<&Path>,
    ) -> (Option<&MediaEntry>, Option<&MediaEntry>) {
        let mut first = None;
        let mut previous = None;
        let mut found_active = false;
        for entry in self.entries() {
            if active.is_some_and(|path| entry.path == path) {
                found_active = true;
            } else if entry.can_apply(self.mode) {
                if found_active {
                    return (previous, Some(entry));
                }
                first.get_or_insert(entry);
                previous = Some(entry);
            }
        }
        (previous, if found_active { None } else { first })
    }

    fn set_workshop_filter(&mut self, filter: TypeFilter) {
        self.workshop_filter = filter;
        self.update_workshop_matches();
    }

    fn update_workshop_matches(&mut self) {
        self.workshop_matches.clear();
        let filter = self.workshop_filter;
        if filter != TypeFilter::All {
            self.workshop_matches
                .extend(self.snapshot.wallpapers.iter().enumerate().filter_map(
                    |(index, entry)| {
                        filter
                            .matches(MediaMode::WallpaperEngine, &entry.kind)
                            .then_some(index)
                    },
                ));
        }
    }

    pub(super) fn sort(&mut self, view: &crate::media_library::ui::view_prefs::ThemeView) {
        view.sort_media(&mut self.snapshot);
        self.update_workshop_matches();
        self.image_sources.update(&self.snapshot, MediaMode::Images);
        self.video_sources.update(&self.snapshot, MediaMode::Videos);
    }
}

impl Switcher {
    pub(crate) fn media_snapshot(&self) -> &MediaSnapshot {
        &self.theme_ui.media.snapshot
    }

    pub(crate) fn can_switch_media(&self) -> bool {
        self.loaded
            && !self.operation_pending()
            && self.theme_ui.media.loaded
            && !self.theme_ui.media.busy
    }

    pub(crate) fn media_library_message(&self) -> Option<&str> {
        let media = &self.theme_ui.media;
        if media.busy {
            Some(crate::tr!("media.loading"))
        } else if !media.error.is_empty() {
            Some(&media.error)
        } else {
            None
        }
    }

    pub(crate) fn switch_media_from_tray(
        &mut self,
        mode: MediaMode,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        if !self.can_switch_media() {
            return;
        }
        let Some(entry) = self
            .media_snapshot()
            .entries(mode)
            .iter()
            .find(|entry| entry.path == path)
        else {
            return;
        };
        if !entry.can_apply(mode) {
            return;
        }
        match media_operation(entry, mode, self.media_snapshot()) {
            Ok(operation) => self.run_with_origin(operation, None, cx),
            Err(error) => self.report_shell_error(format!("{error:#}"), cx),
        }
    }

    pub(crate) fn import_media(
        &mut self,
        mode: MediaMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending()
            || !self.loaded
            || self.theme_ui.media.busy
            || !matches!(mode, MediaMode::Images | MediaMode::Videos)
        {
            return;
        }
        self.prompt_open = true;
        let owner = cx.entity().downgrade();
        let origin = window.window_handle();
        let prompt = if mode == MediaMode::Images {
            crate::tr!("media.choose_images")
        } else {
            crate::tr!("media.choose_videos")
        };
        cx.notify();
        cx.defer(move |cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some(prompt.into()),
            });
            cx.spawn(async move |cx| {
                let result = receiver.await;
                cx.update(|cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.prompt_open = false;
                        match result {
                            Ok(Ok(Some(paths))) => {
                                if !paths.is_empty() {
                                    this.theme_ui.media.set_source_filter(mode, None);
                                    this.run_with_origin(
                                        Operation::ImportMedia(mode, paths),
                                        Some(origin),
                                        cx,
                                    );
                                }
                            }
                            Ok(Ok(None)) => {}
                            Ok(Err(error)) => this.show_theme_error(
                                crate::tr!(
                                    "theme_controls.could_not_select_theme_files";
                                    error = format!("{:#}", error)
                                ),
                                cx,
                            ),
                            Err(_) => this.show_theme_error(
                                crate::tr!(
                                    "theme_controls.the_file_picker_returned_no_result_try_again"
                                )
                                .into(),
                                cx,
                            ),
                        }
                        cx.notify();
                    });
                });
            })
            .detach();
        });
    }

    pub(super) fn import_dropped_files(
        &mut self,
        files: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() || !self.loaded {
            return;
        }
        let mode = self.theme_ui.media.mode;
        let paths = files.paths().to_vec();
        if paths.is_empty() {
            return;
        }
        let operation = match mode {
            MediaMode::Themes => Operation::ImportThemes(paths),
            MediaMode::Images | MediaMode::Videos => {
                if self.theme_ui.media.busy {
                    return;
                }
                self.theme_ui.media.set_source_filter(mode, None);
                Operation::ImportMedia(mode, paths)
            }
            MediaMode::All | MediaMode::WallpaperEngine => return,
        };
        self.run(operation, window, cx);
    }

    pub(super) fn clear_workshop_preview_hover(&mut self) {
        self.theme_ui.media.hovered_workshop_preview = None;
    }

    pub(crate) fn thumbnail_cache_cleared(&mut self, cx: &mut Context<Self>) {
        for entry in &mut self.themes.themes {
            if let Some(preview) = &mut entry.preview {
                preview.refresh_revision();
            }
        }
        for entry in self
            .theme_ui
            .media
            .snapshot
            .images
            .iter_mut()
            .chain(&mut self.theme_ui.media.snapshot.videos)
            .chain(&mut self.theme_ui.media.snapshot.wallpapers)
        {
            if let Some(preview) = &mut entry.preview {
                preview.refresh_revision();
            }
        }
        cx.notify();
    }

    fn active_library_id(&self) -> Option<String> {
        let id = self.themes.selected.as_deref()?;
        if crate::targets::codex::themes::mode_for_selection(Some(id)) == MediaMode::Themes {
            Some(id.to_owned())
        } else {
            self.themes
                .media_path()
                .map(|p| p.to_string_lossy().into_owned())
        }
    }
    fn active_library(&self) -> MediaMode {
        if self.themes.selected.is_none() || self.theme_ui.view.applied_from_all {
            MediaMode::All
        } else {
            self.theme_ui
                .view
                .tabs
                .resolve(crate::targets::codex::themes::mode_for_selection(
                    self.themes.selected.as_deref(),
                ))
        }
    }
    pub(super) fn initialize_media_mode(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.theme_ui.media.initial_mode_pending) {
            return;
        }
        let mode = self.active_library();
        self.theme_ui.media.mode = mode;
        self.clear_workshop_preview_hover();
        if mode == MediaMode::All {
            if let Some(id) = self.active_library_id() {
                self.theme_ui.media.select_all_item(id);
            }
        } else if let Some(path) = self.themes.media_path() {
            self.theme_ui
                .media
                .selected
                .insert(mode as u8, path.to_string_lossy().into_owned());
        }
        self.refresh_media(cx);
    }

    fn locate_active_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.themes.selected.is_none() {
            return;
        }
        let mode = self.active_library();
        self.theme_ui.media.initial_mode_pending = false;
        self.theme_ui.media.mode = mode;
        self.clear_workshop_preview_hover();
        self.theme_ui.multi_select = false;
        self.theme_ui.media.multi_select = false;
        self.theme_ui.media.checked.clear();
        if mode == MediaMode::All {
            if self.theme_ui.media.all_filter != TypeFilter::All {
                self.theme_ui.media.all_filter = TypeFilter::All;
                self.theme_ui
                    .media
                    .rebuild_all(&self.themes.themes, &self.theme_ui.view);
            }
            if let Some(id) = self.active_library_id() {
                self.theme_ui.media.select_all_item(id);
            }
        } else if mode == MediaMode::Themes {
            self.select_applied_theme();
        } else if let Some(path) = self.themes.media_path() {
            let media = &mut self.theme_ui.media;
            media
                .selected
                .insert(mode as u8, path.to_string_lossy().into_owned());
            if media.selected().is_none() {
                match mode {
                    MediaMode::Images | MediaMode::Videos => media.set_source_filter(mode, None),
                    MediaMode::WallpaperEngine => media.set_workshop_filter(TypeFilter::All),
                    MediaMode::All | MediaMode::Themes => {}
                }
            }
        }
        self.refresh_media(cx);
        self.scroll_to_selected_theme();
        // Reissue after the destination list mounts; a pending scan also
        // scrolls after its entries arrive, and reflow handles column changes.
        let owner = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |this, cx| {
                this.scroll_to_selected_theme();
                cx.notify();
            });
        });
        window.focus(&self.theme_focus, cx);
        cx.notify();
    }

    pub(super) fn invalidate_media(&mut self) {
        self.theme_ui.media.loaded = false;
    }

    pub(super) fn remember_image_framing(
        &mut self,
        path: PathBuf,
        framing: crate::media_library::Framing,
    ) {
        self.theme_ui
            .media
            .snapshot
            .remember_framing(&path, framing);
    }

    pub(super) fn refresh_media(&mut self, cx: &mut Context<Self>) {
        let directories = (
            self.snapshot.settings.theme_image_directory.clone(),
            self.snapshot.settings.theme_video_directory.clone(),
            self.snapshot.settings.wallpaper_engine_directory.clone(),
        );
        let media = &mut self.theme_ui.media;
        if !self.loaded {
            return;
        }
        // All three libraries also feed the tray, even before their tab is opened.
        if media.busy {
            media.refresh_again = true;
            return;
        }
        if media.loaded && media.directories == directories {
            return;
        }
        media.busy = true;
        media.directories = directories.clone();
        let library = media.library.clone();
        let job = cx.background_spawn(async move {
            library.scan(&directories.0, &directories.1, &directories.2)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let media = &mut this.theme_ui.media;
                media.busy = false;
                match result {
                    Ok(snapshot) => {
                        media.snapshot = snapshot;
                        media.sort(&this.theme_ui.view);
                        media.rebuild_all(&this.themes.themes, &this.theme_ui.view);
                        let present: BTreeSet<_> = media.entries().map(MediaEntry::id).collect();
                        media.checked.retain(|id| present.contains(id));
                        media.loaded = true;
                        media.error.clear();
                        for mode in [
                            MediaMode::Images,
                            MediaMode::Videos,
                            MediaMode::WallpaperEngine,
                        ] {
                            let selected = media.selected.get(&(mode as u8));
                            if !media
                                .snapshot
                                .entries(mode)
                                .iter()
                                .any(|entry| Some(&entry.id()) == selected)
                            {
                                let entry = media
                                    .snapshot
                                    .entries(mode)
                                    .iter()
                                    .find(|entry| {
                                        Some(entry.path.as_path()) == this.themes.media_path()
                                    })
                                    .or_else(|| media.snapshot.entries(mode).first());
                                if let Some(entry) = entry {
                                    media.selected.insert(mode as u8, entry.id());
                                } else {
                                    media.selected.remove(&(mode as u8));
                                }
                            }
                        }
                        this.scroll_to_selected_media();
                    }
                    Err(error) => media.error = format!("{error:#}"),
                }
                let current = (
                    &this.snapshot.settings.theme_image_directory,
                    &this.snapshot.settings.theme_video_directory,
                    &this.snapshot.settings.wallpaper_engine_directory,
                );
                if current
                    != (
                        &this.theme_ui.media.directories.0,
                        &this.theme_ui.media.directories.1,
                        &this.theme_ui.media.directories.2,
                    )
                    || std::mem::take(&mut this.theme_ui.media.refresh_again)
                {
                    this.theme_ui.media.loaded = false;
                    this.refresh_media(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn scroll_to_selected_media(&self) {
        if let Some(ix) = self.theme_ui.media.selected_index() {
            self.theme_ui
                .media
                .scroll
                .scroll_to_item(ix / self.theme_columns(), ScrollStrategy::Nearest);
        }
    }

    #[cfg(all(test, target_os = "windows"))]
    pub(super) fn scroll_to_workshop_preview_row(&self, row: usize) {
        self.theme_ui
            .media
            .scroll
            .scroll_to_item_strict(row, ScrollStrategy::Top);
    }

    fn media_filter_changed(&self, cx: &mut Context<Self>) {
        let media = &self.theme_ui.media;
        if media.selected_index().is_some() {
            self.scroll_to_selected_media();
        } else if media.count() > 0 {
            media.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    pub(super) fn render_library_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let project_name =
            (crate::targets::codex::themes::mode_for_selection(self.themes.selected.as_deref())
                == MediaMode::WallpaperEngine)
                .then(|| {
                    self.theme_ui
                        .media
                        .snapshot
                        .wallpapers
                        .iter()
                        .find(|entry| Some(entry.path.as_path()) == self.themes.media_path())
                        .map(|entry| entry.name.clone())
                })
                .flatten();
        let name = project_name
            .or_else(|| {
                self.themes
                    .image
                    .as_ref()
                    .or(self.themes.video.as_ref())
                    .and_then(|p| p.file_stem())
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .or_else(|| {
                self.themes
                    .themes
                    .iter()
                    .find(|t| Some(&t.id) == self.themes.selected.as_ref())
                    .map(|t| t.name.clone())
            })
            .unwrap_or_else(|| crate::tr!("shell.theme_off").into());
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .flex_shrink_0()
            .gap_3()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .font_semibold()
                            .truncate()
                            .child(crate::tr!("theme_panel.current"; name = name)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.themes.status.message()),
                    ),
            )
            .child({
                let locate_entity = cx.entity().downgrade();
                let off_entity = locate_entity.clone();
                let off_disabled =
                    self.operation_pending() || !self.loaded || self.themes.selected.is_none();
                crate::media_library::ui::chrome::render_active_theme_actions(
                    "locate-active-theme",
                    "disable-theme",
                    self.themes.selected.is_none(),
                    off_disabled,
                    move |window, cx| {
                        let _ = locate_entity
                            .update(cx, |this, cx| this.locate_active_theme(window, cx));
                    },
                    move |window, cx| {
                        let _ = off_entity.update(cx, |this, cx| {
                            this.run(Operation::SelectTheme(None), window, cx)
                        });
                    },
                )
            })
            .child(crate::media_library::tabs::render(
                "media-modes",
                self.theme_ui.view.tabs,
                self.theme_ui.media.mode,
                cx.listener(|this, mode: &MediaMode, window, cx| {
                    let mode = *mode;
                    this.theme_ui.media.initial_mode_pending = false;
                    this.theme_ui.media.mode = mode;
                    this.theme_ui.multi_select = false;
                    this.clear_workshop_preview_hover();
                    this.theme_ui.media.multi_select = false;
                    this.theme_ui.media.checked.clear();
                    this.invalidate_media();
                    if mode == MediaMode::Images && !this.theme_ui.media.visited_images {
                        if let Some(path) = &this.themes.image {
                            this.theme_ui
                                .media
                                .selected
                                .insert(mode as u8, path.to_string_lossy().into_owned());
                        }
                        this.theme_ui.media.visited_images = true;
                    }
                    this.scroll_to_selected_theme();
                    this.refresh_media(cx);
                    window.focus(&this.theme_focus, cx);
                    cx.notify();
                }),
                {
                    let owner = cx.entity().downgrade();
                    move |tabs, window, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            this.theme_ui.view.tabs = tabs;
                            if tabs.resolve(this.theme_ui.media.mode) != this.theme_ui.media.mode {
                                this.theme_ui.media.mode = MediaMode::All;
                                this.theme_ui.media.initial_mode_pending = false;
                                this.theme_ui.multi_select = false;
                                this.theme_ui.media.multi_select = false;
                                this.theme_ui.media.checked.clear();
                                this.clear_workshop_preview_hover();
                                this.scroll_to_selected_media();
                            }
                            this.save_theme_view(cx);
                            window.focus(&this.theme_focus, cx);
                            cx.notify();
                        });
                    }
                },
            ))
    }

    pub(super) fn render_gallery_button(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        crate::media_library::ui::chrome::render_download_themes_button(
            "theme-gallery",
            disabled,
            move |_, cx| {
                let _ = entity.update(cx, |this, cx| this.open_theme_gallery(cx));
            },
        )
    }
    pub(super) fn render_library_folder_button(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        Button::new("theme-library-folder")
            .outline()
            .small()
            .icon(IconName::FolderOpen)
            .label(crate::tr!("theme_panel.library_folder_btn_label"))
            .disabled(disabled)
            .on_click(
                cx.listener(|this, _, window, cx| this.run(Operation::OpenThemes, window, cx)),
            )
    }

    fn render_source_button(&self, disabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("media-sources")
            .outline()
            .small()
            .icon(IconName::FolderOpen)
            .label(crate::tr!("media.sources"))
            .disabled(disabled)
            .on_click(cx.listener(|this, _, window, cx| this.manage_media_sources(window, cx)))
    }

    fn render_open_wallpaper_engine_button(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        crate::media_library::ui::chrome::render_open_wallpaper_engine_button(
            "open-wallpaper-engine",
            disabled,
            move |window, cx| {
                let _ = entity.update(cx, |this, cx| this.open_wallpaper_engine(window, cx));
            },
        )
    }

    pub(crate) fn media_sources_map(&self) -> std::collections::BTreeMap<String, Vec<PathBuf>> {
        self.theme_ui.media.snapshot.sources.clone()
    }

    pub(crate) fn open_wallpaper_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() || self.prompt_open || window.has_active_dialog(cx) {
            return;
        }
        let configured = self.snapshot.settings.wallpaper_engine_app_path.clone();
        self.prompt_open = true;
        cx.notify();
        let job =
            cx.background_spawn(
                async move { crate::media_library::wallpaper_app::launch(&configured) },
            );
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.prompt_open = false;
                match result {
                    Ok(crate::media_library::wallpaper_app::LaunchOutcome::Opened) => {}
                    Ok(crate::media_library::wallpaper_app::LaunchOutcome::NotInstalled) => {
                        this.show_wallpaper_engine_missing(window, cx);
                    }
                    Err(error) => this.report_shell_error(format!("{error:#}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_wallpaper_engine_missing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_open = true;
        let owner = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let owner = owner.clone();
            alert
                .title(crate::tr!("media.wallpaper_engine_unavailable_title"))
                .description(if cfg!(target_os = "macos") {
                    crate::tr!("media.wallpaper_engine_unavailable_macos")
                } else if cfg!(windows) {
                    crate::tr!("media.wallpaper_engine_not_installed")
                } else {
                    crate::tr!("media.wallpaper_engine_unavailable_platform")
                })
                .children(cfg!(target_os = "macos").then(|| {
                    Link::new("wallpaper-machine-download")
                        .href("https://www.wallpapermachine.app/")
                        .open_with(|url, _, _, cx| cx.open_url(url))
                        .accessibility_label(crate::tr!("media.download_wallpaper_machine"))
                        .text_color(cx.theme().link)
                        .text_decoration_1()
                        .cursor_pointer()
                        .rounded_sm()
                        .px_1()
                        .py_1()
                        .hover(|style| style.bg(cx.theme().muted))
                        .focus_visible(|style| style.bg(cx.theme().muted))
                        .child(crate::tr!("media.download_wallpaper_machine"))
                }))
                .button_props(DialogButtonProps::default().ok_text(crate::tr!("theme_controls.ok")))
                .on_close(move |_, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.prompt_open = false;
                        cx.notify();
                    });
                })
        });
    }

    fn media_activation_blocked(&self, window: &mut Window, cx: &mut App) -> bool {
        self.operation_pending()
            || self.theme_ui.media.busy
            || self.theme_ui.media.multi_select
            || window.has_active_dialog(cx)
            || crate::platform::native_modal::active(cx).is_some()
    }

    pub(super) fn activate_media_or_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_ui.media.mode == MediaMode::Themes {
            self.switch_selected_theme(window, cx);
            return;
        }
        if self.media_activation_blocked(window, cx) {
            return;
        }
        if self.theme_ui.media.selected_mode() == MediaMode::Themes {
            if let Some(theme) = self.selected_theme() {
                self.run(Operation::SelectTheme(Some(theme.id.clone())), window, cx);
            }
            return;
        }
        self.activate_media(window, cx);
    }
    fn all_neighbors(&self) -> (Option<&LibraryItem>, Option<&LibraryItem>) {
        let media = &self.theme_ui.media;
        LibraryItem::neighbors(&media.all, self.active_library_id().as_deref(), |item| {
            item.mode == MediaMode::Themes
                || media.snapshot.entries(item.mode)[item.index].can_apply(item.mode)
        })
    }
    fn activate_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.media_activation_blocked(window, cx) {
            return;
        }
        if let Some(entry) = self.theme_ui.media.selected() {
            let mode = self.theme_ui.media.selected_mode();
            if !entry.can_apply(mode) {
                if mode == MediaMode::WallpaperEngine {
                    let kind = entry.kind.clone();
                    self.show_unsupported_wallpaper(kind, window, cx);
                }
                return;
            }
            match media_operation(entry, mode, &self.theme_ui.media.snapshot) {
                Ok(operation) => self.run(operation, window, cx),
                Err(error) => self.report_shell_error(format!("{error:#}"), cx),
            }
        }
    }

    fn wallpaper_navigation_targets(&self) -> (Option<&MediaEntry>, Option<&MediaEntry>) {
        let media = &self.theme_ui.media;
        if !matches!(media.mode, MediaMode::Videos | MediaMode::WallpaperEngine)
            || !self.can_switch_media()
            || self.checking_themes
            || media.multi_select
        {
            return (None, None);
        }
        let active =
            (crate::targets::codex::themes::mode_for_selection(self.themes.selected.as_deref())
                == media.mode)
                .then(|| self.themes.media_path())
                .flatten();
        media.wallpaper_neighbors(active)
    }

    fn switch_adjacent_wallpaper(
        &mut self,
        previous: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.media_activation_blocked(window, cx) {
            return;
        }
        if self.theme_ui.media.mode == MediaMode::All {
            let (prev, next) = self.all_neighbors();
            if let Some(item) = if previous { prev } else { next } {
                self.theme_ui.media.select_all_item(item.id.clone());
                self.scroll_to_selected_media();
                self.activate_media_or_theme(window, cx);
            }
            return;
        }
        let (before, after) = self.wallpaper_navigation_targets();
        let Some(id) = (if previous { before } else { after }).map(MediaEntry::id) else {
            return;
        };
        let media = &mut self.theme_ui.media;
        media.selected.insert(media.mode as u8, id);
        self.scroll_to_selected_media();
        self.activate_media(window, cx);
        cx.notify();
    }

    fn render_wallpaper_transport(
        &self,
        disabled: bool,
        show_volume: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let (can_previous, can_next) = if self.theme_ui.media.mode == MediaMode::All {
            let (prev, next) = self.all_neighbors();
            (prev.is_some(), next.is_some())
        } else {
            let (prev, next) = self.wallpaper_navigation_targets();
            (prev.is_some(), next.is_some())
        };
        let (paused, toggle_disabled) = self.playback_toggle_state(disabled);
        let prev_entity = cx.entity().downgrade();
        let toggle_entity = prev_entity.clone();
        let next_entity = prev_entity.clone();
        crate::media_library::ui::transport::render_transport_nav(
            crate::media_library::ui::transport::TransportNavProps {
                id_prefix: "",
                can_previous,
                can_next,
                paused,
                toggle_disabled,
            },
            move |window, cx| {
                let _ = prev_entity.update(cx, |this, cx| {
                    this.switch_adjacent_wallpaper(true, window, cx);
                });
            },
            move |_, cx| {
                let _ = toggle_entity.update(cx, |this, cx| {
                    this.toggle_wallpaper_playback_from_ui(cx);
                });
            },
            move |window, cx| {
                let _ = next_entity.update(cx, |this, cx| {
                    this.switch_adjacent_wallpaper(false, window, cx);
                });
            },
        )
        .children(show_volume.then(|| self.render_video_volume(disabled, cx)))
    }

    fn show_unsupported_wallpaper(
        &mut self,
        kind: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt_open = true;
        cx.notify();
        let owner = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let owner = owner.clone();
            alert
                .title(crate::tr!("media.unsupported_wallpaper_title"))
                .description(crate::tr!("media.unsupported_wallpaper_description"; kind = kind))
                .button_props(DialogButtonProps::default().ok_text(crate::tr!("theme_controls.ok")))
                .on_close(move |_, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.prompt_open = false;
                        cx.notify();
                    });
                })
        });
    }

    fn media_move(&mut self, direction: isize, cx: &mut Context<Self>) {
        let media = &mut self.theme_ui.media;
        let count = media.count();
        if count == 0 {
            return;
        }
        let selected = media.selected_index();
        let next = match selected {
            Some(index) => index.saturating_add_signed(direction).min(count - 1),
            None if direction == isize::MAX => count - 1,
            None => 0,
        };
        let id = if media.mode == MediaMode::All {
            media.all[next].id.clone()
        } else {
            media.entries().nth(next).expect("visible media index").id()
        };
        media.selected.insert(media.mode as u8, id);
        self.scroll_to_selected_media();
        cx.notify();
    }

    fn render_media_item(
        &self,
        mode: MediaMode,
        entry: &MediaEntry,
        grid: bool,
        height: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let path = entry.path.clone();
        let context_path = path.clone();
        let is_workshop_gif = mode == MediaMode::WallpaperEngine
            && entry.preview.as_ref().is_some_and(|preview| {
                preview
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
            });
        let hover_only = self.snapshot.settings.wallpaper_preview_hover_only;
        let animate_gif = is_workshop_gif
            && (!hover_only
                || self.theme_ui.media.hovered_workshop_preview.as_ref() == Some(&path));
        let hover_path = (is_workshop_gif && hover_only).then(|| path.clone());
        let row_id = SharedString::from(format!("media-row:{}", path.display()));
        let active =
            crate::targets::codex::themes::mode_for_selection(self.themes.selected.as_deref())
                == mode
                && self.themes.media_path() == Some(path.as_path());
        let can_apply = entry.can_apply(mode);
        let style_id = media_style_id(entry, mode);
        let multi_select = self.theme_ui.media.multi_select
            && matches!(mode, MediaMode::Images | MediaMode::Videos);
        let selected = if multi_select {
            self.theme_ui.media.checked.contains(&entry.id())
        } else if self.theme_ui.media.mode == MediaMode::All {
            self.theme_ui.media.all_id() == Some(path.to_string_lossy().as_ref())
        } else {
            self.theme_ui
                .media
                .selected()
                .is_some_and(|e| e.path == path)
        };
        let owner = cx.entity().downgrade();
        #[cfg(any(windows, target_os = "macos"))]
        let preview_entry = entry.clone();
        let card = crate::media_library::ui::media_items::item_button(
            "media",
            entry,
            crate::media_library::ui::media_items::MediaItemState {
                grid,
                height,
                active,
                selected,
                disabled: self.operation_pending(),
                supported: true,
                animate_gif,
                unsupported_badge: None,
                unsupported_hint: None,
            },
            cx,
        )
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            if multi_select {
                this.toggle_media_checked(path.to_string_lossy().into_owned(), cx);
                window.focus(&this.theme_focus, cx);
                return;
            }
            this.theme_ui.media.selected.insert(
                this.theme_ui.media.mode as u8,
                path.to_string_lossy().into_owned(),
            );
            window.focus(&this.theme_focus, cx);
            if event.click_count() == 2 {
                this.activate_media(window, cx);
            }
            cx.notify();
        }))
        .context_menu(move |mut menu: PopupMenu, _, _| {
            #[cfg(any(windows, target_os = "macos"))]
            if super::preview_window::media_source(&preview_entry, mode).is_some() {
                let owner = owner.clone();
                let entry = preview_entry.clone();
                menu = menu.item(
                    PopupMenuItem::new(crate::tr!("media.preview"))
                        .icon(IconName::Eye)
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if let Some(source) =
                                    super::preview_window::media_source(&entry, mode)
                                {
                                    this.open_media_preview(&entry.name, source, cx);
                                }
                            });
                        }),
                );
            }
            if can_apply || mode == MediaMode::WallpaperEngine {
                let apply_owner = owner.clone();
                let apply_path = context_path.clone();
                menu = menu.item(
                    PopupMenuItem::new(crate::tr!("media.apply"))
                        .icon(IconName::ArrowLeftRight)
                        .disabled(multi_select)
                        .on_click(move |_, window, cx| {
                            let _ = apply_owner.update(cx, |this, cx| {
                                let tab = this.theme_ui.media.mode;
                                this.theme_ui
                                    .media
                                    .selected
                                    .insert(tab as u8, apply_path.to_string_lossy().into_owned());
                                this.activate_media(window, cx);
                            });
                        }),
                );
            }
            // Every applicable wallpaper, including Wallpaper Engine web
            // and scene projects, can carry its own full style.
            if let Some(style_id) = style_id.clone() {
                let style_owner = owner.clone();
                let style_path = context_path.clone();
                menu = menu.item(
                    PopupMenuItem::new(crate::tr!("media.adjust"))
                        .icon(IconName::SlidersHorizontal)
                        .on_click(move |_, window, cx| {
                            let _ = style_owner.update(cx, |this, cx| {
                                let tab = this.theme_ui.media.mode;
                                this.theme_ui
                                    .media
                                    .selected
                                    .insert(tab as u8, style_path.to_string_lossy().into_owned());
                                this.edit_theme(style_id.clone(), window, cx);
                            });
                        }),
                );
            }
            let path = context_path.clone();
            let folder_owner = owner.clone();
            menu = menu.item(
                PopupMenuItem::new(crate::tr!("media.open_folder"))
                    .icon(IconName::FolderOpen)
                    .on_click(move |_, _, cx| {
                        let _ = folder_owner.update(cx, |this, cx| {
                            let path = if mode == MediaMode::WallpaperEngine {
                                path.clone()
                            } else {
                                path.parent().unwrap_or(&path).to_owned()
                            };
                            this.open_media_folder(path, cx);
                        });
                    }),
            );
            if matches!(mode, MediaMode::Images | MediaMode::Videos) {
                let owner = owner.clone();
                let path = context_path.clone();
                menu = menu.separator().item(
                    PopupMenuItem::new(crate::tr!("view.delete_2"))
                        .icon(IconName::Trash)
                        .on_click(move |_, window, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                let paths = if this.theme_ui.media.multi_select
                                    && this
                                        .theme_ui
                                        .media
                                        .checked
                                        .contains(&path.to_string_lossy().into_owned())
                                {
                                    this.media_targets()
                                } else {
                                    vec![path.clone()]
                                };
                                this.confirm_delete_media(paths, window, cx);
                            });
                        }),
                );
            }
            menu
        });
        div()
            .id(row_id)
            .group(crate::media_library::theme_items::FAVORITE_GROUP)
            .relative()
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .min_w_0()
            .h(rems(height))
            // The card's managed tooltip already owns its hover listener.
            .when_some(hover_path, |row, path| {
                row.on_hover(cx.listener(move |this, hovered, _, cx| {
                    let current = &mut this.theme_ui.media.hovered_workshop_preview;
                    if *hovered && current.as_ref() != Some(&path) {
                        *current = Some(path.clone());
                        cx.notify();
                    } else if !*hovered && current.as_ref() == Some(&path) {
                        *current = None;
                        cx.notify();
                    }
                }))
            })
            .children((multi_select && !grid).then(|| self.render_media_checkbox(entry, cx)))
            .child(card.flex_1())
            .child(self.render_favorite(&entry.id(), &entry.name, grid, cx))
            .children((multi_select && grid).then(|| {
                div()
                    .absolute()
                    .top_2()
                    .left_2()
                    .child(self.render_media_checkbox(entry, cx))
            }))
    }

    fn open_media_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let job = cx.background_spawn(async move { std::fs::create_dir_all(&path).map(|_| path) });
        cx.spawn(async move |this, cx| match job.await {
            Ok(path) => cx.update(|cx| cx.open_with_system(&path)),
            Err(error) => {
                let _ = this.update(cx, |this, cx| {
                    this.report_shell_error(format!("{error:#}"), cx)
                });
            }
        })
        .detach();
    }

    fn render_type_filter(&self, disabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let media = &self.theme_ui.media;
        let mode = media.mode;
        let owner = cx.entity().downgrade();
        let (id, filter) = if mode == MediaMode::All {
            ("all-type-filter", media.all_filter)
        } else {
            ("workshop-type-filter", media.workshop_filter)
        };
        filter.dropdown(id, mode, disabled, move |choice, cx| {
            let _ = owner.update(cx, |this, cx| {
                let media = &mut this.theme_ui.media;
                if media.mode != mode {
                    return;
                }
                if mode == MediaMode::All {
                    media.all_filter = choice;
                    media.rebuild_all(&this.themes.themes, &this.theme_ui.view);
                } else {
                    media.set_workshop_filter(choice);
                }
                media.hovered_workshop_preview = None;
                this.media_filter_changed(cx);
            });
        })
    }

    fn delete_selected_background(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_ui.media.selected_mode() == MediaMode::Themes {
            if let Some(t) = self.selected_theme() {
                self.confirm_delete_themes(vec![t.id.clone()], window, cx);
            }
        } else {
            self.confirm_delete_media(self.media_targets(), window, cx);
        }
    }
    fn render_all_row(
        &self,
        row: usize,
        columns: usize,
        grid: bool,
        grid_height: f32,
        list_height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = self
            .theme_ui
            .media
            .all
            .iter()
            .skip(row * columns)
            .take(columns);
        if !grid
            && let Some(item) = items.clone().next()
            && item.mode == MediaMode::Themes
        {
            return div()
                .h(rems(list_height + 0.5))
                .child(self.render_theme_row(&self.themes.themes[item.index], cx))
                .into_any_element();
        }
        let height = if grid { grid_height - 0.5 } else { list_height };
        div()
            .grid()
            .grid_cols(columns as u16)
            .w_full()
            .min_w_0()
            .gap_2()
            .px_3()
            .py_1()
            .h(rems(height + 0.5))
            .children(items.map(|item| {
                if item.mode == MediaMode::Themes {
                    div()
                        .w_full()
                        .min_w_0()
                        .h(rems(height))
                        .child(self.render_theme_card(&self.themes.themes[item.index], cx))
                        .into_any_element()
                } else {
                    self.render_media_item(
                        item.mode,
                        &self.theme_ui.media.snapshot.entries(item.mode)[item.index],
                        grid,
                        height,
                        cx,
                    )
                    .into_any_element()
                }
            }))
            .into_any_element()
    }
    pub(super) fn render_media_panel(
        &self,
        inline_effects: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let media = &self.theme_ui.media;
        let mode = media.mode;
        let disabled = self.operation_pending() || media.busy;
        let loading = media.busy || (!self.loaded && self.operation_pending());
        let (grid, columns, list_height, grid_height, size) = self.media_geometry();
        let all = mode == MediaMode::All;
        let count = media.count();
        let action_mode = media.selected_mode();
        let package = action_mode == MediaMode::Themes;
        let show_transport = matches!(
            mode,
            MediaMode::All | MediaMode::Videos | MediaMode::WallpaperEngine
        );
        let no_workshop_matches = mode == MediaMode::WallpaperEngine
            && count == 0
            && !media.snapshot.wallpapers.is_empty();
        let no_source_matches = count == 0 && media.source_filter(mode).is_some();
        let entity = cx.entity();
        let can_apply = media
            .selected()
            .is_some_and(|entry| entry.can_apply(action_mode));
        let can_adjust = media
            .selected()
            .is_some_and(|entry| entry.can_adjust(action_mode));
        let selected_live = media
            .selected()
            .is_some_and(|entry| entry.live_kind(action_mode).is_some());
        let web_controls = mode == MediaMode::WallpaperEngine
            && (self.themes.web_active() || (self.themes.video.is_none() && selected_live));
        let video_controls = all
            || mode == MediaMode::Videos
            || (mode == MediaMode::WallpaperEngine
                && !self.themes.web_active()
                && (self.themes.video.is_some()
                    || media.selected().is_some_and(|entry| entry.kind == "video")));
        let error = if !media.error.is_empty() {
            media.error.clone()
        } else if all {
            String::new()
        } else {
            media
                .snapshot
                .warnings(mode)
                .first()
                .cloned()
                .unwrap_or_default()
        };
        div()
            // Keep the TabBar's retained animation identity across all modes.
            .id("themes-panel")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .h_auto()
                    .max_h(relative(0.46))
                    .overflow_y_scrollbar()
                    // Set the id on `Scrollable` (after `overflow_y_scrollbar()`),
                    // matching `render_theme_panel`, so `Scrollable`'s default
                    // `Location::caller()` id does not reset `media-modes` TabBar
                    // animation state when switching to or from Themes.
                    .id("theme-toolbar")
                    .child(self.render_library_header(cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .flex_shrink_0()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .child(crate::media_library::ui::chrome::render_library_heading(
                                "codex-media",
                                format!("{} · {}", mode.label(), count),
                                mode,
                                cx,
                            ))
                            .children(
                                matches!(mode, MediaMode::Images | MediaMode::Videos)
                                    .then(|| self.render_media_selection(disabled, cx)),
                            )
                            .child(self.render_theme_layout(cx))
                            .child(self.render_theme_sort(cx))
                            .children(
                                (all || mode == MediaMode::WallpaperEngine)
                                    .then(|| self.render_type_filter(disabled, cx)),
                            )
                            .children(
                                matches!(mode, MediaMode::Images | MediaMode::Videos)
                                    .then(|| self.render_source_filter(mode, disabled, cx)),
                            )
                            .children(matches!(mode, MediaMode::Images | MediaMode::Videos).then(
                                || {
                                    let import_view = cx.entity().downgrade();
                                    crate::media_library::ui::chrome::render_import_button(
                                        "import-media",
                                        mode,
                                        disabled,
                                        move |window, cx| {
                                            let _ = import_view.update(cx, |this, cx| {
                                                this.import_media(mode, window, cx)
                                            });
                                        },
                                    )
                                },
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .children(
                                        (!all).then(|| self.render_source_button(disabled, cx)),
                                    )
                                    .children((mode == MediaMode::WallpaperEngine).then(|| {
                                        self.render_open_wallpaper_engine_button(disabled, cx)
                                    })),
                            ),
                    )
                    .children((!error.is_empty()).then(|| {
                        let detail = error.clone();
                        div()
                            .id("media-library-warning")
                            .px_3()
                            .text_xs()
                            .truncate()
                            .text_color(cx.theme().warning)
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(detail.clone())
                                    .build(window, cx)
                            })
                            .child(error)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .relative()
                    .track_focus(&self.theme_focus)
                    .key_context("Themes")
                    .on_children_prepainted(self.theme_grid_observer(cx))
                    .id("media-drop-target")
                    .test_support()
                    .can_drop(move |value, _, _| {
                        !disabled
                            && !all
                            && mode != MediaMode::WallpaperEngine
                            && value.is::<ExternalPaths>()
                    })
                    .drag_over::<ExternalPaths>(move |style, _, _, cx| {
                        if !disabled && !all && mode != MediaMode::WallpaperEngine {
                            style.bg(cx.theme().muted)
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                        this.import_dropped_files(files, window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &PreviousProfile, _, cx| {
                        this.media_move(-(this.theme_columns() as isize), cx)
                    }))
                    .on_action(cx.listener(|this, _: &NextProfile, _, cx| {
                        this.media_move(this.theme_columns() as isize, cx)
                    }))
                    .on_action(
                        cx.listener(|this, _: &PreviousTheme, _, cx| this.media_move(-1, cx)),
                    )
                    .on_action(cx.listener(|this, _: &NextTheme, _, cx| this.media_move(1, cx)))
                    .on_action(
                        cx.listener(|this, _: &FirstTheme, _, cx| this.media_move(isize::MIN, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &LastTheme, _, cx| this.media_move(isize::MAX, cx)),
                    )
                    .on_action(cx.listener(|this, _: &SwitchProfile, window, cx| {
                        this.activate_media_or_theme(window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &DeleteThemes, window, cx| {
                        this.delete_selected_background(window, cx);
                    }))
                    .on_action(
                        cx.listener(|this, _: &SelectAllThemes, _, cx| this.select_all_media(cx)),
                    )
                    .on_action(cx.listener(|this, _: &ToggleThemeSelection, _, cx| {
                        if this.theme_ui.media.multi_select
                            && let Some(entry) = this.theme_ui.media.selected()
                        {
                            let id = entry.id();
                            this.toggle_media_checked(id, cx);
                        }
                    }))
                    .on_action(cx.listener(|this, _: &EditSelectedTheme, window, cx| {
                        let media = &this.theme_ui.media;
                        if media.multi_select {
                            return;
                        }
                        let id = if media.selected_mode() == MediaMode::Themes {
                            this.selected_theme().map(|t| t.id.clone())
                        } else {
                            media
                                .selected()
                                .and_then(|m| media_style_id(m, media.selected_mode()))
                        };
                        if let Some(id) = id {
                            this.edit_theme(id, window, cx);
                        }
                    }))
                    .child(if count == 0 {
                        let show_help =
                            !all && !loading && !no_workshop_matches && !no_source_matches;
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .p_4()
                            .gap_2()
                            .child(if loading {
                                crate::tr!("media.loading")
                            } else if all && media.all_filter != TypeFilter::All {
                                crate::tr!("media.type_empty")
                            } else if no_workshop_matches {
                                crate::tr!("media.workshop_filter_empty")
                            } else if no_source_matches {
                                crate::tr!("media.source_filter_empty")
                            } else {
                                crate::tr!("media.empty")
                            })
                            .children(show_help.then(|| {
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if mode == MediaMode::WallpaperEngine {
                                        if cfg!(target_os = "macos") {
                                            crate::tr!("media.wallpaper_library_help_macos")
                                        } else {
                                            crate::tr!("media.steam_help")
                                        }
                                    } else {
                                        crate::tr!("media.empty_help")
                                    })
                            }))
                            .into_any_element()
                    } else {
                        uniform_list(
                            SharedString::from(format!(
                                "media-list:{mode:?}:{grid}:{size}:{columns}"
                            )),
                            count.div_ceil(columns),
                            move |range, _, cx| {
                                entity.update(cx, |this, cx| {
                                    range
                                        .map(|row| {
                                            if all {
                                                return this.render_all_row(
                                                    row,
                                                    columns,
                                                    grid,
                                                    grid_height,
                                                    list_height,
                                                    cx,
                                                );
                                            }
                                            div()
                                                .grid()
                                                .grid_cols(columns as u16)
                                                .w_full()
                                                .min_w_0()
                                                .gap_2()
                                                .px_3()
                                                .py_1()
                                                .h(rems(if grid {
                                                    grid_height
                                                } else {
                                                    list_height + 0.5
                                                }))
                                                .children(
                                                    this.theme_ui
                                                        .media
                                                        .entries()
                                                        .skip(row * columns)
                                                        .take(columns)
                                                        .map(|entry| {
                                                            this.render_media_item(
                                                                mode,
                                                                entry,
                                                                grid,
                                                                if grid {
                                                                    grid_height - 0.5
                                                                } else {
                                                                    list_height
                                                                },
                                                                cx,
                                                            )
                                                            .into_any_element()
                                                        }),
                                                )
                                                .into_any_element()
                                        })
                                        .collect()
                                })
                            },
                        )
                        .track_scroll(&media.scroll)
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .into_any_element()
                    })
                    .child(Scrollbar::vertical(&media.scroll).viewport_from_layout()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .id("media-actions")
                    .h_auto()
                    .max_h(relative(0.36))
                    .overflow_y_scrollbar()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child({
                        let mode = action_mode;
                        let apply_tooltip = if package {
                            crate::tr!("theme_panel.switch")
                        } else if mode == MediaMode::Images {
                            crate::tr!("media.apply_image")
                        } else if mode == MediaMode::Videos || (can_adjust && !selected_live) {
                            crate::tr!("media.apply_video")
                        } else {
                            crate::tr!("media.apply_wallpaper")
                        };
                        let transport_disabled = disabled || !self.theme_ui.synced;
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new("apply-media")
                                    .primary()
                                    .icon(IconName::ArrowLeftRight)
                                    .label(crate::tr!("media.apply"))
                                    .tooltip(apply_tooltip)
                                    .accessibility_label(apply_tooltip)
                                    .disabled(
                                        disabled
                                            || media.multi_select
                                            || (!package && media.selected().is_none()),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.activate_media_or_theme(window, cx)
                                    })),
                            )
                            .children(cfg!(any(windows, target_os = "macos")).then(|| {
                                #[cfg(any(windows, target_os = "macos"))]
                                return Button::new("preview-selected-media")
                                    .outline()
                                    .icon(IconName::Eye)
                                    .tooltip(crate::tr!("media.preview"))
                                    .accessibility_label(crate::tr!("media.preview"))
                                    .disabled(
                                        disabled
                                            || media.multi_select
                                            || if package {
                                                self.selected_theme()
                                                    .is_none_or(|t| t.preview.is_none())
                                            } else {
                                                media
                                                    .selected()
                                                    .and_then(|entry| {
                                                        super::preview_window::media_source(
                                                            entry, mode,
                                                        )
                                                    })
                                                    .is_none()
                                            },
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if package {
                                            if let Some(t) = this.selected_theme()
                                                && let Some(source) =
                                                    super::preview_window::theme_source(t)
                                            {
                                                this.open_media_preview(
                                                    &t.name.clone(),
                                                    source,
                                                    cx,
                                                );
                                            }
                                        } else if let Some(entry) = this.theme_ui.media.selected()
                                            && let Some(source) =
                                                super::preview_window::media_source(entry, mode)
                                        {
                                            this.open_media_preview(
                                                &entry.name.clone(),
                                                source,
                                                cx,
                                            );
                                        }
                                    }));
                                #[cfg(not(any(windows, target_os = "macos")))]
                                unreachable!()
                            }))
                            .children({
                                let id = if package {
                                    self.selected_theme().map(|t| t.id.clone())
                                } else {
                                    media
                                        .selected()
                                        .and_then(|entry| media_style_id(entry, mode))
                                };
                                let label = if package {
                                    crate::tr!("theme_panel.edit")
                                } else {
                                    crate::tr!("media.adjust")
                                };
                                (all || id.is_some()).then(|| {
                                    Button::new(if package {
                                        "edit-selected-theme"
                                    } else {
                                        "adjust-media"
                                    })
                                    .outline()
                                    .icon(if package {
                                        IconName::FilePen
                                    } else {
                                        IconName::SlidersHorizontal
                                    })
                                    .tooltip(label)
                                    .accessibility_label(label)
                                    .disabled(disabled || media.multi_select || id.is_none())
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            if let Some(id) = &id {
                                                this.edit_theme(id.clone(), window, cx);
                                            }
                                        },
                                    ))
                                })
                            })
                            .children(
                                (all || matches!(mode, MediaMode::Images | MediaMode::Videos))
                                    .then(|| {
                                        let delete_label = if media.multi_select {
                                            crate::tr!("view.delete"; arg0 = media.checked.len())
                                        } else {
                                            crate::tr!("view.delete_2").into()
                                        };
                                        Button::new("delete-media")
                                            .danger()
                                            .flex_shrink_0()
                                            .icon(IconName::Trash)
                                            .tooltip(delete_label.clone())
                                            .accessibility_label(delete_label)
                                            .disabled(
                                                disabled
                                                    || if media.multi_select {
                                                        media.checked.is_empty()
                                                    } else {
                                                        !package
                                                            && (mode == MediaMode::WallpaperEngine
                                                                || media.selected().is_none())
                                                    },
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.delete_selected_background(window, cx);
                                            }))
                                    }),
                            )
                            .children(
                                (all || mode != MediaMode::WallpaperEngine
                                    || can_apply
                                    || self.themes.web_active())
                                .then(|| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(div().h_4().w(px(1.)).bg(cx.theme().border))
                                        .child(self.render_effect_sliders(
                                            inline_effects,
                                            disabled
                                                || self.themes.selected.is_none()
                                                || !self.theme_ui.synced,
                                            cx,
                                        ))
                                }),
                            )
                            .child(div().flex_1())
                            .children(show_transport.then(|| {
                                self.render_wallpaper_transport(
                                    transport_disabled,
                                    video_controls || web_controls,
                                    cx,
                                )
                            }))
                            .children(
                                (show_transport && video_controls)
                                    .then(|| self.render_video_speed(transport_disabled, cx)),
                            )
                            .children(
                                (show_transport && video_controls)
                                    .then(|| self.render_video_progress(transport_disabled, cx)),
                            )
                    }),
            )
    }
}
fn media_operation(
    entry: &MediaEntry,
    mode: MediaMode,
    snapshot: &MediaSnapshot,
) -> anyhow::Result<Operation> {
    anyhow::ensure!(entry.can_apply(mode), "This wallpaper cannot be applied");
    if let Some(kind) = entry.live_kind(mode) {
        return Ok(Operation::ApplyLiveWallpaper(
            entry.path.clone(),
            snapshot.framing(&entry.path),
            kind,
        ));
    }
    let path = entry.playback_path(mode)?;
    let framing = snapshot.framing(&path);
    Ok(if mode == MediaMode::Images {
        Operation::ApplyImage(path, framing)
    } else {
        let project = (mode == MediaMode::WallpaperEngine).then(|| entry.path.clone());
        Operation::ApplyVideo(path, framing, project)
    })
}

/// The selection id whose stored full style the theme editor edits.
fn media_style_id(entry: &MediaEntry, mode: MediaMode) -> Option<String> {
    crate::media_library::theme_document::media_style_id(entry, mode)
}

#[cfg(test)]
mod tests {
    use super::media_operation;
    use crate::media_library::{
        Framing, MediaEntry, MediaMode, MediaSnapshot, ui::media_items::display_path,
    };
    use crate::targets::codex::view::Operation;
    use std::path::{Path, PathBuf};

    fn entry(path: PathBuf, kind: &str) -> MediaEntry {
        MediaEntry {
            path,
            name: "fixture".into(),
            kind: kind.into(),
            preview: None,
            dimensions: None,
            bytes: None,
            modified: 0,
            created: 0,
        }
    }

    #[test]
    fn combined_order_interleaves_libraries_and_skips_unsupported_neighbors() {
        use crate::media_library::{
            LibraryItem, library_order::LibraryOrder, theme_catalog::ThemeEntry,
        };
        let mut snapshot = MediaSnapshot::default();
        let themes = [ThemeEntry {
            id: "package".into(),
            name: "B".into(),
            version: String::new(),
            modified: 20,
            created: 0,
            preview: None,
        }];
        for (entries, name, kind, time) in [
            (&mut snapshot.images, "D", "image", 30),
            (&mut snapshot.videos, "A", "video", 10),
            (&mut snapshot.wallpapers, "C", "unsupported", 40),
        ] {
            let mut item = entry(name.into(), kind);
            item.name = name.into();
            item.modified = time;
            entries.push(item);
        }
        let items = LibraryItem::collect(
            &themes,
            &snapshot,
            LibraryOrder::NameAsc,
            super::TypeFilter::All,
        );
        assert_eq!(
            items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["A", "package", "C", "D"]
        );
        let (prev, next) = LibraryItem::neighbors(&items, Some("package"), |item| {
            item.mode == MediaMode::Themes
                || snapshot.entries(item.mode)[item.index].can_apply(item.mode)
        });
        assert_eq!(prev.unwrap().mode, MediaMode::Videos);
        assert_eq!(next.unwrap().mode, MediaMode::Images);
        snapshot
            .wallpapers
            .push(entry("workshop-clip".into(), "video"));
        let videos = LibraryItem::collect(
            &themes,
            &snapshot,
            LibraryOrder::NameAsc,
            super::TypeFilter::Video,
        );
        assert_eq!(
            videos.iter().map(|item| item.mode).collect::<Vec<_>>(),
            [MediaMode::Videos, MediaMode::WallpaperEngine]
        );
        snapshot.wallpapers.pop();
        let newest = LibraryItem::collect(
            &themes,
            &snapshot,
            LibraryOrder::ModifiedDesc,
            super::TypeFilter::All,
        );
        assert_eq!(
            newest.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["C", "D", "package", "A"]
        );
        let mut view = crate::media_library::ui::view_prefs::ThemeView::default();
        view.toggle_favorite("D");
        view.toggle_favorite("package");
        for (order, expected) in [
            (LibraryOrder::NameAsc, ["package", "D", "A", "C"]),
            (LibraryOrder::NameDesc, ["D", "package", "C", "A"]),
            (LibraryOrder::ModifiedDesc, ["D", "package", "C", "A"]),
        ] {
            view.set_order(order);
            let pinned = view.collect_items(&themes, &snapshot, super::TypeFilter::All);
            assert_eq!(
                pinned.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[test]
    fn media_switches_reuse_saved_framing_and_resolve_workshop_video() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("clip.mp4");
        std::fs::write(&path, b"fixture").unwrap();
        let path = std::fs::canonicalize(path).unwrap();
        let framing = Framing {
            zoom: 1.5,
            x: 0.3,
            ..Default::default()
        };
        let mut snapshot = MediaSnapshot::default();
        snapshot.remember_framing(&path, framing);
        let media = entry(path.clone(), "video");
        let Operation::ApplyVideo(video, actual, project) =
            media_operation(&media, MediaMode::Videos, &snapshot).unwrap()
        else {
            panic!("Expected local video");
        };
        assert_eq!(video, path);
        assert_eq!(actual, framing);
        assert!(project.is_none());
        let picture = temp.path().join("picture.png");
        snapshot.remember_framing(&picture, framing);
        let Operation::ApplyImage(image, actual) = media_operation(
            &entry(picture.clone(), "image"),
            MediaMode::Images,
            &snapshot,
        )
        .unwrap() else {
            panic!("Expected image");
        };
        assert_eq!(image, picture);
        assert_eq!(actual, framing);
        std::fs::write(
            temp.path().join("project.json"),
            r#"{"type":"video","file":"clip.mp4"}"#,
        )
        .unwrap();
        let workshop = entry(temp.path().to_owned(), "video");
        let Operation::ApplyVideo(video, actual, project) =
            media_operation(&workshop, MediaMode::WallpaperEngine, &snapshot).unwrap()
        else {
            panic!("Expected workshop video");
        };
        assert_eq!(video, path);
        assert_eq!(actual, framing);
        assert_eq!(project.as_deref(), Some(temp.path()));
        std::fs::remove_file(&path).unwrap();
        assert!(media_operation(&workshop, MediaMode::WallpaperEngine, &snapshot).is_err());
        assert!(
            media_operation(
                &entry(temp.path().to_owned(), "application"),
                MediaMode::WallpaperEngine,
                &snapshot
            )
            .is_err()
        );
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn media_switches_keep_web_and_scene_kinds_and_project_framing() {
        use crate::media_library::LiveWallpaperKind;
        let mut snapshot = MediaSnapshot::default();
        let project = std::path::absolute("fixture-project").unwrap();
        let framing = Framing {
            flip_horizontal: true,
            zoom: 1.4,
            ..Default::default()
        };
        snapshot.remember_framing(&project, framing);
        for (name, expected) in [
            ("web", LiveWallpaperKind::Web),
            ("scene", LiveWallpaperKind::Scene),
        ] {
            let media = entry(project.clone(), name);
            let Operation::ApplyLiveWallpaper(path, actual, kind) =
                media_operation(&media, MediaMode::WallpaperEngine, &snapshot).unwrap()
            else {
                panic!("Expected a live wallpaper");
            };
            assert_eq!(path, project);
            assert_eq!(actual, framing);
            assert_eq!(kind, expected);
        }
    }

    #[test]
    fn tooltip_paths_hide_windows_verbatim_prefix_without_changing_unc() {
        for (raw, expected) in [
            (r"\\?\E:\壁纸\test.png", r"E:\壁纸\test.png"),
            (
                r"\\?\UNC\server\share\movie.mp4",
                r"\\server\share\movie.mp4",
            ),
            (r"\\server\share\image.png", r"\\server\share\image.png"),
            ("/Users/test/image.png", "/Users/test/image.png"),
        ] {
            assert_eq!(display_path(Path::new(raw)), expected);
        }
    }
}
