//! Codex theme application, persisted effects, and the in-process CDP worker.
mod cdp;
mod editor;
mod identity;
mod image_import;
mod image_wallpaper;
mod payload;
mod playback;
mod video_apply;
mod video_transfer;
mod video_wallpaper;
mod web_wallpaper;
pub(crate) use crate::media_library::quality::WallpaperPerformance;
#[cfg(test)]
use crate::media_library::quality::WallpaperQuality;
pub(crate) use crate::media_library::theme_document::ComposerTransparency;
use crate::media_library::{
    paths::{compatibility_roots, in_compatibility_root},
    theme_catalog::{self, ThemeEntry},
    theme_package::extract_zip,
};
pub(crate) use editor::{EditorEffects, ThemeDocument};
pub(crate) use playback::{PlaybackControl, WallpaperPlayback};
pub(crate) use video_apply::{Cancelled as VideoApplyCancelled, VideoApply};
pub(crate) use video_transfer::video_confirmation_threshold;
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
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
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
    identity::verify_listener(port, expected.as_deref())
}

fn debug_ports() -> Result<Vec<u16>> {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let expected = EXECUTABLE
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| {
                anyhow::anyhow!(crate::tr!(
                    "themes.could_not_verify_the_codex_process_identity"
                ))
            })?;
        let discovered = identity::listener_ports(expected.as_deref())?;
        #[cfg(target_os = "macos")]
        {
            if discovered.is_empty() {
                return Ok(vec![DEBUG_PORT, 9335]);
            }
        }
        Ok(discovered)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        Ok(vec![DEBUG_PORT, 9335])
    }
}

/// Only the user's existing Open/Restart command consumes these arguments.
pub(crate) fn launch_arguments(background_playback: bool) -> Result<Vec<OsString>> {
    let profile = current_profile().context(crate::tr!(
        "themes.the_theme_runtime_directory_is_not_initialized"
    ))?;
    fs::create_dir_all(&profile).context(crate::tr!(
        "themes.could_not_create_the_codex_browser_data_directory_for"
    ))?;
    Ok(debug_arguments(&profile, background_playback))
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

fn debug_arguments(profile: &Path, background_playback: bool) -> Vec<OsString> {
    let mut arguments = vec![
        "--remote-debugging-address=127.0.0.1".into(),
        format!("--remote-debugging-port={DEBUG_PORT}").into(),
        format!("--user-data-dir={}", profile.display()).into(),
    ];
    // Keep the covered video surface alive only when background playback is intended.
    if cfg!(target_os = "windows") && background_playback {
        arguments.push("--disable-features=CalculateNativeWinOcclusion".into());
    }
    arguments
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

pub(crate) fn debug_port() -> Option<u16> {
    cdp::discovered_port()
}

pub(crate) fn has_debug_endpoint() -> bool {
    debug_port().is_some()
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

#[derive(Clone)]
pub(crate) struct ThemeSnapshot {
    pub themes: Vec<ThemeEntry>,
    pub selected: Option<String>,
    pub transparency: u8,
    pub wallpaper_reveal: u8,
    pub wallpaper_blur: u8,
    pub composer: ComposerTransparency,
    pub full_ui: bool,
    pub global_muted: bool,
    pub global_volume: u8,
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
            wallpaper_blur: 0,
            composer: ComposerTransparency::default(),
            full_ui: false,
            global_muted: false,
            global_volume: 100,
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
struct Effects {
    transparency: u8,
    wallpaper_reveal: u8,
    wallpaper_blur: u8,
    composer: ComposerTransparency,
    full_ui: bool,
    global_muted: bool,
    global_volume: u8,
    video_muted: bool,
    video_volume: u8,
    video_speed_tenths: u8,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            transparency: 30,
            wallpaper_reveal: 100,
            wallpaper_blur: 0,
            composer: ComposerTransparency::default(),
            full_ui: false,
            global_muted: false,
            global_volume: 100,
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
                wallpaper_blur: get("wallpaperBlur")
                    .as_u64()
                    .filter(|value| *value <= 24)
                    .map_or(defaults.wallpaper_blur, |value| value as u8),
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
                global_volume: percent(get("globalVolume")).unwrap_or(defaults.global_volume),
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
            "wallpaperBlur": self.wallpaper_blur,
            "composerTransparency": self.composer.normal,
            "composerOccludedTransparency": self.composer.occluded,
            "fullUi": self.full_ui,
            "globalMuted": self.global_muted,
            "globalVolume": self.global_volume,
            "videoMuted": self.video_muted,
            "videoVolume": self.video_volume,
            "videoSpeedTenths": self.video_speed_tenths,
        })
    }

    pub(super) fn effective_volume_ratio(self) -> f64 {
        let target = self.video_volume.min(100);
        let global = self.global_volume.min(100);
        if global == 100 {
            f64::from(target) / 100.
        } else {
            (f64::from(target) * f64::from(global)) / 10_000.
        }
    }

    pub(super) fn effective_volume_percent(self) -> u8 {
        let target = u16::from(self.video_volume.min(100));
        let global = u16::from(self.global_volume.min(100));
        ((target * global + 50) / 100) as u8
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
    Detach {
        deadline: Instant,
        done: mpsc::Sender<()>,
    },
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
        let _ = self.commands.send(WorkerCommand::Stop);
        self.thread.take().unwrap().join().map_err(|_| {
            anyhow::anyhow!(crate::tr!("themes.the_theme_worker_exited_unexpectedly"))
        })?
    }

    fn detach(self) {
        // Share one exit deadline across in-flight work, all windows and capture teardown.
        let deadline = Instant::now() + DETACH_TIMEOUT;
        let (done, stopped) = mpsc::channel();
        if self
            .commands
            .send(WorkerCommand::Detach { deadline, done })
            .is_ok()
            && let Err(mpsc::RecvTimeoutError::Timeout) =
                stopped.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            crate::log_warn!("Codex theme worker still busy after {DETACH_TIMEOUT:?} during exit");
        }
    }
}

const DETACH_TIMEOUT: Duration = Duration::from_millis(250);

impl Drop for Library {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.detach();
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
        theme_catalog::directory(configured)
    }

    pub(crate) fn snapshot(&self, directory: &str) -> Result<ThemeSnapshot> {
        let root = self.directory(directory)?;
        let scan_result = theme_catalog::scan(&root);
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
            wallpaper_blur: library.effects.wallpaper_blur,
            composer: library.effects.composer,
            selected: library.selected.clone(),
            full_ui: library.full_ui()?,
            global_muted: library.effects.global_muted,
            global_volume: library.effects.global_volume,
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
                theme_catalog::scan(&self.directory(directory)?)?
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

    #[cfg(test)]
    pub(crate) fn set_theme_effects(
        &self,
        value: u8,
        wallpaper_reveal: u8,
        composer: Option<ComposerTransparency>,
        full_ui: bool,
    ) -> Result<String> {
        self.set_theme_effects_with_blur(value, wallpaper_reveal, composer, None, full_ui)
    }

    pub(crate) fn set_theme_effects_with_blur(
        &self,
        value: u8,
        wallpaper_reveal: u8,
        composer: Option<ComposerTransparency>,
        wallpaper_blur: Option<u8>,
        full_ui: bool,
    ) -> Result<String> {
        ensure!(
            value <= 100
                && wallpaper_reveal <= 100
                && wallpaper_blur.is_none_or(|b| b <= 24)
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
            wallpaper_blur: wallpaper_blur.unwrap_or(library.effects.wallpaper_blur),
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

    pub(crate) fn set_global_volume(&self, volume: u8) -> Result<String> {
        ensure!(volume <= 100, crate::tr!("media.video_volume_range"));
        self.update_video_preferences(|effects| effects.global_volume = volume)?;
        Ok(crate::tr!("media.video_sound_saved").into())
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
            || effects.global_volume != library.effects.global_volume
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
        let worker = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("themes.could_not_stop_the_theme_worker")))?
            .worker
            .take();
        if let Some(worker) = worker {
            worker.detach();
        }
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
        let saved = crate::persistence::state_file::read(
            &self.state_path,
            crate::persistence::state_file::DEFAULT_MAX_BYTES,
        )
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
        crate::persistence::state_file::write(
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
            Ok(WorkerCommand::Detach { deadline, done }) => {
                connection.detach(script.as_deref(), deadline);
                let _ = done.send(());
                return Ok(());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                connection.detach(script.as_deref(), Instant::now() + DETACH_TIMEOUT);
                return Ok(());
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

fn browser_directory(state_path: &Path) -> PathBuf {
    // Browser storage must never appear as a deletable configuration backup.
    state_path
        .parent()
        .unwrap_or(Path::new("."))
        .join(".theme-codex-profile")
}

#[cfg(test)]
mod tests;

pub(crate) fn mode_for_selection(selected: Option<&str>) -> crate::media_library::MediaMode {
    use crate::media_library::MediaMode;
    match selected {
        Some(id) if id.starts_with("image:") => MediaMode::Images,
        Some(id) if id.starts_with("video:") => MediaMode::Videos,
        Some(id)
            if id.starts_with("wallpaper-engine:")
                || live_wallpaper_selection(id).is_some()
                || id.starts_with("wallpaper:") =>
        {
            MediaMode::WallpaperEngine
        }
        _ => MediaMode::Themes,
    }
}
