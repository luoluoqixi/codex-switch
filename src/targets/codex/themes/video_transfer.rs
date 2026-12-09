//! Local videos use a page-owned Blob URL regardless of how the Blob is sourced.
//! No HTTP listener, CSP bypass, page reload, or video bytes in startup scripts.
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const PREFIX: &str = "// codex-switch-video:";
// Keep bounded memory/cancellation points while cutting synchronous CDP round
// trips to one quarter of the previous 256 KiB transport.
const CHUNK_BYTES: usize = 1024 * 1024;
pub(super) const CLEAR: &str = "(() => { const staged = window.__CODEX_SWITCH_VIDEO_TRANSFER__; if (staged?.url) URL.revokeObjectURL(staged.url); delete window.__CODEX_SWITCH_VIDEO_TRANSFER__; return true; })()";

#[derive(Clone, Copy)]
#[allow(
    dead_code,
    reason = "The alternate transport is selected through VIDEO_PLAYBACK"
)]
pub(super) enum VideoPlayback {
    DirectFile,
    ChunkedCdp,
}

// Switch to ChunkedCdp here to restore the previous video transport.
pub(super) const VIDEO_PLAYBACK: VideoPlayback = VideoPlayback::DirectFile;
const CHUNKED_VIDEO_CONFIRM_BYTES: u64 = 512 * 1024 * 1024;

pub(crate) const fn video_confirmation_threshold() -> Option<u64> {
    match VIDEO_PLAYBACK {
        VideoPlayback::DirectFile => None,
        VideoPlayback::ChunkedCdp => Some(CHUNKED_VIDEO_CONFIRM_BYTES),
    }
}

pub(super) const FILE_INPUT: &str = "(() => { const input = document.createElement('input'); input.type = 'file'; return input; })()";
pub(super) const STAGE_FILE: &str = r#"function (size) {
  const file = this.files?.[0];
  if (!(file instanceof File) || file.size !== size) return false;
  window.__CODEX_SWITCH_VIDEO_TRANSFER__ = {blob: file, url: URL.createObjectURL(file)};
  return true;
}"#;

pub(super) struct VideoSource {
    path: PathBuf,
    size: u64,
    pub identity: String,
    mime: &'static str,
}
impl VideoSource {
    pub fn new(path: &Path) -> Result<Self> {
        ensure!(
            path.is_absolute() && crate::media_library::video_extension(path),
            "Unsupported video path"
        );
        let metadata = fs::metadata(path)?;
        ensure!(
            metadata.is_file() && metadata.len() > 0,
            "Video is empty or not a file"
        );
        let identity = format!(
            "{:x}",
            Sha256::digest(
                format!(
                    "{}:{}:{:?}",
                    path.display(),
                    metadata.len(),
                    metadata.modified()?
                )
                .as_bytes()
            )
        );
        let mime = match path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "webm" => "video/webm",
            "mkv" => "video/x-matroska",
            "mov" => "video/quicktime",
            "avi" => "video/x-msvideo",
            _ => "video/mp4",
        };
        Ok(Self {
            path: path.to_owned(),
            size: metadata.len(),
            identity,
            mime,
        })
    }
    pub fn header(&self) -> Result<String> {
        Ok(format!(
            "{PREFIX}{}\n",
            STANDARD.encode(serde_json::to_vec(
                &json!({"path":self.path, "identity":self.identity})
            )?)
        ))
    }
    pub fn from_script(script: &str) -> Result<Option<Self>> {
        let Some(header) = script.strip_prefix(PREFIX) else {
            return Ok(None);
        };
        let header = header
            .split_once('\n')
            .context("Invalid video source header")?
            .0;
        ensure!(
            header.len() < 128 * 1024,
            "Video source header is too large"
        );
        let raw: Value = serde_json::from_slice(&STANDARD.decode(header)?)?;
        let source = Self::new(Path::new(
            raw["path"].as_str().context("Missing video path")?,
        ))?;
        ensure!(
            raw["identity"].as_str() == Some(&source.identity),
            "Video changed before transfer; apply it again"
        );
        Ok(Some(source))
    }

    pub fn file_path(&self) -> &Path {
        &self.path
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn check_unchanged(&self) -> Result<()> {
        ensure!(
            Self::new(&self.path)?.identity == self.identity,
            "Video changed during transfer"
        );
        Ok(())
    }

    pub fn prepare_script(&self, method: VideoPlayback) -> String {
        let initialize = match method {
            VideoPlayback::DirectFile => {
                "delete window.__CODEX_SWITCH_VIDEO_TRANSFER__;".to_owned()
            }
            VideoPlayback::ChunkedCdp => format!(
                "window.__CODEX_SWITCH_VIDEO_TRANSFER__ = {{chunks: [], received: 0, size: {}}};",
                self.size
            ),
        };
        // The identity is a hex digest, independent of the chosen transport.
        let identity = &self.identity;
        format!(
            r#"(() => {{
          const old = window.__CODEX_SWITCH_VIDEO_TRANSFER__; if (old?.url) URL.revokeObjectURL(old.url);
          const active = window.__CODEX_DREAM_SKIN_STATE__;
          const rollback = window.__CODEX_SWITCH_VIDEO_APPLY__;
          const blob = active?.localFileIdentity === '{identity}' ? active.localFileBlob
            : (rollback?.cancelled || rollback?.restoring) && rollback.previousIdentity === '{identity}' ? rollback.previousBlob : null;
          if (blob instanceof Blob) {{
            window.__CODEX_SWITCH_VIDEO_TRANSFER__ = {{blob, url: URL.createObjectURL(blob)}};
            return true;
          }}
          {initialize}
          return false;
        }})()"#
        )
    }

    pub fn transfer_chunks(
        &self,
        control: Option<&super::VideoApply>,
        mut evaluate: impl FnMut(&str) -> Result<Value>,
    ) -> Result<()> {
        let started = Instant::now();
        // Larger, explicitly approved files keep bounded chunks and receive a
        // proportionate transfer budget instead of hitting the old size cap.
        let timeout = Duration::from_secs(
            180_u64.saturating_mul(1 + self.size / CHUNKED_VIDEO_CONFIRM_BYTES),
        );
        let mut file = File::open(&self.path)?;
        let metadata = file.metadata()?;
        ensure!(metadata.len() == self.size, "Video changed before transfer");
        let mut buffer = vec![0; CHUNK_BYTES];
        let mut remaining = self.size;
        while remaining > 0 {
            if let Some(control) = control {
                control.check()?;
            }
            ensure!(started.elapsed() < timeout, "Video transfer timed out");
            let size = remaining.min(CHUNK_BYTES as u64) as usize;
            file.read_exact(&mut buffer[..size])
                .context("Video ended during transfer")?;
            let encoded = STANDARD.encode(&buffer[..size]);
            let accepted = evaluate(&format!(
                r#"(() => {{
              const transfer = window.__CODEX_SWITCH_VIDEO_TRANSFER__;
              if (!transfer?.chunks) return false;
              const binary = atob('{encoded}');
              const bytes = new Uint8Array(binary.length);
              for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
              if (transfer.received + bytes.length > transfer.size) return false;
              transfer.chunks.push(bytes); transfer.received += bytes.length;
              return true;
            }})()"#
            ))?;
            ensure!(accepted == true, "Video transfer context was interrupted");
            remaining -= size as u64;
        }
        let after = file.metadata()?;
        if let Some(control) = control {
            control.check()?;
        }
        ensure!(
            after.len() == metadata.len() && after.modified()? == metadata.modified()?,
            "Video changed during transfer"
        );
        self.check_unchanged()?;
        let completed = evaluate(&format!(
            r#"(() => {{
          const transfer = window.__CODEX_SWITCH_VIDEO_TRANSFER__;
          if (!transfer?.chunks || transfer.received !== transfer.size) return false;
          const blob = new Blob(transfer.chunks, {{type: {mime}}});
          transfer.chunks = null; transfer.blob = blob; transfer.url = URL.createObjectURL(blob);
          return true;
        }})()"#,
            mime = serde_json::to_string(self.mime)?
        ))?;
        ensure!(
            completed == true,
            "Video transfer context was interrupted before completion"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_roundtrips_unicode_paths_and_detects_replaced_files() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("测试 movie.mp4");
        fs::write(&path, b"first video").unwrap();
        let source = VideoSource::new(&path).unwrap();
        let script = format!("{}true", source.header().unwrap());
        assert_eq!(
            VideoSource::from_script(&script).unwrap().unwrap().path,
            path
        );
        assert!(
            VideoSource::from_script("ordinary script")
                .unwrap()
                .is_none()
        );
        fs::write(&path, b"replacement video").unwrap();
        assert!(VideoSource::from_script(&script).is_err());
        assert!(VideoSource::from_script("// codex-switch-video:not-base64\ntrue").is_err());
    }
    #[test]
    fn transfer_uses_bounded_chunks_and_stops_on_rejection() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("video.webm");
        fs::write(&path, vec![3; CHUNK_BYTES * 2 + 20]).unwrap();
        let source = VideoSource::new(&path).unwrap();
        let mut calls = Vec::new();
        source
            .transfer_chunks(None, |script| {
                calls.push(script.to_owned());
                Ok(json!(true))
            })
            .unwrap();
        assert_eq!(calls.len(), 4);
        assert!(calls.iter().all(|script| script.len() < 1_500_000));
        let mut rejected_calls = 0;
        assert!(
            source
                .transfer_chunks(None, |_| {
                    rejected_calls += 1;
                    Ok(json!(false))
                })
                .is_err()
        );
        assert_eq!(rejected_calls, 1);
        File::create(&path)
            .unwrap()
            .set_len(CHUNKED_VIDEO_CONFIRM_BYTES + 1)
            .unwrap();
        assert!(
            VideoSource::new(&path).is_ok(),
            "The legacy confirmation threshold is not a transport limit"
        );
    }

    #[test]
    fn cancellation_stops_reading_chunks() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("cancel.mp4");
        fs::write(&path, vec![7; CHUNK_BYTES * 3]).unwrap();
        let source = VideoSource::new(&path).unwrap();
        let control = super::super::VideoApply::default();
        let mut chunks = 0;
        let error = source
            .transfer_chunks(Some(&control), |script| {
                assert!(script.contains("const binary = atob"));
                chunks += 1;
                control.cancel();
                Ok(json!(true))
            })
            .unwrap_err();
        assert!(error.is::<super::super::VideoApplyCancelled>());
        assert_eq!(chunks, 1);
    }
}
