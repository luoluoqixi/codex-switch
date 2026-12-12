//! Antigravity Themes tab UI powered by the shared `media_library::ui` layer.
//!
//! Implements [`ThemeTarget`] with Antigravity's [`TargetCapabilities`] and
//! delegates layout geometry, toolbar controls, drop hints, media cards/rows,
//! and the 5-slider effects bar directly to `crate::media_library::ui` so the
//! visual layout stays pixel-identical to Codex across all four libraries.
use super::{
    session::ThemeRuntimeState,
    themes::{self, AgPlaybackControl, AgPlaybackState, AntigravityThemeSource, MAX_BLUR_PX},
    view::AntigravityPanel,
};
use crate::media_library::{
    self, LibraryItem, MediaEntry, MediaLibrary, MediaMode,
    library_order::LibraryOrder,
    theme_catalog::{self, ThemeEntry},
    theme_items::{self, ThemeItemState},
    ui::{
        capabilities::{TargetCapabilities, ThemeTarget},
        chrome::{self, EffectKind, EffectSliders},
        media_items::{self, MediaItemState},
        transport::{
            self, ProgressBarProps, SpeedControlProps, TransportNavProps, VIDEO_SPEED_TENTHS,
            VolumeControlProps,
        },
        view_prefs::{INLINE_EFFECTS_MIN_REM, ThemeLayout, grid_columns},
    },
};
use crate::targets::codex::view::{
    DeleteThemes, EditSelectedTheme, FirstTheme, LastTheme, NextProfile, NextTheme,
    PreviousProfile, PreviousTheme, SelectAllThemes, SwitchProfile, ToggleThemeSelection,
};
use anyhow::{Result, ensure};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    scroll::{ScrollableElement, Scrollbar},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::{fs, path::PathBuf, time::Duration};

use crate::media_library::tabs::TypeFilter;

impl ThemeTarget for AntigravityPanel {
    fn theme_capabilities(&self) -> TargetCapabilities {
        let live_wallpapers = cfg!(any(windows, target_os = "macos"));
        TargetCapabilities {
            live_wallpapers,
            theme_editor: true,
            video_transport: true,
            unsupported_media_badge: (!live_wallpapers)
                .then(|| crate::tr!("antigravity.theme_codex_only_badge")),
            unsupported_media_hint: (!live_wallpapers)
                .then(|| crate::tr!("antigravity.theme_codex_only_hint")),
        }
    }

    fn active_theme_name(&self) -> String {
        self.theme_state
            .selected
            .as_ref()
            .map(|s| s.name().to_owned())
            .unwrap_or_else(|| crate::tr!("shell.theme_off").to_owned())
    }

    fn active_theme_status(&self) -> String {
        match &self.session.snapshot().theme_state {
            ThemeRuntimeState::Off => crate::tr!("antigravity.theme_status_off").to_owned(),
            ThemeRuntimeState::DetectedExternal { port, windows } => crate::tr!(
                "antigravity.theme_status_detected";
                windows = windows,
                port = port
            ),
            ThemeRuntimeState::WaitingForConnection => {
                crate::tr!("antigravity.theme_status_waiting_connection").to_owned()
            }
            ThemeRuntimeState::WaitingForWindow { port } => {
                crate::tr!("antigravity.theme_status_waiting_window"; port = port)
            }
            ThemeRuntimeState::Applied { port, windows } => crate::tr!(
                "antigravity.theme_status_applied";
                windows = windows,
                port = port
            ),
            ThemeRuntimeState::Failed(error) => {
                crate::tr!("antigravity.theme_status_failed"; error = error)
            }
        }
    }

    fn has_active_theme(&self) -> bool {
        self.theme_state.selected.is_some()
    }
}

/// README screenshot hooks: synthetic running status plus the first applicable
/// item marked active. Never contacts a real Antigravity instance.
#[cfg(all(test, target_os = "windows"))]
impl AntigravityPanel {
    pub(crate) fn preview_prepare(
        &mut self,
        mode: Option<MediaMode>,
        row: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        // Drop any in-flight real status probe so the fixture status stays.
        self.revision += 1;
        self.checking = false;
        self.status = Some(super::app::AntigravityStatus {
            pids: vec![9349],
            path: Some(PathBuf::from("Antigravity.exe")),
            problem: None,
            debug_port: Some(9349),
        });
        let Some(mode) = mode else {
            cx.notify();
            return true;
        };
        if !self.library_loaded || self.library_loading {
            return false;
        }
        let skip = row * self.current_columns();
        let caps = self.theme_capabilities();
        let source = match mode {
            MediaMode::Themes => self.theme_entries.first().map(theme_entry_source),
            other => self
                .media_snapshot
                .entries(other)
                .iter()
                .skip(skip)
                .find(|entry| caps.can_apply_media(entry, other))
                .map(|entry| media_entry_source(entry, other)),
        };
        let Some(source) = source else {
            return false;
        };
        self.media_mode = mode;
        self.selected_item_id = Some(source.id());
        self.theme_state.selected = Some(source);
        if row > 0 {
            self.library_scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
        cx.notify();
        true
    }
}

impl AntigravityPanel {
    pub(super) fn save_view_prefs(&self, cx: &mut Context<Self>) {
        let Some(writer) = &self.preference_writer else {
            return;
        };
        let reply = writer.save(&self.theme_view);
        cx.spawn(async move |this, cx| {
            if let Ok(Err(error)) = reply.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.report_shell_error(
                        crate::tr!("theme_panel.could_not_save_view"; error = error),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    pub(super) fn current_columns(&self) -> usize {
        match self.theme_view.layout() {
            ThemeLayout::Grid => self.grid_columns.max(1),
            ThemeLayout::List => 1,
        }
    }

    pub(super) fn playback_path_for_source(source: &AntigravityThemeSource) -> Result<PathBuf> {
        match source {
            AntigravityThemeSource::ThemePackage { dir, .. } => Ok(dir.clone()),
            AntigravityThemeSource::Image { path, .. }
            | AntigravityThemeSource::Video { path, .. } => Ok(path.clone()),
            AntigravityThemeSource::WallpaperEngineVideo { project_dir, .. } => {
                media_library::wallpaper_video(project_dir)
            }
            AntigravityThemeSource::WallpaperEngineLive { project_dir, .. } => {
                Ok(project_dir.clone())
            }
        }
    }

    pub(super) fn library_directories(&self, cx: &App) -> (String, String, String, String) {
        self.codex
            .upgrade()
            .map(|codex| {
                let s = codex.read(cx).current_settings();
                (
                    s.theme_directory,
                    s.theme_image_directory,
                    s.theme_video_directory,
                    s.wallpaper_engine_directory,
                )
            })
            .unwrap_or_default()
    }

    pub(super) fn refresh_libraries(&mut self, cx: &mut Context<Self>) {
        let Some(media_path) = self.media_library_path.clone() else {
            return;
        };
        let (theme_dir, image_dir, video_dir, we_dir) = self.library_directories(cx);
        self.library_loading = true;
        self.library_revision += 1;
        let revision = self.library_revision;
        let job = cx.background_spawn(async move {
            let themes =
                theme_catalog::directory(&theme_dir).and_then(|root| theme_catalog::scan(&root));
            let media = MediaLibrary::new(media_path).scan(&image_dir, &video_dir, &we_dir);
            (themes, media)
        });
        cx.spawn(async move |this, cx| {
            let (themes_res, media_res) = job.await;
            let _ = this.update(cx, |this, cx| {
                if revision != this.library_revision {
                    return;
                }
                this.library_loading = false;
                this.library_loaded = true;
                let mut errors = Vec::new();
                match themes_res {
                    Ok(mut entries) => {
                        this.theme_view.sort_themes(&mut entries);
                        this.theme_entries = entries;
                    }
                    Err(error) => errors.push(format!("{error:#}")),
                }
                match media_res {
                    Ok(mut snapshot) => {
                        this.theme_view.sort_media(&mut snapshot);
                        if let Some(root) = &this.image_source_filter
                            && !snapshot.file_sources(MediaMode::Images).contains(root)
                        {
                            this.image_source_filter = None;
                        }
                        if let Some(root) = &this.video_source_filter
                            && !snapshot.file_sources(MediaMode::Videos).contains(root)
                        {
                            this.video_source_filter = None;
                        }
                        this.media_snapshot = snapshot;
                    }
                    Err(error) => errors.push(format!("{error:#}")),
                }
                this.rebuild_all_items();
                if !errors.is_empty() {
                    this.message = errors.join("; ");
                    this.is_error = true;
                }
                this.scroll_to_selected_item();
                let owner = cx.entity().downgrade();
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.scroll_to_selected_item();
                        cx.notify();
                    });
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn rebuild_all_items(&mut self) {
        self.all_items = self.theme_view.collect_items(
            &self.theme_entries,
            &self.media_snapshot,
            self.all_filter,
        );
    }
    pub(super) fn set_sort_order(&mut self, order: LibraryOrder, cx: &mut Context<Self>) {
        if self.theme_view.order() == order {
            return;
        }
        self.theme_view.set_order(order);
        self.reorder_libraries(cx);
        self.scroll_to_selected_item();
    }

    fn reorder_libraries(&mut self, cx: &mut Context<Self>) {
        self.theme_view.sort_themes(&mut self.theme_entries);
        self.theme_view.sort_media(&mut self.media_snapshot);
        self.rebuild_all_items();
        self.save_view_prefs(cx);
        cx.notify();
    }

    fn render_favorite(&self, id: &str, name: &str, grid: bool, cx: &Context<Self>) -> AnyElement {
        theme_items::favorite_button(
            id,
            name,
            grid,
            self.theme_view.is_favorite(id),
            cx,
            |this, id, cx| {
                this.theme_view.toggle_favorite(id);
                this.reorder_libraries(cx);
            },
        )
    }

    pub(super) fn persist_and_sync_theme(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.theme_state_path.as_deref()
            && let Err(error) = themes::save_state(path, &self.theme_state)
        {
            self.message = format!("{error:#}");
            self.is_error = true;
            cx.notify();
            return;
        }
        self.push_session_config(cx);
        cx.notify();
    }

    pub(super) fn apply_theme_source(
        &mut self,
        source: AntigravityThemeSource,
        cx: &mut Context<Self>,
    ) {
        self.apply_from(source, self.media_mode == MediaMode::All, cx);
    }
    fn apply_from(&mut self, source: AntigravityThemeSource, all: bool, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        let (framing, media_full_ui) = match &source {
            AntigravityThemeSource::ThemePackage { .. } => {
                (media_library::Framing::default(), None)
            }
            other => {
                let playback_path = Self::playback_path_for_source(other).ok();
                let framing = playback_path
                    .as_deref()
                    .map(|path| self.media_snapshot.framing(path))
                    .unwrap_or_default();
                let full_ui = playback_path
                    .as_deref()
                    .zip(self.media_library_path.as_deref())
                    .and_then(|(path, lib)| {
                        MediaLibrary::new(lib.to_owned()).style(path).ok().flatten()
                    })
                    .is_some_and(|style| style.full_ui);
                (framing, Some(full_ui))
            }
        };
        let name = source.name().to_owned();
        self.selected_item_id = Some(source.id());
        self.theme_state.effects.framing = framing;
        if let Some(full_ui) = media_full_ui {
            self.theme_state.effects.full_ui = full_ui;
        }
        self.theme_state.selected = Some(source);
        self.reset_playback_state();
        self.message = crate::tr!("antigravity.theme_applied_notice"; name = name);
        self.is_error = false;
        self.persist_and_sync_theme(cx);
        if !self.is_error && self.theme_view.applied_from_all != all {
            self.theme_view.applied_from_all = all;
            self.save_view_prefs(cx);
        }
    }

    pub(crate) fn active_theme_source(&self) -> Option<&AntigravityThemeSource> {
        self.theme_state.selected.as_ref()
    }

    pub(crate) fn can_apply_media_entry(&self, entry: &MediaEntry, mode: MediaMode) -> bool {
        self.theme_capabilities().can_apply_media(entry, mode)
    }

    pub(crate) fn select_theme_from_tray(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        let Some(id) = id else {
            self.clear_theme(cx);
            return;
        };
        let entry = self
            .theme_entries
            .iter()
            .find(|t| t.id == id)
            .cloned()
            .or_else(|| {
                self.codex.upgrade().and_then(|codex| {
                    codex
                        .read(cx)
                        .theme_snapshot()
                        .themes
                        .iter()
                        .find(|t| t.id == id)
                        .cloned()
                })
            });
        if let Some(theme) = entry {
            self.apply_from(theme_entry_source(&theme), false, cx);
        }
    }

    pub(crate) fn switch_media_from_tray(
        &mut self,
        mode: MediaMode,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() {
            return;
        }
        let entry = self
            .media_snapshot
            .entries(mode)
            .iter()
            .find(|e| e.path == path)
            .cloned()
            .or_else(|| {
                self.codex.upgrade().and_then(|codex| {
                    codex
                        .read(cx)
                        .media_snapshot()
                        .entries(mode)
                        .iter()
                        .find(|e| e.path == path)
                        .cloned()
                })
            });
        if let Some(entry) = entry
            && self.can_apply_media_entry(&entry, mode)
        {
            self.apply_from(media_entry_source(&entry, mode), false, cx);
        }
    }

    pub(super) fn clear_theme(&mut self, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        self.message.clear();
        self.is_error = false;
        self.reset_playback_state();
        if self.theme_state.selected.take().is_some() {
            self.persist_and_sync_theme(cx);
        } else {
            self.session.restore_theme_now();
            cx.notify();
        }
    }

    pub(super) fn flush_theme_effects(&mut self, cx: &mut Context<Self>) {
        let read_u8 = |slider: &Entity<gpui_kit::component::slider::SliderState>, max: f32| {
            slider.read(cx).value().start().round().clamp(0.0, max) as u8
        };
        let transparency = read_u8(&self.transparency_slider, 100.0);
        let wallpaper_reveal = read_u8(&self.wallpaper_reveal_slider, 100.0);
        let blur = read_u8(&self.blur_slider, f32::from(MAX_BLUR_PX));
        let composer = read_u8(&self.composer_slider, 100.0);
        let composer_occluded = read_u8(&self.composer_occluded_slider, 100.0);
        let volume = read_u8(&self.video_volume_slider, 100.0);

        let effects = &mut self.theme_state.effects;
        if effects.transparency == transparency
            && effects.wallpaper_reveal == wallpaper_reveal
            && effects.wallpaper_blur == blur
            && effects.composer_transparency == composer
            && effects.composer_occluded_transparency == composer_occluded
            && effects.video_volume == volume
        {
            return;
        }
        effects.transparency = transparency;
        effects.wallpaper_reveal = wallpaper_reveal;
        effects.wallpaper_blur = blur;
        effects.composer_transparency = composer;
        effects.composer_occluded_transparency = composer_occluded;
        effects.video_volume = volume;
        self.persist_and_sync_theme(cx);
    }

    fn step_theme_effect(
        &mut self,
        kind: EffectKind,
        delta: i8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() || !self.has_active_theme() {
            return;
        }
        let (slider, max) = match kind {
            EffectKind::Panel => (&self.transparency_slider, 100u8),
            EffectKind::Wallpaper => (&self.wallpaper_reveal_slider, 100u8),
            EffectKind::Blur => (&self.blur_slider, MAX_BLUR_PX),
        };
        let current = slider.read(cx).value().start().round() as u8;
        let next = current.saturating_add_signed(delta).min(max);
        if next != current {
            slider.update(cx, |slider, cx| {
                slider.set_value(f32::from(next), window, cx)
            });
            cx.notify();
        }
        self.effects_debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.effects_debounce = None;
                this.flush_theme_effects(cx);
            });
        }));
    }

    pub(super) fn toggle_video_muted(&mut self, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        if self.theme_state.effects.global_muted && !self.theme_state.effects.video_muted {
            if let Some(codex) = self.codex.upgrade() {
                codex.update(cx, |codex, cx| codex.toggle_global_mute(cx));
            }
            self.theme_state.effects.global_muted = false;
        } else {
            self.theme_state.effects.video_muted = !self.theme_state.effects.video_muted;
        }
        self.persist_and_sync_theme(cx);
    }

    pub(super) fn render_top_volume_control(&self, cx: &Context<Self>) -> impl IntoElement {
        let disabled = self.operation_pending();
        let volume_mute_view = cx.entity().downgrade();
        let volume_step_view = cx.entity().downgrade();
        transport::render_volume_popover(
            VolumeControlProps {
                id_prefix: "ag-top-",
                trigger_id: None,
                slider: &self.video_volume_slider,
                focus: &self.top_video_volume_focus,
                anchor: Anchor::TopCenter,
                muted: self.theme_state.effects.effective_muted(),
                disabled,
                wheel_enabled: !disabled && !self.video_volume_adjusting,
                compact: false,
                mute_label: None,
                unmute_label: None,
            },
            move |_, cx| {
                let _ = volume_mute_view.update(cx, |this, cx| {
                    this.toggle_video_muted(cx);
                });
            },
            move |step, debounce, window, cx| {
                let _ = volume_step_view.update(cx, |this, cx| {
                    this.step_video_volume(step, debounce, window, cx);
                });
            },
            cx,
        )
    }

    pub(super) fn step_video_volume(
        &mut self,
        delta: i8,
        debounce: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() {
            return;
        }
        let current = self.video_volume_slider.read(cx).value().start().round() as u8;
        let next = current.saturating_add_signed(delta).min(100);
        if next != current {
            self.video_volume_slider.update(cx, |slider, cx| {
                slider.set_value(f32::from(next), window, cx)
            });
            cx.notify();
        }
        if next == self.theme_state.effects.video_volume {
            return;
        }
        self.video_volume_debounce = None;
        if debounce {
            self.video_volume_debounce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.video_volume_debounce = None;
                    this.flush_theme_effects(cx);
                });
            }));
        } else {
            self.flush_theme_effects(cx);
        }
    }

    pub(super) fn set_video_speed(&mut self, tenths: u8, cx: &mut Context<Self>) {
        if self.operation_pending() || !VIDEO_SPEED_TENTHS.contains(&tenths) {
            return;
        }
        if self.theme_state.effects.video_speed_tenths == tenths {
            return;
        }
        self.theme_state.effects.video_speed_tenths = tenths;
        self.persist_and_sync_theme(cx);
    }

    pub(super) fn step_video_speed(
        &mut self,
        delta: i8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() || self.video_speed_adjusting {
            return;
        }
        let current = (self.video_speed_slider.read(cx).value().start() * 10.).round() as u8;
        let next = current.saturating_add_signed(delta);
        if VIDEO_SPEED_TENTHS.contains(&next) {
            self.video_speed_slider.update(cx, |slider, cx| {
                slider.set_value(f32::from(next) / 10., window, cx);
            });
            self.set_video_speed(next, cx);
        }
    }

    pub(super) fn reset_playback_state(&mut self) {
        self.playback_epoch = self.playback_epoch.wrapping_add(1);
        self.playback_state = None;
        self.video_progress_adjusting = false;
        self.video_seeking = false;
    }

    fn playback_target_active(&self) -> bool {
        !self.operation_pending()
            && self.is_themes_tab()
            && matches!(
                self.media_mode,
                MediaMode::All | MediaMode::Videos | MediaMode::WallpaperEngine
            )
            && self
                .theme_state
                .selected
                .as_ref()
                .is_some_and(AntigravityThemeSource::has_playback_controls)
    }

    pub(super) fn start_playback_monitor(&mut self, cx: &mut Context<Self>) {
        self._playback_monitor = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(interval) = this.update(cx, |this, cx| {
                    this.codex
                        .upgrade()
                        .map(|c| c.read(cx).current_settings().video_progress_interval)
                        .unwrap_or_else(|| Duration::from_secs(1))
                }) else {
                    break;
                };
                cx.background_executor().timer(interval).await;
                let job = this.update(cx, |this, cx| {
                    if this.video_progress_adjusting
                        || this.video_seeking
                        || crate::app::shell::main_window_handle(cx).is_none()
                        || !this.playback_target_active()
                    {
                        return None;
                    }
                    let epoch = this.playback_epoch;
                    let handle = this.session.playback_handle();
                    Some((
                        epoch,
                        cx.background_spawn(async move { handle.query_or_control(None) }),
                    ))
                });
                let (epoch, job) = match job {
                    Ok(Some(job)) => job,
                    Ok(None) => continue,
                    Err(_) => break,
                };
                let playback = job.await.ok().flatten();
                if this
                    .update(cx, |this, cx| {
                        this.accept_playback_state(epoch, playback, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn accept_playback_state(
        &mut self,
        epoch: u64,
        playback: Option<AgPlaybackState>,
        cx: &mut Context<Self>,
    ) {
        if !self.playback_target_active()
            || epoch != self.playback_epoch
            || self.video_progress_adjusting
        {
            return;
        }
        self.playback_state = playback;
        let value = self
            .playback_state
            .as_ref()
            .filter(|state| state.seekable && state.duration > 0.)
            .map_or(0., |state| {
                (state.position / state.duration * 100.).clamp(0., 100.) as f32
            });
        let owner = cx.entity().downgrade();
        cx.defer(move |cx| {
            let Some(window) = crate::app::shell::main_window_handle(cx) else {
                return;
            };
            let _ = cx.update_window(window, |_, window, cx| {
                let _ = owner.update(cx, |this, cx| {
                    if this.playback_epoch != epoch
                        || this.video_progress_adjusting
                        || !this.playback_target_active()
                    {
                        return;
                    }
                    this.video_progress_slider
                        .update(cx, |slider, cx| slider.set_value(value, window, cx));
                    cx.notify();
                });
            });
        });
        cx.notify();
    }

    pub(super) fn seek_active_video(&mut self, cx: &mut Context<Self>) {
        if !self.playback_target_active() || self.video_seeking {
            return;
        }
        let Some(current) = self.playback_state.clone() else {
            return;
        };
        if !current.seekable || current.duration <= 0. {
            return;
        }
        let position = f64::from(self.video_progress_slider.read(cx).value().start()) / 100.
            * current.duration;
        self.control_active_video(AgPlaybackControl::Seek(position), cx);
    }

    fn toggle_active_video_playback(&mut self, cx: &mut Context<Self>) {
        if !self.playback_target_active() || self.video_seeking {
            return;
        }
        let Some(current) = self.playback_state.clone() else {
            return;
        };
        self.control_active_video(AgPlaybackControl::Pause(!current.paused), cx);
    }

    fn control_active_video(&mut self, control: AgPlaybackControl, cx: &mut Context<Self>) {
        self.playback_epoch = self.playback_epoch.wrapping_add(1);
        let epoch = self.playback_epoch;
        self.video_seeking = true;
        let handle = self.session.playback_handle();
        let job = cx.background_spawn(async move { handle.query_or_control(Some(control)) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if epoch != this.playback_epoch {
                    return;
                }
                this.video_seeking = false;
                match result {
                    Ok(playback) => this.accept_playback_state(epoch, playback, cx),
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

    fn mode_for_id(&self, id: &str) -> MediaMode {
        if self.media_mode == MediaMode::All {
            self.all_items
                .iter()
                .find(|item| item.id == id)
                .map_or(MediaMode::All, |item| item.mode)
        } else {
            self.media_mode
        }
    }
    fn selected_mode(&self) -> MediaMode {
        self.mode_for_id(self.selected_item_id.as_deref().unwrap_or_default())
    }
    fn all_neighbors(&self) -> (Option<&LibraryItem>, Option<&LibraryItem>) {
        let active = self.theme_state.selected.as_ref().map(|s| s.id());
        let caps = self.theme_capabilities();
        LibraryItem::neighbors(&self.all_items, active.as_deref(), |i| {
            i.mode == MediaMode::Themes
                || caps.can_apply_media(&self.media_snapshot.entries(i.mode)[i.index], i.mode)
        })
    }
    fn wallpaper_navigation_targets(&self) -> (Option<MediaEntry>, Option<MediaEntry>) {
        let mode = self.media_mode;
        if !matches!(mode, MediaMode::Videos | MediaMode::WallpaperEngine)
            || self.operation_pending()
            || self.library_loading
            || self.multi_select
        {
            return (None, None);
        }
        let caps = self.theme_capabilities();
        let entries = self.visible_media_entries(mode);
        let active_id = self
            .theme_state
            .selected
            .as_ref()
            .and_then(|src| match (mode, src) {
                (MediaMode::Videos, AntigravityThemeSource::Video { path, .. }) => {
                    Some(path.to_string_lossy().into_owned())
                }
                (
                    MediaMode::WallpaperEngine,
                    AntigravityThemeSource::WallpaperEngineVideo { project_dir, .. }
                    | AntigravityThemeSource::WallpaperEngineLive { project_dir, .. },
                ) => Some(project_dir.to_string_lossy().into_owned()),
                _ => None,
            });
        let mut first = None;
        let mut previous = None;
        let mut found_active = false;
        for entry in entries {
            if active_id.as_deref() == Some(entry.id().as_str()) {
                found_active = true;
            } else if caps.can_apply_media(&entry, mode) {
                if found_active {
                    return (previous, Some(entry));
                }
                if first.is_none() {
                    first = Some(entry.clone());
                }
                previous = Some(entry);
            }
        }
        (previous, if found_active { None } else { first })
    }

    fn switch_adjacent_wallpaper(&mut self, previous: bool, cx: &mut Context<Self>) {
        if self.operation_pending() || self.multi_select {
            return;
        }
        if self.media_mode == MediaMode::All {
            let (prev, next) = self.all_neighbors();
            if let Some(item) = if previous { prev } else { next } {
                self.selected_item_id = Some(item.id.clone());
                self.scroll_to_selected_item();
                self.apply_selected_item(cx);
            }
            return;
        }
        let (before, after) = self.wallpaper_navigation_targets();
        let Some(entry) = (if previous { before } else { after }) else {
            return;
        };
        let source = match self.media_mode {
            MediaMode::Videos | MediaMode::WallpaperEngine => {
                media_entry_source(&entry, self.media_mode)
            }
            _ => return,
        };
        self.selected_item_id = Some(entry.id());
        self.scroll_to_selected_item();
        self.apply_theme_source(source, cx);
    }

    fn visible_media_entries(&self, mode: MediaMode) -> Vec<MediaEntry> {
        let entries = self.media_snapshot.entries(mode);
        match mode {
            MediaMode::Images => {
                if let Some(root) = &self.image_source_filter {
                    entries
                        .iter()
                        .filter(|e| e.path.starts_with(root))
                        .cloned()
                        .collect()
                } else {
                    entries.to_vec()
                }
            }
            MediaMode::Videos => {
                if let Some(root) = &self.video_source_filter {
                    entries
                        .iter()
                        .filter(|e| e.path.starts_with(root))
                        .cloned()
                        .collect()
                } else {
                    entries.to_vec()
                }
            }
            MediaMode::WallpaperEngine => entries
                .iter()
                .filter(|e| self.workshop_filter.matches(mode, &e.kind))
                .cloned()
                .collect(),
            MediaMode::All | MediaMode::Themes => Vec::new(),
        }
    }

    fn locate_active_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.theme_state.selected.clone() else {
            return;
        };
        self.media_mode = if self.theme_view.applied_from_all {
            MediaMode::All
        } else {
            match active {
                AntigravityThemeSource::ThemePackage { .. } => MediaMode::Themes,
                AntigravityThemeSource::Image { .. } => MediaMode::Images,
                AntigravityThemeSource::Video { .. } => MediaMode::Videos,
                AntigravityThemeSource::WallpaperEngineVideo { .. }
                | AntigravityThemeSource::WallpaperEngineLive { .. } => MediaMode::WallpaperEngine,
            }
        };
        self.media_mode = self.theme_view.tabs.resolve(self.media_mode);
        if self.media_mode == MediaMode::All && self.all_filter != TypeFilter::All {
            self.all_filter = TypeFilter::All;
            self.rebuild_all_items();
        }
        self.multi_select = false;
        self.checked_ids.clear();
        self.hovered_workshop_preview = None;
        self.image_source_filter = None;
        self.video_source_filter = None;
        self.workshop_filter = TypeFilter::All;
        self.selected_item_id = Some(active.id());
        self.scroll_to_selected_item();
        let owner = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |this, cx| {
                this.scroll_to_selected_item();
                cx.notify();
            });
        });
        window.focus(&self.theme_focus, cx);
        cx.notify();
    }

    fn visible_item_ids(&self) -> Vec<String> {
        match self.media_mode {
            MediaMode::All => self.all_items.iter().map(|i| i.id.clone()).collect(),
            MediaMode::Themes => self.theme_entries.iter().map(|t| t.id.clone()).collect(),
            mode => self
                .visible_media_entries(mode)
                .into_iter()
                .map(|e| e.id())
                .collect(),
        }
    }

    fn move_library_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let ids = self.visible_item_ids();
        if ids.is_empty() {
            return;
        }
        let current = self
            .selected_item_id
            .as_deref()
            .and_then(|id| ids.iter().position(|item| item == id));
        let next = match (current, delta) {
            (_, isize::MIN) => 0,
            (_, isize::MAX) => ids.len() - 1,
            (None, delta) if delta < 0 => ids.len() - 1,
            (None, _) => 0,
            (Some(index), delta) => {
                (index as isize + delta).clamp(0, (ids.len() - 1) as isize) as usize
            }
        };
        if self.selected_item_id.as_deref() == Some(ids[next].as_str()) {
            return;
        }
        self.selected_item_id = Some(ids[next].clone());
        self.scroll_to_selected_item();
        cx.notify();
    }

    pub(super) fn scroll_to_selected_item(&self) {
        let Some(selected) = self.selected_item_id.as_deref() else {
            return;
        };
        let index = match self.media_mode {
            MediaMode::All => self.all_items.iter().position(|i| i.id == selected),
            MediaMode::Themes => self.theme_entries.iter().position(|e| e.id == selected),
            mode => self
                .visible_media_entries(mode)
                .iter()
                .position(|e| e.id() == selected),
        };
        if let Some(index) = index {
            self.library_scroll
                .scroll_to_item(index / self.current_columns(), ScrollStrategy::Nearest);
        }
    }

    pub(super) fn theme_selection_status(&self) -> Option<String> {
        if self.multi_select {
            return Some(crate::tr!("theme_panel.selected_count"; count = self.checked_ids.len()));
        }
        let selected_id = self.selected_item_id.as_deref()?;
        let name = match self.selected_mode() {
            MediaMode::Themes => self
                .theme_entries
                .iter()
                .find(|entry| entry.id == selected_id)
                .map(|entry| entry.name.clone()),
            mode => self
                .media_snapshot
                .entries(mode)
                .iter()
                .find(|entry| entry.id() == selected_id)
                .map(|entry| entry.name.clone()),
        }?;
        Some(crate::tr!("theme_panel.selected"; name = name))
    }

    fn selected_theme_entry(&self) -> Option<&ThemeEntry> {
        let id = self.selected_item_id.as_deref()?;
        self.theme_entries.iter().find(|entry| entry.id == id)
    }

    fn selected_media_entry(&self, mode: MediaMode) -> Option<&MediaEntry> {
        let id = self.selected_item_id.as_deref()?;
        self.media_snapshot
            .entries(mode)
            .iter()
            .find(|entry| entry.id() == id)
    }

    fn selected_source_for_apply(&self) -> Option<AntigravityThemeSource> {
        let caps = self.theme_capabilities();
        match self.selected_mode() {
            MediaMode::Themes => self.selected_theme_entry().map(theme_entry_source),
            mode => self
                .selected_media_entry(mode)
                .filter(|entry| caps.can_apply_media(entry, mode))
                .map(|entry| media_entry_source(entry, mode)),
        }
    }

    fn apply_selected_item(&mut self, cx: &mut Context<Self>) {
        if let Some(source) = self.selected_source_for_apply() {
            self.apply_theme_source(source, cx);
        }
    }

    fn preview_theme_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(theme) = self.theme_entries.iter().find(|t| t.id == id).cloned() else {
            return;
        };
        if let Some(codex) = self.codex.upgrade() {
            codex.update(cx, |codex, cx| codex.preview_theme_entry(&theme, cx));
        }
    }

    fn preview_media_by_id(&mut self, mode: MediaMode, id: &str, cx: &mut Context<Self>) {
        let Some(entry) = self
            .media_snapshot
            .entries(mode)
            .iter()
            .find(|e| e.id() == id)
            .cloned()
        else {
            return;
        };
        if let Some(codex) = self.codex.upgrade() {
            codex.update(cx, |codex, cx| codex.preview_media_entry(&entry, mode, cx));
        }
    }

    fn edit_theme_by_id(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_unified_theme_editor(id, window, cx);
    }

    fn import_theme_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        if let Some(codex) = self.codex.upgrade() {
            codex.update(cx, |codex, cx| codex.import_theme(window, cx));
        }
    }

    fn import_media_dialog(&mut self, mode: MediaMode, cx: &mut Context<Self>) {
        if self.operation_pending()
            || self.library_loading
            || !matches!(mode, MediaMode::Images | MediaMode::Videos)
        {
            return;
        }
        self.prompt_open = true;
        let owner = cx.entity().downgrade();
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
                                    this.import_media_paths(mode, paths, cx);
                                }
                            }
                            Ok(Ok(None)) => {}
                            Ok(Err(error)) => this.report_shell_error(
                                crate::tr!(
                                    "theme_controls.could_not_select_theme_files";
                                    error = format!("{:#}", error)
                                ),
                                cx,
                            ),
                            Err(_) => this.report_shell_error(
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

    fn import_media_paths(&mut self, mode: MediaMode, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.library_loading || paths.is_empty() {
            return;
        }
        if mode == MediaMode::Images {
            self.image_source_filter = None;
        } else {
            self.video_source_filter = None;
        }
        let (_, image_dir, video_dir, _) = self.library_directories(cx);
        let configured = if mode == MediaMode::Images {
            image_dir
        } else {
            video_dir
        };
        self.library_loading = true;
        self.message.clear();
        self.is_error = false;
        let job = cx.background_spawn(async move {
            media_library::import::import_files(mode, &configured, &paths)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.library_loading = false;
                match result {
                    Ok(summary) => {
                        this.message = summary;
                        this.is_error = false;
                        if let Some(codex) = this.codex.upgrade() {
                            codex.update(cx, |codex, cx| codex.notify_external_media_change(cx));
                        }
                    }
                    Err(error) => {
                        this.message = format!("{error:#}");
                        this.is_error = true;
                    }
                }
                this.refresh_libraries(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn open_theme_gallery(&mut self, cx: &mut Context<Self>) {
        if let Some(codex) = self.codex.upgrade() {
            codex.update(cx, |codex, cx| codex.open_theme_gallery(cx));
        }
    }

    fn import_dropped_files(
        &mut self,
        files: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() {
            return;
        }
        let paths = files.paths().to_vec();
        if paths.is_empty() {
            return;
        }
        match self.media_mode {
            MediaMode::Themes => {
                if let Some(codex) = self.codex.upgrade() {
                    codex.update(cx, |codex, cx| codex.import_theme_paths(paths, window, cx));
                }
            }
            mode @ (MediaMode::Images | MediaMode::Videos) => {
                self.import_media_paths(mode, paths, cx);
            }
            MediaMode::All | MediaMode::WallpaperEngine => {}
        }
    }

    fn open_framing_for_media(
        &mut self,
        mode: MediaMode,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() {
            return;
        }
        let caps = self.theme_capabilities();
        let Some(entry) = self
            .media_snapshot
            .entries(mode)
            .iter()
            .find(|e| e.id() == id && caps.can_apply_media(e, mode))
            .cloned()
        else {
            return;
        };
        let Some(style_id) = crate::media_library::theme_document::media_style_id(&entry, mode)
        else {
            return;
        };
        self.open_unified_theme_editor(style_id, window, cx);
    }

    fn manage_shared_sources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() || self.media_mode == MediaMode::Themes {
            return;
        }
        let mode = self.media_mode;
        if let Some(codex) = self.codex.upgrade() {
            codex.update(cx, |codex, cx| {
                codex.manage_media_sources_for(mode, window, cx)
            });
        }
    }

    fn open_wallpaper_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() {
            return;
        }
        if let Some(codex) = self.codex.upgrade() {
            codex.update(cx, |codex, cx| codex.open_wallpaper_engine(window, cx));
        }
    }

    fn delete_targets(&self) -> Vec<String> {
        if matches!(
            self.selected_mode(),
            MediaMode::All | MediaMode::WallpaperEngine
        ) {
            return Vec::new();
        }
        if self.multi_select {
            self.checked_ids.iter().cloned().collect()
        } else {
            self.selected_item_id.iter().cloned().collect()
        }
    }

    fn confirm_delete_items(
        &mut self,
        targets: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending()
            || targets.is_empty()
            || self.media_mode == MediaMode::WallpaperEngine
        {
            return;
        }
        let mode = self.mode_for_id(&targets[0]);
        if matches!(mode, MediaMode::All | MediaMode::WallpaperEngine) {
            return;
        }
        let count = targets.len();
        let title = if count == 1 {
            crate::tr!("view.delete_2").to_owned()
        } else {
            crate::tr!("view.delete"; arg0 = count)
        };
        let detail = if count == 1 {
            targets[0].clone()
        } else {
            crate::tr!("theme_panel.selected_count"; count = count)
        };
        self.prompt_open = true;
        let view = cx.entity();
        let origin = Some(window.window_handle());
        cx.notify();
        cx.defer(move |cx| {
            let prompt =
                crate::platform::native_prompt::confirm(title.clone(), detail, title, origin, cx);
            cx.spawn(async move |cx| {
                let confirmed = matches!(prompt.await, Ok(true));
                cx.update(|cx| {
                    view.update(cx, |this, cx| {
                        this.prompt_open = false;
                        if confirmed {
                            this.execute_delete_items(mode, targets, cx);
                        } else {
                            cx.notify();
                        }
                    });
                });
            })
            .detach();
        });
    }

    fn execute_delete_items(
        &mut self,
        mode: MediaMode,
        targets: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(media_path) = self.media_library_path.clone() else {
            return;
        };
        let (theme_dir, image_dir, video_dir, _) = self.library_directories(cx);
        let paths: Vec<PathBuf> = targets.iter().map(PathBuf::from).collect();
        let job = cx.background_spawn(async move {
            match mode {
                MediaMode::Themes => {
                    let primary = theme_catalog::directory(&theme_dir)?;
                    let mut roots = vec![fs::canonicalize(&primary).unwrap_or(primary.clone())];
                    roots.extend(
                        media_library::paths::compatibility_roots("Themes", &primary)
                            .into_iter()
                            .filter_map(|p| fs::canonicalize(p).ok()),
                    );
                    let mut validated = Vec::with_capacity(paths.len());
                    for path in paths {
                        let canonical = fs::canonicalize(&path)?;
                        ensure!(
                            roots
                                .iter()
                                .any(|root| canonical.starts_with(root) && canonical != *root),
                            "Theme path is outside configured theme directories"
                        );
                        validated.push(canonical);
                    }
                    for dir in &validated {
                        fs::remove_dir_all(dir)?;
                    }
                    Ok::<usize, anyhow::Error>(validated.len())
                }
                MediaMode::Images | MediaMode::Videos => {
                    let configured = if mode == MediaMode::Images {
                        image_dir
                    } else {
                        video_dir
                    };
                    let library = MediaLibrary::new(media_path);
                    let validated = library.deletion_paths(mode, &configured, &paths)?;
                    for file in &validated {
                        fs::remove_file(file)?;
                    }
                    let _ = library.forget_styles(&validated);
                    Ok(validated.len())
                }
                MediaMode::All | MediaMode::WallpaperEngine => Ok(0),
            }
        });

        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(deleted) => {
                    for id in &targets {
                        this.checked_ids.remove(id);
                        if this.selected_item_id.as_deref() == Some(id.as_str()) {
                            this.selected_item_id = None;
                        }
                        if this
                            .theme_state
                            .selected
                            .as_ref()
                            .is_some_and(|src| src.id() == *id)
                        {
                            this.theme_state.selected = None;
                            this.persist_and_sync_theme(cx);
                        }
                    }
                    this.multi_select = false;
                    this.checked_ids.clear();
                    this.message = crate::tr!("view.delete"; arg0 = deleted);
                    this.is_error = false;
                    if let Some(codex) = this.codex.upgrade() {
                        codex.update(cx, |codex, cx| match mode {
                            MediaMode::Themes => codex.notify_external_theme_edit(None, true, cx),
                            MediaMode::Images | MediaMode::Videos => {
                                codex.notify_external_media_change(cx);
                            }
                            MediaMode::All | MediaMode::WallpaperEngine => {}
                        });
                    }
                    this.refresh_libraries(cx);
                }
                Err(error) => {
                    this.message = format!("{error:#}");
                    this.is_error = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle_checked(&mut self, id: &str, cx: &mut Context<Self>) {
        self.selected_item_id = Some(id.to_owned());
        if !self.checked_ids.remove(id) {
            self.checked_ids.insert(id.to_owned());
        }
        cx.notify();
    }

    fn select_all_visible(&mut self, cx: &mut Context<Self>) {
        if matches!(self.media_mode, MediaMode::All | MediaMode::WallpaperEngine) {
            return;
        }
        self.multi_select = true;
        self.checked_ids = match self.media_mode {
            MediaMode::Themes => self.theme_entries.iter().map(|t| t.id.clone()).collect(),
            mode => self
                .visible_media_entries(mode)
                .into_iter()
                .map(|e| e.id())
                .collect(),
        };
        cx.notify();
    }

    fn open_current_library_folder(&mut self, cx: &mut Context<Self>) {
        let (theme_dir, image_dir, video_dir, we_dir) = self.library_directories(cx);
        let target: Option<PathBuf> = match self.media_mode {
            MediaMode::All => None,
            MediaMode::Themes => theme_catalog::directory(&theme_dir).ok(),
            MediaMode::Images => {
                media_library::default_directory(MediaMode::Images, &image_dir).ok()
            }
            MediaMode::Videos => {
                media_library::default_directory(MediaMode::Videos, &video_dir).ok()
            }
            MediaMode::WallpaperEngine => {
                if !we_dir.trim().is_empty() {
                    Some(PathBuf::from(we_dir.trim().trim_matches('"')))
                } else {
                    self.media_snapshot
                        .default_sources(MediaMode::WallpaperEngine)
                        .first()
                        .cloned()
                        .or_else(|| {
                            self.media_snapshot
                                .sources(MediaMode::WallpaperEngine)
                                .first()
                                .cloned()
                        })
                }
            }
        };
        if let Some(path) = target {
            if !path.exists()
                && matches!(
                    self.media_mode,
                    MediaMode::Themes | MediaMode::Images | MediaMode::Videos
                )
            {
                let _ = fs::create_dir_all(&path);
            }
            cx.defer(move |cx| cx.reveal_path(&path));
        }
    }

    fn grid_observer(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let view = cx.entity().downgrade();
        move |bounds, window, cx| {
            let Some(bounds) = bounds.first() else { return };
            let Some(owner) = view.upgrade() else { return };
            let width_rem = bounds.size.width / window.rem_size();
            let inline_effects = width_rem >= INLINE_EFFECTS_MIN_REM;
            let state = owner.read(cx);
            let columns = grid_columns(width_rem, state.theme_view.grid_width());
            if (state.last_viewport_width_rem - width_rem).abs() < 0.05
                && state.grid_columns == columns
                && state.inline_effects == inline_effects
            {
                return;
            }
            let view = view.clone();
            cx.defer(move |cx| {
                let _ = view.update(cx, |this, cx| {
                    let first_layout = this.last_viewport_width_rem == 0.0;
                    this.last_viewport_width_rem = width_rem;
                    let columns = grid_columns(width_rem, this.theme_view.grid_width());
                    if this.inline_effects != inline_effects {
                        this.inline_effects = inline_effects;
                        cx.notify();
                    }
                    if this.grid_columns != columns || first_layout {
                        this.grid_columns = columns;
                        if this.theme_view.layout() == ThemeLayout::Grid || first_layout {
                            this.scroll_to_selected_item();
                            cx.notify();
                        }
                    }
                });
            });
        }
    }

    fn theme_context_menu(
        view: WeakEntity<AntigravityPanel>,
        id: String,
        active: bool,
        has_preview: bool,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        move |mut menu, _, cx| {
            let Some(owner) = view.upgrade() else {
                return menu;
            };
            let disabled = owner.read(cx).operation_pending();
            if has_preview {
                let id_preview = id.clone();
                let view_preview = view.clone();
                menu = menu.item(
                    PopupMenuItem::new(crate::tr!("media.preview"))
                        .icon(IconName::Eye)
                        .disabled(disabled)
                        .on_click(move |_, _, cx| {
                            let _ = view_preview.update(cx, |this, cx| {
                                this.preview_theme_by_id(&id_preview, cx);
                            });
                        }),
                );
            }
            let id_apply = id.clone();
            let view_apply = view.clone();
            menu = menu.item(
                PopupMenuItem::new(crate::tr!("media.apply"))
                    .icon(IconName::ArrowLeftRight)
                    .disabled(disabled || active)
                    .on_click(move |_, _, cx| {
                        let _ = view_apply.update(cx, |this, cx| {
                            if let Some(theme) = this
                                .theme_entries
                                .iter()
                                .find(|t| t.id == id_apply)
                                .cloned()
                            {
                                this.apply_theme_source(theme_entry_source(&theme), cx);
                            }
                        });
                    }),
            );
            let id_edit = id.clone();
            let view_edit = view.clone();
            menu = menu.item(
                PopupMenuItem::new(crate::tr!("theme_panel.edit"))
                    .icon(IconName::FilePen)
                    .disabled(disabled)
                    .on_click(move |_, window, cx| {
                        let _ = view_edit.update(cx, |this, cx| {
                            this.edit_theme_by_id(id_edit.clone(), window, cx);
                        });
                    }),
            );
            let folder_path = PathBuf::from(&id);
            menu = menu.item(
                PopupMenuItem::new(crate::tr!("media.open_folder"))
                    .icon(IconName::FolderOpen)
                    .disabled(disabled)
                    .on_click(move |_, _, cx| {
                        let path = folder_path.clone();
                        cx.defer(move |cx| cx.reveal_path(&path));
                    }),
            );
            let id_del = id.clone();
            let view_del = view.clone();
            menu = menu.separator().item(
                PopupMenuItem::new(crate::tr!("view.delete_2"))
                    .icon(IconName::Trash)
                    .disabled(disabled)
                    .on_click(move |_, window, cx| {
                        let _ = view_del.update(cx, |this, cx| {
                            let targets = if this.multi_select && this.checked_ids.contains(&id_del)
                            {
                                this.delete_targets()
                            } else {
                                vec![id_del.clone()]
                            };
                            this.confirm_delete_items(targets, window, cx);
                        });
                    }),
            );
            menu
        }
    }

    fn media_context_menu(
        view: WeakEntity<AntigravityPanel>,
        mode: MediaMode,
        entry: &MediaEntry,
        active: bool,
        supported: bool,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let id = entry.id();
        let path = entry.path.clone();
        let source = media_entry_source(entry, mode);
        let can_preview = entry.preview.is_some()
            || mode == MediaMode::Videos
            || (mode == MediaMode::WallpaperEngine && entry.can_adjust(mode));
        let can_delete = matches!(mode, MediaMode::Images | MediaMode::Videos);

        move |mut menu, _, cx| {
            let Some(owner) = view.upgrade() else {
                return menu;
            };
            let disabled = owner.read(cx).operation_pending();
            if can_preview {
                let id_preview = id.clone();
                let view_preview = view.clone();
                menu = menu.item(
                    PopupMenuItem::new(crate::tr!("media.preview"))
                        .icon(IconName::Eye)
                        .disabled(disabled)
                        .on_click(move |_, _, cx| {
                            let _ = view_preview.update(cx, |this, cx| {
                                this.preview_media_by_id(mode, &id_preview, cx);
                            });
                        }),
                );
            }
            let src_apply = source.clone();
            let view_apply = view.clone();
            menu = menu.item(
                PopupMenuItem::new(crate::tr!("media.apply"))
                    .icon(IconName::ArrowLeftRight)
                    .disabled(disabled || !supported || active)
                    .on_click(move |_, _, cx| {
                        let _ = view_apply.update(cx, |this, cx| {
                            this.apply_theme_source(src_apply.clone(), cx);
                        });
                    }),
            );
            if supported {
                let id_adjust = id.clone();
                let view_adjust = view.clone();
                menu = menu.item(
                    PopupMenuItem::new(crate::tr!("media.adjust"))
                        .icon(IconName::SlidersHorizontal)
                        .disabled(disabled)
                        .on_click(move |_, window, cx| {
                            let _ = view_adjust.update(cx, |this, cx| {
                                this.open_framing_for_media(mode, &id_adjust, window, cx);
                            });
                        }),
                );
            }
            let folder_path = path.clone();
            menu = menu.item(
                PopupMenuItem::new(crate::tr!("media.open_folder"))
                    .icon(IconName::FolderOpen)
                    .disabled(disabled)
                    .on_click(move |_, _, cx| {
                        let path = folder_path.clone();
                        cx.defer(move |cx| cx.reveal_path(&path));
                    }),
            );
            if can_delete {
                let id_del = id.clone();
                let view_del = view.clone();
                menu = menu.separator().item(
                    PopupMenuItem::new(crate::tr!("view.delete_2"))
                        .icon(IconName::Trash)
                        .disabled(disabled)
                        .on_click(move |_, window, cx| {
                            let _ = view_del.update(cx, |this, cx| {
                                let targets =
                                    if this.multi_select && this.checked_ids.contains(&id_del) {
                                        this.delete_targets()
                                    } else {
                                        vec![id_del.clone()]
                                    };
                                this.confirm_delete_items(targets, window, cx);
                            });
                        }),
                );
            }
            menu
        }
    }

    pub(super) fn render_themes_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let disabled = self.operation_pending();
        let snap = self.session.snapshot();
        let caps = self.theme_capabilities();

        let active_name = self.active_theme_name();
        let active_id = self.theme_state.selected.as_ref().map(|s| s.id());
        let active_is_video = self
            .theme_state
            .selected
            .as_ref()
            .is_some_and(AntigravityThemeSource::is_video);
        let active_has_playback = self
            .theme_state
            .selected
            .as_ref()
            .is_some_and(AntigravityThemeSource::has_playback_controls);
        let detected_external =
            matches!(snap.theme_state, ThemeRuntimeState::DetectedExternal { .. });
        let state_text = self.active_theme_status();

        let mode = self.media_mode;
        let all = mode == MediaMode::All;
        let action_mode = self.selected_mode();
        let mode_tabs = media_library::tabs::render(
            "antigravity-media-modes",
            self.theme_view.tabs,
            mode,
            {
                let panel = cx.entity().downgrade();
                move |next_mode, window, cx| {
                    let next = *next_mode;
                    let _ = panel.update(cx, |this, cx| {
                        if this.media_mode != next {
                            this.media_mode = next;
                            this.selected_item_id = None;
                            this.multi_select = false;
                            this.checked_ids.clear();
                            this.hovered_workshop_preview = None;
                            this.library_scroll = UniformListScrollHandle::new();
                            cx.notify();
                        }
                        window.focus(&this.theme_focus, cx);
                    });
                }
            },
            {
                let panel = cx.entity().downgrade();
                move |tabs, window, cx| {
                    let _ = panel.update(cx, |this, cx| {
                        this.theme_view.tabs = tabs;
                        if tabs.resolve(this.media_mode) != this.media_mode {
                            this.media_mode = MediaMode::All;
                            this.multi_select = false;
                            this.checked_ids.clear();
                            this.hovered_workshop_preview = None;
                            this.selected_item_id = None;
                            this.library_scroll = UniformListScrollHandle::new();
                        }
                        this.save_view_prefs(cx);
                        window.focus(&this.theme_focus, cx);
                        cx.notify();
                    });
                }
            },
        );

        let visible_media = if mode == MediaMode::Themes {
            Vec::new()
        } else {
            self.visible_media_entries(mode)
        };
        let count = if mode == MediaMode::All {
            self.all_items.len()
        } else if mode == MediaMode::Themes {
            self.theme_entries.len()
        } else {
            visible_media.len()
        };
        let count_heading = match mode {
            MediaMode::Themes => crate::tr!("theme_panel.themes"; count = count),
            other => format!("{} · {count}", other.label()),
        };

        let layout_controls = {
            let view = cx.entity().downgrade();
            chrome::render_layout_controls(
                "antigravity-theme-layout",
                "antigravity-layout-list",
                "antigravity-layout-grid",
                self.theme_view.layout(),
                &self.list_size_slider,
                &self.grid_size_slider,
                move |layout, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if this.theme_view.layout() == layout {
                            return;
                        }
                        this.theme_view.set_layout(layout);
                        this.library_scroll = UniformListScrollHandle::new();
                        this.save_view_prefs(cx);
                        this.scroll_to_selected_item();
                        cx.notify();
                    });
                },
            )
        };

        let panel_entity = cx.entity().downgrade();
        let current_order = self.theme_view.order();
        let can_multi_select = !all && mode != MediaMode::WallpaperEngine;

        let filter_dropdown: Option<AnyElement> = match mode {
            MediaMode::Images | MediaMode::Videos => {
                let current_filter = if mode == MediaMode::Images {
                    self.image_source_filter.clone()
                } else {
                    self.video_source_filter.clone()
                };
                let sources = self.media_snapshot.file_sources(mode).to_vec();
                let filter_label = current_filter
                    .as_deref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| crate::tr!("media.source_filter_all").to_owned());
                let view = cx.entity().downgrade();
                Some(
                    Button::new("antigravity-source-filter")
                        .outline()
                        .small()
                        .icon(IconName::ChevronDown)
                        .label(crate::tr!("media.source_filter"; folder = filter_label))
                        .disabled(disabled || sources.is_empty())
                        .dropdown_menu(move |mut menu, _, _| {
                            let v_all = view.clone();
                            menu = menu.item(
                                PopupMenuItem::new(crate::tr!("media.source_filter_all"))
                                    .checked(current_filter.is_none())
                                    .on_click(move |_, _, cx| {
                                        let _ = v_all.update(cx, |this, cx| {
                                            if mode == MediaMode::Images {
                                                this.image_source_filter = None;
                                            } else {
                                                this.video_source_filter = None;
                                            }
                                            this.library_scroll = UniformListScrollHandle::new();
                                            cx.notify();
                                        });
                                    }),
                            );
                            for root in sources.clone() {
                                let label = root
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| root.display().to_string());
                                let checked = current_filter.as_ref() == Some(&root);
                                let v_root = view.clone();
                                menu =
                                    menu.item(PopupMenuItem::new(label).checked(checked).on_click(
                                        move |_, _, cx| {
                                            let r = root.clone();
                                            let _ = v_root.update(cx, |this, cx| {
                                                if mode == MediaMode::Images {
                                                    this.image_source_filter = Some(r);
                                                } else {
                                                    this.video_source_filter = Some(r);
                                                }
                                                this.library_scroll =
                                                    UniformListScrollHandle::new();
                                                cx.notify();
                                            });
                                        },
                                    ));
                            }
                            menu
                        })
                        .into_any_element(),
                )
            }
            MediaMode::All | MediaMode::WallpaperEngine => {
                let (id, filter) = if all {
                    ("antigravity-all-filter", self.all_filter)
                } else {
                    ("antigravity-workshop-filter", self.workshop_filter)
                };
                let view = cx.entity().downgrade();
                Some(
                    filter
                        .dropdown(id, mode, disabled, move |choice, cx| {
                            let _ = view.update(cx, |this, cx| {
                                if this.media_mode != mode {
                                    return;
                                }
                                if all {
                                    this.all_filter = choice;
                                    this.rebuild_all_items();
                                } else {
                                    this.workshop_filter = choice;
                                }
                                this.selected_item_id = None;
                                this.hovered_workshop_preview = None;
                                this.library_scroll = UniformListScrollHandle::new();
                                cx.notify();
                            });
                        })
                        .into_any_element(),
                )
            }
            MediaMode::Themes => None,
        };

        let can_restore = self.has_active_theme() || detected_external;
        let selected_for_apply = self.selected_source_for_apply();
        let can_apply = !self.multi_select
            && selected_for_apply
                .as_ref()
                .is_some_and(|src| Some(src.id()) != active_id);
        let can_preview = !self.multi_select
            && match action_mode {
                MediaMode::Themes => self
                    .selected_theme_entry()
                    .is_some_and(|t| t.preview.is_some()),
                other => self.selected_media_entry(other).is_some_and(|e| {
                    e.preview.is_some()
                        || other == MediaMode::Videos
                        || (other == MediaMode::WallpaperEngine && e.can_adjust(other))
                }),
            };
        let can_edit_theme = caps.theme_editor
            && !self.multi_select
            && action_mode == MediaMode::Themes
            && self.selected_theme_entry().is_some();
        let can_adjust = !self.multi_select
            && action_mode != MediaMode::Themes
            && self
                .selected_media_entry(action_mode)
                .is_some_and(|e| caps.can_apply_media(e, action_mode));
        let delete_targets = self.delete_targets();
        let apply_label = match action_mode {
            MediaMode::Themes => crate::tr!("theme_panel.switch"),
            MediaMode::Images => crate::tr!("media.apply_image"),
            MediaMode::All | MediaMode::Videos | MediaMode::WallpaperEngine => {
                crate::tr!("media.apply_video")
            }
        };
        let effects_disabled = disabled || !self.has_active_theme();
        let effective_muted = self.theme_state.effects.effective_muted();
        let show_transport = all || matches!(mode, MediaMode::Videos | MediaMode::WallpaperEngine);
        let selected_is_video = self
            .selected_media_entry(mode)
            .is_some_and(|e| mode == MediaMode::Videos || e.kind == "video");
        let show_video_controls = all
            || mode == MediaMode::Videos
            || active_is_video
            || (!active_has_playback && selected_is_video);

        let library_viewport =
            self.render_library_viewport(mode, visible_media, active_id.as_deref(), disabled, cx);

        div()
            .id("antigravity-themes-tab")
            .test_support()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            // Top toolbar container matching Codex's responsive toolbar chrome
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .h_auto()
                    .max_h(relative(0.46))
                    .overflow_y_scrollbar()
                    .id("ag-theme-toolbar")
                    // Band 1: Current background, locate and library tabs
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .flex_shrink_0()
                            .gap_3()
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
                                            .id("antigravity-current-theme")
                                            .test_support()
                                            .font_semibold()
                                            .truncate()
                                            .child(
                                                crate::tr!("theme_panel.current"; name = active_name),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("antigravity-theme-status")
                                            .test_support()
                                            .text_xs()
                                            .truncate()
                                            .text_color(muted)
                                            .child(state_text),
                                    ),
                            )
                            .child({
                                let locate_view = cx.entity().downgrade();
                                let off_view = locate_view.clone();
                                chrome::render_active_theme_actions(
                                    "antigravity-locate-active-theme",
                                    "antigravity-theme-restore",
                                    disabled || !self.has_active_theme(),
                                    disabled || !can_restore,
                                    move |window, cx| {
                                        let _ = locate_view.update(cx, |this, cx| {
                                            this.locate_active_theme(window, cx)
                                        });
                                    },
                                    move |_, cx| {
                                        let _ =
                                            off_view.update(cx, |this, cx| this.clear_theme(cx));
                                    },
                                )
                            })
                            .child(mode_tabs),
                    )
                    // Band 2: Library count + Drop-hint info icon + Size slider + List/Grid + Multi-select + Sort + Filter + Import/Sources + Rebuild
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .flex_wrap()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .child(chrome::render_library_heading(
                                "ag-library",
                                count_heading,
                                mode,
                                cx,
                            ))
                            .children(can_multi_select.then(|| {
                                let toggle_view = cx.entity().downgrade();
                                let all_view = toggle_view.clone();
                                let clear_view = toggle_view.clone();
                                chrome::render_selection_controls(
                                    "ag-library",
                                    self.multi_select,
                                    self.checked_ids.len(),
                                    count,
                                    disabled,
                                    move |_, cx| {
                                        let _ = toggle_view.update(cx, |this, cx| {
                                            this.multi_select = !this.multi_select;
                                            this.checked_ids.clear();
                                            cx.notify();
                                        });
                                    },
                                    move |_, cx| {
                                        let _ =
                                            all_view.update(cx, |this, cx| this.select_all_visible(cx));
                                    },
                                    move |_, cx| {
                                        let _ = clear_view.update(cx, |this, cx| {
                                            this.checked_ids.clear();
                                            cx.notify();
                                        });
                                    },
                                )
                            }))
                            .child(layout_controls)
                            .child(
                                Button::new("antigravity-library-sort")
                                    .outline()
                                    .small()
                                    .icon(IconName::ChevronDown)
                                    .label(current_order.label())
                                    .accessibility_label(crate::tr!("theme_panel.sort"))
                                    .disabled(disabled)
                                    .dropdown_menu(move |mut menu, _, _| {
                                        for choice in LibraryOrder::ALL {
                                            let view = panel_entity.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(choice.label())
                                                    .checked(choice == current_order)
                                                    .on_click(move |_, _, cx| {
                                                        let _ = view.update(cx, |this, cx| {
                                                            this.set_sort_order(choice, cx);
                                                        });
                                                    }),
                                            );
                                        }
                                        menu
                                    }),
                            )
.children(filter_dropdown)
.children(can_multi_select.then(|| {
                                let import_view = cx.entity().downgrade();
                                chrome::render_import_button(
                                    "antigravity-import-item",
                                    mode,
                                    disabled,
                                    move |window, cx| {
                                        let _ = import_view.update(cx, |this, cx| {
                                            if mode == MediaMode::Themes {
                                                this.import_theme_dialog(window, cx);
                                            } else {
                                                this.import_media_dialog(mode, cx);
                                            }
                                        });
                                    },
                                )
                            }))
                            .children((mode == MediaMode::Themes).then(|| {
                                let gallery_view = cx.entity().downgrade();
                                chrome::render_download_themes_button(
                                    "antigravity-theme-gallery",
                                    disabled,
                                    move |_, cx| {
                                        let _ = gallery_view
                                            .update(cx, |this, cx| this.open_theme_gallery(cx));
                                    },
                                )
                            }))
                            .children((!all && mode != MediaMode::Themes).then(|| {
                                Button::new("antigravity-manage-sources")
                                    .outline()
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label(crate::tr!("media.sources"))
                                    .disabled(disabled)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.manage_shared_sources(window, cx);
                                    }))
                            }))
                            .children((mode == MediaMode::Themes).then(|| {
                                Button::new("antigravity-open-library-dir")
                                    .outline()
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .accessibility_label(crate::tr!(
                                        "antigravity.theme_open_library_folder"
                                    ))
                                    .tooltip(crate::tr!("antigravity.theme_open_library_folder"))
                                    .disabled(disabled)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_current_library_folder(cx);
                                    }))
                            }))
                            .children((mode == MediaMode::WallpaperEngine).then(|| {
                                let we_view = cx.entity().downgrade();
                                chrome::render_open_wallpaper_engine_button(
                                    "antigravity-open-wallpaper-engine",
                                    disabled,
                                    move |window, cx| {
                                        let _ = we_view.update(cx, |this, cx| {
                                            this.open_wallpaper_engine(window, cx);
                                        });
                                    },
                                )
                            })),
                    ),
            )
            // Band 3: Full-bleed responsive virtualized Grid / List viewport
            .child(library_viewport)
            // Band 4: Bottom Actions (with inline video transport) + Shared 5-slider Effects bar
            .child(
                div()
                    .v_flex()
                    .gap_2()
                    .flex_shrink_0()
                    .h_auto()
                    .max_h(relative(0.36))
                    .overflow_y_scrollbar()
                    .id("ag-theme-actions")
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(border)
                    .child({
let (can_previous,can_next)=if all {let (prev,next)=self.all_neighbors();(prev.is_some(),next.is_some())}else if show_transport{let (prev,next)=self.wallpaper_navigation_targets();(prev.is_some(),next.is_some())}else{(false,false)};
                        let current_playback = self
                            .playback_state
                            .as_ref()
                            .filter(|_| active_has_playback);
                        let paused = current_playback.is_some_and(|p| p.paused);
                        let toggle_disabled = disabled
                            || self.video_seeking
                            || self.video_progress_adjusting
                            || current_playback.is_none();
                        let prev_view = cx.entity().downgrade();
                        let toggle_view = prev_view.clone();
                        let next_view = prev_view.clone();
                        let mute_view = prev_view.clone();
                        let vol_step_view = prev_view.clone();
                        let speed_step_view = prev_view.clone();
                        let speed_drag_view = prev_view.clone();
                        let volume_wheel_enabled = !self.video_volume_adjusting && !disabled;
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new("antigravity-theme-apply")
                                    .primary()
                                    .icon(IconName::ArrowLeftRight)
                                    .label(crate::tr!("media.apply"))
                                    .tooltip(apply_label)
                                    .accessibility_label(apply_label)
                                    .disabled(disabled || !can_apply)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.apply_selected_item(cx);
                                    })),
                            )
                            .child(
                                Button::new("antigravity-theme-preview")
                                    .outline()
                                    .icon(IconName::Eye)
                                    .tooltip(crate::tr!("media.preview"))
                                    .accessibility_label(crate::tr!("media.preview"))
                                    .disabled(disabled || !can_preview)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(id) = this.selected_item_id.clone() {
                                            if action_mode == MediaMode::Themes {
                                                this.preview_theme_by_id(&id, cx);
                                            } else {
                                                this.preview_media_by_id(action_mode, &id, cx);
                                            }
                                        }
                                    })),
                            )
                            .children((action_mode == MediaMode::Themes && caps.theme_editor).then(|| {
                                Button::new("antigravity-theme-edit")
                                    .outline()
                                    .icon(IconName::FilePen)
                                    .tooltip(crate::tr!("theme_panel.edit"))
                                    .accessibility_label(crate::tr!("theme_panel.edit"))
                                    .disabled(disabled || !can_edit_theme)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(id) = this.selected_item_id.clone() {
                                            this.edit_theme_by_id(id, window, cx);
                                        }
                                    }))
                            }))
                            .children((action_mode != MediaMode::Themes).then(|| {
                                Button::new("antigravity-theme-adjust")
                                    .outline()
                                    .icon(IconName::SlidersHorizontal)
                                    .tooltip(crate::tr!("media.adjust"))
                                    .accessibility_label(crate::tr!("media.adjust"))
                                    .disabled(disabled || !can_adjust)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(id) = this.selected_item_id.clone() {
                                            this.open_framing_for_media(action_mode, &id, window, cx);
                                        }
                                    }))
                            }))
                            .children((all||can_multi_select).then(|| {
                                let del_targets = delete_targets.clone();
                                let delete_label = if self.multi_select {
                                    crate::tr!("view.delete"; arg0 = self.checked_ids.len())
                                } else {
                                    crate::tr!("view.delete_2").into()
                                };
                                Button::new("antigravity-theme-delete")
                                    .danger()
                                    .flex_shrink_0()
                                    .icon(IconName::Trash)
                                    .tooltip(delete_label.clone())
                                    .accessibility_label(delete_label)
                                    .disabled(disabled || del_targets.is_empty())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.confirm_delete_items(del_targets.clone(), window, cx);
                                    }))
                            }))
                            .child(div().h_4().w(px(1.)).bg(border))
                            .child({
                                let effect_step_view = cx.entity().downgrade();
                                chrome::render_effects_bar(
                                    "ag-eff",
                                    self.inline_effects,
                                    effects_disabled,
                                    EffectSliders {
                                        panel: &self.transparency_slider,
                                        wallpaper: &self.wallpaper_reveal_slider,
                                        composer: &self.composer_slider,
                                        composer_occluded: &self.composer_occluded_slider,
                                        blur: &self.blur_slider,
                                    },
                                    move |kind, delta, window, cx| {
                                        let _ = effect_step_view.update(cx, |this, cx| {
                                            this.step_theme_effect(kind, delta, window, cx);
                                        });
                                    },
                                    cx,
                                )
                            })
                            .child(div().flex_1())
                            .children(show_transport.then(|| {
                                transport::render_transport_nav(
                                    TransportNavProps {
                                        id_prefix: "ag-",
can_previous,can_next,
                                        paused,
                                        toggle_disabled,
                                    },
                                    move |_, cx| {
                                        let _ = prev_view.update(cx, |this, cx| {
                                            this.switch_adjacent_wallpaper(true, cx);
                                        });
                                    },
                                    move |_, cx| {
                                        let _ = toggle_view.update(cx, |this, cx| {
                                            this.toggle_active_video_playback(cx);
                                        });
                                    },
                                    move |_, cx| {
                                        let _ = next_view.update(cx, |this, cx| {
                                            this.switch_adjacent_wallpaper(false, cx);
                                        });
                                    },
                                )
                                .child(transport::render_volume_popover(
                                    VolumeControlProps {
                                        id_prefix: "ag-",
                                        trigger_id: None,
                                        slider: &self.video_volume_slider,
                                        focus: &self.video_volume_focus,
                                        anchor: Anchor::BottomCenter,
                                        muted: effective_muted,
                                        disabled,
                                        wheel_enabled: volume_wheel_enabled,
                                        compact: true,
                                        mute_label: None,
                                        unmute_label: None,
                                    },
                                    move |_, cx| {
                                        let _ = mute_view.update(cx, |this, cx| {
                                            this.toggle_video_muted(cx);
                                        });
                                    },
                                    move |step, debounce, window, cx| {
                                        let _ = vol_step_view.update(cx, |this, cx| {
                                            this.step_video_volume(step, debounce, window, cx);
                                        });
                                    },
                                    cx,
                                ))
                            }))
                            .children((show_transport && show_video_controls).then(|| {
                                transport::render_video_speed(
                                    SpeedControlProps {
                                        id: "ag-video-speed",
                                        slider: &self.video_speed_slider,
                                        focus: &self.video_speed_focus,
                                        disabled,
                                    },
                                    move |delta, window, cx| {
                                        let _ = speed_step_view.update(cx, |this, cx| {
                                            this.step_video_speed(delta, window, cx);
                                        });
                                    },
                                    move |adjusting, _, cx| {
                                        let _ = speed_drag_view.update(cx, |this, _| {
                                            this.video_speed_adjusting = adjusting;
                                        });
                                    },
                                    cx,
                                )
                            }))
                            .children((show_transport && show_video_controls).then(|| {
                                let seekable = current_playback.filter(|p| p.seekable);
                                transport::render_video_progress(
                                    ProgressBarProps {
                                        slider: &self.video_progress_slider,
                                        position: seekable.map_or(0., |p| p.position),
                                        duration: seekable.map(|p| p.duration),
                                        adjusting_or_seeking: self.video_progress_adjusting
                                            || self.video_seeking,
                                        disabled: disabled || self.video_seeking,
                                    },
                                    cx,
                                )
                            }))
                    }),
            )
    }

    fn render_library_viewport(
        &self,
        mode: MediaMode,
        visible_media: Vec<MediaEntry>,
        active_id: Option<&str>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = if mode == MediaMode::All {
            self.all_items.len()
        } else if mode == MediaMode::Themes {
            self.theme_entries.len()
        } else {
            visible_media.len()
        };
        let observer = self.grid_observer(cx);
        let can_drop_files =
            !disabled && mode != MediaMode::All && mode != MediaMode::WallpaperEngine;

        let body: AnyElement = if self.library_loading && !self.library_loaded {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(crate::tr!("antigravity.theme_loading_library"))
                .into_any_element()
        } else if count == 0 {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .px_6()
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            if mode == MediaMode::All && self.all_filter != TypeFilter::All {
                                crate::tr!("media.type_empty")
                            } else {
                                crate::tr!("antigravity.theme_empty_library")
                            },
                        ),
                )
                .children((mode != MediaMode::All).then(|| {
                    Button::new("antigravity-empty-open-dir")
                        .outline()
                        .small()
                        .icon(IconName::FolderOpen)
                        .label(crate::tr!("antigravity.theme_open_library_folder"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_current_library_folder(cx);
                        }))
                }))
                .into_any_element()
        } else {
            let layout = self.theme_view.layout();
            let layout_grid = layout == ThemeLayout::Grid;
            let columns = self.current_columns();
            let rows = count.div_ceil(columns);
            let size_key = usize::from(self.theme_view.size(layout));
            let list_id = (
                if layout_grid {
                    "ag-library-grid"
                } else {
                    "ag-library-list"
                },
                (mode as usize) * 10000 + size_key * 100 + columns,
            );
            let entity = cx.entity();
            let active_owned = active_id.map(str::to_owned);
            let media_arc = std::sync::Arc::new(visible_media);

            uniform_list(list_id, rows, move |range, _, cx| {
                let media_entries = std::sync::Arc::clone(&media_arc);
                entity.update(cx, |this, cx| {
                    range
                        .map(|row_ix| match mode {
                            MediaMode::All => this.render_all_row(
                                row_ix,
                                columns,
                                layout_grid,
                                active_owned.as_deref(),
                                disabled,
                                cx,
                            ),
                            MediaMode::Themes => {
                                if layout_grid {
                                    this.render_theme_grid_row(
                                        row_ix,
                                        columns,
                                        active_owned.as_deref(),
                                        disabled,
                                        cx,
                                    )
                                    .into_any_element()
                                } else {
                                    this.render_theme_list_row(
                                        row_ix,
                                        active_owned.as_deref(),
                                        disabled,
                                        cx,
                                    )
                                    .into_any_element()
                                }
                            }
                            other_mode => {
                                if layout_grid {
                                    this.render_media_grid_row(
                                        other_mode,
                                        &media_entries,
                                        row_ix,
                                        columns,
                                        active_owned.as_deref(),
                                        disabled,
                                        cx,
                                    )
                                    .into_any_element()
                                } else {
                                    this.render_media_list_row(
                                        other_mode,
                                        &media_entries,
                                        row_ix,
                                        active_owned.as_deref(),
                                        disabled,
                                        cx,
                                    )
                                    .into_any_element()
                                }
                            }
                        })
                        .collect()
                })
            })
            .track_scroll(&self.library_scroll)
            .w_full()
            .flex_1()
            .min_h_0()
            .into_any_element()
        };

        div()
            .on_children_prepainted(observer)
            .id("ag-library-drop-target")
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .relative()
            .track_focus(&self.theme_focus)
            .key_context("Themes")
            .can_drop(move |value, _, _| can_drop_files && value.is::<ExternalPaths>())
            .drag_over::<ExternalPaths>(move |style, _, _, cx| {
                if can_drop_files {
                    style.bg(cx.theme().muted)
                } else {
                    style
                }
            })
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                this.import_dropped_files(files, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousProfile, _, cx| {
                this.move_library_selection(-(this.current_columns() as isize), cx)
            }))
            .on_action(cx.listener(|this, _: &NextProfile, _, cx| {
                this.move_library_selection(this.current_columns() as isize, cx)
            }))
            .on_action(
                cx.listener(|this, _: &PreviousTheme, _, cx| this.move_library_selection(-1, cx)),
            )
            .on_action(cx.listener(|this, _: &NextTheme, _, cx| this.move_library_selection(1, cx)))
            .on_action(cx.listener(|this, _: &FirstTheme, _, cx| {
                this.move_library_selection(isize::MIN, cx)
            }))
            .on_action(
                cx.listener(|this, _: &LastTheme, _, cx| {
                    this.move_library_selection(isize::MAX, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &SwitchProfile, _, cx| {
                if !this.multi_select {
                    this.apply_selected_item(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DeleteThemes, window, cx| {
                this.confirm_delete_items(this.delete_targets(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAllThemes, _, cx| {
                this.select_all_visible(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleThemeSelection, _, cx| {
                if this.multi_select
                    && this.media_mode != MediaMode::WallpaperEngine
                    && let Some(id) = this.selected_item_id.clone()
                {
                    this.toggle_checked(&id, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &EditSelectedTheme, window, cx| {
                if this.multi_select {
                    return;
                }
                let Some(id) = this.selected_item_id.clone() else {
                    return;
                };
                match this.selected_mode() {
                    MediaMode::Themes => this.edit_theme_by_id(id, window, cx),
                    mode => {
                        let caps = this.theme_capabilities();
                        if this
                            .selected_media_entry(mode)
                            .is_some_and(|entry| caps.can_apply_media(entry, mode))
                        {
                            this.open_framing_for_media(mode, &id, window, cx);
                        }
                    }
                }
            }))
            .child(body)
            .child(Scrollbar::vertical(&self.library_scroll).viewport_from_layout())
            .into_any_element()
    }

    fn render_all_row(
        &self,
        row: usize,
        columns: usize,
        grid: bool,
        active: Option<&str>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = self.all_items.iter().skip(row * columns).take(columns);
        if !grid {
            let Some(item) = items.clone().next() else {
                return div().into_any_element();
            };
            return if item.mode == MediaMode::Themes {
                self.render_theme_list_row(item.index, active, disabled, cx)
                    .into_any_element()
            } else {
                self.render_media_list_row(
                    item.mode,
                    self.media_snapshot.entries(item.mode),
                    item.index,
                    active,
                    disabled,
                    cx,
                )
                .into_any_element()
            };
        }
        div()
            .grid()
            .grid_cols(columns as u16)
            .gap_2()
            .px_3()
            .py_1()
            .h(rems(self.theme_view.grid_height()))
            .w_full()
            .min_w_0()
            .children(items.map(|item| {
                if item.mode == MediaMode::Themes {
                    self.render_package_card(&self.theme_entries[item.index], active, disabled, cx)
                } else {
                    self.render_media_item(
                        item.mode,
                        &self.media_snapshot.entries(item.mode)[item.index],
                        active,
                        disabled,
                        true,
                        cx,
                    )
                    .into_any_element()
                }
            }))
            .into_any_element()
    }
    fn render_theme_grid_row(
        &self,
        row: usize,
        columns: usize,
        active_id: Option<&str>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let slice = &self.theme_entries[row * columns..];
        let row_key = slice[0].id.clone();
        div()
            .id(SharedString::from(format!("ag-theme-grid-row:{row_key}")))
            .grid()
            .grid_cols(columns as u16)
            .gap_2()
            .px_3()
            .py_1()
            .h(rems(self.theme_view.grid_height()))
            .w_full()
            .min_w_0()
            .children(
                slice
                    .iter()
                    .take(columns)
                    .map(|theme| self.render_package_card(theme, active_id, disabled, cx)),
            )
    }
    fn render_package_card(
        &self,
        theme: &ThemeEntry,
        active_id: Option<&str>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card_height = self.theme_view.grid_card_height();
        let id = theme.id.clone();
        let active = active_id == Some(id.as_str());
        let selected = if self.multi_select {
            self.checked_ids.contains(&id)
        } else {
            self.selected_item_id.as_deref() == Some(id.as_str())
        };
        let source = theme_entry_source(theme);
        let has_preview = theme.preview.is_some();
        let ctx_menu =
            Self::theme_context_menu(cx.entity().downgrade(), id.clone(), active, has_preview);
        let card = theme_items::card_button(
            theme,
            ThemeItemState {
                active,
                disabled,
                multi_select: self.multi_select,
                selected,
            },
            cx,
        )
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            window.focus(&this.theme_focus, cx);
            if this.multi_select {
                this.toggle_checked(&id, cx);
                return;
            }
            this.selected_item_id = Some(id.clone());
            if event.click_count() == 2 {
                this.apply_theme_source(source.clone(), cx);
            } else {
                cx.notify();
            }
        }))
        .context_menu(ctx_menu);
        div()
            .group(theme_items::FAVORITE_GROUP)
            .w_full()
            .min_w_0()
            .h(rems(card_height))
            .relative()
            .child(card)
            .child(self.render_favorite(&theme.id, &theme.name, true, cx))
            .into_any_element()
    }

    fn render_theme_list_row(
        &self,
        index: usize,
        active_id: Option<&str>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = &self.theme_entries[index];
        let id = theme.id.clone();
        let check_id = id.clone();
        let edit_id = id.clone();
        let reveal_path = PathBuf::from(&theme.id);
        let active = active_id == Some(id.as_str());
        let selected = if self.multi_select {
            self.checked_ids.contains(&id)
        } else {
            self.selected_item_id.as_deref() == Some(id.as_str())
        };
        let source = theme_entry_source(theme);
        let has_preview = theme.preview.is_some();
        let height = self.theme_view.list_height();
        let ctx_menu =
            Self::theme_context_menu(cx.entity().downgrade(), id.clone(), active, has_preview);

        div()
            .id(SharedString::from(format!("ag-theme-row:{id}")))
            .group(theme_items::FAVORITE_GROUP)
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .min_w_0()
            .px_3()
            .py_0p5()
            .h(rems(height + 0.25))
            .children(self.multi_select.then(|| {
                let checked = self.checked_ids.contains(&check_id);
                Checkbox::new(SharedString::from(format!("ag-check-theme:{index}")))
                    .checked(checked)
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_checked(&check_id, cx);
                    }))
            }))
            .child(
                theme_items::row_button(
                    theme,
                    ThemeItemState {
                        active,
                        disabled,
                        multi_select: self.multi_select,
                        selected,
                    },
                    height,
                    cx,
                )
                .on_click(cx.listener(
                    move |this, event: &ClickEvent, window, cx| {
                        window.focus(&this.theme_focus, cx);
                        if this.multi_select {
                            this.toggle_checked(&id, cx);
                            return;
                        }
                        this.selected_item_id = Some(id.clone());
                        if event.click_count() == 2 {
                            this.apply_theme_source(source.clone(), cx);
                        } else {
                            cx.notify();
                        }
                    },
                )),
            )
            .child(self.render_favorite(&theme.id, &theme.name, false, cx))
            .child(
                Button::new(SharedString::from(format!("ag-edit-theme:{index}")))
                    .ghost()
                    .icon(IconName::FilePen)
                    .accessibility_label(crate::tr!("theme_panel.edit"))
                    .tooltip(crate::tr!("theme_panel.edit"))
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_theme_by_id(edit_id.clone(), window, cx);
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("ag-reveal-theme:{index}")))
                    .ghost()
                    .icon(IconName::FolderOpen)
                    .accessibility_label(crate::tr!("antigravity.theme_reveal_item"))
                    .tooltip(crate::tr!("antigravity.theme_reveal_item"))
                    .disabled(disabled)
                    .on_click(move |_, _, cx| {
                        let path = reveal_path.clone();
                        cx.defer(move |cx| cx.reveal_path(&path));
                    }),
            )
            .context_menu(ctx_menu)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_media_item(
        &self,
        mode: MediaMode,
        entry: &MediaEntry,
        active_id: Option<&str>,
        disabled: bool,
        grid: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let caps = self.theme_capabilities();
        let id = entry.id();
        let check_id = id.clone();
        let supported = caps.can_apply_media(entry, mode);
        let active = active_id == Some(id.as_str());
        let selected = if self.multi_select {
            self.checked_ids.contains(&id)
        } else {
            self.selected_item_id.as_deref() == Some(id.as_str())
        };
        let source = media_entry_source(entry, mode);
        let height = if grid {
            self.theme_view.grid_card_height()
        } else {
            self.theme_view.list_height()
        };
        let is_workshop_gif = mode == MediaMode::WallpaperEngine
            && entry.preview.as_ref().is_some_and(|preview| {
                preview
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
            });
        let hover_only = self
            .codex
            .upgrade()
            .is_none_or(|c| c.read(cx).current_settings().wallpaper_preview_hover_only);
        let animate_gif = is_workshop_gif
            && (!hover_only || self.hovered_workshop_preview.as_ref() == Some(&entry.path));
        let hover_path = (is_workshop_gif && hover_only).then(|| entry.path.clone());
        let ctx_menu =
            Self::media_context_menu(cx.entity().downgrade(), mode, entry, active, supported);
        let row_id = SharedString::from(format!("ag-media-row:{}", entry.path.display()));
        let can_check = self.multi_select && mode != MediaMode::WallpaperEngine;

        let card = media_items::item_button(
            "ag-media",
            entry,
            MediaItemState {
                grid,
                height,
                active,
                selected,
                disabled,
                supported,
                animate_gif,
                unsupported_badge: caps.unsupported_media_badge,
                unsupported_hint: caps.unsupported_media_hint,
            },
            cx,
        )
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            window.focus(&this.theme_focus, cx);
            if this.multi_select && mode != MediaMode::WallpaperEngine {
                this.toggle_checked(&id, cx);
                return;
            }
            this.selected_item_id = Some(id.clone());
            if event.click_count() == 2 && supported {
                this.apply_theme_source(source.clone(), cx);
            } else {
                cx.notify();
            }
        }))
        .context_menu(ctx_menu);

        let checkbox_id = SharedString::from(format!("ag-check-media:{}", entry.path.display()));
        let make_checkbox = || {
            let cid = check_id.clone();
            Checkbox::new(checkbox_id.clone())
                .checked(self.checked_ids.contains(&check_id))
                .disabled(disabled)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_checked(&cid, cx);
                }))
        };

        div()
            .id(row_id)
            .group(theme_items::FAVORITE_GROUP)
            .relative()
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .min_w_0()
            .h(rems(height))
            .when_some(hover_path, |row, path| {
                row.on_hover(cx.listener(move |this, hovered, _, cx| {
                    if *hovered && this.hovered_workshop_preview.as_ref() != Some(&path) {
                        this.hovered_workshop_preview = Some(path.clone());
                        cx.notify();
                    } else if !*hovered && this.hovered_workshop_preview.as_ref() == Some(&path) {
                        this.hovered_workshop_preview = None;
                        cx.notify();
                    }
                }))
            })
            .children((can_check && !grid).then(make_checkbox))
            .child(card.flex_1())
            .child(self.render_favorite(&entry.id(), &entry.name, grid, cx))
            .children(
                (can_check && grid)
                    .then(|| div().absolute().top_2().left_2().child(make_checkbox())),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_media_grid_row(
        &self,
        mode: MediaMode,
        entries: &[MediaEntry],
        row: usize,
        columns: usize,
        active_id: Option<&str>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let slice = &entries[row * columns..];
        let row_key = slice[0].id();
        div()
            .id(SharedString::from(format!("ag-media-grid-row:{row_key}")))
            .grid()
            .grid_cols(columns as u16)
            .gap_2()
            .px_3()
            .py_1()
            .h(rems(self.theme_view.grid_height()))
            .w_full()
            .min_w_0()
            .children(slice.iter().take(columns).map(|entry| {
                self.render_media_item(mode, entry, active_id, disabled, true, cx)
                    .into_any_element()
            }))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_media_list_row(
        &self,
        mode: MediaMode,
        entries: &[MediaEntry],
        index: usize,
        active_id: Option<&str>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entry = &entries[index];
        let reveal_path = entry.path.clone();
        let height = self.theme_view.list_height();
        div()
            .id(SharedString::from(format!(
                "ag-media-row-wrap:{mode:?}:{index}"
            )))
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .min_w_0()
            .px_3()
            .py_0p5()
            .h(rems(height + 0.25))
            .child(self.render_media_item(mode, entry, active_id, disabled, false, cx))
            .child(
                Button::new(SharedString::from(format!(
                    "ag-reveal-media:{mode:?}:{index}"
                )))
                .ghost()
                .icon(IconName::FolderOpen)
                .accessibility_label(crate::tr!("antigravity.theme_reveal_item"))
                .tooltip(crate::tr!("antigravity.theme_reveal_item"))
                .disabled(disabled)
                .on_click(move |_, _, cx| {
                    let path = reveal_path.clone();
                    cx.defer(move |cx| cx.reveal_path(&path));
                }),
            )
    }
}

fn theme_entry_source(entry: &ThemeEntry) -> AntigravityThemeSource {
    AntigravityThemeSource::ThemePackage {
        dir: PathBuf::from(&entry.id),
        name: entry.name.clone(),
    }
}

fn media_entry_source(entry: &MediaEntry, mode: MediaMode) -> AntigravityThemeSource {
    match mode {
        MediaMode::Images => AntigravityThemeSource::Image {
            path: entry.path.clone(),
            name: entry.name.clone(),
        },
        MediaMode::Videos => AntigravityThemeSource::Video {
            path: entry.path.clone(),
            name: entry.name.clone(),
        },
        MediaMode::WallpaperEngine => {
            if let Some(kind) = entry.live_kind(mode) {
                AntigravityThemeSource::WallpaperEngineLive {
                    project_dir: entry.path.clone(),
                    name: entry.name.clone(),
                    kind,
                }
            } else {
                AntigravityThemeSource::WallpaperEngineVideo {
                    project_dir: entry.path.clone(),
                    name: entry.name.clone(),
                }
            }
        }
        MediaMode::All => unreachable!("media must originate in a source library"),
        MediaMode::Themes => AntigravityThemeSource::ThemePackage {
            dir: entry.path.clone(),
            name: entry.name.clone(),
        },
    }
}
