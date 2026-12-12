use super::{GifFps, GifOptions, THUMBNAIL_SIZE, ThemeThumbnail, ThumbnailSource};
use gpui_kit::{
    App, Corners, EntityId, Global, ObjectFit, Styled, Task, Window, canvas, component::ActiveTheme,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    time::{Duration, Instant},
};

// GPUI's animated img requests a redraw on every display refresh, even when
// the GIF frame hasn't changed. Coalesce all visible previews into one wakeup.
fn fps(cx: &App) -> u8 {
    cx.try_global::<GifFps>().map_or(
        crate::persistence::settings::Settings::DEFAULT_GIF_FPS,
        |v| v.0,
    )
}
#[derive(Default)]
struct Previews {
    pending: HashSet<EntityId>,
    timer: Option<(Instant, Task<()>)>,
    users: HashMap<ThumbnailSource, usize>,
    idle: VecDeque<IdlePreview>,
}
impl Global for Previews {}

fn schedule(window: &Window, cx: &mut App, delay: Duration) {
    // Do not stagger wakeups for previews that finished loading a few ms apart.
    let delay = delay.max(Duration::from_secs_f64(1.0 / f64::from(fps(cx))));
    let deadline = Instant::now() + delay;
    let previews = cx.default_global::<Previews>();
    previews.pending.insert(window.current_view());
    if previews
        .timer
        .as_ref()
        .is_some_and(|(due, _)| *due <= deadline)
    {
        return;
    }
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(delay).await;
        cx.update(|cx| {
            let previews = cx.default_global::<Previews>();
            previews.timer = None;
            for view in std::mem::take(&mut previews.pending) {
                cx.notify(view);
            }
        });
    });
    cx.default_global::<Previews>().timer = Some((deadline, task));
}

const SETTLE: Duration = Duration::from_millis(100);
const KEEP_ALIVE: Duration = Duration::from_secs(1);
const IDLE_BYTES: usize = 16 * 1024 * 1024;

struct IdlePreview {
    source: ThumbnailSource,
    bytes: usize,
    _expiry: Task<()>,
    _visibility: gpui_kit::Subscription,
}

#[derive(Default)]
struct Playback {
    // Dropping a virtualized card must unsubscribe even if the window never loses focus.
    observers: Option<[gpui_kit::Subscription; 2]>,
    position: Option<gpui_kit::Pixels>,
    settle: Option<Task<()>>,
    visibility: Option<gpui_kit::Subscription>,
    retained: bool,
    ends: Vec<Duration>,
    elapsed: Duration,
    last: Option<Instant>,
}
impl Playback {
    fn advance(
        &mut self,
        now: Option<Instant>,
        interval: Duration,
        count: usize,
        delay: impl Fn(usize) -> Duration,
    ) -> (usize, Duration) {
        if self.ends.is_empty() {
            let mut total = Duration::ZERO;
            for i in 0..count {
                total += delay(i).max(Duration::from_millis(10));
                self.ends.push(total);
            }
        }
        if let (Some(now), Some(last)) = (now, self.last) {
            let delta = now.saturating_duration_since(last);
            // Pointer and layout updates can repaint before the animation timer fires.
            if delta < interval {
                let index = self.ends.partition_point(|end| *end <= self.elapsed);
                return (
                    index,
                    (self.ends[index] - self.elapsed).max(interval) - delta,
                );
            }
            self.elapsed += delta;
            let cycle = self.ends[count - 1];
            if self.elapsed >= cycle {
                self.elapsed =
                    Duration::from_nanos((self.elapsed.as_nanos() % cycle.as_nanos()) as u64);
            }
        }
        self.last = now;
        let index = self.ends.partition_point(|end| *end <= self.elapsed);
        (index, (self.ends[index] - self.elapsed).max(interval))
    }
}

fn discard(source: &ThumbnailSource, window: Option<&mut Window>, cx: &mut App) {
    if let Some(Ok(image)) = cx.fetch_asset::<ThemeThumbnail>(source) {
        cx.drop_image(image, window);
    }
    cx.remove_asset::<ThemeThumbnail>(source);
}

fn expire(source: &ThumbnailSource, window: Option<&mut Window>, cx: &mut App) {
    let idle = &mut cx.default_global::<Previews>().idle;
    if let Some(index) = idle.iter().position(|entry| &entry.source == source) {
        idle.remove(index);
        discard(source, window, cx);
    }
}

fn release(
    source: ThumbnailSource,
    window: Option<&mut Window>,
    visibility: Option<gpui_kit::Subscription>,
    cx: &mut App,
) {
    let users = &mut cx.default_global::<Previews>().users;
    let Some(count) = users.get_mut(&source) else {
        return;
    };
    *count -= 1;
    if *count != 0 {
        return;
    }
    users.remove(&source);
    // Only keep completed animations after scrolling. Hiding bypasses the grace period.
    let Some(visibility) = visibility else {
        return discard(&source, window, cx);
    };
    let Some(Ok(image)) = cx.fetch_asset::<ThemeThumbnail>(&source) else {
        cx.remove_asset::<ThemeThumbnail>(&source);
        return;
    };
    let bytes = (0..image.frame_count())
        .map(|i| image.as_bytes(i).map_or(0, |b| b.len()))
        .sum::<usize>();
    if bytes > IDLE_BYTES || image.frame_count() <= 1 {
        return discard(&source, window, cx);
    }
    let key = source.clone();
    let expiry = cx.spawn(async move |cx| {
        cx.background_executor().timer(KEEP_ALIVE).await;
        cx.update(|cx| expire(&key, None, cx));
    });
    cx.default_global::<Previews>().idle.push_back(IdlePreview {
        source,
        bytes,
        _expiry: expiry,
        _visibility: visibility,
    });
    loop {
        let idle = &mut cx.default_global::<Previews>().idle;
        if idle.len() <= 8 && idle.iter().map(|item| item.bytes).sum::<usize>() <= IDLE_BYTES {
            break;
        }
        let oldest = idle.pop_front().unwrap();
        discard(&oldest.source, None, cx);
    }
}

pub(super) fn render(mut source: ThumbnailSource) -> impl gpui_kit::IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            if !window.is_visible() || !bounds.intersects(&window.content_mask().bounds) {
                return;
            }
            // Use two physical-pixel buckets so resizing doesn't trigger a decode per pixel.
            let side = f32::from(bounds.size.width.max(bounds.size.height)) * window.scale_factor();
            source.gif = Some(GifOptions {
                side: if side <= 192. { 192 } else { THUMBNAIL_SIZE },
                fps: fps(cx),
            });
            let mut hash = DefaultHasher::new();
            source.hash(&mut hash);
            let state = window.use_keyed_state(("gif-preview", hash.finish()), cx, |window, cx| {
                let key = source.clone();
                let visibility = cx.observe_window_visibility(
                    window,
                    move |state: &mut Playback, visibility, window, cx| {
                        if !visibility.is_visible() {
                            if state.retained {
                                release(key.clone(), Some(window), None, cx);
                            }
                            *state = Playback {
                                observers: state.observers.take(),
                                ..Playback::default()
                            };
                        }
                        cx.notify();
                    },
                );
                let key = source.clone();
                cx.on_release(move |state, cx| {
                    if state.retained {
                        release(key, None, state.visibility.take(), cx);
                    }
                })
                .detach();
                let activation =
                    cx.observe_window_activation(window, |state: &mut Playback, _, cx| {
                        state.last = None;
                        cx.notify();
                    });
                Playback {
                    observers: Some([visibility, activation]),
                    ..Playback::default()
                }
            });
            if !state.read(cx).retained {
                let previews = cx.default_global::<Previews>();
                let cached = previews.idle.iter().position(|item| item.source == source);
                if cached.is_some()
                    || previews.users.contains_key(&source)
                    || (state.read(cx).position == Some(bounds.origin.y)
                        && state.read(cx).settle.is_none())
                {
                    let previews = cx.default_global::<Previews>();
                    if let Some(index) = cached {
                        previews.idle.remove(index);
                    }
                    *previews.users.entry(source.clone()).or_default() += 1;
                    let key = source.clone();
                    state.update(cx, |s, _| {
                        s.retained = true;
                        s.settle = None;
                        // This subscription follows the cached image after the card is gone.
                        s.visibility = Some(window.observe_window_visibility(
                            move |visibility, window, cx| {
                                if !visibility.is_visible() {
                                    expire(&key, Some(window), cx);
                                }
                            },
                        ));
                    });
                } else {
                    // A long scroll can keep a card visible for many frames while it moves.
                    let view = window.current_view();
                    state.update(cx, |s, cx| {
                        s.position = Some(bounds.origin.y);
                        if s.settle.is_some() {
                            return;
                        }
                        let mut position = s.position;
                        s.settle = Some(cx.spawn(async move |this, cx| {
                            loop {
                                cx.background_executor().timer(SETTLE).await;
                                let done = this.update(cx, |s, cx| {
                                    if position != s.position {
                                        position = s.position;
                                        return false;
                                    }
                                    s.settle = None;
                                    gpui_kit::App::notify(cx, view);
                                    true
                                });
                                if !matches!(done, Ok(false)) {
                                    break;
                                }
                            }
                        }));
                    });
                }
            }
            let animation = state
                .read(cx)
                .retained
                .then(|| window.use_asset::<ThemeThumbnail>(&source, cx))
                .flatten();
            let image = match animation {
                Some(Ok(image)) => image,
                _ => {
                    let poster = ThumbnailSource {
                        gif: None,
                        ..source
                    };
                    let Some(Ok(image)) = window.use_asset::<ThemeThumbnail>(&poster, cx) else {
                        return;
                    };
                    image
                }
            };
            let index = if image.frame_count() > 1 {
                let now = (window.is_window_active() && !cx.reduce_motion()).then(Instant::now);
                let interval = Duration::from_secs_f64(1.0 / f64::from(fps(cx)));
                let (index, remaining) = state.update(cx, |state, _| {
                    state.advance(now, interval, image.frame_count(), |i| {
                        image.delay(i).into()
                    })
                });
                if now.is_some() {
                    schedule(window, cx, remaining);
                }
                index
            } else {
                0
            };
            let fit = ObjectFit::Cover.get_bounds(bounds, image.size(index));
            let _ = window.paint_image(
                bounds,
                fit,
                Corners::all(cx.theme().radius),
                image,
                index,
                false,
            );
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::super::{MediaMode, PreviewSize, ThemePreview};
    use super::*;
    use gpui_kit::{
        AppContext, Context, IntoElement, ParentElement, Render, TestAppContext, div, open_window,
        px, test::TestWindowExt,
    };

    #[test]
    fn frame_deadlines_skip_missed_cycles_and_pause_while_inactive() {
        let mut playback = Playback::default();
        let start = Instant::now();
        let ms = Duration::from_millis;
        let mut frame = |t: Option<u64>| {
            playback.advance(t.map(|t| start + ms(t)), Duration::ZERO, 3, |i| {
                ms([100, 200, 0][i])
            })
        };
        assert_eq!(frame(Some(0)), (0, ms(100)));
        assert_eq!(frame(Some(100)), (1, ms(200)));
        assert_eq!(frame(Some(925)), (2, ms(5)));
        assert_eq!(frame(None), (2, ms(5)));
        assert_eq!(frame(Some(3000)), (2, ms(5)));
        assert_eq!(frame(Some(3005)), (0, ms(100)));
    }

    #[test]
    fn pointer_repaints_do_not_bypass_the_frame_limit() {
        let mut playback = Playback::default();
        let start = Instant::now();
        let ms = Duration::from_millis;
        let mut frame = |t| playback.advance(Some(start + ms(t)), ms(100), 3, |_| ms(40));
        assert_eq!(frame(0), (0, ms(100)));
        assert_eq!(frame(50), (0, ms(50)));
        assert_eq!(frame(99), (0, ms(1)));
        assert_eq!(frame(100), (2, ms(100)));
    }

    struct Fixture(Option<ThumbnailSource>);
    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size(px(200.))
                .children(self.0.clone().map(super::render))
        }
    }

    #[gpui_kit::test]
    fn removing_preview_releases_animated_asset(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview.gif");
        {
            let mut encoder =
                image::codecs::gif::GifEncoder::new(std::fs::File::create(&path).unwrap());
            for value in [0, 255] {
                encoder
                    .encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                        32,
                        32,
                        image::Rgba([value, 0, 0, 255]),
                    )))
                    .unwrap();
            }
        }
        let source = ThumbnailSource {
            preview: ThemePreview::from_file(path).for_library(MediaMode::WallpaperEngine),
            size: PreviewSize::Grid,
            gif: Some(GifOptions {
                side: THUMBNAIL_SIZE,
                fps: 12,
            }),
        };
        let (handle, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            open_window(Default::default(), cx, |_, cx| {
                cx.new(|_| Fixture(Some(source.clone())))
            })
            .unwrap()
        });
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(SETTLE);
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                cx.fetch_asset::<ThemeThumbnail>(&source)
                    .unwrap()
                    .unwrap()
                    .frame_count(),
                2
            );
            assert_eq!(cx.global::<Previews>().users[&source], 1);
        })
        .unwrap();
        for _ in 0..2 {
            cx.simulate_window_visibility_change(handle, gpui_kit::WindowVisibility::Hidden);
            cx.read(|cx| assert!(!cx.has_asset::<ThemeThumbnail>(&source)));
            cx.simulate_window_visibility_change(handle, gpui_kit::WindowVisibility::Visible);
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.run_until_parked();
            cx.executor().advance_clock(SETTLE);
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.run_until_parked();
            cx.read(|cx| {
                assert!(cx.has_asset::<ThemeThumbnail>(&source));
                assert_eq!(cx.global::<Previews>().users[&source], 1);
            });
        }
        let show = |cx: &mut TestAppContext, visible: bool| {
            cx.update_window(handle, |_, window, cx| {
                view.update(cx, |view, cx| {
                    view.0 = visible.then(|| source.clone());
                    cx.notify();
                });
                window.render_frame(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        let image_id = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                assert!(cx.has_asset::<ThemeThumbnail>(&source));
                cx.fetch_asset::<ThemeThumbnail>(&source)
                    .unwrap()
                    .unwrap()
                    .id
            })
        };
        let first = image_id(cx);
        show(cx, false);
        cx.executor().advance_clock(KEEP_ALIVE / 2);
        show(cx, true);
        cx.executor().advance_clock(KEEP_ALIVE);
        assert_eq!(image_id(cx), first);
        show(cx, false);
        cx.executor().advance_clock(KEEP_ALIVE);
        cx.run_until_parked();
        cx.read(|cx| assert!(!cx.has_asset::<ThemeThumbnail>(&source)));

        // Passing through the viewport must not start a decode, even after the timer fires.
        show(cx, true);
        cx.executor().advance_clock(SETTLE / 2);
        cx.read(|cx| assert!(!cx.has_asset::<ThemeThumbnail>(&source)));
        show(cx, false);
        cx.executor().advance_clock(SETTLE);
        cx.read(|cx| assert!(!cx.has_asset::<ThemeThumbnail>(&source)));

        show(cx, true);
        cx.executor().advance_clock(SETTLE);
        show(cx, true);
        show(cx, false);
        cx.read(|cx| assert!(cx.has_asset::<ThemeThumbnail>(&source)));
        cx.simulate_window_visibility_change(handle, gpui_kit::WindowVisibility::Hidden);
        cx.read(|cx| assert!(!cx.has_asset::<ThemeThumbnail>(&source)));
    }
}
