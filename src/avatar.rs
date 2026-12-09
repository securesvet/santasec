use crate::{ApiError, ApiResult, App};
use axum::{
    extract::{Path, State},
    http::{StatusCode, header},
    response::IntoResponse,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader, codecs::jpeg::JpegEncoder};
use rusqlite::{Connection, OptionalExtension, params};
use std::io::Cursor;
use uuid::Uuid;

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS avatar_images (
        id TEXT PRIMARY KEY, jpeg BLOB NOT NULL
    );
";

pub fn stored_id(avatar: &str) -> Option<Uuid> {
    Uuid::parse_str(avatar.strip_prefix("photo:")?).ok()
}

pub fn jpeg(db: &Connection, id: Uuid) -> ApiResult<Option<Vec<u8>>> {
    db.query_row(
        "SELECT jpeg FROM avatar_images WHERE id = ?1",
        [id.to_string()],
        |row| row.get(0),
    )
    .optional()
    .map_err(ApiError::internal)
}

pub fn validate(avatar: &str) -> ApiResult<()> {
    if matches!(
        avatar,
        "" | "fox" | "bear" | "deer" | "owl" | "rabbit" | "penguin" | "cat" | "snowman"
    ) || stored_id(avatar).is_some()
    {
        return Ok(());
    }
    Err(ApiError::bad("Выберите или загрузите аватарку."))
}

pub fn save(db: &Connection, avatar: &mut String) -> ApiResult<()> {
    if let Some(encoded) = avatar.strip_prefix("data:image/jpeg;base64,") {
        let invalid =
            || ApiError::bad("Не удалось прочитать изображение. Выберите другую фотографию.");
        if encoded.len() > 57_000 {
            return Err(ApiError::bad("Изображение слишком большое."));
        }
        let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
        let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Jpeg);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(512);
        limits.max_image_height = Some(512);
        limits.max_alloc = Some(3 * 1024 * 1024);
        reader.limits(limits);
        let picture = reader.decode().map_err(|_| invalid())?.thumbnail(256, 256);
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 83)
            .encode_image(&picture)
            .map_err(ApiError::internal)?;
        let id = Uuid::new_v4();
        db.execute(
            "INSERT INTO avatar_images (id, jpeg) VALUES (?1, ?2)",
            params![id.to_string(), jpeg],
        )
        .map_err(ApiError::internal)?;
        *avatar = format!("photo:{id}");
    }
    validate(avatar)?;
    if let Some(id) = stored_id(avatar) {
        let exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM avatar_images WHERE id = ?1)",
                [id.to_string()],
                |row| row.get(0),
            )
            .map_err(ApiError::internal)?;
        if !exists {
            return Err(ApiError::bad("Загрузите аватарку заново."));
        }
    }
    Ok(())
}

pub async fn file(State(app): State<App>, Path(id): Path<Uuid>) -> ApiResult<impl IntoResponse> {
    let image = app
        .database(move |db| {
            jpeg(db, id)?.ok_or(ApiError::new(StatusCode::NOT_FOUND, "Аватарка недоступна."))
        })
        .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, max-age=86400"),
        ],
        image,
    ))
}
