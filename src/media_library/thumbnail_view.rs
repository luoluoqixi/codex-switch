mod animation;
struct GifFps(u8);
impl gpui_kit::Global for GifFps {}
pub(crate) fn set_gif_fps(fps: u8, cx: &mut App) {
    cx.set_global(GifFps(fps));
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GifOptions {
    side: u32,
    fps: u8,
}

use crate::media_library::{MediaMode, ThemePreview};
use gpui_kit::{
    App, Asset, ImageCacheError, InteractiveElement, IntoElement, ObjectFit, ParentElement, Rems,
    RenderImage, SharedString, Styled, StyledImage, Window, assets::IconName,
    component::ActiveTheme, div, img,
};
use image::{AnimationDecoder as _, ImageDecoder as _};
use std::{future::Future, io::Cursor, sync::Arc};

// Keep the largest list preview sharp on high-DPI displays without caching
// another decoded bitmap for every intermediate slider value.
const THUMBNAIL_SIZE: u32 = 256;
const GRID_WIDTH: u32 = 480;
const GRID_HEIGHT: u32 = 320;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum PreviewSize {
    List,
    Grid,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ThumbnailSource {
    preview: ThemePreview,
    size: PreviewSize,
    gif: Option<GifOptions>,
}

struct ThemeThumbnail;

impl Asset for ThemeThumbnail {
    type Source = ThumbnailSource;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    #[expect(
        clippy::manual_async_fn,
        reason = "An async fn would capture the non-Send App argument"
    )]
    fn load(
        source: Self::Source,
        _: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        async move { source.decode().map(Arc::new) }
    }
}

impl ThumbnailSource {
    fn decode(&self) -> Result<RenderImage, ImageCacheError> {
        if self.preview.library() != MediaMode::WallpaperEngine {
            return decode(&self.preview.thumbnail_bytes()?, self.size);
        }
        let bytes = self.preview.read_bytes()?;
        if let Some(limit) = self.gif
            && matches!(image::guess_format(&bytes), Ok(image::ImageFormat::Gif))
        {
            decode_gif(&bytes, limit)
        } else {
            decode(&bytes, self.size)
        }
    }
}

fn preview_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits
}

fn decode(bytes: &[u8], size: PreviewSize) -> Result<RenderImage, ImageCacheError> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    reader.limits(preview_limits());
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = image::DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    let image = match size {
        PreviewSize::List => image.resize_to_fill(
            THUMBNAIL_SIZE,
            THUMBNAIL_SIZE,
            image::imageops::FilterType::Triangle,
        ),
        // Preserve the wallpaper's proportions for wider grid cards; img's
        // ObjectFit::Cover performs only the final viewport crop.
        PreviewSize::Grid => image.thumbnail(GRID_WIDTH, GRID_HEIGHT),
    };
    let mut buffer = image.into_rgba8();
    convert_to_bgra(&mut buffer);
    Ok(RenderImage::new(vec![image::Frame::new(buffer)]))
}

fn convert_to_bgra(buffer: &mut image::RgbaImage) {
    // GPUI's renderer expects BGRA rather than image's RGBA pixel order.
    for pixel in buffer.pixels_mut() {
        pixel.0.swap(0, 2);
    }
}

fn decode_gif(
    bytes: &[u8],
    GifOptions { side: limit, fps }: GifOptions,
) -> Result<RenderImage, ImageCacheError> {
    const FRAME_BYTES_LIMIT: usize = 32 * 1024 * 1024;
    const FRAME_COUNT_LIMIT: usize = 600;
    let mut decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))?;
    decoder.set_limits(preview_limits())?;
    let mut decoded = Vec::new();
    let mut used = 0;
    let mut elapsed_ms = 0u32;
    let mut ends = Vec::new();
    let mut next_sample = 0u64;
    for (i, frame) in decoder.into_frames().enumerate() {
        if i >= FRAME_COUNT_LIMIT {
            decoded.truncate(1);
            break;
        }
        let frame = frame?;
        let delay = frame.delay().numer_denom_ms().0.max(10);
        elapsed_ms += delay;
        let end = u64::from(elapsed_ms) * u64::from(fps);
        // Composite every source frame, but only resize and retain sampled pixels.
        if i >= 2 && end <= next_sample {
            *ends.last_mut().unwrap() = elapsed_ms;
            continue;
        }
        next_sample = end.div_ceil(1000) * 1000;
        let mut buffer = frame.into_buffer();
        if buffer.width() > limit || buffer.height() > limit {
            buffer = image::DynamicImage::ImageRgba8(buffer)
                .thumbnail(limit, limit)
                .into_rgba8();
        }
        used += buffer.len();
        if used > FRAME_BYTES_LIMIT {
            // Keep a poster rather than looping an arbitrary prefix of a large GIF.
            decoded.truncate(1);
            break;
        }
        convert_to_bgra(&mut buffer);
        decoded.push(buffer);
        ends.push(elapsed_ms);
    }
    if decoded.is_empty() {
        return Err(anyhow::anyhow!("GIF preview has no frames").into());
    }
    let mut previous = 0;
    Ok(RenderImage::new(
        decoded
            .into_iter()
            .zip(ends)
            .map(|(buffer, end)| {
                let delay = image::Delay::from_numer_denom_ms(end - previous, 1);
                previous = end;
                image::Frame::from_parts(buffer, 0, 0, delay)
            })
            .collect::<Vec<_>>(),
    ))
}

pub(crate) fn render(preview: Option<&ThemePreview>, size: Rems, cx: &App) -> impl IntoElement {
    render_preview(preview, PreviewSize::List, false, cx).size(size)
}

pub(crate) fn render_grid(preview: Option<&ThemePreview>, cx: &App) -> impl IntoElement {
    render_preview(preview, PreviewSize::Grid, false, cx).size_full()
}

pub(crate) fn render_media(
    preview: Option<&ThemePreview>,
    list_size: Option<Rems>,
    animate_gif: bool,
    cx: &App,
) -> gpui_kit::Div {
    let size = if list_size.is_some()
        && !preview.is_some_and(|p| p.library() == MediaMode::WallpaperEngine)
    {
        PreviewSize::List
    } else {
        PreviewSize::Grid
    };
    let preview = render_preview(preview, size, animate_gif, cx);
    match list_size {
        Some(size) => preview.size(size),
        None => preview.size_full(),
    }
}

fn render_preview(
    preview: Option<&ThemePreview>,
    size: PreviewSize,
    animate_gif: bool,
    cx: &App,
) -> gpui_kit::Div {
    let container = div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(cx.theme().radius)
        .overflow_hidden()
        .bg(cx.theme().muted)
        .text_color(cx.theme().muted_foreground);
    if let Some(preview) = preview.cloned() {
        let source = ThumbnailSource {
            preview,
            size,
            gif: None,
        };
        if animate_gif && !cx.reduce_motion() {
            return container.child(animation::render(source));
        }
        let id = SharedString::from(format!("preview:{}", source.preview.path().display()));
        container.child(
            img(move |window: &mut Window, cx: &mut App| {
                window.use_asset::<ThemeThumbnail>(&source, cx)
            })
            .id(id)
            .size_full()
            .rounded(cx.theme().radius)
            .object_fit(ObjectFit::Cover)
            .with_loading(|| IconName::Image.into_any_element())
            .with_fallback(|| IconName::Image.into_any_element()),
        )
    } else {
        container.child(IconName::Image)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GRID_HEIGHT, GRID_WIDTH, MediaMode, PreviewSize, THUMBNAIL_SIZE, ThemePreview,
        ThumbnailSource, decode,
    };
    use std::io::Cursor;

    #[test]
    fn preview_is_small_and_uses_bgra_without_changing_alpha() {
        let image = image::RgbaImage::from_pixel(400, 200, image::Rgba([210, 40, 10, 128]));
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let preview = decode(bytes.get_ref(), PreviewSize::List).unwrap();
        let pixels = preview.as_bytes(0).unwrap();
        assert_eq!(pixels.len(), (THUMBNAIL_SIZE * THUMBNAIL_SIZE * 4) as usize);
        assert_eq!(&pixels[..4], &[10, 40, 210, 128]);
        assert_eq!(preview.frame_count(), 1);
    }

    #[test]
    fn preview_decodes_common_background_formats_and_rejects_broken_images() {
        for format in [
            image::ImageFormat::Jpeg,
            image::ImageFormat::WebP,
            image::ImageFormat::Gif,
            image::ImageFormat::Bmp,
        ] {
            let image = image::RgbImage::from_pixel(200, 100, image::Rgb([210, 40, 10]));
            let mut bytes = Cursor::new(Vec::new());
            image.write_to(&mut bytes, format).unwrap();
            for size in [PreviewSize::List, PreviewSize::Grid] {
                assert!(
                    decode(bytes.get_ref(), size).is_ok(),
                    "{format:?}, {size:?}"
                );
            }
        }
        assert!(decode(b"invalid image", PreviewSize::List).is_err());
        assert!(decode(b"invalid image", PreviewSize::Grid).is_err());
    }

    #[test]
    fn workshop_gif_keeps_frames_and_timing_only_when_animated() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preview.gif");
        let red = image::Rgba([200, 0, 0, 255]);
        let blue = image::Rgba([0, 0, 210, 255]);
        {
            let file = std::fs::File::create(&path).unwrap();
            let mut encoder = image::codecs::gif::GifEncoder::new(file);
            for (color, delay) in [(red, 100), (blue, 200)] {
                encoder
                    .encode_frame(image::Frame::from_parts(
                        image::RgbaImage::from_pixel(8, 4, color),
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(delay, 1),
                    ))
                    .unwrap();
            }
        }
        let mut source = ThumbnailSource {
            preview: ThemePreview::from_file(path).for_library(MediaMode::WallpaperEngine),
            size: PreviewSize::Grid,
            gif: None,
        };
        let poster = source.decode().unwrap();
        assert_eq!(poster.frame_count(), 1);
        assert_eq!(&poster.as_bytes(0).unwrap()[..4], &[0, 0, 200, 255]);

        source.gif = Some(super::GifOptions {
            side: THUMBNAIL_SIZE,
            fps: 12,
        });
        let animated = source.decode().unwrap();
        assert_eq!(animated.frame_count(), 2);
        assert_eq!(&animated.as_bytes(0).unwrap()[..4], &[0, 0, 200, 255]);
        assert_eq!(&animated.as_bytes(1).unwrap()[..4], &[210, 0, 0, 255]);
        assert_eq!(animated.delay(0).numer_denom_ms(), (100, 1));
        assert_eq!(animated.delay(1).numer_denom_ms(), (200, 1));
    }

    #[test]
    fn sampling_keeps_original_duration() {
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for _ in 0..50 {
                encoder
                    .encode_frame(image::Frame::from_parts(
                        image::RgbaImage::new(4, 4),
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(20, 1),
                    ))
                    .unwrap();
            }
        }
        for fps in crate::persistence::settings::Settings::GIF_FRAME_RATES {
            let data = super::decode_gif(&bytes, super::GifOptions { side: 192, fps }).unwrap();
            assert!(data.frame_count() <= usize::from(fps) + 1);
            assert_eq!(
                (0..data.frame_count())
                    .map(|i| data.delay(i).numer_denom_ms().0)
                    .sum::<u32>(),
                1000
            );
        }
    }
    #[test]
    fn small_gif_cards_reduce_decoded_frame_bytes() {
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for value in [0, 255] {
                encoder
                    .encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                        320,
                        320,
                        image::Rgba([value, 0, 0, 255]),
                    )))
                    .unwrap();
            }
        }
        for limit in [192, THUMBNAIL_SIZE] {
            let decoded = super::decode_gif(
                &bytes,
                super::GifOptions {
                    side: limit,
                    fps: 12,
                },
            )
            .unwrap();
            assert_eq!(decoded.frame_count(), 2);
            assert_eq!(
                decoded.as_bytes(1).unwrap().len(),
                (limit * limit * 4) as usize
            );
        }
    }

    #[test]
    fn grid_preview_preserves_aspect_ratio_with_bounded_memory() {
        for (width, height, expected_width, expected_height) in
            [(1920, 1080, GRID_WIDTH, 270), (800, 1600, 160, GRID_HEIGHT)]
        {
            let image =
                image::RgbaImage::from_pixel(width, height, image::Rgba([210, 40, 10, 128]));
            let mut bytes = Cursor::new(Vec::new());
            image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
            let preview = decode(bytes.get_ref(), PreviewSize::Grid).unwrap();
            let pixels = preview.as_bytes(0).unwrap();
            assert_eq!(
                pixels.len(),
                (expected_width * expected_height * 4) as usize
            );
            assert_eq!(&pixels[..4], &[10, 40, 210, 128]);
            assert_eq!(preview.frame_count(), 1);
        }
    }
}
