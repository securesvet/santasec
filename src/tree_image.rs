use crate::{ApiError, ApiResult};
use image::{
    GrayImage, ImageEncoder, ImageFormat, RgbImage, Rgba, RgbaImage,
    codecs::webp::WebPEncoder,
    imageops::{self, FilterType},
};

fn cutout(photo: &RgbImage, alpha: &GrayImage) -> ApiResult<Vec<u8>> {
    let alpha = imageops::resize(alpha, photo.width(), photo.height(), FilterType::Triangle);
    let rgba = RgbaImage::from_fn(photo.width(), photo.height(), |x, y| {
        let opacity = alpha.get_pixel(x, y)[0];
        if opacity == 0 {
            return Rgba([0, 0, 0, 0]);
        }
        let [red, green, blue] = photo.get_pixel(x, y).0;
        Rgba([red, green, blue, opacity])
    });
    let mut webp = Vec::new();
    WebPEncoder::new_lossless(&mut webp)
        .write_image(
            &rgba,
            rgba.width(),
            rgba.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(ApiError::internal)?;
    Ok(webp)
}

pub fn from_stored_mask(jpeg: &[u8], mask: &[u8]) -> ApiResult<Vec<u8>> {
    let photo = image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg)
        .map_err(ApiError::internal)?
        .into_rgb8();
    let mask = image::load_from_memory_with_format(mask, ImageFormat::Png)
        .map_err(ApiError::internal)?
        .into_rgba8();
    let alpha = GrayImage::from_fn(mask.width(), mask.height(), |x, y| {
        image::Luma([mask.get_pixel(x, y)[3]])
    });
    cutout(&photo, &alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreground_keeps_source_color_and_only_the_selected_pixels() {
        let photo = RgbImage::from_pixel(4, 2, image::Rgb([200, 80, 14]));
        let alpha = GrayImage::from_fn(4, 2, |x, _| image::Luma([if x >= 2 { 255 } else { 0 }]));
        let result = image::load_from_memory_with_format(
            &cutout(&photo, &alpha).unwrap(),
            ImageFormat::WebP,
        )
        .unwrap()
        .into_rgba8();
        assert_eq!(result.dimensions(), photo.dimensions());
        assert_eq!(result.get_pixel(1, 0).0, [0, 0, 0, 0]);
        assert_eq!(result.get_pixel(2, 0).0, [200, 80, 14, 255]);
    }
}
