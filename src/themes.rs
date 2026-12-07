//! Theme library and the lifetime of the optional, in-process CDP worker.
//! Import reads theme metadata to locate and name the extracted theme.
mod cdp;
mod editor;
mod identity;
mod image_import;
mod image_wallpaper;
mod payload;
mod playback;
mod preview;
mod quality;
mod video_apply;
mod video_transfer;
mod video_wallpaper;
mod web_wallpaper;
pub(crate) use editor::{EditorEffects, ThemeDocument};
pub(crate) use playback::{PlaybackControl, WallpaperPlayback};
pub(crate) use preview::ThemePreview;
pub(crate) use quality::{SceneAntialiasing, SceneDetail, WallpaperPerformance, WallpaperQuality};
pub(crate) use video_apply::{Cancelled as VideoApplyCancelled, VideoApply};
pub(crate) use video_transfer::video_confirmation_threshold;
pub(crate) use web_wallpaper::live_selection_id;
pub(crate) use web_wallpaper::live_wallpaper_selection;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use web_wallpaper::preview as media_preview;
pub(crate) use web_wallpaper::{WEBVIEW2_DOWNLOAD, WebView2Initialization};
pub(crate) const VIDEO_SPEED_TENTHS: std::ops::RangeInclusive<u8> = 1..=30;
const DEFAULT_VIDEO_SPEED_TENTHS: u8 = 10;

pub(crate) fn global_mute_label(muted: bool) -> &'static str {
    if muted {
        crate::tr!("media.global_muted_label_on")
    } else {
        crate::tr!("media.global_muted_label_off")
    }
}

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

pub(super) const DEBUG_PORT: u16 = 9347;
static PROFILE: OnceLock<Mutex<PathBuf>> = OnceLock::new();
static LEGACY_PROFILE: OnceLock<PathBuf> = OnceLock::new();
static EXECUTABLE: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

pub(crate) fn set_expected_executable(path: Option<PathBuf>) {
    if let Some(path) = path
        && let Ok(mut expected) = EXECUTABLE.get_or_init(|| Mutex::new(None)).lock()
    {
        *expected = Some(path);
    }
}

fn verify_listener(port: u16) -> Result<()> {
    let expected = EXECUTABLE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| {
            anyhow::anyhow!(crate::tr!(
                "themes.could_not_verify_the_codex_process_identity"
            ))
        })?;
    #[cfg(target_os = "windows")]
    {
        identity::verify_listener(port, expected.as_deref())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = port;
        drop(expected);
        Ok(())
    }
}

fn debug_ports() -> Result<Vec<u16>> {
    #[cfg(target_os = "windows")]
    {
        let expected = EXECUTABLE
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| {
                anyhow::anyhow!(crate::tr!(
                    "themes.could_not_verify_the_codex_process_identity"
                ))
            })?;
        identity::listener_ports(expected.as_deref())
    }
    #[cfg(not(target_os = "windows"))]
    {
        // Keep the existing launcher port and the Dream/Dynamic Skin default.
        Ok(vec![DEBUG_PORT, 9335])
    }
}

/// Only the user's existing Open/Restart command consumes these arguments.
pub(crate) fn launch_arguments() -> Result<Vec<OsString>> {
    let profile = current_profile().context(crate::tr!(
        "themes.the_theme_runtime_directory_is_not_initialized"
    ))?;
    fs::create_dir_all(&profile).context(crate::tr!(
        "themes.could_not_create_the_codex_browser_data_directory_for"
    ))?;
    Ok(debug_arguments(&profile))
}

/// The browser profile follows the theme state into the application directory.
/// A Codex that still held the previous directory open at startup only blocks
/// the move until the next Open or Restart command.
fn current_profile() -> Option<PathBuf> {
    let profile = PROFILE.get()?.lock().ok()?.clone();
    if let Some(legacy) = LEGACY_PROFILE.get()
        && !profile.exists()
        && legacy.is_dir()
        && let Err(error) = fs::rename(legacy, &profile)
    {
        crate::log_warn!(
            "could not move the browser profile {} to {}: {error:#}",
            legacy.display(),
            profile.display()
        );
        return Some(legacy.clone());
    }
    Some(profile)
}

fn debug_arguments(profile: &Path) -> Vec<OsString> {
    vec![
        "--remote-debugging-address=127.0.0.1".into(),
        format!("--remote-debugging-port={DEBUG_PORT}").into(),
        format!("--user-data-dir={}", profile.display()).into(),
    ]
}

pub(crate) fn verify_launch_endpoint() -> Result<()> {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if cdp::is_available() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(250));
    }
    anyhow::bail!(crate::tr!(
        "themes.the_app_opened_but_its_theme_debugging_connection_could"
    ))
}

pub(crate) fn has_debug_endpoint() -> bool {
    cdp::is_available()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum ThemeStatus {
    #[default]
    Off,
    WaitingForConnection,
    WaitingForWindow,
    Applied(usize),
    /// At least one window took the theme, but other Codex windows (for example
    /// a detached thread window) did not. They keep retrying in the background.
    PartiallyApplied {
        windows: usize,
        failed: Vec<String>,
    },
    Failed(String),
}

impl ThemeStatus {
    pub(crate) fn is_applied(&self) -> bool {
        matches!(self, Self::Applied(_) | Self::PartiallyApplied { .. })
    }
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Off => crate::tr!("themes.theme_off_the_theme_worker_has_stopped").into(),
            Self::WaitingForConnection => {
                crate::tr!("themes.theme_selected_waiting_for_the_codex_debugging_connection_open")
                    .into()
            }
            Self::WaitingForWindow => {
                crate::tr!("themes.debugging_connected_waiting_for_the_main_codex_window").into()
            }
            Self::Applied(windows) => {
                crate::tr!("themes.theme_applied_to_codex_windows_without_restarting"; windows = windows)
            }
            Self::PartiallyApplied { windows, failed } => crate::tr!(
                "themes.theme_applied_to_n_codex_windows_but_n_others_failed";
                windows = windows,
                failed = failed.len()
            ),
            Self::Failed(error) => crate::tr!("themes.could_not_apply_theme"; error = error),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ThemeEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub modified: u128,
    pub created: u128,
    pub preview: Option<ThemePreview>,
}

#[derive(Clone)]
pub(crate) struct ThemeSnapshot {
    pub themes: Vec<ThemeEntry>,
    pub selected: Option<String>,
    pub transparency: u8,
    pub wallpaper_reveal: u8,
    pub composer: ComposerTransparency,
    pub full_ui: bool,
    pub global_muted: bool,
    pub video_muted: bool,
    pub video_volume: u8,
    pub video_speed_tenths: u8,
    pub status: ThemeStatus,
    pub image: Option<PathBuf>,
    pub video: Option<PathBuf>,
    pub library_error: Option<String>,
}
impl Default for ThemeSnapshot {
    fn default() -> Self {
        Self {
            themes: Vec::new(),
            selected: None,
            transparency: 30,
            wallpaper_reveal: 100,
            composer: ComposerTransparency::default(),
            full_ui: false,
            global_muted: false,
            video_muted: true,
            video_volume: 100,
            video_speed_tenths: DEFAULT_VIDEO_SPEED_TENTHS,
            status: ThemeStatus::Off,
            image: None,
            video: None,
            library_error: None,
        }
    }
}

impl ThemeSnapshot {
    /// The library item may be a Wallpaper Engine project, while video holds
    /// the actual media file needed by the shared video player.
    pub(crate) fn media_path(&self) -> Option<&Path> {
        if let Some(project) = self.selected.as_deref().and_then(|id| {
            id.strip_prefix("wallpaper-engine:")
                .or_else(|| live_wallpaper_selection(id).map(|(_, path)| path))
        }) {
            Some(Path::new(project))
        } else {
            self.image.as_deref().or(self.video.as_deref())
        }
    }

    pub(crate) fn web_active(&self) -> bool {
        self.selected
            .as_deref()
            .is_some_and(web_wallpaper::is_selection)
    }
}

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
    fn is_valid(self) -> bool {
        self.normal <= 100 && self.occluded <= 100
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Effects {
    transparency: u8,
    wallpaper_reveal: u8,
    composer: ComposerTransparency,
    full_ui: bool,
    global_muted: bool,
    video_muted: bool,
    video_volume: u8,
    video_speed_tenths: u8,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            transparency: 30,
            wallpaper_reveal: 100,
            composer: ComposerTransparency::default(),
            full_ui: false,
            global_muted: false,
            video_muted: true,
            video_volume: 100,
            video_speed_tenths: DEFAULT_VIDEO_SPEED_TENTHS,
        }
    }
}

impl Effects {
    fn from_saved(saved: &Value) -> Self {
        let defaults = Self::default();
        let percent = |value: &Value| {
            value
                .as_u64()
                .filter(|value| *value <= 100)
                .map(|value| value as u8)
        };
        if let Some(effects) = saved["effects"].as_object() {
            let get = |key: &str| effects.get(key).unwrap_or(&Value::Null);
            return Self {
                transparency: percent(get("panelTransparency")).unwrap_or(defaults.transparency),
                wallpaper_reveal: percent(get("wallpaperReveal"))
                    .unwrap_or(defaults.wallpaper_reveal),
                composer: ComposerTransparency {
                    normal: percent(get("composerTransparency"))
                        .unwrap_or(defaults.composer.normal),
                    occluded: percent(get("composerOccludedTransparency"))
                        .unwrap_or(defaults.composer.occluded),
                },
                full_ui: get("fullUi").as_bool().unwrap_or(defaults.full_ui),
                global_muted: get("globalMuted")
                    .as_bool()
                    .unwrap_or(defaults.global_muted),
                video_muted: get("videoMuted").as_bool().unwrap_or(defaults.video_muted),
                video_volume: percent(get("videoVolume")).unwrap_or(defaults.video_volume),
                video_speed_tenths: percent(get("videoSpeedTenths"))
                    .filter(|speed| VIDEO_SPEED_TENTHS.contains(speed))
                    .unwrap_or(defaults.video_speed_tenths),
            };
        }
        // Previous releases stored overrides per theme. Adopt the selected
        // theme's explicit choices once, then keep them across every theme.
        let selected = saved["selected"].as_str().unwrap_or_default();
        Self {
            transparency: percent(&saved["transparency"][selected])
                .unwrap_or(defaults.transparency),
            full_ui: saved["fullUi"][selected]
                .as_bool()
                .unwrap_or(defaults.full_ui),
            ..defaults
        }
    }

    fn saved(self) -> Value {
        json!({
            "panelTransparency": self.transparency,
            "wallpaperReveal": self.wallpaper_reveal,
            "composerTransparency": self.composer.normal,
            "composerOccludedTransparency": self.composer.occluded,
            "fullUi": self.full_ui,
            "globalMuted": self.global_muted,
            "videoMuted": self.video_muted,
            "videoVolume": self.video_volume,
            "videoSpeedTenths": self.video_speed_tenths,
        })
    }
}

#[derive(Clone)]
pub(crate) struct ThemeService {
    inner: Arc<Mutex<Library>>,
}
struct Library {
    web_framing: crate::media_library::Framing,
    /// Stored full styles of images, videos and Wallpaper Engine projects.
    media: crate::media_library::MediaLibrary,
    state_path: PathBuf,
    restored: bool,
    selected: Option<String>,
    unsaved_theme: Option<editor::ThemeDocument>,
    image: Option<image_wallpaper::ImageWallpaper>,
    video: Option<video_wallpaper::VideoWallpaper>,
    effects: Effects,
    background_playback: bool,
    wallpaper_performance: WallpaperPerformance,
    worker: Option<Worker>,
    errors: Arc<Mutex<Option<String>>>,
    status: Arc<Mutex<ThemeStatus>>,
}
enum WorkerCommand {
    Update(
        String,
        mpsc::Sender<Result<ThemeStatus>>,
        Option<VideoApply>,
    ),
    Effects(Effects, mpsc::Sender<Result<Option<ThemeStatus>>>),
    Playback(
        String,
        Option<PlaybackControl>,
        mpsc::Sender<Result<Option<WallpaperPlayback>>>,
    ),
    Stop,
    Detach,
}
struct Worker {
    commands: mpsc::Sender<WorkerCommand>,
    thread: Option<JoinHandle<Result<()>>>,
}
impl Worker {
    fn effects(&self, effects: Effects) -> Result<Option<ThemeStatus>> {
        let (reply, receiver) = mpsc::channel();
        self.commands
            .send(WorkerCommand::Effects(effects, reply))
            .context(crate::tr!("themes.the_theme_worker_exited"))?;
        receiver.recv().context(crate::tr!(
            "themes.the_theme_worker_returned_no_application_result"
        ))?
    }

    fn update(&self, script: String, control: Option<VideoApply>) -> Result<ThemeStatus> {
        let (reply, receiver) = mpsc::channel();
        self.commands
            .send(WorkerCommand::Update(script, reply, control))
            .context(crate::tr!("themes.the_theme_worker_exited"))?;
        receiver.recv().context(crate::tr!(
            "themes.the_theme_worker_returned_no_application_result"
        ))?
    }
    fn stop(mut self) -> Result<()> {
        self.finish(WorkerCommand::Stop)
    }
    fn detach(mut self) -> Result<()> {
        self.finish(WorkerCommand::Detach)
    }
    fn finish(&mut self, command: WorkerCommand) -> Result<()> {
        let _ = self.commands.send(command);
        self.thread.take().unwrap().join().map_err(|_| {
            anyhow::anyhow!(crate::tr!("themes.the_theme_worker_exited_unexpectedly"))
        })?
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.detach();
        }
    }
}

impl ThemeService {
    #[cfg(test)]
    pub(crate) fn new(state_path: PathBuf) -> Self {
        Self::with_legacy_profile(state_path, None)
    }

    /// `legacy_root` is the Codex configuration directory whose `backups`
    /// folder held the browser profile before state moved to `~/.codex-switch`.
    pub(crate) fn with_legacy_profile(state_path: PathBuf, legacy_root: Option<PathBuf>) -> Self {
        if let Some(root) = &legacy_root {
            let _ = LEGACY_PROFILE.set(root.join("backups").join(".theme-codex-profile"));
        }
        let media = crate::media_library::MediaLibrary::new(
            state_path.with_file_name("media-library.json"),
        );
        let _ = PROFILE.set(Mutex::new(browser_directory(&state_path)));
        Self {
            inner: Arc::new(Mutex::new(Library {
                media,
                state_path,
                web_framing: Default::default(),
                restored: false,
                selected: None,
                unsaved_theme: None,
                image: None,
                video: None,
                effects: Effects::default(),
                background_playback: true,
                wallpaper_performance: WallpaperPerformance::default(),
                worker: None,
                errors: Arc::new(Mutex::new(None)),
                status: Arc::new(Mutex::new(ThemeStatus::Off)),
            })),
        }
    }

    pub(crate) fn directory(&self, configured: &str) -> Result<PathBuf> {
        theme_directory(configured)
    }

    pub(crate) fn snapshot(&self, directory: &str) -> Result<ThemeSnapshot> {
        let root = self.directory(directory)?;
        let scan_result = scan_library(&root);
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_read_theme_state")))?;
        let mut library_error = None;
        let themes = match scan_result {
            Ok(themes) => themes,
            Err(error) => {
                let mut has_web_selection = library
                    .selected
                    .as_deref()
                    .is_some_and(web_wallpaper::is_selection);
                if !library.restored
                    && let Ok(saved) = library.load_saved()
                {
                    library.image = image_wallpaper::ImageWallpaper::from_saved(&saved);
                    library.video = video_wallpaper::VideoWallpaper::from_saved(&saved);
                    has_web_selection = saved["selected"]
                        .as_str()
                        .is_some_and(web_wallpaper::is_selection);
                }
                if library.image.is_some() || library.video.is_some() || has_web_selection {
                    library_error = Some(format!("{error:#}"));
                    Vec::new()
                } else {
                    if library.selected.is_some() {
                        library.disable()?;
                        library.save()?;
                    }
                    return Err(error);
                }
            }
        };
        if !library.restored {
            library.restored = true;
            if let Err(error) = library.restore(&themes) {
                library.report(crate::tr!("themes.could_not_restore_the_theme"; error = format!("{:#}", error)));
            }
        }
        // A changed theme directory must never silently keep using the old library.
        if library.selected.as_ref().is_some_and(|id| {
            library.image.is_none()
                && library.video.is_none()
                && !web_wallpaper::is_selection(id)
                && !themes.iter().any(|theme| &theme.id == id)
        }) {
            library.disable()?;
            library.save()?;
        }
        Ok(ThemeSnapshot {
            status: library
                .status
                .lock()
                .map_err(|_| {
                    anyhow::anyhow!(crate::tr!(
                        "themes.could_not_read_the_theme_application_status"
                    ))
                })?
                .clone(),
            transparency: library.effects.transparency,
            wallpaper_reveal: library.effects.wallpaper_reveal,
            composer: library.effects.composer,
            selected: library.selected.clone(),
            full_ui: library.full_ui()?,
            global_muted: library.effects.global_muted,
            video_muted: library.effects.video_muted,
            video_volume: library.effects.video_volume,
            video_speed_tenths: library.effects.video_speed_tenths,
            image: library.image.as_ref().map(|image| image.path.clone()),
            video: library.video.as_ref().map(|video| video.path.clone()),
            library_error,
            themes,
        })
    }

    pub(crate) fn select(&self, directory: &str, id: Option<String>) -> Result<String> {
        if let Some(id) = &id {
            ensure!(
                scan_library(&self.directory(directory)?)?
                    .iter()
                    .any(|entry| &entry.id == id),
                crate::tr!("themes.the_theme_directory_no_longer_exists_refresh_and_try")
            );
        }
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_update_theme_state")))?;
        if !library.restored {
            let saved = library.load_saved()?;
            library.selected = saved["selected"].as_str().map(str::to_owned);
            library.image = image_wallpaper::ImageWallpaper::from_saved(&saved);
            library.video = video_wallpaper::VideoWallpaper::from_saved(&saved);
            library.restored = true;
        }
        if let Some(id) = id {
            let script = library.build_package(&id, library.effects)?;
            let previous_id = library.selected.clone();
            let previous = library.image.take();
            let previous_video = library.video.take();
            let result = library.activate(id, script);
            if result.is_err() {
                library.image = previous;
                library.video = previous_video;
                library.selected = previous_id;
                library.save()?;
            }
            let status = result?;
            Ok(status.message())
        } else {
            library.disable()?;
            library.save()?;
            Ok(crate::tr!("themes.theme_off_the_theme_worker_has_stopped").into())
        }
    }

    #[cfg(test)]
    pub(crate) fn set_effects(
        &self,
        value: u8,
        wallpaper_reveal: u8,
        full_ui: bool,
    ) -> Result<String> {
        self.set_theme_effects(value, wallpaper_reveal, None, full_ui)
    }

    pub(crate) fn set_theme_effects(
        &self,
        value: u8,
        wallpaper_reveal: u8,
        composer: Option<ComposerTransparency>,
        full_ui: bool,
    ) -> Result<String> {
        ensure!(
            value <= 100
                && wallpaper_reveal <= 100
                && composer.is_none_or(ComposerTransparency::is_valid),
            crate::tr!("themes.transparency_must_be_between_0_and_100")
        );
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_update_theme_state")))?;
        let id = library
            .selected
            .clone()
            .context(crate::tr!("themes.enable_a_theme_first"))?;
        // Media keeps its own switch; the shared one only moves with a theme.
        let media_key = library.media_style_key(library.selected.as_deref());
        let full_ui_changed = match &media_key {
            Some(key) => library.media.style(key)?.is_some_and(|style| style.full_ui) != full_ui,
            None => library.effects.full_ui != full_ui,
        };
        let effects = Effects {
            transparency: value,
            wallpaper_reveal,
            composer: composer.unwrap_or(library.effects.composer),
            full_ui: if media_key.is_some() {
                library.effects.full_ui
            } else {
                full_ui
            },
            ..library.effects
        };
        let previous = std::mem::replace(&mut library.effects, effects);
        if let Some(key) = &media_key
            && full_ui_changed
            && let Err(error) = library.media.save_full_ui(key, full_ui)
        {
            library.effects = previous;
            return Err(error);
        }
        let result = (|| {
            if !full_ui_changed
                && previous.full_ui == effects.full_ui
                && let Some(worker) = &library.worker
                && worker
                    .thread
                    .as_ref()
                    .is_some_and(|thread| !thread.is_finished())
            {
                library.save()?;
                if let Some(status) = worker.effects(effects)? {
                    return Ok(status);
                }
            }
            let script = library.build_active(&id, effects)?;
            library.activate(id.clone(), script)
        })();
        let status = match result {
            Ok(status) => status,
            Err(error) => {
                library.effects = previous;
                library.save()?;
                return Err(error);
            }
        };
        Ok(if status.is_applied() {
            crate::tr!("themes.background_transparency_set_to"; value = value, wallpaper = wallpaper_reveal)
        } else {
            crate::tr!("themes.background_transparency_saved_as"; value = value, wallpaper = wallpaper_reveal, arg0 = status.message())
        })
    }

    pub(crate) fn set_global_muted(&self, muted: bool) -> Result<String> {
        self.update_video_preferences(|effects| effects.global_muted = muted)?;
        Ok(if muted {
            crate::tr!("media.global_muted_on")
        } else {
            crate::tr!("media.global_muted_off")
        }
        .into())
    }

    pub(crate) fn set_video_muted(&self, muted: bool) -> Result<String> {
        self.update_video_preferences(|effects| {
            if effects.video_muted && !muted {
                effects.global_muted = false;
            }
            effects.video_muted = muted;
        })?;
        Ok(crate::tr!("media.video_sound_saved").into())
    }

    pub(crate) fn set_video_volume(&self, volume: u8) -> Result<String> {
        ensure!(volume <= 100, crate::tr!("media.video_volume_range"));
        self.update_video_preferences(|effects| effects.video_volume = volume)?;
        Ok(crate::tr!("media.video_sound_saved").into())
    }

    pub(crate) fn set_video_speed(&self, tenths: u8) -> Result<String> {
        ensure!(
            VIDEO_SPEED_TENTHS.contains(&tenths),
            crate::tr!("media.video_speed_range")
        );
        self.update_video_preferences(|effects| effects.video_speed_tenths = tenths)?;
        Ok(crate::tr!("media.video_speed_saved"; value = format!("{:.1}", f64::from(tenths) / 10.)))
    }

    fn update_video_preferences(&self, update: impl FnOnce(&mut Effects)) -> Result<()> {
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_update_theme_state")))?;
        if !library.restored {
            let saved = library.load_saved()?;
            library.selected = saved["selected"].as_str().map(str::to_owned);
            library.image = image_wallpaper::ImageWallpaper::from_saved(&saved);
            library.video = video_wallpaper::VideoWallpaper::from_saved(&saved);
            library.restored = true;
        }
        let mut effects = library.effects;
        update(&mut effects);
        let script = if effects.global_muted != library.effects.global_muted
            || library.video.is_some()
            || library
                .selected
                .as_deref()
                .is_some_and(web_wallpaper::is_selection)
        {
            library
                .selected
                .as_deref()
                .map(|id| library.build_active(id, effects))
                .transpose()?
        } else {
            None
        };
        let previous = std::mem::replace(&mut library.effects, effects);
        let result = if let Some(script) = script {
            let id = library
                .selected
                .clone()
                .context(crate::tr!("themes.enable_a_theme_first"))?;
            library.activate(id, script).map(|_| ())
        } else {
            library.save()
        };
        if let Err(error) = result {
            library.effects = previous;
            library.save()?;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn import_zip(&self, directory: &str, path: &Path) -> Result<String> {
        let root = self.directory(directory)?;
        extract_zip(path, &root)?;
        Ok(crate::tr!("themes.the_theme_zip_was_extracted_to_the_theme_directory").into())
    }

    pub(crate) fn import_files(&self, directory: &str, paths: &[PathBuf]) -> Result<String> {
        ensure!(
            !paths.is_empty(),
            crate::tr!("themes.select_theme_zips_or_background_images")
        );
        let root = self.directory(directory)?;
        let mut imported = 0;
        let mut failures = Vec::new();
        for path in paths {
            let result = if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                self.import_zip(directory, path).map(|_| ())
            } else {
                image_import::import(path, &root)
            };
            match result {
                Ok(()) => imported += 1,
                Err(error) => failures.push(format!(
                    "{}：{error:#}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )),
            }
        }
        ensure!(
            failures.is_empty(),
            crate::tr!("themes.imported_failed_n_n"; imported = imported, arg0 = failures.len(), arg1 = failures.join("\n\n"))
        );
        Ok(crate::tr!("themes.imported_themes_select_one_from_the_dropdown"; imported = imported))
    }

    pub(crate) fn take_error(&self) -> Option<String> {
        self.inner.try_lock().ok()?.errors.try_lock().ok()?.take()
    }

    /// Disconnect before process exit, preserving the current page and saved settings.
    pub(crate) fn shutdown(&self) -> Result<()> {
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_stop_the_theme_worker")))?;
        library.worker.take().map(Worker::detach).transpose()?;
        Ok(())
    }
}

impl Library {
    fn report(&self, message: String) {
        if let Ok(mut error) = self.errors.lock() {
            *error = Some(message);
        }
    }
    fn load_saved(&mut self) -> Result<Value> {
        if !self.state_path.exists() {
            return Ok(Value::Null);
        }
        let saved = crate::state_file::read(&self.state_path, crate::state_file::DEFAULT_MAX_BYTES)
            .context(crate::tr!("themes.invalid_theme_state_file_format"))?;
        self.effects = Effects::from_saved(&saved);
        self.web_framing = crate::media_library::Framing::from_json(&saved["webFraming"]);
        Ok(saved)
    }

    fn restore(&mut self, themes: &[ThemeEntry]) -> Result<()> {
        let saved = self.load_saved()?;
        self.image = image_wallpaper::ImageWallpaper::from_saved(&saved);
        self.video = video_wallpaper::VideoWallpaper::from_saved(&saved);
        if let Some(id) = saved["selected"].as_str() {
            if self.image.is_none()
                && self.video.is_none()
                && !web_wallpaper::is_selection(id)
                && !themes.iter().any(|theme| theme.id == id)
            {
                self.save()?;
                return Ok(());
            }
            let script = match self.build_active(id, self.effects) {
                Ok(script) => script,
                Err(error) => {
                    self.image = None;
                    self.video = None;
                    return Err(error);
                }
            };
            self.activate(id.into(), script)?;
        }
        Ok(())
    }
    fn save(&self) -> Result<()> {
        crate::state_file::write(
            &self.state_path,
            &json!({"selected": self.selected, "effects": self.effects.saved(), "image": self.image.as_ref().map(|image| image.saved()), "video": self.video.as_ref().map(|video| video.saved()), "webFraming": self.selected.as_deref().filter(|id| web_wallpaper::is_selection(id)).map(|_| self.web_framing.json())}),
        )
        .context(crate::tr!("themes.could_not_save_theme_state"))
    }
    fn disable(&mut self) -> Result<()> {
        // Even when renderer cleanup reports an error, no worker may survive Off.
        self.selected = None;
        self.unsaved_theme = None;
        self.image = None;
        self.video = None;
        let result = self.worker.take().map(Worker::stop).transpose();
        *self.status.lock().map_err(|_| {
            anyhow::anyhow!(crate::tr!(
                "themes.could_not_update_theme_application_status"
            ))
        })? = ThemeStatus::Off;
        *self.errors.lock().map_err(|_| {
            anyhow::anyhow!(crate::tr!("themes.could_not_clear_the_theme_error_state"))
        })? = None;
        if let Err(error) = result {
            self.save()?;
            return Err(error);
        }
        Ok(())
    }
    fn activate(&mut self, id: String, script: String) -> Result<ThemeStatus> {
        self.activate_controlled(id, script, None)
    }
    fn activate_controlled(
        &mut self,
        id: String,
        script: String,
        control: Option<VideoApply>,
    ) -> Result<ThemeStatus> {
        if let Some(control) = &control {
            control.check()?;
        }
        let script = script.replace(
            "/*codex-switch-background-playback*/true",
            if self.background_playback {
                "/*codex-switch-background-playback*/true"
            } else {
                "/*codex-switch-background-playback*/false"
            },
        );
        let previous = self.selected.clone();
        // Persist first so a disk failure cannot leave an unrecorded new theme.
        self.selected = Some(id);
        if let Err(error) = self.save() {
            self.selected = previous;
            return Err(error);
        }
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.thread.as_ref().is_some_and(JoinHandle::is_finished))
        {
            let _ = self.worker.take().unwrap().stop();
        }
        if self.worker.is_none() {
            match start_worker(self.errors.clone(), self.status.clone()) {
                Ok(worker) => {
                    self.worker = Some(worker);
                }
                Err(error) => {
                    self.selected = None;
                    let _ = self.save();
                    return Err(error);
                }
            }
        }
        let result = self.worker.as_ref().unwrap().update(script, control);
        if result.is_ok() && self.selected != previous {
            self.unsaved_theme = None;
        }
        result
    }
}

fn start_worker(
    errors: Arc<Mutex<Option<String>>>,
    status: Arc<Mutex<ThemeStatus>>,
) -> Result<Worker> {
    let (commands, receiver) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("codex-theme".into())
        .spawn(move || run_worker(receiver, errors, status, cdp::Runtime::new()))
        .context(crate::tr!("themes.could_not_start_the_theme_worker"))?;
    Ok(Worker {
        commands,
        thread: Some(thread),
    })
}

fn run_worker(
    receiver: mpsc::Receiver<WorkerCommand>,
    errors: Arc<Mutex<Option<String>>>,
    status: Arc<Mutex<ThemeStatus>>,
    mut connection: cdp::Runtime,
) -> Result<()> {
    let mut last_error = None;
    let mut script = None;
    let mut next_refresh = std::time::Instant::now() + Duration::from_millis(1500);
    loop {
        let previous_status = status
            .lock()
            .map(|status| status.clone())
            .unwrap_or(ThemeStatus::Off);
        let delay = next_refresh.saturating_duration_since(std::time::Instant::now());
        let delay = connection
            .live_wallpaper_interval()
            .map_or(delay, |interval| delay.min(interval));
        let (reply, previous_script, control) = match receiver.recv_timeout(delay) {
            Ok(WorkerCommand::Update(source, reply, control)) => {
                let previous = script.replace(source);
                (Some(reply), previous, control)
            }
            Ok(WorkerCommand::Playback(theme, seek, reply)) => {
                let _ = reply.send(connection.wallpaper_playback(&theme, seek.as_ref()));
                // Frequent telemetry must not starve the normal recovery scan.
                if std::time::Instant::now() < next_refresh {
                    continue;
                }
                (None, None, None)
            }
            Ok(WorkerCommand::Effects(effects, reply)) => {
                let result = if let Some(previous) = script.as_deref()
                    && let Some(next) = payload::update_effects(previous, effects)
                {
                    match connection.update_effects(&next) {
                        Ok(next_status) => {
                            if let Ok(mut status) = status.lock() {
                                *status = next_status.clone();
                            }
                            if let Ok(mut error) = errors.lock() {
                                *error = None;
                            }
                            last_error = None;
                            script = Some(next);
                            Ok(Some(next_status))
                        }
                        Err(error) => {
                            let _ = connection.replace(previous);
                            Err(error)
                        }
                    }
                } else {
                    Ok(None)
                };
                let _ = reply.send(result);
                if std::time::Instant::now() < next_refresh {
                    continue;
                }
                (None, None, None)
            }
            Ok(WorkerCommand::Stop) => break,
            // Static themes survive detach. Web frames depend on this worker,
            // so remove the canvas even when capture is waiting to recover.
            Ok(WorkerCommand::Detach) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                return if script.as_deref().is_some_and(web_wallpaper::is_payload) {
                    connection.clear()
                } else {
                    Ok(())
                };
            }
            Err(mpsc::RecvTimeoutError::Timeout) if std::time::Instant::now() < next_refresh => {
                if let Err(error) = connection.pump_web_wallpaper()
                    && let Ok(mut slot) = errors.lock()
                {
                    *slot = Some(format!("{error:#}"));
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (None, None, None),
        };
        next_refresh = std::time::Instant::now() + Duration::from_millis(1500);
        let Some(source) = script.as_deref() else {
            continue;
        };
        let result = if reply.is_some() {
            connection.replace_controlled(source, control.as_ref())
        } else {
            connection.refresh(source)
        };
        if result.is_err() && reply.is_some() {
            // A rejected video preflight must not leave its failed source in
            // the recovery loop or in future-document registrations.
            if let Some(previous) = previous_script.as_deref() {
                if control.is_some() {
                    connection.prepare_video_rollback();
                }
                let _ = connection.replace(previous);
            } else {
                if control.is_some() {
                    connection.finish_video_operation();
                }
                connection.discard_failed_update();
            }
            script = previous_script;
        }
        if control.is_some() {
            connection.finish_video_operation();
        }
        let next_status = match &result {
            Ok(status) => status.clone(),
            Err(error) if error.is::<VideoApplyCancelled>() => previous_status,
            Err(error) => ThemeStatus::Failed(format!("{error:#}")),
        };
        // A partial result is reported once so the user learns that some Codex
        // windows were skipped, but it is not an error in the status line.
        let next_error = match &next_status {
            ThemeStatus::Failed(error) => Some(crate::tr!(
                "themes.could_not_apply_theme";
                error = error
            )),
            ThemeStatus::PartiallyApplied { .. } => Some(next_status.message()),
            _ => None,
        };
        if let Ok(mut slot) = errors.lock() {
            if next_error.is_none() || reply.is_some() {
                *slot = None;
            } else if next_error != last_error {
                *slot = next_error.clone();
            }
        }
        if let Some(error) = &next_error {
            if last_error.as_ref() != Some(error) {
                match &next_status {
                    ThemeStatus::PartiallyApplied { .. } => crate::log_warn!("{error}"),
                    _ => crate::log_error!("{error}"),
                }
            }
        } else if last_error.is_some() {
            crate::log_info!("theme worker recovered: {}", next_status.message());
        }
        last_error = next_error;
        if let Ok(mut status) = status.lock() {
            *status = next_status;
        }
        if let Some(reply) = reply {
            let _ = reply.send(result);
        }
    }
    let result = connection.clear();
    if let Ok(mut status) = status.lock() {
        *status = ThemeStatus::Off;
    }
    result
}

pub(crate) fn theme_directory(configured: &str) -> Result<PathBuf> {
    resource_directory("Themes", configured)
}

pub(crate) fn resource_directory(folder: &str, configured: &str) -> Result<PathBuf> {
    let configured = configured.trim().trim_matches('"');
    if configured.is_empty() {
        Ok(crate::store::application_directory()?.join(folder))
    } else {
        Ok(std::path::absolute(configured)?)
    }
}

pub(crate) fn compatibility_roots(folder: &str, primary: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(windows)]
    if let Ok(executable) = std::env::current_exe()
        && let Some(parent) = executable.parent()
    {
        roots.push(parent.join(folder));
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::home_dir() {
        roots.push(
            home.join("Library/Application Support/Codex Switch")
                .join(folder),
        );
    }
    let canonical_primary = fs::canonicalize(primary).ok();
    roots.retain(|root| {
        root.is_dir()
            && fs::canonicalize(root).is_ok_and(|path| Some(&path) != canonical_primary.as_ref())
    });
    roots
}

pub(crate) fn in_compatibility_root(path: &Path, roots: &[PathBuf]) -> bool {
    roots
        .iter()
        .any(|root| fs::canonicalize(root).is_ok_and(|root| path.starts_with(root)))
}

fn scan_library(root: &Path) -> Result<Vec<ThemeEntry>> {
    let mut themes = scan(root)?;
    let mut seen: HashSet<_> = themes
        .iter()
        .filter_map(|theme| fs::canonicalize(&theme.id).ok())
        .collect();
    for legacy in compatibility_roots("Themes", root) {
        // Unreadable optional sources must not prevent loading the primary library.
        if let Ok(entries) = scan(&legacy) {
            themes.extend(
                entries.into_iter().filter(|entry| {
                    fs::canonicalize(&entry.id).is_ok_and(|path| seen.insert(path))
                }),
            );
        }
    }
    Ok(themes)
}

fn browser_directory(state_path: &Path) -> PathBuf {
    // Browser storage must never appear as a deletable configuration backup.
    state_path
        .parent()
        .unwrap_or(Path::new("."))
        .join(".theme-codex-profile")
}

fn scan(root: &Path) -> Result<Vec<ThemeEntry>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut pending = vec![root.to_path_buf()];
    let mut seen = HashSet::new();
    let mut themes = Vec::new();
    while let Some(path) = pending.pop() {
        let canonical = fs::canonicalize(&path)
            .context(crate::tr!("themes.could_not_read_the_theme_directory"))?;
        if !seen.insert(canonical) {
            continue;
        }
        if path.join("theme.json").is_file() {
            let raw = payload::read_theme(&path).ok();
            themes.push(ThemeEntry {
                id: std::path::absolute(&path)?.to_string_lossy().into_owned(),
                name: payload::theme_name(&path),
                version: raw
                    .as_ref()
                    .and_then(|raw| raw["version"].as_str().map(str::to_owned))
                    .unwrap_or_default(),
                modified: crate::library_order::timestamp(
                    fs::metadata(path.join("theme.json")).and_then(|metadata| metadata.modified()),
                ),
                created: crate::library_order::timestamp(
                    fs::metadata(&path).and_then(|metadata| metadata.created()),
                ),
                preview: raw
                    .as_ref()
                    .and_then(|raw| ThemePreview::from_theme(&path, raw)),
            });
        }
        for entry in
            fs::read_dir(&path).context(crate::tr!("themes.could_not_list_the_theme_directory"))?
        {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    let mut counts = BTreeMap::<String, usize>::new();
    for entry in &themes {
        *counts.entry(entry.name.clone()).or_default() += 1;
    }
    for entry in &mut themes {
        if counts[&entry.name] > 1 {
            let relative = Path::new(&entry.id)
                .strip_prefix(root)
                .unwrap_or(Path::new(&entry.id));
            entry.name = format!("{} · {}", entry.name, relative.display());
        }
    }
    themes.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    Ok(themes)
}

fn extract_zip(path: &Path, root: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(
        File::open(path).context(crate::tr!("themes.could_not_open_the_zip_file"))?,
    )
    .context(crate::tr!("themes.could_not_extract_the_zip_file"))?;
    let mut names = Vec::with_capacity(archive.len());
    let mut first_directory = None;
    for ix in 0..archive.len() {
        let entry = archive
            .by_index(ix)
            .context(crate::tr!("themes.could_not_read_a_zip_entry"))?;
        let name = entry.name().replace('\\', "/");
        if first_directory.is_none()
            && let Some((directory, _)) = name.split_once('/')
            && !directory.is_empty()
            && !directory.starts_with('.')
        {
            first_directory = Some(format!("{directory}/"));
        }
        names.push(name);
    }
    let metadata = names
        .iter()
        .position(|name| name == "manifest.json")
        .map(|index| (String::new(), index, true))
        .or_else(|| {
            names
                .iter()
                .position(|name| name == "theme.json")
                .map(|index| (String::new(), index, false))
        })
        .or_else(|| {
            let prefix = first_directory?;
            let manifest = format!("{prefix}manifest.json");
            names
                .iter()
                .position(|name| name == &manifest)
                .map(|index| (prefix.clone(), index, true))
                .or_else(|| {
                    let theme = format!("{prefix}theme.json");
                    names
                        .iter()
                        .position(|name| name == &theme)
                        .map(|index| (prefix, index, false))
                })
        })
        .context(crate::tr!("themes.no_theme_metadata_was_found_in_the_zip"))?;
    let (prefix, metadata_index, is_manifest) = metadata;
    let metadata: Value = {
        let mut entry = archive.by_index(metadata_index)?;
        let mut bytes = Vec::new();
        io::Read::read_to_end(&mut entry, &mut bytes)
            .context(crate::tr!("themes.could_not_read_theme_metadata"))?;
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .context(crate::tr!("themes.theme_metadata_is_not_valid_json"))?
    };
    let name = if is_manifest {
        metadata["themeId"].as_str()
    } else {
        ["themeId", "id", "name", "displayName", "title"]
            .into_iter()
            .find_map(|key| metadata[key].as_str())
    }
    .map(str::trim)
    .filter(|name| !name.is_empty())
    .context(crate::tr!(
        "themes.theme_metadata_must_contain_a_nonempty_name_or_id"
    ))?;
    let folder = theme_folder_name(name)?;
    fs::create_dir_all(root).context(crate::tr!(
        "image_import.could_not_create_the_theme_directory"
    ))?;
    let root = fs::canonicalize(root)?;
    let target = root.join(folder);
    if target.exists() {
        ensure!(
            fs::canonicalize(&target)?.starts_with(&root),
            crate::tr!("themes.the_theme_folder_cannot_write_outside_the_theme_directory")
        );
    }
    fs::create_dir_all(&target).context(crate::tr!("themes.could_not_create_the_theme_folder"))?;
    let root = fs::canonicalize(target)?;
    for (ix, name) in names.iter().enumerate() {
        let Some(relative) = name.strip_prefix(&prefix) else {
            continue;
        };
        if relative.is_empty() {
            continue;
        }
        let mut entry = archive
            .by_index(ix)
            .context(crate::tr!("themes.could_not_read_a_zip_entry"))?;
        // These are ordinary extraction write boundaries, never theme validation.
        entry.enclosed_name().context(crate::tr!(
            "themes.a_zip_entry_cannot_write_outside_the_theme_directory"
        ))?;
        let relative = Path::new(relative);
        ensure!(
            relative.components().all(|part| matches!(
                part,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )),
            crate::tr!("themes.a_zip_entry_cannot_write_outside_its_theme_folder")
        );
        let destination = root.join(relative);
        let mut ancestor = destination.as_path();
        loop {
            if ancestor.exists() {
                ensure!(
                    fs::canonicalize(ancestor)?.starts_with(&root),
                    crate::tr!("themes.a_zip_entry_cannot_write_outside_the_theme_directory_2")
                );
            }
            if ancestor == root {
                break;
            }
            ancestor = ancestor
                .parent()
                .context(crate::tr!("themes.invalid_zip_entry_path"))?;
        }
        if entry.is_dir() {
            fs::create_dir_all(&destination)?;
        } else {
            fs::create_dir_all(
                destination
                    .parent()
                    .context(crate::tr!("themes.invalid_zip_entry_path"))?,
            )?;
            // Do not create archive-provided symlinks; extract their bytes like a file.
            let mut output = File::create(&destination)
                .context(crate::tr!("themes.could_not_write_an_extracted_file"))?;
            io::copy(&mut entry, &mut output)
                .context(crate::tr!("themes.zip_extraction_failed"))?;
        }
    }
    Ok(())
}

fn theme_folder_name(name: &str) -> Result<String> {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_end_matches(['.', ' ']);
    ensure!(
        !name.is_empty(),
        crate::tr!("themes.the_themeid_in_manifest_json_cannot_be_used_as")
    );
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            })
        });
    Ok(if reserved {
        format!("_{name}")
    } else {
        name.into()
    })
}

#[cfg(test)]
mod tests;
