//! Single background CDP session coordinator for Antigravity.
//!
//! Owns all CDP target connections for Antigravity so localization (Phase 3)
//! and future themes (Phase 4) share target discovery, reconnects, and event
//! draining without fighting over ports or duplicate WebSocket sessions.
use super::{
    app,
    localization::{
        LocalizationConfig, RestoreOutcome, TargetProbeState, build_injection_script,
        parse_restore_outcome, probe_state_expression, restore_expression,
    },
    target::{self, ClassifiedTarget, TargetKind},
};
use crate::cdp::{CdpConnection, CdpEndpoint, PageTarget, list_targets};
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const ACTIVE_POLL_INTERVAL: Duration = Duration::from_millis(900);
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(3);
const EVENT_DRAIN_WAIT: Duration = Duration::from_millis(20);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SessionConfig {
    pub(crate) localization_enabled: bool,
    pub(crate) localization: LocalizationConfig,
    pub(crate) custom_app_path: String,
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
pub(crate) struct SessionSnapshot {
    pub(crate) state: LocalizationState,
    pub(crate) last_restore_notice: Option<String>,
}

enum SessionCommand {
    Configure(SessionConfig),
    ProbeNow,
    RestoreNow,
    Shutdown,
}

/// Abstracts live endpoint/target discovery so tests can drive the real
/// coordinator against deterministic loopback mock CDP servers without touching
/// any real Antigravity installation.
trait SessionBackend: Send + 'static {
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
}

struct LiveBackend;

impl SessionBackend for LiveBackend {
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
}

pub(crate) struct AntigravitySession {
    tx: Sender<SessionCommand>,
    snapshot: Arc<Mutex<SessionSnapshot>>,
    updates: async_channel::Receiver<()>,
    worker: Option<JoinHandle<()>>,
}

impl AntigravitySession {
    pub(crate) fn new(initial: SessionConfig) -> Self {
        Self::with_backend(initial, LiveBackend)
    }

    #[cfg(test)]
    pub(crate) fn inert() -> Self {
        let (tx, _rx) = mpsc::channel();
        let (_notify_tx, notify_rx) = async_channel::bounded(1);
        Self {
            tx,
            snapshot: Arc::new(Mutex::new(SessionSnapshot::default())),
            updates: notify_rx,
            worker: None,
        }
    }

    fn with_backend<B: SessionBackend>(initial: SessionConfig, backend: B) -> Self {
        let (tx, rx) = mpsc::channel();
        let (notify_tx, notify_rx) = async_channel::bounded(1);
        let snapshot = Arc::new(Mutex::new(SessionSnapshot::default()));
        let shared = Arc::clone(&snapshot);
        let worker = thread::Builder::new()
            .name("antigravity-cdp-session".into())
            .spawn(move || run_worker(initial, rx, shared, notify_tx, backend))
            .ok();
        Self {
            tx,
            snapshot,
            updates: notify_rx,
            worker,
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
}

impl Drop for AntigravitySession {
    fn drop(&mut self) {
        let _ = self.tx.send(SessionCommand::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct AttachedTarget {
    target: PageTarget,
    kind: TargetKind,
    conn: CdpConnection,
    applied_fingerprint: Option<String>,
}

struct WorkerState<B: SessionBackend> {
    config: SessionConfig,
    backend: B,
    attached: HashMap<String, AttachedTarget>,
    attached_port: Option<u16>,
    snapshot: Arc<Mutex<SessionSnapshot>>,
    notify: async_channel::Sender<()>,
}

fn run_worker<B: SessionBackend>(
    initial: SessionConfig,
    rx: Receiver<SessionCommand>,
    snapshot: Arc<Mutex<SessionSnapshot>>,
    notify: async_channel::Sender<()>,
    backend: B,
) {
    let mut worker = WorkerState {
        config: initial,
        backend,
        attached: HashMap::new(),
        attached_port: None,
        snapshot,
        notify,
    };

    // Perform an immediate initial sync/probe so reopening Codex Switch detects
    // already-translated Antigravity instances right away.
    worker.sync_once(false);

    loop {
        let timeout = if worker.config.localization_enabled {
            ACTIVE_POLL_INTERVAL
        } else {
            IDLE_POLL_INTERVAL
        };
        match rx.recv_timeout(timeout) {
            Ok(SessionCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(SessionCommand::Configure(next)) => {
                let was_enabled = worker.config.localization_enabled;
                worker.config = next;
                if was_enabled && !worker.config.localization_enabled {
                    worker.restore_all_targets();
                } else {
                    worker.sync_once(false);
                }
            }
            Ok(SessionCommand::ProbeNow) => {
                worker.sync_once(false);
            }
            Ok(SessionCommand::RestoreNow) => {
                worker.config.localization_enabled = false;
                worker.restore_all_targets();
            }
            Err(RecvTimeoutError::Timeout) => {
                worker.sync_once(true);
            }
        }
    }
}

impl<B: SessionBackend> WorkerState<B> {
    fn publish(&self, state: LocalizationState, restore_notice: Option<String>) {
        let next = SessionSnapshot {
            state,
            last_restore_notice: restore_notice,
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
    }

    fn sync_once(&mut self, periodic: bool) {
        let discovery = self.backend.discover_endpoint(&self.config.custom_app_path);
        let (endpoint, app_path) = match discovery {
            Ok(Some(found)) => found,
            Ok(None) => {
                self.clear_attachments();
                if self.config.localization_enabled {
                    self.publish(LocalizationState::WaitingForConnection, None);
                } else {
                    self.publish(LocalizationState::Off, None);
                }
                return;
            }
            Err(error) => {
                self.clear_attachments();
                if self.config.localization_enabled {
                    self.publish(LocalizationState::Failed(format!("{error:#}")), None);
                } else if !periodic {
                    self.publish(LocalizationState::Off, None);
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
                if self.config.localization_enabled {
                    self.publish(LocalizationState::Failed(format!("{error:#}")), None);
                } else {
                    self.publish(LocalizationState::Off, None);
                }
                return;
            }
        };

        if !self.config.localization_enabled {
            self.clear_attachments();
            self.probe_external_state(port, app_path.as_ref(), &classified);
            return;
        }

        if classified.is_empty() {
            self.attached.clear();
            self.publish(LocalizationState::WaitingForWindow { port }, None);
            return;
        }

        let live_ids: HashSet<String> = classified.iter().map(|c| c.target.id.clone()).collect();
        self.attached.retain(|id, _| live_ids.contains(id));

        let mut applied_windows = 0usize;
        let mut failures = Vec::new();

        for item in classified {
            match self.ensure_target_localized(port, app_path.as_ref(), item) {
                Ok(true) => applied_windows += 1,
                Ok(false) => {}
                Err(error) => failures.push(format!("{error:#}")),
            }
        }

        let state = if !failures.is_empty() && applied_windows > 0 {
            LocalizationState::PartiallyApplied {
                port,
                windows: applied_windows,
                failed: failures,
            }
        } else if !failures.is_empty() {
            LocalizationState::Failed(failures.join("; "))
        } else if applied_windows > 0 {
            LocalizationState::Applied {
                port,
                windows: applied_windows,
            }
        } else {
            LocalizationState::WaitingForWindow { port }
        };
        self.publish(state, None);
    }

    /// Read-only live probe when localization is disabled in settings, so
    /// restarting Codex Switch accurately detects already-translated windows.
    fn probe_external_state(
        &self,
        port: u16,
        app_path: Option<&PathBuf>,
        classified: &[ClassifiedTarget],
    ) {
        let mut translated = 0usize;
        for item in classified {
            let expected_fp = self.config.localization.fingerprint_for(&item.kind);
            let Ok(mut conn) = CdpConnection::connect(&item.target.ws_url, port, "page", |p| {
                self.backend.verify_port(p, app_path)
            }) else {
                continue;
            };
            if let Ok(value) = conn.evaluate(&probe_state_expression(&expected_fp)) {
                let probe = TargetProbeState::from_cdp_value(&value);
                if probe.installed {
                    translated += 1;
                }
            }
        }
        if translated > 0 {
            self.publish(
                LocalizationState::DetectedExternal {
                    port,
                    windows: translated,
                },
                None,
            );
        } else {
            self.publish(LocalizationState::Off, None);
        }
    }

    fn ensure_target_localized(
        &mut self,
        port: u16,
        app_path: Option<&PathBuf>,
        item: ClassifiedTarget,
    ) -> Result<bool> {
        let id = item.target.id.clone();
        let expected_fp = self.config.localization.fingerprint_for(&item.kind);
        let mut needs_probe = true;

        // Reuse existing connection when URL and kind are unchanged, draining
        // navigation / context-clear events to detect reloads immediately.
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
                        }
                        if existing.applied_fingerprint.as_deref() == Some(expected_fp.as_str()) {
                            // Verify lightweight probe on existing connection to catch silent reloads.
                            needs_probe = true;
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
                },
            );
        }

        let Some(entry) = self.attached.get_mut(&id) else {
            return Ok(false);
        };

        if needs_probe {
            let probe_val = match entry.conn.evaluate(&probe_state_expression(&expected_fp)) {
                Ok(val) => val,
                Err(error) => {
                    self.attached.remove(&id);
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
                    self.attached.remove(&id);
                    bail!("{msg}");
                }
            }
            Err(error) => {
                self.attached.remove(&id);
                return Err(error);
            }
        }

        // Verify installation took effect (Swarm frames may still be waiting for
        // SPA markers on slow mounts; treat non-installed swarm frame softly).
        let verified_val = match entry.conn.evaluate(&probe_state_expression(&expected_fp)) {
            Ok(val) => val,
            Err(error) => {
                self.attached.remove(&id);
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

    fn restore_all_targets(&mut self) {
        self.clear_attachments();
        let Ok(Some((endpoint, app_path))) =
            self.backend.discover_endpoint(&self.config.custom_app_path)
        else {
            self.publish(LocalizationState::Off, None);
            return;
        };
        let port = endpoint.port;
        let targets = match self
            .backend
            .list_classified_targets(port, app_path.as_ref())
        {
            Ok(targets) => targets,
            Err(error) => {
                self.publish(LocalizationState::Failed(format!("{error:#}")), None);
                return;
            }
        };

        let restore_js = restore_expression();
        let mut restored_count = 0usize;
        let mut dirty_count = 0usize;
        let mut failed_count = 0usize;

        for item in &targets {
            let Ok(mut conn) = CdpConnection::connect(&item.target.ws_url, port, "page", |p| {
                self.backend.verify_port(p, app_path.as_ref())
            }) else {
                failed_count += 1;
                continue;
            };
            match conn.evaluate(&restore_js) {
                Ok(val) => match parse_restore_outcome(&val) {
                    RestoreOutcome::Restored => restored_count += 1,
                    RestoreOutcome::AlreadyClean => {}
                    RestoreOutcome::DirtyNoCleanup => dirty_count += 1,
                },
                Err(_) => failed_count += 1,
            }
        }

        let notice = if restored_count > 0 {
            Some(crate::tr!("antigravity.restored_windows"; count = restored_count))
        } else {
            None
        };

        if dirty_count > 0 || failed_count > 0 {
            self.publish(
                LocalizationState::DetectedExternal {
                    port,
                    windows: dirty_count + failed_count,
                },
                notice,
            );
        } else {
            self.publish(LocalizationState::Off, notice);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::antigravity::localization::CustomTranslation;
    use serde_json::Value;
    use std::{
        net::TcpListener,
        sync::atomic::{AtomicBool, Ordering},
        time::Instant,
    };
    use tungstenite::Message;

    #[derive(Clone)]
    struct MockPageState {
        installed: Arc<Mutex<bool>>,
        fingerprint: Arc<Mutex<String>>,
        inject_count: Arc<Mutex<usize>>,
        restore_count: Arc<Mutex<usize>>,
        emit_context_cleared: Arc<AtomicBool>,
    }

    impl MockPageState {
        fn new(initially_installed: bool, fp: &str) -> Self {
            Self {
                installed: Arc::new(Mutex::new(initially_installed)),
                fingerprint: Arc::new(Mutex::new(fp.to_owned())),
                inject_count: Arc::new(Mutex::new(0)),
                restore_count: Arc::new(Mutex::new(0)),
                emit_context_cleared: Arc::new(AtomicBool::new(false)),
            }
        }
    }

    struct MockBackend {
        port: u16,
        target_id: String,
        target_url: String,
    }

    impl SessionBackend for MockBackend {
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
                                        let reply = if method == "Runtime.evaluate" {
                                            let expr = req["params"]["expression"]
                                                .as_str()
                                                .unwrap_or_default();
                                            let val = handle_mock_eval(expr, &st);
                                            json!({ "id": id, "result": { "result": { "value": val } } })
                                        } else {
                                            json!({ "id": id, "result": {} })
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
    fn full_cdp_lifecycle_injects_hot_updates_reinjects_on_reload_and_restores_cleanly() {
        let state = MockPageState::new(false, "");
        let (port, stop, handle) = spawn_mock_ws_server(state.clone());
        let session = AntigravitySession::with_backend(
            SessionConfig {
                localization_enabled: true,
                localization: LocalizationConfig::default(),
                custom_app_path: String::new(),
            },
            MockBackend {
                port,
                target_id: "win-1".into(),
                target_url: "https://127.0.0.1:10150/c/conv".into(),
            },
        );

        // 1. Initial injection succeeds.
        wait_for(&session, |s| {
            matches!(s.state, LocalizationState::Applied { windows: 1, .. })
        });
        assert_eq!(*state.inject_count.lock().unwrap(), 1);

        // 2. Toggling keep_english_labels + custom rules triggers hot re-injection.
        session.configure(SessionConfig {
            localization_enabled: true,
            localization: LocalizationConfig {
                keep_english_labels: true,
                custom_rules: vec![CustomTranslation {
                    source: "Settings".into(),
                    target: "设置".into(),
                }],
            },
            custom_app_path: String::new(),
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while *state.inject_count.lock().unwrap() < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(*state.inject_count.lock().unwrap(), 2);

        // 3. Simulated page reload (executionContextsCleared) re-injects automatically.
        state.emit_context_cleared.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(5);
        while *state.inject_count.lock().unwrap() < 3 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(*state.inject_count.lock().unwrap(), 3);

        // 4. Disabling localization restores originals cleanly and transitions to Off.
        session.configure(SessionConfig {
            localization_enabled: false,
            localization: LocalizationConfig::default(),
            custom_app_path: String::new(),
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
                localization: LocalizationConfig::default(),
                custom_app_path: String::new(),
            },
            MockBackend {
                port,
                target_id: "win-prev".into(),
                target_url: "https://127.0.0.1:10150/c/conv".into(),
            },
        );

        // Reopened Codex Switch with switch=OFF immediately detects translated window.
        wait_for(&session, |s| {
            matches!(
                s.state,
                LocalizationState::DetectedExternal { windows: 1, .. }
            )
        });
        assert_eq!(*state.inject_count.lock().unwrap(), 0);

        // One-click restore clears it cleanly.
        session.restore_now();
        wait_for(&session, |s| matches!(s.state, LocalizationState::Off));
        assert_eq!(*state.restore_count.lock().unwrap(), 1);
        assert!(!*state.installed.lock().unwrap());

        drop(session);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }
}
