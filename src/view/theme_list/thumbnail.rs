use crate::themes::ThemePreview;
use gpui_kit::{
    App, Asset, ImageCacheError, IntoElement, ObjectFit, ParentElement, RenderImage, Styled,
    StyledImage, Window, assets::IconName, component::ActiveTheme, div, img,
};
use image::ImageDecoder as _;
use std::{future::Future, io::Cursor, sync::Arc};

const THUMBNAIL_SIZE: u32 = 96;

struct ThemeThumbnail;

impl Asset for ThemeThumbnail {
    type Source = ThemePreview;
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
        async move { decode(&source.read_bytes()?).map(Arc::new) }
    }
}

fn decode(bytes: &[u8]) -> Result<RenderImage, ImageCacheError> {
    let mut decoder = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = image::DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    let mut buffer = image
        .resize_to_fill(
            THUMBNAIL_SIZE,
            THUMBNAIL_SIZE,
            image::imageops::FilterType::Triangle,
        )
        .into_rgba8();
    // GPUI's renderer expects BGRA rather than image's RGBA pixel order.
    for pixel in buffer.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(RenderImage::new(vec![image::Frame::new(buffer)]))
}

pub(super) fn render(preview: Option<&ThemePreview>, cx: &App) -> impl IntoElement {
    let container = div()
        .flex()
        .items_center()
        .justify_center()
        .size_9()
        .flex_shrink_0()
        .rounded(cx.theme().radius)
        .overflow_hidden()
        .bg(cx.theme().muted)
        .text_color(cx.theme().muted_foreground);
    if let Some(source) = preview.cloned() {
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
    use super::{THUMBNAIL_SIZE, decode};
    use std::io::Cursor;

    #[test]
    fn preview_is_small_and_uses_bgra_without_changing_alpha() {
        let image = image::RgbaImage::from_pixel(400, 200, image::Rgba([210, 40, 10, 128]));
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let preview = decode(bytes.get_ref()).unwrap();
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
            assert!(decode(bytes.get_ref()).is_ok(), "{format:?}");
        }
        assert!(decode(b"invalid image").is_err());
    }
}
