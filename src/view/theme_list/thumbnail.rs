use crate::themes::ThemePreview;
use gpui_kit::{
    App, Asset, ImageCacheError, IntoElement, ObjectFit, ParentElement, Rems, RenderImage, Styled,
    StyledImage, Window, assets::IconName, component::ActiveTheme, div, img,
};
use image::ImageDecoder as _;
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
        // Asset loading runs on GPUI's background executor. Cache only the small,
        // static preview, even when the original wallpaper is large or animated.
        async move { decode(&source.preview.thumbnail_bytes()?, source.size).map(Arc::new) }
    }
}

fn decode(bytes: &[u8], size: PreviewSize) -> Result<RenderImage, ImageCacheError> {
    let mut decoder = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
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
    // GPUI's renderer expects BGRA rather than image's RGBA pixel order.
    for pixel in buffer.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(RenderImage::new(vec![image::Frame::new(buffer)]))
}

pub(in crate::view) fn render(preview: Option<&ThemePreview>, size: Rems, cx: &App) -> impl IntoElement {
    render_preview(preview, PreviewSize::List, cx).size(size)
}

pub(in crate::view) fn render_grid(preview: Option<&ThemePreview>, cx: &App) -> impl IntoElement {
    render_preview(preview, PreviewSize::Grid, cx).size_full()
}

fn render_preview(preview: Option<&ThemePreview>, size: PreviewSize, cx: &App) -> gpui_kit::Div {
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
        let source = ThumbnailSource { preview, size };
        container.child(
            img(move |window: &mut Window, cx: &mut App| {
                window.use_asset::<ThemeThumbnail>(&source, cx)
            })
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
    use super::{GRID_HEIGHT, GRID_WIDTH, PreviewSize, THUMBNAIL_SIZE, decode};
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
