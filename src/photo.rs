use crate::{ApiError, ApiResult};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader, codecs::jpeg::JpegEncoder};
use std::io::Cursor;

pub const MAX_UPLOAD_BODY: usize = 2 * 1024 * 1024;
const PHOTO_EDGE: u32 = 1600;

pub struct Photo {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub fn prepare_photo(encoded: &str) -> ApiResult<Photo> {
    let invalid = || ApiError::bad("Не удалось прочитать фотографию. Выберите другое изображение.");
    let encoded = encoded
        .strip_prefix("data:image/jpeg;base64,")
        .ok_or_else(invalid)?;
    let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(PHOTO_EDGE);
    limits.max_image_height = Some(PHOTO_EDGE);
    limits.max_alloc = Some(24 * 1024 * 1024);
    reader.limits(limits);
    let pixels = reader.decode().map_err(|_| invalid())?.into_rgb8();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 88)
        .encode_image(&pixels)
        .map_err(ApiError::internal)?;
    Ok(Photo {
        jpeg,
        width: pixels.width(),
        height: pixels.height(),
    })
}
