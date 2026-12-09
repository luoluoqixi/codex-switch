use super::{
    Audio, LiveWallpaperKind,
    preview::{Page, Preview},
    stage_player,
};
use crate::media_library::quality::CaptureQuality;
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::{
    ffi::{CString, c_char, c_void},
    path::PathBuf,
    ptr::NonNull,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

unsafe extern "C" {
    fn codex_wallpaper_open(
        player: *const c_char,
        project: *const c_char,
        url: *const c_char,
        clock: *const c_char,
        width: u32,
        height: u32,
        fps: u32,
        jpeg_quality: u8,
        context: *mut c_void,
        event: extern "C" fn(*mut c_void, bool, *const u8, usize),
        release: extern "C" fn(*mut c_void),
    ) -> *mut c_void;
    fn codex_wallpaper_configure(handle: *mut c_void, paused: bool, volume: f64);
    fn codex_wallpaper_input(handle: *mut c_void, events: *const c_char);
    fn codex_wallpaper_close(handle: *mut c_void);
    fn codex_preview_open(
        title: *const c_char,
        player: *const c_char,
        project: *const c_char,
        url: *const c_char,
        video: *const c_char,
        failure: *const c_char,
        video_failure: *const c_char,
        context: *mut c_void,
        closed: extern "C" fn(*mut c_void),
    ) -> *mut c_void;
    fn codex_preview_close(handle: *mut c_void);
}

pub(crate) struct PreviewWindow(NonNull<c_void>);

impl PreviewWindow {
    pub(crate) fn open(
        preview: Preview,
        title: &str,
    ) -> Result<(Self, async_channel::Receiver<()>)> {
        let title = CString::new(title.replace('\0', ""))?;
        let failure = CString::new(crate::tr!("media.preview_failed"))?;
        let video_failure = CString::new(crate::tr!("media.preview_video_failed"))?;
        let (player, project, url, video, assets) = match preview {
            Preview::Page(Page {
                assets,
                project,
                url,
            }) => (
                Some(CString::new(assets.path().as_os_str().as_encoded_bytes())?),
                project
                    .map(|path| CString::new(path.as_os_str().as_encoded_bytes()))
                    .transpose()?,
                Some(CString::new(url.as_str())?),
                None,
                Some(assets),
            ),
            Preview::NativeVideo(path) => (
                None,
                None,
                None,
                Some(CString::new(path.as_os_str().as_encoded_bytes())?),
                None,
            ),
        };
        fn pointer(value: &Option<CString>) -> *const c_char {
            value
                .as_ref()
                .map_or(std::ptr::null(), |value| value.as_ptr())
        }
        struct Lifetime {
            closed: async_channel::Sender<()>,
            _assets: Option<tempfile::TempDir>,
        }
        extern "C" fn closed(context: *mut c_void) {
            let state = unsafe { Box::from_raw(context.cast::<Lifetime>()) };
            let _ = state.closed.try_send(());
        }
        let (send, receive) = async_channel::bounded(1);
        let context = Box::into_raw(Box::new(Lifetime {
            closed: send,
            _assets: assets,
        }))
        .cast();
        let handle = unsafe {
            codex_preview_open(
                title.as_ptr(),
                pointer(&player),
                pointer(&project),
                pointer(&url),
                pointer(&video),
                failure.as_ptr(),
                video_failure.as_ptr(),
                context,
                closed,
            )
        };
        let handle = NonNull::new(handle).context("Could not initialize the preview window")?;
        Ok((Self(handle), receive))
    }
}

impl Drop for PreviewWindow {
    fn drop(&mut self) {
        unsafe { codex_preview_close(self.0.as_ptr()) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::targets::codex::themes) struct Renderer(LiveWallpaperKind);

impl Renderer {
    pub fn for_kind(kind: LiveWallpaperKind) -> Self {
        Self(kind)
    }
}

type Frame = (u64, Arc<str>);

struct Output {
    first_frame: Option<mpsc::SyncSender<Result<()>>>,
    frame: Option<Frame>,
    error: Option<String>,
}

pub(in crate::targets::codex::themes) struct Capture {
    pub project: PathBuf,
    pub renderer: Renderer,
    pub quality: CaptureQuality,
    handle: NonNull<c_void>,
    output: Arc<Mutex<Output>>,
    audio: Audio,
    paused: bool,
    _player: tempfile::TempDir,
}

// The native handle retains its state and dispatches all WKWebView access to the main queue.
unsafe impl Send for Capture {}

impl Capture {
    pub fn start(
        project: PathBuf,
        renderer: Renderer,
        audio: Audio,
        quality: CaptureQuality,
    ) -> Result<Self> {
        let entry = renderer.0.entry(&project)?;
        let mut entry_url = reqwest::Url::parse("codex-wallpaper://project/")?;
        {
            let mut segments = entry_url
                .path_segments_mut()
                .expect("wallpaper URL can be a base");
            segments.pop_if_empty();
            for component in entry.strip_prefix(&project)? {
                segments.push(component.to_str().context("Invalid wallpaper file name")?);
            }
        }
        let (mut url, kind) = (
            reqwest::Url::parse("codex-wallpaper://player/index.html")?,
            match renderer.0 {
                LiveWallpaperKind::Web => "web",
                LiveWallpaperKind::Scene => "scene",
            },
        );
        url.query_pairs_mut()
            .append_pair("kind", kind)
            .append_pair("entry", entry_url.as_str());
        quality.append_query(&mut url);
        let player = stage_player()?;
        let player_path = CString::new(player.path().as_os_str().as_encoded_bytes())?;
        let project_path = CString::new(project.as_os_str().as_encoded_bytes())?;
        let url = CString::new(url.as_str())?;
        let clock = CString::new(include_str!("macos-clock.js"))?;
        let (ready, response) = mpsc::sync_channel(1);
        let output = Arc::new(Mutex::new(Output {
            first_frame: Some(ready),
            frame: None,
            error: None,
        }));
        // AppKit owns its handle on the main queue and releases this Arc after all callbacks.
        let handle = unsafe {
            codex_wallpaper_open(
                player_path.as_ptr(),
                project_path.as_ptr(),
                url.as_ptr(),
                clock.as_ptr(),
                quality.width,
                quality.height,
                quality.fps,
                quality.jpeg,
                Arc::into_raw(output.clone()).cast_mut().cast(),
                receive,
                release,
            )
        };
        let capture = Self {
            project,
            renderer,
            quality,
            handle: NonNull::new(handle).context("Could not initialize WKWebView")?,
            output,
            audio,
            paused: false,
            _player: player,
        };
        response
            .recv_timeout(Duration::from_secs(30))
            .context("WKWebView did not produce a wallpaper frame")??;
        capture.configure();
        Ok(capture)
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            self.configure();
        }
    }

    pub fn set_audio(&mut self, audio: Audio) {
        if self.audio != audio {
            self.audio = audio;
            self.configure();
        }
    }

    fn configure(&self) {
        let volume = if self.audio.muted {
            0.
        } else {
            f64::from(self.audio.volume) / 100.
        };
        unsafe { codex_wallpaper_configure(self.handle.as_ptr(), self.paused, volume) };
    }

    pub fn input(&self, events: Value) {
        if self.paused || events.as_array().is_none_or(|events| events.is_empty()) {
            return;
        }
        if let Ok(events) = CString::new(events.to_string()) {
            unsafe { codex_wallpaper_input(self.handle.as_ptr(), events.as_ptr()) };
        }
    }

    pub fn latest(&mut self) -> Result<Option<Frame>> {
        let output = self
            .output
            .lock()
            .map_err(|_| anyhow::anyhow!("WKWebView output unavailable"))?;
        if let Some(error) = &output.error {
            bail!("{error}");
        }
        Ok(output.frame.clone())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe { codex_wallpaper_close(self.handle.as_ptr()) };
    }
}

extern "C" fn receive(context: *mut c_void, is_frame: bool, bytes: *const u8, len: usize) {
    let output = unsafe { &*context.cast::<Mutex<Output>>() };
    let bytes = unsafe { std::slice::from_raw_parts(bytes, len) };
    let Ok(mut output) = output.lock() else {
        return;
    };
    if is_frame {
        let version = output.frame.as_ref().map_or(1, |(id, _)| id + 1);
        output.frame = Some((version, Arc::from(STANDARD.encode(bytes))));
    } else {
        output.error = Some(String::from_utf8_lossy(bytes).into_owned());
    }
    if let Some(ready) = output.first_frame.take() {
        let _ = ready.send(match &output.error {
            Some(error) => Err(anyhow::anyhow!("{error}")),
            None => Ok(()),
        });
    }
}

extern "C" fn release(context: *mut c_void) {
    drop(unsafe { Arc::from_raw(context.cast::<Mutex<Output>>()) });
}
