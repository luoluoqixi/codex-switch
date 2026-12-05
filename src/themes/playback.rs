//! Transient controls for the already applied video; never rebuild or persist a theme.
use super::*;

#[derive(Clone, Debug)]
pub(crate) struct VideoPlayback {
    pub(crate) position: f64,
    pub(crate) duration: f64,
    pub(crate) revision: String,
    pub(crate) identity: String,
}

impl VideoPlayback {
    pub(super) fn from_value(value: Value) -> Option<Self> {
        let playback = Self {
            position: value["position"].as_f64()?,
            duration: value["duration"].as_f64()?,
            revision: value["revision"].as_str()?.into(),
            identity: value["identity"].as_str()?.into(),
        };
        (playback.duration.is_finite()
            && playback.duration > 0.
            && playback.position.is_finite()
            && playback.position >= 0.
            && !playback.revision.is_empty()
            && !playback.identity.is_empty())
        .then_some(playback)
    }
}

#[derive(Clone)]
pub(crate) struct VideoSeek {
    pub(crate) playback: VideoPlayback,
    pub(crate) position: f64,
}

pub(super) fn expression(theme: &str, seek: Option<&VideoSeek>) -> Result<String> {
    let theme = serde_json::to_string(theme)?;
    let seek = seek
        .map(|seek| {
            ensure!(seek.position.is_finite(), "Invalid video position");
            Ok::<_, anyhow::Error>(json!({
                "revision": seek.playback.revision, "identity": seek.playback.identity,
                "position": seek.position,
            }))
        })
        .transpose()?
        .unwrap_or(Value::Null);
    Ok(format!(
        r#"(() => {{
      const state = window.__CODEX_DREAM_SKIN_STATE__;
      if (!state || state.themeId !== {theme}) return null;
      const seek = {seek};
      if (seek && !state.seekVideo?.(seek)) return null;
      return state.videoPlayback?.() ?? null;
    }})()"#
    ))
}

impl ThemeService {
    pub(crate) fn video_playback(
        &self,
        path: &Path,
        seek: Option<VideoSeek>,
    ) -> Result<Option<VideoPlayback>> {
        // A long video Apply may hold the library lock. Polling must not queue
        // behind it and delay the next useful UI update.
        let commands = {
            let Ok(library) = self.inner.try_lock() else {
                return Ok(None);
            };
            if library
                .video
                .as_ref()
                .is_none_or(|video| video.path != path)
            {
                return Ok(None);
            }
            let Some(worker) = &library.worker else {
                return Ok(None);
            };
            worker.commands.clone()
        };
        let (reply, receiver) = mpsc::channel();
        commands
            .send(WorkerCommand::Playback(
                format!("video:{}", path.display()),
                seek,
                reply,
            ))
            .context(crate::tr!("media.video_control_failed"))?;
        receiver
            .recv_timeout(Duration::from_secs(3))
            .context(crate::tr!("media.video_control_failed"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_or_invalid_metadata_does_not_enable_the_slider() {
        let valid = json!({"position": 5., "duration": 30., "revision": "apply-one", "identity": "file-one"});
        assert!(VideoPlayback::from_value(valid.clone()).is_some());
        assert!(VideoPlayback::from_value(Value::Null).is_none());
        assert!(VideoPlayback::from_value(json!({})).is_none());
        for invalid in [
            json!({"duration": 0}),
            json!({"position": -1}),
            json!({"identity": ""}),
            json!({"revision": ""}),
        ] {
            let mut value = valid.clone();
            value
                .as_object_mut()
                .unwrap()
                .extend(invalid.as_object().unwrap().clone());
            assert!(VideoPlayback::from_value(value).is_none());
        }
        let playback = VideoPlayback::from_value(valid).unwrap();
        assert!(
            expression(
                "video:source",
                Some(&VideoSeek {
                    playback,
                    position: f64::NAN
                })
            )
            .is_err()
        );
    }
}
