use super::*;
use crate::media_library::MediaMode;
use crate::themes::{PlaybackControl, VIDEO_SPEED_TENTHS, WallpaperPlayback};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};

pub(super) struct PlaybackControls {
    slider: Entity<SliderState>,
    current: Option<WallpaperPlayback>,
    path: Option<PathBuf>,
    adjusting: bool,
    seeking: bool,
    epoch: u64,
    monitor: Option<Task<()>>,
    _subscription: Subscription,
    speed: Entity<SliderState>,
    speed_focus: FocusHandle,
    speed_adjusting: bool,
    pending_speed: Option<u8>,
    _speed_subscription: Subscription,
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
        let speed = cx.new(|_| {
            SliderState::new()
                .min(f32::from(*VIDEO_SPEED_TENTHS.start()) / 10.)
                .max(f32::from(*VIDEO_SPEED_TENTHS.end()) / 10.)
                .step(0.1)
                .default_value(1.)
        });
        let speed_subscription = cx.subscribe(&speed, |this, _, event: &SliderEvent, cx| {
            let value = match event {
                SliderEvent::Change(_) if this.theme_ui.playback.speed_adjusting => {
                    cx.notify();
                    return;
                }
                SliderEvent::Change(value) => value,
                SliderEvent::Release(value) => {
                    this.theme_ui.playback.speed_adjusting = false;
                    value
                }
            };
            this.queue_video_speed((value.start() * 10.).round() as u8, cx);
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
            speed,
            speed_focus: cx.focus_handle().tab_stop(true),
            speed_adjusting: false,
            pending_speed: None,
            _speed_subscription: speed_subscription,
        }
    }

    pub(super) fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.current = None;
        self.path = None;
        self.adjusting = false;
        self.seeking = false;
    }

    pub(super) fn sync_speed(&self, value: u8, window: &mut Window, cx: &mut App) {
        if !self.speed_adjusting && self.pending_speed.is_none() {
            self.speed.update(cx, |slider, cx| {
                slider.set_value(f32::from(value) / 10., window, cx);
            });
        }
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
        self.active_playback_path()
    }

    fn active_playback_path(&self) -> Option<PathBuf> {
        self.themes.video.clone().or_else(|| {
            self.themes
                .selected
                .as_deref()
                .and_then(crate::themes::live_wallpaper_selection)
                .map(|(_, project)| PathBuf::from(project))
        })
    }

    pub(super) fn start_video_playback_monitor(&mut self, cx: &mut Context<Self>) {
        self.theme_ui.playback.monitor = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(interval) =
                    this.update(cx, |this, _| this.snapshot.settings.video_progress_interval)
                else {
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
                        cx.background_spawn(
                            async move { service.wallpaper_playback(&target, None) },
                        ),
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
                        this.accept_wallpaper_playback(path, epoch, playback, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn accept_wallpaper_playback(
        &mut self,
        path: PathBuf,
        epoch: u64,
        playback: Option<WallpaperPlayback>,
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
        let value = controls
            .current
            .as_ref()
            .filter(|current| current.seekable)
            .map_or(0., |current| {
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
        if !playback.seekable {
            return;
        }
        let position =
            f64::from(controls.slider.read(cx).value().start()) / 100. * playback.duration;
        self.control_playback(path, PlaybackControl::Seek { playback, position }, cx);
    }

    fn toggle_wallpaper_playback(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.playback_target() else {
            return;
        };
        let controls = &self.theme_ui.playback;
        if controls.seeking || controls.path.as_ref() != Some(&path) {
            return;
        }
        let Some(playback) = controls.current.clone() else {
            return;
        };
        let paused = !playback.paused;
        self.control_playback(path, PlaybackControl::Pause { playback, paused }, cx);
    }

    fn control_playback(
        &mut self,
        path: PathBuf,
        control: PlaybackControl,
        cx: &mut Context<Self>,
    ) {
        let controls = &mut self.theme_ui.playback;
        controls.epoch = controls.epoch.wrapping_add(1);
        let epoch = controls.epoch;
        controls.seeking = true;
        let service = self.theme_service.clone();
        let target = path.clone();
        let job =
            cx.background_spawn(async move { service.wallpaper_playback(&target, Some(control)) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if epoch != this.theme_ui.playback.epoch {
                    return;
                }
                this.theme_ui.playback.seeking = false;
                match result {
                    Ok(playback) => this.accept_wallpaper_playback(path, epoch, playback, cx),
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

    fn queue_video_speed(&mut self, speed: u8, cx: &mut Context<Self>) {
        self.theme_ui.playback.pending_speed = Some(speed);
        self.flush_video_speed(cx);
        cx.notify();
    }

    pub(super) fn flush_video_speed(&mut self, cx: &mut Context<Self>) {
        if self.operation_pending() || !self.loaded {
            return;
        }
        if let Some(speed) = self.theme_ui.playback.pending_speed.take()
            && speed != self.themes.video_speed_tenths
        {
            self.theme_ui.synced = false;
            self.run_with_origin(Operation::VideoSpeed(speed), None, cx);
        }
    }

    fn step_video_speed(&mut self, delta: i8, window: &mut Window, cx: &mut Context<Self>) {
        let controls = &self.theme_ui.playback;
        if self.operation_pending() || !self.theme_ui.synced || controls.speed_adjusting {
            return;
        }
        let current = (controls.speed.read(cx).value().start() * 10.).round() as u8;
        let speed = current.saturating_add_signed(delta);
        if VIDEO_SPEED_TENTHS.contains(&speed) {
            controls.speed.update(cx, |slider, cx| {
                slider.set_value(f32::from(speed) / 10., window, cx);
            });
            self.queue_video_speed(speed, cx);
        }
    }

    pub(super) fn render_video_speed(
        &self,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let controls = &self.theme_ui.playback;
        let tenths = (controls.speed.read(cx).value().start() * 10.).round() as u8;
        let ring = cx.theme().ring;
        div()
            .flex()
            .items_center()
            .gap_2()
            .w_48()
            .flex_shrink_0()
            .child(
                div()
                    .w_20()
                    .flex_shrink_0()
                    .text_xs()
                    .child(crate::tr!("media.video_speed_value"; value = speed_label(tenths))),
            )
            .child(
                div()
                    .id("video-speed")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .track_focus(&controls.speed_focus)
                    .key_context("VideoSpeed")
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().transparent)
                    .focus_visible(move |style| style.border_color(ring))
                    .on_action(cx.listener(|this, _: &DecreaseVideoSpeed, window, cx| {
                        this.step_video_speed(-1, window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &IncreaseVideoSpeed, window, cx| {
                        this.step_video_speed(1, window, cx);
                    }))
                    .when(!disabled, |this| {
                        this.capture_any_mouse_down(cx.listener(
                            |this, event: &MouseDownEvent, window, cx| {
                                if event.button == MouseButton::Left {
                                    this.theme_ui.playback.speed_adjusting = true;
                                    this.theme_ui.playback.speed_focus.focus(window, cx);
                                }
                            },
                        ))
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|this, _, _, _| {
                                this.theme_ui.playback.speed_adjusting = false;
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, _| {
                                this.theme_ui.playback.speed_adjusting = false;
                            }),
                        )
                    })
                    .child(
                        Slider::new(&controls.speed)
                            .disabled(disabled)
                            .accessibility_label(crate::tr!("media.video_speed")),
                    ),
            )
    }

    pub(super) fn render_playback_toggle(
        &self,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let controls = &self.theme_ui.playback;
        let current = controls
            .current
            .as_ref()
            .filter(|_| controls.path == self.active_playback_path());
        let paused = current.is_some_and(|current| current.paused);
        let label = if paused {
            crate::tr!("media.resume_playback")
        } else {
            crate::tr!("media.pause_playback")
        };
        Button::new("toggle-wallpaper-playback")
            .ghost()
            .small()
            .icon(if paused {
                IconName::Play
            } else {
                IconName::Pause
            })
            .tooltip(label)
            .accessibility_label(label)
            .disabled(disabled || controls.seeking || controls.adjusting || current.is_none())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_wallpaper_playback(cx)))
    }

    pub(super) fn render_video_progress(&self, disabled: bool, cx: &App) -> impl IntoElement {
        let controls = &self.theme_ui.playback;
        let current = controls
            .current
            .as_ref()
            .filter(|current| controls.path == self.themes.video && current.seekable);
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

fn speed_label(tenths: u8) -> String {
    format!("{}.{:01}×", tenths / 10, tenths % 10)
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
