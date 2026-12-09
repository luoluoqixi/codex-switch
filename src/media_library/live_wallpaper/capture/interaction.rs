use super::*;
use windows::Win32::{
    Media::Audio::{
        DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
        ISimpleAudioVolume, MMDeviceEnumerator, eRender,
    },
    System::Com::{CLSCTX_ALL, CoCreateInstance},
};

pub(super) struct AudioOutput {
    environment: ICoreWebView2Environment8,
    webview: ICoreWebView2_8,
    browser_pid: u32,
    devices: Option<IMMDeviceEnumerator>,
    previous: Audio,
    next_scan: Instant,
    fast_scan_until: Instant,
    applied_sessions: usize,
}

impl AudioOutput {
    pub fn new(env: &ICoreWebView2Environment, core: &ICoreWebView2) -> Result<Self> {
        let mut browser_pid = 0;
        unsafe {
            core.BrowserProcessId(&mut browser_pid)?;
        }
        ensure!(browser_pid != 0, "Web wallpaper audio process unavailable");
        let now = Instant::now();
        Ok(Self {
            environment: env.cast()?,
            webview: core.cast()?,
            browser_pid,
            devices: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok(),
            previous: Audio::default(),
            next_scan: now,
            fast_scan_until: now,
            applied_sessions: 0,
        })
    }

    pub fn update(&mut self, audio: Audio) -> Result<()> {
        let now = Instant::now();
        let changed = audio != self.previous;
        let is_silent = |audio: Audio| audio.muted || audio.volume == 0;
        let was_silent = is_silent(self.previous);
        let silent = is_silent(audio);
        if !silent && (was_silent || audio.volume != self.previous.volume) {
            // Fast-poll WASAPI briefly after unmute or volume changes so newly
            // created Chromium audio sessions are clamped before an audible burst.
            self.fast_scan_until = now + Duration::from_secs(3);
            self.applied_sessions = 0;
        }
        if !silent && (changed || now >= self.next_scan) {
            self.applied_sessions = self.apply_volume(audio.volume);
            let interval = if now < self.fast_scan_until || self.applied_sessions == 0 {
                Duration::from_millis(8)
            } else {
                Duration::from_millis(250)
            };
            self.next_scan = now + interval;
        }
        if silent != was_silent {
            unsafe {
                self.webview.SetIsMuted(silent)?;
            }
            if !silent {
                // Re-scan immediately on the next tick once unmuted so any
                // lazily-created WASAPI session gets clamped right away.
                self.next_scan = now;
            }
        }
        self.previous = audio;
        Ok(())
    }

    fn apply_volume(&self, volume: u8) -> usize {
        let target = f32::from(volume.min(100)) / 100.;
        let mut matched = 0usize;
        self.visit_sessions(|session| unsafe {
            matched += 1;
            if let Ok(volume) = session.cast::<ISimpleAudioVolume>()
                && volume
                    .GetMasterVolume()
                    .is_ok_and(|level| (level - target).abs() > 0.001)
            {
                let _ = volume.SetMasterVolume(target, std::ptr::null());
            }
        });
        matched
    }

    #[cfg(test)]
    pub fn audible_peak(&self) -> f32 {
        use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
        let mut peak = 0.0_f32;
        self.visit_sessions(|session| unsafe {
            if let Ok(volume) = session.cast::<ISimpleAudioVolume>()
                && volume.GetMute().is_ok_and(|muted| !muted.as_bool())
                && let Ok(level) = volume.GetMasterVolume()
                && let Ok(meter) = session.cast::<IAudioMeterInformation>()
                && let Ok(signal) = meter.GetPeakValue()
            {
                peak = peak.max(level * signal);
            }
        });
        peak
    }

    fn visit_sessions(&self, mut visit: impl FnMut(&IAudioSessionControl2)) {
        let Some(devices) = &self.devices else { return };
        unsafe {
            // The controller owns a unique temporary profile. Ignore shared or
            // unrelated sessions, including the wallpaper host and Codex itself.
            let mut pids = vec![self.browser_pid];
            if let Ok(processes) = self.environment.GetProcessInfos() {
                let mut count = 0;
                let _ = processes.Count(&mut count);
                for i in 0..count {
                    let Ok(process) = processes.GetValueAtIndex(i) else {
                        continue;
                    };
                    let mut pid = 0;
                    if process.ProcessId(&mut pid).is_ok() && pid > 0 {
                        pids.push(pid as u32);
                    }
                }
            }
            let Ok(outputs) = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
                return;
            };
            for i in 0..outputs.GetCount().unwrap_or_default() {
                let Ok(output) = outputs.Item(i) else {
                    continue;
                };
                let Ok(manager) = output.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                    continue;
                };
                let Ok(sessions) = manager.GetSessionEnumerator() else {
                    continue;
                };
                for j in 0..sessions.GetCount().unwrap_or_default() {
                    let Ok(session) = sessions.GetSession(j) else {
                        continue;
                    };
                    let Ok(control) = session.cast::<IAudioSessionControl2>() else {
                        continue;
                    };
                    let mut pid = 0;
                    let status = (control.vtable().GetProcessId)(control.as_raw(), &mut pid);
                    if status == windows::Win32::Foundation::S_OK && pids.contains(&pid) {
                        visit(&control);
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Pointer {
    buttons: u8,
    x: f64,
    y: f64,
}

const BUTTONS: [(&str, u8); 3] = [("left", 1), ("middle", 4), ("right", 2)];

impl Pointer {
    pub fn dispatch(
        &mut self,
        core: &ICoreWebView2,
        event: &Value,
        (width, height): (u32, u32),
    ) -> Result<()> {
        match event["type"].as_str() {
            Some("reset") => {
                self.move_to(core, -1., -1.)?;
                for (name, mask) in BUTTONS {
                    if self.buttons & mask != 0 {
                        self.buttons &= !mask;
                        self.send(core, "mouseReleased", name, 1)?;
                    }
                }
            }
            Some(typ @ ("move" | "down" | "up")) => {
                let coordinate = |key: &str, size: u32| {
                    event[key]
                        .as_f64()
                        .filter(|value| *value >= 0. && *value <= 1.)
                        .map_or(-1., |value| {
                            (value * f64::from(size)).min(f64::from(size) - 0.001)
                        })
                };
                let x = coordinate("x", width);
                let y = coordinate("y", height);
                if typ == "move" {
                    return self.move_to(core, x, y);
                }
                let Some(&(name, mask)) = event["button"]
                    .as_u64()
                    .and_then(|i| BUTTONS.get(i as usize))
                else {
                    return Ok(());
                };
                let clicks = event["clicks"].as_u64().unwrap_or(1).clamp(1, 3);
                if typ == "down" && x >= 0. && y >= 0. && self.buttons & mask == 0 {
                    self.move_to(core, x, y)?;
                    self.buttons |= mask;
                    self.send(core, "mousePressed", name, clicks)?;
                } else if typ == "up" && self.buttons & mask != 0 {
                    self.move_to(core, x, y)?;
                    self.buttons &= !mask;
                    self.send(core, "mouseReleased", name, clicks)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn move_to(&mut self, core: &ICoreWebView2, x: f64, y: f64) -> Result<()> {
        self.x = x;
        self.y = y;
        self.send(core, "mouseMoved", "none", 0)
    }

    fn send(&self, core: &ICoreWebView2, typ: &str, button: &str, clicks: u64) -> Result<()> {
        let parameters = json!({"type": typ, "x": self.x, "y": self.y,
            "button": button, "buttons": self.buttons, "clickCount": clicks});
        unsafe {
            core.CallDevToolsProtocolMethod(
                w!("Input.dispatchMouseEvent"),
                &HSTRING::from(parameters.to_string()),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
            )?;
        }
        Ok(())
    }
}
