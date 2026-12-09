//! Native-window integration coverage using GPUI's external file-drop events.
use super::*;
use gpui_kit::InputEvent as _;
use std::time::{Duration, Instant};

thread_local! { static VIEWPORT: std::cell::Cell<Option<Bounds<Pixels>>> = const { std::cell::Cell::new(None) }; }

pub(in crate::targets::codex::view) fn record_viewport(bounds: Bounds<Pixels>) {
    VIEWPORT.set(Some(bounds));
}

pub(crate) fn verify_library_drops(owner: Entity<Switcher>, window: AnyWindowHandle, cx: &mut App) {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let images = root.join("images");
    let videos = root.join("videos");
    let themes = root.join("themes");
    let source = root.join("source");
    let additional = root.join("additional");
    std::fs::create_dir_all(&additional).unwrap();
    let additional = std::fs::canonicalize(additional).unwrap();
    for directory in [&images, &videos, &themes, &source, &root.join("backups")] {
        std::fs::create_dir_all(directory).unwrap();
    }
    let picture = source.join("图片.png");
    image::RgbaImage::from_pixel(8, 8, image::Rgba([32, 64, 96, 255]))
        .save(&picture)
        .unwrap();
    let video = source.join("视频.mp4");
    std::fs::write(&video, b"video import fixture").unwrap();
    let zip_path = source.join("theme.zip");
    {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file("manifest.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"themeId":"dropped-zip"}"#).unwrap();
        zip.start_file("theme.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"name":"Dropped ZIP"}"#).unwrap();
        zip.finish().unwrap();
    }
    // Write only the isolated fixture; do not call Store::save_settings (OS registration).
    std::fs::write(
        root.join("backups/settings.json"),
        serde_json::to_vec(&serde_json::json!({
            "language": "zh-CN", "maxVersions": 10, "autoCheckUpdates": false,
            "themeImageDirectory": images, "themeVideoDirectory": videos, "themeDirectory": themes,
            "wallpaperEngineDirectory": root.join("workshop"),
        }))
        .unwrap(),
    )
    .unwrap();
    owner.update(cx, |this, cx| {
        this.store = Store::new(root.to_owned());
        this.snapshot = this.store.load().unwrap();
        this.theme_service = ThemeService::new(root.join("theme-state.json"));
        this.theme_ui.media = MediaPanel::new(root.join("backups/media-library.json"));
        this.theme_ui
            .media
            .library
            .set_source(MediaMode::Images, additional.clone(), true)
            .unwrap();
        this.theme_ui
            .media
            .library
            .set_source(MediaMode::Videos, additional.clone(), true)
            .unwrap();
        this.theme_ui.media.snapshot = this
            .theme_ui
            .media
            .library
            .scan(
                images.to_str().unwrap(),
                videos.to_str().unwrap(),
                root.join("workshop").to_str().unwrap(),
            )
            .unwrap();
        this.main_panel = MainPanel::Themes;
        this.themes = ThemeSnapshot::default();
        this.theme_ui.media.initial_mode_pending = false;
        this.loaded = true;
        cx.notify();
    });
    cx.spawn(async move |cx| {
        for (mode, paths) in [
            (MediaMode::Themes, vec![picture.clone(), zip_path]),
            (MediaMode::Images, vec![picture]),
            (MediaMode::Videos, vec![video]),
        ] {
            cx.update(|cx| {
                owner.update(cx, |this, cx| {
                    this.theme_ui.media.mode = mode;
                    this.theme_ui
                        .media
                        .set_source_filter(mode, Some(additional.clone()));
                    if mode != MediaMode::Themes {
                        assert!(this.theme_ui.media.source_filter(mode).is_some());
                    }
                    cx.notify();
                })
            });
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            // The busy state must reject a drop through the rendered hit-test path.
            cx.update(|cx| {
                owner.update(cx, |this, cx| {
                    this.busy = true;
                    cx.notify();
                })
            });
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            drop_files(window, paths.clone(), cx);
            cx.update(|cx| {
                assert_eq!(
                    std::fs::read_dir(match mode {
                        MediaMode::Images => &images,
                        MediaMode::Videos => &videos,
                        _ => &themes,
                    })
                    .unwrap()
                    .count(),
                    0
                );
                owner.update(cx, |this, cx| {
                    this.busy = false;
                    cx.notify();
                });
            });
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            drop_files(window, paths, cx);
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let done = cx.update(|cx| {
                    let this = owner.read(cx);
                    !this.busy && !this.checking_themes && !this.theme_ui.media.busy
                });
                if done {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "Import did not complete for {mode:?}"
                );
            }
            cx.update(|cx| {
                let this = owner.read(cx);
                assert_eq!(std::fs::read_dir(&additional).unwrap().count(), 0);
                assert!(!this.is_error, "{}", this.message);
                match mode {
                    MediaMode::Themes => {
                        assert!(themes.join("dropped-zip/theme.json").exists());
                        assert_eq!(this.themes.themes.len(), 2);
                    }
                    MediaMode::Images => {
                        assert!(images.join("图片.png").exists());
                        assert_eq!(this.theme_ui.media.entries().len(), 1);
                        assert!(this.theme_ui.media.source_filter(mode).is_none());
                    }
                    MediaMode::Videos => {
                        assert!(videos.join("视频.mp4").exists());
                        assert_eq!(this.theme_ui.media.entries().len(), 1);
                        assert!(this.theme_ui.media.source_filter(mode).is_none());
                    }
                    _ => unreachable!(),
                }
                eprintln!("External drop integration passed for {mode:?}");
            });
        }
        cx.update(|cx| cx.quit());
        drop(fixture);
    })
    .detach();
}

fn drop_files(window: AnyWindowHandle, paths: Vec<PathBuf>, cx: &mut AsyncApp) {
    cx.update_window(window, |_, window, cx| {
        window.draw(cx).clear(cx);
        let position = VIEWPORT
            .get()
            .expect("List viewport must have rendered")
            .center();
        window.dispatch_event(
            FileDropEvent::Entered {
                position,
                paths: ExternalPaths(paths.into_iter().collect()),
            }
            .to_platform_input(),
            cx,
        );
        window.draw(cx).clear(cx);
        window.dispatch_event(FileDropEvent::Submit { position }.to_platform_input(), cx);
        window.dispatch_event(FileDropEvent::Ended.to_platform_input(), cx);
    })
    .unwrap();
}
