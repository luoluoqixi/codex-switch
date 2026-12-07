use super::*;

#[test]
fn deletion_checks_the_complete_batch_and_only_accepts_library_files() {
    let temp = tempfile::tempdir().unwrap();
    let images = temp.path().join("images");
    let extra = temp.path().join("extra");
    fs::create_dir_all(&images).unwrap();
    fs::create_dir_all(&extra).unwrap();
    let first = images.join("one.png");
    let second = extra.join("two.jpg");
    let outside = temp.path().join("outside.png");
    let video = images.join("movie.mp4");
    for path in [&first, &second, &outside, &video] {
        fs::write(path, b"keep").unwrap();
    }
    let library = MediaLibrary::new(temp.path().join("preferences.json"));
    library.set_source(MediaMode::Images, extra, true).unwrap();
    let configured = images.to_str().unwrap();
    let valid = library
        .deletion_paths(
            MediaMode::Images,
            configured,
            &[first.clone(), second.clone(), first.clone()],
        )
        .unwrap();
    assert_eq!(
        valid,
        vec![
            fs::canonicalize(&first).unwrap(),
            fs::canonicalize(&second).unwrap()
        ]
    );
    for invalid in [&outside, &video, &images, &images.join("missing.png")] {
        assert!(
            library
                .deletion_paths(
                    MediaMode::Images,
                    configured,
                    &[first.clone(), invalid.clone()]
                )
                .is_err()
        );
        assert!(first.is_file());
    }
    assert!(
        library
            .deletion_paths(
                MediaMode::WallpaperEngine,
                configured,
                std::slice::from_ref(&video)
            )
            .is_err()
    );
    assert!(
        library
            .deletion_paths(MediaMode::Themes, configured, std::slice::from_ref(&first))
            .is_err()
    );
    assert!(
        library
            .deletion_paths(MediaMode::Images, configured, &[])
            .is_err()
    );
    assert_eq!(
        library
            .deletion_paths(MediaMode::Videos, configured, std::slice::from_ref(&video))
            .unwrap()
            .len(),
        1
    );
    assert!(second.is_file());
}

#[test]
fn scanning_recurses_deduplicates_overlaps_and_keeps_video_separate() {
    let temp = tempfile::tempdir().unwrap();
    let images = temp.path().join("images");
    let sub = images.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(images.join("one.PNG"), b"preview").unwrap();
    fs::write(sub.join("two.jpg"), b"preview").unwrap();
    fs::write(images.join("movie.mp4"), b"video").unwrap();
    let library = MediaLibrary::new(temp.path().join("preferences.json"));
    library
        .set_source(MediaMode::Images, sub.clone(), true)
        .unwrap();
    library.set_source(MediaMode::Images, sub, true).unwrap();
    let snapshot = library
        .scan_with_steam(images.to_str().unwrap(), images.to_str().unwrap(), vec![])
        .unwrap();
    assert_eq!(snapshot.images.len(), 2);
    assert_eq!(snapshot.videos.len(), 1);
    assert_eq!(snapshot.videos[0].bytes, Some(5));
    let metadata = fs::metadata(images.join("movie.mp4")).unwrap();
    assert_eq!(
        snapshot.videos[0].modified,
        crate::library_order::timestamp(metadata.modified())
    );
    assert_eq!(
        snapshot.videos[0].created,
        crate::library_order::timestamp(metadata.created())
    );
    let video_preview = snapshot.videos[0].preview.as_ref().unwrap();
    assert!(video_preview.is_video());
    assert_eq!(video_preview.library(), MediaMode::Videos);
    assert_eq!(
        snapshot.images[0].preview.as_ref().unwrap().library(),
        MediaMode::Images
    );
    assert_eq!(snapshot.sources(MediaMode::Images).len(), 1);
    library
        .set_source(MediaMode::Images, temp.path().join("images/sub"), false)
        .unwrap();
    assert!(
        library
            .scan_with_steam(images.to_str().unwrap(), "", vec![])
            .unwrap()
            .sources(MediaMode::Images)
            .is_empty()
    );
}

#[test]
fn startup_mode_uses_the_active_background_kind() {
    assert_eq!(MediaMode::from_selection(None), MediaMode::Themes);
    assert_eq!(
        MediaMode::from_selection(Some("E:/Themes/one")),
        MediaMode::Themes
    );
    assert_eq!(
        MediaMode::from_selection(Some("image:E:/Pictures/background.png")),
        MediaMode::Images
    );
    assert_eq!(
        MediaMode::from_selection(Some("video:E:/Movies/background.mp4")),
        MediaMode::Videos
    );
    assert_eq!(
        MediaMode::from_selection(Some("wallpaper-engine:12345")),
        MediaMode::WallpaperEngine
    );
}

#[test]
fn framing_and_sources_survive_reopening_and_keep_unknown_preferences() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"future":true}"#).unwrap();
    let image = temp.path().join("image.png");
    let frame = Framing {
        x: 0.25,
        y: 0.75,
        zoom: 2.,
        mode: FramingMode::Cover,
        flip_horizontal: true,
    };
    let library = MediaLibrary::new(path.clone());
    library
        .set_source(MediaMode::Images, temp.path().to_owned(), true)
        .unwrap();
    library.save_framing(&image, frame).unwrap();
    let reloaded = MediaLibrary::new(path).read().unwrap();
    assert_eq!(reloaded["future"], true);
    assert_eq!(
        Framing::from_json(&reloaded["framing"][framing_key(&image)]),
        frame
    );
    assert_eq!(reloaded["imageSources"].as_array().unwrap().len(), 1);
    assert_eq!(
        Framing::from_json(&json!({"x": -1, "zoom": 9})),
        Framing::default()
    );
    let stretch = Framing {
        mode: FramingMode::Stretch,
        ..frame
    };
    library.save_framing(&image, stretch).unwrap();
    let reloaded = library.read().unwrap();
    assert_eq!(reloaded["framing"][framing_key(&image)]["mode"], "stretch");
    assert_eq!(
        Framing::from_json(&reloaded["framing"][framing_key(&image)]),
        stretch
    );
    assert_eq!(
        Framing::from_json(&json!({"mode":"contain", "zoom":9, "x":-1, "y":2})),
        Framing {
            mode: FramingMode::Contain,
            ..Default::default()
        }
    );
}

#[test]
fn wallpaper_video_resolves_only_the_declared_local_video() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("12345");
    fs::create_dir_all(project.join("assets")).unwrap();
    let video = project.join("assets/background.mp4");
    fs::write(&video, b"video").unwrap();
    let metadata = project.join("project.json");
    fs::write(
        &metadata,
        "\u{feff}{\"type\":\"Video\",\"file\":\"assets\\\\background.mp4\"}",
    )
    .unwrap();
    assert_eq!(
        wallpaper_video(&project).unwrap(),
        fs::canonicalize(&video).unwrap()
    );
    let entry = MediaEntry {
        path: project.clone(),
        name: "Video".into(),
        kind: "video".into(),
        preview: None,
        dimensions: None,
        bytes: None,
        modified: 0,
        created: 0,
    };
    assert!(entry.can_apply(MediaMode::WallpaperEngine));
    assert_eq!(
        entry.playback_path(MediaMode::WallpaperEngine).unwrap(),
        fs::canonicalize(&video).unwrap()
    );
    for (kind, file) in [
        ("scene", "assets/background.mp4"),
        ("web", "assets/background.mp4"),
        ("video", "../outside.mp4"),
        ("video", "assets/missing.mp4"),
        ("video", ""),
    ] {
        fs::write(&metadata, json!({"type":kind,"file":file}).to_string()).unwrap();
        assert!(wallpaper_video(&project).is_err(), "{kind}: {file}");
    }
    let scene = MediaEntry {
        kind: "scene".into(),
        ..entry
    };
    assert_eq!(
        scene.can_apply(MediaMode::WallpaperEngine),
        cfg!(any(windows, target_os = "macos"))
    );
    assert!(wallpaper_video(&scene.path).is_err());
}

#[test]
fn a_missing_source_is_reported_without_losing_valid_entries() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("missing");
    let valid = temp.path().join("valid");
    fs::create_dir(&valid).unwrap();
    fs::write(valid.join("image.png"), b"image").unwrap();
    let library = MediaLibrary::new(temp.path().join("preferences.json"));
    library.set_source(MediaMode::Images, valid, true).unwrap();
    let snapshot = library
        .scan_with_steam(missing.to_str().unwrap(), "", vec![])
        .unwrap();
    assert_eq!(snapshot.images.len(), 1);
    assert!(!snapshot.warnings(MediaMode::Images).is_empty());
    assert!(snapshot.warnings(MediaMode::Videos).is_empty());
    assert!(snapshot.warnings(MediaMode::WallpaperEngine).is_empty());
}

#[test]
fn workshop_projects_use_metadata_not_embedded_media_and_find_secondary_libraries() {
    let temp = tempfile::tempdir().unwrap();
    let steam = temp.path().join("Steam");
    let secondary = temp.path().join("Secondary");
    fs::create_dir_all(steam.join("steamapps")).unwrap();
    fs::write(
        steam.join("steamapps/libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "1" {{ "path" {} }} }}"#,
            json!(secondary.to_string_lossy())
        ),
    )
    .unwrap();
    let project = secondary.join("steamapps/workshop/content/431960/12345");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("scene.pkg"), b"scene").unwrap();
    fs::write(project.join("loop.mp4"), b"loop").unwrap();
    fs::write(
        project.join("project.json"),
        r#"{"title":"山水","type":"scene","file":"scene.pkg"}"#,
    )
    .unwrap();
    let mut warnings = vec![];
    let projects = scan_wallpapers(&[steam, secondary], &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].name, "山水");
    assert_eq!(projects[0].kind, "scene");
    assert_eq!(projects[0].bytes, None);
    assert!(safe_child(&project, "../outside.mp4").is_err());
    fs::write(
        project.join("project.json"),
        r#"{"title":"Video","type":"video","file":"loop.mp4"}"#,
    )
    .unwrap();
    let projects = scan_wallpapers(&[project.parent().unwrap().to_owned()], &mut warnings);
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].bytes, Some(4));
}

#[test]
fn workshop_scan_accepts_packed_scene_with_an_unpacked_entry_in_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let workshop = temp.path().join("431960");
    for (id, kind, file, has_package) in [
        ("1", "Scene", "scene.json", true),
        ("2", "scene", "scene.json", false),
        ("3", "web", "index.html", true),
        ("4", "scene", "../scene.json", true),
        ("5", "web", "index.html", false),
    ] {
        let project = workshop.join(id);
        fs::create_dir_all(&project).unwrap();
        fs::write(
            project.join("project.json"),
            json!({
                "title": "Workshop wallpaper", "type": kind, "file": file, "preview": "preview.gif"
            })
            .to_string(),
        )
        .unwrap();
        fs::write(project.join("preview.gif"), b"preview").unwrap();
        if has_package {
            fs::write(project.join("scene.pkg"), b"scene").unwrap();
        }
        if id == "5" {
            fs::write(project.join(file), b"<!doctype html>").unwrap();
        }
    }

    let mut warnings = vec![];
    let projects = scan_wallpapers(std::slice::from_ref(&workshop), &mut warnings);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("Invalid wallpaper media path"));
    assert_eq!(projects.len(), 2);
    let scene = projects
        .iter()
        .find(|project| project.kind == "scene")
        .unwrap();
    assert_eq!(scene.path, fs::canonicalize(workshop.join("1")).unwrap());
    assert_eq!(scene.kind, "scene");
    assert_eq!(
        scene.preview.as_ref().unwrap().path(),
        scene.path.join("preview.gif")
    );
    let live_supported = cfg!(any(windows, target_os = "macos"));
    assert_eq!(scene.can_apply(MediaMode::WallpaperEngine), live_supported);
    #[cfg(any(windows, target_os = "macos"))]
    assert_eq!(
        wallpaper_scene(&scene.path).unwrap(),
        scene.path.join("scene.pkg")
    );
    let web = projects
        .iter()
        .find(|project| project.kind == "web")
        .unwrap();
    assert_eq!(web.path, fs::canonicalize(workshop.join("5")).unwrap());
    assert_eq!(
        web.preview.as_ref().unwrap().path(),
        web.path.join("preview.gif")
    );
    assert_eq!(web.can_apply(MediaMode::WallpaperEngine), live_supported);
    assert_eq!(web.can_adjust(MediaMode::WallpaperEngine), live_supported);
    if live_supported {
        assert_eq!(
            web.playback_path(MediaMode::WallpaperEngine).unwrap(),
            web.path
        );
    }
}

#[test]
fn image_adjustments_follow_only_the_path_and_reset_removes_only_its_record() {
    let temp = tempfile::tempdir().unwrap();
    let images = temp.path().join("images");
    fs::create_dir(&images).unwrap();
    let first = images.join("first.png");
    let second = images.join("second.png");
    fs::write(&first, b"original").unwrap();
    fs::write(&second, b"second").unwrap();
    let preferences = temp.path().join("preferences.json");
    fs::write(&preferences, r#"{"future":{"keep":true}}"#).unwrap();
    let library = MediaLibrary::new(preferences.clone());
    let frame = Framing {
        x: 0.2,
        y: 0.8,
        zoom: 2.,
        mode: FramingMode::Cover,
        flip_horizontal: true,
    };
    library
        .save_framing(&fs::canonicalize(&first).unwrap(), frame)
        .unwrap();
    library
        .save_framing(
            &second,
            Framing {
                mode: FramingMode::Contain,
                ..Framing::default()
            },
        )
        .unwrap();
    // Replace the file completely: metadata and image contents are not persistence keys.
    fs::remove_file(&first).unwrap();
    fs::write(&first, b"a completely different image").unwrap();
    let reloaded = MediaLibrary::new(preferences.clone());
    let snapshot = reloaded
        .scan_with_steam(images.to_str().unwrap(), "", vec![])
        .unwrap();
    assert_eq!(snapshot.framing(&first), frame);
    assert_eq!(snapshot.framing(&second).mode, FramingMode::Contain);
    // Reset is a deletion, while the other image and unknown settings remain intact.
    reloaded.save_framing(&first, Framing::default()).unwrap();
    let raw = reloaded.read().unwrap();
    assert!(raw["framing"].get(framing_key(&first)).is_none());
    assert_eq!(raw["framing"].as_object().unwrap().len(), 1);
    assert_eq!(raw["future"]["keep"], true);
    let snapshot = reloaded
        .scan_with_steam(images.to_str().unwrap(), "", vec![])
        .unwrap();
    assert_eq!(snapshot.framing(&first), Framing::default());
    assert_eq!(snapshot.framing(&second).mode, FramingMode::Contain);
}

#[test]
fn changing_a_source_is_atomic_deduplicated_and_never_removes_files() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    fs::write(first.join("keep.png"), b"keep").unwrap();
    let library = MediaLibrary::new(temp.path().join("preferences.json"));
    library
        .set_source(MediaMode::Images, first.clone(), true)
        .unwrap();
    assert!(
        library
            .replace_source(MediaMode::Images, &first, temp.path().join("missing"))
            .is_err()
    );
    let raw = library.read().unwrap();
    assert_eq!(raw["imageSources"].as_array().unwrap().len(), 1);
    assert_eq!(
        path_key(Path::new(raw["imageSources"][0].as_str().unwrap())),
        path_key(&first)
    );
    library
        .set_source(MediaMode::Images, second.clone(), true)
        .unwrap();
    library
        .replace_source(MediaMode::Images, &first, second.clone())
        .unwrap();
    let raw = library.read().unwrap();
    assert_eq!(raw["imageSources"].as_array().unwrap().len(), 1);
    assert_eq!(
        path_key(Path::new(raw["imageSources"][0].as_str().unwrap())),
        path_key(&second)
    );
    assert!(first.join("keep.png").exists());
    library
        .set_source(MediaMode::Images, second.clone(), false)
        .unwrap();
    assert!(second.is_dir());
    assert!(
        library.read().unwrap()["imageSources"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn incomplete_workshop_projects_are_skipped_and_errors_stay_in_their_library() {
    let temp = tempfile::tempdir().unwrap();
    let workshop = temp.path().join("431960");
    for id in ["1", "2", "3"] {
        fs::create_dir_all(workshop.join(id)).unwrap();
    }
    // 1 is a leftover folder with no project.json; 2 is still downloading its media.
    fs::write(
        workshop.join("2/project.json"),
        r#"{"type":"video","file":"missing.mp4"}"#,
    )
    .unwrap();
    fs::write(
        workshop.join("3/project.json"),
        r#"{"type":"video","file":"video.mp4"}"#,
    )
    .unwrap();
    fs::write(workshop.join("3/video.mp4"), b"video").unwrap();
    let library = MediaLibrary::new(temp.path().join("preferences.json"));
    let snapshot = library
        .scan_with_steam("", "", vec![workshop.clone()])
        .unwrap();
    assert_eq!(snapshot.wallpapers.len(), 1);
    for mode in [
        MediaMode::Images,
        MediaMode::Videos,
        MediaMode::WallpaperEngine,
    ] {
        assert!(
            snapshot.warnings(mode).is_empty(),
            "{:?}",
            snapshot.warnings(mode)
        );
    }
    fs::write(workshop.join("1/project.json"), b"broken json").unwrap();
    let snapshot = library.scan_with_steam("", "", vec![workshop]).unwrap();
    assert!(snapshot.warnings(MediaMode::Images).is_empty());
    assert!(snapshot.warnings(MediaMode::Videos).is_empty());
    assert!(!snapshot.warnings(MediaMode::WallpaperEngine).is_empty());
    assert_eq!(snapshot.wallpapers.len(), 1);
}

#[test]
fn configured_workshop_default_replaces_discovery_and_is_exposed_for_management() {
    let temp = tempfile::tempdir().unwrap();
    let steam = temp.path().join("Steam");
    let workshop = steam.join("steamapps/workshop/content/431960");
    fs::create_dir_all(workshop.join("123")).unwrap();
    fs::write(
        workshop.join("123/project.json"),
        r#"{"type":"video","file":"video.mp4"}"#,
    )
    .unwrap();
    fs::write(workshop.join("123/video.mp4"), b"video").unwrap();
    let library = MediaLibrary::new(temp.path().join("preferences.json"));
    for root in [&steam, &workshop] {
        let snapshot = library.scan("", "", root.to_str().unwrap()).unwrap();
        assert_eq!(snapshot.wallpapers.len(), 1);
        assert_eq!(
            snapshot.default_sources(MediaMode::WallpaperEngine),
            std::slice::from_ref(&workshop)
        );
        assert!(snapshot.sources(MediaMode::WallpaperEngine).is_empty());
    }
}

#[test]
fn wallpaper_machine_library_discovers_all_types_and_skips_bundled_example() {
    let temp = tempfile::tempdir().unwrap();
    let root = wallpaper_machine_library(temp.path());
    for (id, kind, declared, actual) in [
        ("starter-aurora", "video", "Aurora.mp4", "Aurora.mp4"),
        ("3314492008", "video", "video.mp4", "video.mp4"),
        ("3326873240", "scene", "scene.json", "scene.pkg"),
        ("web-wallpaper", "web", "index.html", "index.html"),
    ] {
        let project = root.join(id);
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join(actual), b"wallpaper").unwrap();
        fs::write(project.join("preview.gif"), b"preview").unwrap();
        fs::write(
            project.join("project.json"),
            serde_json::to_vec(&json!({
                "title": id, "type": kind, "file": declared, "preview": "preview.gif"
            }))
            .unwrap(),
        )
        .unwrap();
    }
    fs::write(root.join(".starter-installed"), b"marker").unwrap();
    fs::create_dir(root.join("incomplete-project")).unwrap();
    let library = MediaLibrary::new(temp.path().join("preferences.json"));
    library
        .set_source(MediaMode::WallpaperEngine, root.clone(), true)
        .unwrap();
    let snapshot = library.scan("", "", root.to_str().unwrap()).unwrap();
    assert_eq!(
        snapshot.default_sources(MediaMode::WallpaperEngine),
        std::slice::from_ref(&root)
    );
    assert!(snapshot.warnings(MediaMode::WallpaperEngine).is_empty());
    // A configured library and an additional source may refer to the same root.
    assert_eq!(snapshot.wallpapers.len(), 3);
    assert!(
        snapshot
            .wallpapers
            .iter()
            .all(|entry| { entry.path.file_name().unwrap() != "starter-aurora" })
    );
    for kind in ["video", "web", "scene"] {
        let entry = snapshot
            .wallpapers
            .iter()
            .find(|entry| entry.kind == kind)
            .unwrap();
        assert!(entry.preview.is_some());
        assert_eq!(
            entry.can_apply(MediaMode::WallpaperEngine),
            kind == "video" || cfg!(any(windows, target_os = "macos"))
        );
        if kind == "video" {
            assert_eq!(entry.name, "3314492008");
            assert_eq!(
                entry.playback_path(MediaMode::WallpaperEngine).unwrap(),
                fs::canonicalize(root.join("3314492008/video.mp4")).unwrap()
            );
        }
    }
    // An empty manually selected project collection remains the selected root.
    let empty = temp.path().join("My empty library");
    fs::create_dir(&empty).unwrap();
    assert_eq!(workshop_directory(&empty), empty);
}

#[cfg(unix)]
#[test]
fn named_wallpaper_projects_cannot_escape_the_library_or_follow_symlinks() {
    let temp = tempfile::tempdir().unwrap();
    let root = wallpaper_machine_library(temp.path());
    let outside = temp.path().join("outside.mp4");
    fs::write(&outside, b"video").unwrap();
    for (name, file) in [
        ("escaped-project", "../../../../outside.mp4"),
        ("linked-media", "video.mp4"),
    ] {
        let project = root.join(name);
        fs::create_dir_all(&project).unwrap();
        fs::write(
            project.join("project.json"),
            serde_json::to_vec(&json!({"type":"video", "file":file})).unwrap(),
        )
        .unwrap();
        if name == "linked-media" {
            std::os::unix::fs::symlink(&outside, project.join(file)).unwrap();
        }
    }
    let external_project = temp.path().join("external-project");
    fs::create_dir(&external_project).unwrap();
    fs::write(external_project.join("video.mp4"), b"video").unwrap();
    fs::write(
        external_project.join("project.json"),
        br#"{"type":"video","file":"video.mp4"}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(external_project, root.join("linked-project")).unwrap();
    let mut warnings = Vec::new();
    assert!(scan_wallpapers(&[root], &mut warnings).is_empty());
    assert_eq!(warnings.len(), 2);
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "reads the locally installed Wallpaper Machine library"]
fn installed_wallpaper_machine_library_smoke_test() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let root = wallpaper_machine_library(&home);
    assert!(root.is_dir());
    assert!(default_wallpaper_libraries().contains(&root));
    let temp = tempfile::tempdir().unwrap();
    let library = MediaLibrary::new(temp.path().join("preferences.json"));
    let snapshot = library.scan("", "", "").unwrap();
    let projects: Vec<_> = snapshot
        .wallpapers
        .iter()
        .filter(|entry| entry.path.starts_with(fs::canonicalize(&root).unwrap()))
        .collect();
    for kind in ["video", "web", "scene"] {
        let count = projects.iter().filter(|entry| entry.kind == kind).count();
        println!("Wallpaper Machine {kind}: {count}");
        assert!(count > 0, "Missing {kind} projects");
    }
    assert!(!projects.iter().any(|entry| {
        entry
            .path
            .file_name()
            .is_some_and(|name| name == "starter-aurora")
    }));
    assert!(snapshot.warnings(MediaMode::WallpaperEngine).is_empty());
}

#[test]
fn styles_share_the_framing_key_and_expire_with_deleted_media() {
    let temp = tempfile::tempdir().unwrap();
    let library = MediaLibrary::new(temp.path().join("preferences.json"));
    let image = temp.path().join("picture.png");
    fs::write(&image, b"image").unwrap();
    assert!(library.style(&image).unwrap().is_none());
    // A switch that returns to its default leaves no record behind.
    library.save_full_ui(&image, true).unwrap();
    assert!(library.style(&image).unwrap().unwrap().full_ui);
    library.save_full_ui(&image, false).unwrap();
    assert!(library.style(&image).unwrap().is_none());
    library
        .save_style(&image, &json!({"colors": {"a": "b"}}), "")
        .unwrap();
    assert_eq!(
        library.style(&image).unwrap().unwrap().json,
        json!({"colors": {"a": "b"}})
    );
    assert!(!temp.path().join("media-styles").exists());
    library
        .save_style(&image, &json!({}), "body { color: red; }")
        .unwrap();
    let style = library.style(&image).unwrap().unwrap();
    assert_eq!(style.css.as_deref(), Some("body { color: red; }"));
    assert!(style.json.as_object().unwrap().is_empty());
    // The key ignores case and extended prefixes exactly like framing.
    assert!(
        library
            .style(Path::new(&image.display().to_string().to_uppercase()))
            .unwrap()
            .is_some()
    );
    // Sources and framing are untouched by style records.
    let raw = library.read().unwrap();
    assert!(raw["imageSources"].is_null() && raw["framing"].is_null());
    assert!(raw["styles"].is_object());
    library.forget_styles(std::slice::from_ref(&image)).unwrap();
    assert!(library.style(&image).unwrap().is_none());
    assert_eq!(
        fs::read_dir(temp.path().join("media-styles"))
            .unwrap()
            .count(),
        0
    );
    assert!(
        library.read().unwrap()["styles"]
            .as_object()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_damaged_preferences_file_falls_back_to_its_last_valid_copy() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("preferences.json");
    let library = MediaLibrary::new(path.clone());
    let extra = temp.path().join("extra");
    fs::create_dir_all(&extra).unwrap();
    library
        .set_source(MediaMode::Images, temp.path().to_owned(), true)
        .unwrap();
    let first = fs::read(&path).unwrap();
    library
        .set_source(MediaMode::Images, extra.clone(), true)
        .unwrap();
    fs::write(&path, b"not json").unwrap();
    // The previous valid document still holds every setting but the last one.
    assert_eq!(
        MediaLibrary::new(path.clone()).read().unwrap()["imageSources"],
        json!([fs::canonicalize(temp.path()).unwrap()])
    );
    assert_eq!(fs::read(path.with_extension("json.bak")).unwrap(), first);
    // Saving the recovered document keeps the backup until it is valid again.
    MediaLibrary::new(path.clone())
        .set_source(MediaMode::Images, extra, true)
        .unwrap();
    assert_eq!(fs::read(path.with_extension("json.bak")).unwrap(), first);
}
