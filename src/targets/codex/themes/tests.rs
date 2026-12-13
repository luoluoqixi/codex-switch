use super::*;
use crate::media_library::{
    theme_catalog::{directory as theme_directory, scan_root as scan},
    theme_package::theme_folder_name,
};
use std::{fs::File, io::Write};
use zip::write::SimpleFileOptions;

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn executable_adjacent_compatibility_sources_are_windows_only() {
    let executable = std::env::current_exe().unwrap();
    let legacy = tempfile::Builder::new()
        .prefix("codex-switch-legacy-test-")
        .tempdir_in(executable.parent().unwrap())
        .unwrap();
    let primary = tempfile::tempdir().unwrap();
    let folder = legacy.path().file_name().unwrap().to_str().unwrap();
    let roots = compatibility_roots(folder, primary.path());

    assert_eq!(
        roots.iter().any(|root| root == legacy.path()),
        cfg!(windows),
        "Only Windows should automatically scan executable-adjacent sources"
    );
}

#[test]
fn theme_scan_refreshes_preview_when_only_the_background_changes() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join("theme.json"),
        r#"{"name":"Preview","image":"background.png"}"#,
    )
    .unwrap();
    fs::write(temp.path().join("background.png"), b"first").unwrap();
    let first = scan(temp.path()).unwrap().remove(0);
    assert!(first.preview.is_some());
    fs::write(temp.path().join("background.png"), b"replacement").unwrap();
    let second = scan(temp.path()).unwrap().remove(0);
    assert_eq!(first.modified, second.modified);
    assert_ne!(first.preview, second.preview);
    assert_eq!(first.name, second.name);
}

fn archive(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    for (name, contents) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(contents).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn batch_zip_import_continues_after_a_failure_and_reports_partial_success() {
    let temp = tempfile::tempdir().unwrap();
    let bad = temp.path().join("bad.zip");
    let first = temp.path().join("first.ZIP");
    let last = temp.path().join("last.zip");
    archive(&bad, &[("readme.txt", b"no manifest")]);
    archive(
        &first,
        &[
            ("manifest.json", br#"{"themeId":"first"}"#),
            ("theme.json", b"{}"),
        ],
    );
    archive(
        &last,
        &[
            ("wrapper/manifest.json", br#"{"themeId":"last"}"#),
            ("wrapper/theme.json", b"{}"),
        ],
    );
    let service = ThemeService::new(temp.path().join("state.json"));
    let root = temp.path().join("Themes");
    let error = service
        .import_files(root.to_str().unwrap(), &[first, bad, last])
        .unwrap_err()
        .to_string();
    assert!(
        error
            .contains(&crate::tr!("themes.imported_failed_n_n"; imported = 2, arg0 = 1, arg1 = ""))
    );
    assert!(error.contains("bad.zip"));
    assert!(root.join("first/theme.json").is_file());
    assert!(root.join("last/theme.json").is_file());
    assert_eq!(scan(&root).unwrap().len(), 2);
    assert!(service.inner.lock().unwrap().worker.is_none());
}

#[test]
fn image_import_builds_an_adaptive_theme_and_preserves_source_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("晚霞.PNG");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([180, 90, 60, 255]))
        .save_with_format(&source, image::ImageFormat::Png)
        .unwrap();
    let original = fs::read(&source).unwrap();
    let root = temp.path().join("Themes");
    let service = ThemeService::new(temp.path().join("state.json"));
    service
        .import_files(root.to_str().unwrap(), std::slice::from_ref(&source))
        .unwrap();
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    let local_themes: Vec<_> = snapshot
        .themes
        .iter()
        .filter(|entry| Path::new(&entry.id).starts_with(&root))
        .collect();
    assert_eq!(local_themes.len(), 1);
    assert_eq!(local_themes[0].name, "晚霞");
    assert!(snapshot.selected.is_none());
    assert!(service.inner.lock().unwrap().worker.is_none());
    let directory = Path::new(&local_themes[0].id);
    let theme: Value =
        serde_json::from_slice(&fs::read(directory.join("theme.json")).unwrap()).unwrap();
    let manifest: Value =
        serde_json::from_slice(&fs::read(directory.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["themeId"].as_str().unwrap(),
        directory.file_name().unwrap().to_str().unwrap()
    );
    assert_eq!(theme["appearance"], "auto");
    assert!(theme.get("colors").is_none());
    assert_eq!(
        fs::read(directory.join(theme["image"].as_str().unwrap())).unwrap(),
        original
    );
    let payload = payload::build(directory, Some(45)).unwrap();
    assert!(payload.contains(r#""colorMode":"auto""#));
    assert!(payload.contains(r#""ui":"wallpaper-only""#));
    assert!(payload.contains(r#""userTransparency":45"#));
    assert!(payload.contains("data:image/png;base64,"));
    assert_eq!(fs::read(source).unwrap(), original);
}

#[test]
fn images_and_zips_can_be_imported_together_without_overwriting_same_name_images() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("same.jpg");
    fs::write(&source, b"original image bytes").unwrap();
    let zip = temp.path().join("theme.zip");
    archive(
        &zip,
        &[
            ("manifest.json", br#"{"themeId":"zip-theme"}"#),
            ("theme.json", b"{}"),
        ],
    );
    let root = temp.path().join("Themes");
    let service = ThemeService::new(temp.path().join("state.json"));
    let message = service
        .import_files(root.to_str().unwrap(), &[source.clone(), zip, source])
        .unwrap();
    assert_eq!(
        message,
        crate::tr!("themes.imported_themes_select_one_from_the_dropdown"; imported = 3)
    );
    let entries = scan(&root).unwrap();
    assert_eq!(entries.len(), 3);
    let images: Vec<_> = entries
        .iter()
        .filter(|entry| Path::new(&entry.id).join("background.jpg").is_file())
        .collect();
    assert_eq!(images.len(), 2);
    assert_ne!(images[0].id, images[1].id);
    for entry in images {
        assert_eq!(
            fs::read(Path::new(&entry.id).join("background.jpg")).unwrap(),
            b"original image bytes"
        );
    }
}

#[test]
fn common_image_extensions_keep_their_media_type() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let service = ThemeService::new(temp.path().join("state.json"));
    for (extension, mime) in [
        ("PNG", "image/png"),
        ("JPG", "image/jpeg"),
        ("jpeg", "image/jpeg"),
        ("webp", "image/webp"),
        ("gif", "image/gif"),
        ("bmp", "image/bmp"),
        ("avif", "image/avif"),
    ] {
        let source = temp.path().join(format!("source.{extension}"));
        fs::write(&source, b"copied without decoding at import").unwrap();
        service
            .import_files(root.to_str().unwrap(), &[source])
            .unwrap();
        let entries = scan(&root).unwrap();
        let entry = entries
            .iter()
            .find(|entry| {
                Path::new(&entry.id)
                    .join(format!("background.{}", extension.to_ascii_lowercase()))
                    .exists()
            })
            .unwrap();
        assert!(
            payload::build(Path::new(&entry.id), None)
                .unwrap()
                .contains(&format!("data:{mime};base64,"))
        );
    }
}

#[test]
fn failed_image_copy_leaves_no_incomplete_theme() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let service = ThemeService::new(temp.path().join("state.json"));
    let error = service
        .import_files(root.to_str().unwrap(), &[temp.path().join("missing.png")])
        .unwrap_err()
        .to_string();
    assert!(error.contains("missing.png"));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert!(
        service
            .import_files(root.to_str().unwrap(), &[temp.path().join("file.txt")])
            .is_err()
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn importing_nested_theme_uses_theme_id_without_compatibility_checks() {
    let temp = tempfile::tempdir().unwrap();
    let zip = temp.path().join("theme.zip");
    archive(
        &zip,
        &[
            (".metadata/manifest.json", b"ignored"),
            ("old/theme.json", b"{invalid json"),
            ("old/theme.css", b"unsupported ???"),
            (
                "old/manifest.json",
                br#"{"themeId":"imported-theme","name":"ignored-name","minClientVersion":"v999999.0","sha256":"wrong"}"#,
            ),
            ("notes/readme.txt", b"arbitrary extra files"),
        ],
    );
    let root = temp.path().join("Themes");
    let service = ThemeService::new(temp.path().join("state/theme.json"));
    service.import_zip(root.to_str().unwrap(), &zip).unwrap();
    assert_eq!(
        fs::read(root.join("imported-theme/theme.json")).unwrap(),
        b"{invalid json"
    );
    assert!(!root.join("notes").exists());
    assert!(!root.join(".metadata").exists());
    assert!(!root.join("old").exists());
    assert!(root.join("imported-theme/manifest.json").is_file());
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    let local_themes: Vec<_> = snapshot
        .themes
        .iter()
        .filter(|entry| Path::new(&entry.id).starts_with(&root))
        .collect();
    assert_eq!(local_themes.len(), 1);
    assert_eq!(local_themes[0].name, "imported-theme");
    assert!(snapshot.selected.is_none());
    assert!(service.inner.lock().unwrap().worker.is_none());
    // Invalid author metadata is reported at Apply, never during import.
    assert!(
        service
            .select(root.to_str().unwrap(), Some(local_themes[0].id.clone()))
            .is_err()
    );
    assert!(service.inner.lock().unwrap().worker.is_none());
}

#[test]
fn root_manifest_takes_priority_and_extracts_all_contents_into_theme_id() {
    let temp = tempfile::tempdir().unwrap();
    let zip = temp.path().join("theme.zip");
    archive(
        &zip,
        &[
            ("nested/manifest.json", br#"{"themeId":"nested"}"#),
            ("manifest.json", br#"{"themeId":"root-theme"}"#),
            ("theme.json", b"{}"),
            ("assets/background.png", b"image"),
        ],
    );
    let root = temp.path().join("Themes");
    extract_zip(&zip, &root).unwrap();
    assert!(root.join("root-theme/manifest.json").is_file());
    assert!(root.join("root-theme/theme.json").is_file());
    assert!(root.join("root-theme/nested/manifest.json").is_file());
    assert_eq!(
        fs::read(root.join("root-theme/assets/background.png")).unwrap(),
        b"image"
    );
    assert!(!root.join("nested").exists());
}

#[test]
fn importing_accepts_theme_json_and_requires_metadata_in_root_or_first_visible_directory() {
    let temp = tempfile::tempdir().unwrap();
    for entries in [
        vec![("readme.txt", b"no metadata".as_slice())],
        vec![
            ("first/readme.txt", b"first".as_slice()),
            (
                "second/manifest.json",
                br#"{"themeId":"second"}"#.as_slice(),
            ),
        ],
        vec![(
            ".hidden/manifest.json",
            br#"{"themeId":"hidden"}"#.as_slice(),
        )],
        vec![(
            "first/deeper/manifest.json",
            br#"{"themeId":"deep"}"#.as_slice(),
        )],
    ] {
        let zip = temp.path().join("theme.zip");
        archive(&zip, &entries);
        let root = temp.path().join("Themes");
        assert!(extract_zip(&zip, &root).is_err());
        assert!(!root.exists());
    }
}

#[test]
fn theme_json_zip_metadata_is_used_when_manifest_is_absent_and_manifest_takes_priority() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let zip = temp.path().join("theme-only.zip");
    archive(
        &zip,
        &[
            (
                "package/theme.json",
                br#"{"id":"theme-from-json","name":"JSON Theme"}"#,
            ),
            ("package/assets/background.png", b"image"),
        ],
    );
    extract_zip(&zip, &root).unwrap();
    assert!(root.join("theme-from-json/theme.json").is_file());
    assert!(root.join("theme-from-json/assets/background.png").is_file());

    let priority = temp.path().join("priority.zip");
    archive(
        &priority,
        &[
            ("manifest.json", br#"{"themeId":"manifest-wins"}"#),
            ("theme.json", br#"{"id":"json-loses"}"#),
        ],
    );
    extract_zip(&priority, &root).unwrap();
    assert!(root.join("manifest-wins/manifest.json").is_file());
    assert!(!root.join("json-loses").exists());
}

#[test]
fn importing_requires_parseable_manifest_with_theme_id() {
    let temp = tempfile::tempdir().unwrap();
    for manifest in [
        "invalid JSON",
        r#"{"name":"not-the-id"}"#,
        r#"{"themeId":"  "}"#,
        r#"{"themeId":123}"#,
    ] {
        let zip = temp.path().join("theme.zip");
        archive(&zip, &[("manifest.json", manifest.as_bytes())]);
        let root = temp.path().join("Themes");
        assert!(extract_zip(&zip, &root).is_err());
        assert!(!root.exists());
    }
}

#[test]
fn manual_nested_themes_are_discovered_without_css_or_manifest() {
    let temp = tempfile::tempdir().unwrap();
    for dir in ["outer/one", "outer/two"] {
        fs::create_dir_all(temp.path().join(dir)).unwrap();
        fs::write(
            temp.path().join(dir).join("theme.json"),
            br#"{"displayName":"Same","version":"old"}"#,
        )
        .unwrap();
    }
    let entries = scan(temp.path()).unwrap();
    assert_eq!(entries.len(), 2);
    assert_ne!(entries[0].name, entries[1].name);
    assert!(
        entries
            .iter()
            .all(|entry| Path::new(&entry.id).is_absolute())
    );
}

#[test]
fn extraction_does_not_write_outside_the_chosen_directory() {
    let temp = tempfile::tempdir().unwrap();
    let zip = temp.path().join("escape.zip");
    archive(
        &zip,
        &[
            ("manifest.json", br#"{"themeId":"safe"}"#),
            ("../outside.txt", b"no"),
        ],
    );
    assert!(extract_zip(&zip, &temp.path().join("Themes")).is_err());
    assert!(!temp.path().join("outside.txt").exists());
    assert!(!temp.path().join("Themes/outside.txt").exists());
}

#[test]
fn nested_extraction_cannot_escape_its_theme_folder() {
    let temp = tempfile::tempdir().unwrap();
    let zip = temp.path().join("escape.zip");
    archive(
        &zip,
        &[
            ("wrapper/manifest.json", br#"{"themeId":"safe"}"#),
            ("wrapper/../outside.txt", b"no"),
        ],
    );
    let root = temp.path().join("Themes");
    assert!(extract_zip(&zip, &root).is_err());
    assert!(!root.join("outside.txt").exists());
}

#[test]
fn theme_id_is_made_into_a_single_filesystem_folder() {
    assert_eq!(theme_folder_name("星空主题").unwrap(), "星空主题");
    assert_eq!(theme_folder_name("../outside").unwrap(), ".._outside");
    assert_eq!(theme_folder_name("CON").unwrap(), "_CON");
    assert_eq!(theme_folder_name("theme: night. ").unwrap(), "theme_ night");
    assert!(theme_folder_name("..").is_err());
}

#[test]
fn off_is_persisted_without_starting_a_worker() {
    let temp = tempfile::tempdir().unwrap();
    let service = ThemeService::new(temp.path().join("theme-state.json"));
    service.select(temp.path().to_str().unwrap(), None).unwrap();
    assert!(service.inner.lock().unwrap().worker.is_none());
    let saved: Value =
        serde_json::from_slice(&fs::read(temp.path().join("theme-state.json")).unwrap()).unwrap();
    assert!(saved["selected"].is_null());
    assert!(service.set_effects(30, 100, true).is_err());
}

#[test]
fn launch_preserves_native_occlusion_when_background_playback_is_paused() {
    let profile = Path::new("browser-profile");
    let arguments = debug_arguments(profile, false);
    assert!(
        arguments
            .iter()
            .any(|arg| arg == "--remote-debugging-address=127.0.0.1")
    );
    assert!(
        arguments
            .iter()
            .any(|arg| arg == "--remote-debugging-port=9347")
    );
    assert!(
        arguments
            .iter()
            .any(|arg| arg.to_string_lossy().starts_with("--user-data-dir="))
    );
    let flag = "--disable-features=CalculateNativeWinOcclusion";
    assert!(!arguments.iter().any(|arg| arg == flag));
    let mut expected = arguments;
    if cfg!(target_os = "windows") {
        expected.push(flag.into());
    }
    assert_eq!(debug_arguments(profile, true), expected);
}

#[test]
fn resource_libraries_default_to_the_home_directory() {
    let home = std::env::home_dir().unwrap().join(".codex-switch");
    use crate::media_library::{MediaMode, default_directory};
    assert_eq!(theme_directory("  ").unwrap(), home.join("Themes"));
    assert_eq!(
        default_directory(MediaMode::Images, "").unwrap(),
        home.join("ThemeImages")
    );
    assert_eq!(
        default_directory(MediaMode::Videos, "").unwrap(),
        home.join("ThemeVideos")
    );
}

#[test]
fn unreadable_library_disables_previous_selection_and_records_off() {
    let temp = tempfile::tempdir().unwrap();
    let service = ThemeService::new(temp.path().join("theme-state.json"));
    {
        let mut library = service.inner.lock().unwrap();
        library.restored = true;
        library.selected = Some("previous-theme".into());
    }
    let path = temp.path().join("not-a-directory");
    fs::write(&path, "file").unwrap();
    assert!(service.snapshot(path.to_str().unwrap()).is_err());
    assert!(service.inner.lock().unwrap().selected.is_none());
    let saved: Value =
        serde_json::from_slice(&fs::read(temp.path().join("theme-state.json")).unwrap()).unwrap();
    assert!(saved["selected"].is_null());
}

#[test]
fn browser_storage_cannot_appear_as_a_configuration_backup() {
    let temp = tempfile::tempdir().unwrap();
    let browser = browser_directory(&temp.path().join("backups/theme-state.json"));
    fs::create_dir_all(browser.join("123")).unwrap();
    fs::write(browser.join("Local State"), "browser storage").unwrap();
    let store = crate::targets::codex::profile_store::Store::new(temp.path().to_path_buf());
    assert!(store.load().unwrap().profiles.is_empty());
}

#[test]
fn effects_defaults_and_legacy_migration_require_explicit_full_styling() {
    let defaults = Effects::default();
    assert!(!defaults.full_ui);
    assert!(!ThemeSnapshot::default().full_ui);
    assert_eq!(defaults.transparency, 30);
    assert_eq!(defaults.wallpaper_reveal, 100);
    assert_eq!(Effects::from_saved(&json!({})), defaults);
    assert_eq!(
        Effects::from_saved(&json!({
            "selected": "old", "transparency": {"old": 83}, "fullUi": {"old": true}
        })),
        Effects {
            transparency: 83,
            full_ui: true,
            ..defaults
        }
    );
    assert_eq!(
        Effects::from_saved(&json!({
            "selected": "missing", "transparency": {"old": 83}, "fullUi": {"old": true}
        })),
        defaults
    );
    assert_eq!(
        Effects::from_saved(&json!({
            "selected": "old", "transparency": {"old": 83}
        })),
        Effects {
            transparency: 83,
            ..defaults
        }
    );
    assert_eq!(
        Effects::from_saved(&json!({
            "effects": {"panelTransparency": 101, "wallpaperReveal": -1, "fullUi": "false"}
        })),
        defaults
    );
    assert_eq!(
        Effects::from_saved(&json!({
            "effects": {"panelTransparency": 0, "wallpaperReveal": 100, "fullUi": false},
            "selected": "old", "transparency": {"old": 83}, "fullUi": {"old": true}
        })),
        Effects {
            transparency: 0,
            ..defaults
        }
    );
}

// This worker records payloads without constructing a CDP runtime. These tests
// must never discover or inject into a running user's Codex instance.
#[test]
fn cancelling_video_application_restores_saved_selection_and_wallpaper_state() {
    let temp = tempfile::tempdir().unwrap();
    let state_path = temp.path().join("theme-state.json");
    let service = ThemeService::new(state_path.clone());
    let movie = temp.path().join("new.mp4");
    fs::write(&movie, b"mock video bytes").unwrap();
    let (commands, receiver) = mpsc::channel();
    {
        let mut library = service.inner.lock().unwrap();
        library.restored = true;
        library.selected = Some("previous-theme".into());
        library.save().unwrap();
        library.worker = Some(Worker {
            commands,
            thread: Some(thread::spawn(move || {
                while let Ok(command) = receiver.recv() {
                    match command {
                        WorkerCommand::Update(_, reply, Some(control)) => {
                            control.cancel();
                            let _ = reply.send(control.check().map(|_| ThemeStatus::Applied(1)));
                        }
                        WorkerCommand::Stop | WorkerCommand::Detach { .. } => break,
                        _ => panic!("expected a cancellable video apply"),
                    }
                }
                Ok(())
            })),
        });
    }
    let before = fs::read(&state_path).unwrap();
    let error = service
        .apply_video_controlled(
            movie,
            crate::media_library::Framing::default(),
            None,
            Some(VideoApply::default()),
        )
        .unwrap_err();
    assert!(error.is::<VideoApplyCancelled>());
    assert_eq!(fs::read(&state_path).unwrap(), before);
    let library = service.inner.lock().unwrap();
    assert_eq!(library.selected.as_deref(), Some("previous-theme"));
    assert!(library.video.is_none());
}

#[test]
fn background_playback_policy_applies_to_current_and_future_players_and_rolls_back() {
    let temp = tempfile::tempdir().unwrap();
    let video = temp.path().join("video.mp4");
    fs::write(&video, b"video fixture").unwrap();
    let service = ThemeService::new(temp.path().join("state.json"));
    let (scripts, reject) = fake_worker(&service);
    service.set_background_playback(false).unwrap();
    assert!(scripts.lock().unwrap().is_empty());
    service.apply_video(video, Default::default()).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains("/*codex-switch-background-playback*/false")
    );
    service.set_background_playback(true).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains("/*codex-switch-background-playback*/true")
    );
    *reject.lock().unwrap() = true;
    assert!(service.set_background_playback(false).is_err());
    assert!(service.inner.lock().unwrap().background_playback);
}

#[test]
fn shutdown_returns_while_the_theme_worker_is_still_busy() {
    let temp = tempfile::tempdir().unwrap();
    let service = ThemeService::new(temp.path().join("state.json"));
    let (commands, receiver) = mpsc::channel();
    let (release, stalled) = mpsc::channel();
    let (finished, exited) = mpsc::channel();
    let thread = thread::spawn(move || {
        let command = receiver.recv().unwrap();
        let WorkerCommand::Detach { done, .. } = command else {
            panic!("expected a detach request")
        };
        // Simulate capture teardown that finishes only after shutdown returns.
        stalled.recv_timeout(Duration::from_secs(2)).unwrap();
        let _ = done.send(());
        finished.send(()).unwrap();
        Ok(())
    });
    service.inner.lock().unwrap().worker = Some(Worker {
        commands,
        thread: Some(thread),
    });
    let start = Instant::now();
    service.shutdown().unwrap();
    let elapsed = start.elapsed();
    release.send(()).unwrap();
    exited.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(
        elapsed < Duration::from_millis(600),
        "shutdown took {elapsed:?}"
    );
    assert!(service.inner.lock().unwrap().worker.is_none());
}

fn fake_worker(service: &ThemeService) -> (Arc<Mutex<Vec<String>>>, Arc<Mutex<bool>>) {
    let scripts = Arc::new(Mutex::new(Vec::new()));
    let reject = Arc::new(Mutex::new(false));
    let recorded = scripts.clone();
    let fail = reject.clone();
    let (commands, receiver) = mpsc::channel();
    let thread = thread::spawn(move || {
        let mut active_script: Option<String> = None;
        while let Ok(command) = receiver.recv() {
            match command {
                WorkerCommand::Update(script, reply, control) => {
                    recorded.lock().unwrap().push(script.clone());
                    let result = if *fail.lock().unwrap() {
                        Err(anyhow::anyhow!("mock transport failure"))
                    } else {
                        control
                            .as_ref()
                            .map_or(Ok(()), VideoApply::finish)
                            .map(|_| ThemeStatus::Applied(1))
                    };
                    if result.is_ok() {
                        active_script = Some(script);
                    }
                    let _ = reply.send(result);
                }
                WorkerCommand::Effects(effects, reply) => {
                    let script = active_script
                        .as_deref()
                        .and_then(|script| payload::update_effects(script, effects));
                    let result = if let Some(script) = script {
                        recorded.lock().unwrap().push(script.clone());
                        if *fail.lock().unwrap() {
                            Err(anyhow::anyhow!("mock transport failure"))
                        } else {
                            active_script = Some(script);
                            Ok(Some(ThemeStatus::Applied(1)))
                        }
                    } else {
                        Ok(None)
                    };
                    let _ = reply.send(result);
                }
                WorkerCommand::Stop | WorkerCommand::Detach { .. } => break,
                WorkerCommand::Playback(_, _, reply) => {
                    let _ = reply.send(Ok(None));
                }
            }
        }
        Ok(())
    });
    service.inner.lock().unwrap().worker = Some(Worker {
        commands,
        thread: Some(thread),
    });
    (scripts, reject)
}

#[test]
fn transparency_edits_reuse_the_applied_payload_without_reading_theme_or_image_files() {
    for image_mode in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Themes");
        let themes = effects_themes(&root);
        let state = temp.path().join("state.json");
        let service = ThemeService::new(state.clone());
        let (scripts, reject) = fake_worker(&service);
        if image_mode {
            let image = temp.path().join("image.png");
            image::RgbaImage::from_pixel(3, 2, image::Rgba([20, 40, 60, 255]))
                .save(&image)
                .unwrap();
            service
                .apply_image(image.clone(), crate::media_library::Framing::default())
                .unwrap();
            // Already decoded artwork remains usable even if the source goes offline.
            fs::remove_file(image).unwrap();
        } else {
            service
                .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
                .unwrap();
            fs::write(
                Path::new(&themes[0].id).join("theme.json"),
                "invalid changed metadata",
            )
            .unwrap();
        }
        let original = scripts.lock().unwrap()[0].clone();
        let composer = ComposerTransparency {
            normal: 85,
            occluded: 12,
        };
        service
            .set_theme_effects(72, 43, Some(composer), false)
            .unwrap();
        let updated = scripts.lock().unwrap().last().unwrap().clone();
        assert_eq!(
            updated,
            payload::update_effects(
                &original,
                Effects {
                    transparency: 72,
                    wallpaper_reveal: 43,
                    composer,
                    ..Effects::default()
                }
            )
            .unwrap(),
            "Only the cached defaults change; assets/configuration are not rebuilt"
        );
        let patch = payload::effects_patch(&updated).unwrap();
        assert!(
            patch.len() < 1000,
            "The live update must be independent of artwork size"
        );
        assert!(patch.contains(r#""userTransparency":72"#));
        assert!(patch.contains(r#""opacity":0.43"#));
        assert!(patch.contains(r#""composerTransparency":85"#));
        assert!(patch.contains(r#""composerOccludedTransparency":12"#));
        let saved = fs::read(&state).unwrap();
        *reject.lock().unwrap() = true;
        assert!(service.set_effects(10, 20, false).is_err());
        assert_eq!(
            fs::read(&state).unwrap(),
            saved,
            "Rejected hot edits roll back persisted effects"
        );
        *reject.lock().unwrap() = false;
        service.set_effects(15, 85, false).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
        assert_eq!(saved["effects"]["panelTransparency"], 15);
        assert_eq!(saved["effects"]["wallpaperReveal"], 85);
        assert_eq!(Effects::from_saved(&saved).composer, composer);
        // A full-styling change still validates/rebuilds from the source.
        assert!(service.set_effects(15, 85, true).is_err());
    }
}

#[test]
fn playback_queries_are_transient_and_skip_busy_library_operations() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("movie.mp4");
    fs::write(&path, b"video").unwrap();
    let path = fs::canonicalize(path).unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    service
        .apply_video(path.clone(), crate::media_library::Framing::default())
        .unwrap();
    let saved = fs::read(&state).unwrap();
    let count = scripts.lock().unwrap().len();
    assert!(service.wallpaper_playback(&path, None).unwrap().is_none());
    let playback = WallpaperPlayback {
        position: 4.,
        duration: 30.,
        seekable: true,
        paused: false,
        revision: "previous".into(),
        identity: "file".into(),
    };
    assert!(
        service
            .wallpaper_playback(
                &path,
                Some(PlaybackControl::Seek {
                    playback,
                    position: 12.
                })
            )
            .unwrap()
            .is_none()
    );
    let _busy_library = service.inner.lock().unwrap();
    assert!(service.wallpaper_playback(&path, None).unwrap().is_none());
    assert_eq!(
        scripts.lock().unwrap().len(),
        count,
        "Queries and seeks must not activate a theme"
    );
    assert_eq!(
        fs::read(state).unwrap(),
        saved,
        "Playback position must not be persisted"
    );
}

#[test]
fn wallpaper_engine_video_payload_keeps_the_project_playback_id() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("workshop-item");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("project.json"),
        r#"{"type":"video","file":"movie.mp4"}"#,
    )
    .unwrap();
    let video = project.join("movie.mp4");
    fs::write(&video, b"video").unwrap();
    let service = ThemeService::new(temp.path().join("state.json"));
    let (scripts, _) = fake_worker(&service);
    service
        .apply_video_source(
            video,
            crate::media_library::Framing::default(),
            Some(project),
        )
        .unwrap();
    let selected = service.snapshot("").unwrap().selected.unwrap();
    assert!(selected.starts_with("wallpaper-engine:"));
    let id = format!(r#""id":{}"#, serde_json::to_string(&selected).unwrap());
    assert!(scripts.lock().unwrap().last().unwrap().contains(&id));
    service.shutdown().unwrap();
}

#[test]
fn image_wallpaper_restores_framing_without_changing_full_theme_preferences() {
    use crate::media_library::Framing;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let source = temp.path().join("独立图片.png");
    image::RgbaImage::from_pixel(3, 2, image::Rgba([20, 40, 60, 255]))
        .save(&source)
        .unwrap();
    let source = fs::canonicalize(source).unwrap();
    let original = fs::read(&source).unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, reject) = fake_worker(&service);
    service
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    service.set_effects(45, 80, true).unwrap();
    let framing = Framing {
        flip_horizontal: true,
        zoom: 1.5,
        x: 0.25,
        y: 0.75,
        ..Framing::default()
    };
    service.apply_image(source.clone(), framing).unwrap();
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    assert_eq!(snapshot.image.as_ref(), Some(&source));
    assert!(
        !snapshot.full_ui,
        "An image starts in wallpaper-only mode; the shared switch stays with themes"
    );
    let script = scripts.lock().unwrap().last().unwrap().clone();
    assert!(script.contains(r#""ui":"wallpaper-only""#));
    assert!(script.contains(&format!("\"wallpaperFraming\":{}", framing.json())));
    assert!(script.contains(r#""userTransparency":45"#));
    assert!(script.contains(r#""opacity":0.8"#));
    let before = fs::read(&state).unwrap();
    *reject.lock().unwrap() = true;
    assert!(
        service
            .select(root.to_str().unwrap(), Some(themes[1].id.clone()))
            .is_err()
    );
    assert_eq!(fs::read(&state).unwrap(), before);
    assert!(
        service
            .apply_image(source.clone(), Framing::default())
            .is_err()
    );
    assert_eq!(fs::read(&state).unwrap(), before);
    service.shutdown().unwrap();
    drop(service);
    let restored = ThemeService::new(state);
    let (restored_scripts, _) = fake_worker(&restored);
    let snapshot = restored.snapshot(root.to_str().unwrap()).unwrap();
    assert_eq!(snapshot.image.as_ref(), Some(&source));
    assert!(
        !snapshot.full_ui,
        "The image's own switch is restored, not the shared one"
    );
    assert!(restored_scripts.lock().unwrap()[0].contains(r#""zoom":1.5"#));
    assert!(restored_scripts.lock().unwrap()[0].contains(r#""flipHorizontal":true"#));
    let invalid_library = temp.path().join("not-a-directory");
    fs::write(&invalid_library, b"file").unwrap();
    let isolated = restored
        .snapshot(invalid_library.to_str().unwrap())
        .unwrap();
    assert_eq!(isolated.image.as_ref(), Some(&source));
    assert!(
        isolated.library_error.is_some(),
        "An invalid theme library must not disable an independent image"
    );
    // The switch belongs to this image alone and is stored beside its framing.
    restored.set_effects(55, 70, true).unwrap();
    assert!(
        restored_scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""ui":"full""#)
    );
    let media: Value =
        serde_json::from_slice(&fs::read(temp.path().join("media-library.json")).unwrap()).unwrap();
    assert_eq!(
        media["styles"][crate::media_library::framing_key(&source)]["fullUi"],
        true
    );
    restored.set_effects(55, 70, false).unwrap();
    assert!(
        restored_scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""ui":"wallpaper-only""#)
    );
    restored
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    assert!(
        restored
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .image
            .is_none()
    );
    assert!(
        restored_scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""ui":"full""#)
    );
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(
        scan(&root).unwrap().len(),
        2,
        "Image backgrounds must not become saved theme packages"
    );
}

#[test]
fn invalid_image_cannot_change_the_current_background_or_saved_state() {
    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    let invalid = temp.path().join("invalid.png");
    fs::write(&invalid, b"not an image").unwrap();
    assert!(
        service
            .apply_image(invalid, crate::media_library::Framing::default())
            .is_err()
    );
    assert!(!state.exists());
    assert!(scripts.lock().unwrap().is_empty());
}

#[test]
fn video_wallpaper_restores_effects_and_switches_cleanly_with_images_and_themes() {
    use crate::media_library::Framing;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let state_path = temp.path().join("state.json");
    let source = temp.path().join("视频.mp4");
    fs::write(
        &source,
        b"video fixture; playback is verified by renderer preflight",
    )
    .unwrap();
    let source = fs::canonicalize(source).unwrap();
    let service = ThemeService::new(state_path.clone());
    let (scripts, _) = fake_worker(&service);
    service
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    service.set_effects(48, 65, true).unwrap();
    let framing = Framing {
        x: 0.3,
        zoom: 1.5,
        ..Default::default()
    };
    service.apply_video(source.clone(), framing).unwrap();
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    assert_eq!(snapshot.video.as_ref(), Some(&source));
    assert!(snapshot.image.is_none());
    assert!(
        !snapshot.full_ui,
        "A video starts in wallpaper-only mode; the shared switch stays with themes"
    );
    let recorded = scripts.lock().unwrap();
    let script = recorded.last().unwrap();
    assert!(script.starts_with("// codex-switch-video:"));
    assert!(script.contains(r#""ui":"wallpaper-only""#));
    assert!(script.contains(r#""zoom":1.5"#));
    assert!(
        !script.contains("video fixture; playback"),
        "Do not put video contents in payload or startup scripts"
    );
    drop(recorded);
    service.shutdown().unwrap();
    let restored = ThemeService::new(state_path.clone());
    let (restored_scripts, _) = fake_worker(&restored);
    let bad_library = temp.path().join("not-a-directory");
    fs::write(&bad_library, b"file").unwrap();
    let snapshot = restored.snapshot(bad_library.to_str().unwrap()).unwrap();
    assert_eq!(snapshot.video, Some(source));
    assert!(snapshot.library_error.is_some());
    restored.set_effects(70, 40, true).unwrap();
    assert!(
        restored_scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""opacity":0.4"#)
    );
    let picture = temp.path().join("picture.png");
    image::RgbImage::new(4, 4).save(&picture).unwrap();
    restored.apply_image(picture, Framing::default()).unwrap();
    let snapshot = restored.snapshot(root.to_str().unwrap()).unwrap();
    assert!(snapshot.video.is_none());
    assert!(snapshot.image.is_some());
    restored
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    assert!(
        restored
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .image
            .is_none()
    );
    assert!(
        restored_scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""ui":"full""#)
    );
    restored.select(root.to_str().unwrap(), None).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(state_path).unwrap()).unwrap();
    assert!(saved["video"].is_null() && saved["image"].is_null() && saved["selected"].is_null());
}

#[test]
fn global_mute_is_independent_persistent_and_cleared_only_by_explicit_unmute() {
    use crate::media_library::Framing;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    effects_themes(&root);
    let state = temp.path().join("state.json");
    let movie = temp.path().join("movie.mp4");
    fs::write(&movie, b"fixture").unwrap();
    let movie = fs::canonicalize(movie).unwrap();
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    assert!(!Effects::default().global_muted);
    assert!(!ThemeSnapshot::default().global_muted);
    for invalid in [Value::Null, json!("true"), json!(1)] {
        assert!(!Effects::from_saved(&json!({"effects": {"globalMuted": invalid}})).global_muted);
    }
    service.set_video_muted(false).unwrap();
    service.set_video_volume(35).unwrap();
    service.set_global_muted(true).unwrap();
    assert!(
        scripts.lock().unwrap().is_empty(),
        "No active wallpaper: only persist"
    );
    service
        .apply_video(movie.clone(), Framing::default())
        .unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":true"#)
    );
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    assert!(snapshot.global_muted);
    assert!(
        !snapshot.video_muted,
        "Global mute preserves the wallpaper preference"
    );
    assert_eq!(snapshot.video_volume, 35);
    service.set_video_volume(60).unwrap();
    service.set_video_speed(15).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":true"#)
    );
    service.shutdown().unwrap();
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    assert!(
        service
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .global_muted
    );
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":true"#)
    );
    service.set_video_muted(false).unwrap();
    assert!(
        service
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .global_muted,
        "An unchanged preference must not unmute globally"
    );
    service.set_global_muted(false).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":false"#)
    );
    service.set_video_muted(true).unwrap();
    service.set_global_muted(true).unwrap();
    service.set_global_muted(false).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":true"#),
        "Turning off global mute keeps wallpaper mute"
    );
    service.set_global_muted(true).unwrap();
    service.set_video_muted(false).unwrap();
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    assert!(!snapshot.global_muted && !snapshot.video_muted);
    assert_eq!(snapshot.video_volume, 60);
    assert_eq!(snapshot.video_speed_tenths, 15);
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":false"#)
    );
    let saved: Value = serde_json::from_slice(&fs::read(state).unwrap()).unwrap();
    assert_eq!(saved["effects"]["globalMuted"], false);
    assert_eq!(saved["effects"]["videoMuted"], false);
}

#[test]
fn global_mute_covers_theme_media_and_survives_wallpaper_switches() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let dir = Path::new(&themes[0].id);
    let mut theme = crate::media_library::theme_package::read_theme(dir).unwrap();
    theme["media"] = json!({"type": "video", "muted": false});
    fs::write(dir.join("theme.json"), serde_json::to_vec(&theme).unwrap()).unwrap();
    let service = ThemeService::new(temp.path().join("state.json"));
    let (scripts, _) = fake_worker(&service);
    service
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    service.set_global_muted(true).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":true"#)
    );
    service
        .select(root.to_str().unwrap(), Some(themes[1].id.clone()))
        .unwrap();
    service
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":true"#)
    );
    service.set_global_muted(false).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":false"#)
    );
    assert_eq!(
        crate::media_library::theme_package::read_theme(dir).unwrap(),
        theme,
        "Never overwrite author preferences"
    );
}

#[test]
fn failed_global_mute_and_automatic_unmute_restore_both_preferences() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    effects_themes(&root);
    let state = temp.path().join("state.json");
    let movie = temp.path().join("movie.mp4");
    fs::write(&movie, b"fixture").unwrap();
    let service = ThemeService::new(state.clone());
    let (_, reject) = fake_worker(&service);
    service.apply_video(movie, Default::default()).unwrap();
    let before = fs::read(&state).unwrap();
    *reject.lock().unwrap() = true;
    assert!(service.set_global_muted(true).is_err());
    assert_eq!(fs::read(&state).unwrap(), before);
    assert!(
        !service
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .global_muted
    );
    *reject.lock().unwrap() = false;
    service.set_global_muted(true).unwrap();
    let before = fs::read(&state).unwrap();
    *reject.lock().unwrap() = true;
    assert!(service.set_video_muted(false).is_err());
    assert_eq!(fs::read(&state).unwrap(), before);
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    assert!(snapshot.global_muted && snapshot.video_muted);
}

#[cfg(windows)]
#[test]
fn global_mute_controls_web_and_scene_audio_across_switches_and_restore() {
    use crate::media_library::LiveWallpaperKind;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    fs::create_dir(&root).unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    let last_audio = || -> Value {
        let scripts = scripts.lock().unwrap();
        let header = scripts.last().unwrap().lines().next().unwrap();
        serde_json::from_str(header.strip_prefix(web_wallpaper::SCRIPT_PREFIX).unwrap()).unwrap()
    };
    service.set_video_muted(false).unwrap();
    service.set_video_volume(34).unwrap();
    service.set_global_muted(true).unwrap();
    for (kind, name, file) in [
        (LiveWallpaperKind::Web, "web", "index.html"),
        (LiveWallpaperKind::Scene, "scene", "scene.json"),
    ] {
        let project = temp.path().join(name);
        fs::create_dir(&project).unwrap();
        fs::write(
            project.join("project.json"),
            json!({"type": name, "file": file}).to_string(),
        )
        .unwrap();
        fs::write(project.join(file), "{}").unwrap();
        fs::write(project.join("scene.pkg"), "fixture").unwrap();
        service
            .apply_live_wallpaper(project, kind, Default::default())
            .unwrap();
        assert_eq!(last_audio()["muted"], true);
        assert_eq!(last_audio()["volume"], 34);
        service.set_global_muted(false).unwrap();
        assert_eq!(last_audio()["muted"], false);
        service.set_video_muted(true).unwrap();
        service.set_global_muted(true).unwrap();
        service.set_video_muted(false).unwrap();
        assert_eq!(last_audio()["muted"], false);
        assert!(
            !service
                .snapshot(root.to_str().unwrap())
                .unwrap()
                .global_muted
        );
        service.set_global_muted(true).unwrap();
    }
    service.shutdown().unwrap();
    let service = ThemeService::new(state);
    let (scripts, _) = fake_worker(&service);
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    assert!(snapshot.global_muted && !snapshot.video_muted);
    let scripts = scripts.lock().unwrap();
    let header = scripts.last().unwrap().lines().next().unwrap();
    let audio: Value =
        serde_json::from_str(header.strip_prefix(web_wallpaper::SCRIPT_PREFIX).unwrap()).unwrap();
    assert_eq!(audio["muted"], true);
    assert_eq!(audio["volume"], 34);
}

#[test]
fn video_sound_is_opt_in_shared_between_libraries_and_persistent() {
    use crate::media_library::Framing;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let state = temp.path().join("state.json");
    let project = temp.path().join("project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("movie.mp4"), b"fixture").unwrap();
    fs::write(
        project.join("project.json"),
        r#"{"type":"video","file":"movie.mp4"}"#,
    )
    .unwrap();
    let project = fs::canonicalize(project).unwrap();
    let movie = fs::canonicalize(project.join("movie.mp4")).unwrap();
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    assert!(Effects::default().video_muted);
    assert!(ThemeSnapshot::default().video_muted);
    assert!(Effects::from_saved(&json!({"effects":{"videoMuted":"false"}})).video_muted);
    service.set_video_muted(false).unwrap();
    assert!(
        scripts.lock().unwrap().is_empty(),
        "A preference without an active video must only save"
    );
    service
        .apply_video(movie.clone(), Framing::default())
        .unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":false"#)
    );
    service.set_effects(65, 75, true).unwrap();
    service
        .apply_video_source(movie, Framing::default(), Some(project.clone()))
        .unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":false"#)
    );
    assert!(
        !service
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .video_muted
    );
    service.shutdown().unwrap();
    let restored = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&restored);
    let snapshot = restored.snapshot(root.to_str().unwrap()).unwrap();
    assert!(!snapshot.video_muted);
    assert_eq!(snapshot.media_path(), Some(project.as_path()));
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""muted":false"#)
    );
    restored
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    restored.set_video_muted(true).unwrap();
    assert!(
        restored
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .video_muted
    );
    let saved: Value = serde_json::from_slice(&fs::read(state).unwrap()).unwrap();
    assert_eq!(saved["effects"]["videoMuted"], true);
}

#[test]
fn video_volume_and_speed_persist_and_are_shared_between_libraries() {
    use crate::media_library::Framing;
    assert_eq!(Effects::default().video_volume, 100);
    assert_eq!(ThemeSnapshot::default().video_volume, 100);
    assert_eq!(
        Effects::from_saved(&json!({"effects":{"videoSpeedTenths":31}})).video_speed_tenths,
        10
    );
    for invalid in [Value::Null, json!(-1), json!(101), json!("35"), json!(true)] {
        assert_eq!(
            Effects::from_saved(&json!({"effects":{"videoVolume":invalid}})).video_volume,
            100
        );
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let state = temp.path().join("state.json");
    let project = temp.path().join("project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("movie.mp4"), b"fixture").unwrap();
    fs::write(
        project.join("project.json"),
        r#"{"type":"video","file":"movie.mp4"}"#,
    )
    .unwrap();
    let project = fs::canonicalize(project).unwrap();
    let movie = fs::canonicalize(project.join("movie.mp4")).unwrap();
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    service.set_video_volume(35).unwrap();
    service.set_video_speed(1).unwrap();
    assert!(
        scripts.lock().unwrap().is_empty(),
        "Video preferences without an active video only save"
    );
    service
        .apply_video(movie.clone(), Framing::default())
        .unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""volume":0.35"#)
    );
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""playbackRate":0.1"#)
    );
    service.set_video_muted(false).unwrap();
    service.set_effects(65, 75, true).unwrap();
    assert_eq!(
        service
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .video_volume,
        35
    );
    service
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    let count = scripts.lock().unwrap().len();
    service.set_video_volume(0).unwrap();
    assert_eq!(
        scripts.lock().unwrap().len(),
        count,
        "A volume edit must not reapply an image theme"
    );
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    assert_eq!(snapshot.video_volume, 0);
    assert!(
        !snapshot.video_muted,
        "Zero volume and mute remain separate preferences"
    );
    service
        .apply_video_source(movie, Framing::default(), Some(project.clone()))
        .unwrap();
    service.set_video_muted(true).unwrap();
    service.set_video_volume(60).unwrap();
    service.set_video_speed(30).unwrap();
    service.set_video_muted(false).unwrap();
    service.shutdown().unwrap();
    let restored = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&restored);
    let snapshot = restored.snapshot(root.to_str().unwrap()).unwrap();
    assert_eq!(snapshot.video_volume, 60);
    assert_eq!(snapshot.video_speed_tenths, 30);
    assert!(!snapshot.video_muted);
    assert_eq!(snapshot.media_path(), Some(project.as_path()));
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""volume":0.6"#)
    );
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""playbackRate":3.0"#)
    );
    restored.set_video_muted(true).unwrap();
    assert_eq!(
        restored
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .video_volume,
        60
    );
    let before = fs::read(&state).unwrap();
    assert!(restored.set_video_volume(101).is_err());
    assert!(restored.set_video_speed(0).is_err());
    assert!(restored.set_video_speed(31).is_err());
    assert_eq!(fs::read(&state).unwrap(), before);
    let saved: Value = serde_json::from_slice(&before).unwrap();
    assert_eq!(saved["effects"]["videoVolume"], 60);
}

#[test]
fn global_volume_persists_and_multiplies_with_target_volume() {
    assert_eq!(Effects::default().global_volume, 100);
    assert_eq!(ThemeSnapshot::default().global_volume, 100);
    for invalid in [json!(-1), json!(101), json!("50"), json!(null)] {
        assert_eq!(
            Effects::from_saved(&json!({"effects":{"globalVolume":invalid}})).global_volume,
            100
        );
    }

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    effects_themes(&root);
    let path = temp.path().join("movie.mp4");
    fs::write(&path, b"fixture").unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);

    service.set_video_volume(80).unwrap();
    service.set_global_volume(50).unwrap();
    service
        .apply_video(path, crate::media_library::Framing::default())
        .unwrap();

    // 80% target * 50% global = 40% effective (0.4).
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""volume":0.4"#)
    );

    let restored = ThemeService::new(state.clone());
    let snapshot = restored.snapshot(root.to_str().unwrap()).unwrap();
    assert_eq!(snapshot.global_volume, 50);
    assert_eq!(snapshot.video_volume, 80);
    assert!(restored.set_global_volume(101).is_err());

    let eff = Effects {
        video_volume: 80,
        global_volume: 50,
        ..Effects::default()
    };
    assert_eq!(eff.effective_volume_percent(), 40);
    assert!((eff.effective_volume_ratio() - 0.4).abs() < 1e-9);
}

#[test]
fn failed_sound_changes_restore_preference_and_saved_video() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    effects_themes(&root);
    let path = temp.path().join("movie.mp4");
    fs::write(&path, b"fixture").unwrap();
    let path = fs::canonicalize(path).unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (_, reject) = fake_worker(&service);
    service.set_video_volume(35).unwrap();
    service
        .apply_video(path.clone(), crate::media_library::Framing::default())
        .unwrap();
    let before = fs::read(&state).unwrap();
    *reject.lock().unwrap() = true;
    assert!(service.set_video_muted(false).is_err());
    assert!(service.set_video_volume(10).is_err());
    assert_eq!(fs::read(&state).unwrap(), before);
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    assert!(snapshot.video_muted);
    assert_eq!(snapshot.video_volume, 35);
    assert_eq!(snapshot.video.as_ref(), Some(&path));
    *reject.lock().unwrap() = false;
    service.set_video_muted(false).unwrap();
    assert!(
        !service
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .video_muted
    );
}

#[test]
fn failed_video_switch_keeps_the_previous_background_and_saved_state() {
    use crate::media_library::Framing;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let state_path = temp.path().join("state.json");
    let service = ThemeService::new(state_path.clone());
    let (_, reject) = fake_worker(&service);
    service
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    let before = fs::read(&state_path).unwrap();
    let movie = temp.path().join("video.webm");
    fs::write(&movie, b"fixture-video").unwrap();
    *reject.lock().unwrap() = true;
    assert!(
        service
            .apply_video(movie.clone(), Framing::default())
            .is_err()
    );
    assert_eq!(fs::read(&state_path).unwrap(), before);
    assert!(service.inner.lock().unwrap().video.is_none());
    *reject.lock().unwrap() = false;
    service.apply_video(movie, Framing::default()).unwrap();
    let before = fs::read(&state_path).unwrap();
    *reject.lock().unwrap() = true;
    assert!(
        service
            .select(root.to_str().unwrap(), Some(themes[1].id.clone()))
            .is_err()
    );
    assert_eq!(fs::read(&state_path).unwrap(), before);
    assert!(service.inner.lock().unwrap().video.is_some());
    let picture = temp.path().join("picture.png");
    image::RgbImage::new(4, 4).save(&picture).unwrap();
    assert!(service.apply_image(picture, Framing::default()).is_err());
    assert_eq!(fs::read(&state_path).unwrap(), before);
    assert!(service.inner.lock().unwrap().video.is_some());
    service.shutdown().unwrap();
    // Tray actions can race the first library snapshot after startup.
    let reloaded = ThemeService::new(state_path.clone());
    let (_, reject) = fake_worker(&reloaded);
    *reject.lock().unwrap() = true;
    assert!(
        reloaded
            .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
            .is_err()
    );
    assert_eq!(fs::read(state_path).unwrap(), before);
    assert!(reloaded.inner.lock().unwrap().video.is_some());
}

#[test]
fn wallpaper_engine_video_restores_origin_and_contain_adjustments() {
    use crate::media_library::{Framing, MediaMode};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    effects_themes(&root);
    let project = temp.path().join("431960/12345");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("video.mp4"), b"video fixture").unwrap();
    fs::write(
        project.join("project.json"),
        r#"{"type":"video","file":"video.mp4"}"#,
    )
    .unwrap();
    let project = fs::canonicalize(project).unwrap();
    let video = fs::canonicalize(project.join("video.mp4")).unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    let framing = Framing {
        mode: crate::media_library::FramingMode::Contain,
        flip_horizontal: true,
        zoom: 2.,
        x: 0.25,
        y: 0.75,
    };
    service
        .apply_video_source(video.clone(), framing, Some(project.clone()))
        .unwrap();
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    assert_eq!(
        crate::targets::codex::themes::mode_for_selection(snapshot.selected.as_deref()),
        MediaMode::WallpaperEngine
    );
    assert_eq!(snapshot.media_path(), Some(project.as_path()));
    assert_eq!(snapshot.video.as_ref(), Some(&video));
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(&format!("\"wallpaperFraming\":{}", framing.json()))
    );
    service.shutdown().unwrap();

    let restored = ThemeService::new(state.clone());
    let (scripts, reject) = fake_worker(&restored);
    let snapshot = restored.snapshot(root.to_str().unwrap()).unwrap();
    assert_eq!(snapshot.media_path(), Some(project.as_path()));
    // Wallpaper Engine videos carry full styling exactly like library videos.
    restored.set_effects(61, 72, true).unwrap();
    let script = scripts.lock().unwrap().last().unwrap().clone();
    assert!(script.contains(r#""ui":"full""#));
    assert!(script.contains(r#""mode":"contain""#));
    assert!(script.contains(r#""zoom":2.0"#));
    assert!(script.contains(r#""flipHorizontal":true"#));
    let before = fs::read(&state).unwrap();
    *reject.lock().unwrap() = true;
    assert!(
        restored
            .apply_video(video.clone(), Framing::default())
            .is_err()
    );
    assert_eq!(fs::read(&state).unwrap(), before);
    assert_eq!(
        restored
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .media_path(),
        Some(project.as_path())
    );
    *reject.lock().unwrap() = false;
    restored.apply_video(video.clone(), framing).unwrap();
    let snapshot = restored.snapshot(root.to_str().unwrap()).unwrap();
    assert_eq!(
        crate::targets::codex::themes::mode_for_selection(snapshot.selected.as_deref()),
        MediaMode::Videos
    );
    assert_eq!(snapshot.media_path(), Some(video.as_path()));
    let saved: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    assert!(saved["video"]["project"].is_null());
    restored.select(root.to_str().unwrap(), None).unwrap();
    assert!(
        restored
            .snapshot(root.to_str().unwrap())
            .unwrap()
            .media_path()
            .is_none()
    );
}

#[test]
fn invalid_wallpaper_engine_video_preserves_the_active_background() {
    use crate::media_library::Framing;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let project = temp.path().join("project");
    fs::create_dir(&project).unwrap();
    let video = project.join("video.mp4");
    fs::write(&video, b"fixture").unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    service
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    let before = fs::read(&state).unwrap();
    for (kind, file) in [
        ("scene", "video.mp4"),
        ("web", "video.mp4"),
        ("video", "../outside.mp4"),
    ] {
        fs::write(
            project.join("project.json"),
            json!({"type":kind,"file":file}).to_string(),
        )
        .unwrap();
        assert!(
            service
                .apply_video_source(video.clone(), Framing::default(), Some(project.clone()))
                .is_err()
        );
        assert_eq!(fs::read(&state).unwrap(), before);
    }
    assert_eq!(scripts.lock().unwrap().len(), 1);
    // A stale library selection must not apply a different declared video.
    fs::write(project.join("other.mp4"), b"other").unwrap();
    fs::write(
        project.join("project.json"),
        r#"{"type":"video","file":"other.mp4"}"#,
    )
    .unwrap();
    assert!(
        service
            .apply_video_source(video, Framing::default(), Some(project))
            .is_err()
    );
    assert_eq!(fs::read(state).unwrap(), before);
}

fn effects_themes(root: &Path) -> Vec<ThemeEntry> {
    for (name, mode) in [("one", "full"), ("two", "wallpaper-only")] {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("art.png"), b"fixture-image").unwrap();
        fs::write(
            dir.join("theme.json"),
            json!({
                "name": name, "image": "art.png", "ui": mode,
                "colors": {"panel": "rgba(1,2,3,0.05)"}, "media": {"opacity": 0.2}
            })
            .to_string(),
        )
        .unwrap();
    }
    scan(root).unwrap()
}

#[test]
fn editor_preserves_unknown_metadata_css_and_copies_external_backgrounds() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let service = ThemeService::new(temp.path().join("state.json"));
    let directory = root.to_str().unwrap();
    let original = service.read_document(directory, &themes[0].id).unwrap();
    let mut raw: Value = serde_json::from_str(&original.json).unwrap();
    let external = temp.path().join("outside.png");
    fs::write(&external, b"new-background").unwrap();
    raw["name"] = json!("Renamed");
    raw["version"] = json!("2.1.0");
    raw["futureParameter"] = json!({"keep": [1, 2, 3]});
    raw["image"] = json!(external.to_str().unwrap());
    let css = "body { color: red; }";
    service
        .save_document(directory, &original, &raw.to_string(), css)
        .unwrap();
    let saved = service.read_document(directory, &themes[0].id).unwrap();
    let saved_raw: Value = serde_json::from_str(&saved.json).unwrap();
    assert_eq!(saved_raw["name"], "Renamed");
    assert_eq!(saved_raw["version"], "2.1.0");
    assert_eq!(saved_raw["futureParameter"], raw["futureParameter"]);
    assert_eq!(saved_raw["colors"], raw["colors"]);
    assert_eq!(saved_raw["media"], raw["media"]);
    assert_eq!(saved.css.as_deref(), Some(css));
    let copied = saved_raw["image"].as_str().unwrap();
    assert!(!Path::new(copied).is_absolute());
    assert_eq!(
        fs::read(Path::new(&themes[0].id).join(copied)).unwrap(),
        b"new-background"
    );
    assert_eq!(fs::read(&external).unwrap(), b"new-background");
    let entry = scan(&root)
        .unwrap()
        .into_iter()
        .find(|theme| theme.id == themes[0].id)
        .unwrap();
    assert_eq!(entry.name, "Renamed");
    assert_eq!(entry.version, "2.1.0");
    assert!(service.inner.lock().unwrap().worker.is_none());
}

#[test]
fn editor_continuous_saves_refresh_the_baseline_and_keep_external_conflict_checks() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let service = ThemeService::new(temp.path().join("state.json"));
    let directory = root.to_str().unwrap();
    let original = service.read_document(directory, &themes[0].id).unwrap();
    let mut raw: Value = serde_json::from_str(&original.json).unwrap();
    let external = temp.path().join("outside.png");
    fs::write(&external, b"new-background").unwrap();
    raw["image"] = json!(external.to_str().unwrap());
    let (first, _) = service
        .save_document(directory, &original, &raw.to_string(), "")
        .unwrap();
    let first = first.unwrap();
    let path = Path::new(&first.id);
    assert_eq!(
        first.json,
        fs::read_to_string(path.join("theme.json")).unwrap()
    );
    assert!(first.css.is_none());
    raw = serde_json::from_str(&first.json).unwrap();
    assert!(!Path::new(raw["image"].as_str().unwrap()).is_absolute());
    fs::remove_file(&external).unwrap();
    raw["name"] = json!("Second autosave");
    let (second, _) = service
        .save_document(directory, &first, &raw.to_string(), "body {}")
        .unwrap();
    let second = second.unwrap();
    assert_eq!(
        second.json,
        fs::read_to_string(path.join("theme.json")).unwrap()
    );
    assert_eq!(second.css.as_deref(), Some("body {}"));
    assert!(
        service
            .save_document(directory, &first, &first.json, "")
            .is_err()
    );
    fs::write(path.join("theme.css"), "/* external change */").unwrap();
    assert!(
        service
            .save_document(directory, &second, &second.json, "body {}")
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(path.join("theme.css")).unwrap(),
        "/* external change */"
    );
    assert!(service.inner.lock().unwrap().worker.is_none());
}

#[test]
fn editor_rejects_stale_or_invalid_files_without_partial_writes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let service = ThemeService::new(temp.path().join("state.json"));
    let directory = root.to_str().unwrap();
    let original = service.read_document(directory, &themes[0].id).unwrap();
    let path = Path::new(&themes[0].id);
    for invalid in [
        "{",
        "[]",
        r#"{"name":"","image":"art.png"}"#,
        r#"{"name":"test","image":"missing.png"}"#,
    ] {
        assert!(
            service
                .save_document(directory, &original, invalid, "body {}")
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(path.join("theme.json")).unwrap(),
            original.json
        );
        assert!(!path.join("theme.css").exists());
    }
    assert!(
        service
            .save_document(directory, &original, &original.json, "body {")
            .is_err()
    );
    assert!(!path.join("theme.css").exists());
    fs::write(path.join("theme.css"), "/* changed externally */").unwrap();
    assert!(
        service
            .save_document(directory, &original, &original.json, "body {}")
            .is_err()
    );
    assert_eq!(
        fs::read_to_string(path.join("theme.css")).unwrap(),
        "/* changed externally */"
    );
    fs::remove_file(path.join("theme.css")).unwrap();
    fs::write(path.join("theme.json"), "{}").unwrap();
    assert!(
        service
            .save_document(directory, &original, &original.json, "body {}")
            .is_err()
    );
    assert_eq!(fs::read_to_string(path.join("theme.json")).unwrap(), "{}");
}

#[test]
fn editor_reapplies_active_theme_and_keeps_saved_files_on_transport_failure() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let service = ThemeService::new(temp.path().join("state.json"));
    let directory = root.to_str().unwrap();
    let (scripts, reject) = fake_worker(&service);
    service
        .select(directory, Some(themes[0].id.clone()))
        .unwrap();
    let original = service.read_document(directory, &themes[0].id).unwrap();
    let mut raw: Value = serde_json::from_str(&original.json).unwrap();
    raw["name"] = json!("Edited live");
    service
        .save_document(directory, &original, &raw.to_string(), "")
        .unwrap();
    assert_eq!(scripts.lock().unwrap().len(), 2);
    assert!(scripts.lock().unwrap()[1].contains("Edited live"));
    let original = service.read_document(directory, &themes[0].id).unwrap();
    *reject.lock().unwrap() = true;
    raw["version"] = json!("3.0");
    let result = service
        .save_document(directory, &original, &raw.to_string(), "")
        .unwrap();
    assert!(result.1.contains("mock transport failure"));
    assert!(
        service
            .take_error()
            .unwrap()
            .contains("mock transport failure")
    );
    let saved: Value = serde_json::from_str(
        &service
            .read_document(directory, &themes[0].id)
            .unwrap()
            .json,
    )
    .unwrap();
    assert_eq!(saved["version"], "3.0");
    assert!(!Path::new(&themes[0].id).join("theme.css").exists());
}

#[test]
fn editing_an_inactive_theme_only_saves_its_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let directory = root.to_str().unwrap();
    let (scripts, _) = fake_worker(&service);
    service
        .select(directory, Some(themes[0].id.clone()))
        .unwrap();
    let before = fs::read(&state).unwrap();
    let original = service.read_document(directory, &themes[1].id).unwrap();
    let mut raw: Value = serde_json::from_str(&original.json).unwrap();
    raw["name"] = json!("Edited without switching");
    raw["focusX"] = json!(0.25);
    service
        .save_document(directory, &original, &raw.to_string(), "")
        .unwrap();
    assert_eq!(scripts.lock().unwrap().len(), 1);
    assert_eq!(fs::read(&state).unwrap(), before);
    let saved = service.read_document(directory, &themes[1].id).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&saved.json).unwrap()["focusX"],
        0.25
    );
}

#[cfg(windows)]
#[test]
fn read_only_theme_edits_apply_to_the_active_theme_without_writing() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let service = ThemeService::new(temp.path().join("state.json"));
    let directory = root.to_str().unwrap();
    let (scripts, _) = fake_worker(&service);
    service
        .select(directory, Some(themes[0].id.clone()))
        .unwrap();
    let original = service.read_document(directory, &themes[0].id).unwrap();
    let path = Path::new(&original.id).join("theme.json");
    let permissions = fs::metadata(&path).unwrap().permissions();
    let mut read_only = permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&path, read_only).unwrap();
    let mut draft: Value = serde_json::from_str(&original.json).unwrap();
    draft["name"] = json!("Temporary visible edit");
    let result = service.save_document(
        directory,
        &original,
        &draft.to_string(),
        ".temporary-test { color: red; }",
    );
    fs::set_permissions(&path, permissions).unwrap();
    let (persisted, _) = result.unwrap();
    assert!(persisted.is_none());
    assert_eq!(fs::read_to_string(path).unwrap(), original.json);
    assert!(!Path::new(&original.id).join("theme.css").exists());
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains("Temporary visible edit")
    );

    service.set_effects(35, 90, true).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(".temporary-test")
    );
    service
        .save_document(directory, &original, &original.json, "")
        .unwrap();
    assert!(
        !scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(".temporary-test")
    );
    service
        .select(directory, Some(themes[1].id.clone()))
        .unwrap();
    service.select(directory, Some(original.id)).unwrap();
    assert!(
        !scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains("Temporary visible edit")
    );
}

#[test]
fn media_deletion_preserves_unselected_background_and_disables_the_deleted_active_file() {
    use crate::media_library::{Framing, MediaLibrary, MediaMode};
    for mode in [MediaMode::Images, MediaMode::Videos] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("media");
        fs::create_dir(&root).unwrap();
        let extension = if mode == MediaMode::Images {
            "png"
        } else {
            "mp4"
        };
        let active = root.join(format!("active.{extension}"));
        let other = root.join(format!("other.{extension}"));
        if mode == MediaMode::Images {
            image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 40, 60, 255]))
                .save(&active)
                .unwrap();
        } else {
            fs::write(&active, b"video").unwrap();
        }
        fs::write(&other, b"other").unwrap();
        let state = temp.path().join("theme-state.json");
        let service = ThemeService::new(state.clone());
        let (scripts, _) = fake_worker(&service);
        if mode == MediaMode::Images {
            service
                .apply_image(active.clone(), Framing::default())
                .unwrap();
        } else {
            service
                .apply_video(active.clone(), Framing::default())
                .unwrap();
        }
        let before = fs::read(&state).unwrap();
        let media = MediaLibrary::new(temp.path().join("media-library.json"));
        let framing = Framing {
            zoom: 1.5,
            ..Default::default()
        };
        media.save_framing(&active, framing).unwrap();
        // A failed batch must not remove the valid first file.
        let outside = temp.path().join(format!("outside.{extension}"));
        fs::write(&outside, b"outside").unwrap();
        assert!(
            service
                .delete_media(
                    &media,
                    mode,
                    root.to_str().unwrap(),
                    &[other.clone(), outside]
                )
                .is_err()
        );
        assert!(other.is_file());
        service
            .delete_media(&media, mode, root.to_str().unwrap(), &[other])
            .unwrap();
        assert_eq!(fs::read(&state).unwrap(), before);
        assert_eq!(scripts.lock().unwrap().len(), 1);
        assert!(active.is_file());
        service
            .delete_media(
                &media,
                mode,
                root.to_str().unwrap(),
                std::slice::from_ref(&active),
            )
            .unwrap();
        assert!(!active.exists());
        let library = service.inner.lock().unwrap();
        assert!(library.worker.is_none());
        assert!(library.selected.is_none());
        let saved: Value = serde_json::from_slice(&fs::read(state).unwrap()).unwrap();
        assert!(saved["selected"].is_null());
        // Keep path-bound framing for a future replacement at the same path.
        let preferences: Value =
            serde_json::from_slice(&fs::read(temp.path().join("media-library.json")).unwrap())
                .unwrap();
        assert_eq!(preferences["framing"].as_object().unwrap().len(), 1);
    }
}

#[test]
fn theme_deletion_validates_the_entire_batch_and_protects_library_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let service = ThemeService::new(temp.path().join("state.json"));
    let directory = root.to_str().unwrap();
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("theme.json"), "{}").unwrap();
    assert!(
        service
            .read_document(directory, outside.to_str().unwrap())
            .is_err()
    );
    assert!(
        service
            .delete_themes(
                directory,
                &[themes[0].id.clone(), outside.to_string_lossy().into_owned()]
            )
            .is_err()
    );
    assert!(Path::new(&themes[0].id).is_dir());
    assert!(outside.join("theme.json").is_file());
    fs::write(root.join("theme.json"), "{}").unwrap();
    assert!(
        service
            .delete_themes(directory, &[directory.into()])
            .is_err()
    );
    assert!(root.join("theme.json").is_file());
    fs::remove_file(root.join("theme.json")).unwrap();
    let nested = Path::new(&themes[0].id).join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("theme.json"), "{}").unwrap();
    assert!(
        service
            .delete_themes(directory, &[themes[0].id.clone()])
            .is_err()
    );
    assert!(nested.join("theme.json").is_file());
    service
        .delete_themes(
            directory,
            &[themes[0].id.clone(), nested.to_string_lossy().into_owned()],
        )
        .unwrap();
    assert!(!Path::new(&themes[0].id).exists());
    assert!(Path::new(&themes[1].id).is_dir());
}

#[test]
fn deleting_a_shared_video_file_also_stops_its_wallpaper_engine_background() {
    use crate::media_library::{Framing, MediaLibrary, MediaMode};
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("12345");
    fs::create_dir(&project).unwrap();
    let video = project.join("movie.mp4");
    fs::write(&video, b"video").unwrap();
    fs::write(
        project.join("project.json"),
        r#"{"type":"video","file":"movie.mp4"}"#,
    )
    .unwrap();
    let service = ThemeService::new(temp.path().join("state.json"));
    fake_worker(&service);
    service
        .apply_video_source(video.clone(), Framing::default(), Some(project.clone()))
        .unwrap();
    let media = MediaLibrary::new(temp.path().join("preferences.json"));
    // The file was explicitly added as a video library source as well.
    service
        .delete_media(
            &media,
            MediaMode::Videos,
            project.to_str().unwrap(),
            std::slice::from_ref(&video),
        )
        .unwrap();
    assert!(!video.exists());
    assert!(project.join("project.json").is_file());
    let library = service.inner.lock().unwrap();
    assert!(library.selected.is_none());
    assert!(library.worker.is_none());
}

#[test]
fn deleting_the_active_theme_stops_worker_and_preserves_global_effects() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let service = ThemeService::new(temp.path().join("state.json"));
    let directory = root.to_str().unwrap();
    fake_worker(&service);
    service
        .select(directory, Some(themes[0].id.clone()))
        .unwrap();
    service.set_effects(64, 82, true).unwrap();
    service
        .delete_themes(directory, &[themes[0].id.clone()])
        .unwrap();
    let snapshot = service.snapshot(directory).unwrap();
    assert!(snapshot.selected.is_none());
    assert_eq!(snapshot.status, ThemeStatus::Off);
    assert_eq!(
        (
            snapshot.transparency,
            snapshot.wallpaper_reveal,
            snapshot.full_ui
        ),
        (64, 82, true)
    );
    let local_themes: Vec<_> = snapshot
        .themes
        .iter()
        .filter(|entry| Path::new(&entry.id).starts_with(&root))
        .collect();
    assert_eq!(local_themes.len(), 1);
    assert!(service.inner.lock().unwrap().worker.is_none());
    let saved: Value =
        serde_json::from_slice(&fs::read(temp.path().join("state.json")).unwrap()).unwrap();
    assert!(saved["selected"].is_null());
    assert_eq!(saved["effects"]["panelTransparency"], 64);
}

#[test]
fn retired_web_wallpaper_selection_is_cleared_without_losing_effects() {
    let temp = tempfile::tempdir().unwrap();
    let state_path = temp.path().join("state.json");
    let root = temp.path().join("Themes");
    fs::create_dir(&root).unwrap();
    fs::write(
        &state_path,
        json!({
            "selected": format!("wallpaper-engine-web:{}", temp.path().join("workshop/123").display()),
            "effects": {"panelTransparency": 64, "wallpaperReveal": 82, "fullUi": true}
        })
        .to_string(),
    )
    .unwrap();

    let service = ThemeService::new(state_path.clone());
    let snapshot = service.snapshot(root.to_str().unwrap()).unwrap();
    assert!(snapshot.selected.is_none());
    assert_eq!(snapshot.status, ThemeStatus::Off);
    assert_eq!(snapshot.transparency, 64);
    assert_eq!(snapshot.wallpaper_reveal, 82);
    assert!(snapshot.full_ui);
    assert!(service.inner.lock().unwrap().worker.is_none());
    let saved: Value = serde_json::from_slice(&fs::read(state_path).unwrap()).unwrap();
    assert!(saved["selected"].is_null());
    assert_eq!(saved["effects"]["panelTransparency"], 64);
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn web_wallpaper_selection_transparency_and_restore_use_the_project_path() {
    use crate::media_library::LiveWallpaperKind;
    let temp = tempfile::tempdir().unwrap();
    let themes = temp.path().join("Themes");
    let project = temp.path().join("Workshop");
    fs::create_dir(&themes).unwrap();
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("project.json"),
        r#"{"type":"web","file":"index.html"}"#,
    )
    .unwrap();
    fs::write(project.join("index.html"), "<!doctype html>").unwrap();
    let project = fs::canonicalize(project).unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, reject) = fake_worker(&service);
    let framing = crate::media_library::Framing {
        mode: crate::media_library::FramingMode::Contain,
        zoom: 1.5,
        ..Default::default()
    };
    service
        .apply_live_wallpaper(project.clone(), LiveWallpaperKind::Web, framing)
        .unwrap();
    service.set_video_volume(34).unwrap();
    service.set_video_muted(false).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .contains(r#""volume":34"#)
    );
    service.set_effects(45, 72, false).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains("\"opacity\":0.72")
    );
    let snapshot = service.snapshot(themes.to_str().unwrap()).unwrap();
    assert!(snapshot.web_active());
    assert_eq!(snapshot.media_path(), Some(project.as_path()));
    assert!(snapshot.video.is_none());
    let performance = WallpaperPerformance {
        quality: WallpaperQuality::High,
        fps: Some(24),
        ..Default::default()
    };
    service.set_wallpaper_performance(performance).unwrap();
    {
        let scripts = scripts.lock().unwrap();
        let header = scripts.last().unwrap().lines().next().unwrap();
        assert!(header.contains(r#""quality":"high""#));
        assert!(header.contains(r#""fps":24"#));
        assert!(header.contains(r#""volume":34"#));
    }
    *reject.lock().unwrap() = true;
    assert!(
        service
            .set_wallpaper_performance(WallpaperPerformance {
                fps: Some(60),
                ..performance
            })
            .is_err()
    );
    assert_eq!(
        service.inner.lock().unwrap().wallpaper_performance,
        performance
    );
    assert!(
        service
            .apply_live_wallpaper(project.clone(), LiveWallpaperKind::Web, Default::default())
            .is_err()
    );
    assert_eq!(
        service.snapshot(themes.to_str().unwrap()).unwrap().selected,
        snapshot.selected
    );
    drop(service);
    let service = ThemeService::new(state);
    fake_worker(&service);
    let unavailable = temp.path().join("unavailable-themes");
    fs::write(&unavailable, "not a directory").unwrap();
    let restored = service.snapshot(unavailable.to_str().unwrap()).unwrap();
    assert_eq!(restored.selected, snapshot.selected);
    assert!(restored.library_error.is_some());
    assert_eq!(service.inner.lock().unwrap().web_framing, framing);
    assert!(!restored.video_muted);
    assert_eq!(restored.video_volume, 34);
    service.select(themes.to_str().unwrap(), None).unwrap();
    assert!(
        !service
            .snapshot(themes.to_str().unwrap())
            .unwrap()
            .web_active()
    );
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn scene_wallpaper_restores_its_project_and_survives_a_failed_web_switch() {
    use crate::media_library::{Framing, LiveWallpaperKind};

    let temp = tempfile::tempdir().unwrap();
    let state = temp.path().join("state.json");
    let themes = temp.path().join("Themes");
    let scene = temp.path().join("Scene");
    let web = temp.path().join("Web");
    for folder in [&themes, &scene, &web] {
        fs::create_dir(folder).unwrap();
    }
    fs::write(
        scene.join("project.json"),
        r#"{"type":"scene","file":"scene.json"}"#,
    )
    .unwrap();
    fs::write(scene.join("scene.pkg"), b"test package").unwrap();
    fs::write(
        web.join("project.json"),
        r#"{"type":"web","file":"index.html"}"#,
    )
    .unwrap();
    fs::write(web.join("index.html"), "<!doctype html>").unwrap();
    let scene = fs::canonicalize(scene).unwrap();

    let service = ThemeService::new(state.clone());
    let (_, reject) = fake_worker(&service);
    let framing = Framing {
        zoom: 1.5,
        ..Default::default()
    };
    service
        .apply_live_wallpaper(scene.clone(), LiveWallpaperKind::Scene, framing)
        .unwrap();
    *reject.lock().unwrap() = true;
    assert!(
        service
            .apply_live_wallpaper(web, LiveWallpaperKind::Web, Framing::default())
            .is_err()
    );
    drop(service);

    let service = ThemeService::new(state);
    let (scripts, _) = fake_worker(&service);
    let snapshot = service.snapshot(themes.to_str().unwrap()).unwrap();
    assert_eq!(snapshot.media_path(), Some(scene.as_path()));
    assert!(snapshot.web_active());
    assert_eq!(service.inner.lock().unwrap().web_framing, framing);
    let scripts = scripts.lock().unwrap();
    let header = scripts.last().unwrap().lines().next().unwrap();
    let metadata: Value =
        serde_json::from_str(header.strip_prefix(web_wallpaper::SCRIPT_PREFIX).unwrap()).unwrap();
    assert_eq!(metadata["scene"], true);
}

#[test]
fn effects_survive_theme_switches_off_and_service_restart() {
    let temp = tempfile::tempdir().unwrap();
    let state_path = temp.path().join("state.json");
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let directory = root.to_str().unwrap();
    let service = ThemeService::new(state_path.clone());
    let (scripts, _) = fake_worker(&service);
    service
        .select(directory, Some(themes[0].id.clone()))
        .unwrap();
    let first = scripts.lock().unwrap()[0].clone();
    assert!(first.contains(r#""ui":"wallpaper-only""#));
    assert!(first.contains(r#""userTransparency":30"#));
    assert!(first.contains(r#""opacity":1.0"#));
    service.set_effects(83, 42, true).unwrap();
    service
        .select(directory, Some(themes[1].id.clone()))
        .unwrap();
    let snapshot = service.snapshot(directory).unwrap();
    assert_eq!(
        (
            snapshot.transparency,
            snapshot.wallpaper_reveal,
            snapshot.full_ui
        ),
        (83, 42, true)
    );
    service.select(directory, None).unwrap();
    let snapshot = service.snapshot(directory).unwrap();
    assert_eq!(
        (
            snapshot.transparency,
            snapshot.wallpaper_reveal,
            snapshot.full_ui
        ),
        (83, 42, true)
    );
    fake_worker(&service);
    service
        .select(directory, Some(themes[0].id.clone()))
        .unwrap();
    drop(service);

    let restored = ThemeService::new(state_path.clone());
    let (scripts, _) = fake_worker(&restored);
    let snapshot = restored.snapshot(directory).unwrap();
    assert_eq!(
        (
            snapshot.transparency,
            snapshot.wallpaper_reveal,
            snapshot.full_ui
        ),
        (83, 42, true)
    );
    assert_eq!(snapshot.selected, Some(themes[0].id.clone()));
    let script = scripts.lock().unwrap()[0].clone();
    assert!(script.contains(r#""userTransparency":83"#));
    assert!(script.contains(r#""opacity":0.42"#));
    assert!(script.contains(r#""ui":"full""#));
    restored.set_effects(60, 75, false).unwrap();
    restored.select(directory, None).unwrap();
    drop(restored);

    // Selecting before the first snapshot must also load sticky preferences.
    let direct = ThemeService::new(state_path);
    fake_worker(&direct);
    direct
        .select(directory, Some(themes[1].id.clone()))
        .unwrap();
    let snapshot = direct.snapshot(directory).unwrap();
    assert_eq!(
        (
            snapshot.transparency,
            snapshot.wallpaper_reveal,
            snapshot.full_ui
        ),
        (60, 75, false)
    );
}

#[test]
fn effects_migrate_to_global_state_even_when_old_theme_disappears() {
    let temp = tempfile::tempdir().unwrap();
    let state_path = temp.path().join("state.json");
    fs::write(
        &state_path,
        json!({
            "selected": "removed", "transparency": {"removed": 83}, "fullUi": {"removed": false}
        })
        .to_string(),
    )
    .unwrap();
    let service = ThemeService::new(state_path.clone());
    let snapshot = service.snapshot(temp.path().to_str().unwrap()).unwrap();
    assert_eq!(snapshot.transparency, 83);
    assert!(!snapshot.full_ui);
    assert!(service.inner.lock().unwrap().worker.is_none());
    let saved: Value = serde_json::from_slice(&fs::read(state_path).unwrap()).unwrap();
    assert_eq!(saved["effects"]["panelTransparency"], 83);
    assert!(saved["selected"].is_null());
}

#[test]
fn failed_effects_apply_restores_all_saved_values_and_rejects_invalid_ranges() {
    let temp = tempfile::tempdir().unwrap();
    let state_path = temp.path().join("state.json");
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let service = ThemeService::new(state_path.clone());
    let (scripts, reject) = fake_worker(&service);
    service
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    service.set_effects(40, 65, false).unwrap();
    let before = fs::read(&state_path).unwrap();
    *reject.lock().unwrap() = true;
    assert!(service.set_effects(80, 10, true).is_err());
    assert_eq!(before, fs::read(&state_path).unwrap());
    assert_eq!(
        service.inner.lock().unwrap().effects,
        Effects {
            transparency: 40,
            wallpaper_reveal: 65,
            full_ui: false,
            ..Effects::default()
        }
    );
    let count = scripts.lock().unwrap().len();
    assert!(service.set_effects(101, 10, true).is_err());
    assert!(service.set_effects(10, 101, true).is_err());
    assert_eq!(scripts.lock().unwrap().len(), count);
    // A disk failure must not reach the renderer or change in-memory effects.
    {
        let mut library = service.inner.lock().unwrap();
        library.state_path = root;
    }
    assert!(service.set_effects(80, 10, true).is_err());
    assert_eq!(scripts.lock().unwrap().len(), count);
    assert_eq!(
        service.inner.lock().unwrap().effects,
        Effects {
            transparency: 40,
            wallpaper_reveal: 65,
            full_ui: false,
            ..Effects::default()
        }
    );
}

#[test]
fn media_styles_are_stored_per_item_and_apply_full_css_without_a_theme_folder() {
    use crate::media_library::{Framing, MediaLibrary};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let source = temp.path().join("styled.png");
    let other = temp.path().join("other.png");
    for path in [&source, &other] {
        image::RgbaImage::from_pixel(3, 2, image::Rgba([20, 40, 60, 255]))
            .save(path)
            .unwrap();
    }
    let source = fs::canonicalize(source).unwrap();
    let other = fs::canonicalize(other).unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    service
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    service.set_effects(45, 80, false).unwrap();
    service
        .apply_image(source.clone(), Framing::default())
        .unwrap();
    let id = format!("image:{}", source.display());
    let document = service.read_document(root.to_str().unwrap(), &id).unwrap();
    assert!(document.is_media());
    assert_eq!(
        serde_json::from_str::<Value>(&document.json).unwrap(),
        json!({})
    );
    assert!(document.css.is_none());
    service
        .save_document(
            root.to_str().unwrap(),
            &document,
            r##"{"colors":{"bg":"#123456"},"image":"evil.png","id":"x"}"##,
            "[data-ds-part=\"root\"] { color: red; }",
        )
        .unwrap();
    // Nothing is written next to the picture; the sheet has its own directory.
    assert!(!temp.path().join("theme.css").exists());
    let saved = MediaLibrary::new(temp.path().join("media-library.json"));
    let style = saved.style(&source).unwrap().unwrap();
    assert!(!style.full_ui);
    assert_eq!(style.json, json!({"colors": {"bg": "#123456"}}));
    let sheets: Vec<_> = fs::read_dir(temp.path().join("media-styles"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(sheets.len(), 1);
    // A stored style stays dormant until this item's own switch is on.
    let script = scripts.lock().unwrap().last().unwrap().clone();
    assert!(script.contains(r#""ui":"wallpaper-only""#));
    assert!(!script.contains("color: red"));
    service.set_effects(45, 80, true).unwrap();
    let script = scripts.lock().unwrap().last().unwrap().clone();
    assert!(script.contains(r#""ui":"full""#));
    assert!(script.contains("color: red !important;"));
    assert!(script.contains(r#""explicitColorKeys":["bg"]"#));
    // Loader-derived fields always win over the stored document.
    assert!(!script.contains("evil.png"));
    assert!(script.contains(&format!("\"image\":{}", json!(source))));
    // The switch and the style belong to this picture alone.
    service
        .apply_image(other.clone(), Framing::default())
        .unwrap();
    let script = scripts.lock().unwrap().last().unwrap().clone();
    assert!(script.contains(r#""ui":"wallpaper-only""#));
    assert!(!script.contains("color: red"));
    // A renamed file is a new item; the stored style does not follow it.
    let moved = temp.path().join("renamed.png");
    fs::rename(&source, &moved).unwrap();
    let moved = fs::canonicalize(moved).unwrap();
    service
        .apply_image(moved.clone(), Framing::default())
        .unwrap();
    let script = scripts.lock().unwrap().last().unwrap().clone();
    assert!(script.contains(r#""ui":"wallpaper-only""#));
    assert!(!script.contains("color: red"));
    // The stored style is unchanged and still used by the original path.
    assert!(saved.style(&moved).unwrap().is_none());
    assert!(saved.style(&source).unwrap().is_some());
    // The theme editor reports external changes instead of overwriting them.
    let document = service.read_document(root.to_str().unwrap(), &id).unwrap();
    saved
        .save_style(&source, &json!({"colors": {"bg": "#654321"}}), "")
        .unwrap();
    assert!(
        service
            .save_document(root.to_str().unwrap(), &document, "{}", "")
            .is_err()
    );
    service.shutdown().unwrap();
}

#[test]
fn editor_effects_share_main_preferences_and_reject_a_stale_wallpaper() {
    use crate::media_library::Framing;
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first.mp4");
    let second = temp.path().join("second.mp4");
    for file in [&first, &second] {
        fs::write(file, b"video fixture").unwrap();
    }
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    service.apply_video(first, Framing::default()).unwrap();
    let snapshot = service.snapshot("").unwrap();
    let id = snapshot.selected.as_deref().unwrap();
    let initial = EditorEffects::from(&snapshot);
    let adjusted = EditorEffects {
        panel: 55,
        wallpaper: 70,
        blur: 10,
        composer: ComposerTransparency {
            normal: 92,
            occluded: 18,
        },
        volume: 41,
        muted: false,
        ..initial
    };
    service.save_editor_effects(id, initial, adjusted).unwrap();
    assert!(EditorEffects::from(&service.snapshot("").unwrap()) == adjusted);
    let script = scripts.lock().unwrap().last().unwrap().clone();
    assert!(script.contains(r#""userTransparency":55"#));
    assert!(script.contains(r#""wallpaperBlur":10"#));
    assert!(script.contains(r#""composerTransparency":92"#));
    assert!(script.contains(r#""composerOccludedTransparency":18"#));
    assert!(script.contains(r#""volume":0.41"#));
    service.save_editor_effects(id, adjusted, initial).unwrap();
    assert!(EditorEffects::from(&service.snapshot("").unwrap()) == initial);
    service.save_editor_effects(id, initial, adjusted).unwrap();
    service.apply_video(second, Framing::default()).unwrap();
    assert!(service.save_editor_effects(id, adjusted, initial).is_err());
    assert!(EditorEffects::from(&service.snapshot("").unwrap()) == adjusted);
    service.shutdown().unwrap();
    let restored = ThemeService::new(state);
    let (_scripts, _) = fake_worker(&restored);
    assert!(EditorEffects::from(&restored.snapshot("").unwrap()) == adjusted);
    restored.shutdown().unwrap();
}

#[test]
fn media_editor_full_style_switch_keeps_defaults_without_activating_another_item() {
    use crate::media_library::Framing;
    let temp = tempfile::tempdir().unwrap();
    let active = temp.path().join("active.mp4");
    let other = temp.path().join("other.mp4");
    for path in [&active, &other] {
        fs::write(path, b"video fixture").unwrap();
    }
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    service.apply_video(active, Framing::default()).unwrap();
    let selected = service.snapshot("").unwrap().selected.unwrap();
    let other_id = format!("video:{}", other.display());
    let count = scripts.lock().unwrap().len();
    let original = service.read_document("", &other_id).unwrap();
    let (updated, _) = service
        .save_editor_document("", &original, &original.json, "", (None, Some(true)))
        .unwrap();
    let updated = updated.unwrap();
    assert_eq!(updated.json, original.json);
    let reopened = ThemeService::new(state)
        .read_document("", &other_id)
        .unwrap();
    assert_eq!(reopened.json, original.json);
    assert!(reopened.full_ui);
    service
        .save_editor_document("", &updated, &updated.json, "", (None, Some(false)))
        .unwrap();
    assert!(!service.read_document("", &other_id).unwrap().full_ui);
    assert_eq!(
        service.snapshot("").unwrap().selected.as_deref(),
        Some(selected.as_str())
    );
    assert_eq!(scripts.lock().unwrap().len(), count);
    service.shutdown().unwrap();
}

#[test]
fn resetting_media_sections_preserves_the_other_sections_and_the_full_style_switch() {
    use crate::media_library::{Framing, MediaLibrary};
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("reset.png");
    image::RgbaImage::from_pixel(3, 2, image::Rgba([20, 40, 60, 255]))
        .save(&source)
        .unwrap();
    fs::write(temp.path().join("theme.css"), "body { color: hotpink; }").unwrap();
    let source = fs::canonicalize(source).unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    service
        .apply_image(source.clone(), Framing::default())
        .unwrap();
    let id = format!("image:{}", source.display());
    let document = service.read_document("", &id).unwrap();
    assert_eq!(document.json, super::editor::DEFAULT_MEDIA_JSON);
    assert!(document.css.is_none());
    service.set_effects(30, 100, true).unwrap();
    let script = scripts.lock().unwrap().last().unwrap().clone();
    assert!(script.contains(r#""ui":"full""#));
    assert!(!script.contains("color: hotpink"));
    let document = service.read_document("", &id).unwrap();
    service
        .save_document(
            "",
            &document,
            r##"{"colors":{"text":"#111111"}}"##,
            "body { color: red; }",
        )
        .unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains("color: red")
    );
    let media = MediaLibrary::new(temp.path().join("media-library.json"));
    assert!(media.style(&source).unwrap().is_some());

    let styled = service.read_document("", &id).unwrap();
    let css = styled.css.as_deref().unwrap();
    let frame = Framing {
        zoom: 1.5,
        flip_horizontal: true,
        ..Framing::default()
    };
    service
        .save_editor_document("", &styled, &styled.json, css, (Some(frame), None))
        .unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""flipHorizontal":true"#)
    );
    service
        .save_document("", &styled, super::editor::DEFAULT_MEDIA_JSON, css)
        .unwrap();
    let reset = service.read_document("", &id).unwrap();
    assert_eq!(reset.css, styled.css);
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""flipHorizontal":true"#)
    );

    service.save_document("", &reset, &reset.json, "").unwrap();
    let cleared = service.read_document("", &id).unwrap();
    assert_eq!(cleared.json, reset.json);
    assert!(cleared.css.is_none());
    assert!(media.style(&source).unwrap().unwrap().full_ui);
    assert!(
        !scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains("color: red")
    );
    service
        .save_editor_document(
            "",
            &cleared,
            &cleared.json,
            "",
            (Some(Framing::default()), None),
        )
        .unwrap();
    assert_eq!(service.read_document("", &id).unwrap().json, cleared.json);
    assert!(service.snapshot("").unwrap().full_ui);
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""flipHorizontal":false"#)
    );
    service.shutdown().unwrap();
}

#[test]
fn wallpaper_engine_projects_resolve_their_style_like_their_framing() {
    use crate::media_library::Framing;
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("431960/777");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("video.mp4"), b"video fixture").unwrap();
    fs::write(
        project.join("project.json"),
        r#"{"type":"video","file":"video.mp4"}"#,
    )
    .unwrap();
    let project = fs::canonicalize(project).unwrap();
    let video = fs::canonicalize(project.join("video.mp4")).unwrap();
    assert_eq!(
        editor::media_style_key(&format!("wallpaper-engine:{}", project.display())).as_deref(),
        Some(video.as_path())
    );
    assert_eq!(
        editor::media_style_key(&format!("wallpaper-engine-live-web:{}", project.display()))
            .as_deref(),
        Some(project.as_path())
    );
    assert_eq!(
        editor::media_style_key(&format!("video:{}", video.display())).as_deref(),
        Some(video.as_path())
    );
    assert!(editor::media_style_key("C:\\Themes\\MyTheme").is_none());
    assert!(editor::media_style_key("image:relative.png").is_none());

    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    service
        .apply_video_source(video.clone(), Framing::default(), Some(project.clone()))
        .unwrap();
    let document = service
        .read_document("", &format!("wallpaper-engine:{}", project.display()))
        .unwrap();
    assert!(document.is_media());
    service
        .save_document(
            "",
            &document,
            "{}",
            "[data-ds-part=\"root\"] { color: blue; }",
        )
        .unwrap();
    assert!(
        !scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains("color: blue")
    );
    service.set_effects(30, 100, true).unwrap();
    let script = scripts.lock().unwrap().last().unwrap().clone();
    assert!(script.contains(r#""ui":"full""#));
    assert!(script.contains("color: blue !important;"));
    service.shutdown().unwrap();
}

#[test]
fn damaged_state_files_fall_back_to_their_last_valid_copy() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (_scripts, _) = fake_worker(&service);
    service
        .select(root.to_str().unwrap(), Some(themes[0].id.clone()))
        .unwrap();
    service.set_effects(41, 70, false).unwrap();
    service.shutdown().unwrap();
    drop(service);
    // The backup is the previous valid document, here the state before the edit.
    let previous = fs::read(state.with_extension("json.bak")).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&previous).unwrap()["effects"]["panelTransparency"],
        30
    );
    fs::write(&state, b"{broken").unwrap();
    let restored = ThemeService::new(state.clone());
    let (restored_scripts, _) = fake_worker(&restored);
    let snapshot = restored.snapshot(root.to_str().unwrap()).unwrap();
    assert_eq!(snapshot.selected.as_deref(), Some(themes[0].id.as_str()));
    assert_eq!(snapshot.transparency, 30);
    assert_eq!(restored_scripts.lock().unwrap().len(), 1);
    // A damaged document never replaces the valid backup.
    restored.set_effects(42, 70, false).unwrap();
    assert_eq!(
        fs::read(state.with_extension("json.bak")).unwrap(),
        previous
    );
    restored.set_effects(43, 70, false).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(state.with_extension("json.bak")).unwrap())
            .unwrap()["effects"]["panelTransparency"],
        42
    );
    restored.shutdown().unwrap();
}

#[test]
fn a_stored_live_wallpaper_style_is_applied_on_restore() {
    use crate::media_library::LiveWallpaperKind;
    let temp = tempfile::tempdir().unwrap();
    let themes = temp.path().join("Themes");
    let project = temp.path().join("Workshop");
    fs::create_dir(&themes).unwrap();
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("project.json"),
        r#"{"type":"web","file":"index.html"}"#,
    )
    .unwrap();
    fs::write(project.join("index.html"), "<!doctype html>").unwrap();
    let project = fs::canonicalize(project).unwrap();
    let state = temp.path().join("state.json");
    let service = ThemeService::new(state.clone());
    let (scripts, _) = fake_worker(&service);
    service
        .apply_live_wallpaper(
            project.clone(),
            LiveWallpaperKind::Web,
            crate::media_library::Framing::default(),
        )
        .unwrap();
    service.set_effects(30, 100, true).unwrap();
    assert!(
        scripts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(r#""ui":"full""#)
    );
    service.shutdown().unwrap();
    drop(service);
    // Restoring runs before `selected` is set; the style must still be found.
    let restored = ThemeService::new(state.clone());
    let (restored_scripts, _) = fake_worker(&restored);
    let snapshot = restored.snapshot(themes.to_str().unwrap()).unwrap();
    assert!(snapshot.web_active());
    assert!(snapshot.full_ui);
    let script = restored_scripts.lock().unwrap().last().unwrap().clone();
    assert!(
        script.contains(r#""ui":"full""#),
        "the stored full-style switch must apply on the first restore"
    );
    restored.shutdown().unwrap();
}

#[test]
fn startup_mode_uses_the_active_background_kind() {
    use crate::media_library::MediaMode;
    assert_eq!(
        crate::targets::codex::themes::mode_for_selection(None),
        MediaMode::Themes
    );
    assert_eq!(
        crate::targets::codex::themes::mode_for_selection(Some("E:/Themes/one")),
        MediaMode::Themes
    );
    assert_eq!(
        crate::targets::codex::themes::mode_for_selection(Some("image:E:/Pictures/background.png")),
        MediaMode::Images
    );
    assert_eq!(
        crate::targets::codex::themes::mode_for_selection(Some("video:E:/Movies/background.mp4")),
        MediaMode::Videos
    );
    assert_eq!(
        crate::targets::codex::themes::mode_for_selection(Some("wallpaper-engine:12345")),
        MediaMode::WallpaperEngine
    );
}
