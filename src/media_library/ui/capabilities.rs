//! Target capability descriptors and optional trait surface for theme hosts.
//!
//! Targets declare what optional capabilities they support (`TargetCapabilities`)
//! and implement the lightweight `ThemeTarget` trait. Optional features default
//! cleanly so extending the trait with new capabilities never forces existing
//! targets to stub boilerplate.
use crate::media_library::{MediaEntry, MediaMode};

/// Declarative per-target capability flags for the shared 4-library theme UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TargetCapabilities {
    /// Whether Wallpaper Engine `web` / `scene` projects can be applied.
    pub(crate) live_wallpapers: bool,
    /// Whether the target exposes full-UI `theme.css` editing (`编辑主题`).
    pub(crate) theme_editor: bool,
    /// Whether the target provides video timeline scrub & playback speed UI.
    pub(crate) video_transport: bool,
    /// Optional short badge shown on unsupported media entries (e.g. "Codex only").
    pub(crate) unsupported_media_badge: Option<&'static str>,
    /// Optional tooltip shown when hovering an unsupported media entry.
    pub(crate) unsupported_media_hint: Option<&'static str>,
}

impl Default for TargetCapabilities {
    fn default() -> Self {
        Self {
            live_wallpapers: false,
            theme_editor: true,
            video_transport: false,
            unsupported_media_badge: None,
            unsupported_media_hint: None,
        }
    }
}

impl TargetCapabilities {
    pub(crate) fn can_apply_media(self, entry: &MediaEntry, mode: MediaMode) -> bool {
        match mode {
            MediaMode::All => false,
            MediaMode::Themes | MediaMode::Images | MediaMode::Videos => true,
            MediaMode::WallpaperEngine => {
                entry.kind == "video" || (self.live_wallpapers && entry.live_kind(mode).is_some())
            }
        }
    }
}

/// Optional target contract implemented by each host (`Switcher`, `AntigravityPanel`,
/// or future app targets) to describe its theme capabilities and live state.
pub(crate) trait ThemeTarget {
    fn theme_capabilities(&self) -> TargetCapabilities;
    fn active_theme_name(&self) -> String;
    fn active_theme_status(&self) -> String;
    fn has_active_theme(&self) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_entry(kind: &str) -> MediaEntry {
        MediaEntry {
            path: PathBuf::from("sample"),
            name: "sample".into(),
            kind: kind.into(),
            preview: None,
            dimensions: None,
            bytes: None,
            modified: 0,
            created: 0,
        }
    }

    #[test]
    fn default_capabilities_allow_images_videos_and_workshop_video_only() {
        let caps = TargetCapabilities::default();
        assert!(caps.can_apply_media(&sample_entry("image"), MediaMode::Images));
        assert!(caps.can_apply_media(&sample_entry("video"), MediaMode::Videos));
        assert!(caps.can_apply_media(&sample_entry("video"), MediaMode::WallpaperEngine));
        assert!(!caps.can_apply_media(&sample_entry("web"), MediaMode::WallpaperEngine));
        assert!(!caps.can_apply_media(&sample_entry("scene"), MediaMode::WallpaperEngine));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn live_wallpapers_capability_enables_workshop_web_and_scene() {
        let caps = TargetCapabilities {
            live_wallpapers: true,
            ..TargetCapabilities::default()
        };
        assert!(caps.can_apply_media(&sample_entry("web"), MediaMode::WallpaperEngine));
        assert!(caps.can_apply_media(&sample_entry("scene"), MediaMode::WallpaperEngine));
        assert!(!caps.can_apply_media(&sample_entry("application"), MediaMode::WallpaperEngine));
    }
}
