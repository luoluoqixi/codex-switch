#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WallpaperQuality {
    Low,
    #[default]
    Balanced,
    High,
    Original,
}

impl WallpaperQuality {
    pub(crate) const ALL: [Self; 4] = [Self::Low, Self::Balanced, Self::High, Self::Original];

    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Balanced => "balanced",
            Self::High => "high",
            Self::Original => "original",
        }
    }

    pub(crate) fn from_code(code: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|q| q.code() == code)
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SceneDetail {
    Off,
    Low,
    Medium,
    High,
}

impl SceneDetail {
    pub(crate) const ALL: [Self; 4] = [Self::Off, Self::Low, Self::Medium, Self::High];

    fn code(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SceneAntialiasing {
    Off,
    Fxaa,
    Msaa2,
    Msaa4,
}

impl SceneAntialiasing {
    pub(crate) const ALL: [Self; 4] = [Self::Off, Self::Fxaa, Self::Msaa2, Self::Msaa4];

    fn code(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Fxaa => "fxaa",
            Self::Msaa2 => "msaa2",
            Self::Msaa4 => "msaa4",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WallpaperPerformance {
    pub(crate) quality: WallpaperQuality,
    pub(crate) fps: Option<u32>,
    pub(crate) particles: Option<SceneDetail>,
    pub(crate) post_processing: Option<SceneDetail>,
    pub(crate) video_texture_percent: Option<u32>,
    pub(crate) antialiasing: Option<SceneAntialiasing>,
}

impl WallpaperPerformance {
    pub(crate) const FRAME_RATES: [u32; 6] = [15, 20, 24, 30, 45, 60];
    // Zero asks WebWallGL to adapt the texture size to measured performance.
    pub(crate) const VIDEO_TEXTURE_PERCENTS: [u32; 4] = [0, 50, 75, 100];

    pub(crate) fn from_json(quality: &serde_json::Value, overrides: &serde_json::Value) -> Self {
        let number = |key: &str, choices: &[u32]| {
            let n = u32::try_from(overrides[key].as_u64()?).ok()?;
            choices.contains(&n).then_some(n)
        };
        let detail = |key: &str| {
            SceneDetail::ALL
                .into_iter()
                .find(|level| overrides[key] == level.code())
        };
        Self {
            quality: WallpaperQuality::from_code(quality.as_str().unwrap_or_default()),
            fps: number("fps", &Self::FRAME_RATES),
            particles: detail("particles"),
            post_processing: detail("postProcessing"),
            video_texture_percent: number("videoTexturePercent", &Self::VIDEO_TEXTURE_PERCENTS),
            antialiasing: SceneAntialiasing::ALL
                .into_iter()
                .find(|mode| overrides["antialiasing"] == mode.code()),
        }
    }

    pub(crate) fn overrides_json(self) -> serde_json::Value {
        serde_json::json!({
            "fps": self.fps,
            "particles": self.particles.map(SceneDetail::code),
            "postProcessing": self.post_processing.map(SceneDetail::code),
            "videoTexturePercent": self.video_texture_percent,
            "antialiasing": self.antialiasing.map(SceneAntialiasing::code),
        })
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn capture(self, kind: crate::media_library::LiveWallpaperKind) -> CaptureQuality {
        let (width, height, fps, jpeg, detail, video_percent) = match self.quality {
            WallpaperQuality::Low => (960, 540, 20, 60, SceneDetail::Low, 50),
            WallpaperQuality::Balanced => (1280, 720, 30, 75, SceneDetail::High, 0),
            WallpaperQuality::High => (1920, 1080, 30, 85, SceneDetail::High, 100),
            WallpaperQuality::Original => (3840, 2160, 30, 92, SceneDetail::High, 100),
        };
        CaptureQuality {
            width,
            height,
            fps: self.fps.unwrap_or(fps),
            jpeg,
            scene: (kind == crate::media_library::LiveWallpaperKind::Scene).then(|| SceneQuality {
                particles: self.particles.unwrap_or(detail),
                post_processing: self.post_processing.unwrap_or(detail),
                video_texture_percent: self.video_texture_percent.unwrap_or(video_percent),
                antialiasing: self.antialiasing.unwrap_or(SceneAntialiasing::Off),
            }),
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SceneQuality {
    particles: SceneDetail,
    post_processing: SceneDetail,
    video_texture_percent: u32,
    antialiasing: SceneAntialiasing,
}

#[cfg(any(windows, target_os = "macos"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CaptureQuality {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub jpeg: u8,
    scene: Option<SceneQuality>,
}

#[cfg(any(windows, target_os = "macos"))]
impl CaptureQuality {
    pub fn frame_interval(&self) -> std::time::Duration {
        std::time::Duration::from_nanos(1_000_000_000 / u64::from(self.fps))
    }

    pub fn append_query(&self, url: &mut reqwest::Url) {
        let mut query = url.query_pairs_mut();
        query.append_pair("fps", &self.fps.to_string());
        if let Some(scene) = self.scene {
            query
                .append_pair("particles", scene.particles.code())
                .append_pair("post", scene.post_processing.code())
                .append_pair(
                    "videoScale",
                    &(f64::from(scene.video_texture_percent) / 100.).to_string(),
                )
                .append_pair("aa", scene.antialiasing.code());
        }
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;
    use crate::media_library::LiveWallpaperKind::{Scene, Web};
    use serde_json::json;

    #[test]
    fn overrides_survive_preset_changes_and_scene_tuning_stays_out_of_web_capture() {
        let settings = WallpaperPerformance::from_json(
            &json!("low"),
            &json!({
                "fps": 45, "particles": "off", "postProcessing": "invalid",
                "videoTexturePercent": 75, "antialiasing": "msaa2",
            }),
        );
        let low = settings.capture(Scene);
        let high = WallpaperPerformance {
            quality: WallpaperQuality::High,
            ..settings
        }
        .capture(Scene);
        let query = |capture: CaptureQuality| {
            let mut url = reqwest::Url::parse("https://renderer.invalid/").unwrap();
            capture.append_query(&mut url);
            url.query_pairs()
                .into_owned()
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let low_options = query(low);
        let high_options = query(high);
        assert_eq!((low.width, low.height, low.jpeg), (960, 540, 60));
        assert_eq!((high.width, high.height, high.jpeg), (1920, 1080, 85));
        for (key, expected) in [
            ("fps", "45"),
            ("particles", "off"),
            ("videoScale", "0.75"),
            ("aa", "msaa2"),
        ] {
            assert_eq!(low_options[key], expected);
            assert_eq!(high_options[key], expected);
        }
        assert_eq!(low_options["post"], "low");
        assert_eq!(high_options["post"], "high");
        assert_eq!(
            query(settings.capture(Web)),
            [("fps".into(), "45".into())].into()
        );
        assert_eq!(
            settings.capture(Web),
            WallpaperPerformance {
                fps: Some(45),
                quality: WallpaperQuality::Low,
                ..Default::default()
            }
            .capture(Web)
        );
    }
}
