//! Shared video playback transport, progress, speed, and volume hover card UI.
//!
//! Used identically by Codex, Antigravity, and future targets so every target
//! exposes the exact same SkipBack / Play-Pause / SkipForward, vertical HoverCard
//! volume with click-to-mute + wheel scrolling, seekable progress bar, and playback
//! speed slider.
use gpui_kit::assets::IconName;
use gpui_kit::base::Popup;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, ThemeStyled,
    button::{Button, ButtonVariants},
    popover::Popover,
    slider::{Slider, SliderState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::{rc::Rc, time::Duration};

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
        KeyBinding::new("left", DecreaseVideoVolume, Some("VideoVolume")),
        KeyBinding::new("down", DecreaseVideoVolume, Some("VideoVolume")),
        KeyBinding::new("right", IncreaseVideoVolume, Some("VideoVolume")),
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

const VOLUME_HOVER_OPEN_DELAY: Duration = Duration::from_millis(100);
const VOLUME_HOVER_CLOSE_DELAY: Duration = Duration::from_millis(250);

struct VolumeHoverState {
    open: bool,
    open_task: Option<Task<()>>,
    close_task: Option<Task<()>>,
    epoch: usize,
    is_hovering_trigger: bool,
    is_hovering_content: bool,
    dragging_content: bool,
}

impl VolumeHoverState {
    fn new() -> Self {
        Self {
            open: false,
            open_task: None,
            close_task: None,
            epoch: 0,
            is_hovering_trigger: false,
            is_hovering_content: false,
            dragging_content: false,
        }
    }

    fn cancel_tasks(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.open_task = None;
        self.close_task = None;
    }

    fn next_epoch(&mut self) -> usize {
        self.epoch = self.epoch.wrapping_add(1);
        self.epoch
    }

    fn schedule_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_tasks();
        if self.open {
            return;
        }
        let epoch = self.next_epoch();
        self.open_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(VOLUME_HOVER_OPEN_DELAY)
                .await;
            let _ = this.update_in(cx, |state, _, cx| {
                if state.epoch == epoch && !state.open {
                    state.open = true;
                    cx.notify();
                }
            });
        }));
    }

    fn schedule_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging_content {
            self.cancel_tasks();
            return;
        }
        self.cancel_tasks();
        let epoch = self.next_epoch();
        self.close_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(VOLUME_HOVER_CLOSE_DELAY)
                .await;
            let _ = this.update_in(cx, |state, _, cx| {
                if state.epoch == epoch
                    && !state.is_hovering_trigger
                    && !state.is_hovering_content
                    && !state.dragging_content
                    && !cx.has_active_drag()
                    && state.open
                {
                    state.open = false;
                    cx.notify();
                }
            });
        }));
    }

    fn on_trigger_hover(&mut self, hovering: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.is_hovering_trigger = hovering;
        if hovering {
            self.schedule_open(window, cx);
        } else if !self.is_hovering_content {
            self.schedule_close(window, cx);
        }
    }

    fn on_content_hover(&mut self, hovering: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.is_hovering_content = hovering;
        if hovering {
            self.cancel_tasks();
        } else if !self.is_hovering_trigger {
            self.schedule_close(window, cx);
        }
    }

    fn on_content_press_start(&mut self) {
        self.dragging_content = true;
        self.cancel_tasks();
    }

    fn on_content_press_end(
        &mut self,
        inside_content: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dragging_content {
            return;
        }
        self.dragging_content = false;
        if inside_content {
            self.is_hovering_content = true;
            self.cancel_tasks();
        } else {
            self.is_hovering_content = false;
            if !self.is_hovering_trigger {
                self.schedule_close(window, cx);
            }
        }
    }
}

impl Render for VolumeHoverState {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[derive(IntoElement)]
struct VolumeHoverPopup {
    id: ElementId,
    anchor: Anchor,
    trigger: AnyElement,
    content: AnyElement,
}

impl RenderOnce for VolumeHoverPopup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| VolumeHoverState::new());
        let open = state.read(cx).open;
        let popup = Popup::new(
            self.id,
            div()
                .id("trigger")
                .child(self.trigger)
                .on_hover(window.listener_for(&state, |state, hovered, window, cx| {
                    state.on_trigger_hover(*hovered, window, cx);
                })),
        )
        .anchor(self.anchor)
        .offset(window.rem_size() * 0.25);

        if !open {
            return popup;
        }

        let horizontal = matches!(self.anchor, Anchor::LeftCenter | Anchor::RightCenter);
        popup.content(
            div()
                .id("content")
                .occlude()
                .tab_group()
                .popover_style(cx)
                .when(horizontal, |this| this.px_3().py_2())
                .when(!horizontal, |this| this.p_3())
                .on_hover(window.listener_for(&state, |state, hovered, window, cx| {
                    state.on_content_hover(*hovered, window, cx);
                }))
                .capture_any_mouse_down(window.listener_for(
                    &state,
                    |state, event: &MouseDownEvent, _, _| {
                        if event.button == MouseButton::Left {
                            state.on_content_press_start();
                        }
                    },
                ))
                .on_mouse_up(
                    MouseButton::Left,
                    window.listener_for(&state, |state, _, window, cx| {
                        state.on_content_press_end(true, window, cx);
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    window.listener_for(&state, |state, _, window, cx| {
                        state.on_content_press_end(false, window, cx);
                    }),
                )
                .child(self.content),
        )
    }
}

pub(crate) struct VolumeControlProps<'a> {
    pub(crate) id_prefix: &'static str,
    pub(crate) trigger_id: Option<&'static str>,
    pub(crate) slider: &'a Entity<SliderState>,
    pub(crate) focus: &'a FocusHandle,
    pub(crate) anchor: Anchor,
    pub(crate) muted: bool,
    pub(crate) disabled: bool,
    pub(crate) wheel_enabled: bool,
    pub(crate) compact: bool,
    pub(crate) mute_label: Option<&'static str>,
    pub(crate) unmute_label: Option<&'static str>,
}

/// Renders the shared HoverCard vertical volume control (100ms hover delay)
/// where clicking the speaker trigger directly toggles mute, dragging the
/// slider keeps the card open, and scrolling steps volume by ±5%.
pub(crate) fn render_volume_popover(
    props: VolumeControlProps<'_>,
    on_toggle_mute: impl Fn(&mut Window, &mut App) + 'static,
    on_step_volume: impl Fn(i8, bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let VolumeControlProps {
        id_prefix,
        trigger_id,
        slider,
        focus,
        anchor,
        muted,
        disabled,
        wheel_enabled,
        compact,
        mute_label,
        unmute_label,
    } = props;
    let value = slider.read(cx).value().start().round() as u8;
    let icon = if muted || value == 0 {
        IconName::VolumeX
    } else {
        IconName::Volume2
    };
    let toggle_label = if muted {
        unmute_label.unwrap_or_else(|| crate::tr!("media.video_unmute"))
    } else {
        mute_label.unwrap_or_else(|| crate::tr!("media.video_muted"))
    };
    let ring = cx.theme().ring;
    let trigger_id = match trigger_id {
        Some(explicit) => SharedString::from(explicit),
        None => SharedString::from(format!("{id_prefix}wallpaper-volume-trigger")),
    };
    let card_id = SharedString::from(format!("{id_prefix}wallpaper-volume"));
    let slider_id = SharedString::from(format!("{id_prefix}wallpaper-volume-slider"));
    let wheel_id = SharedString::from(format!("{id_prefix}wallpaper-volume-wheel"));
    let content_wheel_id = SharedString::from(format!("{id_prefix}wallpaper-volume-content-wheel"));

    let trigger = Button::new(trigger_id)
        .ghost()
        .when(compact, |button| button.small())
        .icon(icon)
        .accessibility_label(toggle_label)
        .disabled(disabled)
        .on_click(move |_, window, cx| on_toggle_mute(window, cx));

    let on_step = Rc::new(on_step_volume);
    let on_dec = Rc::clone(&on_step);
    let on_inc = Rc::clone(&on_step);
    let on_wheel = Rc::clone(&on_step);
    let on_content_wheel = Rc::clone(&on_step);

    let horizontal = matches!(anchor, Anchor::LeftCenter | Anchor::RightCenter);
    let slider_box = div()
        .id(slider_id)
        .track_focus(focus)
        .key_context("VideoVolume")
        .rounded_md()
        .border_1()
        .border_color(cx.theme().transparent)
        .focus_visible(move |style| style.border_color(ring))
        .when(horizontal, |this| this.w_32())
        .when(!disabled, |this| {
            this.on_action(move |_: &DecreaseVideoVolume, window, cx| {
                on_dec(-1, false, window, cx);
            })
            .on_action(move |_: &IncreaseVideoVolume, window, cx| {
                on_inc(1, false, window, cx);
            })
        })
        .child(
            Slider::new(slider)
                .when(!horizontal, |slider| slider.vertical())
                .disabled(disabled)
                .accessibility_label(crate::tr!("media.video_volume_range")),
        );

    let content = div()
        .id(content_wheel_id)
        .flex()
        .when(horizontal, |this| this.flex_row())
        .when(!horizontal, |this| this.flex_col())
        .items_center()
        .gap_2()
        .text_xs()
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
            on_content_wheel(step, true, window, cx);
        });
    let content = if horizontal {
        content.child(slider_box).child(
            div()
                .w_8()
                .flex_shrink_0()
                .text_right()
                .child(format!("{value}%")),
        )
    } else {
        content.child(format!("{value}%")).child(slider_box)
    };

    let card = VolumeHoverPopup {
        id: card_id.into(),
        anchor,
        trigger: trigger.into_any_element(),
        content: content.into_any_element(),
    };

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
        .child(card)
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

/// Renders the shared video progress bar (slider + `m:ss / m:ss`).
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
        .w(rems(11.))
        .flex_shrink_0()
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

/// Renders the shared playback speed control as an upward Popover with a
/// vertical slider, keyboard stepping, wheel stepping, and a 1.0× reset button.
pub(crate) fn render_video_speed(
    props: SpeedControlProps<'_>,
    on_step: impl Fn(i8, &mut Window, &mut App) + 'static,
    on_drag_state: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let tenths = (props.slider.read(cx).value().start() * 10.).round() as u8;
    let label = speed_label(tenths);
    let ring = cx.theme().ring;
    let on_step = Rc::new(on_step);
    let on_dec = Rc::clone(&on_step);
    let on_inc = Rc::clone(&on_step);
    let on_wheel = Rc::clone(&on_step);
    let on_reset = Rc::clone(&on_step);
    let on_drag = Rc::new(on_drag_state);
    let on_down = Rc::clone(&on_drag);
    let on_up_out = Rc::clone(&on_drag);
    let on_up = Rc::clone(&on_drag);
    let focus = props.focus.clone();
    let tooltip_slider = props.slider.clone();
    let disabled = props.disabled;

    let trigger_id = SharedString::from(format!("{}-trigger", props.id));
    let popover_id = SharedString::from(format!("{}-popover", props.id));
    let slider_id = SharedString::from(format!("{}-slider", props.id));
    let reset_id = SharedString::from(format!("{}-reset", props.id));
    let wheel_id = SharedString::from(format!("{}-wheel", props.id));

    let trigger_label: SharedString = if tenths == DEFAULT_VIDEO_SPEED_TENTHS {
        crate::tr!("media.video_speed_short").into()
    } else {
        label.clone().into()
    };

    let mut trigger = Button::new(trigger_id)
        .ghost()
        .small()
        .label(trigger_label)
        .accessibility_label(crate::tr!("media.video_speed_value"; value = label))
        .disabled(disabled);
    trigger.interactivity().hoverable_tooltip(move |_, cx| {
        let slider = tooltip_slider.clone();
        cx.new(|cx| {
            cx.observe(&slider, |_, _, cx| cx.notify()).detach();
            Tooltip::element(move |_, cx| {
                let tenths = (slider.read(cx).value().start() * 10.).round() as u8;
                div().child(crate::tr!("media.video_speed_value"; value = speed_label(tenths)))
            })
        })
        .into()
    });

    let reset_delta = DEFAULT_VIDEO_SPEED_TENTHS as i8 - tenths as i8;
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
                .child(label)
                .child(
                    div()
                        .id(slider_id)
                        .track_focus(props.focus)
                        .key_context("VideoSpeed")
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().transparent)
                        .focus_visible(move |style| style.border_color(ring))
                        .when(!disabled, |this| {
                            this.on_action(move |_: &DecreaseVideoSpeed, window, cx| {
                                on_dec(-1, window, cx)
                            })
                            .on_action(move |_: &IncreaseVideoSpeed, window, cx| {
                                on_inc(1, window, cx)
                            })
                            .capture_any_mouse_down(move |event: &MouseDownEvent, window, cx| {
                                if event.button == MouseButton::Left {
                                    on_down(true, window, cx);
                                    focus.focus(window, cx);
                                }
                            })
                            .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                                on_up_out(false, window, cx);
                            })
                            .on_mouse_up(
                                MouseButton::Left,
                                move |_, window, cx| {
                                    on_up(false, window, cx);
                                },
                            )
                        })
                        .child(
                            Slider::new(props.slider)
                                .vertical()
                                .disabled(disabled)
                                .accessibility_label(crate::tr!("media.video_speed")),
                        ),
                )
                .child(
                    Button::new(reset_id)
                        .ghost()
                        .small()
                        .icon(IconName::RotateCcw)
                        .tooltip(crate::tr!("media.video_speed_reset"))
                        .accessibility_label(crate::tr!("media.video_speed_reset"))
                        .disabled(disabled || tenths == DEFAULT_VIDEO_SPEED_TENTHS)
                        .on_click(move |_, window, cx| on_reset(reset_delta, window, cx)),
                ),
        );

    div()
        .id(wheel_id)
        .flex_shrink_0()
        .on_scroll(move |event: &ScrollEvent, window, cx| {
            if disabled {
                return;
            }
            let delta = event.delta.pixel_delta(px(1.)).y;
            let step = match delta.partial_cmp(&px(0.)) {
                Some(std::cmp::Ordering::Greater) => 1,
                Some(std::cmp::Ordering::Less) => -1,
                _ => return,
            };
            cx.stop_propagation();
            on_wheel(step, window, cx);
        })
        .child(popover)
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
