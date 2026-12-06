//! Transient playback controls; never rebuild or persist a theme.
use super::*;

#[derive(Clone, Debug)]
pub(crate) struct WallpaperPlayback {
    pub(crate) position: f64,
    pub(crate) duration: f64,
    pub(crate) seekable: bool,
    pub(crate) paused: bool,
    pub(crate) revision: String,
    pub(crate) identity: String,
}

impl WallpaperPlayback {
    pub(super) fn from_value(value: Value) -> Option<Self> {
        let playback = Self {
            position: value["position"].as_f64()?,
            duration: value["duration"].as_f64()?,
            seekable: value["seekable"].as_bool()?,
            paused: value["paused"].as_bool()?,
            revision: value["revision"].as_str()?.into(),
            identity: value["identity"].as_str()?.into(),
        };
        (playback.duration.is_finite()
            && playback.duration >= 0.
            && (!playback.seekable || playback.duration > 0.)
            && playback.position.is_finite()
            && playback.position >= 0.
            && !playback.revision.is_empty()
            && !playback.identity.is_empty())
        .then_some(playback)
    }
}

#[derive(Clone)]
pub(crate) enum PlaybackControl {
    Seek {
        playback: WallpaperPlayback,
        position: f64,
    },
    Pause {
        playback: WallpaperPlayback,
        paused: bool,
    },
}

pub(super) fn expression(theme: &str, control: Option<&PlaybackControl>) -> Result<String> {
    let theme = serde_json::to_string(theme)?;
    let seek = control
        .map(|control| {
            let (playback, mut value) = match control {
                PlaybackControl::Seek { playback, position } => {
                    ensure!(
                        playback.seekable && position.is_finite(),
                        "Invalid video position"
                    );
                    (playback, json!({"position": position}))
                }
                PlaybackControl::Pause { playback, paused } => {
                    (playback, json!({"paused": paused}))
                }
            };
            value["revision"] = json!(playback.revision);
            value["identity"] = json!(playback.identity);
            Ok::<_, anyhow::Error>(value)
        })
        .transpose()?
        .unwrap_or(Value::Null);
    Ok(format!(
        r#"(() => {{
      const state = window.__CODEX_DREAM_SKIN_STATE__;
      if (!state || state.themeId !== {theme}) return null;
      const seek = {seek};
      if (seek && (typeof seek.paused === 'boolean'
        ? !state.setPlaybackPaused?.(seek) : !state.seekVideo?.(seek))) return null;
      return state.wallpaperPlayback?.() ?? null;
    }})()"#
    ))
}

impl ThemeService {
    pub(crate) fn set_wallpaper_performance(
        &self,
        performance: WallpaperPerformance,
    ) -> Result<()> {
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("media.video_control_failed")))?;
        if performance == library.wallpaper_performance {
            return Ok(());
        }
        let previous = std::mem::replace(&mut library.wallpaper_performance, performance);
        let result = (|| {
            if let Some(id) = library
                .selected
                .clone()
                .filter(|id| web_wallpaper::is_selection(id))
            {
                let script = library.build_active(&id, library.effects)?;
                library.activate(id, script)?;
            }
            Ok(())
        })();
        if result.is_err() {
            library.wallpaper_performance = previous;
        }
        result
    }

    pub(crate) fn set_background_playback(&self, enabled: bool) -> Result<()> {
        let mut library = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!(crate::tr!("media.video_control_failed")))?;
        if library.background_playback == enabled {
            return Ok(());
        }
        let previous = std::mem::replace(&mut library.background_playback, enabled);
        let result = (|| {
            if let Some(id) = library.selected.clone() {
                let script = library.build_active(&id, library.effects)?;
                library.activate(id, script)?;
            }
            Ok(())
        })();
        if result.is_err() {
            library.background_playback = previous;
        }
        result
    }

    pub(crate) fn wallpaper_playback(
        &self,
        path: &Path,
        control: Option<PlaybackControl>,
    ) -> Result<Option<WallpaperPlayback>> {
        // Telemetry must not queue behind a long Apply holding the library lock.
        let (commands, theme) = {
            let Ok(library) = self.inner.try_lock() else {
                return Ok(None);
            };
            let Some(theme) = library.selected.as_ref().filter(|id| {
                library
                    .video
                    .as_ref()
                    .is_some_and(|video| video.path == path)
                    || web_wallpaper::live_wallpaper_selection(id)
                        .is_some_and(|(_, project)| Path::new(project) == path)
            }) else {
                return Ok(None);
            };
            let Some(worker) = &library.worker else {
                return Ok(None);
            };
            (worker.commands.clone(), theme.clone())
        };
        let (reply, receiver) = mpsc::channel();
        commands
            .send(WorkerCommand::Playback(theme, control, reply))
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
    fn playback_accepts_live_wallpapers_without_a_seekable_timeline() {
        let live = json!({"position": 0., "duration": 0., "seekable": false, "paused": true, "revision": "apply", "identity": "scene"});
        let playback = WallpaperPlayback::from_value(live).unwrap();
        assert!(!playback.seekable);
        assert!(playback.paused);
        assert!(
            expression(
                "scene",
                Some(&PlaybackControl::Pause {
                    playback: playback.clone(),
                    paused: false
                })
            )
            .is_ok()
        );
        assert!(
            expression(
                "scene",
                Some(&PlaybackControl::Seek {
                    playback,
                    position: 0.
                })
            )
            .is_err()
        );
    }

    #[test]
    fn unavailable_or_invalid_metadata_does_not_enable_the_slider() {
        let valid = json!({"position": 5., "duration": 30., "seekable": true, "paused": false, "revision": "apply-one", "identity": "file-one"});
        assert!(WallpaperPlayback::from_value(valid.clone()).is_some());
        assert!(WallpaperPlayback::from_value(Value::Null).is_none());
        assert!(WallpaperPlayback::from_value(json!({})).is_none());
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
            assert!(WallpaperPlayback::from_value(value).is_none());
        }
        let playback = WallpaperPlayback::from_value(valid).unwrap();
        assert!(
            expression(
                "video:source",
                Some(&PlaybackControl::Seek {
                    playback,
                    position: f64::NAN
                })
            )
            .is_err()
        );
    }
}
