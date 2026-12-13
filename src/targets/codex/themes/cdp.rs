//! Small synchronous CDP client. Used exclusively on the optional theme thread.
use super::{
    DEBUG_PORT, ThemeStatus, payload,
    video_transfer::{self, VIDEO_PLAYBACK, VideoPlayback, VideoSource},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::{BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};

const TIMEOUT: Duration = Duration::from_secs(2);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
/// A window that has not presented the Codex main surface for this long after
/// its theme was (re)installed counts as a failed window instead of loading.
const READINESS_GRACE: Duration = Duration::from_secs(15);
pub(super) fn discovered_port() -> Option<u16> {
    discover(None).ok().flatten().map(|(port, _)| port)
}

pub(super) fn is_available() -> bool {
    discovered_port().is_some()
}
const PROBE: &str = include_str!("../../../../assets/dreamskin/probe.js");

fn discover(preferred: Option<u16>) -> Result<Option<(u16, Value)>> {
    let available = super::debug_ports()?;
    let mut ports = Vec::new();
    for port in preferred
        .into_iter()
        .chain([DEBUG_PORT, 9335])
        .chain(available.iter().copied())
    {
        if available.contains(&port) && !ports.contains(&port) {
            ports.push(port);
        }
    }
    discover_on(ports, |port| {
        super::verify_listener(port)?;
        let version = get_json(port, "/json/version")?;
        // Recheck ownership after HTTP discovery, before accepting its URL.
        super::verify_listener(port)?;
        Ok(version)
    })
}

fn discover_on(
    ports: impl IntoIterator<Item = u16>,
    mut probe: impl FnMut(u16) -> Result<Value>,
) -> Result<Option<(u16, Value)>> {
    let mut failure = None;
    for port in ports {
        let result = probe(port).and_then(|version| {
            let browser = version["webSocketDebuggerUrl"]
                .as_str()
                .context(crate::tr!(
                    "cdp.the_debugging_port_is_not_a_usable_codex_browser"
                ))?;
            ensure!(
                valid_ws(browser, port, "browser"),
                crate::tr!("cdp.invalid_codex_browser_debugging_address")
            );
            Ok(version)
        });
        match result {
            Ok(version) => return Ok(Some((port, version))),
            Err(error)
                if error.downcast_ref::<std::io::Error>().is_some_and(|error| {
                    matches!(
                        error.kind(),
                        std::io::ErrorKind::ConnectionRefused
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::ConnectionReset
                    )
                }) => {}
            Err(error) => failure = Some(error),
        }
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(None),
    }
}

struct Session {
    port: u16,
    socket: WebSocket<TcpStream>,
    next_id: u64,
    script_id: Option<String>,
    effects_script_id: Option<String>,
    effects_source: Option<String>,
    applied: bool,
    first_seen: Instant,
    url: String,
    broken: bool,
    failure: Option<String>,
    revision: u64,
    generation: Option<String>,
    control: Option<super::VideoApply>,
    #[cfg(any(windows, target_os = "macos"))]
    web_frame: u64,
}
impl Session {
    fn connect(url: &str, port: u16) -> Result<Self> {
        ensure!(
            valid_ws(url, port, "page"),
            crate::tr!("cdp.the_app_returned_an_invalid_debugging_connection_address")
        );
        super::verify_listener(port)?;
        let stream = connect(port)?;
        let (socket, _) = tungstenite::client(url, stream).context(crate::tr!(
            "cdp.could_not_connect_to_the_codex_debugging_endpoint"
        ))?;
        Ok(Self {
            port,
            socket,
            next_id: 0,
            script_id: None,
            effects_script_id: None,
            effects_source: None,
            applied: false,
            first_seen: Instant::now(),
            url: url.into(),
            broken: false,
            failure: None,
            revision: 0,
            #[cfg(any(windows, target_os = "macos"))]
            web_frame: 0,
            generation: None,
            control: None,
        })
    }
    fn reconnect(&mut self) -> Result<()> {
        let replacement = Self::connect(&self.url, self.port)?;
        self.socket = replacement.socket;
        if let Some(id) = self.effects_script_id.take() {
            // Registrations may already be gone after a DevTools reconnect.
            let _ = self.call(
                "Page.removeScriptToEvaluateOnNewDocument",
                json!({"identifier": id}),
            );
            let _ = self.evaluate("delete window.__CODEX_SWITCH_EFFECTS__");
        }
        self.effects_source = None;
        if let Some(id) = self.script_id.take() {
            // A fresh DevTools session may already have removed its predecessor's
            // scripts. Either way, register at most one current source below.
            let _ = self.call(
                "Page.removeScriptToEvaluateOnNewDocument",
                json!({"identifier":id}),
            );
        }
        self.broken = false;
        self.applied = false;
        self.revision = 0;
        self.first_seen = Instant::now();
        Ok(())
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.call_with_timeout(method, params, COMMAND_TIMEOUT)
    }
    fn call_with_timeout(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        let control = matches!(
            method,
            "Runtime.evaluate" | "DOM.setFileInputFiles" | "Runtime.callFunctionOn"
        )
        .then(|| self.control.clone())
        .flatten();
        if let Some(control) = &control {
            control.check()?;
        }
        let id = self.send_request(method, params)?;
        self.read_response(id, Instant::now() + timeout, control)
    }

    fn send_request(&mut self, method: &str, params: Value) -> Result<u64> {
        self.next_id += 1;
        let id = self.next_id;
        self.socket.send(Message::Text(
            json!({"id": id, "method": method, "params": params})
                .to_string()
                .into(),
        ))?;
        Ok(id)
    }

    fn read_response(
        &mut self,
        id: u64,
        deadline: Instant,
        control: Option<super::VideoApply>,
    ) -> Result<Value> {
        let mut cancellation_sent = false;
        loop {
            if !cancellation_sent && control.as_ref().is_some_and(super::VideoApply::cancelled) {
                // CDP can evaluate this while an earlier awaitPromise waits for
                // video decode/playback. Drain that original reply before reuse.
                self.next_id += 1;
                self.socket.send(Message::Text(
                    json!({
                        "id": self.next_id, "method": "Runtime.evaluate",
                        "params": {"expression": super::video_apply::CANCEL, "returnByValue": true}
                    })
                    .to_string()
                    .into(),
                ))?;
                cancellation_sent = true;
            }
            ensure!(
                Instant::now() < deadline,
                crate::tr!("cdp.timed_out_waiting_for_the_codex_theme_response")
            );
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            self.socket
                .get_mut()
                .set_read_timeout(Some(if control.is_some() {
                    remaining.min(Duration::from_millis(100))
                } else {
                    remaining
                }))?;
            let message = match self.socket.read() {
                Err(tungstenite::Error::Io(error))
                    if control.is_some()
                        && matches!(
                            error.kind(),
                            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                        ) =>
                {
                    continue;
                }
                result => {
                    result.context(crate::tr!("cdp.could_not_read_the_codex_theme_response"))?
                }
            };
            if let Message::Text(text) = message {
                let response: Value = serde_json::from_str(&text)?;
                if response["method"] == "Runtime.executionContextsCleared"
                    || response["method"] == "Page.frameNavigated"
                        && response["params"]["frame"].get("parentId").is_none()
                {
                    self.applied = false;
                }
                if response["id"].as_u64() != Some(id) {
                    continue;
                }
                if let Some(control) = &control {
                    control.check()?;
                }
                if let Some(error) = response.get("error") {
                    bail!(
                        crate::tr!("cdp.codex_debugging_request_failed"; arg0 = error["message"].as_str().unwrap_or(crate::tr!("cdp.unknown_error")))
                    );
                }
                return Ok(response["result"].clone());
            }
        }
    }
    fn evaluate(&mut self, expression: &str) -> Result<Value> {
        // A local video apply can await both a decoded frame and the result of
        // starting audible playback (12 seconds each). Other commands retain
        // their usual timeout, including each bounded transfer chunk.
        let timeout = if expression.starts_with("// codex-switch-video:") {
            Duration::from_secs(30)
        } else {
            COMMAND_TIMEOUT
        };
        self.evaluate_with_timeout(expression, timeout)
    }
    fn evaluate_with_timeout(&mut self, expression: &str, timeout: Duration) -> Result<Value> {
        let result = self.call_with_timeout(
            "Runtime.evaluate",
            json!({"expression": expression, "awaitPromise": true, "returnByValue": true}),
            timeout,
        )?;
        Ok(Self::runtime_result(&result)?["value"].clone())
    }

    fn runtime_result(result: &Value) -> Result<&Value> {
        if let Some(exception) = result.get("exceptionDetails") {
            bail!(
                crate::tr!("cdp.theme_rendering_failed"; arg0 = exception["exception"]["description"]
                    .as_str()
                    .or_else(|| exception["text"].as_str())
                    .unwrap_or(crate::tr!("cdp.unknown_error")))
            );
        }
        Ok(&result["result"])
    }

    fn stage_video(&mut self, video: &VideoSource, playback: VideoPlayback) -> Result<()> {
        let control = self.control.clone();
        let result = (|| {
            if self.evaluate(&video.prepare_script(playback))? != true {
                match playback {
                    VideoPlayback::DirectFile => self.stage_video_file(video)?,
                    VideoPlayback::ChunkedCdp => video
                        .transfer_chunks(control.as_ref(), |expression| {
                            self.evaluate(expression)
                        })?,
                }
            }
            control.as_ref().map_or(Ok(()), super::VideoApply::check)
        })();
        if result.is_err() {
            // Cleanup must still run after the cancellation handle has fired.
            self.control = None;
            let _ = self.evaluate(video_transfer::CLEAR);
            self.control = control;
        }
        result
    }

    fn stage_video_file(&mut self, video: &VideoSource) -> Result<()> {
        const OBJECT_GROUP: &str = "codex-switch-video-input";
        let result = (|| {
            // The detached input avoids changing the page or firing events on its UI.
            let remote = self.call(
                "Runtime.evaluate",
                json!({"expression": video_transfer::FILE_INPUT, "objectGroup": OBJECT_GROUP}),
            )?;
            let id = Self::runtime_result(&remote)?["objectId"]
                .as_str()
                .context("Codex did not return the video file input")?;
            self.call(
                "DOM.setFileInputFiles",
                json!({"objectId": id, "files": [video.file_path()]}),
            )?;
            let staged = self.call(
                "Runtime.callFunctionOn",
                json!({
                    "objectId": id, "functionDeclaration": video_transfer::STAGE_FILE,
                    "arguments": [{"value": video.size()}], "returnByValue": true,
                }),
            )?;
            ensure!(
                Self::runtime_result(&staged)?["value"] == true,
                "Codex could not open the selected video file"
            );
            video.check_unchanged()
        })();
        // Also release the input when cancellation hid its object ID from us.
        let _ = self.call(
            "Runtime.releaseObjectGroup",
            json!({"objectGroup": OBJECT_GROUP}),
        );
        result
    }

    fn install(&mut self, script: &str) -> Result<()> {
        self.clear_effects()?;
        self.call("Page.enable", json!({}))?;
        if let Some(identifier) = self.script_id.take() {
            self.call(
                "Page.removeScriptToEvaluateOnNewDocument",
                json!({"identifier":identifier}),
            )?;
        }
        let result = self.call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({"source": script}),
        )?;
        self.script_id = Some(
            result["identifier"]
                .as_str()
                .context(crate::tr!("cdp.codex_did_not_return_a_theme_script_id"))?
                .into(),
        );
        Ok(())
    }
    fn clear_effects(&mut self) -> Result<()> {
        if let Some(identifier) = self.effects_script_id.take() {
            self.call(
                "Page.removeScriptToEvaluateOnNewDocument",
                json!({"identifier": identifier}),
            )?;
            self.evaluate("delete window.__CODEX_SWITCH_EFFECTS__")?;
        }
        self.effects_source = None;
        Ok(())
    }
    fn apply(&mut self, script: &str, revision: u64, effects: Option<&str>) -> Result<bool> {
        if self.broken {
            self.reconnect()?;
        }
        if self.revision != revision {
            self.install(script)?;
            self.revision = revision;
            self.applied = false;
            self.failure = None;
            self.first_seen = Instant::now();
        }
        if let Some(error) = &self.failure {
            bail!("{error}");
        }
        if let Some(effects) = effects
            && self.effects_source.as_deref() != Some(effects)
        {
            self.clear_effects()?;
            let result = self.call(
                "Page.addScriptToEvaluateOnNewDocument",
                json!({"source": effects}),
            )?;
            self.effects_script_id = Some(
                result["identifier"]
                    .as_str()
                    .context(crate::tr!("cdp.codex_did_not_return_a_theme_script_id"))?
                    .into(),
            );
            if self.evaluate(effects)? != true {
                self.applied = false;
            }
            self.effects_source = Some(effects.into());
        }
        let probe = self.evaluate(PROBE)?;
        if probe["excluded"] == true {
            self.clear()?;
            return Ok(false);
        }
        if probe["codex"] != true {
            ensure!(
                self.first_seen.elapsed() < READINESS_GRACE,
                crate::tr!("cdp.the_debugging_connection_is_ready_but_the_main_codex")
            );
            return Ok(false);
        }
        if !self.applied
            || probe["active"] != true
            || probe["revision"].as_str() != self.generation.as_deref()
        {
            if let Some(video) = VideoSource::from_script(script)? {
                self.stage_video(&video, VIDEO_PLAYBACK)?;
            }
            let result = self.evaluate(script)?;
            if result["cancelled"] == true {
                return Ok(false);
            }
            ensure!(
                result["installed"] == true,
                crate::tr!("cdp.codex_has_not_confirmed_that_the_theme_is_active")
            );
            self.generation = Some(
                result["revision"]
                    .as_str()
                    .context(crate::tr!(
                        "cdp.the_theme_renderer_did_not_return_a_version_id"
                    ))?
                    .into(),
            );
            let confirmation = self.evaluate(PROBE)?;
            ensure!(
                confirmation["active"] == true
                    && confirmation["revision"].as_str() == self.generation.as_deref(),
                crate::tr!("cdp.codex_has_not_confirmed_that_the_theme_styles_are")
            );
            self.applied = true;
            #[cfg(any(windows, target_os = "macos"))]
            {
                self.web_frame = 0;
            }
        }
        Ok(true)
    }

    fn send_live_cleanup(&mut self, deadline: Instant) -> Result<u64> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining.is_zero(), "Codex wallpaper cleanup timed out");
        self.socket.get_mut().set_write_timeout(Some(remaining))?;
        for identifier in [self.effects_script_id.take(), self.script_id.take()]
            .into_iter()
            .flatten()
        {
            self.send_request(
                "Page.removeScriptToEvaluateOnNewDocument",
                json!({"identifier": identifier}),
            )?;
        }
        // CLEANUP also clears the current page's effects and stops its heartbeat.
        self.send_request(
            "Runtime.evaluate",
            json!({"expression": payload::CLEANUP, "returnByValue": true}),
        )
    }

    fn clear(&mut self) -> Result<()> {
        if self.broken {
            self.reconnect()?;
        }
        self.clear_effects()?;
        let remove = if let Some(id) = self.script_id.take() {
            self.call(
                "Page.removeScriptToEvaluateOnNewDocument",
                json!({"identifier": id}),
            )
            .map(|_| ())
        } else {
            Ok(())
        };
        let cleanup = self.evaluate(payload::CLEANUP).map(|_| ());
        self.applied = false;
        self.revision = 0;
        self.generation = None;
        remove.and(cleanup)
    }
}

pub(super) struct Runtime {
    port: Option<u16>,
    browser: Option<String>,
    sessions: HashMap<String, Session>,
    revision: u64,
    effects_patch: Option<String>,
    /// Last (themed, failed) window counts and app:// target list that were
    /// written to the log, so the 1.5 s recovery loop logs only changes.
    report: Option<(usize, usize, String)>,
    #[cfg(any(windows, target_os = "macos"))]
    web_capture: Option<super::web_wallpaper::Capture>,
}
impl Runtime {
    pub(super) fn wallpaper_playback(
        &mut self,
        theme: &str,
        seek: Option<&super::PlaybackControl>,
    ) -> Result<Option<super::WallpaperPlayback>> {
        let expression = super::playback::expression(theme, seek)?;
        let mut playback = None;
        for session in self
            .sessions
            .values_mut()
            .filter(|session| session.applied && !session.broken)
        {
            match session.evaluate_with_timeout(&expression, Duration::from_millis(750)) {
                Ok(value) => {
                    if let Some(current) = super::WallpaperPlayback::from_value(value) {
                        playback = Some(current);
                    }
                }
                Err(error) => {
                    session.applied = false;
                    session.broken = error.downcast_ref::<tungstenite::Error>().is_some()
                        || error.downcast_ref::<std::io::Error>().is_some();
                }
            }
        }
        Ok(playback)
    }

    pub(super) fn new() -> Self {
        Self {
            port: None,
            browser: None,
            sessions: HashMap::new(),
            revision: 0,
            effects_patch: None,
            report: None,
            #[cfg(any(windows, target_os = "macos"))]
            web_capture: None,
        }
    }
    pub(super) fn replace(&mut self, script: &str) -> Result<ThemeStatus> {
        self.replace_controlled(script, None)
    }
    pub(super) fn replace_controlled(
        &mut self,
        script: &str,
        control: Option<&super::VideoApply>,
    ) -> Result<ThemeStatus> {
        #[cfg(any(windows, target_os = "macos"))]
        let web = script
            .lines()
            .next()
            .and_then(|line| line.strip_prefix(super::web_wallpaper::SCRIPT_PREFIX))
            .map(|header| -> Result<_> {
                let header: Value = serde_json::from_str(header)?;
                let project =
                    serde_json::from_value::<std::path::PathBuf>(header["project"].clone())?;
                let audio = super::web_wallpaper::Audio {
                    muted: header["muted"].as_bool().unwrap_or(true),
                    volume: header["volume"].as_u64().unwrap_or(100).min(100) as u8,
                };
                let kind = if header["scene"].as_bool() == Some(true) {
                    crate::media_library::LiveWallpaperKind::Scene
                } else {
                    crate::media_library::LiveWallpaperKind::Web
                };
                let quality = super::WallpaperPerformance::from_json(
                    &header["quality"],
                    &header["overrides"],
                )
                .capture(kind);
                Ok((
                    project,
                    super::web_wallpaper::Renderer::for_kind(kind),
                    audio,
                    quality,
                ))
            })
            .transpose()?;
        #[cfg(any(windows, target_os = "macos"))]
        let next_capture = web
            .as_ref()
            .filter(|(path, renderer, _, quality)| {
                self.web_capture.as_ref().is_none_or(|active| {
                    active.project != *path
                        || active.renderer != *renderer
                        || active.quality != *quality
                })
            })
            .map(|(path, renderer, _, quality)| {
                super::web_wallpaper::Capture::start(
                    path.clone(),
                    *renderer,
                    Default::default(),
                    *quality,
                )
            })
            .transpose()?;
        self.effects_patch = None;
        self.revision += 1;
        crate::log_info!("theme script replaced (revision {})", self.revision);
        let result = self.refresh_controlled(script, control);
        let result = if let Some(control) = control {
            let result = result.and_then(|status| control.finish().map(|_| status));
            if control.cancelled() {
                for session in self.sessions.values_mut() {
                    if session.evaluate(super::video_apply::CANCEL).ok() == Some(json!(true)) {
                        let _ = session.evaluate(payload::CLEANUP);
                    }
                }
                return Err(super::VideoApplyCancelled.into());
            }
            result
        } else {
            result
        };
        #[cfg(any(windows, target_os = "macos"))]
        if result.is_ok() {
            if let Some((_, _, audio, _)) = web {
                if next_capture.is_some() {
                    self.web_capture = next_capture;
                    for session in self.sessions.values_mut() {
                        session.web_frame = 0;
                    }
                }
                if let Some(capture) = &mut self.web_capture {
                    capture.set_audio(audio);
                }
            } else {
                self.web_capture = None;
            }
        }
        result
    }
    pub(super) fn refresh(&mut self, script: &str) -> Result<ThemeStatus> {
        #[cfg(any(windows, target_os = "macos"))]
        if self.web_capture.is_none() && super::web_wallpaper::is_payload(script) {
            return self.replace(script);
        }
        self.refresh_controlled(script, None)
    }

    pub(super) fn live_wallpaper_interval(&self) -> Option<Duration> {
        #[cfg(any(windows, target_os = "macos"))]
        {
            self.web_capture
                .as_ref()
                .map(|capture| capture.quality.frame_interval())
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            None
        }
    }

    pub(super) fn pump_web_wallpaper(&mut self) -> Result<()> {
        #[cfg(any(windows, target_os = "macos"))]
        {
            let Some(capture) = &mut self.web_capture else {
                return Ok(());
            };
            let frame = match capture.latest() {
                Ok(frame) => frame,
                Err(error) => {
                    self.web_capture = None;
                    return Err(error);
                }
            };
            let Some((version, jpeg)) = frame else {
                return Ok(());
            };
            let mut data = None;
            let mut all_paused = true;
            for session in self
                .sessions
                .values_mut()
                .filter(|session| session.applied && !session.broken)
            {
                let arg = if session.web_frame == version {
                    "null"
                } else {
                    // Frame data cannot become executable source.
                    if data.is_none() {
                        data = Some(serde_json::to_string(&*jpeg)?);
                    }
                    data.as_deref().unwrap_or("null")
                };
                let expression = format!(
                    "window.__CODEX_DREAM_SKIN_STATE__?.exchangeWebWallpaper?.({arg}) ?? null"
                );
                match session.evaluate_with_timeout(&expression, Duration::from_millis(300)) {
                    Ok(mut value) => {
                        if value["paused"] == false {
                            all_paused = false;
                        }
                        if value["accepted"] == true {
                            session.web_frame = version;
                        }
                        if let Some(input) = value.get_mut("input") {
                            capture.input(input.take());
                        }
                    }
                    Err(_) => {
                        session.applied = false;
                        session.broken = true;
                    }
                }
            }
            capture.set_paused(all_paused);
        }
        Ok(())
    }
    pub(super) fn update_effects(&mut self, script: &str) -> Result<ThemeStatus> {
        self.effects_patch = payload::effects_patch(script);
        // Existing healthy sockets already belong to the validated browser.
        // Avoid process/port discovery for each slider release; the periodic
        // refresh still discovers new windows and repairs lost connections.
        if !self.sessions.is_empty()
            && self
                .sessions
                .values()
                .all(|session| session.applied && !session.broken)
        {
            let mut applied = 0;
            for session in self.sessions.values_mut() {
                match session.apply(script, self.revision, self.effects_patch.as_deref()) {
                    Ok(true) => applied += 1,
                    result => {
                        session.applied = false;
                        if let Err(error) = result {
                            session.broken = error.downcast_ref::<tungstenite::Error>().is_some()
                                || error.downcast_ref::<std::io::Error>().is_some();
                        }
                        applied = 0;
                        break;
                    }
                }
            }
            if applied > 0 {
                return Ok(ThemeStatus::Applied(applied));
            }
        }
        self.refresh(script)
    }
    fn refresh_controlled(
        &mut self,
        script: &str,
        control: Option<&super::VideoApply>,
    ) -> Result<ThemeStatus> {
        if let Some(control) = control {
            control.check()?;
        }
        let Some((port, version)) = discover(self.port)? else {
            // Preserve existing sockets and script IDs across temporary failures
            // so Off can still remove a previously installed theme.
            return Ok(ThemeStatus::WaitingForConnection);
        };
        let browser = version["webSocketDebuggerUrl"]
            .as_str()
            .context(crate::tr!(
                "cdp.the_debugging_port_is_not_a_usable_codex_browser"
            ))?;
        ensure!(
            valid_ws(browser, port, "browser"),
            crate::tr!("cdp.invalid_codex_browser_debugging_address")
        );
        if self.browser.as_deref() != Some(browser) {
            self.sessions.clear();
            self.browser = Some(browser.into());
        }
        self.port = Some(port);
        super::verify_listener(port)?;
        let targets = get_json(port, "/json/list")?;
        let targets = targets
            .as_array()
            .context(crate::tr!("cdp.invalid_codex_window_list_format"))?;
        self.apply_targets(targets, port, script, control)
    }

    /// Themes every `app://` page listed in `targets`; see `refresh_controlled`.
    fn apply_targets(
        &mut self,
        targets: &[Value],
        port: u16,
        script: &str,
        control: Option<&super::VideoApply>,
    ) -> Result<ThemeStatus> {
        // Only pages served from app:// can host the renderer; sandboxed webviews
        // (visualizations, browser tabs) and other targets are ignored.
        let signature = targets
            .iter()
            .filter(|target| {
                target["type"] == "page"
                    && target["url"]
                        .as_str()
                        .is_some_and(|url| url.starts_with("app://"))
            })
            .filter_map(|target| target["url"].as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if self
            .report
            .as_ref()
            .is_none_or(|(_, _, previous)| previous != &signature)
        {
            crate::log_info!("Codex debug targets on port {port}: [{signature}]");
        }
        let mut alive = HashSet::new();
        // (target url, error) for windows that did not take the theme.
        let mut failures: Vec<(String, anyhow::Error)> = Vec::new();
        let mut applied = 0;
        for target in targets.iter() {
            if let Some(control) = control {
                control.check()?;
            }
            let Some(id) = target["id"].as_str() else {
                continue;
            };
            let Some(url) = target["url"].as_str() else {
                continue;
            };
            if target["type"] != "page"
                || !url.starts_with("app://")
                || url.contains("avatar-overlay")
            {
                continue;
            }
            // "Move to new window" / "Focus chat" open a thread in a detached
            // window (webview/detached-window.html). It has no app shell, so the
            // theme is not designed for it; leave it alone instead of reporting
            // a failure while the main windows are themed.
            if url
                .split(['?', '#'])
                .next()
                .is_some_and(|path| path.ends_with("/detached-window.html"))
            {
                continue;
            }
            alive.insert(id.to_string());
            let attempt = (|| -> Result<bool> {
                if !self.sessions.contains_key(id) {
                    let Some(ws) = target["webSocketDebuggerUrl"].as_str() else {
                        return Ok(false);
                    };
                    ensure!(
                        ws.ends_with(&format!("/devtools/page/{id}")),
                        crate::tr!("cdp.codex_window_debugging_ids_do_not_match")
                    );
                    let session = Session::connect(ws, port)?;
                    crate::log_info!("theme session connected to {url}");
                    self.sessions.insert(id.to_string(), session);
                }
                let session = self.sessions.get_mut(id).unwrap();
                if session.broken {
                    session.reconnect()?;
                }
                if control.is_some() {
                    session.evaluate(super::video_apply::BEGIN)?;
                }
                session.control = control.cloned();
                let result = session.apply(script, self.revision, self.effects_patch.as_deref());
                session.control = None;
                result
            })();
            if let Ok(true) = attempt {
                applied += 1;
            } else if let Err(error) = attempt {
                if error.is::<super::VideoApplyCancelled>() {
                    return Err(error);
                }
                // Navigation can destroy an execution context while it is being
                // queried. Give the real renderer time to become ready first.
                let message = error.to_string();
                let transient = message.contains("context")
                    || message.contains("Context")
                    || message.contains("navigation")
                    || message.contains(crate::tr!("cdp.the_main_window_is_not_ready"))
                    // The probe text embeds "main Codex window is not ready", which the
                    // shorter key above does not match in English.
                    || message.contains(crate::tr!(
                        "cdp.the_debugging_connection_is_ready_but_the_main_codex"
                    ))
                    || message.contains(crate::tr!("cdp.not_confirmed"));
                let transport = error.downcast_ref::<tungstenite::Error>().is_some()
                    || error.downcast_ref::<std::io::Error>().is_some();
                let session = self.sessions.get_mut(id);
                if let Some(session) = session {
                    session.broken = transport;
                    if !transient && !transport {
                        session.failure = Some(format!("{error:#}"));
                    }
                    if !transient || session.first_seen.elapsed() > READINESS_GRACE {
                        crate::log_warn!("theme window {url} did not take the theme: {error:#}");
                        failures.push((url.to_string(), error));
                    }
                    session.applied = false;
                } else {
                    crate::log_warn!("theme window {url} did not take the theme: {error:#}");
                    failures.push((url.to_string(), error));
                }
            }
        }
        let removed: Vec<_> = self
            .sessions
            .keys()
            .filter(|id| !alive.contains(*id))
            .cloned()
            .collect();
        for id in removed {
            if let Some(mut session) = self.sessions.remove(&id)
                && targets
                    .iter()
                    .any(|target| target["id"].as_str() == Some(&id))
                && let Err(error) = session.clear()
            {
                crate::log_warn!("theme window {id} could not be cleaned up: {error:#}");
                failures.push((id.clone(), error));
            }
        }
        if applied == 0 {
            // Nobody took the theme: keep the previous behaviour of reporting the
            // first window's error, or waiting while every window is still loading.
            return match failures.into_iter().next() {
                Some((_, error)) => Err(error),
                None => Ok(ThemeStatus::WaitingForWindow),
            };
        }
        let failed = failures
            .iter()
            .map(|(url, _)| url.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if self
            .report
            .as_ref()
            .is_none_or(|(themed, count, _)| *themed != applied || *count != failures.len())
        {
            if failures.is_empty() {
                crate::log_info!("theme applied to {applied} Codex window(s)");
            } else {
                crate::log_warn!(
                    "theme applied to {applied} Codex window(s); {} other window(s) failed: [{failed}]",
                    failures.len()
                );
            }
            self.report = Some((applied, failures.len(), signature));
        }
        if failures.is_empty() {
            return Ok(ThemeStatus::Applied(applied));
        }
        // Detached or secondary Codex windows do not share the main surface. A
        // themed main window is still a success; the others keep retrying.
        Ok(ThemeStatus::PartiallyApplied {
            windows: applied,
            failed: failures.iter().map(|(url, _)| url.clone()).collect(),
        })
    }
    pub(super) fn finish_video_operation(&mut self) {
        for session in self.sessions.values_mut() {
            let _ = session.evaluate(super::video_apply::FINISH);
        }
    }
    pub(super) fn prepare_video_rollback(&mut self) {
        for session in self.sessions.values_mut() {
            let _ = session.evaluate(super::video_apply::RESTORE);
        }
    }
    pub(super) fn detach(mut self, script: Option<&str>, deadline: Instant) {
        if !script.is_some_and(super::web_wallpaper::is_payload) {
            return;
        }
        #[cfg(windows)]
        if let Some(capture) = &self.web_capture {
            capture.request_shutdown();
        }
        // Submit to every existing window before waiting for any replies. Never
        // reconnect during exit, or a suspended window can delay the others.
        let mut pending = Vec::new();
        for (window, session) in &mut self.sessions {
            match session.send_live_cleanup(deadline) {
                Ok(id) => pending.push((window, session, id)),
                Err(error) => {
                    crate::log_warn!("Could not send wallpaper cleanup to {window}: {error:#}")
                }
            }
        }
        for (window, session, id) in pending {
            if let Err(error) = session
                .read_response(id, deadline, None)
                .and_then(|result| Session::runtime_result(&result).map(|_| ()))
            {
                crate::log_warn!("Could not confirm wallpaper cleanup in {window}: {error:#}");
            }
        }
    }

    pub(super) fn clear(&mut self) -> Result<()> {
        #[cfg(any(windows, target_os = "macos"))]
        {
            self.web_capture = None;
        }
        let mut failures = Vec::new();
        for session in self.sessions.values_mut() {
            if let Err(error) = session.clear() {
                failures.push(format!("{error:#}"));
            }
        }
        self.sessions.clear();
        if failures.is_empty() {
            Ok(())
        } else {
            bail!(
                crate::tr!("cdp.the_theme_worker_stopped_but_the_theme_could_not"; arg0 = failures.join("；"))
            );
        }
    }

    pub(super) fn discard_failed_update(&mut self) {
        for session in self.sessions.values_mut() {
            if session.applied || session.generation.is_some() {
                let _ = session.clear();
            } else if let Some(id) = session.script_id.take() {
                // A failed preflight has not installed our renderer. Remove
                // its startup registration without clearing the existing page.
                let _ = session.call(
                    "Page.removeScriptToEvaluateOnNewDocument",
                    json!({"identifier": id}),
                );
            }
        }
        self.sessions.clear();
    }
}

fn valid_ws(url: &str, port: u16, kind: &str) -> bool {
    let prefix = format!("ws://127.0.0.1:{port}/devtools/{kind}/");
    let alternate = format!("ws://localhost:{port}/devtools/{kind}/");
    url.strip_prefix(&prefix)
        .or_else(|| url.strip_prefix(&alternate))
        .is_some_and(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn connect(port: u16) -> Result<TcpStream> {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let stream = TcpStream::connect_timeout(&address, Duration::from_millis(500))?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    Ok(stream)
}

fn get_json(port: u16, path: &str) -> Result<Value> {
    let mut stream = connect(port)?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )?;
    read_http_json(stream)
}

fn read_http_json(stream: impl Read) -> Result<Value> {
    let mut reader = BufReader::new(stream);
    let mut header = Vec::new();
    while !header.ends_with(b"\r\n\r\n") {
        ensure!(
            header.len() < 64 * 1024,
            crate::tr!("cdp.codex_debugging_response_headers_are_too_long")
        );
        let mut byte = [0];
        reader.read_exact(&mut byte).context(crate::tr!(
            "cdp.incomplete_codex_debugging_response_headers"
        ))?;
        header.push(byte[0]);
    }
    ensure!(
        header.starts_with(b"HTTP/1.1 200 ") || header.starts_with(b"HTTP/1.0 200 "),
        crate::tr!("cdp.codex_debugging_request_failed_2")
    );
    let header = std::str::from_utf8(&header).context(crate::tr!(
        "cdp.invalid_codex_debugging_response_header_encoding"
    ))?;
    let length = header
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find_map(|(key, value)| {
            key.eq_ignore_ascii_case("Content-Length")
                .then_some(value.trim())
        })
        .context(crate::tr!(
            "cdp.the_codex_debugging_response_has_no_content_length"
        ))?
        .parse::<usize>()
        .context(crate::tr!("cdp.invalid_codex_debugging_response_length"))?;
    ensure!(
        length <= 4 * 1024 * 1024,
        crate::tr!("cdp.the_codex_debugging_response_is_too_large")
    );
    let mut body = vec![0; length];
    // Chromium keeps this connection alive even with Connection: close.
    // Read the framed body, rather than waiting for an EOF that never arrives.
    reader
        .read_exact(&mut body)
        .context(crate::tr!("cdp.incomplete_codex_debugging_response_body"))?;
    serde_json::from_slice(&body)
        .context(crate::tr!("cdp.the_codex_debugging_response_is_not_json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_falls_back_to_dynamic_skin_without_changing_the_launch_port() {
        let mut visited = Vec::new();
        let endpoint = discover_on([DEBUG_PORT, 9335], |port| {
            visited.push(port);
            if port == DEBUG_PORT {
                return Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused).into());
            }
            Ok(json!({"webSocketDebuggerUrl":format!("ws://127.0.0.1:{port}/devtools/browser/test")}))
        })
        .unwrap()
        .unwrap();
        assert_eq!(endpoint.0, 9335);
        assert_eq!(visited, [9347, 9335]);
        assert_eq!(DEBUG_PORT, 9347);
    }

    #[test]
    fn discovery_rejects_cross_port_or_remote_urls_and_continues_to_other_candidates() {
        let endpoint = discover_on([9347, 9335, 9400], |port| {
            let url = match port {
                9347 => "ws://127.0.0.1:9335/devtools/browser/wrong-port",
                9335 => "ws://example.com:9335/devtools/browser/wrong-host",
                _ => "ws://localhost:9400/devtools/browser/verified",
            };
            Ok(json!({"webSocketDebuggerUrl":url}))
        })
        .unwrap()
        .unwrap();
        assert_eq!(endpoint.0, 9400);
        assert!(discover_on([9335], |_| Ok(json!({"Browser":"Not CDP"}))).is_err());
        assert!(
            discover_on([9335], |_| {
                Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused).into())
            })
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn http_discovery_connects_to_the_selected_port() {
        use std::{net::TcpListener, thread};
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
                assert!(request.len() < 4096);
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.starts_with("GET /json/version HTTP/1.1\r\n"));
            assert!(request.contains(&format!("Host: 127.0.0.1:{port}\r\n")));
            let body = json!({"webSocketDebuggerUrl":format!("ws://127.0.0.1:{port}/devtools/browser/test")}).to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let endpoint = discover_on([port], |port| get_json(port, "/json/version"))
            .unwrap()
            .unwrap();
        assert_eq!(endpoint.0, port);
        server.join().unwrap();
    }

    #[test]
    #[ignore = "read-only discovery against a running Codex; no theme injection or restart"]
    fn live_codex_endpoint_discovery_is_read_only() -> Result<()> {
        let (port, _) = discover(None)?.context("Codex debugging endpoint not found")?;
        let targets = get_json(port, "/json/list")?;
        ensure!(
            targets
                .as_array()
                .is_some_and(|targets| targets.iter().any(|target| {
                    target["type"] == "page"
                        && target["url"]
                            .as_str()
                            .is_some_and(|url| url.starts_with("app://"))
                })),
            "No Codex app page on the verified endpoint"
        );
        ensure!(
            is_available(),
            "The application status must detect this endpoint"
        );
        #[cfg(target_os = "windows")]
        {
            let status = crate::targets::codex::desktop::inspect(&[String::new()])?
                .into_iter()
                .next()
                .context("Codex desktop status not found")?;
            ensure!(
                status.has_debug_endpoint(),
                "The desktop status must report debugging enabled"
            );
        }
        eprintln!("Detected verified Codex CDP port: {port}; HTTP discovery only");
        Ok(())
    }

    fn service_with_applied_theme(
        state_path: &std::path::Path,
    ) -> (
        super::super::ThemeService,
        std::thread::JoinHandle<Vec<String>>,
    ) {
        use super::super::{ThemeService, Worker, run_worker};
        use std::{net::TcpListener, sync::mpsc, thread};

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let mut methods = Vec::new();
            loop {
                let message = match socket.read() {
                    Ok(Message::Close(_)) => break,
                    Ok(message) => message,
                    Err(tungstenite::Error::Protocol(
                        tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
                    )) => break,
                    Err(tungstenite::Error::Io(error))
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::UnexpectedEof
                        ) =>
                    {
                        break;
                    }
                    Err(error) => panic!("theme socket did not disconnect cleanly: {error}"),
                };
                let Message::Text(message) = message else {
                    panic!("expected CDP request")
                };
                let request: Value = serde_json::from_str(&message).unwrap();
                let method = request["method"].as_str().unwrap();
                match method {
                    "Page.removeScriptToEvaluateOnNewDocument" => {
                        assert_eq!(request["params"]["identifier"], "future-script");
                    }
                    "Runtime.evaluate" => {
                        assert_eq!(request["params"]["expression"], payload::CLEANUP);
                    }
                    _ => panic!("unexpected CDP request: {method}"),
                }
                methods.push(method.to_owned());
                socket
                    .send(Message::Text(
                        json!({
                            "id": request["id"], "result": {"result": {"value": true}}
                        })
                        .to_string()
                        .into(),
                    ))
                    .unwrap();
            }
            methods
        });
        let stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let url = format!("ws://{address}/devtools/page/test");
        let (socket, _) = tungstenite::client(&url, stream).unwrap();
        let mut runtime = Runtime::new();
        runtime.sessions.insert(
            "test".into(),
            Session {
                port: address.port(),
                socket,
                next_id: 0,
                script_id: Some("future-script".into()),
                effects_script_id: None,
                effects_source: None,
                applied: true,
                first_seen: Instant::now(),
                url,
                broken: false,
                failure: None,
                revision: 1,
                generation: Some("saved-theme".into()),
                control: None,
                #[cfg(any(windows, target_os = "macos"))]
                web_frame: 0,
            },
        );
        let service = ThemeService::new(state_path.to_owned());
        {
            let mut library = service.inner.lock().unwrap();
            library.restored = true;
            library.selected = Some("saved-theme".into());
            library.effects.transparency = 67;
            *library.status.lock().unwrap() = ThemeStatus::Applied(1);
            library.save().unwrap();
            let (commands, receiver) = mpsc::channel();
            let errors = library.errors.clone();
            let status = library.status.clone();
            library.worker = Some(Worker {
                commands,
                thread: Some(thread::spawn(move || {
                    run_worker(receiver, errors, status, runtime)
                })),
            });
        }
        (service, server)
    }

    #[test]
    fn exiting_or_dropping_service_disconnects_without_removing_theme_or_saved_settings() {
        for explicit_shutdown in [true, false] {
            let temp = tempfile::tempdir().unwrap();
            let state_path = temp.path().join("theme-state.json");
            let (service, server) = service_with_applied_theme(&state_path);
            let saved = std::fs::read(&state_path).unwrap();
            if explicit_shutdown {
                service.shutdown().unwrap();
                service.shutdown().unwrap();
                let library = service.inner.lock().unwrap();
                assert!(library.worker.is_none());
                assert_eq!(library.selected.as_deref(), Some("saved-theme"));
                assert_eq!(library.effects.transparency, 67);
            }
            drop(service);
            assert!(
                server.join().unwrap().is_empty(),
                "exit must not issue cleanup commands"
            );
            assert_eq!(std::fs::read(&state_path).unwrap(), saved);
        }
    }

    #[test]
    fn selecting_off_still_removes_theme_and_stops_the_worker() {
        let temp = tempfile::tempdir().unwrap();
        let state_path = temp.path().join("theme-state.json");
        let (service, server) = service_with_applied_theme(&state_path);
        service.select(temp.path().to_str().unwrap(), None).unwrap();
        assert!(service.inner.lock().unwrap().worker.is_none());
        assert_eq!(
            server.join().unwrap(),
            [
                "Page.removeScriptToEvaluateOnNewDocument",
                "Runtime.evaluate"
            ]
        );
        let saved: Value = serde_json::from_slice(&std::fs::read(state_path).unwrap()).unwrap();
        assert!(saved["selected"].is_null());
        assert_eq!(saved["effects"]["panelTransparency"], 67);
    }

    #[test]
    fn http_json_finishes_at_content_length_without_waiting_for_disconnect() {
        struct OpenConnection(std::io::Cursor<Vec<u8>>);
        impl Read for OpenConnection {
            fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
                if self.0.position() == self.0.get_ref().len() as u64 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "server keeps connection open",
                    ));
                }
                // Both the headers and body may arrive in separate packets.
                let length = bytes.len().min(3);
                self.0.read(&mut bytes[..length])
            }
        }
        let body = br#"{"Browser":"Codex","targets":[]}"#;
        let mut response = format!(
            "HTTP/1.1 200 OK\r\ncOnTeNt-LeNgTh: {}\r\nContent-Type: application/json\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(body);
        let result = read_http_json(OpenConnection(std::io::Cursor::new(response))).unwrap();
        assert_eq!(result["Browser"], "Codex");
    }

    #[test]
    fn http_json_rejects_truncated_or_unframed_responses() {
        for response in [
            "HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n{}",
            "HTTP/1.1 200 OK\r\n\r\n{}",
            "HTTP/1.1 200 OK\r\nContent-Length: bad\r\n\r\n{}",
            "HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\n{}",
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\n\r\n{}",
        ] {
            assert!(read_http_json(response.as_bytes()).is_err());
        }
    }

    #[test]
    fn replacing_theme_reuses_the_socket_and_replaces_the_previous_startup_script() {
        use std::{net::TcpListener, thread};
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let mut generation = None;
            let mut registered = HashSet::new();
            let mut registrations = 0;
            let mut executions = Vec::new();
            loop {
                let Message::Text(message) = socket.read().unwrap() else {
                    panic!("expected request")
                };
                let request: Value = serde_json::from_str(&message).unwrap();
                let method = request["method"].as_str().unwrap();
                let expression = request["params"]["expression"].as_str().unwrap_or("");
                let result = match method {
                    "Page.addScriptToEvaluateOnNewDocument" => {
                        registrations += 1;
                        let id = format!("script-{registrations}");
                        registered.insert(id.clone());
                        assert_eq!(registered.len(), 1, "old source must be removed first");
                        json!({"identifier":id})
                    }
                    "Page.removeScriptToEvaluateOnNewDocument" => {
                        assert!(
                            registered.remove(request["params"]["identifier"].as_str().unwrap())
                        );
                        json!({})
                    }
                    "Runtime.evaluate" if expression == PROBE => {
                        json!({"result":{"value":{"codex":true,"active":generation.is_some(),"revision":generation,"excluded":false}}})
                    }
                    "Runtime.evaluate" if expression == payload::CLEANUP => {
                        json!({"result":{"value":true}})
                    }
                    "Runtime.evaluate" => {
                        generation = Some(expression.to_owned());
                        executions.push(expression.to_owned());
                        json!({"result":{"value":{"installed":true,"revision":generation}}})
                    }
                    _ => json!({}),
                };
                socket
                    .send(Message::Text(
                        json!({"id":request["id"],"result":result})
                            .to_string()
                            .into(),
                    ))
                    .unwrap();
                if expression == payload::CLEANUP {
                    break;
                }
            }
            assert!(registered.is_empty());
            (registrations, executions)
        });
        let stream = TcpStream::connect(address).unwrap();
        let (socket, _) =
            tungstenite::client(format!("ws://{address}/devtools/page/test"), stream).unwrap();
        let mut session = Session {
            port: address.port(),
            socket,
            next_id: 0,
            script_id: None,
            effects_script_id: None,
            effects_source: None,
            applied: false,
            first_seen: Instant::now(),
            url: format!("ws://{address}/devtools/page/test"),
            broken: false,
            failure: None,
            revision: 0,
            generation: None,
            control: None,
            #[cfg(any(windows, target_os = "macos"))]
            web_frame: 0,
        };
        assert!(session.apply("first-theme", 1, None).unwrap());
        assert!(session.apply("first-theme", 1, None).unwrap());
        assert!(session.apply("second-theme", 2, None).unwrap());
        session.clear().unwrap();
        let (registrations, executions) = server.join().unwrap();
        assert_eq!(registrations, 2);
        assert_eq!(executions, ["first-theme", "second-theme"]);
    }

    #[test]
    fn effects_register_small_overrides_and_only_reapply_if_the_renderer_was_lost() {
        use std::{net::TcpListener, thread};
        for lost_renderer in [false, true] {
            for switch_theme in [false, true] {
                let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
                let address = listener.local_addr().unwrap();
                let server = thread::spawn(move || {
                    let (stream, _) = listener.accept().unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut socket = tungstenite::accept(stream).unwrap();
                    let mut generation = None;
                    let mut registered = HashMap::new();
                    let mut registrations = Vec::new();
                    let mut executions = Vec::new();
                    loop {
                        let Message::Text(message) = socket.read().unwrap() else {
                            panic!("expected request")
                        };
                        let request: Value = serde_json::from_str(&message).unwrap();
                        let expression = request["params"]["expression"].as_str().unwrap_or("");
                        let result = match request["method"].as_str().unwrap() {
                            "Page.addScriptToEvaluateOnNewDocument" => {
                                let source =
                                    request["params"]["source"].as_str().unwrap().to_owned();
                                registrations.push(source.clone());
                                let id = format!("script-{}", registrations.len());
                                registered.insert(id.clone(), source);
                                assert!(
                                    registered.len() <= 2,
                                    "Retain at most a base payload and one small override"
                                );
                                json!({"identifier": id})
                            }
                            "Page.removeScriptToEvaluateOnNewDocument" => {
                                assert!(
                                    registered
                                        .remove(request["params"]["identifier"].as_str().unwrap())
                                        .is_some()
                                );
                                json!({})
                            }
                            "Runtime.evaluate" if expression == PROBE => {
                                json!({"result": {"value": {"codex": true, "active": generation.is_some(), "revision": generation}}})
                            }
                            "Runtime.evaluate" => {
                                let value = match expression {
                                    "theme-one" | "theme-latest" | "theme-two" => {
                                        executions.push(expression.to_owned());
                                        generation = Some(if expression == "theme-two" {
                                            "second"
                                        } else {
                                            "first"
                                        });
                                        json!({"installed": true, "revision": generation})
                                    }
                                    "effects-one" | "effects-two" => {
                                        executions.push(expression.to_owned());
                                        if lost_renderer && expression == "effects-one" {
                                            generation = None;
                                        }
                                        json!(generation.is_some())
                                    }
                                    _ => json!(true),
                                };
                                json!({"result": {"value": value}})
                            }
                            _ => json!({}),
                        };
                        socket
                            .send(Message::Text(
                                json!({"id": request["id"], "result": result})
                                    .to_string()
                                    .into(),
                            ))
                            .unwrap();
                        if expression == payload::CLEANUP {
                            break;
                        }
                    }
                    assert!(
                        registered.is_empty(),
                        "Off removes both base and override registrations"
                    );
                    (registrations, executions)
                });
                let stream = TcpStream::connect(address).unwrap();
                let (socket, _) =
                    tungstenite::client(format!("ws://{address}/devtools/page/test"), stream)
                        .unwrap();
                let mut session = Session {
                    port: address.port(),
                    socket,
                    next_id: 0,
                    script_id: None,
                    effects_script_id: None,
                    effects_source: None,
                    applied: false,
                    first_seen: Instant::now(),
                    url: format!("ws://{address}/devtools/page/test"),
                    broken: false,
                    failure: None,
                    revision: 0,
                    generation: None,
                    control: None,
                    #[cfg(any(windows, target_os = "macos"))]
                    web_frame: 0,
                };
                assert!(session.apply("theme-one", 1, None).unwrap());
                assert!(
                    session
                        .apply("theme-latest", 1, Some("effects-one"))
                        .unwrap()
                );
                assert!(
                    session
                        .apply("theme-latest", 1, Some("effects-one"))
                        .unwrap()
                );
                assert!(
                    session
                        .apply("theme-latest", 1, Some("effects-two"))
                        .unwrap()
                );
                if switch_theme {
                    assert!(session.apply("theme-two", 2, None).unwrap());
                }
                session.clear().unwrap();
                let (registrations, executions) = server.join().unwrap();
                let mut expected = vec!["theme-one", "effects-one"];
                if lost_renderer {
                    expected.push("theme-latest");
                }
                expected.push("effects-two");
                if switch_theme {
                    expected.push("theme-two");
                }
                assert_eq!(executions, expected);
                assert_eq!(
                    &registrations[..3],
                    ["theme-one", "effects-one", "effects-two"]
                );
                assert_eq!(registrations.len(), if switch_theme { 4 } else { 3 });
            }
        }
    }

    #[test]
    fn video_transport_can_stage_a_local_path_or_send_chunks_and_cleans_up_on_error() {
        use std::{fs, net::TcpListener, thread};

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("测试 video.mp4");
        fs::write(&path, b"test video").unwrap();
        let path = fs::canonicalize(path).unwrap();
        let video = VideoSource::new(&path).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let cases = [
            (VIDEO_PLAYBACK, false, true, false),
            (VideoPlayback::DirectFile, false, false, false),
            (VideoPlayback::DirectFile, true, true, false),
            (VideoPlayback::ChunkedCdp, false, true, false),
            (VideoPlayback::DirectFile, false, true, true),
        ];
        let control = super::super::VideoApply::default();
        let server_control = control.clone();
        let size = video.size();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let mut reply = |method: &str, result: Value, cancel: bool| -> Value {
                let Message::Text(request) = socket.read().unwrap() else {
                    panic!("expected CDP request");
                };
                let request: Value = serde_json::from_str(&request).unwrap();
                assert_eq!(request["method"], method);
                if cancel {
                    server_control.cancel();
                }
                socket
                    .send(Message::Text(
                        json!({"id": request["id"], "result": result})
                            .to_string()
                            .into(),
                    ))
                    .unwrap();
                request["params"].clone()
            };
            for (mode, reuse, success, cancel) in cases {
                let prep = reply("Runtime.evaluate", json!({"result":{"value":reuse}}), false);
                assert!(
                    prep["expression"]
                        .as_str()
                        .unwrap()
                        .contains("previousBlob")
                );
                if reuse {
                    continue;
                }
                match mode {
                    VideoPlayback::DirectFile => {
                        let input = reply(
                            "Runtime.evaluate",
                            json!({"result":{"objectId":"input-1"}}),
                            false,
                        );
                        assert_eq!(input["expression"], video_transfer::FILE_INPUT);
                        let select = reply("DOM.setFileInputFiles", json!({}), false);
                        assert_eq!(select, json!({"objectId":"input-1", "files":[path]}));
                        let stage = reply(
                            "Runtime.callFunctionOn",
                            json!({"result":{"value":success}}),
                            false,
                        );
                        assert_eq!(stage["objectId"], "input-1");
                        assert_eq!(stage["functionDeclaration"], video_transfer::STAGE_FILE);
                        assert_eq!(stage["arguments"], json!([{"value":size}]));
                        let released = reply("Runtime.releaseObjectGroup", json!({}), cancel);
                        assert_eq!(released["objectGroup"], input["objectGroup"]);
                    }
                    VideoPlayback::ChunkedCdp => {
                        assert!(prep["expression"].as_str().unwrap().contains("chunks: []"));
                        let chunk =
                            reply("Runtime.evaluate", json!({"result":{"value":true}}), false);
                        assert!(chunk["expression"].as_str().unwrap().contains("atob("));
                        let assemble =
                            reply("Runtime.evaluate", json!({"result":{"value":true}}), false);
                        assert!(
                            assemble["expression"]
                                .as_str()
                                .unwrap()
                                .contains("new Blob(transfer.chunks")
                        );
                    }
                }
                if !success || cancel {
                    let cleanup =
                        reply("Runtime.evaluate", json!({"result":{"value":true}}), false);
                    assert_eq!(cleanup["expression"], video_transfer::CLEAR);
                }
            }
        });
        let stream = TcpStream::connect(address).unwrap();
        let url = format!("ws://{address}/devtools/page/test");
        let (socket, _) = tungstenite::client(&url, stream).unwrap();
        let mut session = Session {
            port: address.port(),
            socket,
            next_id: 0,
            script_id: None,
            effects_script_id: None,
            effects_source: None,
            applied: false,
            first_seen: Instant::now(),
            url,
            broken: false,
            failure: None,
            revision: 0,
            generation: None,
            control: None,
            #[cfg(any(windows, target_os = "macos"))]
            web_frame: 0,
        };
        for (mode, _, success, cancel) in cases {
            if cancel {
                session.control = Some(control.clone());
            }
            let result = session.stage_video(&video, mode);
            if cancel {
                assert!(
                    result
                        .unwrap_err()
                        .is::<super::super::VideoApplyCancelled>()
                );
            } else {
                assert_eq!(result.is_ok(), success);
            }
        }
        server.join().unwrap();
    }

    #[test]
    fn cancelling_a_pending_evaluation_aborts_and_drains_it_before_socket_reuse() {
        use std::{net::TcpListener, thread};
        let control = super::super::VideoApply::default();
        let remote_control = control.clone();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let request = |socket: &mut WebSocket<TcpStream>| -> Value {
                let Message::Text(text) = socket.read().unwrap() else {
                    panic!("expected CDP request")
                };
                serde_json::from_str(&text).unwrap()
            };
            let pending = request(&mut socket);
            remote_control.cancel();
            let cancel = request(&mut socket);
            assert_eq!(
                cancel["params"]["expression"],
                super::super::video_apply::CANCEL
            );
            // Acknowledgements can arrive out of order.
            socket
                .send(Message::Text(
                    json!({"id":cancel["id"],"result":{"result":{"value":false}}})
                        .to_string()
                        .into(),
                ))
                .unwrap();
            socket
                .send(Message::Text(
                    json!({"id":pending["id"],"result":{"exceptionDetails":{"text":"cancelled"}}})
                        .to_string()
                        .into(),
                ))
                .unwrap();
            let next = request(&mut socket);
            assert_eq!(next["params"]["expression"], "after_cancel");
            socket
                .send(Message::Text(
                    json!({"id":next["id"],"result":{"result":{"value":true}}})
                        .to_string()
                        .into(),
                ))
                .unwrap();
        });
        let stream = TcpStream::connect(address).unwrap();
        let (socket, _) =
            tungstenite::client(format!("ws://{address}/devtools/page/test"), stream).unwrap();
        let mut session = Session {
            port: address.port(),
            socket,
            next_id: 0,
            script_id: None,
            applied: false,
            effects_script_id: None,
            effects_source: None,
            first_seen: Instant::now(),
            url: format!("ws://{address}/devtools/page/test"),
            broken: false,
            failure: None,
            revision: 0,
            generation: None,
            control: Some(control),
            #[cfg(any(windows, target_os = "macos"))]
            web_frame: 0,
        };
        let started = Instant::now();
        assert!(
            session
                .evaluate("await_video_decode")
                .unwrap_err()
                .is::<super::super::VideoApplyCancelled>()
        );
        assert!(started.elapsed() < Duration::from_secs(3));
        session.control = None;
        assert_eq!(session.evaluate("after_cancel").unwrap(), json!(true));
        server.join().unwrap();
    }

    #[test]
    #[ignore = "requires a running Codex debugging endpoint and CODEX_SWITCH_LIVE_THEME"]
    fn live_codex_payload_compiles() -> Result<()> {
        let (port, version) = discover(None)?.context("Codex debugging endpoint not found")?;
        eprintln!("Browser: {}", version["Browser"]);
        let targets = get_json(port, "/json/list")?;
        let target = targets
            .as_array()
            .unwrap()
            .iter()
            .find(|target| {
                target["type"] == "page"
                    && target["url"].as_str().is_some_and(|url| {
                        url.starts_with("app://") && !url.contains("avatar-overlay")
                    })
            })
            .context("Codex 主页面不存在")?;
        let mut session = Session::connect(target["webSocketDebuggerUrl"].as_str().unwrap(), port)?;
        eprintln!("Probe: {}", session.evaluate(PROBE)?);
        let directory = std::env::var_os("CODEX_SWITCH_LIVE_THEME")
            .context("missing CODEX_SWITCH_LIVE_THEME")?;
        let script = payload::build(std::path::Path::new(&directory), None)?;
        session.call("Runtime.enable", json!({}))?;
        let result = session.call("Runtime.compileScript", json!({"expression":script,"sourceURL":"codex-switch-theme-check.js","persistScript":false}))?;
        ensure!(
            result.get("exceptionDetails").is_none(),
            "主题脚本编译失败：{result}"
        );
        Ok(())
    }

    #[test]
    #[ignore = "temporarily switches themes in a running Codex; requires themes initially off and CODEX_SWITCH_LIVE_THEME"]
    fn live_theme_switch_transparency_and_off_without_restart() -> Result<()> {
        use super::super::ThemeService;
        use std::{fs, path::Path};
        let (port, version) = discover(None)?.context("Codex debugging endpoint not found")?;
        let browser = version["webSocketDebuggerUrl"].clone();
        let targets = get_json(port, "/json/list")?;
        let target = targets
            .as_array()
            .unwrap()
            .iter()
            .find(|target| {
                target["type"] == "page"
                    && target["url"].as_str().is_some_and(|url| {
                        url.starts_with("app://") && !url.contains("avatar-overlay")
                    })
            })
            .context("Codex 主页面不存在")?;
        let mut observer =
            Session::connect(target["webSocketDebuggerUrl"].as_str().unwrap(), port)?;
        ensure!(
            observer.evaluate(PROBE)?["active"] != true,
            "实测前需要关闭主题，以便测试后恢复原状"
        );
        let directory = std::env::var_os("CODEX_SWITCH_LIVE_THEME")
            .context("missing CODEX_SWITCH_LIVE_THEME")?;
        let directory = Path::new(&directory);
        let root = directory.parent().unwrap().to_str().unwrap();
        let temp = tempfile::tempdir()?;
        let fixture = temp.path().join("theme");
        fs::create_dir(&fixture)?;
        fs::write(
            fixture.join("background.png"),
            include_bytes!("../../../../assets/icon.png"),
        )?;
        fs::write(
            fixture.join("theme.json"),
            r#"{"name":"Codex Switch runtime test","image":"background.png","appearance":"auto"}"#,
        )?;
        let service = ThemeService::new(temp.path().join("state.json"));
        let workflow = (|| -> Result<()> {
            let started = Instant::now();
            eprintln!(
                "Apply existing theme: {}",
                service.select(root, Some(directory.to_string_lossy().into_owned()))?
            );
            let thread = service
                .inner
                .lock()
                .unwrap()
                .worker
                .as_ref()
                .unwrap()
                .thread
                .as_ref()
                .unwrap()
                .thread()
                .id();
            let first = observer.evaluate(PROBE)?;
            ensure!(first["active"] == true, "原主题未生效");
            eprintln!("First apply completed in {:?}", started.elapsed());
            let started = Instant::now();
            eprintln!(
                "Hot switch: {}",
                service.select(
                    temp.path().to_str().unwrap(),
                    Some(fixture.to_string_lossy().into_owned())
                )?
            );
            let second = observer.evaluate(PROBE)?;
            ensure!(
                second["active"] == true && first["revision"] != second["revision"],
                "热切换未更新主题"
            );
            eprintln!("Hot switch completed in {:?}", started.elapsed());
            eprintln!("Transparency: {}", service.set_effects(67, 100, true)?);
            let alpha = observer.evaluate(
                "document.documentElement.style.getPropertyValue('--ds-user-surface-alpha')",
            )?;
            ensure!(alpha == "0.33", "透明度未生效：{alpha}");
            ensure!(
                service
                    .inner
                    .lock()
                    .unwrap()
                    .worker
                    .as_ref()
                    .unwrap()
                    .thread
                    .as_ref()
                    .unwrap()
                    .thread()
                    .id()
                    == thread,
                "切换时不应重建主题线程"
            );
            eprintln!(
                "Off: {}",
                service.select(temp.path().to_str().unwrap(), None)?
            );
            ensure!(
                observer.evaluate(PROBE)?["active"] == false,
                "关闭主题后仍有样式"
            );
            ensure!(
                service.inner.lock().unwrap().worker.is_none(),
                "关闭主题后仍有后台线程"
            );
            let clean = observer.evaluate("({skin:document.documentElement.hasAttribute('data-dream-skin'),alpha:document.documentElement.style.getPropertyValue('--ds-user-surface-alpha'),state:!!window.__CODEX_DREAM_SKIN_STATE__})")?;
            ensure!(
                clean["skin"] == false && clean["alpha"] == "" && clean["state"] == false,
                "主题未完整清理：{clean}"
            );
            eprintln!(
                "Re-enable: {}",
                service.select(root, Some(directory.to_string_lossy().into_owned()))?
            );
            ensure!(
                observer.evaluate(PROBE)?["active"] == true,
                "关闭后无法重新开启主题"
            );
            service.set_effects(67, 100, true)?;
            let saved = fs::read(temp.path().join("state.json"))?;
            service.shutdown()?;
            ensure!(
                observer.evaluate(PROBE)?["active"] == true,
                "退出工具后主题未保留"
            );
            ensure!(
                service.inner.lock().unwrap().worker.is_none(),
                "退出工具后主题线程未停止"
            );
            ensure!(
                fs::read(temp.path().join("state.json"))? == saved,
                "退出工具修改了已保存的主题设置"
            );
            let restored = ThemeService::new(temp.path().join("state.json"));
            let snapshot = restored.snapshot(root)?;
            ensure!(
                snapshot.selected.as_deref() == directory.to_str()
                    && snapshot.transparency == 67
                    && matches!(snapshot.status, ThemeStatus::Applied(_)),
                "重新打开工具后未恢复主题和透明度"
            );
            let alpha = observer.evaluate(
                "document.documentElement.style.getPropertyValue('--ds-user-surface-alpha')",
            )?;
            ensure!(alpha == "0.33", "重新打开后透明度未生效：{alpha}");
            restored.select(root, None)?;
            service.select(root, None)?;
            ensure!(
                get_json(port, "/json/version")?["webSocketDebuggerUrl"] == browser,
                "测试期间 Codex 被重启"
            );
            Ok(())
        })();
        let cleanup = service.select(root, None);
        let renderer_cleanup = observer.evaluate(payload::CLEANUP);
        workflow?;
        cleanup?;
        renderer_cleanup?;
        ensure!(
            observer.evaluate(PROBE)?["active"] == false,
            "测试完成后未恢复无主题状态"
        );
        Ok(())
    }
    /// A mock Codex page: `ready` decides whether the probe reports the main surface.
    fn mock_window(ready: bool) -> (std::thread::JoinHandle<()>, std::net::SocketAddr) {
        use std::{net::TcpListener, thread};
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let mut generation = None;
            loop {
                let message = match socket.read() {
                    Ok(message) => message,
                    Err(_) => break,
                };
                let Message::Text(message) = message else {
                    continue;
                };
                let request: Value = serde_json::from_str(&message).unwrap();
                let expression = request["params"]["expression"].as_str().unwrap_or("");
                let result = match request["method"].as_str().unwrap() {
                    "Page.addScriptToEvaluateOnNewDocument" => {
                        json!({"identifier": "future-script"})
                    }
                    "Page.removeScriptToEvaluateOnNewDocument" => json!({}),
                    "Runtime.evaluate" if expression == PROBE => json!({"result": {"value": {
                        "codex": ready, "active": generation.is_some(), "revision": generation, "excluded": false
                    }}}),
                    "Runtime.evaluate" => {
                        generation = Some("revision-1".to_owned());
                        json!({"result": {"value": {"installed": true, "revision": "revision-1"}}})
                    }
                    _ => json!({}),
                };
                if socket
                    .send(Message::Text(
                        json!({"id": request["id"], "result": result})
                            .to_string()
                            .into(),
                    ))
                    .is_err()
                {
                    break;
                }
            }
        });
        (server, address)
    }

    fn connected_session(address: std::net::SocketAddr, id: &str, age: Duration) -> Session {
        let stream = TcpStream::connect(address).unwrap();
        let url = format!("ws://{address}/devtools/page/{id}");
        let (socket, _) = tungstenite::client(&url, stream).unwrap();
        Session {
            port: address.port(),
            socket,
            next_id: 0,
            script_id: None,
            effects_script_id: None,
            effects_source: None,
            applied: false,
            first_seen: Instant::now() - age,
            url,
            broken: false,
            failure: None,
            revision: 0,
            generation: None,
            control: None,
            #[cfg(any(windows, target_os = "macos"))]
            web_frame: 0,
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn live_detach_sends_cleanup_to_all_windows_even_when_none_reply() {
        use std::{net::TcpListener, thread};

        let mut runtime = Runtime::new();
        let mut servers = Vec::new();
        for window in ["main", "second", "third"] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let address = listener.local_addr().unwrap();
            servers.push(thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut socket = tungstenite::accept(stream).unwrap();
                let mut requests = Vec::new();
                while let Ok(Message::Text(text)) = socket.read() {
                    requests.push(serde_json::from_str::<Value>(&text).unwrap());
                }
                requests
            }));
            let mut session = connected_session(address, window, Duration::ZERO);
            session.script_id = Some("theme".into());
            session.effects_script_id = Some("effects".into());
            runtime.sessions.insert(window.into(), session);
        }
        let start = Instant::now();
        runtime.detach(
            Some(super::super::web_wallpaper::SCRIPT_PREFIX),
            start + super::super::DETACH_TIMEOUT,
        );
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(600),
            "cleanup took {elapsed:?}"
        );
        for server in servers {
            let requests = server.join().unwrap();
            assert_eq!(requests.len(), 3);
            for (request, id) in requests.iter().zip(["effects", "theme"]) {
                assert_eq!(
                    request["method"],
                    "Page.removeScriptToEvaluateOnNewDocument"
                );
                assert_eq!(request["params"]["identifier"], id);
            }
            assert_eq!(requests[2]["method"], "Runtime.evaluate");
            assert_eq!(requests[2]["params"]["expression"], payload::CLEANUP);
        }
    }

    #[test]
    fn an_unknown_window_is_a_partial_success_while_popouts_are_skipped() {
        let (main_server, main_address) = mock_window(true);
        let (detached_server, detached_address) = mock_window(false);
        let mut runtime = Runtime::new();
        runtime.sessions.insert(
            "main".into(),
            connected_session(main_address, "main", Duration::ZERO),
        );
        runtime.sessions.insert(
            "detached".into(),
            connected_session(detached_address, "detached", READINESS_GRACE * 2),
        );
        let targets = json!([
            {"id": "main", "type": "page", "url": "app://-/index.html"},
            // A real pop-out window has no session: it is skipped entirely.
            {"id": "popout", "type": "page", "url": "app://-/detached-window.html?initialRoute=%2Fdetached-window"},
            {"id": "detached", "type": "page", "url": "app://-/other-surface.html"}
        ]);
        let targets = targets.as_array().unwrap();
        let status = runtime
            .apply_targets(targets, 0, "theme-script", None)
            .unwrap();
        assert_eq!(
            status,
            ThemeStatus::PartiallyApplied {
                windows: 1,
                failed: vec!["app://-/other-surface.html".into()],
            }
        );
        assert!(runtime.sessions["main"].applied);
        assert!(!runtime.sessions["detached"].applied);
        // Without the themed main window the same detached page is an error.
        runtime.sessions.remove("main");
        let error = runtime
            .apply_targets(targets, 0, "theme-script", None)
            .unwrap_err();
        assert!(
            error.to_string().contains(crate::tr!(
                "cdp.the_debugging_connection_is_ready_but_the_main_codex"
            )),
            "{error:#}"
        );
        drop(runtime);
        main_server.join().unwrap();
        detached_server.join().unwrap();
    }

    #[test]
    fn websocket_never_connects_to_a_theme_provided_host() {
        assert!(valid_ws(
            &format!("ws://127.0.0.1:{DEBUG_PORT}/devtools/page/ABC-123"),
            DEBUG_PORT,
            "page"
        ));
        assert!(valid_ws(
            "ws://127.0.0.1:9335/devtools/page/ABC-123",
            9335,
            "page"
        ));
        for url in [
            "ws://example.com:9347/devtools/page/a",
            "ws://127.0.0.1:80/devtools/page/a",
            "ws://127.0.0.1:9347/devtools/page/../browser/a",
            "ws://127.0.0.1:9347/devtools/page/a?host=evil",
        ] {
            assert!(!valid_ws(url, DEBUG_PORT, "page"), "{url}");
        }
        assert!(!valid_ws(
            "ws://127.0.0.1:9335/devtools/page/ABC-123",
            DEBUG_PORT,
            "page"
        ));
    }

    #[test]
    fn cdp_reports_renderer_exceptions_and_removes_future_injection_on_disable() {
        use std::{net::TcpListener, thread};
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let mut methods = Vec::new();
            for _ in 0..5 {
                let Message::Text(message) = socket.read().unwrap() else {
                    panic!("expected CDP request")
                };
                let request: Value = serde_json::from_str(&message).unwrap();
                let method = request["method"].as_str().unwrap();
                methods.push(method.to_owned());
                let result = match method {
                    "Page.addScriptToEvaluateOnNewDocument" => {
                        json!({"identifier":"future-script"})
                    }
                    "Runtime.evaluate" if request["params"]["expression"] == "broken()" => {
                        json!({"exceptionDetails":{"exception":{"description":"Error: image decode failed"}}})
                    }
                    _ => json!({"result":{"value":true}}),
                };
                // Unsolicited events must not be confused with command replies.
                socket
                    .send(Message::Text(
                        json!({"method":"Page.loadEventFired","params":{}})
                            .to_string()
                            .into(),
                    ))
                    .unwrap();
                socket
                    .send(Message::Text(
                        json!({"id":request["id"],"result":result})
                            .to_string()
                            .into(),
                    ))
                    .unwrap();
            }
            methods
        });
        let stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (socket, _) =
            tungstenite::client(format!("ws://{address}/devtools/page/test"), stream).unwrap();
        let mut session = Session {
            port: address.port(),
            socket,
            next_id: 0,
            script_id: None,
            effects_script_id: None,
            effects_source: None,
            applied: false,
            first_seen: Instant::now(),
            url: format!("ws://{address}/devtools/page/test"),
            broken: false,
            failure: None,
            revision: 0,
            generation: None,
            control: None,
            #[cfg(any(windows, target_os = "macos"))]
            web_frame: 0,
        };
        session.install("test script").unwrap();
        assert!(
            session
                .evaluate("broken()")
                .unwrap_err()
                .to_string()
                .contains("image decode failed")
        );
        session.clear().unwrap();
        assert_eq!(
            server.join().unwrap(),
            vec![
                "Page.enable",
                "Page.addScriptToEvaluateOnNewDocument",
                "Runtime.evaluate",
                "Page.removeScriptToEvaluateOnNewDocument",
                "Runtime.evaluate"
            ]
        );
    }
}
