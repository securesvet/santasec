use crate::{ApiError, ApiResult, App, account, model::now};
use axum::{Json, extract::State, http::HeaderMap};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS notifications (
        id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT NOT NULL, title TEXT NOT NULL,
        detail TEXT NOT NULL, href TEXT NOT NULL, created INTEGER NOT NULL,
        seen INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS notifications_email ON notifications(email, seen, id);
    CREATE TABLE IF NOT EXISTS notification_preferences (
        email TEXT PRIMARY KEY, enabled INTEGER NOT NULL,
        messages INTEGER NOT NULL, draws INTEGER NOT NULL, tree_reviews INTEGER NOT NULL DEFAULT 1, previews INTEGER NOT NULL DEFAULT 1
    );
";

pub fn initialize(db: &mut Connection) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(SCHEMA)?;
    let has_tree_reviews: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('notification_preferences') WHERE name = 'tree_reviews')",
        [],
        |r| r.get(0),
    )?;
    if !has_tree_reviews {
        tx.execute("ALTER TABLE notification_preferences ADD COLUMN tree_reviews INTEGER NOT NULL DEFAULT 1", [])?;
    }
    let previews: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('notification_preferences') WHERE name='previews')",
        [], |r| r.get(0),
    )?;
    if !previews {
        tx.execute(
            "ALTER TABLE notification_preferences ADD COLUMN previews INTEGER NOT NULL DEFAULT 1",
            [],
        )?;
    }
    tx.commit()
}

pub enum Kind {
    Message,
    Draw,
    Invitation,
    TreeReview,
}

#[derive(Serialize)]
pub struct Preferences {
    enabled: bool,
    messages: bool,
    draws: bool,
    tree_reviews: bool,
    pub previews: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: true,
            messages: true,
            draws: true,
            tree_reviews: true,
            previews: true,
        }
    }
}

pub fn allowed(db: &Connection, email: &str, kind: Kind) -> ApiResult<bool> {
    let settings = preferences(db, email)?;
    Ok(settings.enabled
        && match kind {
            Kind::Message => settings.messages,
            Kind::Draw => settings.draws,
            Kind::Invitation => true,
            Kind::TreeReview => settings.tree_reviews,
        })
}

pub fn preferences(db: &Connection, email: &str) -> ApiResult<Preferences> {
    db.query_row(
        "SELECT enabled, messages, draws, tree_reviews, previews FROM notification_preferences WHERE email = ?1",
        [email],
        |r| {
            Ok(Preferences {
                enabled: r.get(0)?,
                messages: r.get(1)?,
                draws: r.get(2)?,
                tree_reviews: r.get(3)?,
                previews: r.get(4)?,
            })
        },
    )
    .optional()
    .map(|saved| saved.unwrap_or_default())
    .map_err(ApiError::internal)
}

pub async fn settings(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Preferences>> {
    app.database(move |db| {
        let email = account::signed_in(db, &headers)?;
        preferences(db, &email).map(Json)
    })
    .await
}

#[derive(Deserialize)]
pub struct PreferenceUpdate {
    enabled: bool,
    messages: bool,
    draws: bool,
    tree_reviews: Option<bool>,
    previews: Option<bool>,
}

pub async fn update_settings(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<PreferenceUpdate>,
) -> ApiResult<Json<Preferences>> {
    app.database(move |db| {
        let email = account::signed_in(db, &headers)?;
        db.execute(
            "INSERT INTO notification_preferences (email, enabled, messages, draws, tree_reviews, previews)
             VALUES (?1, ?2, ?3, ?4, COALESCE(?5, 1), COALESCE(?6, 1))
             ON CONFLICT(email) DO UPDATE SET enabled = excluded.enabled, messages = excluded.messages,
                draws = excluded.draws, tree_reviews = COALESCE(?5, tree_reviews), previews=COALESCE(?6,previews)",
            params![email, input.enabled, input.messages, input.draws, input.tree_reviews, input.previews],
        ).map_err(ApiError::internal)?;
        preferences(db, &email).map(Json)
    }).await
}

pub fn push(db: &Connection, email: &str, title: &str, detail: &str, href: &str) -> ApiResult<()> {
    db.execute(
        "INSERT INTO notifications (email, title, detail, href, created) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![email, title, detail, href, now() as i64],
    ).map_err(ApiError::internal)?;
    db.execute(
        "DELETE FROM notifications WHERE email=?1 AND id <=
         (SELECT id FROM notifications WHERE email=?1 ORDER BY id DESC LIMIT 1 OFFSET 500)",
        [email],
    )
    .map_err(ApiError::internal)?;
    Ok(())
}

pub async fn list(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    app.database(move |db| {
        let email = account::signed_in(db, &headers)?;
        let unread: i64 = db.query_row("SELECT COUNT(*) FROM notifications WHERE email = ?1 AND seen = 0", [&email], |row| row.get(0))
            .map_err(ApiError::internal)?;
        let mut query = db.prepare(
            "SELECT id, title, detail, href, created, seen FROM notifications WHERE email = ?1 ORDER BY id DESC LIMIT 50",
        ).map_err(ApiError::internal)?;
        let items = query.query_map([email], |row| Ok(json!({
            "id": row.get::<_, i64>(0)?, "title": row.get::<_, String>(1)?,
            "detail": row.get::<_, String>(2)?, "href": row.get::<_, String>(3)?,
            "created": row.get::<_, i64>(4)?, "seen": row.get::<_, bool>(5)?,
        }))).map_err(ApiError::internal)?
            .collect::<Result<Vec<_>, _>>().map_err(ApiError::internal)?;
        Ok(Json(json!({"unread": unread, "items": items})))
    }).await
}

#[derive(Deserialize)]
pub struct Mark {
    id: Option<i64>,
}

pub async fn mark(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Mark>,
) -> ApiResult<Json<Value>> {
    app.database(move |db| {
        let email = account::signed_in(db, &headers)?;
        db.execute(
            "UPDATE notifications SET seen = 1 WHERE email = ?1 AND seen = 0 AND (?2 IS NULL OR id = ?2)",
            params![email, input.id],
        ).map_err(ApiError::internal)?;
        Ok(Json(json!({})))
    }).await
}
