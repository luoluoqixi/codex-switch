//! Exercises production views with isolated theme state and the headless GPUI platform.
use super::{MainPanel, Switcher, ThemeService};
use crate::app::{settings_window::SettingsWindow, window::window_state, workspace::Workspace};
use crate::media_library::{MediaEntry, MediaMode, theme_catalog};
use crate::persistence::settings::{
    AntigravityDefaultTab, CodexDefaultTab, Settings, StartupPage, StartupPreferences,
};
use crate::targets::codex::profile_store::Store;
use gpui_kit::test::{TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{
    AppContext, Bounds, Entity, Pixels, Size, TestAppContext, WindowBounds, WindowOptions, px, size,
};
use std::path::Path;

fn options(dimensions: Size<Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            Default::default(),
            dimensions,
        ))),
        ..Default::default()
    }
}

pub(super) fn open_workspace(
    cx: &mut TestAppContext,
    fixture: &Path,
) -> (gpui_kit::AnyWindowHandle, Entity<Workspace>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        gpui_kit::open_window(options(window_state::default_size()), cx, |window, cx| {
            let codex = cx.new(|cx| {
                let mut codex = Switcher::with_theme_state(
                    Store::new(fixture.to_path_buf()),
                    MainPanel::Themes,
                    fixture.join("theme-view.json"),
                    ThemeService::new(fixture.join("theme-state.json")),
                    window,
                    cx,
                );
                codex.loaded = true;
                codex.theme_ui.media.mode = MediaMode::WallpaperEngine;
                codex.theme_ui.media.snapshot.wallpapers.push(MediaEntry {
                    path: fixture.join("video-wallpaper"),
                    name: "Video wallpaper".into(),
                    kind: "video".into(),
                    preview: None,
                    dimensions: Some((1280, 720)),
                    bytes: None,
                    modified: 0,
                    created: 0,
                });
                codex
            });
            cx.new(|cx| {
                Workspace::new(
                    codex,
                    StartupPreferences {
                        startup_page: StartupPage::Codex,
                        codex_default_tab: CodexDefaultTab::Themes,
                        antigravity_default_tab: AntigravityDefaultTab::Language,
                    },
                    cx,
                )
            })
        })
        .unwrap()
    })
}

#[gpui_kit::test]
fn rename_profile_dialog_edits_the_selected_folder(cx: &mut TestAppContext) {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = Store::new(root.to_owned());
    std::fs::write(root.join("config.toml"), "model = 'test'").unwrap();
    store.create_profile("Work").unwrap();
    store.create_profile("Personal").unwrap();
    let (handle, workspace) = open_workspace(cx, root);
    cx.update(super::bind_keys);
    let owner = cx.read(|cx| workspace.read(cx).codex().clone());
    cx.update_window(handle, |_, window, cx| {
        owner.update(cx, |codex, cx| {
            codex.main_panel = MainPanel::Profiles;
            codex.snapshot = store.load().unwrap();
            // Keep startup update and application checks out of this test.
            codex.updates.begin_startup(false);
            codex.checking_apps = true;
            codex.checking_themes = true;
            cx.notify();
        });
        window.render_frame(cx);
        window.click("profile:Work", cx);
        window.press("f2", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("rename-profile-name").value(), Some("Work"));
        assert_eq!(window.find("rename-profile").disabled(), Some(true));
        window.input("Discard", cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("rename-profile-name").is_none());
        assert!(root.join("backups/Work").is_dir());
        window.click("rename-selected-profile", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("Office", cx);
        assert_eq!(window.find("rename-profile-name").value(), Some("Office"));
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("rename-profile-name").is_none());
        assert_eq!(owner.read(cx).selected.as_deref(), Some("Office"));
        assert_eq!(owner.read(cx).snapshot.current_name, "Personal");
        assert!(root.join("backups/Office").is_dir());
        assert!(!root.join("backups/Work").exists());
        window.right_click("profile:Personal", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let rename = window
            .within("popup-menu")
            .find_by_label(crate::tr!("view.rename_profile"));
        let point = rename.bounds().center();
        window.pointer_down(point, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(point, gpui_kit::MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("rename-profile-name").value(), Some("Personal"));
        window.click("cancel-rename", cx);
        assert!(root.join("backups/Personal").is_dir());
    })
    .unwrap();
}

#[gpui_kit::test]
fn editor_tabs_keep_unsaved_drafts_separate(cx: &mut TestAppContext) {
    use super::auxiliary_window::{AuxiliaryWindow, WindowContent, WindowKind};
    let fixture = tempfile::tempdir().unwrap();
    let (_, workspace) = open_workspace(cx, fixture.path());
    let (handle, view) = cx.update(|cx| {
        let owner = workspace.read(cx).codex().clone();
        gpui_kit::open_window(options(size(px(560.), px(380.))), cx, |window, cx| {
            cx.new(|cx| {
                AuxiliaryWindow::new(
                    owner,
                    WindowKind::Editor,
                    Some(Default::default()),
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.within("config-files").click(1usize, cx);
        window.input("model = 'test'", cx);
        window.within("config-files").click(2usize, cx);
        assert!(view.read(cx).has_unsaved_config(cx));
        let WindowContent::Editor(editor) = &view.read(cx).content else {
            unreachable!()
        };
        assert_eq!(editor.current().state.read(cx).value().as_ref(), "{}");
        window.input(" ", cx);
        window.within("config-files").click(1usize, cx);
        let WindowContent::Editor(editor) = &view.read(cx).content else {
            unreachable!()
        };
        assert_eq!(
            editor.current().state.read(cx).value().as_ref(),
            "model = 'test'"
        );
        assert!(editor.documents[1].state.read(cx).value().contains(' '));
        assert!(!fixture.path().join("auth.json").exists());
    })
    .unwrap();
}

#[gpui_kit::test]
fn codex_all_switches_actions_and_locates_the_original_tab(cx: &mut TestAppContext) {
    let fixture = tempfile::tempdir().unwrap();
    let (handle, workspace) = open_workspace(cx, fixture.path());
    let theme = fixture.path().join("Themes/Sunset");
    std::fs::create_dir_all(&theme).unwrap();
    std::fs::write(theme.join("theme.json"), r#"{"name":"Sunset"}"#).unwrap();
    let entries = theme_catalog::scan_root(theme.parent().unwrap()).unwrap();
    let id = entries[0].id.clone();
    let owner = cx.read(|cx| workspace.read(cx).codex().clone());
    cx.update_window(handle, |_, window, cx| {
        owner.update(cx, |codex, cx| {
            codex.themes.themes = entries;
            codex
                .theme_ui
                .media
                .rebuild_all(&codex.themes.themes, &codex.theme_ui.view);
            codex.initialize_media_mode(cx);
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(owner.read(cx).theme_ui.media.mode, MediaMode::All);
        for key in [
            "import-media",
            "media-sources",
            "workshop-type-filter",
            "import-theme",
            "media-source-filter",
        ] {
            assert!(window.try_find(key).is_none());
        }
        assert!(window.find("theme-order").visible());
        assert!(window.find("all-type-filter").visible());
        let star = gpui_kit::SharedString::from(format!("favorite:{id}"));
        let before = owner.read(cx).theme_ui.media.all_id().map(str::to_owned);
        window.hover("theme-order", cx);
        assert!(!window.try_find(star.clone()).is_some_and(|s| s.visible()));
        window.hover(gpui_kit::SharedString::from(format!("theme-card:{id}")), cx);
        assert!(window.find(star.clone()).visible());
        window.click(star.clone(), cx);
        window.hover("theme-order", cx);
        assert!(window.find(star.clone()).visible());
        assert!(owner.read(cx).theme_ui.view.is_favorite(&id));
        assert_eq!(owner.read(cx).theme_ui.media.all_id(), before.as_deref());
        window.click(gpui_kit::SharedString::from(format!("theme-card:{id}")), cx);
        assert!(window.find("edit-selected-theme").visible());
        assert!(window.try_find("adjust-media").is_none());
        window.click(
            gpui_kit::SharedString::from(format!(
                "media:{}",
                fixture.path().join("video-wallpaper").display()
            )),
            cx,
        );
        assert!(window.find("adjust-media").visible());
        let video = fixture.path().join("video-wallpaper").display().to_string();
        window.click(
            gpui_kit::SharedString::from(format!("favorite:{video}")),
            cx,
        );
        assert!(owner.read(cx).theme_ui.view.is_favorite(&video));
        assert_eq!(window.find("delete-media").disabled(), Some(true));
        window.click("theme-layout-list", cx);
        assert!(
            window
                .find(gpui_kit::SharedString::from(format!("theme:{id}")))
                .visible()
        );
        owner.update(cx, |codex, cx| {
            codex.themes.selected = Some(id.clone());
            codex.theme_ui.view.applied_from_all = true;
            codex.theme_ui.media.mode = MediaMode::Themes;
            cx.notify();
        });
        window.render_frame(cx);
        window.click("locate-active-theme", cx);
        assert_eq!(owner.read(cx).theme_ui.media.all_id(), Some(id.as_str()));
        assert!(window.find("edit-selected-theme").visible());
        owner.update(cx, |codex, cx| {
            codex.theme_ui.view.applied_from_all = false;
            cx.notify();
        });
        window.render_frame(cx);
        window.click("locate-active-theme", cx);
        assert_eq!(owner.read(cx).theme_ui.media.mode, MediaMode::Themes);
        assert!(
            window
                .find_by_label(&crate::tr!("theme_panel.unfavorite"; name = "Sunset"))
                .visible()
        );
        window.click(star.clone(), cx);
        window.hover("theme-order", cx);
        assert!(!window.try_find(star.clone()).is_some_and(|s| s.visible()));
        window.hover(gpui_kit::SharedString::from(format!("theme:{id}")), cx);
        assert!(window.find(star).visible());
        assert!(!owner.read(cx).theme_ui.view.is_favorite(&id));
        window.click("library-tab-settings", cx);
        assert_eq!(window.find("tab-visible-all").disabled(), Some(true));
        window.click("tab-visible-themes", cx);
        window.click("tab-cancel", cx);
        assert_eq!(owner.read(cx).theme_ui.media.mode, MediaMode::Themes);
        window.click("library-tab-settings", cx);
        window.click("tab-visible-themes", cx);
        window.click("tab-up-videos", cx);
        window.click("tab-save", cx);
        assert_eq!(owner.read(cx).theme_ui.media.mode, MediaMode::All);
        let tabs = window.within("media-modes");
        assert!(tabs.try_find_by_label(MediaMode::Themes.label()).is_none());
        assert!(
            tabs.find_by_label(MediaMode::Videos.label())
                .bounds()
                .left()
                < tabs
                    .find_by_label(MediaMode::Images.label())
                    .bounds()
                    .left()
        );
        window.click("locate-active-theme", cx);
        assert_eq!(owner.read(cx).theme_ui.media.mode, MediaMode::All);
        assert!(window.find("edit-selected-theme").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn sidebar_keeps_its_controls_aligned_and_library_visible(cx: &mut TestAppContext) {
    let fixture = tempfile::tempdir().unwrap();
    let (handle, workspace) = open_workspace(cx, fixture.path());

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("toggle-sidebar").is_none());
        let codex_button = window.find("Codex").bounds();
        let antigravity_button = window.find("Antigravity").bounds();
        let settings = window.find("workspace-settings").bounds();
        let mute = window.find("wallpaper-mute").bounds();
        let button_size = window.rem_size() * 2.;
        let inset = window.rem_size() * 0.5;
        let sidebar = window.find("workspace-targets").bounds();
        assert_eq!(sidebar.size.width, button_size + inset * 2. + px(1.));
        assert_eq!(codex_button.left() - sidebar.left(), inset);
        assert_eq!(codex_button.top() - sidebar.top(), inset);
        assert_eq!(sidebar.bottom() - settings.bottom(), inset);
        for button in [codex_button, antigravity_button, mute, settings] {
            assert_eq!(button.size, size(button_size, button_size));
        }
        assert_eq!(codex_button.center().x, settings.center().x);
        assert_eq!(antigravity_button.center().x, settings.center().x);
        assert_eq!(mute.center().x, settings.center().x);
        assert!(mute.bottom() <= settings.top());
        let viewport = window.find("media-drop-target").bounds();
        assert!(viewport.size.height > px(140.), "{viewport:?}");
        let wallpaper = window.find_by_label("Video wallpaper");
        assert!(wallpaper.visible());
        window.click(
            gpui_kit::SharedString::from(format!(
                "media:{}",
                fixture.path().join("video-wallpaper").display()
            )),
            cx,
        );
        assert_eq!(
            workspace
                .read(cx)
                .codex()
                .read(cx)
                .theme_ui
                .media
                .selected()
                .unwrap()
                .name,
            "Video wallpaper",
        );
        window.click("Antigravity", cx);
        assert!(window.try_find("media-drop-target").is_none());
        assert_eq!(window.find("wallpaper-mute").bounds(), mute);
        assert_eq!(window.find("workspace-settings").bounds(), settings);
        window.click("Codex", cx);
        assert!(window.find("media-drop-target").bounds().size.height > px(140.));
        assert_eq!(window.find("Codex").bounds(), codex_button);
        assert_eq!(
            workspace.read(cx).codex().read(cx).theme_ui.media.mode,
            MediaMode::WallpaperEngine,
        );
    })
    .unwrap();

    let theme = fixture.path().join("Themes/Sunset");
    std::fs::create_dir_all(&theme).unwrap();
    std::fs::write(theme.join("theme.json"), r#"{"name":"Sunset"}"#).unwrap();
    let entries = theme_catalog::scan_root(theme.parent().unwrap()).unwrap();
    let theme_id = &entries[0].id;
    let row = gpui_kit::SharedString::from(format!("theme:{theme_id}"));
    let card = gpui_kit::SharedString::from(format!("theme-card:{theme_id}"));
    cx.simulate_window_resize(handle, window_state::minimum_size());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let media_header_path = window.find("locate-active-theme").path().to_vec();
        let media_tab_path = window.find_by_label(MediaMode::Images.label()).path().to_vec();
        assert!(window.find("media-drop-target").bounds().size.height >= px(40.));
        assert!(window.find_by_label("Video wallpaper").visible());
        workspace.read(cx).codex().clone().update(cx, |codex, cx| {
            codex.theme_ui.media.mode = MediaMode::Themes;
            codex.themes.themes = entries;
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(
            window.find("locate-active-theme").path(),
            media_header_path.as_slice(),
            "library header must keep the exact same ElementId ancestry across modes"
        );
        assert_eq!(
            window.find_by_label(MediaMode::Images.label()).path(),
            media_tab_path.as_slice(),
            "TabBar must keep the exact same ElementId ancestry across modes to preserve transition animations"
        );
        assert!(window.find("theme-drop-target").bounds().size.height >= px(40.));
// At minimum height the toolbar can clip the second row, depending on locale.
if window.find("theme-layout-list").bounds().center().y >= window.find("theme-drop-target").bounds().top() {
    window.scroll("locate-active-theme", gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-36.))), cx);
    window.render_frame(cx);
}
        window.click("theme-layout-list", cx);
assert_eq!(workspace.read(cx).codex().read(cx).theme_ui.view.layout(), crate::media_library::ui::view_prefs::ThemeLayout::List, "layout button {:?}",window.find("theme-layout-list").bounds());
        assert_eq!(window.find("switch-theme").disabled(), Some(true));
        assert!(window.find(row.clone()).visible());
        window.click(row, cx);
        assert_ne!(window.find("switch-theme").disabled(), Some(true));
        window.click("theme-layout-grid", cx);
        assert!(window.find(card).visible());
        assert_ne!(window.find("switch-theme").disabled(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_about_tab_shows_version_links_and_update_action(cx: &mut TestAppContext) {
    let fixture = tempfile::tempdir().unwrap();
    let (_, workspace) = open_workspace(cx, fixture.path());
    let handle = cx.update(|cx| {
        gpui_kit::open_window(options(size(px(600.), px(520.))), cx, |window, cx| {
            cx.new(|cx| SettingsWindow::new(workspace.clone(), Settings::default(), window, cx))
        })
        .unwrap()
        .0
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("check-for-updates").is_none());
        window.click("more", cx);
        let about = window
            .find_all_by_label(crate::tr!("settings_window.tab_about"))
            .into_iter()
            .find(|item| item.role() == Some(gpui_kit::Role::MenuItem) && item.visible())
            .expect("About tab in the settings overflow menu");
        window.pointer_down(about.bounds().center(), gpui_kit::MouseButton::Left, cx);
        window.pointer_up(about.bounds().center(), gpui_kit::MouseButton::Left, cx);
        assert!(window.find("check-for-updates").visible());
        assert!(window.find("about-version").visible());
        assert!(window.find("about-repository").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn sidebar_mute_reflects_bootstrap_and_persisted_changes(cx: &mut TestAppContext) {
    let fixture = tempfile::tempdir().unwrap();
    let (handle, workspace) = open_workspace(cx, fixture.path());
    let codex = cx.read(|cx| workspace.read(cx).codex().clone());
    cx.update(|cx| {
        codex.update(cx, |codex, cx| {
            codex.loaded = false;
            cx.notify();
        })
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("wallpaper-mute").disabled(), Some(true));
        codex.update(cx, |codex, cx| {
            codex.loaded = true;
            cx.notify();
        });
        window.render_frame(cx);
        assert_ne!(window.find("wallpaper-mute").disabled(), Some(true));
        assert!(window.find("media-drop-target").visible());
        window.click("Antigravity", cx);
        assert!(window.try_find("media-drop-target").is_none());
    })
    .unwrap();
    for muted in [true, false] {
        cx.update_window(handle, |_, window, cx| {
            window.click("wallpaper-mute", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let button = window.find("wallpaper-mute");
            assert_ne!(button.selected(), Some(true));
            let saved = std::fs::read(fixture.path().join("theme-state.json")).unwrap();
            let state: serde_json::Value = serde_json::from_slice(&saved).unwrap();
            assert_eq!(state["effects"]["globalMuted"], muted);
            assert_eq!(
                button.label(),
                Some(if muted {
                    crate::tr!("workspace.unmute_wallpapers")
                } else {
                    crate::tr!("workspace.mute_wallpapers")
                })
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn antigravity_pending_operation_locks_workspace_controls_and_receives_shell_errors(
    cx: &mut TestAppContext,
) {
    let fixture = tempfile::tempdir().unwrap();
    let (handle, workspace) = open_workspace(cx, fixture.path());
    let antigravity = cx.read(|cx| workspace.read(cx).antigravity().clone());

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("Antigravity", cx);
        assert!(window.find("antigravity-panel").visible());
        assert!(window.find("antigravity-status").visible());
        assert!(window.find("refresh-antigravity").visible());
        assert!(window.find("open-antigravity-installation").visible());
        assert!(
            window
                .find_by_label(crate::tr!("antigravity.tab_language"))
                .visible()
        );
        assert!(
            window
                .find_by_label(crate::tr!("antigravity.tab_themes"))
                .visible()
        );
        assert_ne!(window.find("Codex").disabled(), Some(true));
        assert_ne!(window.find("workspace-settings").disabled(), Some(true));
        assert_ne!(window.find("wallpaper-mute").disabled(), Some(true));

        antigravity.update(cx, |panel, cx| {
            panel.set_operation_pending_for_test(true, cx);
        });
        window.render_frame(cx);
        assert!(workspace.read(cx).any_operation_pending(cx));
        assert_eq!(window.find("Codex").disabled(), Some(true));
        assert_eq!(window.find("Antigravity").disabled(), Some(true));
        assert_eq!(window.find("workspace-settings").disabled(), Some(true));
        assert_eq!(window.find("wallpaper-mute").disabled(), Some(true));

        Workspace::report_shell_error(&workspace, "shell failure".into(), cx);
        window.render_frame(cx);
        assert!(window.find("antigravity-shell-error").visible());

        antigravity.update(cx, |panel, cx| {
            panel.set_operation_pending_for_test(false, cx);
        });
        window.render_frame(cx);
        assert!(!workspace.read(cx).any_operation_pending(cx));
        assert_ne!(window.find("Codex").disabled(), Some(true));
        assert_ne!(window.find("workspace-settings").disabled(), Some(true));
        assert_ne!(window.find("wallpaper-mute").disabled(), Some(true));

        assert!(window.find("antigravity-language-tab").visible());
        assert!(window.find("antigravity-localization-status").visible());
        assert!(window.find("antigravity-hans-repository").visible());
        assert!(window.find("antigravity-edit-custom-rules").visible());
        assert!(window.find("antigravity-open-custom-rules-dir").visible());
        window.click("antigravity-localization-enabled", cx);
        window.click("antigravity-keep-english-labels", cx);
        window.render_frame(cx);
        let settings_bytes = std::fs::read(fixture.path().join("backups/settings.json")).unwrap();
        let settings_json: serde_json::Value = serde_json::from_slice(&settings_bytes).unwrap();
        assert_eq!(settings_json["antigravityLocalizationEnabled"], true);
        assert_eq!(settings_json["antigravityKeepEnglishLabels"], true);
    })
    .unwrap();
}

#[gpui_kit::test]
fn workspace_opens_directly_on_antigravity_startup_page(cx: &mut TestAppContext) {
    let fixture = tempfile::tempdir().unwrap();
    let (handle, _workspace) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        gpui_kit::open_window(options(window_state::default_size()), cx, |window, cx| {
            let codex = cx.new(|cx| {
                let mut codex = Switcher::with_theme_state(
                    Store::new(fixture.path().to_path_buf()),
                    MainPanel::Profiles,
                    fixture.path().join("theme-view.json"),
                    ThemeService::new(fixture.path().join("theme-state.json")),
                    window,
                    cx,
                );
                codex.loaded = true;
                codex
            });
            cx.new(|cx| {
                Workspace::new(
                    codex,
                    StartupPreferences {
                        startup_page: StartupPage::Antigravity,
                        codex_default_tab: CodexDefaultTab::Profiles,
                        antigravity_default_tab: AntigravityDefaultTab::Themes,
                    },
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("antigravity-panel").visible());
        assert!(window.find("antigravity-themes-tab").visible());
        assert!(window.try_find("antigravity-language-tab").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn switching_targets_uses_default_tab_on_first_entry_and_preserves_explicit_tab(
    cx: &mut TestAppContext,
) {
    let fixture = tempfile::tempdir().unwrap();
    let (handle, workspace) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        gpui_kit::open_window(options(window_state::default_size()), cx, |window, cx| {
            let codex = cx.new(|cx| {
                let mut codex = Switcher::with_theme_state(
                    Store::new(fixture.path().to_path_buf()),
                    MainPanel::from_default_tab(CodexDefaultTab::Profiles),
                    fixture.path().join("theme-view.json"),
                    ThemeService::new(fixture.path().join("theme-state.json")),
                    window,
                    cx,
                );
                codex.loaded = true;
                codex
            });
            cx.new(|cx| {
                Workspace::new(
                    codex,
                    StartupPreferences {
                        startup_page: StartupPage::Codex,
                        codex_default_tab: CodexDefaultTab::Profiles,
                        antigravity_default_tab: AntigravityDefaultTab::Themes,
                    },
                    cx,
                )
            })
        })
        .unwrap()
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            workspace.read(cx).codex().read(cx).main_panel,
            MainPanel::Profiles
        );
        // Switch Codex explicitly to Themes.
        window.within("main-panels").click(1usize, cx);
        window.render_frame(cx);
        assert_eq!(
            workspace.read(cx).codex().read(cx).main_panel,
            MainPanel::Themes
        );

        // First entry into Antigravity opens its configured default tab (Themes).
        window.click("Antigravity", cx);
        window.render_frame(cx);
        assert!(window.find("antigravity-themes-tab").visible());

        // Switch Antigravity explicitly to Language.
        window.within("antigravity-panels").click(1usize, cx);
        window.render_frame(cx);
        assert!(window.find("antigravity-language-tab").visible());

        // Returning to Codex preserves Themes; returning to Antigravity preserves Language.
        window.click("Codex", cx);
        window.render_frame(cx);
        assert_eq!(
            workspace.read(cx).codex().read(cx).main_panel,
            MainPanel::Themes
        );

        window.click("Antigravity", cx);
        window.render_frame(cx);
        assert!(window.find("antigravity-language-tab").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn antigravity_themes_tab_applies_persists_restores_and_syncs_global_mute(cx: &mut TestAppContext) {
    let fixture = tempfile::tempdir().unwrap();
    let themes_dir = fixture.path().join("Themes");
    let ocean_dir = themes_dir.join("Ocean");
    std::fs::create_dir_all(&ocean_dir).unwrap();
    std::fs::write(ocean_dir.join("bg.png"), b"\x89PNG\r\n\x1a\nfixture").unwrap();
    std::fs::write(
        ocean_dir.join("theme.json"),
        r#"{"name": "Ocean Breeze", "image": "bg.png"}"#,
    )
    .unwrap();
    let images_dir = fixture.path().join("Images");
    std::fs::create_dir_all(&images_dir).unwrap();
    std::fs::write(images_dir.join("sky.png"), b"\x89PNG\r\n\x1a\nsky").unwrap();

    let (handle, workspace) = cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
        gpui_kit::open_window(options(window_state::default_size()), cx, |window, cx| {
            let codex = cx.new(|cx| {
                let mut codex = Switcher::with_theme_state(
                    Store::new(fixture.path().to_path_buf()),
                    MainPanel::Profiles,
                    fixture.path().join("theme-view.json"),
                    ThemeService::new(fixture.path().join("theme-state.json")),
                    window,
                    cx,
                );
                codex.loaded = true;
                codex.snapshot.settings.theme_directory = themes_dir.to_string_lossy().into_owned();
                codex.snapshot.settings.theme_image_directory =
                    images_dir.to_string_lossy().into_owned();
                codex
            });
            cx.new(|cx| {
                Workspace::new(
                    codex,
                    StartupPreferences {
                        startup_page: StartupPage::Antigravity,
                        codex_default_tab: CodexDefaultTab::Profiles,
                        antigravity_default_tab: AntigravityDefaultTab::Themes,
                    },
                    cx,
                )
            })
        })
        .unwrap()
    });

    // Wait for background library scan to finish.
    let row_label = crate::tr!(
        "theme_panel.row_label";
        name = "Ocean Breeze",
        status = crate::tr!("view.ready_to_switch")
    );
    let ocean_id = std::path::absolute(&ocean_dir)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let ready = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                window.try_find_by_label(&row_label).is_some()
            })
            .unwrap();
        if ready {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Timed out waiting for Antigravity fixture theme library to load"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    cx.update_window(handle, |_, window, cx| {
        assert!(window.find("antigravity-themes-tab").visible());
        assert!(window.find("antigravity-current-theme").visible());
        assert!(window.find("antigravity-theme-status").visible());
        let tabs = window.within("antigravity-media-modes");
        assert!(tabs.find_by_label(MediaMode::Themes.label()).visible());
        assert!(tabs.find_by_label(MediaMode::All.label()).visible());
        assert!(window.try_find("antigravity-import-item").is_none());
        assert!(window.try_find("antigravity-manage-sources").is_none());
        assert!(window.find("ag-next-wallpaper").visible());
        assert!(window.find("antigravity-all-filter").visible());
        assert!(window.find_by_label(crate::tr!("media.images")).visible());
        assert!(window.find_by_label(crate::tr!("media.videos")).visible());
        assert!(window.find_by_label("Wallpaper Engine").visible());

        window.hover(
            gpui_kit::SharedString::from(format!("theme-card:{ocean_id}")),
            cx,
        );
        window.click(
            gpui_kit::SharedString::from(format!("favorite:{ocean_id}")),
            cx,
        );
        assert!(
            window
                .find_by_label(&crate::tr!("theme_panel.unfavorite"; name = "Ocean Breeze"))
                .visible()
        );

        // Select and apply the fixture theme package (default layout is Grid).
        window.click(
            gpui_kit::SharedString::from(format!("theme-card:{ocean_id}")),
            cx,
        );
        window.render_frame(cx);
        assert!(window.find("antigravity-theme-edit").visible());
        window.click("antigravity-theme-apply", cx);
        window.render_frame(cx);

        let state_path = fixture.path().join("antigravity-theme-state.json");
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap();
        assert_eq!(saved["selected"]["kind"], "themePackage");
        assert_eq!(saved["selected"]["name"], "Ocean Breeze");

        window.within("antigravity-media-modes").click(2usize, cx);
        assert!(window.find("antigravity-manage-sources").visible());
        window.click("antigravity-locate-active-theme", cx);
        assert!(window.try_find("antigravity-manage-sources").is_none());
        assert!(window.find("antigravity-theme-edit").visible());
        // Restore default clears selection cleanly.
        window.click("antigravity-theme-restore", cx);
        window.render_frame(cx);
        let cleared: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap();
        assert!(cleared["selected"].is_null());

        // Toggling workspace global mute propagates into Antigravity's theme state.
        Workspace::toggle_global_mute(&workspace, cx);
        window.render_frame(cx);
    })
    .unwrap();

    // Let the background ThemeService mute operation settle and observe propagation.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let state_path = fixture.path().join("antigravity-theme-state.json");
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap();
        if saved["effects"]["globalMuted"] == true {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Timed out waiting for workspace global mute to sync to Antigravity; state: {saved}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[gpui_kit::test]
fn visual_codex_fields_share_the_source_draft_without_writing(cx: &mut TestAppContext) {
    use super::auxiliary_window::{AuxiliaryWindow, WindowContent, WindowKind};
    let fixture = tempfile::tempdir().unwrap();
    let (_, workspace) = open_workspace(cx, fixture.path());
    let (handle, view) = cx.update(|cx| {
        let owner = workspace.read(cx).codex().clone();
        gpui_kit::open_window(options(size(px(880.), px(720.))), cx, |window, cx| {
            cx.new(|cx| {
                AuxiliaryWindow::new(
                    owner,
                    WindowKind::Editor,
                    Some(super::EditorFiles {
                        config: "# untouched\n[features]\ngoals = false\n".into(),
                        ..Default::default()
                    }),
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("model", cx);
        window.input("demo", cx);
        assert!(view.read(cx).has_unsaved_config(cx));
        window.within("config-files").click(1usize, cx);
        let WindowContent::Editor(editor) = &view.read(cx).content else {
            unreachable!()
        };
        let text = editor.current().state.read(cx).value().to_string();
        assert!(text.contains("# untouched") && text.contains("goals = false"));
        assert_eq!(
            toml::from_str::<toml::Table>(&text).unwrap()["model"].as_str(),
            Some("demo")
        );
        editor.current().state.clone().update(cx, |input, cx| {
            input.set_value("model = 'from-source'", window, cx)
        });
        window.within("config-files").click(0usize, cx);
        assert_eq!(window.find("model").value(), Some("from-source"));
        assert!(!fixture.path().join("config.toml").exists());
    })
    .unwrap();
}

#[gpui_kit::test]
fn visual_gateway_creates_only_the_requested_json_on_save(cx: &mut TestAppContext) {
    use super::auxiliary_window::{AuxiliaryWindow, WindowKind};
    let fixture = tempfile::tempdir().unwrap();
    let (main, workspace) = open_workspace(cx, fixture.path());
    cx.run_until_parked();
    cx.update_window(main, |_, window, cx| {
        window.render_frame(cx);
        window.click("Antigravity", cx);
        window.within("antigravity-panels").click(0usize, cx);
        assert!(window.find("edit-current-config").visible());
    })
    .unwrap();
    cx.run_until_parked();
    let (handle, view) = cx.update(|cx| {
        let owner = workspace.read(cx).antigravity().read(cx).profiles.clone();
        let files = owner.read(cx).store.read_config().unwrap();
        gpui_kit::open_window(options(size(px(880.), px(720.))), cx, |window, cx| {
            cx.new(|cx| AuxiliaryWindow::new(owner, WindowKind::Editor, Some(files), window, cx))
        })
        .unwrap()
    });
    let path = fixture.path().join("antigravity/config/config.json");
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("gateway-enabled", cx);
        window.click("url", cx);
        window.input("https://example.org", cx);
        window.click("gateway-enabled", cx);
        assert!(view.read(cx).has_unsaved_config(cx));
        assert!(!path.exists());
        window.within("config-files").click(1usize, cx);
        window.within("config-files").click(0usize, cx);
        window.click("save-config", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let data: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        data,
        serde_json::json!({"gateway":{"enabled":false,"url":"https://example.org"}})
    );
    assert!(!path.with_file_name("auth.json").exists());
    assert!(!cx.read(|cx| view.read(cx).has_unsaved_config(cx)));
}

#[gpui_kit::test]
fn visual_provider_actions_stay_above_the_fields(cx: &mut TestAppContext) {
    use super::auxiliary_window::{AuxiliaryWindow, WindowKind};
    let fixture = tempfile::tempdir().unwrap();
    let (_, workspace) = open_workspace(cx, fixture.path());
    let (handle, _) = cx.update(|cx| {
        let owner = workspace.read(cx).codex().clone();
        let files = super::EditorFiles {
            config: "model_provider = 'local'\n[model_providers.local]\nname = 'Local'\n[model_providers.a-long-provider-name-that-must-fit-in-a-narrow-window]\nname = 'Remote'\n".into(),
            ..Default::default()
        };
        gpui_kit::open_window(options(size(px(880.), px(640.))), cx, |window, cx| {
            cx.new(|cx| AuxiliaryWindow::new(owner, WindowKind::Editor, Some(files), window, cx))
        }).unwrap()
    });
    for width in [880., 560.] {
        cx.simulate_window_resize(handle, size(px(width), px(640.)));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let add = window.find("add-provider").bounds();
            let tab = window.find(("provider", 1usize)).bounds();
            let copy = window.find("copy-provider").bounds();
            let delete = window.find("delete-provider").bounds();
            assert!(add.bottom() <= tab.top());
            assert!(tab.right() <= copy.left() && copy.right() <= delete.left());
            assert!(delete.right() <= add.right() && add.right() <= px(width));
            assert!(copy.bottom() <= window.find("id").bounds().top());
            assert!(window.try_find("activate-provider").is_none());
        })
        .unwrap();
    }
    cx.update_window(handle, |_, window, cx| {
        window.scroll(
            "web_search",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-240.))),
            cx,
        );
        window.render_frame(cx);
        window.click(("provider", 1usize), cx);
        assert_eq!(window.find("name").value(), Some("Remote"));
        assert!(
            window.find(("provider", 1usize)).bounds().right()
                <= window.find("activate-provider").bounds().left()
        );
        window.click("copy-provider", cx);
        assert!(window.find("id").value().unwrap().ends_with("-copy"));
        window.click("delete-provider", cx);
        window.click("cancel-delete", cx);
        assert!(window.find("id").value().unwrap().ends_with("-copy"));
        window.click("delete-provider", cx);
        window.click("delete-provider", cx);
        assert_eq!(window.find("id").value(), Some("local"));
        window.click("add-provider", cx);
        window.click("activate-provider", cx);
        assert!(window.try_find("activate-provider").is_none());
        assert_eq!(window.find("model_provider").value(), Some("provider"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn visual_gateway_groups_model_actions_and_retains_selections(cx: &mut TestAppContext) {
    use super::auxiliary_window::{AuxiliaryWindow, WindowContent, WindowKind};
    let fixture = tempfile::tempdir().unwrap();
    let (_, workspace) = open_workspace(cx, fixture.path());
    cx.run_until_parked();
    let (handle, view) = cx.update(|cx| {
        let owner = workspace.read(cx).antigravity().read(cx).profiles.clone();
        let files = super::EditorFiles {
            config: r#"{"gateway":{"enabled":true}}"#.into(),
            json: true,
            ..Default::default()
        };
        gpui_kit::open_window(options(size(px(880.), px(640.))), cx, |window, cx| {
            cx.new(|cx| AuxiliaryWindow::new(owner, WindowKind::Editor, Some(files), window, cx))
        })
        .unwrap()
    });
    for width in [880., 560.] {
        cx.simulate_window_resize(handle, size(px(width), px(640.)));
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let switch = window.find("gateway-enabled").bounds();
            let url = window.find("url").bounds();
            let fetch = window.find("fetch-models").bounds();
            let manual = window.find("new_model").bounds();
            assert!(switch.bottom() <= url.top() && switch.right() == url.right());
            assert!(fetch.bottom() <= window.find("defaultModelId").bounds().top());
            assert_eq!(fetch.right(), url.right());
            assert_eq!(manual.left(), url.left());
            assert_eq!(
                manual.center().y,
                window.find("add-model").bounds().center().y
            );
            assert!(window.try_find("all-models").is_none());
            assert!(window.try_find("clear-models").is_none());
        })
        .unwrap();
    }
    cx.update_window(handle, |_, window, cx| {
        window.click("new_model", cx);
        window.input("demo", cx);
        window.render_frame(cx);
        assert_eq!(window.find("new_model").value(), Some("demo"));
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("new_model").value(), Some(""));
        assert_eq!(window.find(("model-choice", 0usize)).checked(), Some(true));
        window.click(("default-model", 0usize), cx);
        assert_eq!(window.find("defaultModelId").value(), Some("demo"));
        window.click("gateway-enabled", cx);
        assert!(window.try_find("fetch-models").is_none());
        window.click("gateway-enabled", cx);
        assert_eq!(window.find("defaultModelId").value(), Some("demo"));
        window.click("clear-models", cx);
        assert_eq!(window.find("defaultModelId").value(), Some(""));
        window.click("all-models", cx);
        assert_eq!(window.find(("model-choice", 0usize)).checked(), Some(true));
        window.click("new_model", cx);
        window.input("second", cx);
        window.click("add-model", cx);
        window.click(("model-choice", 0usize), cx);
        window.within("config-files").click(1usize, cx);
        let WindowContent::Editor(editor) = &view.read(cx).content else {
            unreachable!()
        };
        let data: serde_json::Value =
            serde_json::from_str(&editor.current().state.read(cx).value()).unwrap();
        assert_eq!(
            data["models"]["list"],
            serde_json::json!([{"modelId":"second"}])
        );
    })
    .unwrap();
}
