use super::{
    app::{self, APP_NAME, AntigravityStatus, AppAction},
    custom_rules_window,
    localization::{
        LocalizationConfig, UpstreamInfo, custom_translation_stats, load_custom_translations_text,
        parse_custom_translations, save_custom_translations_text, upstream_info,
    },
    session::{AntigravitySession, LocalizationState, SessionConfig, ThemeRuntimeState},
    themes::{self, AgPlaybackState, AntigravityThemeSource, AntigravityThemeState, MAX_BLUR_PX},
};
use crate::media_library::{
    MediaMode, MediaSnapshot,
    tabs::TypeFilter,
    theme_catalog::ThemeEntry,
    ui::{
        transport::VIDEO_SPEED_TENTHS,
        view_prefs::{PreferenceWriter, ThemeLayout, ThemeView, grid_columns},
    },
};
use crate::persistence::settings::AntigravityDefaultTab;
use crate::targets::codex::view::Switcher;
use gpui_kit::assets::IconName;
use gpui_kit::base::Link;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    scroll::ScrollableElement,
    slider::{SliderEvent, SliderState},
    switch::Switch,
    tab::TabBar,
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum AntigravityTab {
    Profiles,
    #[default]
    Language,
    Themes,
}

impl AntigravityTab {
    fn from_default_tab(tab: AntigravityDefaultTab) -> Self {
        match tab {
            AntigravityDefaultTab::Profiles => Self::Profiles,
            AntigravityDefaultTab::Themes => Self::Themes,
            AntigravityDefaultTab::Language => Self::Language,
        }
    }
}

pub(crate) struct AntigravityPanel {
    pub(crate) profiles: Entity<Switcher>,
    profile_focus: FocusHandle,
    profile_busy: bool,
    _profile_observer: Subscription,
    pub(super) codex: WeakEntity<Switcher>,
    focus: FocusHandle,
    pub(super) theme_focus: FocusHandle,
    tab: AntigravityTab,
    pub(super) status: Option<AntigravityStatus>,
    pub(super) checking: bool,
    busy: bool,
    pub(super) prompt_open: bool,
    pub(super) revision: u64,
    pub(super) message: String,
    pub(super) is_error: bool,
    pub(super) session: AntigravitySession,
    upstream: UpstreamInfo,
    custom_rules_path: Option<PathBuf>,
    saved_custom_text: String,
    rules_window: Option<AnyWindowHandle>,
    editor_closed: Option<Subscription>,
    pub(super) theme_state_path: Option<PathBuf>,
    pub(super) media_library_path: Option<PathBuf>,
    pub(super) theme_state: AntigravityThemeState,
    pub(super) media_mode: MediaMode,
    pub(super) all_items: Vec<crate::media_library::LibraryItem>,
    pub(super) theme_view: ThemeView,
    pub(super) preference_writer: Option<PreferenceWriter>,
    pub(super) grid_columns: usize,
    pub(super) last_viewport_width_rem: f32,
    pub(super) inline_effects: bool,
    pub(super) hovered_workshop_preview: Option<PathBuf>,
    pub(super) library_scroll: UniformListScrollHandle,
    pub(super) multi_select: bool,
    pub(super) checked_ids: HashSet<String>,
    pub(super) image_source_filter: Option<PathBuf>,
    pub(super) video_source_filter: Option<PathBuf>,
    pub(super) workshop_filter: TypeFilter,
    pub(super) all_filter: TypeFilter,
    pub(super) theme_entries: Vec<ThemeEntry>,
    pub(super) media_snapshot: MediaSnapshot,
    pub(super) library_loading: bool,
    pub(super) library_loaded: bool,
    pub(super) library_revision: u64,
    pub(super) selected_item_id: Option<String>,
    pub(super) list_size_slider: Entity<SliderState>,
    pub(super) grid_size_slider: Entity<SliderState>,
    pub(super) transparency_slider: Entity<SliderState>,
    pub(super) wallpaper_reveal_slider: Entity<SliderState>,
    pub(super) blur_slider: Entity<SliderState>,
    pub(super) composer_slider: Entity<SliderState>,
    pub(super) composer_occluded_slider: Entity<SliderState>,
    pub(super) video_volume_slider: Entity<SliderState>,
    pub(super) video_volume_focus: FocusHandle,
    pub(super) top_video_volume_focus: FocusHandle,
    pub(super) video_volume_adjusting: bool,
    pub(super) video_volume_debounce: Option<Task<()>>,
    pub(super) effects_debounce: Option<Task<()>>,
    pub(super) video_progress_slider: Entity<SliderState>,
    pub(super) video_progress_adjusting: bool,
    pub(super) video_seeking: bool,
    pub(super) playback_state: Option<AgPlaybackState>,
    pub(super) playback_epoch: u64,
    pub(super) video_speed_slider: Entity<SliderState>,
    pub(super) video_speed_focus: FocusHandle,
    pub(super) video_speed_adjusting: bool,
    pub(super) sliders_need_sync: bool,
    last_library_dirs: (String, String, String, String),
    last_media_sources: BTreeMap<String, Vec<PathBuf>>,
    last_catalog_version: u64,
    _slider_subscriptions: Vec<Subscription>,
    _session_task: Task<()>,
    pub(super) _playback_monitor: Option<Task<()>>,
}

impl AntigravityPanel {
    pub(crate) fn new(
        owner: &Entity<Switcher>,
        default_tab: AntigravityDefaultTab,
        cx: &mut Context<Self>,
    ) -> Self {
        let codex = owner.downgrade();
        let custom_rules_path = Self::resolve_data_path(
            &codex,
            "antigravity-custom-translations.txt",
            crate::persistence::paths::antigravity_custom_translations_path,
            cx,
        );
        let theme_state_path = Self::resolve_data_path(
            &codex,
            "antigravity-theme-state.json",
            crate::persistence::paths::antigravity_theme_state_path,
            cx,
        );
        let theme_view_path = Self::resolve_data_path(
            &codex,
            "antigravity-theme-view.json",
            || {
                Ok(crate::persistence::paths::application_directory()?
                    .join("antigravity-theme-view.json"))
            },
            cx,
        );
        let media_library_path = Self::resolve_data_path(
            &codex,
            "media-library.json",
            || Ok(crate::persistence::paths::application_directory()?.join("media-library.json")),
            cx,
        );
        let (theme_view, preference_writer) = match theme_view_path {
            Some(path) => {
                let (view, writer) = PreferenceWriter::new(path, cx);
                (view, Some(writer))
            }
            None => (ThemeView::default(), None),
        };

        let saved_custom_text = custom_rules_path
            .as_deref()
            .and_then(|path| load_custom_translations_text(path).ok())
            .unwrap_or_default();
        let mut theme_state = theme_state_path
            .as_deref()
            .and_then(|path| themes::load_state(path).ok())
            .unwrap_or_default();
        if let Some(codex_entity) = codex.upgrade() {
            let codex_ref = codex_entity.read(cx);
            if codex_ref.themes_loaded() {
                let snap = codex_ref.theme_snapshot();
                theme_state.effects.global_muted = snap.global_muted;
                theme_state.effects.global_volume = snap.global_volume;
            }
        }
        let initial_config = Self::build_session_config(
            &codex,
            &saved_custom_text,
            &theme_state,
            media_library_path.clone(),
            cx,
        );

        let session = if cfg!(test) {
            let _ = initial_config;
            #[cfg(test)]
            {
                AntigravitySession::inert()
            }
            #[cfg(not(test))]
            {
                unreachable!()
            }
        } else {
            AntigravitySession::new(initial_config)
        };

        let updates = session.updates();
        let session_task = cx.spawn(async move |this, cx| {
            while updates.recv().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });

        let make_slider = |max: f32, value: f32, cx: &mut Context<Self>| {
            cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(max)
                    .step(1.)
                    .default_value(value)
            })
        };
        let list_size_slider = make_slider(100., f32::from(theme_view.size(ThemeLayout::List)), cx);
        let grid_size_slider = make_slider(100., f32::from(theme_view.size(ThemeLayout::Grid)), cx);
        let transparency_slider =
            make_slider(100., f32::from(theme_state.effects.transparency), cx);
        let wallpaper_reveal_slider =
            make_slider(100., f32::from(theme_state.effects.wallpaper_reveal), cx);
        let blur_slider = make_slider(
            f32::from(MAX_BLUR_PX),
            f32::from(theme_state.effects.wallpaper_blur),
            cx,
        );
        let composer_slider = make_slider(
            100.,
            f32::from(theme_state.effects.composer_transparency),
            cx,
        );
        let composer_occluded_slider = make_slider(
            100.,
            f32::from(theme_state.effects.composer_occluded_transparency),
            cx,
        );
        let video_volume_slider =
            make_slider(100., f32::from(theme_state.effects.video_volume), cx);
        let video_progress_slider = cx.new(|_| SliderState::new().min(0.).max(100.).step(0.01));
        let video_speed_slider = cx.new(|_| {
            SliderState::new()
                .min(f32::from(*VIDEO_SPEED_TENTHS.start()) / 10.)
                .max(f32::from(*VIDEO_SPEED_TENTHS.end()) / 10.)
                .step(0.1)
                .default_value(f32::from(theme_state.effects.video_speed_tenths) / 10.)
        });
        let mut slider_subscriptions: Vec<Subscription> = [
            &transparency_slider,
            &wallpaper_reveal_slider,
            &blur_slider,
            &composer_slider,
            &composer_occluded_slider,
        ]
        .into_iter()
        .map(|slider| {
            cx.subscribe(slider, |this, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(_) => {
                    this.effects_debounce = None;
                    cx.notify();
                }
                SliderEvent::Release(_) => this.flush_theme_effects(cx),
            })
        })
        .collect();
        slider_subscriptions.push(cx.subscribe(
            &video_volume_slider,
            |this, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(_) => {
                    this.video_volume_debounce = None;
                    this.video_volume_adjusting = true;
                    cx.notify();
                }
                SliderEvent::Release(_) => {
                    this.video_volume_adjusting = false;
                    this.flush_theme_effects(cx);
                }
            },
        ));
        slider_subscriptions.push(cx.subscribe(
            &video_progress_slider,
            |this, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(_) => {
                    this.video_progress_adjusting = true;
                    this.playback_epoch = this.playback_epoch.wrapping_add(1);
                    cx.notify();
                }
                SliderEvent::Release(_) => {
                    this.video_progress_adjusting = false;
                    this.seek_active_video(cx);
                }
            },
        ));
        slider_subscriptions.push(cx.subscribe(
            &video_speed_slider,
            |this, _, event: &SliderEvent, cx| {
                let value = match event {
                    SliderEvent::Change(_) if this.video_speed_adjusting => {
                        cx.notify();
                        return;
                    }
                    SliderEvent::Change(value) => value,
                    SliderEvent::Release(value) => {
                        this.video_speed_adjusting = false;
                        value
                    }
                };
                this.set_video_speed((value.start() * 10.).round() as u8, cx);
            },
        ));
        slider_subscriptions.push(cx.subscribe(
            &list_size_slider,
            |this, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(val) => {
                    if this.theme_view.set_size(ThemeLayout::List, val.start()) {
                        this.library_scroll = UniformListScrollHandle::new();
                        this.scroll_to_selected_item();
                        cx.notify();
                    }
                }
                SliderEvent::Release(_) => this.save_view_prefs(cx),
            },
        ));
        slider_subscriptions.push(cx.subscribe(
            &grid_size_slider,
            |this, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(val) => {
                    if this.theme_view.set_size(ThemeLayout::Grid, val.start()) {
                        if this.last_viewport_width_rem > 0. {
                            this.grid_columns = grid_columns(
                                this.last_viewport_width_rem,
                                this.theme_view.grid_width(),
                            );
                        }
                        this.library_scroll = UniformListScrollHandle::new();
                        this.scroll_to_selected_item();
                        cx.notify();
                    }
                }
                SliderEvent::Release(_) => this.save_view_prefs(cx),
            },
        ));

        let (last_library_dirs, last_media_sources, last_catalog_version) = codex
            .upgrade()
            .map(|c| {
                let c_ref = c.read(cx);
                let s = c_ref.current_settings();
                (
                    (
                        s.theme_directory,
                        s.theme_image_directory,
                        s.theme_video_directory,
                        s.wallpaper_engine_directory,
                    ),
                    c_ref.media_sources_map(),
                    c_ref.theme_catalog_version(),
                )
            })
            .unwrap_or_default();
        let tab = AntigravityTab::from_default_tab(default_tab);
        let selected_item_id = theme_state.selected.as_ref().map(|s| s.id());
        let media_mode = if theme_view.applied_from_all || theme_state.selected.is_none() {
            MediaMode::All
        } else {
            match theme_state.selected.as_ref() {
                Some(AntigravityThemeSource::Image { .. }) => MediaMode::Images,
                Some(AntigravityThemeSource::Video { .. }) => MediaMode::Videos,
                Some(
                    AntigravityThemeSource::WallpaperEngineVideo { .. }
                    | AntigravityThemeSource::WallpaperEngineLive { .. },
                ) => MediaMode::WallpaperEngine,
                Some(AntigravityThemeSource::ThemePackage { .. }) | None => MediaMode::Themes,
            }
        };
        let media_mode = theme_view.tabs.resolve(media_mode);

        let profiles = owner.update(cx, |owner, cx| owner.antigravity_profiles(cx));
        let profile_focus = profiles.read(cx).main_focus();
        let profile_busy = profiles.read(cx).profile_operation_pending();
        let observer = cx.observe(&profiles, |this, profiles, cx| {
            this.profile_busy = profiles.read(cx).profile_operation_pending();
            cx.notify();
        });
        let mut panel = Self {
            profiles,
            profile_focus,
            profile_busy,
            _profile_observer: observer,
            codex,
            focus: cx.focus_handle().tab_stop(true),
            theme_focus: cx.focus_handle().tab_stop(true),
            tab,
            status: None,
            checking: false,
            busy: false,
            prompt_open: false,
            revision: 0,
            message: String::new(),
            is_error: false,
            session,
            upstream: upstream_info(),
            custom_rules_path,
            saved_custom_text,
            rules_window: None,
            editor_closed: None,
            theme_state_path,
            media_library_path,
            theme_state,
            media_mode,
            all_items: Vec::new(),
            theme_view,
            preference_writer,
            grid_columns: 4,
            last_viewport_width_rem: 0.0,
            inline_effects: true,
            hovered_workshop_preview: None,
            library_scroll: UniformListScrollHandle::new(),
            multi_select: false,
            checked_ids: HashSet::new(),
            image_source_filter: None,
            video_source_filter: None,
            workshop_filter: TypeFilter::All,
            all_filter: TypeFilter::All,
            theme_entries: Vec::new(),
            media_snapshot: MediaSnapshot::default(),
            library_loading: false,
            library_loaded: false,
            library_revision: 0,
            selected_item_id,
            list_size_slider,
            grid_size_slider,
            transparency_slider,
            wallpaper_reveal_slider,
            blur_slider,
            composer_slider,
            composer_occluded_slider,
            video_volume_slider,
            video_volume_focus: cx.focus_handle().tab_stop(true),
            top_video_volume_focus: cx.focus_handle().tab_stop(true),
            video_volume_adjusting: false,
            video_volume_debounce: None,
            effects_debounce: None,
            video_progress_slider,
            video_progress_adjusting: false,
            video_seeking: false,
            playback_state: None,
            playback_epoch: 0,
            video_speed_slider,
            video_speed_focus: cx.focus_handle().tab_stop(true),
            video_speed_adjusting: false,
            sliders_need_sync: false,
            last_library_dirs,
            last_media_sources,
            last_catalog_version,
            _slider_subscriptions: slider_subscriptions,
            _session_task: session_task,
            _playback_monitor: None,
        };
        if !cfg!(test) {
            panel.start_playback_monitor(cx);
        }
        if panel.tab == AntigravityTab::Themes {
            panel.refresh_libraries(cx);
        }
        panel
    }

    fn resolve_data_path(
        codex: &WeakEntity<Switcher>,
        test_filename: &str,
        prod_path: impl FnOnce() -> anyhow::Result<PathBuf>,
        cx: &App,
    ) -> Option<PathBuf> {
        if cfg!(test) {
            #[cfg(test)]
            {
                let _ = prod_path;
                codex
                    .upgrade()
                    .map(|c| c.read(cx).store_root().join(test_filename))
            }
            #[cfg(not(test))]
            {
                let _ = (codex, test_filename, prod_path, cx);
                unreachable!()
            }
        } else {
            let _ = (codex, test_filename, cx);
            prod_path().ok()
        }
    }

    fn build_session_config(
        codex: &WeakEntity<Switcher>,
        custom_text: &str,
        theme_state: &AntigravityThemeState,
        media_library_path: Option<PathBuf>,
        cx: &App,
    ) -> SessionConfig {
        let Some(codex) = codex.upgrade() else {
            return SessionConfig {
                theme: theme_state.clone(),
                media_library_path,
                ..SessionConfig::default()
            };
        };
        let codex_ref = codex.read(cx);
        let settings = codex_ref.current_settings();
        SessionConfig {
            localization_enabled: codex_ref.is_loaded()
                && settings.antigravity_localization_enabled,
            localization: LocalizationConfig {
                keep_english_labels: settings.antigravity_keep_english_labels,
                custom_rules: parse_custom_translations(custom_text),
            },
            theme: theme_state.clone(),
            media_library_path,
            custom_app_path: settings.antigravity_app_path,
            theme_options: themes::ThemeOptions {
                background_playback: settings.background_playback,
                settings_theme: settings.antigravity_settings_theme,
            },
            wallpaper_performance: settings.wallpaper_performance,
        }
    }

    pub(super) fn push_session_config(&self, cx: &App) {
        let config = Self::build_session_config(
            &self.codex,
            &self.saved_custom_text,
            &self.theme_state,
            self.media_library_path.clone(),
            cx,
        );
        self.session.configure(config);
    }

    pub(crate) fn focus_handle(&self) -> FocusHandle {
        match self.tab {
            AntigravityTab::Profiles => self.profile_focus.clone(),
            AntigravityTab::Language => self.focus.clone(),
            AntigravityTab::Themes => self.theme_focus.clone(),
        }
    }

    pub(crate) fn operation_pending(&self) -> bool {
        self.busy || self.prompt_open || self.profile_busy
    }

    pub(super) fn is_themes_tab(&self) -> bool {
        self.tab == AntigravityTab::Themes
    }

    pub(crate) fn rules_window(&self) -> Option<AnyWindowHandle> {
        self.rules_window
    }

    pub(crate) fn set_rules_window(&mut self, handle: Option<AnyWindowHandle>) {
        self.rules_window = handle;
    }

    pub(crate) fn clear_rules_window(&mut self, handle: AnyWindowHandle) {
        if self.rules_window == Some(handle) {
            self.rules_window = None;
        }
    }

    pub(super) fn has_editor_open(&self) -> bool {
        self.editor_closed.is_some()
    }

    pub(super) fn set_editor_closed(&mut self, subscription: Subscription) {
        self.editor_closed = Some(subscription);
    }

    pub(super) fn clear_editor_closed(&mut self) {
        self.editor_closed = None;
    }

    pub(crate) fn apply_saved_custom_rules(&mut self, text: String, cx: &mut Context<Self>) {
        self.saved_custom_text = text;
        let count = parse_custom_translations(&self.saved_custom_text).len();
        self.message = crate::tr!("antigravity.custom_rules_saved"; total = count);
        self.is_error = false;
        self.sync_settings_from_codex(cx);
    }

    pub(crate) fn media_library_path_cloned(&self) -> Option<PathBuf> {
        self.media_library_path.clone()
    }

    pub(crate) fn thumbnail_cache_cleared(&mut self, cx: &mut Context<Self>) {
        for entry in &mut self.theme_entries {
            if let Some(preview) = &mut entry.preview {
                preview.refresh_revision();
            }
        }
        for entry in self
            .media_snapshot
            .images
            .iter_mut()
            .chain(&mut self.media_snapshot.videos)
            .chain(&mut self.media_snapshot.wallpapers)
        {
            if let Some(preview) = &mut entry.preview {
                preview.refresh_revision();
            }
        }
        cx.notify();
    }

    pub(crate) fn report_shell_notice(&mut self, message: String, cx: &mut Context<Self>) {
        self.message = message;
        self.is_error = false;
        cx.notify();
    }

    pub(crate) fn report_shell_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.message = message;
        self.is_error = true;
        cx.notify();
    }

    pub(crate) fn sync_settings_from_codex(&mut self, cx: &mut Context<Self>) {
        let mut sources_changed = false;
        let mut catalog_changed = false;
        if let Some(codex) = self.codex.upgrade() {
            let codex_ref = codex.read(cx);
            if codex_ref.themes_loaded() {
                let snap = codex_ref.theme_snapshot();
                let mut global_audio_changed = false;
                if self.theme_state.effects.global_muted != snap.global_muted {
                    self.theme_state.effects.global_muted = snap.global_muted;
                    global_audio_changed = true;
                }
                if self.theme_state.effects.global_volume != snap.global_volume {
                    self.theme_state.effects.global_volume = snap.global_volume;
                    global_audio_changed = true;
                }
                if global_audio_changed && let Some(path) = self.theme_state_path.as_deref() {
                    let _ = themes::save_state(path, &self.theme_state);
                }
            }
            let next_sources = codex_ref.media_sources_map();
            if next_sources != self.last_media_sources {
                self.last_media_sources = next_sources;
                sources_changed = true;
            }
            let next_catalog_version = codex_ref.theme_catalog_version();
            if next_catalog_version != self.last_catalog_version {
                self.last_catalog_version = next_catalog_version;
                catalog_changed = true;
            }
        }
        let dirs = self.library_directories(cx);
        if dirs != self.last_library_dirs || sources_changed || catalog_changed {
            self.last_library_dirs = dirs;
            if self.library_loaded || self.tab == AntigravityTab::Themes {
                self.refresh_libraries(cx);
            }
        }
        self.push_session_config(cx);
        if catalog_changed {
            self.session.probe_now();
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn set_operation_pending_for_test(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    fn custom_app_path(&self, cx: &App) -> String {
        self.codex
            .upgrade()
            .map(|codex| codex.read(cx).current_settings().antigravity_app_path)
            .unwrap_or_default()
    }

    fn use_proxy(&self, cx: &App) -> bool {
        self.codex
            .upgrade()
            .is_some_and(|codex| codex.read(cx).current_settings().antigravity_use_proxy)
    }

    fn localization_enabled(&self, cx: &App) -> bool {
        self.codex.upgrade().is_some_and(|codex| {
            codex
                .read(cx)
                .current_settings()
                .antigravity_localization_enabled
        })
    }

    fn keep_english_labels(&self, cx: &App) -> bool {
        self.codex.upgrade().is_some_and(|codex| {
            codex
                .read(cx)
                .current_settings()
                .antigravity_keep_english_labels
        })
    }

    fn settings_ready(&self, cx: &App) -> bool {
        self.codex
            .upgrade()
            .is_some_and(|codex| codex.read(cx).is_loaded())
    }

    fn reload_custom_rules_from_disk(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.custom_rules_path.as_deref() else {
            return;
        };
        let Ok(disk_text) = load_custom_translations_text(path) else {
            return;
        };
        if disk_text == self.saved_custom_text {
            return;
        }
        self.saved_custom_text = disk_text;
        self.sync_settings_from_codex(cx);
    }

    fn set_localization_options(
        &mut self,
        enabled: bool,
        keep_english_labels: bool,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() || !self.settings_ready(cx) {
            return;
        }
        let Some(codex) = self.codex.upgrade() else {
            return;
        };
        let result = codex.update(cx, |codex, cx| {
            codex.save_antigravity_localization(enabled, keep_english_labels, cx)
        });
        match result {
            Ok(()) => {
                self.message.clear();
                self.is_error = false;
                self.sync_settings_from_codex(cx);
            }
            Err(error) => {
                self.message = format!("{error:#}");
                self.is_error = true;
            }
        }
        cx.notify();
    }

    fn restore_originals_now(&mut self, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        self.message.clear();
        self.is_error = false;
        self.session.restore_now();
        cx.notify();
    }

    fn ensure_custom_rules_file_exists(&mut self, path: &std::path::Path) -> bool {
        if path.exists() {
            return true;
        }
        let template = format!("{}\n", crate::tr!("antigravity.custom_rules_placeholder"));
        match save_custom_translations_text(path, &template) {
            Ok(()) => {
                self.saved_custom_text = template;
                true
            }
            Err(error) => {
                self.message = format!("{error:#}");
                self.is_error = true;
                false
            }
        }
    }

    fn open_custom_rules_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        let Some(path) = self.custom_rules_path.clone() else {
            return;
        };
        let initial = match load_custom_translations_text(&path) {
            Ok(text) => {
                if text != self.saved_custom_text {
                    self.saved_custom_text = text.clone();
                }
                if text.is_empty() {
                    format!("{}\n", crate::tr!("antigravity.custom_rules_placeholder"))
                } else {
                    text
                }
            }
            Err(error) => {
                self.message = format!("{error:#}");
                self.is_error = true;
                cx.notify();
                return;
            }
        };
        custom_rules_window::open(cx.entity(), window.window_handle(), path, initial, cx);
    }

    fn reveal_custom_rules_directory(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.custom_rules_path.clone() else {
            return;
        };
        if !self.ensure_custom_rules_file_exists(&path) {
            cx.notify();
            return;
        }
        cx.defer(move |cx| cx.reveal_path(&path));
    }

    pub(crate) fn refresh_current_tab(&mut self, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        self.refresh_status(cx);
        if self.tab == AntigravityTab::Profiles {
            self.profiles.update(cx, Switcher::refresh_profiles);
        }
        if self.tab == AntigravityTab::Themes {
            self.refresh_libraries(cx);
        }
    }

    pub(crate) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        self.reload_custom_rules_from_disk(cx);
        self.session.probe_now();
        if cfg!(test) || self.busy || self.checking {
            return;
        }
        self.checking = true;
        let revision = self.revision;
        let custom_path = self.custom_app_path(cx);
        let job = cx.background_spawn(async move { app::inspect(&custom_path) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                if revision != this.revision || this.busy {
                    return;
                }
                match result {
                    Ok(status) => {
                        this.status = Some(status);
                        if this.is_error && this.message.is_empty() {
                            this.is_error = false;
                        }
                    }
                    Err(error) => {
                        this.status = None;
                        this.message = format!("{error:#}");
                        this.is_error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn tray_state(&self, cx: &App) -> (bool, bool, bool) {
        let localization_enabled = self.localization_enabled(cx);
        let detected_external = matches!(
            self.session.snapshot().theme_state,
            ThemeRuntimeState::DetectedExternal { .. }
        );
        (
            localization_enabled,
            detected_external,
            self.settings_ready(cx),
        )
    }

    pub(crate) fn toggle_localization_from_tray(&mut self, cx: &mut Context<Self>) {
        if self.operation_pending() || !self.settings_ready(cx) {
            return;
        }
        let next_enabled = !self.localization_enabled(cx);
        let keep_english = self.keep_english_labels(cx);
        self.set_localization_options(next_enabled, keep_english, cx);
    }

    pub(crate) fn restart_from_tray(
        &mut self,
        origin: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        self.request_action_at(AppAction::Restart, origin, cx);
    }

    pub(crate) fn close_from_tray(
        &mut self,
        origin: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() {
            return;
        }
        self.busy = true;
        let custom_path = self.custom_app_path(cx);
        let job = cx.background_spawn(async move { app::inspect(&custom_path) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(status) => {
                        let running = status.is_running();
                        this.status = Some(status);
                        if running {
                            this.request_action_at(AppAction::Close, origin, cx);
                        }
                    }
                    Err(error) => {
                        this.message = format!("{error:#}");
                        this.is_error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn request_action(&mut self, action: AppAction, window: &mut Window, cx: &mut Context<Self>) {
        self.request_action_at(action, Some(window.window_handle()), cx);
    }

    fn request_action_at(
        &mut self,
        action: AppAction,
        origin: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() {
            return;
        }
        match action {
            AppAction::Open => self.run_action(action, cx),
            AppAction::Close | AppAction::Restart => {
                let (title, detail) = match action {
                    AppAction::Close => (
                        crate::tr!("antigravity.close_confirm_title").to_owned(),
                        crate::tr!("antigravity.close_confirm_detail").to_owned(),
                    ),
                    AppAction::Restart => (
                        crate::tr!("antigravity.restart_confirm_title").to_owned(),
                        crate::tr!("antigravity.restart_confirm_detail").to_owned(),
                    ),
                    AppAction::Open => unreachable!(),
                };
                self.prompt_open = true;
                let view = cx.entity();
                let label = action.label().to_owned();
                cx.notify();
                cx.defer(move |cx| {
                    let prompt =
                        crate::platform::native_prompt::confirm(title, detail, label, origin, cx);
                    cx.spawn(async move |cx| {
                        let answer = prompt.await;
                        let confirmed = matches!(answer, Ok(true));
                        cx.update(|cx| {
                            view.update(cx, |this, cx| {
                                this.prompt_open = false;
                                if let Err(error) = &answer {
                                    this.message = crate::tr!(
                                        "dialogs.the_operation_was_not_performed";
                                        error = format!("{:#}", error)
                                    );
                                    this.is_error = true;
                                }
                                cx.notify();
                            });
                            if confirmed {
                                view.update(cx, |this, cx| this.run_action(action, cx));
                            }
                        });
                    })
                    .detach();
                });
            }
        }
    }

    fn run_action(&mut self, action: AppAction, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.revision += 1;
        self.message.clear();
        self.is_error = false;
        let custom_path = self.custom_app_path(cx);
        let use_proxy = self.use_proxy(cx);
        let job = cx.background_spawn(async move { app::perform(action, &custom_path, use_proxy) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(outcome) => {
                        this.status = Some(outcome.status);
                        this.message = match outcome.proxy_summary {
                            Some(proxy) => crate::tr!(
                                "antigravity.completed_with_proxy";
                                action = action.label(),
                                proxy = proxy
                            ),
                            None => crate::tr!(
                                "desktop.completed";
                                arg0 = action.label(),
                                arg1 = APP_NAME
                            ),
                        };
                        this.is_error = false;
                        this.session.probe_now();
                    }
                    Err(error) => {
                        this.message = format!("{error:#}");
                        this.is_error = true;
                        this.refresh_status(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_installation(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let custom_path = self.custom_app_path(cx);
        let job = cx.background_spawn(async move { app::installation_path(&custom_path) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(path) => cx.reveal_path(&path),
                    Err(error) => {
                        this.message = format!("{error:#}");
                        this.is_error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_status(&self, cx: &App) -> impl IntoElement {
        let (dot_color, label) = match &self.status {
            None if self.checking => (
                cx.theme().muted_foreground,
                crate::tr!("antigravity.status_checking").into(),
            ),
            None => (
                cx.theme().muted_foreground,
                crate::tr!("antigravity.status_stopped").into(),
            ),
            Some(status) if status.problem().is_some() => (
                cx.theme().warning,
                status.problem().unwrap_or_default().to_owned(),
            ),
            Some(status) if !status.is_installed() => (
                cx.theme().muted_foreground,
                crate::tr!("antigravity.status_not_installed").into(),
            ),
            Some(status) if status.is_running() => {
                if let Some(port) = status.debug_port() {
                    (
                        cx.theme().success,
                        crate::tr!("antigravity.status_running_debug"; port = port),
                    )
                } else {
                    (
                        cx.theme().warning,
                        crate::tr!("antigravity.status_running_no_debug").into(),
                    )
                }
            }
            Some(_) => (
                cx.theme().muted_foreground,
                crate::tr!("antigravity.status_stopped").into(),
            ),
        };
        div()
            .id("antigravity-status")
            .test_support()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(div().size_2().rounded_full().flex_shrink_0().bg(dot_color))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(div().text_sm().font_semibold().truncate().child(APP_NAME))
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    ),
            )
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.as_ref();
        let running = status.is_some_and(AntigravityStatus::is_running);
        let installed = status.is_some_and(AntigravityStatus::is_installed);
        let problem = status.and_then(AntigravityStatus::problem);
        let unavailable = self.busy || status.is_none() || problem.is_some();
        let actions: &[AppAction] = if running {
            &[AppAction::Close, AppAction::Restart]
        } else {
            &[AppAction::Open]
        };

        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap_1()
            .children(actions.iter().copied().map(|action| {
                let disabled = unavailable || (!matches!(action, AppAction::Close) && !installed);
                Button::new(SharedString::from(format!(
                    "antigravity:{}",
                    action.label()
                )))
                .ghost()
                .outline()
                .flex_shrink_0()
                .when(matches!(action, AppAction::Open), |button| {
                    button.icon(IconName::Play)
                })
                .when(matches!(action, AppAction::Close), |button| {
                    button.icon(IconName::Power)
                })
                .when(matches!(action, AppAction::Restart), |button| {
                    button.icon(IconName::RotateCw)
                })
                .disabled(disabled)
                .accessibility_label(format!("{} {}", action.label(), APP_NAME))
                .tooltip(problem.map(str::to_owned).unwrap_or_else(|| {
                    if !installed {
                        crate::tr!("antigravity.not_installed_hint").into()
                    } else {
                        match action {
                            AppAction::Open => {
                                crate::tr!("desktop_controls.open_the_desktop_app"; arg0 = APP_NAME)
                            }
                            AppAction::Close => {
                                crate::tr!("desktop_controls.close_app"; arg0 = APP_NAME)
                            }
                            AppAction::Restart => {
                                crate::tr!("desktop_controls.restart_app_debug"; arg0 = APP_NAME)
                            }
                        }
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.request_action(action, window, cx);
                }))
            }))
            .child(
                Button::new("open-antigravity-installation")
                    .ghost()
                    .icon(IconName::FolderOpen)
                    .accessibility_label(crate::tr!("antigravity.open_installation"))
                    .tooltip(crate::tr!("antigravity.open_installation"))
                    .disabled(
                        self.busy || !status.is_some_and(AntigravityStatus::has_installation_path),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.open_installation(cx))),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.operation_pending() || !self.settings_ready(cx);
        let tab = |default_tab: AntigravityDefaultTab, id, label| {
            let panel = cx.entity().downgrade();
            crate::app::workspace::default_tab_item(
                id,
                label,
                self.codex.clone(),
                disabled,
                self.prompt_open,
                move |settings| settings.antigravity_default_tab == default_tab,
                move |codex, cx| codex.save_antigravity_default_tab(default_tab, cx),
                move |result, cx| {
                    let _ = panel.update(cx, |this, cx| match result {
                        Ok(()) => {
                            this.message = crate::tr!("store.settings_saved").into();
                            this.is_error = false;
                            cx.notify();
                        }
                        Err(error) => this.report_shell_error(format!("{error:#}"), cx),
                    });
                },
            )
        };
        TabBar::new("antigravity-panels")
            .pill()
            .large()
            .flex_shrink_0()
            .selected_index(match self.tab {
                AntigravityTab::Profiles => 0,
                AntigravityTab::Language => 1,
                AntigravityTab::Themes => 2,
            })
            .child(tab(
                AntigravityDefaultTab::Profiles,
                "antigravity-profiles-startup-menu",
                crate::tr!("view.profiles_tab"),
            ))
            .child(tab(
                AntigravityDefaultTab::Language,
                "antigravity-language-startup-menu",
                crate::tr!("antigravity.tab_language"),
            ))
            .child(tab(
                AntigravityDefaultTab::Themes,
                "antigravity-themes-startup-menu",
                crate::tr!("antigravity.tab_themes"),
            ))
            .on_click(cx.listener(|this, index, window, cx| {
                if this.prompt_open {
                    return;
                }
                let next = match index {
                    0 => AntigravityTab::Profiles,
                    1 => AntigravityTab::Language,
                    2 => AntigravityTab::Themes,
                    _ => return,
                };
                if this.tab != next {
                    this.tab = next;
                    if next == AntigravityTab::Profiles {
                        window.focus(&this.profile_focus, cx);
                        this.profiles.update(cx, Switcher::refresh_profiles);
                        cx.notify();
                    } else if next == AntigravityTab::Themes {
                        window.focus(&this.theme_focus, cx);
                        if !this.library_loaded && !this.library_loading {
                            this.refresh_libraries(cx);
                        } else {
                            this.scroll_to_selected_item();
                            let owner = cx.entity().downgrade();
                            cx.defer(move |cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    this.scroll_to_selected_item();
                                    cx.notify();
                                });
                            });
                            cx.notify();
                        }
                    } else {
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }
                }
            }))
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_0p5()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_3()
                            .child(self.render_status(cx))
                            .child(self.render_controls(cx)),
                    )
                    .child(self.render_tabs(cx))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(self.render_top_volume_control(cx))
                            .child(
                                Button::new("refresh-antigravity")
                                    .ghost()
                                    .icon(IconName::RefreshCw)
                                    .accessibility_label(crate::tr!(
                                        "desktop_controls.refresh_current_panel"
                                    ))
                                    .tooltip(if cfg!(target_os = "macos") {
                                        crate::tr!("desktop_controls.refresh_current_panel_r_f5")
                                    } else {
                                        crate::tr!(
                                            "desktop_controls.refresh_current_panel_ctrl_r_f5"
                                        )
                                    })
                                    .disabled(
                                        self.operation_pending()
                                            || self.checking
                                            || (self.tab == AntigravityTab::Themes
                                                && self.library_loading),
                                    )
                                    .loading(
                                        self.checking
                                            || (self.tab == AntigravityTab::Themes
                                                && self.library_loading),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_current_tab(cx);
                                    })),
                            ),
                    ),
            )
    }

    fn render_language_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.localization_enabled(cx);
        let keep_english = self.keep_english_labels(cx);
        let disabled = self.operation_pending() || !self.settings_ready(cx);
        let snap = self.session.snapshot();

        let (state_dot, state_text, show_restore_btn) = match &snap.state {
            LocalizationState::Off => (
                cx.theme().muted_foreground,
                crate::tr!("antigravity.localization_status_off").to_owned(),
                false,
            ),
            LocalizationState::DetectedExternal { port, windows } => (
                cx.theme().warning,
                crate::tr!(
                    "antigravity.localization_status_detected";
                    windows = windows,
                    port = port
                ),
                true,
            ),
            LocalizationState::WaitingForConnection => (
                cx.theme().warning,
                crate::tr!("antigravity.localization_status_waiting_connection").to_owned(),
                false,
            ),
            LocalizationState::WaitingForWindow { port } => (
                cx.theme().warning,
                crate::tr!("antigravity.localization_status_waiting_window"; port = port),
                false,
            ),
            LocalizationState::Applied { port, windows } => (
                cx.theme().success,
                crate::tr!(
                    "antigravity.localization_status_applied";
                    windows = windows,
                    port = port
                ),
                false,
            ),
            LocalizationState::PartiallyApplied { port, windows, .. } => (
                cx.theme().warning,
                crate::tr!(
                    "antigravity.localization_status_partial";
                    windows = windows,
                    port = port
                ),
                false,
            ),
            LocalizationState::Failed(error) => (
                cx.theme().danger,
                crate::tr!("antigravity.localization_status_failed"; error = error),
                false,
            ),
        };

        let rules = parse_custom_translations(&self.saved_custom_text);
        let stats = custom_translation_stats(&rules);
        let rules_summary = if stats.total == 0 {
            crate::tr!("antigravity.custom_rules_empty").to_owned()
        } else {
            crate::tr!(
                "antigravity.custom_rules_count";
                total = stats.total,
                translated = stats.translated,
                kept = stats.kept_english
            )
        };
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let secondary = cx.theme().secondary;
        let version_line = crate::tr!(
            "antigravity.about_hans_version";
            version = self.upstream.version,
            commit = self.upstream.commit_short,
            fingerprint = self.upstream.overlay_fingerprint
        );
        let repo_url = self.upstream.repository.clone();
        let subtitle = crate::tr!("antigravity.localization_summary_hint");

        let rules_body = if rules.is_empty() {
            div().flex_1().min_h_0().into_any_element()
        } else {
            div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .px_3()
                .pb_2()
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_h_0()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .overflow_y_scrollbar()
                        .id("antigravity-custom-rules-list")
                        .children(rules.into_iter().enumerate().map(|(index, rule)| {
                            let is_keep = rule.target.is_empty();
                            div()
                                .id(("custom-rule-row", index))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_3()
                                .py_1p5()
                                .when(index > 0, |row| row.border_t_1().border_color(border))
                                .hover(move |style| style.bg(secondary.opacity(0.45)))
                                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                    if event.click_count() == 2 {
                                        this.open_custom_rules_editor(window, cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .truncate()
                                        .child(rule.source),
                                )
                                .child(if is_keep {
                                    div()
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(secondary)
                                        .text_xs()
                                        .text_color(muted)
                                        .child(crate::tr!(
                                            "antigravity.custom_rules_keep_english_badge"
                                        ))
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .truncate()
                                        .text_color(muted)
                                        .text_right()
                                        .child(rule.target)
                                        .into_any_element()
                                })
                        })),
                )
                .into_any_element()
        };

        div()
            .id("antigravity-language-tab")
            .test_support()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            // Full-bleed top summary & switches bar (matches Codex Profiles / Themes rhythm)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(div().font_semibold().flex_shrink_0().child(crate::tr!(
                                        "antigravity.localization_section_title"
                                    )))
                                    .child(
                                        div()
                                            .id("antigravity-localization-status")
                                            .test_support()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .size_2()
                                                    .rounded_full()
                                                    .flex_shrink_0()
                                                    .bg(state_dot),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .truncate()
                                                    .text_color(muted)
                                                    .child(state_text),
                                            ),
                                    )
                                    .when(show_restore_btn, |row| {
                                        row.child(
                                            Button::new("antigravity-restore-now")
                                                .outline()
                                                .small()
                                                .flex_shrink_0()
                                                .disabled(disabled)
                                                .label(crate::tr!(
                                                    "antigravity.restore_originals_button"
                                                ))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.restore_originals_now(cx);
                                                })),
                                        )
                                    }),
                            )
                            .child(div().text_xs().truncate().text_color(muted).child(subtitle)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .gap_4()
                            .child(
                                div()
                                    .id("antigravity-localization-enabled-wrap")
                                    .tooltip(|window, cx| {
                                        Tooltip::new(crate::tr!(
                                            "antigravity.localization_enable_help"
                                        ))
                                        .build(window, cx)
                                    })
                                    .child(
                                        Switch::new("antigravity-localization-enabled")
                                            .label(crate::tr!(
                                                "antigravity.localization_enable_label"
                                            ))
                                            .checked(enabled)
                                            .disabled(disabled)
                                            .on_click(cx.listener(move |this, checked, _, cx| {
                                                this.set_localization_options(
                                                    *checked,
                                                    keep_english,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .id("antigravity-keep-english-labels-wrap")
                                    .tooltip(|window, cx| {
                                        Tooltip::new(crate::tr!(
                                            "antigravity.keep_english_labels_help"
                                        ))
                                        .build(window, cx)
                                    })
                                    .child(
                                        Switch::new("antigravity-keep-english-labels")
                                            .label(crate::tr!(
                                                "antigravity.keep_english_labels_label"
                                            ))
                                            .checked(keep_english)
                                            .disabled(disabled)
                                            .on_click(cx.listener(move |this, checked, _, cx| {
                                                this.set_localization_options(
                                                    enabled, *checked, cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
            // Custom translations list + modal editor triggers (mirrors Codex config.toml UX)
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .flex_shrink_0()
                            .px_3()
                            .py_2()
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .min_w_0()
                                            .child(div().font_semibold().flex_shrink_0().child(
                                                crate::tr!("antigravity.custom_rules_title"),
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .truncate()
                                                    .text_color(muted)
                                                    .child(rules_summary),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .text_color(muted)
                                            .child(crate::tr!("antigravity.custom_rules_help")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_shrink_0()
                                    .child(
                                        Button::new("antigravity-edit-custom-rules")
                                            .outline()
                                            .icon(IconName::FilePen)
                                            .accessibility_label(crate::tr!(
                                                "antigravity.custom_rules_edit"
                                            ))
                                            .tooltip(crate::tr!("antigravity.custom_rules_edit"))
                                            .disabled(disabled || self.custom_rules_path.is_none())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_custom_rules_editor(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("antigravity-open-custom-rules-dir")
                                            .outline()
                                            .icon(IconName::FolderOpen)
                                            .accessibility_label(crate::tr!(
                                                "antigravity.custom_rules_open_dir"
                                            ))
                                            .tooltip(crate::tr!(
                                                "antigravity.custom_rules_open_dir"
                                            ))
                                            .disabled(disabled || self.custom_rules_path.is_none())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.reveal_custom_rules_directory(cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(rules_body),
            )
            // Compact in-page attribution row below the rules area
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .flex_shrink_0()
                    .px_3()
                    .pb_2()
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(muted)
                            .child(version_line),
                    )
                    .child(
                        div()
                            .id("antigravity-hans-repository")
                            .test_support()
                            .flex_shrink_0()
                            .child(
                                Link::new("antigravity-hans-github")
                                    .href(repo_url)
                                    .open_with(|url, _, _, cx| cx.open_url(url))
                                    .accessibility_label(crate::tr!(
                                        "antigravity.about_hans_github"
                                    ))
                                    .text_xs()
                                    .text_color(cx.theme().link)
                                    .text_decoration_1()
                                    .text_decoration_color(cx.theme().link)
                                    .cursor_pointer()
                                    .rounded_sm()
                                    .px_1()
                                    .py_0p5()
                                    .hover(|style| style.bg(cx.theme().muted))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(IconName::Github)
                                            .child("yuexps/Antigravity-Hans"),
                                    ),
                            ),
                    ),
            )
    }
}

impl Render for AntigravityPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.sliders_need_sync {
            self.sliders_need_sync = false;
            let eff = &self.theme_state.effects;
            self.transparency_slider.update(cx, |s, cx| {
                s.set_value(f32::from(eff.transparency), window, cx)
            });
            self.wallpaper_reveal_slider.update(cx, |s, cx| {
                s.set_value(f32::from(eff.wallpaper_reveal), window, cx)
            });
            self.composer_slider.update(cx, |s, cx| {
                s.set_value(f32::from(eff.composer_transparency), window, cx)
            });
            self.composer_occluded_slider.update(cx, |s, cx| {
                s.set_value(f32::from(eff.composer_occluded_transparency), window, cx)
            });
            self.blur_slider.update(cx, |s, cx| {
                s.set_value(f32::from(eff.wallpaper_blur), window, cx)
            });
            if !self.video_volume_adjusting {
                self.video_volume_slider.update(cx, |s, cx| {
                    s.set_value(f32::from(eff.video_volume), window, cx)
                });
            }
            if !self.video_speed_adjusting {
                self.video_speed_slider.update(cx, |s, cx| {
                    s.set_value(f32::from(eff.video_speed_tenths) / 10., window, cx)
                });
            }
        }
        let snap = self.session.snapshot();
        let (status_text, status_is_error) = if !self.message.is_empty() {
            (self.message.clone(), self.is_error)
        } else if let ThemeRuntimeState::Failed(error) = &snap.theme_state {
            (
                crate::tr!("antigravity.theme_status_failed"; error = error),
                true,
            )
        } else if let LocalizationState::Failed(error) = &snap.state {
            (
                crate::tr!("antigravity.localization_status_failed"; error = error),
                true,
            )
        } else if let Some(notice) = &snap.last_theme_notice {
            (notice.clone(), false)
        } else if let Some(notice) = &snap.last_restore_notice {
            (notice.clone(), false)
        } else {
            (String::new(), false)
        };
        let status_color = if status_is_error {
            cx.theme().danger
        } else {
            cx.theme().muted_foreground
        };
        let selection_status = (self.tab == AntigravityTab::Themes)
            .then(|| self.theme_selection_status())
            .flatten();
        let body = match self.tab {
            AntigravityTab::Profiles => self.profiles.clone().into_any_element(),
            AntigravityTab::Language => self.render_language_tab(cx).into_any_element(),
            AntigravityTab::Themes => self.render_themes_tab(cx).into_any_element(),
        };
        div()
            .id("antigravity-panel")
            .test_support()
            .key_context("AntigravityPanel")
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &crate::targets::codex::view::Refresh, _, cx| {
                    this.refresh_current_tab(cx);
                }),
            )
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(self.render_header(cx))
            .child(body)
            .when(
                self.tab != AntigravityTab::Profiles || status_is_error,
                |el| {
                    el.child(
                        div()
                            .id("antigravity-shell-error")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap_3()
                            .role(Role::Status)
                            .min_h(px(26.))
                            .px_3()
                            .py_1()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .text_color(status_color)
                            .child(div().flex_1().min_w_0().truncate().child(status_text))
                            .children(selection_status.map(|selected| {
                                div()
                                    .max_w(relative(0.45))
                                    .truncate()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(selected)
                            })),
                    )
                },
            )
    }
}
