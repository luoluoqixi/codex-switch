use super::*;
use crate::media_library::quality::{SceneAntialiasing, SceneDetail, WallpaperQuality};

impl SettingsWindow {
    pub(super) fn render_performance_settings(&self, busy: bool, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .children(
                cfg!(any(windows, target_os = "macos"))
                    .then(|| rendering_settings(self.wallpaper_performance, busy, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child(crate::tr!("settings_window.playback_performance")),
                    )
                    .child(picker(
                        ("gif-fps", crate::tr!("settings_window.gif_fps")),
                        self.gif_fps,
                        Settings::GIF_FRAME_RATES.map(|fps| (fps, format!("{fps} FPS").into())),
                        |this, value| this.gif_fps = value,
                        busy,
                        cx,
                    ))
                    .child(
                        Checkbox::new("wallpaper-preview-hover-only")
                            .label(crate::tr!("settings_window.wallpaper_preview_hover_only"))
                            .checked(self.wallpaper_preview_hover_only)
                            .disabled(busy)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                this.wallpaper_preview_hover_only = *checked;
                                this.error.clear();
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("pause-wallpaper-in-background")
                            .label(crate::tr!("settings_window.pause_wallpaper_in_background"))
                            .checked(!self.background_playback)
                            .disabled(busy)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.background_playback = !*checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(crate::tr!(
                                "settings_window.pause_wallpaper_in_background_help"
                            )),
                    ),
            )
    }
}

fn rendering_settings(
    performance: WallpaperPerformance,
    busy: bool,
    cx: &Context<SettingsWindow>,
) -> Div {
    let details =
        || follow_quality(SceneDetail::ALL.map(|detail| (detail, detail_label(detail).into())));
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .child(crate::tr!("settings_window.wallpaper_rendering")),
                )
                .child(picker(
                    (
                        "wallpaper-quality",
                        crate::tr!("settings_window.wallpaper_quality"),
                    ),
                    performance.quality,
                    WallpaperQuality::ALL.map(|quality| (quality, quality_label(quality).into())),
                    |p, value| p.wallpaper_performance.quality = value,
                    busy,
                    cx,
                ))
                .child(picker(
                    (
                        "wallpaper-frame-rate",
                        crate::tr!("settings_window.wallpaper_frame_rate"),
                    ),
                    performance.fps,
                    follow_quality(
                        WallpaperPerformance::FRAME_RATES
                            .map(|fps| (fps, format!("{fps} FPS").into())),
                    ),
                    |p, value| p.wallpaper_performance.fps = value,
                    busy,
                    cx,
                ))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::tr!("settings_window.wallpaper_quality_help")),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .child(crate::tr!("settings_window.scene_rendering")),
                )
                .child(picker(
                    (
                        "scene-particles",
                        crate::tr!("settings_window.scene_particles"),
                    ),
                    performance.particles,
                    details(),
                    |p, value| p.wallpaper_performance.particles = value,
                    busy,
                    cx,
                ))
                .child(picker(
                    (
                        "scene-post-processing",
                        crate::tr!("settings_window.scene_post_processing"),
                    ),
                    performance.post_processing,
                    details(),
                    |p, value| p.wallpaper_performance.post_processing = value,
                    busy,
                    cx,
                ))
                .child(picker(
                    (
                        "scene-video-texture",
                        crate::tr!("settings_window.scene_video_texture"),
                    ),
                    performance.video_texture_percent,
                    follow_quality(WallpaperPerformance::VIDEO_TEXTURE_PERCENTS.map(|percent| {
                        (
                            percent,
                            if percent == 0 {
                                crate::tr!("settings_window.wallpaper_adaptive").into()
                            } else {
                                format!("{percent}%").into()
                            },
                        )
                    })),
                    |p, value| p.wallpaper_performance.video_texture_percent = value,
                    busy,
                    cx,
                ))
                .child(picker(
                    (
                        "scene-antialiasing",
                        crate::tr!("settings_window.scene_antialiasing"),
                    ),
                    performance.antialiasing,
                    follow_quality(SceneAntialiasing::ALL.map(|mode| {
                        (
                            mode,
                            match mode {
                                SceneAntialiasing::Off => detail_label(SceneDetail::Off),
                                SceneAntialiasing::Fxaa => "FXAA",
                                SceneAntialiasing::Msaa2 => "MSAA 2x",
                                SceneAntialiasing::Msaa4 => "MSAA 4x",
                            }
                            .into(),
                        )
                    })),
                    |p, value| p.wallpaper_performance.antialiasing = value,
                    busy,
                    cx,
                )),
        )
}

fn follow_quality<T>(
    options: impl IntoIterator<Item = (T, SharedString)>,
) -> impl Iterator<Item = (Option<T>, SharedString)> {
    std::iter::once((
        None,
        crate::tr!("settings_window.wallpaper_follow_quality").into(),
    ))
    .chain(
        options
            .into_iter()
            .map(|(value, label)| (Some(value), label)),
    )
}

fn picker<T: Copy + Eq + 'static>(
    (id, label): (&'static str, &'static str),
    selected: T,
    options: impl IntoIterator<Item = (T, SharedString)>,
    set: fn(&mut SettingsWindow, T),
    busy: bool,
    cx: &Context<SettingsWindow>,
) -> Div {
    let options: Vec<_> = options.into_iter().collect();
    let value_label = options
        .iter()
        .find(|(value, _)| *value == selected)
        .map(|(_, label)| label.clone())
        .unwrap_or_default();
    let view = cx.entity().downgrade();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(div().flex_1().min_w_0().text_sm().child(label))
        .child(
            Button::new(id)
                .outline()
                .small()
                .w_40()
                .flex_shrink_0()
                .justify_between()
                .label(value_label)
                .icon(IconName::ChevronDown)
                .accessibility_label(label)
                .disabled(busy)
                .dropdown_menu(move |menu, _, _| {
                    options.iter().fold(menu, |menu, (value, label)| {
                        let (view, value) = (view.clone(), *value);
                        menu.item(
                            PopupMenuItem::new(label.clone())
                                .checked(value == selected)
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        if !this.operation_pending(cx) {
                                            set(this, value);
                                            this.error.clear();
                                            cx.notify();
                                        }
                                    });
                                }),
                        )
                    })
                }),
        )
}

fn quality_label(quality: WallpaperQuality) -> &'static str {
    match quality {
        WallpaperQuality::Low => crate::tr!("settings_window.wallpaper_quality_low"),
        WallpaperQuality::Balanced => crate::tr!("settings_window.wallpaper_quality_balanced"),
        WallpaperQuality::High => crate::tr!("settings_window.wallpaper_quality_high"),
        WallpaperQuality::Original => crate::tr!("settings_window.wallpaper_quality_original"),
    }
}

fn detail_label(detail: SceneDetail) -> &'static str {
    match detail {
        SceneDetail::Off => crate::tr!("settings_window.wallpaper_detail_off"),
        SceneDetail::Low => crate::tr!("settings_window.wallpaper_detail_low"),
        SceneDetail::Medium => crate::tr!("settings_window.wallpaper_detail_medium"),
        SceneDetail::High => crate::tr!("settings_window.wallpaper_detail_high"),
    }
}
