use crate::{ApiError, ApiResult, App};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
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
    CREATE TABLE IF NOT EXISTS avatar_uploads (
        id TEXT PRIMARY KEY REFERENCES avatar_images(id) ON DELETE CASCADE,
        email TEXT NOT NULL, bytes INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS avatar_uploads_owner ON avatar_uploads(email);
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

pub fn save(db: &Connection, avatar: &mut String, email: &str, previous: &str) -> ApiResult<()> {
    // A visible image is not permission to republish it into another game.
    if stored_id(avatar).is_some()
        && avatar != previous
        && crate::account::profile(db, email)?.1 != *avatar
    {
        return Err(ApiError::bad("Загрузите свою фотографию."));
    }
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
        let used = db
            .query_row(
                "SELECT COUNT(*),COALESCE(SUM(bytes),0) FROM avatar_uploads WHERE email=?1",
                [email],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(ApiError::internal)?;
        crate::photo::quota(used, jpeg.len(), 200, 8)?;
        let id = Uuid::new_v4();
        db.execute(
            "INSERT INTO avatar_images (id, jpeg) VALUES (?1, ?2)",
            params![id.to_string(), jpeg],
        )
        .map_err(ApiError::internal)?;
        db.execute(
            "INSERT INTO avatar_uploads(id,email,bytes) VALUES (?1,?2,?3)",
            params![id.to_string(), email, jpeg.len() as i64],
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

fn visible(db: &Connection, email: &str, id: Uuid) -> ApiResult<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM account_profiles WHERE email=?1 AND avatar=?2)
        OR EXISTS(SELECT 1 FROM account_links a
          JOIN links l ON l.key=a.link JOIN games g ON g.id=l.game_id
          WHERE a.email=?1 AND a.invitation=0 AND (
            json_extract(g.data,'$.settings.avatar')=?2 OR EXISTS(
                SELECT 1 FROM json_each(g.data,'$.players') p WHERE json_extract(p.value,'$.card.avatar')=?2
            )))",params![email,format!("photo:{id}")],|r|r.get(0)).map_err(ApiError::internal)
}

fn prune(db: &Connection) -> ApiResult<usize> {
    db.execute("WITH used(avatar) AS (
        SELECT avatar FROM account_profiles
        UNION SELECT json_extract(data,'$.settings.avatar') FROM games
        UNION SELECT json_extract(p.value,'$.card.avatar') FROM games g,json_each(g.data,'$.players') p
    ) DELETE FROM avatar_images WHERE 'photo:' || id NOT IN (SELECT avatar FROM used WHERE avatar IS NOT NULL)",[])
        .map_err(ApiError::internal)
}

pub async fn cleanup(app: App) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        if app.database(|db| prune(db)).await.is_err() {
            eprintln!("Avatar cleanup failed");
        }
    }
}

pub async fn file(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let image = app
        .database(move |db| {
            let email = crate::account::signed_in(db, &headers)?;
            if !visible(db, &email, id)? {
                return Err(ApiError::missing());
            }
            jpeg(db, id)?.ok_or(ApiError::new(StatusCode::NOT_FOUND, "Аватарка недоступна."))
        })
        .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        image,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        GAME_SCHEMA, account, game_links,
        model::{Game, Settings},
    };

    #[test]
    fn only_active_members_can_view_game_images_and_cleanup_preserves_live_files() {
        let mut db = Connection::open_in_memory().unwrap();
        for schema in [GAME_SCHEMA, account::SCHEMA, SCHEMA, game_links::SCHEMA] {
            db.execute_batch(schema).unwrap();
        }
        let photo = Uuid::new_v4();
        let other = Uuid::new_v4();
        let orphan = Uuid::new_v4();
        for id in [photo, other, orphan] {
            db.execute(
                "INSERT INTO avatar_images VALUES (?1,x'01')",
                [id.to_string()],
            )
            .unwrap();
        }
        let owner = "owner@example.test";
        let viewer = "viewer@example.test";
        db.execute(
            "INSERT INTO account_profiles VALUES (?1,'',?2)",
            params![owner, format!("photo:{other}")],
        )
        .unwrap();
        let mut game = Game::new(
            Settings {
                title: "Зима".into(),
                avatar: format!("photo:{photo}"),
                ..Default::default()
            },
            false,
        );
        let (_, key) = game
            .add(
                crate::Card {
                    name: "Гость".into(),
                    ..Default::default()
                },
                false,
            )
            .unwrap();
        let tx = db.transaction().unwrap();
        crate::save(&tx, &game).unwrap();
        account::save_link(&tx, owner, game.owner, false).unwrap();
        account::save_link(&tx, viewer, key, true).unwrap();
        tx.commit().unwrap();
        assert!(visible(&db, owner, photo).unwrap());
        assert!(visible(&db, owner, other).unwrap());
        assert!(!visible(&db, viewer, photo).unwrap());
        account::save_link(&db, viewer, key, false).unwrap();
        assert!(visible(&db, viewer, photo).unwrap());
        assert!(!visible(&db, viewer, other).unwrap());
        assert!(save(&db, &mut format!("photo:{photo}"), viewer, "").is_err());
        db.execute("DELETE FROM links WHERE key=?1", [key.to_string()])
            .unwrap();
        assert!(!visible(&db, viewer, photo).unwrap());
        prune(&db).unwrap();
        assert!(jpeg(&db, photo).unwrap().is_some());
        assert!(jpeg(&db, other).unwrap().is_some());
        assert!(jpeg(&db, orphan).unwrap().is_none());
    }
}
