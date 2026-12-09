//! Shared theme document, live effects, and media style key model reused across
//! all targets (Codex, Antigravity, and future desktop/agent targets).
use crate::media_library::{LiveWallpaperKind, MediaEntry, MediaMode, MediaStyle, wallpaper_video};
use anyhow::Result;
use std::path::{Path, PathBuf};

/// No explicit colors: the renderer derives the entire palette from the art.
pub(crate) const DEFAULT_MEDIA_JSON: &str = "{}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ComposerTransparency {
    pub normal: u8,
    pub occluded: u8,
}

impl Default for ComposerTransparency {
    fn default() -> Self {
        Self {
            normal: 90,
            occluded: 20,
        }
    }
}

impl ComposerTransparency {
    pub(crate) fn is_valid(self) -> bool {
        self.normal <= 100 && self.occluded <= 100
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EditorEffects {
    pub panel: u8,
    pub wallpaper: u8,
    pub blur: u8,
    pub composer: ComposerTransparency,
    pub volume: u8,
    pub muted: bool,
    pub global_muted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThemeDocument {
    pub id: String,
    pub json: String,
    pub css: Option<String>,
    pub full_ui: bool,
}

pub(crate) fn live_wallpaper_selection(id: &str) -> Option<(LiveWallpaperKind, &str)> {
    id.strip_prefix("wallpaper-engine-live-web:")
        .map(|project| (LiveWallpaperKind::Web, project))
        .or_else(|| {
            id.strip_prefix("wallpaper-engine-live-scene:")
                .map(|project| (LiveWallpaperKind::Scene, project))
        })
}

pub(crate) fn live_selection_id(project: &Path, kind: LiveWallpaperKind) -> String {
    match kind {
        LiveWallpaperKind::Web => format!("wallpaper-engine-live-web:{}", project.display()),
        LiveWallpaperKind::Scene => format!("wallpaper-engine-live-scene:{}", project.display()),
    }
}

/// Resolve a media selection ID to the preferences key it shares with framing.
/// Theme folders are absolute paths and never match these prefixes.
pub(crate) fn media_style_key(id: &str) -> Option<PathBuf> {
    let path = id
        .strip_prefix("image:")
        .or_else(|| id.strip_prefix("video:"))
        .map(PathBuf::from)
        .or_else(|| live_wallpaper_selection(id).map(|(_, project)| PathBuf::from(project)))
        .or_else(|| {
            id.strip_prefix("wallpaper-engine:")
                .and_then(|project| wallpaper_video(Path::new(project)).ok())
        })?;
    path.is_absolute().then_some(path)
}

pub(crate) fn media_style_id(entry: &MediaEntry, mode: MediaMode) -> Option<String> {
    if let Some(kind) = entry.live_kind(mode) {
        return Some(live_selection_id(&entry.path, kind));
    }
    entry.can_apply(mode).then(|| {
        if mode == MediaMode::Images {
            format!("image:{}", entry.path.display())
        } else if mode == MediaMode::WallpaperEngine {
            format!("wallpaper-engine:{}", entry.path.display())
        } else {
            format!("video:{}", entry.path.display())
        }
    })
}

pub(crate) fn media_editor_json(style: Option<&MediaStyle>) -> Result<String> {
    Ok(style
        .map(|style| serde_json::to_string_pretty(&style.json))
        .transpose()?
        .unwrap_or_else(|| DEFAULT_MEDIA_JSON.to_owned()))
}

impl ThemeDocument {
    /// Media has no theme folder: its document is a stored style instead.
    pub(crate) fn is_media(&self) -> bool {
        self.media_path().is_some()
    }

    pub(crate) fn media_path(&self) -> Option<PathBuf> {
        media_style_key(&self.id)
    }

    pub(crate) fn supports_audio(&self) -> bool {
        self.id.starts_with("video:")
            || self.id.starts_with("wallpaper-engine:")
            || self.id.starts_with("wallpaper-engine-live-")
    }
}
