use super::*;
use gpui_kit::base::Link;
use gpui_kit::component::{WindowExt, dialog::DialogButtonProps};

impl Switcher {
    pub(crate) fn theme_snapshot(&self) -> &ThemeSnapshot {
        &self.themes
    }

    pub(crate) fn theme_service(&self) -> ThemeService {
        self.theme_service.clone()
    }

    pub(crate) fn notify_external_theme_edit(
        &mut self,
        media_framing: Option<(PathBuf, crate::media_library::Framing)>,
        refresh_catalog: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some((path, framing)) = media_framing {
            self.theme_ui
                .media
                .snapshot
                .remember_framing(&path, framing);
        }
        if refresh_catalog {
            self.app_revision += 1;
            self.refresh_themes(cx);
        }
        cx.notify();
    }

    pub(crate) fn notify_external_media_change(&mut self, cx: &mut Context<Self>) {
        self.invalidate_media();
        self.refresh_media(cx);
        cx.notify();
    }

    pub(crate) fn can_toggle_global_mute(&self) -> bool {
        self.loaded && !self.operation_pending()
    }

    pub(crate) fn toggle_global_mute(&mut self, cx: &mut Context<Self>) {
        if self.can_toggle_global_mute() {
            self.run_with_origin(Operation::GlobalMuted(!self.themes.global_muted), None, cx);
        }
    }

    pub(crate) fn set_global_volume(&mut self, volume: u8, cx: &mut Context<Self>) {
        if self.can_toggle_global_mute() && volume <= 100 && volume != self.themes.global_volume {
            self.run_with_origin(Operation::GlobalVolume(volume), None, cx);
        }
    }

    pub(crate) fn select_theme_from_tray(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.loaded && !self.operation_pending() {
            self.run_with_origin(Operation::SelectTheme(id), None, cx);
        }
    }

    pub(super) fn refresh_themes(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || self.operation_pending() || self.checking_themes {
            return;
        }
        self.checking_themes = true;
        let directory = self.snapshot.settings.theme_directory.clone();
        let revision = self.app_revision;
        let service = self.theme_service.clone();
        let background_playback = self.snapshot.settings.background_playback;
        let wallpaper_performance = self.snapshot.settings.wallpaper_performance;
        let job = cx.background_spawn(async move {
            service.set_background_playback(background_playback)?;
            service.set_wallpaper_performance(wallpaper_performance)?;
            service.snapshot(&directory)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.checking_themes = false;
                if this.operation_pending() {
                    return;
                }
                if revision != this.app_revision {
                    this.refresh_themes(cx);
                    return;
                }
                match result {
                    Ok(snapshot) => {
                        this.accept_theme_snapshot(snapshot, revision, cx);
                    }
                    Err(error) => this.show_theme_error(crate::tr!("theme_controls.could_not_read_the_theme_directory"; error = format!("{:#}", error)), cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn show_theme_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.show_theme_error_with_recovery(message, false, cx);
    }

    pub(super) fn show_theme_error_with_recovery(
        &mut self,
        message: String,
        webview2: bool,
        cx: &mut Context<Self>,
    ) {
        self.message = message.clone();
        self.is_error = true;
        cx.notify();
        if self.last_theme_error.as_ref() == Some(&message) {
            return;
        }
        if self.prompt_open {
            self.pending_theme_error = Some((message, webview2));
            return;
        }
        let Some(origin) = crate::app::shell::main_window_handle(cx) else {
            self.pending_theme_error = Some((message, webview2));
            return;
        };
        self.prompt_open = true;
        self.last_theme_error = Some(message.clone());
        let owner = cx.entity().downgrade();
        cx.defer(move |cx| {
            let failed_owner = owner.clone();
            let failed_message = message.clone();
            // Tray commands may run after the main native window was closed.
            let origin = crate::app::shell::show_main(cx).unwrap_or(origin);
            if cx
                .update_window(origin, |_, window, cx| {
                    window.open_alert_dialog(cx, move |alert, _, cx| {
                        let owner = owner.clone();
                        let label = crate::tr!("media.webview2_download");
                        alert
                            .title(crate::tr!(
                                "theme_controls.could_not_complete_the_theme_operation"
                            ))
                            .description(message.clone())
                            .when(webview2, |alert| {
                                alert.child(
                                    Link::new("webview2-download")
                                        .href(crate::targets::codex::themes::WEBVIEW2_DOWNLOAD)
                                        .open_with(|url, _, _, cx| cx.open_url(url))
                                        .accessibility_label(label)
                                        .text_color(cx.theme().link)
                                        .text_decoration_1()
                                        .text_decoration_color(cx.theme().link)
                                        .cursor_pointer()
                                        .rounded_sm()
                                        .px_1()
                                        .py_1()
                                        .hover(|style| style.bg(cx.theme().muted))
                                        .focus_visible(|style| style.bg(cx.theme().muted))
                                        .child(label),
                                )
                            })
                            .button_props(
                                DialogButtonProps::default()
                                    .ok_text(crate::tr!("theme_controls.ok")),
                            )
                            .on_close(move |_, _, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    this.prompt_open = false;
                                    cx.notify();
                                });
                            })
                    });
                })
                .is_err()
            {
                let _ = failed_owner.update(cx, |this, cx| {
                    this.prompt_open = false;
                    this.last_theme_error = None;
                    this.pending_theme_error = Some((failed_message, webview2));
                    cx.notify();
                });
            }
        });
    }

    pub(crate) fn open_theme_gallery(&self, cx: &mut App) {
        cx.open_url("https://dreamskin.cc/gallery");
    }

    pub(crate) fn import_theme_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.operation_pending() || !self.loaded || paths.is_empty() {
            return;
        }
        self.run(Operation::ImportThemes(paths), window, cx);
    }

    pub(crate) fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation_pending() || !self.loaded {
            return;
        }
        self.prompt_open = true;
        let owner = cx.entity().downgrade();
        let origin = window.window_handle();
        cx.notify();
        cx.defer(move |cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some(crate::tr!("theme_controls.choose_zips_or_images").into()),
            });
            cx.spawn(async move |cx| {
                let result = receiver.await;
                cx.update(|cx| {
                    let _ =
                        owner.update(cx, |this, cx| {
                            this.prompt_open = false;
                            match result {
                                Ok(Ok(Some(paths))) => {
                                    if !paths.is_empty() {
                                        this.run_with_origin(
                                            Operation::ImportThemes(paths),
                                            Some(origin),
                                            cx,
                                        );
                                    }
                                }
                                Ok(Ok(None)) => {}
                                Ok(Err(error)) => this
                                    .show_theme_error(crate::tr!("theme_controls.could_not_select_theme_files"; error = format!("{:#}", error)), cx),
                                Err(_) => this
                                    .show_theme_error(crate::tr!("theme_controls.the_file_picker_returned_no_result_try_again").into(), cx),
                            }
                            cx.notify();
                        });
                });
            })
            .detach();
        });
    }
}

#[cfg(all(test, target_os = "windows"))]
#[path = "readme_capture.rs"]
mod readme_capture;

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use crate::targets::codex::profile_store::{Profile, Snapshot, Store};
    use crate::targets::codex::themes::{ThemeService, ThemeSnapshot};
    use crate::targets::codex::view::theme_list::ThemePanel;
    use crate::targets::codex::view::{MainPanel, ProfileOrder, Switcher};
    use gpui_kit::{
        AppContext, Bounds, UniformListScrollHandle, WindowBounds, WindowOptions, px, size,
    };
    use std::collections::BTreeSet;

    #[test]
    #[ignore = "opens the main panels with synthetic profiles and optional real library paths; no monitoring or CDP"]
    fn main_panels_visual_smoke() {
        let fixture = tempfile::tempdir().unwrap();
        let english = std::env::var("CODEX_SWITCH_PREVIEW_EN").is_ok();
        crate::app::i18n::set_language(if english {
            crate::app::i18n::Language::English
        } else {
            crate::app::i18n::Language::SimplifiedChinese
        });
        gpui_kit::application()
            .with_assets(crate::app::app_assets::AppAssets)
            .run(move |cx| {
                gpui_kit::init(cx);
                super::super::bind_keys(cx);
                let check_animation = std::env::var("CODEX_SWITCH_PREVIEW_ANIMATION_CHECK").is_ok();
                if check_animation {
                    use crate::app::animation::{AnimationEffects, apply};
                    let system = cx.reduce_motion();
                    for effects in [
                        AnimationEffects::Enabled,
                        AnimationEffects::Disabled,
                        AnimationEffects::System,
                        AnimationEffects::Disabled,
                        AnimationEffects::Enabled,
                        AnimationEffects::System,
                    ] {
                        apply(effects, cx);
                        let expected = match effects {
                            AnimationEffects::System => system,
                            AnimationEffects::Enabled => false,
                            AnimationEffects::Disabled => true,
                        };
                        assert_eq!(cx.reduce_motion(), expected, "{effects:?}");
                    }
                    println!("Animation overrides and restoring the system preference passed (system reduce_motion={system}).");
                }
                let narrow = std::env::var("CODEX_SWITCH_PREVIEW_NARROW").is_ok();
                let capture = std::env::var_os("CODEX_SWITCH_PREVIEW_PNG");
                let showcase = capture.is_some()
                    || std::env::var_os("CODEX_SWITCH_PREVIEW_THEMES_DIR").is_some()
                    || std::env::var_os("CODEX_SWITCH_PREVIEW_PROFILES").is_some();
                let (handle, workspace) = gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                            None,
                            if narrow {
                                size(px(640.), px(380.))
                            } else if showcase {
                                size(px(1000.), px(620.))
                            } else {
                                size(px(800.), px(480.))
                            },
                            cx,
                        ))),
                        window_min_size: Some(size(px(640.), px(380.))),
                        ..crate::app::window::window_chrome::options("Codex Switch layout preview (isolated)")
                    },
                    cx,
                    move |window, cx| {
                        window.on_window_should_close(cx, |_, cx| {
                            cx.quit();
                            true
                        });
                        let codex = cx.new(|cx| {
                            let root = fixture.path().to_path_buf();
                            let theme_ui = ThemePanel::new(Some(root.join("backups/theme-view.json")), cx);
                            let names = if english {
                                ["Work", "Personal", "Backup"]
                            } else {
                                ["工作配置", "个人配置", "备用配置"]
                            };
                            let profiles = names
                                .into_iter()
                                .enumerate()
                                .map(|(i, name)| Profile {
                                    key: name.into(),
                                    name: name.into(),
                                    time: "2026-12-05 00:00".into(),
                                    latest_stamp: Some(i as u128),
                                    version_count: 3,
                                    summary: crate::targets::codex::profile_store::Summary {
                                        provider: "OpenAI".into(),
                                        model: "gpt-5".into(),
                                    },
                                    problem: None,
                                    is_current: i == 0,
                                    is_dirty: false,
                                    versions: (0..3).map(|version| crate::targets::codex::profile_store::BackupVersion {
                                        id: (3 - version).to_string(),
                                        time: format!("2026-12-05 0{version}:00"),
                                        summary: crate::targets::codex::profile_store::Summary {
                                            provider: "OpenAI".into(),
                                            model: "gpt-5".into(),
                                        },
                                        problem: None,
                                        is_current: i == 0 && version == 0,
                                    }).collect(),
                                })
                                .collect();
                            Switcher {
                                other_profiles:None,
                                main_panel: if std::env::var("CODEX_SWITCH_PREVIEW_THEMES").is_ok()
                                {
                                    MainPanel::Themes
                                } else {
                                    MainPanel::Profiles
                                },
                                store: Store::new(root.clone()),
                                snapshot: Snapshot {
                                    profiles,
                                    settings: crate::persistence::settings::Settings {
                                        max_versions: if std::env::var("CODEX_SWITCH_PREVIEW_SETTINGS_INVALID").is_ok() { 0 } else { 10 },
                                        antigravity_localization_enabled: true,
                                        ..Default::default()
                                    },
                                    current_name: names[0].into(),
                                    has_config: true,
                                    has_auth: true,
                                    current: crate::targets::codex::profile_store::Summary {
                                        provider: "OpenAI".into(),
                                        model: "gpt-5".into(),
                                    },
                                    ..Default::default()
                                },
                                theme_service: ThemeService::new(
                                    root.join("theme-state.json"),
                                ),
                                themes: ThemeSnapshot {
                                    selected: Some("preview-theme".into()),
                                    ..Default::default()
                                },
                                theme_ui,
                                checking_themes: false,
                                last_theme_error: None,
                                pending_theme_error: None,
                                loaded: true,
                                busy: false,
                                video_apply: None,
                                selected: Some(names[1].into()),
                                profile_order: ProfileOrder::default(),
                                auxiliary_windows: Vec::new(),
                                #[cfg(any(windows, target_os = "macos"))]
                                preview: Default::default(),
                                app_statuses: Vec::new(),
                                app_error: String::new(),
                                checking_apps: false,
                                app_revision: 0,
                                _app_monitor: None,
                                prompt_open: false,
                                multi_select: false,
                                checked_profiles: BTreeSet::new(),
                                editor_window: None,
                                list_focus: cx.focus_handle().tab_stop(true),
                                theme_focus: cx.focus_handle().tab_stop(true),
                                scroll: UniformListScrollHandle::new(),
                                message: String::new(),
                                is_error: false,
                                updates: crate::app::update::UpdateChecker::default(),
                                pending_update_notice: None,
                                update_download: None,
                            }
                        });
                        cx.new(|cx| {
                            use crate::persistence::settings::{
                                AntigravityDefaultTab, StartupPage, StartupPreferences,
                            };
                            let antigravity_preview =
                                std::env::var("CODEX_SWITCH_PREVIEW_TARGET").as_deref() == Ok("antigravity");
                            crate::app::workspace::Workspace::new(
                                codex,
                                if antigravity_preview {
                                    StartupPreferences {
                                        startup_page: StartupPage::Antigravity,
                                        antigravity_default_tab: if std::env::var("CODEX_SWITCH_PREVIEW_AG_MODE").as_deref() == Ok("language") {
                                            AntigravityDefaultTab::Language
                                        } else {
                                            AntigravityDefaultTab::Themes
                                        },
                                        ..Default::default()
                                    }
                                } else {
                                    StartupPreferences::default()
                                },
                                cx,
                            )
                        })
                    },
                )
                .unwrap();
                let owner = workspace.read(cx).codex().clone();
                let antigravity = workspace.read(cx).antigravity().clone();
                cx.defer(move |cx| {
                    if check_animation {
                        cx.update_window(handle, |_, window, _| window.remove_window()).unwrap();
                        return;
                    }
                    cx.update_window(handle, |_, window, cx| {
                        window.activate_window();
                        cx.activate(true);
                    })
                    .unwrap();
                    if std::env::var_os("CODEX_SWITCH_PREVIEW_DROP_TEST").is_some() {
                        super::super::media_panel::drop_tests::verify_library_drops(owner, handle, cx);
                        return;
                    }
                    owner.update(cx, |this, cx| {
                        if let Ok(mode) = std::env::var("CODEX_SWITCH_PREVIEW_AUDIO") {
                            // Layout-only fixture: no renderer, media playback, or real settings.
                            this.main_panel = MainPanel::Themes;
                            this.themes.video_muted = false;
                            this.themes.video_volume = 100;
                            this.theme_ui.synced = true;
                            this.theme_ui.media.mode = if mode == "web" {
                                this.themes.selected = Some("wallpaper-engine-live-web:C:\\preview".into());
                                crate::media_library::MediaMode::WallpaperEngine
                            } else {
                                crate::media_library::MediaMode::Videos
                            };
                        }
                        if let Ok(directory) = std::env::var("CODEX_SWITCH_PREVIEW_THEMES_DIR") {
                            this.main_panel = MainPanel::Themes;
                            this.snapshot.settings.theme_directory = directory;
                            let snapshot = this.theme_service.snapshot(&this.snapshot.settings.theme_directory).unwrap();
                            this.accept_theme_snapshot(snapshot, this.app_revision, cx);
                        }
                        if let Ok(directory) = std::env::var("CODEX_SWITCH_PREVIEW_WORKSHOP_DIR") {
                            this.main_panel = MainPanel::Themes;
                            this.theme_ui.media.mode = crate::media_library::MediaMode::WallpaperEngine;
                            this.snapshot.settings.wallpaper_engine_directory = directory;
                            this.refresh_media(cx);
                        }
                        cx.notify();
                    });
                    if let Some(path) = capture {
                        super::readme_capture::save(owner, antigravity, handle, path.into(), cx);
                        return;
                    }
                    // Use production auxiliary views with synthetic owner data.
                    // This never starts the app monitor or theme injection worker.
                    if let Ok(kind) = std::env::var("CODEX_SWITCH_PREVIEW_MODAL") {
                        if kind == "check" {
                            super::super::auxiliary_window::tests::verify_native_lifecycle(workspace, handle, 0, cx);
                            return;
                        }
                        if kind == "settings" {
                            crate::app::settings_window::open_at(workspace, Some(handle), cx);
                            return;
                        }
                        use super::super::auxiliary_window::{WindowKind, open_auxiliary_window_at};
                        let kind = match kind.as_str() {
                            "history" => WindowKind::Versions(if english { "Personal" } else { "个人配置" }.into()),
                            "backup" => WindowKind::NewBackup,
                            "editor" => WindowKind::Editor,
                            _ => panic!("Unknown auxiliary preview: {kind}"),
                        };
                        open_auxiliary_window_at(owner, kind, Some(Default::default()), Some(handle), cx);
                    }
                });
            });
    }
}
