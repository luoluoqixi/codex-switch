use super::{THUMBNAIL_SIZE, ThemeThumbnail, ThumbnailSource};
use gpui_kit::{
    App, Corners, EntityId, Global, ObjectFit, Styled, Task, Window, canvas, component::ActiveTheme,
};
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    time::{Duration, Instant},
};

// GPUI's animated img requests a redraw on every display refresh, even when
// the GIF frame hasn't changed. Coalesce all visible previews into one wakeup.
const TICK: Duration = Duration::from_millis(50);
#[derive(Default)]
struct Previews {
    pending: HashSet<EntityId>,
    timer: Option<(Instant, Task<()>)>,
    users: HashMap<ThumbnailSource, usize>,
}
impl Global for Previews {}

fn schedule(window: &Window, cx: &mut App, remaining: Duration) {
    let delay = remaining.max(TICK);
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

#[derive(Default)]
struct Playback {
    ends: Vec<Duration>,
    elapsed: Duration,
    last: Option<Instant>,
}
impl Playback {
    fn advance(
        &mut self,
        now: Option<Instant>,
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
            self.elapsed += now.saturating_duration_since(last);
            let cycle = self.ends[count - 1];
            if self.elapsed >= cycle {
                self.elapsed =
                    Duration::from_nanos((self.elapsed.as_nanos() % cycle.as_nanos()) as u64);
            }
        }
        self.last = now;
        let index = self.ends.partition_point(|end| *end <= self.elapsed);
        (index, self.ends[index] - self.elapsed)
    }
}

fn release(source: ThumbnailSource, cx: &mut App) {
    let users = &mut cx.default_global::<Previews>().users;
    let Some(count) = users.get_mut(&source) else {
        return;
    };
    *count -= 1;
    if *count == 0 {
        users.remove(&source);
        if let Some(Ok(image)) = cx.fetch_asset::<ThemeThumbnail>(&source) {
            cx.drop_image(image, None);
        }
        cx.remove_asset::<ThemeThumbnail>(&source);
    }
}

pub(super) fn render(mut source: ThumbnailSource) -> impl gpui_kit::IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            if !bounds.intersects(&window.content_mask().bounds) {
                return;
            }
            // Use two physical-pixel buckets so resizing doesn't trigger a decode per pixel.
            let side = f32::from(bounds.size.width.max(bounds.size.height)) * window.scale_factor();
            source.gif_limit = Some(if side <= 192. { 192 } else { THUMBNAIL_SIZE });
            let mut hash = DefaultHasher::new();
            source.hash(&mut hash);
            let state = window.use_keyed_state(("gif-preview", hash.finish()), cx, |window, cx| {
                let key = source.clone();
                *cx.default_global::<Previews>()
                    .users
                    .entry(key.clone())
                    .or_default() += 1;
                cx.on_release(move |_, cx| release(key, cx)).detach();
                cx.observe_window_activation(window, |state: &mut Playback, _, cx| {
                    state.last = None;
                    cx.notify();
                })
                .detach();
                Playback::default()
            });
            let image = match window.use_asset::<ThemeThumbnail>(&source, cx) {
                Some(Ok(image)) => image,
                _ => {
                    let poster = ThumbnailSource {
                        gif_limit: None,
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
                let (index, remaining) = state.update(cx, |state, _| {
                    state.advance(now, image.frame_count(), |i| image.delay(i).into())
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
            playback.advance(t.map(|t| start + ms(t)), 3, |i| ms([100, 200, 0][i]))
        };
        assert_eq!(frame(Some(0)), (0, ms(100)));
        assert_eq!(frame(Some(100)), (1, ms(200)));
        assert_eq!(frame(Some(925)), (2, ms(5)));
        assert_eq!(frame(None), (2, ms(5)));
        assert_eq!(frame(Some(3000)), (2, ms(5)));
        assert_eq!(frame(Some(3005)), (0, ms(100)));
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
            gif_limit: Some(THUMBNAIL_SIZE),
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
            view.update(cx, |view, cx| {
                view.0 = None;
                cx.notify();
            });
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.read(|cx| assert!(!cx.has_asset::<ThemeThumbnail>(&source)));
    }
}
