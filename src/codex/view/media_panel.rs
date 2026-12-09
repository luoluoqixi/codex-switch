use super::*;
use crate::media_library::{MediaEntry, MediaLibrary, MediaMode, MediaSnapshot};
use gpui_kit::base::Link;
use gpui_kit::component::{
    WindowExt, dialog::DialogButtonProps, menu::PopupMenu, scroll::ScrollableElement,
};
use std::path::Path;
#[cfg(all(test, target_os = "windows"))]
pub(super) mod drop_tests;
mod selection;
mod sources;

fn display_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    path.strip_prefix(r"\\?\UNC\")
        .map(|path| format!(r"\\{path}"))
        .unwrap_or_else(|| path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum WorkshopFilter {
    #[default]
    All,
    Video,
    Scene,
    Web,
}

impl WorkshopFilter {
    const OPTIONS: [Self; 4] = [Self::All, Self::Video, Self::Scene, Self::Web];

    fn kind(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Video => Some("video"),
            Self::Scene => Some("scene"),
            Self::Web => Some("web"),
        }
    }

    fn label(self) -> &'static str {
        self.kind()
            .unwrap_or_else(|| crate::tr!("media.workshop_filter_all"))
    }
}

pub(super) struct MediaPanel {
    pub(super) mode: MediaMode,
    library: MediaLibrary,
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
    cache_busy: bool,
    hovered_workshop_preview: Option<PathBuf>,
    workshop_filter: WorkshopFilter,
    workshop_matches: Vec<usize>,
    image_sources: sources::FolderFilter,
    video_sources: sources::FolderFilter,
    multi_select: bool,
    checked: BTreeSet<String>,
}
impl MediaPanel {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            mode: MediaMode::Themes,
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
            cache_busy: false,
            hovered_workshop_preview: None,
            workshop_filter: WorkshopFilter::default(),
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
            MediaMode::WallpaperEngine if self.workshop_filter != WorkshopFilter::All => {
                Some(self.workshop_matches.as_slice())
            }
            _ => None,
        };
        (0..matches.map_or(entries.len(), <[usize]>::len))
            .map(move |index| &entries[matches.map_or(index, |matches| matches[index])])
    }
    pub(super) fn selected(&self) -> Option<&MediaEntry> {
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

    fn set_workshop_filter(&mut self, filter: WorkshopFilter) {
        self.workshop_filter = filter;
        self.update_workshop_matches();
    }

    fn update_workshop_matches(&mut self) {
        self.workshop_matches.clear();
        if let Some(kind) = self.workshop_filter.kind() {
            self.workshop_matches.extend(
                self.snapshot
                    .wallpapers
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| (entry.kind == kind).then_some(index)),
            );
        }
    }

    pub(super) fn sort(&mut self, order: crate::media_library::library_order::LibraryOrder) {
        for entries in [
            &mut self.snapshot.images,
            &mut self.snapshot.videos,
            &mut self.snapshot.wallpapers,
        ] {
            order.sort(entries, |entry| {
                (
                    &entry.name,
                    entry.path.to_str().unwrap_or_default(),
                    entry.modified,
                    entry.created,
                )
            });
        }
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
            MediaMode::WallpaperEngine => return,
        };
        self.run(operation, window, cx);
    }

    pub(super) fn render_drop_hint(&self, mode: MediaMode, cx: &App) -> Div {
        div()
            .px_3()
            .pb_2()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(match mode {
                MediaMode::Themes => crate::tr!("media.drop_themes"),
                MediaMode::Images => crate::tr!("media.drop_images"),
                MediaMode::Videos => crate::tr!("media.drop_videos"),
                MediaMode::WallpaperEngine => "",
            })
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

    pub(super) fn initialize_media_mode(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.theme_ui.media.initial_mode_pending) {
            return;
        }
        let mode = crate::codex::themes::mode_for_selection(self.themes.selected.as_deref());
        self.theme_ui.media.mode = mode;
        self.clear_workshop_preview_hover();
        if let Some(path) = self.themes.media_path() {
            self.theme_ui
                .media
                .selected
                .insert(mode as u8, path.to_string_lossy().into_owned());
        }
        self.refresh_media(cx);
    }

    fn locate_active_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected) = self.themes.selected.clone() else {
            return;
        };
        let mode = crate::codex::themes::mode_for_selection(Some(&selected));
        self.theme_ui.media.initial_mode_pending = false;
        self.theme_ui.media.mode = mode;
        self.clear_workshop_preview_hover();
        self.theme_ui.media.multi_select = false;
        self.theme_ui.media.checked.clear();
        if mode == MediaMode::Themes {
            self.select_applied_theme();
        } else if let Some(path) = self.themes.media_path() {
            let media = &mut self.theme_ui.media;
            media
                .selected
                .insert(mode as u8, path.to_string_lossy().into_owned());
            if media.selected().is_none() {
                match mode {
                    MediaMode::Images | MediaMode::Videos => media.set_source_filter(mode, None),
                    MediaMode::WallpaperEngine => media.set_workshop_filter(WorkshopFilter::All),
                    MediaMode::Themes => {}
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

    pub(super) fn render_thumbnail_cache_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("rebuild-thumbnail-cache")
            .outline()
            .small()
            .label(if self.theme_ui.media.cache_busy {
                crate::tr!("media.cache_rebuilding")
            } else {
                crate::tr!("media.cache_rebuild")
            })
            .tooltip(crate::tr!("media.cache_rebuild_help"))
            .disabled(
                self.operation_pending()
                    || self.theme_ui.media.busy
                    || self.theme_ui.media.cache_busy,
            )
            .on_click(cx.listener(|this, _, _, cx| this.rebuild_thumbnails(cx)))
    }

    fn rebuild_thumbnails(&mut self, cx: &mut Context<Self>) {
        if self.theme_ui.media.cache_busy || self.theme_ui.media.busy || self.operation_pending() {
            return;
        }
        let mode = self.theme_ui.media.mode;
        if mode == MediaMode::WallpaperEngine {
            return;
        }
        let previews: Vec<_> = if mode == MediaMode::Themes {
            self.themes
                .themes
                .iter()
                .filter_map(|e| e.preview.clone())
                .collect()
        } else {
            self.theme_ui
                .media
                .snapshot
                .entries(mode)
                .iter()
                .filter_map(|e| e.preview.clone())
                .collect()
        };
        self.theme_ui.media.cache_busy = true;
        let job = cx.background_spawn(async move {
            crate::media_library::thumbnail_cache::rebuild(mode, &previews)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.theme_ui.media.cache_busy = false;
                // Bump asset keys in place; rebuilding must not reset selection or scroll.
                if mode == MediaMode::Themes {
                    for entry in &mut this.themes.themes {
                        if let Some(p) = &mut entry.preview { p.refresh_revision(); }
                    }
                } else {
                    let entries = match mode {
                        MediaMode::Images => &mut this.theme_ui.media.snapshot.images,
                        MediaMode::Videos => &mut this.theme_ui.media.snapshot.videos,
                        _ => &mut this.theme_ui.media.snapshot.wallpapers,
                    };
                    for entry in entries { if let Some(p) = &mut entry.preview { p.refresh_revision(); } }
                }
                match result {
                    Ok((generated, failed)) => {
                        this.message = crate::tr!("media.cache_rebuilt"; library = mode.label(), generated = generated, failed = failed);
                        this.is_error = failed > 0;
                    }
                    Err(error) => this.report_shell_error(format!("{error:#}"), cx),
                }
                cx.notify();
            });
        }).detach();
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
                        media.sort(this.theme_ui.order);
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
        if let Some(entry) = self.theme_ui.media.selected()
            && let Some(ix) = self
                .theme_ui
                .media
                .entries()
                .position(|e| e.path == entry.path)
        {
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
        if media.selected().is_some() {
            self.scroll_to_selected_media();
        } else if media.entries().len() > 0 {
            media.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    pub(super) fn render_library_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let project_name =
            (crate::codex::themes::mode_for_selection(self.themes.selected.as_deref())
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
            .child(
                Button::new("locate-active-theme")
                    .ghost()
                    .icon(gpui_kit::assets::IconName::LocateFixed)
                    .accessibility_label(crate::tr!("media.locate_active"))
                    .tooltip(crate::tr!("media.locate_active"))
                    .disabled(self.themes.selected.is_none())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.locate_active_theme(window, cx)),
                    ),
            )
            .child(crate::media_library::tabs::render(
                "media-modes",
                &MediaMode::ALL,
                self.theme_ui.media.mode,
                cx.listener(|this, mode: &MediaMode, window, cx| {
                    let mode = *mode;
                    this.theme_ui.media.initial_mode_pending = false;
                    this.theme_ui.media.mode = mode;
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
            ))
    }

    pub(super) fn render_gallery_button(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        Button::new("theme-gallery")
            .outline()
            .small()
            .icon(IconName::ExternalLink)
            .label(crate::tr!("theme_panel.gallery"))
            .disabled(disabled)
            .on_click(cx.listener(|this, _, _, cx| this.open_theme_gallery(cx)))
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
        Button::new("open-wallpaper-engine")
            .outline()
            .small()
            .icon(IconName::ExternalLink)
            .label(crate::tr!("media.open_wallpaper_engine"))
            .disabled(disabled)
            .on_click(cx.listener(|this, _, window, cx| this.open_wallpaper_engine(window, cx)))
    }

    fn open_wallpaper_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn activate_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.media_activation_blocked(window, cx) {
            return;
        }
        if let Some(entry) = self.theme_ui.media.selected() {
            let mode = self.theme_ui.media.mode;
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
        let active = (crate::codex::themes::mode_for_selection(self.themes.selected.as_deref())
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
        let (previous, next) = self.wallpaper_navigation_targets();
        let previous_label = crate::tr!("media.previous_wallpaper");
        let next_label = crate::tr!("media.next_wallpaper");
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .child(
                Button::new("previous-wallpaper")
                    .ghost()
                    .small()
                    .icon(IconName::SkipBack)
                    .tooltip(previous_label)
                    .accessibility_label(previous_label)
                    .disabled(previous.is_none())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_adjacent_wallpaper(true, window, cx);
                    })),
            )
            .child(self.render_playback_toggle(disabled, cx))
            .child(
                Button::new("next-wallpaper")
                    .ghost()
                    .small()
                    .icon(IconName::SkipForward)
                    .tooltip(next_label)
                    .accessibility_label(next_label)
                    .disabled(next.is_none())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_adjacent_wallpaper(false, window, cx);
                    })),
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
        let count = media.entries().len();
        if count == 0 {
            return;
        }
        let selected = media
            .selected()
            .and_then(|entry| media.entries().position(|e| e.path == entry.path));
        let next = match selected {
            Some(index) => index.saturating_add_signed(direction).min(count - 1),
            None if direction == isize::MAX => count - 1,
            None => 0,
        };
        let id = media.entries().nth(next).expect("visible media index").id();
        media.selected.insert(media.mode as u8, id);
        self.scroll_to_selected_media();
        cx.notify();
    }

    fn render_media_item(
        &self,
        entry: &MediaEntry,
        grid: bool,
        height: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let path = entry.path.clone();
        let context_path = path.clone();
        let mode = self.theme_ui.media.mode;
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
        let active = crate::codex::themes::mode_for_selection(self.themes.selected.as_deref())
            == mode
            && self.themes.media_path() == Some(path.as_path());
        let can_apply = entry.can_apply(mode);
        let can_adjust = entry.can_adjust(mode);
        let style_id = media_style_id(entry, mode);
        let is_live = entry.live_kind(mode).is_some();
        let multi_select = self.theme_ui.media.multi_select
            && matches!(mode, MediaMode::Images | MediaMode::Videos);
        let selected = if multi_select {
            self.theme_ui.media.checked.contains(&entry.id())
        } else {
            self.theme_ui
                .media
                .selected()
                .is_some_and(|e| e.path == path)
        };
        let owner = cx.entity().downgrade();
        #[cfg(any(windows, target_os = "macos"))]
        let preview_entry = entry.clone();
        let group = SharedString::from(format!("media-preview:{}", path.display()));
        let card = Button::new(SharedString::from(format!("media:{}", path.display())))
            .ghost()
            .group(group.clone())
            .selected(selected)
            .w_full()
            .h(rems(height))
            .min_w_0()
            .p_0()
            .border_2()
            .when(active || selected, |b| b.border_4())
            .border_color(if active {
                cx.theme().success
            } else if selected {
                cx.theme().primary
            } else {
                cx.theme().border
            })
            .disabled(self.operation_pending())
            .accessibility_label(entry.name.clone())
            .tooltip(format!(
                "{} · {}{}\n{}",
                entry.name,
                entry.kind,
                video_details(entry),
                display_path(&path)
            ))
            .child(if grid {
                div()
                    .relative()
                    .size_full()
                    .min_w_0()
                    .overflow_hidden()
                    .child(crate::media_library::thumbnail_view::render_media(
                        entry.preview.as_ref(),
                        None,
                        animate_gif,
                        cx,
                    ))
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .p_2()
                            .bg(cx.theme().background.opacity(0.9))
                            .invisible()
                            .group_hover(group, |s| s.visible())
                            .child(
                                div()
                                    .truncate()
                                    .when(active, |s| s.text_color(cx.theme().success))
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(render_media_subtitle(entry, cx)),
                            ),
                    )
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .size_full()
                    .min_w_0()
                    .child(crate::media_library::thumbnail_view::render_media(
                        entry.preview.as_ref(),
                        Some(rems(height - 0.75)),
                        animate_gif,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .when(active, |s| s.text_color(cx.theme().success))
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(render_media_subtitle(entry, cx)),
                            ),
                    )
                    .child(
                        div().text_xs().child(
                            if active {
                                crate::tr!("history_window.in_use")
                            } else {
                                entry.kind.as_str()
                            }
                            .to_owned(),
                        ),
                    )
                    .into_any_element()
            })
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
                        PopupMenuItem::new(if !can_adjust || is_live {
                            crate::tr!("media.apply_wallpaper")
                        } else if mode != MediaMode::Images {
                            crate::tr!("media.apply_video")
                        } else {
                            crate::tr!("media.apply_image")
                        })
                        .icon(IconName::ArrowLeftRight)
                        .disabled(multi_select)
                        .on_click(move |_, window, cx| {
                            let _ = apply_owner.update(cx, |this, cx| {
                                this.theme_ui
                                    .media
                                    .selected
                                    .insert(mode as u8, apply_path.to_string_lossy().into_owned());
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
                                    this.theme_ui.media.selected.insert(
                                        mode as u8,
                                        style_path.to_string_lossy().into_owned(),
                                    );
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

    fn render_workshop_filter(&self, disabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let filter = self.theme_ui.media.workshop_filter;
        let view = cx.entity().downgrade();
        Button::new("workshop-type-filter")
            .outline()
            .small()
            .label(crate::tr!("media.workshop_filter"; kind = filter.label()))
            .icon(IconName::ChevronDown)
            .disabled(disabled)
            .dropdown_menu(move |mut menu, _, _| {
                for choice in WorkshopFilter::OPTIONS {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(choice.label())
                            .checked(choice == filter)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    let media = &mut this.theme_ui.media;
                                    if media.mode != MediaMode::WallpaperEngine
                                        || media.workshop_filter == choice
                                    {
                                        return;
                                    }
                                    media.set_workshop_filter(choice);
                                    media.hovered_workshop_preview = None;
                                    this.media_filter_changed(cx);
                                });
                            }),
                    );
                }
                menu
            })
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
        let count = media.entries().len();
        let no_workshop_matches = mode == MediaMode::WallpaperEngine
            && count == 0
            && !media.snapshot.wallpapers.is_empty();
        let no_source_matches = count == 0 && media.source_filter(mode).is_some();
        let entity = cx.entity();
        let can_apply = media.selected().is_some_and(|entry| entry.can_apply(mode));
        let can_adjust = media.selected().is_some_and(|entry| entry.can_adjust(mode));
        let selected_live = media
            .selected()
            .is_some_and(|entry| entry.live_kind(mode).is_some());
        let web_controls = mode == MediaMode::WallpaperEngine
            && (self.themes.web_active() || (self.themes.video.is_none() && selected_live));
        let video_controls = mode == MediaMode::Videos
            || (mode == MediaMode::WallpaperEngine
                && !self.themes.web_active()
                && (self.themes.video.is_some()
                    || media.selected().is_some_and(|entry| entry.kind == "video")));
        let error = if !media.error.is_empty() {
            media.error.clone()
        } else {
            media
                .snapshot
                .warnings(mode)
                .first()
                .cloned()
                .unwrap_or_default()
        };
        div()
            // Keep the TabBar's retained animation identity across all four modes.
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
                            .child(div().flex_1().font_semibold().child(format!(
                                "{} · {}",
                                mode.label(),
                                count
                            )))
                            .child(self.render_theme_layout(cx))
                            .children(
                                matches!(mode, MediaMode::Images | MediaMode::Videos)
                                    .then(|| self.render_media_selection(disabled, cx)),
                            )
                            .children(
                                (mode == MediaMode::WallpaperEngine)
                                    .then(|| self.render_workshop_filter(disabled, cx)),
                            )
                            .children(
                                matches!(mode, MediaMode::Images | MediaMode::Videos)
                                    .then(|| self.render_source_filter(mode, disabled, cx)),
                            )
                            .child(self.render_theme_sort(cx))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(self.render_source_button(disabled, cx))
                                    .children((mode == MediaMode::WallpaperEngine).then(|| {
                                        self.render_open_wallpaper_engine_button(disabled, cx)
                                    })),
                            )
                            .children(
                                (mode != MediaMode::WallpaperEngine)
                                    .then(|| self.render_thumbnail_cache_button(cx)),
                            ),
                    )
                    .children(
                        (mode != MediaMode::WallpaperEngine)
                            .then(|| self.render_drop_hint(mode, cx)),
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
                            && mode != MediaMode::WallpaperEngine
                            && value.is::<ExternalPaths>()
                    })
                    .drag_over::<ExternalPaths>(move |style, _, _, cx| {
                        if !disabled && mode != MediaMode::WallpaperEngine {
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
                        this.activate_media(window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &DeleteThemes, window, cx| {
                        this.confirm_delete_media(this.media_targets(), window, cx);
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
                    .child(if count == 0 {
                        let show_help = !loading && !no_workshop_matches && !no_source_matches;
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_2()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        Button::new("apply-media")
                                            .primary()
                                            .label(if mode == MediaMode::Images {
                                                crate::tr!("media.apply_image")
                                            } else if mode == MediaMode::Videos
                                                || (can_adjust && !selected_live)
                                            {
                                                crate::tr!("media.apply_video")
                                            } else {
                                                crate::tr!("media.apply_wallpaper")
                                            })
                                            .disabled(
                                                disabled
                                                    || media.multi_select
                                                    || media.selected().is_none(),
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.activate_media(window, cx)
                                            })),
                                    )
                                    .children(cfg!(any(windows, target_os = "macos")).then(|| {
                                        #[cfg(any(windows, target_os = "macos"))]
                                        return Button::new("preview-selected-media")
                                            .outline()
                                            .icon(IconName::Eye)
                                            .label(crate::tr!("media.preview"))
                                            .disabled(
                                                disabled
                                                    || media.multi_select
                                                    || media
                                                        .selected()
                                                        .and_then(|entry| {
                                                            super::preview_window::media_source(
                                                                entry, mode,
                                                            )
                                                        })
                                                        .is_none(),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(entry) = this.theme_ui.media.selected()
                                                    && let Some(source) =
                                                        super::preview_window::media_source(
                                                            entry, mode,
                                                        )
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
                                    .children(
                                        media
                                            .selected()
                                            .and_then(|entry| media_style_id(entry, mode))
                                            .map(|id| {
                                                Button::new("adjust-media")
                                                    .outline()
                                                    .icon(IconName::SlidersHorizontal)
                                                    .label(crate::tr!("media.adjust"))
                                                    .disabled(disabled || media.multi_select)
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.edit_theme(id.clone(), window, cx)
                                                        },
                                                    ))
                                            }),
                                    )
                                    .child(
                                        Button::new("media-off")
                                            .outline()
                                            .label(crate::tr!("shell.theme_off"))
                                            .disabled(disabled || self.themes.selected.is_none())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.run(Operation::SelectTheme(None), window, cx)
                                            })),
                                    )
                                    // Full styling is stored per item; stored
                                    // theme.json and theme.css edits only apply while on.
                                    .child(
                                        Checkbox::new("full-media-style")
                                            .ml_2()
                                            .flex_shrink_0()
                                            .label(crate::tr!("theme_controls.full_ui"))
                                            .tooltip(format!(
                                                "{}\n{}",
                                                crate::tr!("theme_controls.mode_help"),
                                                crate::tr!("theme_panel.media_effects_help"),
                                            ))
                                            .checked(self.theme_ui.full_ui)
                                            .disabled(
                                                disabled
                                                    || !self.theme_ui.synced
                                                    || self.themes.selected.is_none(),
                                            )
                                            .on_click(cx.listener(|this, value, _, cx| {
                                                this.theme_ui.full_ui = *value;
                                                this.theme_ui.dirty = true;
                                                this.flush_theme_effects(cx);
                                            })),
                                    ),
                            )
                            .children(matches!(mode, MediaMode::Images | MediaMode::Videos).then(
                                || {
                                    Button::new("delete-media")
                                        .danger()
                                        .small()
                                        .flex_shrink_0()
                                        .icon(IconName::Trash)
                                        .label(if media.multi_select {
                                            crate::tr!("view.delete"; arg0 = media.checked.len())
                                        } else {
                                            crate::tr!("view.delete_2").into()
                                        })
                                        .disabled(
                                            disabled
                                                || if media.multi_select {
                                                    media.checked.is_empty()
                                                } else {
                                                    media.selected().is_none()
                                                },
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.confirm_delete_media(
                                                this.media_targets(),
                                                window,
                                                cx,
                                            );
                                        }))
                                },
                            )),
                    )
                    .children(
                        matches!(mode, MediaMode::Videos | MediaMode::WallpaperEngine).then(|| {
                            let disabled = disabled || !self.theme_ui.synced;
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .min_w_0()
                                .gap_2()
                                .child(self.render_wallpaper_transport(
                                    disabled,
                                    video_controls || web_controls,
                                    cx,
                                ))
                                .children(
                                    video_controls
                                        .then(|| self.render_video_progress(disabled, cx)),
                                )
                                .children(
                                    video_controls.then(|| self.render_video_speed(disabled, cx)),
                                )
                        }),
                    )
                    .children(
                        (mode != MediaMode::WallpaperEngine
                            || can_apply
                            || self.themes.web_active())
                        .then(|| {
                            self.render_effect_sliders(
                                inline_effects,
                                disabled
                                    || (self.themes.image.is_none()
                                        && self.themes.video.is_none()
                                        && !self.themes.web_active())
                                    || !self.theme_ui.synced,
                                cx,
                            )
                        }),
                    ),
            )
    }
}
fn media_subtitle(entry: &MediaEntry) -> String {
    format!(
        "{} · {}",
        entry
            .path
            .parent()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy(),
        entry.kind
    )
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
    if let Some(kind) = entry.live_kind(mode) {
        return Some(crate::codex::themes::live_selection_id(&entry.path, kind));
    }
    (entry.can_apply(mode)).then(|| {
        if mode == MediaMode::Images {
            format!("image:{}", entry.path.display())
        } else if mode == MediaMode::WallpaperEngine {
            format!("wallpaper-engine:{}", entry.path.display())
        } else {
            format!("video:{}", entry.path.display())
        }
    })
}

fn render_media_subtitle(entry: &MediaEntry, _: &App) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(media_subtitle(entry)),
        )
        .children(
            entry
                .dimensions
                .map(|(width, height)| div().flex_shrink_0().child(format!("{width} × {height}"))),
        )
        .children(entry.bytes.map(|bytes| {
            div()
                .flex_shrink_0()
                .child(format!("{:.1} MB", bytes as f64 / (1024. * 1024.)))
        }))
}

fn video_details(entry: &MediaEntry) -> String {
    let dimensions = entry
        .dimensions
        .map(|(w, h)| format!(" · {w} × {h}"))
        .unwrap_or_default();
    let size = entry
        .bytes
        .map(|bytes| format!(" · {:.1} MB", bytes as f64 / (1024. * 1024.)))
        .unwrap_or_default();
    format!("{dimensions}{size}")
}

#[cfg(test)]
mod tests {
    use super::{display_path, media_operation};
    use crate::codex::view::Operation;
    use crate::media_library::{Framing, MediaEntry, MediaMode, MediaSnapshot};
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
