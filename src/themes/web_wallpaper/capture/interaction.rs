use super::*;
use windows::Win32::{
    Media::Audio::{
        DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
        ISimpleAudioVolume, MMDeviceEnumerator, eRender,
    },
    System::Com::{CLSCTX_ALL, CoCreateInstance},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::themes) struct Audio {
    pub muted: bool,
    pub volume: u8,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            muted: true,
            volume: 100,
        }
    }
}

pub(super) struct AudioOutput {
    environment: ICoreWebView2Environment8,
    webview: ICoreWebView2_8,
    browser_pid: u32,
    devices: Option<IMMDeviceEnumerator>,
    previous: Audio,
    next_scan: Instant,
}

impl AudioOutput {
    pub fn new(env: &ICoreWebView2Environment, core: &ICoreWebView2) -> Result<Self> {
        let mut browser_pid = 0;
        unsafe {
            core.BrowserProcessId(&mut browser_pid)?;
        }
        ensure!(browser_pid != 0, "Web wallpaper audio process unavailable");
        Ok(Self {
            environment: env.cast()?,
            webview: core.cast()?,
            browser_pid,
            devices: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok(),
            previous: Audio::default(),
            next_scan: Instant::now(),
        })
    }

    pub fn update(&mut self, audio: Audio) -> Result<()> {
        let now = Instant::now();
        let changed = audio != self.previous;
        let is_silent = |audio: Audio| audio.muted || audio.volume == 0;
        if !is_silent(audio) && (changed || now >= self.next_scan) {
            self.apply_volume(audio.volume);
            // Sessions can be created by the wallpaper after navigation or a click.
            self.next_scan = now + Duration::from_millis(250);
        }
        if is_silent(audio) != is_silent(self.previous) {
            unsafe {
                self.webview.SetIsMuted(is_silent(audio))?;
            }
        }
        self.previous = audio;
        Ok(())
    }

    fn apply_volume(&self, volume: u8) {
        let Some(devices) = &self.devices else { return };
        let target = f32::from(volume.min(100)) / 100.;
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
                    if status == windows::Win32::Foundation::S_OK
                        && pids.contains(&pid)
                        && let Ok(volume) = session.cast::<ISimpleAudioVolume>()
                        && volume
                            .GetMasterVolume()
                            .is_ok_and(|level| (level - target).abs() > 0.001)
                    {
                        let _ = volume.SetMasterVolume(target, std::ptr::null());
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
    pub fn dispatch(&mut self, core: &ICoreWebView2, event: &Value) -> Result<()> {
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
                let coordinate = |key: &str, size: i32| {
                    event[key]
                        .as_f64()
                        .filter(|value| *value >= 0. && *value <= 1.)
                        .map_or(-1., |value| {
                            (value * f64::from(size)).min(f64::from(size) - 0.001)
                        })
                };
                let x = coordinate("x", WIDTH);
                let y = coordinate("y", HEIGHT);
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
