use crate::{
    ApiError, ApiResult, App, account, auth, finish_chat, game_from,
    model::{ChatImage, ChatInput, Game},
    photo::prepare_photo,
};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, header},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS chat_images (
        id TEXT PRIMARY KEY, game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE,
        jpeg BLOB NOT NULL
    );
    CREATE TABLE IF NOT EXISTS chat_uploads (
        id TEXT PRIMARY KEY REFERENCES chat_images(id) ON DELETE CASCADE,
        email TEXT NOT NULL, bytes INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS chat_uploads_owner ON chat_uploads(email);
    CREATE INDEX IF NOT EXISTS chat_images_game ON chat_images(game_id);
";

#[derive(Deserialize)]
pub struct Upload {
    channel: String,
    target: Option<crate::draw::Id>,
    text: Option<String>,
    photo: String,
}

pub async fn upload(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Upload>,
) -> ApiResult<Json<Value>> {
    let key = auth(&headers)?;
    let initial = headers.clone();
    app.database(move |db| account::signed_in(db, &initial))
        .await?;
    let photo = prepare_photo(input.photo).await?;
    app.database(move |db| {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        let (mut game, role) = game_from(&tx, key)?;
        let email = account::signed_in(&tx, &headers)?;
        account::authorize(&tx, role, key, &email)?;
        let used = tx
            .query_row(
                "SELECT COUNT(*),COALESCE(SUM(bytes),0) FROM chat_uploads WHERE email=?1",
                [&email],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(ApiError::internal)?;
        crate::photo::quota(used, photo.jpeg.len(), 100, 100)?;
        let image = ChatImage {
            id: Uuid::new_v4(),
            width: photo.width,
            height: photo.height,
        };
        let author = crate::chat_key(&tx, &game, key, role, &email, &input.channel)?;
        let chat = game.chat(
            author,
            ChatInput {
                name: &input.channel,
                target: input.target,
                text: input.text.as_deref(),
                image: Some(image),
                mark_read: false,
            },
        )?;
        tx.execute(
            "INSERT INTO chat_images (id, game_id, jpeg) VALUES (?1, ?2, ?3)",
            params![image.id.to_string(), game.owner.to_string(), photo.jpeg],
        )
        .map_err(ApiError::internal)?;
        tx.execute(
            "INSERT INTO chat_uploads(id,email,bytes) VALUES (?1,?2,?3)",
            params![image.id.to_string(), email, photo.jpeg.len() as i64],
        )
        .map_err(ApiError::internal)?;
        let messages = finish_chat(&tx, &game, chat)?;
        tx.commit().map_err(ApiError::internal)?;
        Ok(messages)
    })
    .await
}

pub async fn file(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<([(header::HeaderName, &'static str); 1], Vec<u8>)> {
    let jpeg = app.database(move |db| {
        let email = account::signed_in(db, &headers)?;
        let data: String = db.query_row(
            "SELECT games.data FROM chat_images JOIN games ON games.id = chat_images.game_id WHERE chat_images.id = ?1",
            [id.to_string()], |row| row.get(0),
        ).optional().map_err(ApiError::internal)?.ok_or_else(ApiError::missing)?;
        let game: Game = serde_json::from_str(&data).map_err(ApiError::internal)?;
        let viewers = game.chat_image_viewers(id).ok_or_else(ApiError::missing)?;
        let links = serde_json::to_string(&viewers).map_err(ApiError::internal)?;
        let allowed: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM account_links WHERE email = ?1 AND invitation = 0 AND link IN (SELECT value FROM json_each(?2)))",
            params![email, links], |row| row.get(0),
        ).map_err(ApiError::internal)?;
        if !allowed {
            return Err(ApiError::missing());
        }
        db.query_row("SELECT jpeg FROM chat_images WHERE id = ?1", [id.to_string()], |row| row.get(0))
            .map_err(ApiError::internal)
    }).await?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], jpeg))
}

pub fn remove(db: &Connection, image: Uuid) -> ApiResult<()> {
    db.execute("DELETE FROM chat_images WHERE id = ?1", [image.to_string()])
        .map_err(ApiError::internal)?;
    Ok(())
}

pub fn prune(db: &Connection, game: &Game) -> ApiResult<()> {
    let remaining = serde_json::to_string(&game.chat_image_ids().collect::<Vec<_>>())
        .map_err(ApiError::internal)?;
    db.execute("DELETE FROM chat_images WHERE game_id = ?1 AND id NOT IN (SELECT value FROM json_each(?2))",
        params![game.owner.to_string(), remaining]).map_err(ApiError::internal)?;
    Ok(())
}
