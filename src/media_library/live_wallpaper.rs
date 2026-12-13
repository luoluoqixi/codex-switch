//! Shared offscreen Web / Scene live wallpaper capture and preview runtime.
//!
//! Used by Codex, Antigravity, and future targets so every target can stream
//! Wallpaper Engine Web and Scene projects without duplicating WebView2 /
//! WKWebView capture, WebWallGL staging, or pointer forwarding.
use super::LiveWallpaperKind;
use anyhow::Result;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) const WEBVIEW2_DOWNLOAD: &str =
    "https://developer.microsoft.com/microsoft-edge/webview2/#download";

#[cfg(any(windows, target_os = "macos"))]
pub(crate) const WALLPAPER_THIRD_PARTY_NOTICES: &str = concat!(
    "WebWallGL 3.2.0 (modified) - MIT\n",
    include_str!("../../assets/webwallgl/LICENSE"),
    "\n\nMediabunny 1.56.0 - MPL-2.0\n",
    "Source Code Form: https://github.com/Vanilagy/mediabunny/tree/533c857a313b15f98af24ad916eeda27204c38ce\n\n",
    include_str!("../../assets/webwallgl/LICENSE-Mediabunny.txt"),
    "\n\nwe-scene - MIT\n",
    include_str!("../../assets/webwallgl/LICENSE-we-scene.txt"),
);

#[derive(Debug)]
pub(crate) struct WebView2Initialization;

impl std::fmt::Display for WebView2Initialization {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(crate::tr!("media.webview2_initialization_failed"))
    }
}

impl std::error::Error for WebView2Initialization {}

pub(crate) fn live_entry(kind: LiveWallpaperKind, project: &Path) -> Result<PathBuf> {
    match kind {
        LiveWallpaperKind::Web => super::wallpaper_web(project),
        LiveWallpaperKind::Scene => super::wallpaper_scene(project),
    }
}

#[cfg(windows)]
mod capture;
#[cfg(windows)]
pub(crate) use capture::{Capture, Renderer};
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::{Capture, Renderer};
#[cfg(any(windows, target_os = "macos"))]
pub(crate) mod preview;

#[cfg(any(windows, target_os = "macos"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Audio {
    pub muted: bool,
    pub volume: u8,
}

#[cfg(any(windows, target_os = "macos"))]
impl Default for Audio {
    fn default() -> Self {
        Self {
            muted: true,
            volume: 100,
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn stage_player() -> Result<tempfile::TempDir> {
    let directory = tempfile::Builder::new()
        .prefix("codex-switch-player-")
        .tempdir()?;
    for (name, contents) in [
        (
            "index.html",
            include_bytes!("live_wallpaper/capture/webwallgl.html").as_slice(),
        ),
        (
            "player.js",
            include_bytes!("live_wallpaper/capture/webwallgl.mjs").as_slice(),
        ),
        (
            "webwallgl.js",
            include_bytes!("../../assets/webwallgl/webwallgl.mjs").as_slice(),
        ),
        (
            "mediabunny.js",
            include_bytes!("../../assets/webwallgl/mediabunny.mjs").as_slice(),
        ),
        (
            "THIRD-PARTY-NOTICES.txt",
            WALLPAPER_THIRD_PARTY_NOTICES.as_bytes(),
        ),
    ] {
        fs::write(directory.path().join(name), contents)?;
    }
    Ok(directory)
}
