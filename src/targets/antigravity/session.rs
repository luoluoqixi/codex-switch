//! Single background CDP session coordinator for Antigravity.
//!
//! Owns all CDP target connections for Antigravity so localization (Phase 3)
//! and themes (Phase 4) share target discovery, reconnects, and event draining
//! without fighting over ports or opening duplicate WebSocket sessions.
use super::{
    app,
    localization::{
        LocalizationConfig, RestoreOutcome, TargetProbeState, build_injection_script,
        parse_restore_outcome, probe_state_expression, restore_expression,
    },
    target::{self, ClassifiedTarget, TargetKind},
    themes::{
        AgPlaybackControl, AgPlaybackState, AntigravityThemeState, DIRECT_FILE_INPUT_JS,
        DIRECT_FILE_OBJECT_GROUP, DIRECT_FILE_STAGE_JS, DirectVideoSpec, LiveWallpaperSpec,
        PreparedThemePayload, ThemeOptions, ThemeProbeState, ThemeRestoreOutcome,
        exchange_web_frame_expression, parse_theme_restore_outcome, playback_expression,
        prepare_payload_with_options, probe_theme_expression, restore_theme_expression,
    },
};
use crate::cdp::{CdpConnection, CdpEndpoint, PageTarget, list_targets};
#[cfg(any(windows, target_os = "macos"))]
use crate::media_library::live_wallpaper::{Capture, Renderer};
use crate::media_library::quality::{CaptureQuality, WallpaperPerformance};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

const SHUTDOWN_GRACE: Duration = Duration::from_millis(100);
const ACTIVE_POLL_INTERVAL: Duration = Duration::from_millis(900);
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(3);
const EVENT_DRAIN_WAIT: Duration = Duration::from_millis(20);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(8);
const FRAME_EXCHANGE_TIMEOUT: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LiveAudio {
    muted: bool,
    volume: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SessionConfig {
    pub(crate) localization_enabled: bool,
    pub(crate) localization: LocalizationConfig,
    pub(crate) theme: AntigravityThemeState,
    pub(crate) media_library_path: Option<PathBuf>,
    pub(crate) custom_app_path: String,
    pub(crate) theme_options: ThemeOptions,
    pub(crate) wallpaper_performance: WallpaperPerformance,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            localization_enabled: false,
            localization: LocalizationConfig::default(),
            theme: AntigravityThemeState::default(),
            media_library_path: None,
            custom_app_path: String::new(),
            theme_options: ThemeOptions::default(),
            wallpaper_performance: WallpaperPerformance::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum LocalizationState {
    #[default]
    Off,
    /// Localization is disabled in Codex Switch, but a live probe found
    /// already-translated Antigravity windows (e.g. from a prior session).
    DetectedExternal {
        port: u16,
        windows: usize,
    },
    WaitingForConnection,
    WaitingForWindow {
        port: u16,
    },
    Applied {
        port: u16,
        windows: usize,
    },
    PartiallyApplied {
        port: u16,
        windows: usize,
        failed: Vec<String>,
    },
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum ThemeRuntimeState {
    #[default]
    Off,
    /// No theme is active in Codex Switch, but a live probe found an already
    /// injected Antigravity theme (e.g. from a prior session).
    DetectedExternal {
        port: u16,
        windows: usize,
    },
    WaitingForConnection,
    WaitingForWindow {
        port: u16,
    },
    Applied {
        port: u16,
        windows: usize,
    },
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SessionSnapshot {
    pub(crate) state: LocalizationState,
    pub(crate) theme_state: ThemeRuntimeState,
    pub(crate) last_restore_notice: Option<String>,
    pub(crate) last_theme_notice: Option<String>,
}

enum SessionCommand {
    Configure(SessionConfig),
    ProbeNow,
    RestoreNow,
    RestoreThemeNow,
    Playback {
        control: Option<AgPlaybackControl>,
        reply: Sender<Result<Option<AgPlaybackState>>>,
    },
    Shutdown,
}

trait LiveFrameStream {
    fn matches(&self, spec: &LiveWallpaperSpec, quality: CaptureQuality) -> bool;
    fn frame_interval(&self) -> Duration;
    fn set_audio(&mut self, audio: LiveAudio);
    fn set_paused(&mut self, paused: bool);
    fn input(&self, events: Value);
    fn latest(&mut self) -> Result<Option<(u64, Arc<str>)>>;
}

#[cfg(any(windows, target_os = "macos"))]
impl LiveFrameStream for Capture {
    fn matches(&self, spec: &LiveWallpaperSpec, quality: CaptureQuality) -> bool {
        self.project == spec.project_dir
            && self.renderer == Renderer::for_kind(spec.kind)
            && self.quality == quality
    }

    fn frame_interval(&self) -> Duration {
        self.quality.frame_interval()
    }

    fn set_audio(&mut self, audio: LiveAudio) {
        Capture::set_audio(
            self,
            crate::media_library::live_wallpaper::Audio {
                muted: audio.muted,
                volume: audio.volume,
            },
        );
    }

    fn set_paused(&mut self, paused: bool) {
        Capture::set_paused(self, paused);
    }

    fn input(&self, events: Value) {
        Capture::input(self, events);
    }

    fn latest(&mut self) -> Result<Option<(u64, Arc<str>)>> {
        Capture::latest(self)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
struct UnsupportedLiveStream;

#[cfg(not(any(windows, target_os = "macos")))]
impl LiveFrameStream for UnsupportedLiveStream {
    fn matches(&self, _: &LiveWallpaperSpec, _: CaptureQuality) -> bool {
        false
    }

    fn frame_interval(&self) -> Duration {
        ACTIVE_POLL_INTERVAL
    }

    fn set_audio(&mut self, _: LiveAudio) {}

    fn set_paused(&mut self, _: bool) {}

    fn input(&self, _: Value) {}

    fn latest(&mut self) -> Result<Option<(u64, Arc<str>)>> {
        Ok(None)
    }
}

/// Abstracts live endpoint/target discovery so tests can drive the real
/// coordinator against deterministic loopback mock CDP servers without touching
/// any real Antigravity installation.
trait SessionBackend: Send + 'static {
    type LiveStream: LiveFrameStream;

    fn discover_endpoint(
        &self,
        custom_app_path: &str,
    ) -> Result<Option<(CdpEndpoint, Option<PathBuf>)>>;
    fn verify_port(&self, port: u16, app_path: Option<&PathBuf>) -> Result<()>;
    fn list_classified_targets(
        &self,
        port: u16,
        app_path: Option<&PathBuf>,
    ) -> Result<Vec<ClassifiedTarget>>;
    fn start_live_stream(
        &self,
        spec: &LiveWallpaperSpec,
        audio: LiveAudio,
        quality: CaptureQuality,
    ) -> Result<Self::LiveStream>;
}

struct LiveBackend;

impl SessionBackend for LiveBackend {
    #[cfg(any(windows, target_os = "macos"))]
    type LiveStream = Capture;
    #[cfg(not(any(windows, target_os = "macos")))]
    type LiveStream = UnsupportedLiveStream;

    fn discover_endpoint(
        &self,
        custom_app_path: &str,
    ) -> Result<Option<(CdpEndpoint, Option<PathBuf>)>> {
        let custom = if custom_app_path.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(custom_app_path.trim()))
        };
        // Uses pure native loopback TCP table + HTTP probe (no PowerShell/JXA
        // subprocesses on background ticks).
        let Some(endpoint) = app::discover_debug_endpoint(custom.as_deref())? else {
            return Ok(None);
        };
        let app_path = custom.or_else(|| {
            crate::platform::process_port::port_listeners(endpoint.port)
                .ok()
                .and_then(|listeners| {
                    listeners
                        .into_iter()
                        .find_map(|(_, exe)| exe.filter(|path| app::looks_like_antigravity(path)))
                })
        });
        Ok(Some((endpoint, app_path)))
    }

    fn verify_port(&self, port: u16, app_path: Option<&PathBuf>) -> Result<()> {
        crate::platform::process_port::verify_loopback_listener(
            port,
            app_path.map(PathBuf::as_path),
            app::looks_like_antigravity,
        )
    }

    fn list_classified_targets(
        &self,
        port: u16,
        app_path: Option<&PathBuf>,
    ) -> Result<Vec<ClassifiedTarget>> {
        let raw = list_targets(port, |p| self.verify_port(p, app_path))?;
        Ok(target::filter_targets(
            raw,
            port,
            app_path.map(PathBuf::as_path),
        ))
    }

    fn start_live_stream(
        &self,
        spec: &LiveWallpaperSpec,
        audio: LiveAudio,
        quality: CaptureQuality,
    ) -> Result<Self::LiveStream> {
        #[cfg(any(windows, target_os = "macos"))]
        {
            Capture::start(
                spec.project_dir.clone(),
                Renderer::for_kind(spec.kind),
                crate::media_library::live_wallpaper::Audio {
                    muted: audio.muted,
                    volume: audio.volume,
                },
                quality,
            )
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let _ = (spec, audio, quality);
            bail!("Web and Scene wallpapers require Windows or macOS")
        }
    }
}

#[derive(Clone)]
pub(crate) struct AntigravityPlaybackHandle {
    tx: Sender<SessionCommand>,
}

impl AntigravityPlaybackHandle {
    pub(crate) fn query_or_control(
        &self,
        control: Option<AgPlaybackControl>,
    ) -> Result<Option<AgPlaybackState>> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(SessionCommand::Playback {
                control,
                reply: reply_tx,
            })
            .context(crate::tr!("media.video_control_failed"))?;
        reply_rx
            .recv_timeout(Duration::from_secs(3))
            .context(crate::tr!("media.video_control_failed"))?
    }
}

pub(crate) struct AntigravitySession {
    tx: Sender<SessionCommand>,
    snapshot: Arc<Mutex<SessionSnapshot>>,
    updates: async_channel::Receiver<()>,
    stopping: Arc<AtomicBool>,
    stopped: Receiver<()>,
}

impl AntigravitySession {
    pub(crate) fn new(initial: SessionConfig) -> Self {
        Self::with_backend(initial, LiveBackend)
    }

    #[cfg(test)]
    pub(crate) fn inert() -> Self {
        let (tx, _rx) = mpsc::channel();
        let (_notify_tx, notify_rx) = async_channel::bounded(1);
        let (_stopped_tx, stopped) = mpsc::channel();
        Self {
            tx,
            snapshot: Arc::new(Mutex::new(SessionSnapshot::default())),
            updates: notify_rx,
            stopping: Arc::default(),
            stopped,
        }
    }

    fn with_backend<B: SessionBackend>(initial: SessionConfig, backend: B) -> Self {
        let (tx, rx) = mpsc::channel();
        let (notify_tx, notify_rx) = async_channel::bounded(1);
        let snapshot = Arc::new(Mutex::new(SessionSnapshot::default()));
        let shared = Arc::clone(&snapshot);
        let stopping = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stopping);
        let (stopped_tx, stopped) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("antigravity-cdp-session".into())
            .spawn(move || {
                run_worker(initial, rx, shared, notify_tx, backend, worker_stop);
                // Signal only after the worker has dropped its capture and connections.
                let _ = stopped_tx.send(());
            });
        Self {
            tx,
            snapshot,
            updates: notify_rx,
            stopping,
            stopped,
        }
    }

    pub(crate) fn snapshot(&self) -> SessionSnapshot {
        self.snapshot
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub(crate) fn updates(&self) -> async_channel::Receiver<()> {
        self.updates.clone()
    }

    pub(crate) fn configure(&self, config: SessionConfig) {
        let _ = self.tx.send(SessionCommand::Configure(config));
    }

    pub(crate) fn probe_now(&self) {
        let _ = self.tx.send(SessionCommand::ProbeNow);
    }

    pub(crate) fn restore_now(&self) {
        let _ = self.tx.send(SessionCommand::RestoreNow);
    }

    pub(crate) fn restore_theme_now(&self) {
        let _ = self.tx.send(SessionCommand::RestoreThemeNow);
    }

    pub(crate) fn playback_handle(&self) -> AntigravityPlaybackHandle {
        AntigravityPlaybackHandle {
            tx: self.tx.clone(),
        }
    }

    #[cfg(test)]
    pub(crate) fn playback(
        &self,
        control: Option<AgPlaybackControl>,
    ) -> Result<Option<AgPlaybackState>> {
        self.playback_handle().query_or_control(control)
    }
}

impl Drop for AntigravitySession {
    fn drop(&mut self) {
        // Prioritize shutdown over queued work and wake an idle worker immediately.
        self.stopping.store(true, Ordering::Release);
        let _ = self.tx.send(SessionCommand::Shutdown);
        // A synchronous probe or capture teardown can outlast the UI's exit budget.
        let _ = self.stopped.recv_timeout(SHUTDOWN_GRACE);
    }
}

struct AttachedTarget {
    target: PageTarget,
    kind: TargetKind,
    conn: CdpConnection,
    applied_fingerprint: Option<String>,
    applied_theme_fingerprint: Option<String>,
    web_frame: u64,
}

struct WorkerState<B: SessionBackend> {
    config: SessionConfig,
    stopping: Arc<AtomicBool>,
    backend: B,
    attached: HashMap<String, AttachedTarget>,
    attached_port: Option<u16>,
    live_stream: Option<B::LiveStream>,
    cached_theme: Option<(
        AntigravityThemeState,
        ThemeOptions,
        Result<Option<PreparedThemePayload>, String>,
    )>,
    last_restore_notice: Option<String>,
    last_theme_notice: Option<String>,
    snapshot: Arc<Mutex<SessionSnapshot>>,
    notify: async_channel::Sender<()>,
}

fn run_worker<B: SessionBackend>(
    initial: SessionConfig,
    rx: Receiver<SessionCommand>,
    snapshot: Arc<Mutex<SessionSnapshot>>,
    notify: async_channel::Sender<()>,
    backend: B,
    stopping: Arc<AtomicBool>,
) {
    let mut worker = WorkerState {
        stopping,
        config: initial,
        backend,
        attached: HashMap::new(),
        attached_port: None,
        live_stream: None,
        cached_theme: None,
        last_restore_notice: None,
        last_theme_notice: None,
        snapshot,
        notify,
    };

    // Perform an immediate initial sync/probe so reopening Codex Switch detects
    // already-translated or themed Antigravity instances right away.
    worker.sync_once(false);
    let mut last_sync = Instant::now();

    while !worker.is_stopping() {
        let active = worker.config.localization_enabled || worker.config.theme.selected.is_some();
        let sync_interval = if active {
            ACTIVE_POLL_INTERVAL
        } else {
            IDLE_POLL_INTERVAL
        };
        let timeout = if let Some(stream) = &worker.live_stream {
            stream
                .frame_interval()
                .min(sync_interval.saturating_sub(last_sync.elapsed()))
        } else {
            sync_interval
        };
        match rx.recv_timeout(timeout) {
            _ if worker.is_stopping() => break,
            Ok(SessionCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(SessionCommand::Configure(next)) => {
                let loc_turned_off =
                    worker.config.localization_enabled && !next.localization_enabled;
                let theme_turned_off =
                    worker.config.theme.selected.is_some() && next.theme.selected.is_none();
                if next.localization_enabled {
                    worker.last_restore_notice = None;
                }
                if next.theme.selected.is_some() {
                    worker.last_theme_notice = None;
                }
                if worker.config.theme != next.theme
                    || worker.config.media_library_path != next.media_library_path
                    || worker.config.theme_options != next.theme_options
                {
                    worker.cached_theme = None;
                }
                worker.config = next;
                if loc_turned_off {
                    worker.restore_localization_targets();
                }
                if theme_turned_off {
                    worker.restore_theme_targets();
                }
                worker.sync_once(false);
                last_sync = Instant::now();
            }
            Ok(SessionCommand::ProbeNow) => {
                worker.cached_theme = None;
                worker.sync_once(false);
                last_sync = Instant::now();
            }
            Ok(SessionCommand::RestoreNow) => {
                worker.config.localization_enabled = false;
                worker.restore_localization_targets();
                worker.sync_once(false);
                last_sync = Instant::now();
            }
            Ok(SessionCommand::RestoreThemeNow) => {
                worker.config.theme.selected = None;
                worker.cached_theme = None;
                worker.restore_theme_targets();
                worker.sync_once(false);
                last_sync = Instant::now();
            }
            Ok(SessionCommand::Playback { control, reply }) => {
                let result = worker.handle_playback(control);
                let _ = reply.send(result);
            }
            Err(RecvTimeoutError::Timeout) => {
                if worker.live_stream.is_some() {
                    worker.pump_live_wallpaper();
                }
                if last_sync.elapsed() >= sync_interval {
                    worker.sync_once(true);
                    last_sync = Instant::now();
                }
            }
        }
    }
    worker.live_stream = None;
}

impl<B: SessionBackend> WorkerState<B> {
    fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    fn publish(&self, state: LocalizationState, theme_state: ThemeRuntimeState) {
        let next = SessionSnapshot {
            state,
            theme_state,
            last_restore_notice: self.last_restore_notice.clone(),
            last_theme_notice: self.last_theme_notice.clone(),
        };
        let changed = match self.snapshot.lock() {
            Ok(mut guard) => {
                if *guard != next {
                    *guard = next;
                    true
                } else {
                    false
                }
            }
            Err(_) => false,
        };
        if changed {
            let _ = self.notify.try_send(());
        }
    }

    fn clear_attachments(&mut self) {
        self.attached.clear();
        self.attached_port = None;
        self.live_stream = None;
    }

    fn resolved_theme_payload(&mut self) -> Result<Option<PreparedThemePayload>, String> {
        if let Some((cached_state, cached_options, cached_result)) = &self.cached_theme
            && *cached_state == self.config.theme
            && *cached_options == self.config.theme_options
        {
            return cached_result.clone();
        }
        let result = prepare_payload_with_options(
            &self.config.theme,
            self.config.media_library_path.as_deref(),
            self.config.theme_options,
        )
        .map_err(|error| format!("{error:#}"));
        self.cached_theme = Some((
            self.config.theme.clone(),
            self.config.theme_options,
            result.clone(),
        ));
        result
    }

    fn sync_live_stream(
        &mut self,
        payload: Option<&PreparedThemePayload>,
        has_applied_theme: bool,
    ) -> Result<()> {
        let Some(spec) = payload
            .filter(|_| has_applied_theme)
            .and_then(|p| p.live_wallpaper.as_ref())
        else {
            self.live_stream = None;
            return Ok(());
        };
        let audio = LiveAudio {
            muted: self.config.theme.effects.effective_muted(),
            volume: self.config.theme.effects.effective_volume_percent(),
        };
        let quality = self.config.wallpaper_performance.capture(spec.kind);
        let reuse = self
            .live_stream
            .as_ref()
            .is_some_and(|stream| stream.matches(spec, quality));
        if reuse {
            if let Some(stream) = &mut self.live_stream {
                stream.set_audio(audio);
            }
            return Ok(());
        }
        self.live_stream = None;
        let stream = self.backend.start_live_stream(spec, audio, quality)?;
        self.live_stream = Some(stream);
        for entry in self.attached.values_mut() {
            entry.web_frame = 0;
        }
        self.pump_live_wallpaper();
        Ok(())
    }

    fn pump_live_wallpaper(&mut self) {
        let Some(stream) = &mut self.live_stream else {
            return;
        };
        let frame = match stream.latest() {
            Ok(frame) => frame,
            Err(error) => {
                self.live_stream = None;
                let current = self
                    .snapshot
                    .lock()
                    .map(|g| g.state.clone())
                    .unwrap_or_default();
                self.publish(current, ThemeRuntimeState::Failed(format!("{error:#}")));
                return;
            }
        };
        let Some((version, jpeg)) = frame else {
            return;
        };
        let mut encoded_arg: Option<String> = None;
        let mut all_paused = true;
        let mut broken_ids = Vec::new();
        let mut has_main = false;

        for (id, entry) in &mut self.attached {
            if !matches!(entry.kind, TargetKind::MainPage { .. })
                || entry.applied_theme_fingerprint.is_none()
            {
                continue;
            }
            has_main = true;
            let arg = if entry.web_frame == version {
                "null"
            } else {
                if encoded_arg.is_none() {
                    encoded_arg = serde_json::to_string(&*jpeg).ok();
                }
                encoded_arg.as_deref().unwrap_or("null")
            };
            let expr = exchange_web_frame_expression(arg);
            match entry
                .conn
                .evaluate_with_timeout(&expr, FRAME_EXCHANGE_TIMEOUT)
            {
                Ok(mut value) => {
                    if value["paused"] == false {
                        all_paused = false;
                    }
                    if value["accepted"] == true {
                        entry.web_frame = version;
                    }
                    if let Some(input) = value.get_mut("input") {
                        stream.input(input.take());
                    }
                }
                Err(_) => {
                    broken_ids.push(id.clone());
                }
            }
        }
        stream.set_paused(all_paused);
        for id in broken_ids {
            self.attached.remove(&id);
        }
        if !has_main {
            self.live_stream = None;
        }
    }

    fn sync_once(&mut self, periodic: bool) {
        if self.is_stopping() {
            return;
        }
        let loc_enabled = self.config.localization_enabled;
        let theme_selected = self.config.theme.selected.is_some();

        // Prepare theme payload up front so invalid files report a clear error
        // even before an Antigravity window attaches.
        let theme_payload_result = if theme_selected {
            Some(self.resolved_theme_payload())
        } else {
            None
        };

        if self.is_stopping() {
            return;
        }
        let discovery = self.backend.discover_endpoint(&self.config.custom_app_path);
        if self.is_stopping() {
            return;
        }
        let (endpoint, app_path) = match discovery {
            Ok(Some(found)) => found,
            Ok(None) => {
                self.clear_attachments();
                let loc_state = if loc_enabled {
                    LocalizationState::WaitingForConnection
                } else {
                    LocalizationState::Off
                };
                let theme_state = match &theme_payload_result {
                    Some(Err(err)) => ThemeRuntimeState::Failed(err.clone()),
                    Some(Ok(Some(_))) => ThemeRuntimeState::WaitingForConnection,
                    _ => ThemeRuntimeState::Off,
                };
                self.publish(loc_state, theme_state);
                return;
            }
            Err(error) => {
                self.clear_attachments();
                let msg = format!("{error:#}");
                let loc_state = if loc_enabled {
                    LocalizationState::Failed(msg.clone())
                } else {
                    LocalizationState::Off
                };
                let theme_state = match &theme_payload_result {
                    Some(Err(err)) => ThemeRuntimeState::Failed(err.clone()),
                    Some(Ok(Some(_))) => ThemeRuntimeState::Failed(msg),
                    _ => ThemeRuntimeState::Off,
                };
                if loc_enabled || theme_selected || !periodic {
                    self.publish(loc_state, theme_state);
                }
                return;
            }
        };

        let port = endpoint.port;
        if self.attached_port != Some(port) {
            self.clear_attachments();
            self.attached_port = Some(port);
        }

        let classified = match self
            .backend
            .list_classified_targets(port, app_path.as_ref())
        {
            Ok(targets) => targets,
            Err(error) => {
                self.clear_attachments();
                let msg = format!("{error:#}");
                let loc_state = if loc_enabled {
                    LocalizationState::Failed(msg.clone())
                } else {
                    LocalizationState::Off
                };
                let theme_state = match &theme_payload_result {
                    Some(Err(err)) => ThemeRuntimeState::Failed(err.clone()),
                    Some(Ok(Some(_))) => ThemeRuntimeState::Failed(msg),
                    _ => ThemeRuntimeState::Off,
                };
                self.publish(loc_state, theme_state);
                return;
            }
        };

        if self.is_stopping() {
            return;
        }
        let theme_payload = match theme_payload_result {
            Some(Ok(Some(payload))) => Some(Ok(payload)),
            Some(Err(err)) => Some(Err(err)),
            _ => None,
        };
        let theme_wants_attach = matches!(theme_payload, Some(Ok(_)));

        if !loc_enabled && !theme_wants_attach {
            self.clear_attachments();
            let (loc_state, probed_theme) =
                self.probe_external_state(port, app_path.as_ref(), &classified);
            let theme_state = match theme_payload {
                Some(Err(err)) => ThemeRuntimeState::Failed(err),
                _ => probed_theme,
            };
            self.publish(loc_state, theme_state);
            return;
        }

        if classified.is_empty() {
            self.attached.clear();
            let loc_state = if loc_enabled {
                LocalizationState::WaitingForWindow { port }
            } else {
                LocalizationState::Off
            };
            let theme_state = match theme_payload {
                Some(Ok(_)) => ThemeRuntimeState::WaitingForWindow { port },
                Some(Err(err)) => ThemeRuntimeState::Failed(err),
                None => ThemeRuntimeState::Off,
            };
            self.publish(loc_state, theme_state);
            return;
        }

        let live_ids: HashSet<String> = classified.iter().map(|c| c.target.id.clone()).collect();
        self.attached.retain(|id, _| live_ids.contains(id));

        let mut loc_applied = 0usize;
        let mut loc_external = 0usize;
        let mut loc_failures = Vec::new();

        let mut theme_applied = 0usize;
        let mut theme_external = 0usize;
        let mut theme_failures = Vec::new();

        for item in classified {
            if self.is_stopping() {
                return;
            }
            let is_main = matches!(item.kind, TargetKind::MainPage { .. });
            let needs_attach = loc_enabled || (theme_wants_attach && is_main);
            if !needs_attach {
                continue;
            }

            let id = match self.ensure_attached(port, app_path.as_ref(), item) {
                Ok(id) => id,
                Err(error) => {
                    let msg = format!("{error:#}");
                    if loc_enabled {
                        loc_failures.push(msg.clone());
                    }
                    if theme_wants_attach && is_main {
                        theme_failures.push(msg);
                    }
                    continue;
                }
            };

            if self.is_stopping() {
                return;
            }
            if loc_enabled {
                match self.sync_localization_on_attached(&id) {
                    Ok(true) => loc_applied += 1,
                    Ok(false) => {}
                    Err(error) => loc_failures.push(format!("{error:#}")),
                }
            } else if let Some(entry) = self.attached.get_mut(&id) {
                let expected_fp = self.config.localization.fingerprint_for(&entry.kind);
                if let Ok(value) = entry.conn.evaluate(&probe_state_expression(&expected_fp))
                    && TargetProbeState::from_cdp_value(&value).installed
                {
                    loc_external += 1;
                }
            }

            if is_main && !self.is_stopping() {
                if let Some(Ok(payload)) = &theme_payload {
                    match self.sync_theme_on_attached(&id, payload) {
                        Ok(true) => theme_applied += 1,
                        Ok(false) => {}
                        Err(error) => theme_failures.push(format!("{error:#}")),
                    }
                } else if let Some(entry) = self.attached.get_mut(&id)
                    && let Ok(value) = entry.conn.evaluate(&probe_theme_expression(None, None))
                    && ThemeProbeState::from_cdp_value(&value).installed
                {
                    theme_external += 1;
                }
            }
        }

        if self.is_stopping() {
            return;
        }
        let live_stream_error = self
            .sync_live_stream(
                theme_payload.as_ref().and_then(|res| res.as_ref().ok()),
                theme_applied > 0,
            )
            .err()
            .map(|error| format!("{error:#}"));

        let loc_state = if !loc_enabled {
            if loc_external > 0 {
                LocalizationState::DetectedExternal {
                    port,
                    windows: loc_external,
                }
            } else {
                LocalizationState::Off
            }
        } else if !loc_failures.is_empty() && loc_applied > 0 {
            LocalizationState::PartiallyApplied {
                port,
                windows: loc_applied,
                failed: loc_failures,
            }
        } else if !loc_failures.is_empty() {
            LocalizationState::Failed(loc_failures.join("; "))
        } else if loc_applied > 0 {
            LocalizationState::Applied {
                port,
                windows: loc_applied,
            }
        } else {
            LocalizationState::WaitingForWindow { port }
        };

        let theme_state = match theme_payload {
            Some(Err(err)) => ThemeRuntimeState::Failed(err),
            Some(Ok(_)) => {
                if let Some(err) = live_stream_error {
                    ThemeRuntimeState::Failed(err)
                } else if !theme_failures.is_empty() && theme_applied == 0 {
                    ThemeRuntimeState::Failed(theme_failures.join("; "))
                } else if theme_applied > 0 {
                    ThemeRuntimeState::Applied {
                        port,
                        windows: theme_applied,
                    }
                } else {
                    ThemeRuntimeState::WaitingForWindow { port }
                }
            }
            None => {
                if theme_external > 0 {
                    ThemeRuntimeState::DetectedExternal {
                        port,
                        windows: theme_external,
                    }
                } else {
                    ThemeRuntimeState::Off
                }
            }
        };

        self.publish(loc_state, theme_state);
    }

    /// Read-only live probe when neither localization nor themes are active, so
    /// restarting Codex Switch detects externally applied overlays cleanly.
    fn probe_external_state(
        &self,
        port: u16,
        app_path: Option<&PathBuf>,
        classified: &[ClassifiedTarget],
    ) -> (LocalizationState, ThemeRuntimeState) {
        let mut translated = 0usize;
        let mut themed = 0usize;
        for item in classified {
            if self.is_stopping() {
                break;
            }
            let expected_fp = self.config.localization.fingerprint_for(&item.kind);
            let Ok(mut conn) = CdpConnection::connect(&item.target.ws_url, port, "page", |p| {
                self.backend.verify_port(p, app_path)
            }) else {
                continue;
            };
            if let Ok(value) = conn.evaluate(&probe_state_expression(&expected_fp))
                && TargetProbeState::from_cdp_value(&value).installed
            {
                translated += 1;
            }
            if !self.is_stopping()
                && matches!(item.kind, TargetKind::MainPage { .. })
                && let Ok(value) = conn.evaluate(&probe_theme_expression(None, None))
                && ThemeProbeState::from_cdp_value(&value).installed
            {
                themed += 1;
            }
        }
        let loc_state = if translated > 0 {
            LocalizationState::DetectedExternal {
                port,
                windows: translated,
            }
        } else {
            LocalizationState::Off
        };
        let theme_state = if themed > 0 {
            ThemeRuntimeState::DetectedExternal {
                port,
                windows: themed,
            }
        } else {
            ThemeRuntimeState::Off
        };
        (loc_state, theme_state)
    }

    fn ensure_attached(
        &mut self,
        port: u16,
        app_path: Option<&PathBuf>,
        item: ClassifiedTarget,
    ) -> Result<String> {
        let id = item.target.id.clone();

        if let Some(existing) = self.attached.get_mut(&id) {
            if existing.target.url != item.target.url || existing.kind != item.kind {
                self.attached.remove(&id);
            } else {
                match existing.conn.drain_events(EVENT_DRAIN_WAIT) {
                    Ok(events) => {
                        let reloaded = events.iter().any(|event| {
                            matches!(
                                event.method.as_str(),
                                "Runtime.executionContextsCleared"
                                    | "Runtime.executionContextCreated"
                                    | "Page.frameNavigated"
                            )
                        });
                        if reloaded {
                            existing.applied_fingerprint = None;
                            existing.applied_theme_fingerprint = None;
                            existing.web_frame = 0;
                        }
                    }
                    Err(_) => {
                        self.attached.remove(&id);
                    }
                }
            }
        }

        if !self.attached.contains_key(&id) {
            let mut conn = CdpConnection::connect(&item.target.ws_url, port, "page", |p| {
                self.backend.verify_port(p, app_path)
            })
            .with_context(|| format!("Could not attach to Antigravity target {id}"))?;
            let _ = conn.call_with_timeout("Runtime.enable", json!({}), COMMAND_TIMEOUT);
            let _ = conn.call_with_timeout("Page.enable", json!({}), COMMAND_TIMEOUT);
            self.attached.insert(
                id.clone(),
                AttachedTarget {
                    target: item.target,
                    kind: item.kind,
                    conn,
                    applied_fingerprint: None,
                    applied_theme_fingerprint: None,
                    web_frame: 0,
                },
            );
        }

        Ok(id)
    }

    fn sync_localization_on_attached(&mut self, id: &str) -> Result<bool> {
        let Some(entry) = self.attached.get_mut(id) else {
            return Ok(false);
        };
        let expected_fp = self.config.localization.fingerprint_for(&entry.kind);

        let probe_val = match entry.conn.evaluate(&probe_state_expression(&expected_fp)) {
            Ok(val) => val,
            Err(error) => {
                self.attached.remove(id);
                return Err(error);
            }
        };
        let probe = TargetProbeState::from_cdp_value(&probe_val);
        if probe.matches_fingerprint {
            entry.applied_fingerprint = Some(expected_fp);
            return Ok(true);
        }
        if probe.installed && !probe.has_cleanup {
            bail!(
                "Antigravity target is running a legacy localization script without cleanup; reload the window."
            );
        }

        let script = build_injection_script(&entry.kind, &self.config.localization);
        let eval_result = entry.conn.call_with_timeout(
            "Runtime.evaluate",
            json!({
                "expression": script,
                "awaitPromise": false,
            }),
            COMMAND_TIMEOUT,
        );
        match eval_result {
            Ok(result) => {
                if let Some(exception) = result.get("exceptionDetails") {
                    let msg = exception["exception"]["description"]
                        .as_str()
                        .or_else(|| exception["text"].as_str())
                        .unwrap_or("Overlay injection threw a JavaScript exception");
                    self.attached.remove(id);
                    bail!("{msg}");
                }
            }
            Err(error) => {
                self.attached.remove(id);
                return Err(error);
            }
        }

        let verified_val = match entry.conn.evaluate(&probe_state_expression(&expected_fp)) {
            Ok(val) => val,
            Err(error) => {
                self.attached.remove(id);
                return Err(error);
            }
        };
        let verified = TargetProbeState::from_cdp_value(&verified_val);
        if verified.matches_fingerprint {
            entry.applied_fingerprint = Some(expected_fp);
            Ok(true)
        } else if matches!(entry.kind, TargetKind::SwarmFrame { .. }) {
            Ok(false)
        } else {
            bail!("Localization script ran, but the page did not confirm installation");
        }
    }

    fn sync_theme_on_attached(&mut self, id: &str, payload: &PreparedThemePayload) -> Result<bool> {
        let Some(entry) = self.attached.get_mut(id) else {
            return Ok(false);
        };
        let video_id = payload
            .direct_video
            .as_ref()
            .map(|spec| spec.identity.as_str());

        let probe_val = match entry.conn.evaluate(&probe_theme_expression(
            Some(&payload.fingerprint),
            video_id,
        )) {
            Ok(val) => val,
            Err(error) => {
                self.attached.remove(id);
                return Err(error);
            }
        };
        let probe = ThemeProbeState::from_cdp_value(&probe_val);
        if probe.matches_fingerprint {
            entry.applied_theme_fingerprint = Some(payload.fingerprint.clone());
            return Ok(true);
        }

        if let Some(spec) = payload.direct_video.as_ref()
            && !probe.has_video_blob
            && let Err(error) = stage_direct_video(&mut entry.conn, spec)
        {
            self.attached.remove(id);
            return Err(error);
        }

        let eval_result = entry.conn.call_with_timeout(
            "Runtime.evaluate",
            json!({
                "expression": payload.install_script,
                "awaitPromise": false,
                "returnByValue": true,
            }),
            COMMAND_TIMEOUT,
        );
        match eval_result {
            Ok(result) => {
                if let Some(exception) = result.get("exceptionDetails") {
                    let msg = exception["exception"]["description"]
                        .as_str()
                        .or_else(|| exception["text"].as_str())
                        .unwrap_or("Theme injection threw a JavaScript exception");
                    self.attached.remove(id);
                    bail!("{msg}");
                }
            }
            Err(error) => {
                self.attached.remove(id);
                return Err(error);
            }
        }

        let verified_val = match entry.conn.evaluate(&probe_theme_expression(
            Some(&payload.fingerprint),
            video_id,
        )) {
            Ok(val) => val,
            Err(error) => {
                self.attached.remove(id);
                return Err(error);
            }
        };
        let verified = ThemeProbeState::from_cdp_value(&verified_val);
        if verified.matches_fingerprint {
            entry.applied_theme_fingerprint = Some(payload.fingerprint.clone());
            entry.web_frame = 0;
            Ok(true)
        } else {
            bail!("Theme script ran, but Antigravity did not confirm theme installation");
        }
    }

    fn restore_localization_targets(&mut self) {
        for entry in self.attached.values_mut() {
            entry.applied_fingerprint = None;
        }
        let Ok(Some((endpoint, app_path))) =
            self.backend.discover_endpoint(&self.config.custom_app_path)
        else {
            self.last_restore_notice = None;
            return;
        };
        let port = endpoint.port;
        let Ok(targets) = self
            .backend
            .list_classified_targets(port, app_path.as_ref())
        else {
            return;
        };

        let restore_js = restore_expression();
        let mut restored_count = 0usize;

        for item in &targets {
            let result = if let Some(entry) = self.attached.get_mut(&item.target.id) {
                entry.conn.evaluate(&restore_js)
            } else {
                match CdpConnection::connect(&item.target.ws_url, port, "page", |p| {
                    self.backend.verify_port(p, app_path.as_ref())
                }) {
                    Ok(mut conn) => conn.evaluate(&restore_js),
                    Err(err) => Err(err),
                }
            };
            if let Ok(val) = result
                && matches!(parse_restore_outcome(&val), RestoreOutcome::Restored)
            {
                restored_count += 1;
            }
        }

        self.last_restore_notice = if restored_count > 0 {
            Some(crate::tr!("antigravity.restored_windows"; count = restored_count))
        } else {
            None
        };
    }

    fn restore_theme_targets(&mut self) {
        self.live_stream = None;
        for entry in self.attached.values_mut() {
            entry.applied_theme_fingerprint = None;
            entry.web_frame = 0;
        }
        let Ok(Some((endpoint, app_path))) =
            self.backend.discover_endpoint(&self.config.custom_app_path)
        else {
            self.last_theme_notice = None;
            return;
        };
        let port = endpoint.port;
        let Ok(targets) = self
            .backend
            .list_classified_targets(port, app_path.as_ref())
        else {
            return;
        };

        let restore_js = restore_theme_expression();
        let mut restored_count = 0usize;

        for item in &targets {
            if !matches!(item.kind, TargetKind::MainPage { .. }) {
                continue;
            }
            let result = if let Some(entry) = self.attached.get_mut(&item.target.id) {
                entry.conn.evaluate(restore_js)
            } else {
                match CdpConnection::connect(&item.target.ws_url, port, "page", |p| {
                    self.backend.verify_port(p, app_path.as_ref())
                }) {
                    Ok(mut conn) => conn.evaluate(restore_js),
                    Err(err) => Err(err),
                }
            };
            if let Ok(val) = result
                && matches!(
                    parse_theme_restore_outcome(&val),
                    ThemeRestoreOutcome::Restored
                )
            {
                restored_count += 1;
            }
        }

        self.last_theme_notice = if restored_count > 0 {
            Some(crate::tr!("antigravity.theme_restored_windows"; count = restored_count))
        } else {
            None
        };
    }

    fn handle_playback(
        &mut self,
        control: Option<AgPlaybackControl>,
    ) -> Result<Option<AgPlaybackState>> {
        if !self
            .config
            .theme
            .selected
            .as_ref()
            .is_some_and(|s| s.has_playback_controls())
        {
            return Ok(None);
        }
        let expr = playback_expression(control)?;
        let main_ids: Vec<String> = self
            .attached
            .iter()
            .filter(|(_, entry)| matches!(entry.kind, TargetKind::MainPage { .. }))
            .map(|(id, _)| id.clone())
            .collect();
        let mut first_state = None;
        for id in main_ids {
            let Some(entry) = self.attached.get_mut(&id) else {
                continue;
            };
            match entry.conn.evaluate(&expr) {
                Ok(value) => {
                    if let Some(parsed) = AgPlaybackState::from_cdp_value(&value) {
                        if first_state.is_none() {
                            first_state = Some(parsed);
                        }
                        if control.is_none() {
                            break;
                        }
                    }
                }
                Err(_) => {
                    self.attached.remove(&id);
                }
            }
        }
        if let Some(AgPlaybackControl::Pause(paused)) = control
            && let Some(stream) = &mut self.live_stream
        {
            stream.set_paused(paused);
        }
        Ok(first_state)
    }
}

/// Stages a local video file directly into the page as a page-owned Blob URL
/// via CDP `DOM.setFileInputFiles`, avoiding any local HTTP server or CSP bypass.
fn stage_direct_video(conn: &mut CdpConnection, spec: &DirectVideoSpec) -> Result<()> {
    let result = (|| {
        let remote = conn.call_with_timeout(
            "Runtime.evaluate",
            json!({
                "expression": DIRECT_FILE_INPUT_JS,
                "objectGroup": DIRECT_FILE_OBJECT_GROUP,
            }),
            COMMAND_TIMEOUT,
        )?;
        let object_id = remote["result"]["objectId"]
            .as_str()
            .context("Antigravity did not return a file input object for video transfer")?;
        conn.call_with_timeout(
            "DOM.setFileInputFiles",
            json!({
                "objectId": object_id,
                "files": [spec.path],
            }),
            COMMAND_TIMEOUT,
        )?;
        let staged = conn.call_with_timeout(
            "Runtime.callFunctionOn",
            json!({
                "objectId": object_id,
                "functionDeclaration": DIRECT_FILE_STAGE_JS,
                "arguments": [
                    { "value": spec.size },
                    { "value": spec.identity },
                ],
                "returnByValue": true,
            }),
            COMMAND_TIMEOUT,
        )?;
        ensure!(
            staged["result"]["value"] == true,
            "Antigravity could not stage the selected video file"
        );
        Ok(())
    })();
    let _ = conn.call_with_timeout(
        "Runtime.releaseObjectGroup",
        json!({ "objectGroup": DIRECT_FILE_OBJECT_GROUP }),
        COMMAND_TIMEOUT,
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::targets::antigravity::{
        localization::CustomTranslation,
        themes::{AntigravityThemeEffects, AntigravityThemeSource},
    };
    use serde_json::Value;
    use std::{fs, net::TcpListener, thread::JoinHandle, time::Instant};
    use tungstenite::Message;

    #[derive(Clone)]
    struct MockPageState {
        installed: Arc<Mutex<bool>>,
        fingerprint: Arc<Mutex<String>>,
        inject_count: Arc<Mutex<usize>>,
        restore_count: Arc<Mutex<usize>>,
        theme_installed: Arc<Mutex<bool>>,
        theme_fingerprint: Arc<Mutex<String>>,
        theme_video_id: Arc<Mutex<String>>,
        theme_inject_count: Arc<Mutex<usize>>,
        theme_restore_count: Arc<Mutex<usize>>,
        video_stage_count: Arc<Mutex<usize>>,
        staged_video_path: Arc<Mutex<String>>,
        playback_paused: Arc<Mutex<bool>>,
        playback_position: Arc<Mutex<f64>>,
        live_frames_received: Arc<Mutex<Vec<String>>>,
        live_pending_input: Arc<Mutex<Vec<Value>>>,
        emit_context_cleared: Arc<AtomicBool>,
    }

    impl MockPageState {
        fn new(initially_installed: bool, fp: &str) -> Self {
            Self {
                installed: Arc::new(Mutex::new(initially_installed)),
                fingerprint: Arc::new(Mutex::new(fp.to_owned())),
                inject_count: Arc::new(Mutex::new(0)),
                restore_count: Arc::new(Mutex::new(0)),
                theme_installed: Arc::new(Mutex::new(false)),
                theme_fingerprint: Arc::new(Mutex::new(String::new())),
                theme_video_id: Arc::new(Mutex::new(String::new())),
                theme_inject_count: Arc::new(Mutex::new(0)),
                theme_restore_count: Arc::new(Mutex::new(0)),
                video_stage_count: Arc::new(Mutex::new(0)),
                staged_video_path: Arc::new(Mutex::new(String::new())),
                playback_paused: Arc::new(Mutex::new(false)),
                playback_position: Arc::new(Mutex::new(12.5)),
                live_frames_received: Arc::new(Mutex::new(Vec::new())),
                live_pending_input: Arc::new(Mutex::new(Vec::new())),
                emit_context_cleared: Arc::new(AtomicBool::new(false)),
            }
        }
    }

    type MockFrameSlot = Arc<Mutex<Option<(u64, Arc<str>)>>>;

    #[derive(Clone, Default)]
    struct MockLiveTelemetry {
        starts: Arc<Mutex<usize>>,
        drops: Arc<Mutex<usize>>,
        last_audio: Arc<Mutex<Option<LiveAudio>>>,
        last_paused: Arc<Mutex<Option<bool>>>,
        received_inputs: Arc<Mutex<Vec<Value>>>,
        next_frame: MockFrameSlot,
    }

    struct MockLiveStream {
        spec: LiveWallpaperSpec,
        quality: CaptureQuality,
        telemetry: MockLiveTelemetry,
    }

    impl Drop for MockLiveStream {
        fn drop(&mut self) {
            *self.telemetry.drops.lock().unwrap() += 1;
        }
    }

    impl LiveFrameStream for MockLiveStream {
        fn matches(&self, spec: &LiveWallpaperSpec, quality: CaptureQuality) -> bool {
            self.spec.project_dir == spec.project_dir
                && self.spec.kind == spec.kind
                && self.quality == quality
        }

        fn frame_interval(&self) -> Duration {
            Duration::from_millis(20)
        }

        fn set_audio(&mut self, audio: LiveAudio) {
            *self.telemetry.last_audio.lock().unwrap() = Some(audio);
        }

        fn set_paused(&mut self, paused: bool) {
            *self.telemetry.last_paused.lock().unwrap() = Some(paused);
        }

        fn input(&self, events: Value) {
            if let Value::Array(items) = events {
                self.telemetry.received_inputs.lock().unwrap().extend(items);
            }
        }

        fn latest(&mut self) -> Result<Option<(u64, Arc<str>)>> {
            Ok(self.telemetry.next_frame.lock().unwrap().clone())
        }
    }

    struct MockBackend {
        port: u16,
        target_id: String,
        target_url: String,
        live: MockLiveTelemetry,
    }

    impl SessionBackend for MockBackend {
        type LiveStream = MockLiveStream;

        fn discover_endpoint(
            &self,
            _custom_app_path: &str,
        ) -> Result<Option<(CdpEndpoint, Option<PathBuf>)>> {
            Ok(Some((
                CdpEndpoint {
                    port: self.port,
                    browser_ws_url: format!("ws://127.0.0.1:{}/devtools/browser/mock", self.port),
                    browser: "Antigravity/2.38.0".into(),
                },
                None,
            )))
        }

        fn verify_port(&self, _port: u16, _app_path: Option<&PathBuf>) -> Result<()> {
            Ok(())
        }

        fn list_classified_targets(
            &self,
            port: u16,
            _app_path: Option<&PathBuf>,
        ) -> Result<Vec<ClassifiedTarget>> {
            Ok(vec![ClassifiedTarget {
                target: PageTarget {
                    id: self.target_id.clone(),
                    target_type: "page".into(),
                    title: "Antigravity".into(),
                    url: self.target_url.clone(),
                    ws_url: format!("ws://127.0.0.1:{port}/devtools/page/{}", self.target_id),
                },
                kind: TargetKind::MainPage {
                    origin: "https://127.0.0.1:10150".into(),
                },
            }])
        }

        fn start_live_stream(
            &self,
            spec: &LiveWallpaperSpec,
            audio: LiveAudio,
            quality: CaptureQuality,
        ) -> Result<Self::LiveStream> {
            *self.live.starts.lock().unwrap() += 1;
            *self.live.last_audio.lock().unwrap() = Some(audio);
            Ok(MockLiveStream {
                spec: spec.clone(),
                quality,
                telemetry: self.live.clone(),
            })
        }
    }

    fn spawn_mock_ws_server(state: MockPageState) -> (u16, Arc<AtomicBool>, JoinHandle<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let st = state.clone();
                        let sstop = Arc::clone(&stop_flag);
                        thread::spawn(move || {
                            stream.set_nonblocking(false).unwrap();
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
                            let Ok(mut ws) = tungstenite::accept(stream) else {
                                return;
                            };
                            while !sstop.load(Ordering::Relaxed) {
                                if st.emit_context_cleared.swap(false, Ordering::SeqCst) {
                                    *st.installed.lock().unwrap() = false;
                                    st.fingerprint.lock().unwrap().clear();
                                    *st.theme_installed.lock().unwrap() = false;
                                    st.theme_fingerprint.lock().unwrap().clear();
                                    st.theme_video_id.lock().unwrap().clear();
                                    let _ = ws.send(Message::Text(
                                        json!({
                                            "method": "Runtime.executionContextsCleared",
                                            "params": {}
                                        })
                                        .to_string()
                                        .into(),
                                    ));
                                }
                                match ws.read() {
                                    Ok(Message::Text(text)) => {
                                        let req: Value = serde_json::from_str(&text).unwrap();
                                        let id = req["id"].as_u64().unwrap();
                                        let method = req["method"].as_str().unwrap_or_default();
                                        let reply = match method {
                                            "Runtime.evaluate" => {
                                                let expr = req["params"]["expression"]
                                                    .as_str()
                                                    .unwrap_or_default();
                                                if expr == DIRECT_FILE_INPUT_JS {
                                                    json!({
                                                        "id": id,
                                                        "result": { "result": { "objectId": "ag-input-1" } }
                                                    })
                                                } else {
                                                    let val = handle_mock_eval(expr, &st);
                                                    json!({ "id": id, "result": { "result": { "value": val } } })
                                                }
                                            }
                                            "DOM.setFileInputFiles" => {
                                                if let Some(first) =
                                                    req["params"]["files"][0].as_str()
                                                {
                                                    *st.staged_video_path.lock().unwrap() =
                                                        first.to_owned();
                                                }
                                                json!({ "id": id, "result": {} })
                                            }
                                            "Runtime.callFunctionOn" => {
                                                if let Some(vid) =
                                                    req["params"]["arguments"][1]["value"].as_str()
                                                {
                                                    *st.theme_video_id.lock().unwrap() =
                                                        vid.to_owned();
                                                }
                                                *st.video_stage_count.lock().unwrap() += 1;
                                                json!({
                                                    "id": id,
                                                    "result": { "result": { "value": true } }
                                                })
                                            }
                                            _ => json!({ "id": id, "result": {} }),
                                        };
                                        if ws.send(Message::Text(reply.to_string().into())).is_err()
                                        {
                                            break;
                                        }
                                    }
                                    Ok(Message::Close(_)) => break,
                                    Ok(_) => {}
                                    Err(tungstenite::Error::Io(e))
                                        if matches!(
                                            e.kind(),
                                            std::io::ErrorKind::TimedOut
                                                | std::io::ErrorKind::WouldBlock
                                        ) => {}
                                    Err(_) => break,
                                }
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(15));
                    }
                    Err(_) => break,
                }
            }
        });
        (port, stop, handle)
    }

    fn handle_mock_eval(expr: &str, state: &MockPageState) -> Value {
        if expr.contains("__CODEX_SWITCH_AG_PLAYBACK__") && expr.contains("api.read") {
            let vid = state.theme_video_id.lock().unwrap().clone();
            if vid.is_empty() {
                return Value::Null;
            }
            if expr.contains(r#"{"paused":true}"#) {
                *state.playback_paused.lock().unwrap() = true;
            } else if expr.contains(r#"{"paused":false}"#) {
                *state.playback_paused.lock().unwrap() = false;
            } else if let Some(start) = expr.find(r#"{"position":"#) {
                let tail = &expr[start + r#"{"position":"#.len()..];
                if let Some(end) = tail.find('}')
                    && let Ok(pos) = tail[..end].parse::<f64>()
                {
                    *state.playback_position.lock().unwrap() = pos;
                }
            }
            return json!({
                "position": *state.playback_position.lock().unwrap(),
                "duration": 60.0,
                "seekable": true,
                "paused": *state.playback_paused.lock().unwrap(),
                "identity": vid,
            });
        }
        if expr.contains("__CODEX_SWITCH_AG_WEB_FRAMES__?.exchange?.(") {
            let paused = *state.playback_paused.lock().unwrap();
            let mut accepted = false;
            if let Some(rest) = expr
                .split("__CODEX_SWITCH_AG_WEB_FRAMES__?.exchange?.(")
                .nth(1)
                && let Some(arg) = rest.strip_suffix(") ?? null")
                && arg != "null"
                && let Ok(jpeg) = serde_json::from_str::<String>(arg)
            {
                state.live_frames_received.lock().unwrap().push(jpeg);
                accepted = true;
            }
            let input: Vec<Value> = state.live_pending_input.lock().unwrap().drain(..).collect();
            return json!({
                "accepted": accepted,
                "paused": paused,
                "input": input,
            });
        }
        if expr.contains("__CODEX_SWITCH_AG_THEME_FP__") && expr.contains("hasVideoBlob") {
            let installed = *state.theme_installed.lock().unwrap();
            let fp = state.theme_fingerprint.lock().unwrap().clone();
            let vid = state.theme_video_id.lock().unwrap().clone();
            let matches = installed && !fp.is_empty() && expr.contains(&format!("\"{fp}\""));
            let has_video_blob = !vid.is_empty() && expr.contains(&format!("\"{vid}\""));
            return json!({
                "installed": installed,
                "matches": matches,
                "hasVideoBlob": has_video_blob,
                "hasCleanup": installed,
            });
        }
        if expr.contains("__CODEX_SWITCH_AG_THEME_CLEANUP__")
            && expr.contains("return wasInstalled ? 'restored' : 'clean'")
        {
            let was = *state.theme_installed.lock().unwrap();
            *state.theme_installed.lock().unwrap() = false;
            state.theme_fingerprint.lock().unwrap().clear();
            state.theme_video_id.lock().unwrap().clear();
            if was {
                *state.theme_restore_count.lock().unwrap() += 1;
                return json!("restored");
            }
            return json!("clean");
        }
        if expr.contains("codex-switch-ag-theme-style")
            && expr.contains("window.__CODEX_SWITCH_AG_THEME_FP__ = fp")
        {
            if let Some(rest) = expr.split("const fp = \"").nth(1)
                && let Some(fp) = rest.split('"').next()
            {
                *state.theme_installed.lock().unwrap() = true;
                *state.theme_fingerprint.lock().unwrap() = fp.to_owned();
                *state.theme_inject_count.lock().unwrap() += 1;
            }
            return json!(true);
        }
        if expr.contains("hasCleanup:") {
            let installed = *state.installed.lock().unwrap();
            let fp = state.fingerprint.lock().unwrap().clone();
            let matches = installed && !fp.is_empty() && expr.contains(&format!("\"{fp}\""));
            return json!({
                "installed": installed,
                "matches": matches,
                "hasCleanup": installed,
            });
        }
        if expr.contains("__antigravityZhExitAndRestore()") {
            let was = *state.installed.lock().unwrap();
            *state.installed.lock().unwrap() = false;
            state.fingerprint.lock().unwrap().clear();
            if was {
                *state.restore_count.lock().unwrap() += 1;
                return json!("restored");
            }
            return json!("clean");
        }
        if expr.contains("__antigravityZhPatchRequestedFingerprint") {
            if let Some(rest) = expr
                .split("__antigravityZhPatchRequestedFingerprint = \"")
                .nth(1)
                && let Some(fp) = rest.split('"').next()
            {
                *state.installed.lock().unwrap() = true;
                *state.fingerprint.lock().unwrap() = fp.to_owned();
                *state.inject_count.lock().unwrap() += 1;
            }
            return Value::Null;
        }
        Value::Null
    }

    fn wait_for<F: Fn(&SessionSnapshot) -> bool>(
        session: &AntigravitySession,
        predicate: F,
    ) -> SessionSnapshot {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            let snap = session.snapshot();
            if predicate(&snap) {
                return snap;
            }
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for session state; last snapshot: {snap:?}"
            );
            thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn shutdown_does_not_wait_for_a_stalled_probe_or_run_queued_work() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let session = AntigravitySession::with_backend(
            SessionConfig::default(),
            MockBackend {
                port,
                target_id: "win-1".into(),
                target_url: "https://127.0.0.1:10150/c/conv".into(),
                live: MockLiveTelemetry::default(),
            },
        );
        let updates = session.updates();
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        let request: Value =
            serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(request["method"], "Runtime.evaluate");
        session.probe_now();

        // Withhold the first reply until Drop returns. The regular CDP timeout is 15 s.
        let start = Instant::now();
        drop(session);
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(500),
            "shutdown took {elapsed:?}"
        );
        socket
            .send(Message::Text(
                json!({
                    "id": request["id"], "result": {"result": {"value": null}}
                })
                .to_string()
                .into(),
            ))
            .unwrap();
        // The worker should release the connection without another probe or reconnect.
        assert!(socket.read().is_err());
        let deadline = Instant::now() + Duration::from_secs(2);
        while !updates.is_closed() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(updates.is_closed());
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn full_cdp_lifecycle_injects_hot_updates_reinjects_on_reload_and_restores_cleanly() {
        let state = MockPageState::new(false, "");
        let (port, stop, handle) = spawn_mock_ws_server(state.clone());
        let session = AntigravitySession::with_backend(
            SessionConfig {
                localization_enabled: true,
                ..SessionConfig::default()
            },
            MockBackend {
                port,
                target_id: "win-1".into(),
                target_url: "https://127.0.0.1:10150/c/conv".into(),
                live: MockLiveTelemetry::default(),
            },
        );

        wait_for(&session, |s| {
            matches!(s.state, LocalizationState::Applied { windows: 1, .. })
        });
        assert_eq!(*state.inject_count.lock().unwrap(), 1);

        session.configure(SessionConfig {
            localization_enabled: true,
            localization: LocalizationConfig {
                keep_english_labels: true,
                custom_rules: vec![CustomTranslation {
                    source: "Settings".into(),
                    target: "设置".into(),
                }],
            },
            ..SessionConfig::default()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while *state.inject_count.lock().unwrap() < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(*state.inject_count.lock().unwrap(), 2);

        state.emit_context_cleared.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(5);
        while *state.inject_count.lock().unwrap() < 3 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(*state.inject_count.lock().unwrap(), 3);

        session.configure(SessionConfig {
            localization_enabled: false,
            ..SessionConfig::default()
        });
        let after_off = wait_for(&session, |s| matches!(s.state, LocalizationState::Off));
        assert!(after_off.last_restore_notice.is_some());
        assert_eq!(*state.restore_count.lock().unwrap(), 1);
        assert!(!*state.installed.lock().unwrap());

        drop(session);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn startup_probe_detects_already_translated_instance_when_switch_is_off_and_can_restore() {
        let state = MockPageState::new(true, "external-fp-1234");
        let (port, stop, handle) = spawn_mock_ws_server(state.clone());
        let session = AntigravitySession::with_backend(
            SessionConfig {
                localization_enabled: false,
                ..SessionConfig::default()
            },
            MockBackend {
                port,
                target_id: "win-prev".into(),
                target_url: "https://127.0.0.1:10150/c/conv".into(),
                live: MockLiveTelemetry::default(),
            },
        );

        wait_for(&session, |s| {
            matches!(
                s.state,
                LocalizationState::DetectedExternal { windows: 1, .. }
            )
        });
        assert_eq!(*state.inject_count.lock().unwrap(), 0);

        session.restore_now();
        wait_for(&session, |s| matches!(s.state, LocalizationState::Off));
        assert_eq!(*state.restore_count.lock().unwrap(), 1);
        assert!(!*state.installed.lock().unwrap());

        drop(session);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn theme_and_localization_coexist_on_single_session_including_direct_video_staging() {
        let temp = tempfile::tempdir().unwrap();
        let video = temp.path().join("loop.mp4");
        fs::write(&video, b"fake-mp4-bytes").unwrap();

        let state = MockPageState::new(false, "");
        let (port, stop, handle) = spawn_mock_ws_server(state.clone());
        let initial_theme = AntigravityThemeState {
            selected: Some(AntigravityThemeSource::Video {
                path: video.clone(),
                name: "Loop".into(),
            }),
            effects: AntigravityThemeEffects::default(),
        };

        let session = AntigravitySession::with_backend(
            SessionConfig {
                localization_enabled: true,
                theme: initial_theme.clone(),
                ..SessionConfig::default()
            },
            MockBackend {
                port,
                target_id: "win-coexist".into(),
                target_url: "https://127.0.0.1:10150/c/conv".into(),
                live: MockLiveTelemetry::default(),
            },
        );

        // Both localization and video theme apply on the same target connection.
        wait_for(&session, |s| {
            matches!(s.state, LocalizationState::Applied { windows: 1, .. })
                && matches!(s.theme_state, ThemeRuntimeState::Applied { windows: 1, .. })
        });
        assert_eq!(*state.inject_count.lock().unwrap(), 1);
        assert_eq!(*state.theme_inject_count.lock().unwrap(), 1);
        assert_eq!(*state.video_stage_count.lock().unwrap(), 1);
        assert_eq!(
            *state.staged_video_path.lock().unwrap(),
            video.to_string_lossy()
        );

        // Video playback query, pause/resume, and seek work over the same single CDP connection.
        let initial_pb = session.playback(None).unwrap().expect("playback state");
        assert!(initial_pb.seekable);
        assert!(!initial_pb.paused);
        assert!((initial_pb.position - 12.5).abs() < 0.01);
        let paused_pb = session
            .playback(Some(AgPlaybackControl::Pause(true)))
            .unwrap()
            .expect("paused playback state");
        assert!(paused_pb.paused);
        let sought_pb = session
            .playback(Some(AgPlaybackControl::Seek(37.0)))
            .unwrap()
            .expect("sought playback state");
        assert!((sought_pb.position - 37.0).abs() < 0.01);

        // Updating transparency hot-reapplies CSS WITHOUT re-staging the video file.
        let mut updated_theme = initial_theme.clone();
        updated_theme.effects.transparency = 60;
        session.configure(SessionConfig {
            localization_enabled: true,
            theme: updated_theme.clone(),
            ..SessionConfig::default()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while *state.theme_inject_count.lock().unwrap() < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(*state.theme_inject_count.lock().unwrap(), 2);
        assert_eq!(
            *state.video_stage_count.lock().unwrap(),
            1,
            "Effect-only update should reuse the page's existing video Blob"
        );

        // Disabling ONLY the theme restores theme cleanly while keeping localization active!
        session.configure(SessionConfig {
            localization_enabled: true,
            ..SessionConfig::default()
        });
        let snap = wait_for(&session, |s| {
            matches!(s.theme_state, ThemeRuntimeState::Off)
                && matches!(s.state, LocalizationState::Applied { windows: 1, .. })
        });
        assert!(snap.last_theme_notice.is_some());
        assert_eq!(*state.theme_restore_count.lock().unwrap(), 1);
        assert_eq!(*state.restore_count.lock().unwrap(), 0);
        assert!(*state.installed.lock().unwrap());
        assert!(!*state.theme_installed.lock().unwrap());

        drop(session);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn live_web_wallpaper_streams_frames_forwards_input_updates_audio_and_cleans_up() {
        let temp = tempfile::tempdir().unwrap();
        let proj = temp.path().join("we-web");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("index.html"), "<html><body>live</body></html>").unwrap();
        fs::write(
            proj.join("project.json"),
            r#"{"title":"Neon Web","type":"web","file":"index.html"}"#,
        )
        .unwrap();

        let state = MockPageState::new(false, "");
        state
            .live_pending_input
            .lock()
            .unwrap()
            .push(json!({"type":"move","x":0.5,"y":0.25}));
        let (port, stop, handle) = spawn_mock_ws_server(state.clone());

        let live = MockLiveTelemetry::default();
        *live.next_frame.lock().unwrap() = Some((1, Arc::from("ZmFrZS1qcGVnLTE=")));

        let initial_theme = AntigravityThemeState {
            selected: Some(AntigravityThemeSource::WallpaperEngineLive {
                project_dir: proj.clone(),
                name: "Neon Web".into(),
                kind: crate::media_library::LiveWallpaperKind::Web,
            }),
            effects: AntigravityThemeEffects {
                video_volume: 80,
                global_volume: 50,
                video_muted: false,
                global_muted: false,
                ..AntigravityThemeEffects::default()
            },
        };

        let session = AntigravitySession::with_backend(
            SessionConfig {
                theme: initial_theme.clone(),
                ..SessionConfig::default()
            },
            MockBackend {
                port,
                target_id: "win-live".into(),
                target_url: "https://127.0.0.1:10150/c/conv".into(),
                live: live.clone(),
            },
        );

        wait_for(&session, |s| {
            matches!(s.theme_state, ThemeRuntimeState::Applied { windows: 1, .. })
        });
        assert_eq!(*live.starts.lock().unwrap(), 1);
        assert_eq!(
            *live.last_audio.lock().unwrap(),
            Some(LiveAudio {
                muted: false,
                volume: 40
            })
        );
        assert_eq!(*live.last_paused.lock().unwrap(), Some(false));
        assert_eq!(
            *state.live_frames_received.lock().unwrap(),
            vec!["ZmFrZS1qcGVnLTE=".to_owned()]
        );
        assert_eq!(
            *live.received_inputs.lock().unwrap(),
            vec![json!({"type":"move","x":0.5,"y":0.25})]
        );

        // Next frame streams automatically without restarting capture.
        *live.next_frame.lock().unwrap() = Some((2, Arc::from("ZmFrZS1qcGVnLTI=")));
        let deadline = Instant::now() + Duration::from_secs(3);
        while state.live_frames_received.lock().unwrap().len() < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(
            *state.live_frames_received.lock().unwrap(),
            vec!["ZmFrZS1qcGVnLTE=".to_owned(), "ZmFrZS1qcGVnLTI=".to_owned()]
        );
        assert_eq!(*live.starts.lock().unwrap(), 1);

        // Pausing via playback control propagates to live stream immediately.
        let _ = session.playback(Some(AgPlaybackControl::Pause(true)));
        assert_eq!(*live.last_paused.lock().unwrap(), Some(true));

        // Updating volume/mute reuses the existing live stream without restarting it.
        let mut muted_theme = initial_theme.clone();
        muted_theme.effects.video_muted = true;
        session.configure(SessionConfig {
            theme: muted_theme,
            ..SessionConfig::default()
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while *live.last_audio.lock().unwrap()
            != Some(LiveAudio {
                muted: true,
                volume: 40,
            })
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(*live.starts.lock().unwrap(), 1);

        // Turning off theme drops the live capture cleanly.
        session.configure(SessionConfig::default());
        wait_for(&session, |s| {
            matches!(s.theme_state, ThemeRuntimeState::Off)
        });
        assert_eq!(*live.drops.lock().unwrap(), 1);

        drop(session);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }
}
