//! Shared video playback transport, progress, speed, and volume popover UI.
//!
//! Used identically by Codex, Antigravity, and future targets so every target
//! exposes the exact same SkipBack / Play-Pause / SkipForward, vertical Popover
//! volume with wheel + hoverable tooltip, seekable progress bar, and playback
//! speed slider.
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
    popover::Popover,
    slider::{Slider, SliderState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

pub(crate) const VIDEO_SPEED_TENTHS: std::ops::RangeInclusive<u8> = 1..=30;
pub(crate) const DEFAULT_VIDEO_SPEED_TENTHS: u8 = 10;

actions!(
    media_transport,
    [
        DecreaseVideoSpeed,
        IncreaseVideoSpeed,
        DecreaseVideoVolume,
        IncreaseVideoVolume,
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("left", DecreaseVideoSpeed, Some("VideoSpeed")),
        KeyBinding::new("down", DecreaseVideoSpeed, Some("VideoSpeed")),
        KeyBinding::new("right", IncreaseVideoSpeed, Some("VideoSpeed")),
        KeyBinding::new("up", IncreaseVideoSpeed, Some("VideoSpeed")),
        KeyBinding::new("down", DecreaseVideoVolume, Some("VideoVolume")),
        KeyBinding::new("up", IncreaseVideoVolume, Some("VideoVolume")),
    ]);
}

pub(crate) fn speed_label(tenths: u8) -> String {
    format!("{}.{:01}×", tenths / 10, tenths % 10)
}

pub(crate) fn playback_time(seconds: f64) -> String {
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

pub(crate) struct VolumeControlProps<'a> {
    pub(crate) id_prefix: &'static str,
    pub(crate) slider: &'a Entity<SliderState>,
    pub(crate) focus: &'a FocusHandle,
    pub(crate) muted: bool,
    pub(crate) disabled: bool,
    pub(crate) wheel_enabled: bool,
}

/// Renders the shared Popover vertical volume control with wheel scroll and
/// hoverable percentage tooltip.
pub(crate) fn render_volume_popover(
    props: VolumeControlProps<'_>,
    on_toggle_mute: impl Fn(&mut Window, &mut App) + 'static,
    on_step_volume: impl Fn(i8, bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let VolumeControlProps {
        id_prefix,
        slider,
        focus,
        muted,
        disabled,
        wheel_enabled,
    } = props;
    let value = slider.read(cx).value().start().round() as u8;
    let volume_label = crate::tr!("media.video_volume"; value = value);
    let icon = if muted || value == 0 {
        IconName::VolumeX
    } else {
        IconName::Volume2
    };
    let mute_label = if muted {
        crate::tr!("media.video_unmute")
    } else {
        crate::tr!("media.video_muted")
    };
    let ring = cx.theme().ring;
    let tooltip_slider = slider.clone();
    let trigger_id = SharedString::from(format!("{id_prefix}wallpaper-volume-trigger"));
    let popover_id = SharedString::from(format!("{id_prefix}wallpaper-volume"));
    let slider_id = SharedString::from(format!("{id_prefix}wallpaper-volume-slider"));
    let mute_id = SharedString::from(format!("{id_prefix}wallpaper-mute"));
    let wheel_id = SharedString::from(format!("{id_prefix}wallpaper-volume-wheel"));

    let mut trigger = Button::new(trigger_id)
        .ghost()
        .small()
        .icon(icon)
        .accessibility_label(volume_label);
    // Ordinary GPUI tooltips dismiss on scroll; keep this one visible so
    // the percentage can follow the wheel without moving the pointer.
    trigger.interactivity().hoverable_tooltip(move |_, cx| {
        let slider = tooltip_slider.clone();
        cx.new(|cx| {
            cx.observe(&slider, |_, _, cx| cx.notify()).detach();
            Tooltip::element(move |_, cx| {
                let value = slider.read(cx).value().start().round() as u8;
                div().child(crate::tr!("media.video_volume"; value = value))
            })
        })
        .into()
    });

    let on_step = Rc::new(on_step_volume);
    let on_dec = Rc::clone(&on_step);
    let on_inc = Rc::clone(&on_step);
    let on_wheel = Rc::clone(&on_step);

    let popover = Popover::new(popover_id)
        .anchor(Anchor::BottomCenter)
        .trigger(trigger)
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .text_xs()
                .child(format!("{value}%"))
                .child(
                    div()
                        .id(slider_id)
                        .track_focus(focus)
                        .key_context("VideoVolume")
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().transparent)
                        .focus_visible(move |style| style.border_color(ring))
                        .when(!disabled, |this| {
                            this.on_action(move |_: &DecreaseVideoVolume, window, cx| {
                                on_dec(-1, false, window, cx);
                            })
                            .on_action(
                                move |_: &IncreaseVideoVolume, window, cx| {
                                    on_inc(1, false, window, cx);
                                },
                            )
                        })
                        .child(
                            Slider::new(slider)
                                .vertical()
                                .disabled(disabled)
                                .accessibility_label(crate::tr!("media.video_volume_range")),
                        ),
                )
                .child(
                    Button::new(mute_id)
                        .ghost()
                        .small()
                        .icon(if muted {
                            IconName::VolumeX
                        } else {
                            IconName::Volume2
                        })
                        .selected(muted)
                        .tooltip(mute_label)
                        .accessibility_label(mute_label)
                        .disabled(disabled)
                        .on_click(move |_, window, cx| on_toggle_mute(window, cx)),
                ),
        );

    div()
        .id(wheel_id)
        .flex_shrink_0()
        .on_scroll(move |event: &ScrollEvent, window, cx| {
            if !wheel_enabled {
                return;
            }
            let delta = event.delta.pixel_delta(px(1.)).y;
            let step = match delta.partial_cmp(&px(0.)) {
                Some(std::cmp::Ordering::Greater) => 5,
                Some(std::cmp::Ordering::Less) => -5,
                _ => return,
            };
            cx.stop_propagation();
            on_wheel(step, true, window, cx);
        })
        .child(popover)
}

pub(crate) struct TransportNavProps {
    pub(crate) id_prefix: &'static str,
    pub(crate) can_previous: bool,
    pub(crate) can_next: bool,
    pub(crate) paused: bool,
    pub(crate) toggle_disabled: bool,
}

/// Renders `[SkipBack] [Play/Pause] [SkipForward]` transport navigation buttons.
pub(crate) fn render_transport_nav(
    props: TransportNavProps,
    on_previous: impl Fn(&mut Window, &mut App) + 'static,
    on_toggle_play: impl Fn(&mut Window, &mut App) + 'static,
    on_next: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let previous_label = crate::tr!("media.previous_wallpaper");
    let next_label = crate::tr!("media.next_wallpaper");
    let toggle_label = if props.paused {
        crate::tr!("media.resume_playback")
    } else {
        crate::tr!("media.pause_playback")
    };
    let prev_id = SharedString::from(format!("{}previous-wallpaper", props.id_prefix));
    let toggle_id = SharedString::from(format!("{}toggle-wallpaper-playback", props.id_prefix));
    let next_id = SharedString::from(format!("{}next-wallpaper", props.id_prefix));

    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .child(
            Button::new(prev_id)
                .ghost()
                .small()
                .icon(IconName::SkipBack)
                .tooltip(previous_label)
                .accessibility_label(previous_label)
                .disabled(!props.can_previous)
                .on_click(move |_, window, cx| on_previous(window, cx)),
        )
        .child(
            Button::new(toggle_id)
                .ghost()
                .small()
                .icon(if props.paused {
                    IconName::Play
                } else {
                    IconName::Pause
                })
                .tooltip(toggle_label)
                .accessibility_label(toggle_label)
                .disabled(props.toggle_disabled)
                .on_click(move |_, window, cx| on_toggle_play(window, cx)),
        )
        .child(
            Button::new(next_id)
                .ghost()
                .small()
                .icon(IconName::SkipForward)
                .tooltip(next_label)
                .accessibility_label(next_label)
                .disabled(!props.can_next)
                .on_click(move |_, window, cx| on_next(window, cx)),
        )
}

pub(crate) struct ProgressBarProps<'a> {
    pub(crate) slider: &'a Entity<SliderState>,
    pub(crate) position: f64,
    pub(crate) duration: Option<f64>,
    pub(crate) adjusting_or_seeking: bool,
    pub(crate) disabled: bool,
}

/// Renders the shared video progress bar (`进度` slider + `m:ss / m:ss`).
pub(crate) fn render_video_progress(props: ProgressBarProps<'_>, cx: &App) -> Div {
    let time = props.duration.map_or_else(
        || "--:-- / --:--".to_owned(),
        |duration| {
            let position = if props.adjusting_or_seeking {
                f64::from(props.slider.read(cx).value().start()) / 100. * duration
            } else {
                props.position
            };
            format!("{} / {}", playback_time(position), playback_time(duration))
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
            Slider::new(props.slider)
                .flex_1()
                .min_w_0()
                .disabled(props.disabled || props.duration.is_none())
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

pub(crate) struct SpeedControlProps<'a> {
    pub(crate) id: &'static str,
    pub(crate) slider: &'a Entity<SliderState>,
    pub(crate) focus: &'a FocusHandle,
    pub(crate) disabled: bool,
}

/// Renders the shared playback speed control (`倍速 x.x×` + horizontal slider).
pub(crate) fn render_video_speed(
    props: SpeedControlProps<'_>,
    on_step: impl Fn(i8, &mut Window, &mut App) + 'static,
    on_drag_state: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let tenths = (props.slider.read(cx).value().start() * 10.).round() as u8;
    let ring = cx.theme().ring;
    let on_step = Rc::new(on_step);
    let on_dec = Rc::clone(&on_step);
    let on_inc = Rc::clone(&on_step);
    let on_drag = Rc::new(on_drag_state);
    let on_down = Rc::clone(&on_drag);
    let on_up_out = Rc::clone(&on_drag);
    let on_up = Rc::clone(&on_drag);
    let focus = props.focus.clone();

    div()
        .flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .child(
            div()
                .flex_shrink_0()
                .text_xs()
                .child(crate::tr!("media.video_speed_value"; value = speed_label(tenths))),
        )
        .child(
            div()
                .id(props.id)
                .flex()
                .w(rems(7.))
                .track_focus(props.focus)
                .key_context("VideoSpeed")
                .rounded_md()
                .border_1()
                .border_color(cx.theme().transparent)
                .focus_visible(move |style| style.border_color(ring))
                .on_action(move |_: &DecreaseVideoSpeed, window, cx| on_dec(-1, window, cx))
                .on_action(move |_: &IncreaseVideoSpeed, window, cx| on_inc(1, window, cx))
                .when(!props.disabled, |this| {
                    this.capture_any_mouse_down(move |event: &MouseDownEvent, window, cx| {
                        if event.button == MouseButton::Left {
                            on_down(true, window, cx);
                            focus.focus(window, cx);
                        }
                    })
                    .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                        on_up_out(false, window, cx);
                    })
                    .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                        on_up(false, window, cx);
                    })
                })
                .child(
                    Slider::new(props.slider)
                        .disabled(props.disabled)
                        .accessibility_label(crate::tr!("media.video_speed")),
                ),
        )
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

    #[test]
    fn speed_label_formats_tenths() {
        assert_eq!(super::speed_label(1), "0.1×");
        assert_eq!(super::speed_label(10), "1.0×");
        assert_eq!(super::speed_label(25), "2.5×");
    }
}
