//! Native modal window for adjusting Antigravity wallpaper framing and live effects.
//!
//! Shares per-file `Framing` persistence with Codex via `MediaLibrary::save_framing`
//! while syncing live effect sliders (`panel`, `wallpaper_reveal`, `composer`,
//! `composer_occluded`, `blur`) directly into `AntigravityPanel`.
use super::{
    themes::{AntigravityThemeEffects, MAX_BLUR_PX},
    view::AntigravityPanel,
};
use crate::media_library::{Framing, FramingMode, MediaLibrary};
use gpui_kit::component::{
    ActiveTheme, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    radio::{Radio, RadioGroup},
    scroll::ScrollableElement,
    slider::{Slider, SliderEvent, SliderState},
};
use gpui_kit::*;
use std::path::PathBuf;

actions!(ag_framing_window, [Close]);

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Close, Some("AgFramingWindow"))]);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn open(
    panel: Entity<AntigravityPanel>,
    parent: AnyWindowHandle,
    media_library_path: PathBuf,
    playback_path: PathBuf,
    item_name: String,
    initial_framing: Framing,
    initial_effects: AntigravityThemeEffects,
    cx: &mut App,
) {
    cx.defer(move |cx| {
        if crate::platform::native_modal::activate(cx) {
            return;
        }
        if let Some(existing) = panel.read(cx).framing_window() {
            if existing
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                return;
            }
            panel.update(cx, |this, _| this.set_framing_window(None));
        }
        let default_size = size(px(540.), px(520.));
        let minimum_size = size(px(460.), px(420.));
        let (bounds, display_id) =
            crate::app::window::window_placement::centered_on_main(default_size, cx);
        let title = format!("{} — {}", crate::tr!("media.adjust"), item_name);
        let options = WindowOptions {
            show: false,
            focus: false,
            is_minimizable: false,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id,
            window_min_size: Some(minimum_size),
            ..crate::app::window::window_chrome::options(title)
        };
        let panel_ref = panel.clone();
        let opened = open_window(options, cx, move |window, cx| {
            crate::app::appearance::watch(window, cx);
            cx.new(|cx| {
                FramingWindow::new(
                    panel_ref.clone(),
                    media_library_path,
                    playback_path,
                    item_name,
                    initial_framing,
                    initial_effects,
                    window,
                    cx,
                )
            })
        })
        .and_then(|(handle, _)| {
            let result = crate::platform::native_modal::attach(parent, handle, cx);
            if let Err(error) = result {
                let _ = cx.update_window(handle, |_, window, _| window.remove_window());
                return Err(error);
            }
            let _ = cx.update_window(handle, |_, window, _| window.activate_window());
            Ok(handle)
        });
        match opened {
            Ok(handle) => {
                panel.update(cx, |this, _| this.set_framing_window(Some(handle)));
            }
            Err(error) => {
                panel.update(cx, |this, cx| {
                    this.report_shell_error(format!("{error:#}"), cx);
                });
            }
        }
    });
}

struct FramingWindow {
    panel: Entity<AntigravityPanel>,
    media_library_path: PathBuf,
    playback_path: PathBuf,
    item_name: String,
    focus: FocusHandle,
    framing: Framing,
    effects: AntigravityThemeEffects,
    zoom_slider: Entity<SliderState>,
    x_slider: Entity<SliderState>,
    y_slider: Entity<SliderState>,
    panel_slider: Entity<SliderState>,
    reveal_slider: Entity<SliderState>,
    composer_slider: Entity<SliderState>,
    composer_occluded_slider: Entity<SliderState>,
    blur_slider: Entity<SliderState>,
    _subscriptions: Vec<Subscription>,
}

impl FramingWindow {
    #[allow(clippy::too_many_arguments)]
    fn new(
        panel: Entity<AntigravityPanel>,
        media_library_path: PathBuf,
        playback_path: PathBuf,
        item_name: String,
        framing: Framing,
        effects: AntigravityThemeEffects,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let make = |min: f32, max: f32, value: f32, cx: &mut Context<Self>| {
            cx.new(|_| {
                SliderState::new()
                    .min(min)
                    .max(max)
                    .step(1.)
                    .default_value(value)
            })
        };
        let zoom_slider = make(100., 300., (framing.zoom * 100.).round(), cx);
        let x_slider = make(0., 100., (framing.x * 100.).round(), cx);
        let y_slider = make(0., 100., (framing.y * 100.).round(), cx);
        let panel_slider = make(0., 100., f32::from(effects.transparency), cx);
        let reveal_slider = make(0., 100., f32::from(effects.wallpaper_reveal), cx);
        let composer_slider = make(0., 100., f32::from(effects.composer_transparency), cx);
        let composer_occluded_slider = make(
            0.,
            100.,
            f32::from(effects.composer_occluded_transparency),
            cx,
        );
        let blur_slider = make(
            0.,
            f32::from(MAX_BLUR_PX),
            f32::from(effects.wallpaper_blur),
            cx,
        );

        let sliders = [
            &zoom_slider,
            &x_slider,
            &y_slider,
            &panel_slider,
            &reveal_slider,
            &composer_slider,
            &composer_occluded_slider,
            &blur_slider,
        ];
        let subscriptions = sliders
            .into_iter()
            .map(|slider| {
                cx.subscribe(slider, |this, _, event: &SliderEvent, cx| match event {
                    SliderEvent::Change(_) => {
                        this.sync_from_sliders(cx);
                        cx.notify();
                    }
                    SliderEvent::Release(_) => {
                        this.sync_from_sliders(cx);
                        this.commit(cx);
                    }
                })
            })
            .collect();

        let owner = panel.clone();
        window.on_window_should_close(cx, move |window, cx| {
            let handle = window.window_handle();
            owner.update(cx, |panel, _| panel.clear_framing_window(handle));
            crate::platform::native_modal::release(handle, cx);
            true
        });

        let focus = cx.focus_handle();
        focus.focus(window, cx);

        Self {
            panel,
            media_library_path,
            playback_path,
            item_name,
            focus,
            framing,
            effects,
            zoom_slider,
            x_slider,
            y_slider,
            panel_slider,
            reveal_slider,
            composer_slider,
            composer_occluded_slider,
            blur_slider,
            _subscriptions: subscriptions,
        }
    }

    fn sync_from_sliders(&mut self, cx: &App) {
        let val = |s: &Entity<SliderState>| s.read(cx).value().start();
        self.framing.zoom = (val(&self.zoom_slider) / 100.0).clamp(1.0, 3.0);
        self.framing.x = (val(&self.x_slider) / 100.0).clamp(0.0, 1.0);
        self.framing.y = (val(&self.y_slider) / 100.0).clamp(0.0, 1.0);
        self.effects.transparency = val(&self.panel_slider).round().clamp(0.0, 100.0) as u8;
        self.effects.wallpaper_reveal = val(&self.reveal_slider).round().clamp(0.0, 100.0) as u8;
        self.effects.composer_transparency =
            val(&self.composer_slider).round().clamp(0.0, 100.0) as u8;
        self.effects.composer_occluded_transparency = val(&self.composer_occluded_slider)
            .round()
            .clamp(0.0, 100.0) as u8;
        self.effects.wallpaper_blur = val(&self.blur_slider)
            .round()
            .clamp(0.0, f32::from(MAX_BLUR_PX)) as u8;
        self.effects.framing = self.framing;
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = MediaLibrary::new(self.media_library_path.clone())
            .save_framing(&self.playback_path, self.framing)
        {
            self.panel.update(cx, |panel, cx| {
                panel.report_shell_error(format!("{error:#}"), cx);
            });
            return;
        }
        let playback_path = self.playback_path.clone();
        let framing = self.framing;
        let effects = self.effects.clone();
        self.panel.update(cx, |panel, cx| {
            panel.apply_framing_and_effects(playback_path, framing, effects, cx);
        });
    }

    fn reset_framing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.framing = Framing::default();
        self.zoom_slider
            .update(cx, |s, cx| s.set_value(100., window, cx));
        self.x_slider
            .update(cx, |s, cx| s.set_value(50., window, cx));
        self.y_slider
            .update(cx, |s, cx| s.set_value(50., window, cx));
        self.effects.framing = self.framing;
        self.commit(cx);
        cx.notify();
    }

    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = window.window_handle();
        self.panel
            .update(cx, |panel, _| panel.clear_framing_window(handle));
        crate::platform::native_modal::release(handle, cx);
        window.remove_window();
    }
}

impl Render for FramingWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let zoom_pct = (self.framing.zoom * 100.0).round() as u16;
        let x_pct = (self.framing.x * 100.0).round() as u8;
        let y_pct = (self.framing.y * 100.0).round() as u8;
        let selected_mode = FramingMode::ALL
            .iter()
            .position(|m| *m == self.framing.mode)
            .unwrap_or(0);

        div()
            .key_context("AgFramingWindow")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Close, window, cx| this.close_window(window, cx)))
            .v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .id("ag-framing-scroll")
                    .p_4()
                    .gap_4()
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .font_semibold()
                                    .truncate()
                                    .child(self.item_name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(crate::tr!("media.adjust_help")),
                            ),
                    )
                    // Framing mode + Flip
                    .child(
                        div()
                            .v_flex()
                            .gap_3()
                            .pt_2()
                            .border_t_1()
                            .border_color(border)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .child(
                                        RadioGroup::horizontal("ag-framing-mode")
                                            .selected_index(Some(selected_mode))
                                            .on_click(cx.listener(|this, index: &usize, _, cx| {
                                                if let Some(mode) = FramingMode::ALL.get(*index) {
                                                    this.framing.mode = *mode;
                                                    this.effects.framing = this.framing;
                                                    this.commit(cx);
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                Radio::new("ag-fit-cover")
                                                    .label(crate::tr!("media.cover")),
                                            )
                                            .child(
                                                Radio::new("ag-fit-contain")
                                                    .label(crate::tr!("media.contain")),
                                            )
                                            .child(
                                                Radio::new("ag-fit-stretch")
                                                    .label(crate::tr!("media.stretch")),
                                            ),
                                    )
                                    .child(
                                        Checkbox::new("ag-framing-flip")
                                            .label(crate::tr!("media.flip_horizontal"))
                                            .checked(self.framing.flip_horizontal)
                                            .on_click(cx.listener(
                                                |this, checked: &bool, _, cx| {
                                                    this.framing.flip_horizontal = *checked;
                                                    this.effects.framing = this.framing;
                                                    this.commit(cx);
                                                    cx.notify();
                                                },
                                            )),
                                    ),
                            )
                            .child(modal_slider_row(
                                crate::tr!("media.zoom"),
                                format!("{zoom_pct}%"),
                                &self.zoom_slider,
                                muted,
                            ))
                            .child(modal_slider_row(
                                crate::tr!("theme_editor.focus_x"),
                                format!("{x_pct}%"),
                                &self.x_slider,
                                muted,
                            ))
                            .child(modal_slider_row(
                                crate::tr!("theme_editor.focus_y"),
                                format!("{y_pct}%"),
                                &self.y_slider,
                                muted,
                            )),
                    )
                    // Live effects (same sliders as main strip)
                    .child(
                        div()
                            .v_flex()
                            .gap_3()
                            .pt_3()
                            .border_t_1()
                            .border_color(border)
                            .child(modal_slider_row(
                                crate::tr!("theme_editor.panel_transparency"),
                                format!("{}%", self.effects.transparency),
                                &self.panel_slider,
                                muted,
                            ))
                            .child(modal_slider_row(
                                crate::tr!("theme_editor.wallpaper_transparency"),
                                format!("{}%", self.effects.wallpaper_reveal),
                                &self.reveal_slider,
                                muted,
                            ))
                            .child(modal_slider_row(
                                crate::tr!("theme_editor.composer_transparency"),
                                format!("{}%", self.effects.composer_transparency),
                                &self.composer_slider,
                                muted,
                            ))
                            .child(modal_slider_row(
                                crate::tr!("theme_editor.composer_occluded_transparency"),
                                format!("{}%", self.effects.composer_occluded_transparency),
                                &self.composer_occluded_slider,
                                muted,
                            ))
                            .child(modal_slider_row(
                                crate::tr!("antigravity.theme_blur"),
                                format!("{}px", self.effects.wallpaper_blur),
                                &self.blur_slider,
                                muted,
                            )),
                    ),
            )
            // Footer
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        Button::new("ag-framing-reset")
                            .outline()
                            .small()
                            .label(crate::tr!("media.reset"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.reset_framing(window, cx);
                            })),
                    )
                    .child(
                        Button::new("ag-framing-close")
                            .primary()
                            .small()
                            .label(crate::tr!("media.close"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_window(window, cx);
                            })),
                    ),
            )
    }
}

fn modal_slider_row(
    label: &'static str,
    readout: String,
    slider: &Entity<SliderState>,
    muted: Hsla,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .w(px(140.))
                .flex_shrink_0()
                .text_xs()
                .text_color(muted)
                .truncate()
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Slider::new(slider).w_full().accessibility_label(label)),
        )
        .child(div().w_12().text_right().text_xs().child(readout))
}
