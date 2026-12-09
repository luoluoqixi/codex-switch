use super::{LiveWallpaperKind, live_entry, stage_player};
use crate::media_library::{
    ThemePreview,
    quality::{SceneAntialiasing, WallpaperPerformance, WallpaperQuality},
};
use anyhow::{Context, Result, ensure};
use reqwest::Url;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[cfg(windows)]
pub(crate) use super::capture::open_preview as open_windows;
#[cfg(target_os = "macos")]
pub(crate) use super::macos::PreviewWindow;

pub(crate) enum Source {
    Image(ThemePreview),
    Video(PathBuf),
    WorkshopVideo(PathBuf),
    Live(PathBuf, LiveWallpaperKind),
}

pub(crate) struct Page {
    pub(super) assets: tempfile::TempDir,
    pub(super) project: Option<PathBuf>,
    pub(super) url: Url,
    #[cfg(windows)]
    pub(super) live: bool,
}

pub(crate) enum Preview {
    Page(Page),
    #[cfg(target_os = "macos")]
    NativeVideo(PathBuf),
}

impl Source {
    pub(crate) fn prepare(self) -> Result<Preview> {
        let mut url = Url::parse(if cfg!(windows) {
            "https://player.wallpaper.test/preview.html"
        } else {
            "codex-wallpaper://player/preview.html"
        })?;
        let live = matches!(&self, Self::Live(..));
        let assets = if live {
            stage_player()?
        } else {
            tempfile::tempdir()?
        };
        let project = match self {
            Self::Image(image) => {
                let bytes = image.read_bytes()?;
                let ext = match image::guess_format(&bytes)? {
                    image::ImageFormat::Png => "png",
                    image::ImageFormat::Jpeg => "jpg",
                    image::ImageFormat::Gif => "gif",
                    image::ImageFormat::WebP => "webp",
                    image::ImageFormat::Bmp => "bmp",
                    _ => anyhow::bail!(crate::tr!("media.preview_failed")),
                };
                let name = format!("image.{ext}");
                fs::write(assets.path().join(&name), bytes)?;
                url.query_pairs_mut().append_pair("image", &name);
                None
            }
            Self::Live(project, kind) => {
                let project = fs::canonicalize(project)?;
                let entry = live_entry(kind, &project)?;
                let entry = project_url(entry.strip_prefix(&project)?)?;
                url.query_pairs_mut()
                    .append_pair(
                        "kind",
                        match kind {
                            LiveWallpaperKind::Web => "web",
                            LiveWallpaperKind::Scene => "scene",
                        },
                    )
                    .append_pair("entry", entry.as_str())
                    .append_pair("preview", "1");
                WallpaperPerformance {
                    quality: WallpaperQuality::Original,
                    fps: Some(60),
                    antialiasing: Some(SceneAntialiasing::Msaa4),
                    ..WallpaperPerformance::default()
                }
                .capture(kind)
                .append_query(&mut url);
                if kind == LiveWallpaperKind::Scene {
                    url.query_pairs_mut().append_pair("resources", "native");
                }
                Some(project)
            }
            source @ (Self::Video(_) | Self::WorkshopVideo(_)) => {
                let video = match source {
                    Self::Video(path) => fs::canonicalize(path)?,
                    Self::WorkshopVideo(project) => {
                        crate::media_library::wallpaper_video(&project)?
                    }
                    _ => unreachable!(),
                };
                ensure!(
                    video.is_file() && crate::media_library::video_extension(&video),
                    crate::tr!("media.preview_video_failed")
                );
                #[cfg(target_os = "macos")]
                return Ok(Preview::NativeVideo(video));
                #[cfg(windows)]
                {
                    let name = video.file_name().context("Missing video file name")?;
                    url.query_pairs_mut()
                        .append_pair("video", project_url(Path::new(name))?.as_str());
                    Some(video.parent().context("Missing video folder")?.to_owned())
                }
            }
        };
        let labels = serde_json::json!({
            "pause": crate::tr!("media.pause_playback"),
            "play": crate::tr!("media.resume_playback"),
            "mute": crate::tr!("media.video_muted"),
            "unmute": crate::tr!("media.preview_unmute"),
            "volume": crate::tr!("media.video_volume_range"),
            "fullscreen": crate::tr!("media.preview_fullscreen"),
            "exitFullscreen": crate::tr!("media.preview_exit_fullscreen"),
            "loading": crate::tr!("media.loading"),
            "failed": crate::tr!("media.preview_failed"),
            "videoFailed": crate::tr!("media.preview_video_failed"),
        });
        fs::write(
            assets.path().join("preview.html"),
            include_bytes!("preview.html"),
        )?;
        fs::write(
            assets.path().join("preview.js"),
            include_bytes!("preview.js"),
        )?;
        fs::write(
            assets.path().join("labels.js"),
            format!("globalThis.previewLabels = {labels};"),
        )?;
        Ok(Preview::Page(Page {
            assets,
            project,
            url,
            #[cfg(windows)]
            live,
        }))
    }
}

fn project_url(relative: &Path) -> Result<Url> {
    #[cfg(windows)]
    return super::capture::project_url(relative);
    #[cfg(target_os = "macos")]
    {
        let mut url = Url::parse("codex-wallpaper://project/")?;
        let mut segments = url
            .path_segments_mut()
            .expect("wallpaper URL can be a base");
        segments.pop_if_empty();
        for component in relative {
            segments.push(component.to_str().context("Invalid wallpaper file name")?);
        }
        drop(segments);
        Ok(url)
    }
}
