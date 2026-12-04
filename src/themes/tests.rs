use super::*;
use zip::write::SimpleFileOptions;

#[test]
fn theme_scan_refreshes_preview_when_only_the_background_changes() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join("theme.json"),
        r#"{"name":"Preview","image":"background.png"}"#,
    ).unwrap();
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
    assert_eq!(snapshot.themes.len(), 1);
    assert_eq!(snapshot.themes[0].name, "晚霞");
    assert!(snapshot.selected.is_none());
    assert!(service.inner.lock().unwrap().worker.is_none());
    let directory = Path::new(&snapshot.themes[0].id);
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
    assert_eq!(snapshot.themes.len(), 1);
    assert_eq!(snapshot.themes[0].name, "imported-theme");
    assert!(snapshot.selected.is_none());
    assert!(service.inner.lock().unwrap().worker.is_none());
    // Invalid author metadata is reported at Apply, never during import.
    assert!(
        service
            .select(root.to_str().unwrap(), Some(snapshot.themes[0].id.clone()))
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
    let arguments = debug_arguments(&temp.path().join("browser-profile"));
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
}

#[test]
fn default_directory_is_relative_to_executable_instead_of_working_directory() {
    assert_eq!(
        theme_directory("").unwrap(),
        std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("Themes")
    );
}

#[cfg(target_os = "macos")]
#[test]
fn bundled_application_keeps_imported_themes_outside_the_signed_bundle() {
    let executable = Path::new("/Applications/Codex Switch.app/Contents/MacOS/codex-switch");
    assert_eq!(
        default_theme_directory(executable).unwrap(),
        PathBuf::from(std::env::var_os("HOME").unwrap())
            .join("Library/Application Support/Codex Switch/Themes")
    );
    assert_eq!(
        default_theme_directory(Path::new("/tmp/Contents/MacOS/codex-switch")).unwrap(),
        Path::new("/tmp/Contents/MacOS/Themes")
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
    let store = crate::store::Store::new(temp.path().to_path_buf());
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
fn fake_worker(service: &ThemeService) -> (Arc<Mutex<Vec<String>>>, Arc<Mutex<bool>>) {
    let scripts = Arc::new(Mutex::new(Vec::new()));
    let reject = Arc::new(Mutex::new(false));
    let recorded = scripts.clone();
    let fail = reject.clone();
    let (commands, receiver) = mpsc::channel();
    let thread = thread::spawn(move || {
        while let Ok(command) = receiver.recv() {
            match command {
                WorkerCommand::Update(script, reply) => {
                    recorded.lock().unwrap().push(script);
                    let result = if *fail.lock().unwrap() {
                        Err(anyhow::anyhow!("mock transport failure"))
                    } else {
                        Ok(ThemeStatus::Applied(1))
                    };
                    let _ = reply.send(result);
                }
                WorkerCommand::Stop | WorkerCommand::Detach => break,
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
    service.save_document(directory, &original, &raw.to_string(), css).unwrap();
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
    assert_eq!(fs::read(Path::new(&themes[0].id).join(copied)).unwrap(), b"new-background");
    assert_eq!(fs::read(&external).unwrap(), b"new-background");
    let entry = scan(&root).unwrap().into_iter().find(|theme| theme.id == themes[0].id).unwrap();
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
    let (first, _) = service.save_document(directory, &original, &raw.to_string(), "").unwrap();
    let path = Path::new(&first.id);
    assert_eq!(first.json, fs::read_to_string(path.join("theme.json")).unwrap());
    assert!(first.css.is_none());
    raw = serde_json::from_str(&first.json).unwrap();
    assert!(!Path::new(raw["image"].as_str().unwrap()).is_absolute());
    fs::remove_file(&external).unwrap();
    raw["name"] = json!("Second autosave");
    let (second, _) = service.save_document(directory, &first, &raw.to_string(), "body {}").unwrap();
    assert_eq!(second.json, fs::read_to_string(path.join("theme.json")).unwrap());
    assert_eq!(second.css.as_deref(), Some("body {}"));
    assert!(service.save_document(directory, &first, &first.json, "").is_err());
    fs::write(path.join("theme.css"), "/* external change */").unwrap();
    assert!(service.save_document(directory, &second, &second.json, "body {}").is_err());
    assert_eq!(fs::read_to_string(path.join("theme.css")).unwrap(), "/* external change */");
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
    for invalid in ["{", "[]", r#"{"name":"","image":"art.png"}"#, r#"{"name":"test","image":"missing.png"}"#] {
        assert!(service.save_document(directory, &original, invalid, "body {}").is_err());
        assert_eq!(fs::read_to_string(path.join("theme.json")).unwrap(), original.json);
        assert!(!path.join("theme.css").exists());
    }
    assert!(service.save_document(directory, &original, &original.json, "body {").is_err());
    assert!(!path.join("theme.css").exists());
    fs::write(path.join("theme.css"), "/* changed externally */").unwrap();
    assert!(service.save_document(directory, &original, &original.json, "body {}").is_err());
    assert_eq!(fs::read_to_string(path.join("theme.css")).unwrap(), "/* changed externally */");
    fs::remove_file(path.join("theme.css")).unwrap();
    fs::write(path.join("theme.json"), "{}").unwrap();
    assert!(service.save_document(directory, &original, &original.json, "body {}").is_err());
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
    service.select(directory, Some(themes[0].id.clone())).unwrap();
    let original = service.read_document(directory, &themes[0].id).unwrap();
    let mut raw: Value = serde_json::from_str(&original.json).unwrap();
    raw["name"] = json!("Edited live");
    service.save_document(directory, &original, &raw.to_string(), "").unwrap();
    assert_eq!(scripts.lock().unwrap().len(), 2);
    assert!(scripts.lock().unwrap()[1].contains("Edited live"));
    let original = service.read_document(directory, &themes[0].id).unwrap();
    *reject.lock().unwrap() = true;
    raw["version"] = json!("3.0");
    let result = service.save_document(directory, &original, &raw.to_string(), "").unwrap();
    assert!(result.1.contains("mock transport failure"));
    assert!(service.take_error().unwrap().contains("mock transport failure"));
    let saved: Value = serde_json::from_str(&service.read_document(directory, &themes[0].id).unwrap().json).unwrap();
    assert_eq!(saved["version"], "3.0");
    assert!(!Path::new(&themes[0].id).join("theme.css").exists());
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
    assert!(service.read_document(directory, outside.to_str().unwrap()).is_err());
    assert!(service.delete_themes(directory, &[themes[0].id.clone(), outside.to_string_lossy().into_owned()]).is_err());
    assert!(Path::new(&themes[0].id).is_dir());
    assert!(outside.join("theme.json").is_file());
    fs::write(root.join("theme.json"), "{}").unwrap();
    assert!(service.delete_themes(directory, &[directory.into()]).is_err());
    assert!(root.join("theme.json").is_file());
    fs::remove_file(root.join("theme.json")).unwrap();
    let nested = Path::new(&themes[0].id).join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("theme.json"), "{}").unwrap();
    assert!(service.delete_themes(directory, &[themes[0].id.clone()]).is_err());
    assert!(nested.join("theme.json").is_file());
    service.delete_themes(directory, &[themes[0].id.clone(), nested.to_string_lossy().into_owned()]).unwrap();
    assert!(!Path::new(&themes[0].id).exists());
    assert!(Path::new(&themes[1].id).is_dir());
}

#[test]
fn deleting_the_active_theme_stops_worker_and_preserves_global_effects() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Themes");
    let themes = effects_themes(&root);
    let service = ThemeService::new(temp.path().join("state.json"));
    let directory = root.to_str().unwrap();
    fake_worker(&service);
    service.select(directory, Some(themes[0].id.clone())).unwrap();
    service.set_effects(64, 82, true).unwrap();
    service.delete_themes(directory, &[themes[0].id.clone()]).unwrap();
    let snapshot = service.snapshot(directory).unwrap();
    assert!(snapshot.selected.is_none());
    assert_eq!(snapshot.status, ThemeStatus::Off);
    assert_eq!((snapshot.transparency, snapshot.wallpaper_reveal, snapshot.full_ui), (64, 82, true));
    assert_eq!(snapshot.themes.len(), 1);
    assert!(service.inner.lock().unwrap().worker.is_none());
    let saved: Value = serde_json::from_slice(&fs::read(temp.path().join("state.json")).unwrap()).unwrap();
    assert!(saved["selected"].is_null());
    assert_eq!(saved["effects"]["panelTransparency"], 64);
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
            full_ui: false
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
            full_ui: false
        }
    );
}
