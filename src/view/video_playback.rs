use super::*;
use crate::media_library::MediaMode;
use crate::themes::{VideoPlayback, VideoSeek};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};

pub(super) struct PlaybackControls {
    slider: Entity<SliderState>,
    current: Option<VideoPlayback>,
    path: Option<PathBuf>,
    adjusting: bool,
    seeking: bool,
    epoch: u64,
    monitor: Option<Task<()>>,
    _subscription: Subscription,
}

impl PlaybackControls {
    pub(super) fn new(cx: &mut Context<Switcher>) -> Self {
        let slider = cx.new(|_| SliderState::new().min(0.).max(100.).step(0.01));
        let subscription = cx.subscribe(&slider, |this, _, event: &SliderEvent, cx| match event {
            SliderEvent::Change(_) => {
                this.theme_ui.playback.adjusting = true;
                this.theme_ui.playback.epoch = this.theme_ui.playback.epoch.wrapping_add(1);
                cx.notify();
            }
            SliderEvent::Release(_) => {
                this.theme_ui.playback.adjusting = false;
                this.seek_video(cx);
            }
        });
        Self {
            slider,
            current: None,
            path: None,
            adjusting: false,
            seeking: false,
            epoch: 0,
            monitor: None,
            _subscription: subscription,
        }
    }

    pub(super) fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.current = None;
        self.path = None;
        self.adjusting = false;
        self.seeking = false;
    }
}

impl Switcher {
    fn playback_target(&self) -> Option<PathBuf> {
        if !self.loaded
            || self.operation_pending()
            || self.prompt_open
            || self.main_panel != MainPanel::Themes
            || !matches!(
                self.theme_ui.media.mode,
                MediaMode::Videos | MediaMode::WallpaperEngine
            )
        {
            return None;
        }
        self.themes.video.clone()
    }

    pub(super) fn start_video_playback_monitor(&mut self, cx: &mut Context<Self>) {
        self.theme_ui.playback.monitor = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(interval) = this.update(cx, |this, _| {
                    this.snapshot.settings.video_progress_interval
                }) else {
                    break;
                };
                cx.background_executor().timer(interval).await;
                let job = this.update(cx, |this, cx| {
                    let controls = &this.theme_ui.playback;
                    if controls.adjusting
                        || controls.seeking
                        || crate::shell::main_window_handle(cx).is_none()
                    {
                        return None;
                    }
                    let path = this.playback_target()?;
                    let epoch = controls.epoch;
                    let service = this.theme_service.clone();
                    let target = path.clone();
                    Some((
                        path,
                        epoch,
                        cx.background_spawn(async move { service.video_playback(&target, None) }),
                    ))
                });
                let (path, epoch, job) = match job {
                    Ok(Some(job)) => job,
                    Ok(None) => continue,
                    Err(_) => break,
                };
                let playback = job.await.ok().flatten();
                if this
                    .update(cx, |this, cx| {
                        this.accept_video_playback(path, epoch, playback, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn accept_video_playback(
        &mut self,
        path: PathBuf,
        epoch: u64,
        playback: Option<VideoPlayback>,
        cx: &mut Context<Self>,
    ) {
        if self.playback_target().as_ref() != Some(&path) || epoch != self.theme_ui.playback.epoch {
            return;
        }
        let controls = &mut self.theme_ui.playback;
        if controls.adjusting {
            return;
        }
        controls.path = Some(path.clone());
        controls.current = playback;
        let value = controls.current.as_ref().map_or(0., |current| {
            (current.position / current.duration * 100.).clamp(0., 100.) as f32
        });
        let owner = cx.entity().downgrade();
        cx.defer(move |cx| {
            let Some(window) = crate::shell::main_window_handle(cx) else {
                return;
            };
            let _ = cx.update_window(window, |_, window, cx| {
                let _ = owner.update(cx, |this, cx| {
                    let controls = &this.theme_ui.playback;
                    if controls.epoch != epoch
                        || controls.adjusting
                        || this.playback_target().as_ref() != Some(&path)
                    {
                        return;
                    }
                    controls
                        .slider
                        .update(cx, |slider, cx| slider.set_value(value, window, cx));
                    cx.notify();
                });
            });
        });
        cx.notify();
    }

    fn seek_video(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.playback_target() else {
            return;
        };
        let controls = &mut self.theme_ui.playback;
        if controls.seeking || controls.path.as_ref() != Some(&path) {
            return;
        }
        let Some(playback) = controls.current.clone() else {
            return;
        };
        let position =
            f64::from(controls.slider.read(cx).value().start()) / 100. * playback.duration;
        controls.epoch = controls.epoch.wrapping_add(1);
        let epoch = controls.epoch;
        controls.seeking = true;
        let service = self.theme_service.clone();
        let target = path.clone();
        let job = cx.background_spawn(async move {
            service.video_playback(&target, Some(VideoSeek { playback, position }))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if epoch != this.theme_ui.playback.epoch {
                    return;
                }
                this.theme_ui.playback.seeking = false;
                match result {
                    Ok(playback) => this.accept_video_playback(path, epoch, playback, cx),
                    Err(error) => {
                        this.message = format!("{error:#}");
                        this.is_error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_video_progress(&self, disabled: bool, cx: &App) -> impl IntoElement {
        let controls = &self.theme_ui.playback;
        let current = controls
            .current
            .as_ref()
            .filter(|_| controls.path == self.themes.video);
        let time = current.map_or_else(
            || "--:-- / --:--".to_owned(),
            |current| {
                let position = if controls.adjusting || controls.seeking {
                    f64::from(controls.slider.read(cx).value().start()) / 100. * current.duration
                } else {
                    current.position
                };
                format!(
                    "{} / {}",
                    playback_time(position),
                    playback_time(current.duration)
                )
            },
        );
        div()
            .flex()
            .items_center()
            .gap_2()
            .w_64()
            .flex_shrink_0()
            .child(
                div()
                    .text_xs()
                    .flex_shrink_0()
                    .child(crate::tr!("media.video_progress")),
            )
            .child(
                Slider::new(&controls.slider)
                    .flex_1()
                    .min_w_0()
                    .disabled(disabled || controls.seeking || current.is_none())
                    .accessibility_label(crate::tr!("media.video_progress_hint")),
            )
            .child(
                div()
                    .text_xs()
                    .flex_shrink_0()
                    .text_color(cx.theme().muted_foreground)
                    .child(time),
            )
    }
}

fn playback_time(seconds: f64) -> String {
    let seconds = if seconds.is_finite() {
        seconds.max(0.).floor() as u64
    } else {
        0
    };
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn playback_time_handles_hours_and_invalid_values() {
        for (seconds, expected) in [
            (0., "0:00"),
            (65.9, "1:05"),
            (3661., "1:01:01"),
            (-1., "0:00"),
            (f64::NAN, "0:00"),
        ] {
            assert_eq!(super::playback_time(seconds), expected);
        }
    }
}
