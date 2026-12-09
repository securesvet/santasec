use crate::{ApiError, ApiResult, App, avatar, mail::Notice, model::now, notifications};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::time::Duration;
use uuid::Uuid;

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS chat_mail (
        id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT NOT NULL,
        next_try INTEGER NOT NULL, attempts INTEGER NOT NULL DEFAULT 0,
        lease TEXT, payload TEXT
    );
    CREATE INDEX IF NOT EXISTS chat_mail_ready ON chat_mail(next_try, id);
";

pub fn initialize(db: &mut Connection) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(SCHEMA)?;
    let has_payload: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('chat_mail') WHERE name = 'payload')",
        [],
        |r| r.get(0),
    )?;
    if !has_payload {
        tx.execute("ALTER TABLE chat_mail ADD COLUMN payload TEXT", [])?;
    }
    tx.commit()
}

pub fn enqueue(db: &Connection, email: &str, notice: &Notice) -> ApiResult<()> {
    db.execute(
        "INSERT INTO chat_mail (email, next_try, payload) VALUES (?1, ?2, ?3)",
        params![
            email,
            now() as i64,
            serde_json::to_string(notice).map_err(ApiError::internal)?
        ],
    )
    .map_err(ApiError::internal)?;
    Ok(())
}

pub async fn deliver(app: App) {
    let Some(mail) = app.mail.clone() else {
        return;
    };
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    loop {
        interval.tick().await;
        let lease = Uuid::new_v4().to_string();
        let lease_id = lease.clone();
        let job = app.database(move |db| db.query_row(
            "UPDATE chat_mail SET lease = ?1, next_try = ?2 + 60
             WHERE id = (SELECT id FROM chat_mail WHERE next_try <= ?2 ORDER BY next_try, id LIMIT 1)
             RETURNING id, email, attempts, payload",
            params![lease_id, now() as i64],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, u32>(2)?, row.get::<_, Option<String>>(3)?)),
        ).optional().map_err(ApiError::internal)).await;
        let Ok(Some((id, email, attempts, payload))) = job else {
            continue;
        };
        let payload = payload
            .as_deref()
            .map(serde_json::from_str::<Notice>)
            .transpose();
        let finished = match payload {
            Ok(notice) => {
                let address = email.clone();
                let kind = notice
                    .as_ref()
                    .map(Notice::kind)
                    .unwrap_or(notifications::Kind::Message);
                let photo_id = notice.as_ref().and_then(Notice::photo_id);
                let delivery = app
                    .database(move |db| {
                        if !notifications::allowed(db, &address, kind)? {
                            return Ok(None);
                        }
                        let photo = match photo_id {
                            Some(id) => avatar::jpeg(db, id)?,
                            None => None,
                        };
                        Ok(Some(photo))
                    })
                    .await;
                match delivery {
                    Ok(Some(photo)) => mail
                        .send_notice(&email, notice.as_ref(), photo)
                        .await
                        .is_ok(),
                    Ok(None) => true,
                    Err(_) => false,
                }
            }
            Err(error) => {
                eprintln!("Invalid queued notification: {error}");
                true
            }
        };
        let _ = app.database(move |db| {
            if finished || attempts >= 5 {
                db.execute("DELETE FROM chat_mail WHERE id = ?1 AND lease = ?2", params![id, lease])
                    .map_err(ApiError::internal)?;
            } else {
                let retry = now() as i64 + 30 * (1_i64 << attempts);
                db.execute("UPDATE chat_mail SET lease = NULL, attempts = attempts + 1, next_try = ?3 WHERE id = ?1 AND lease = ?2",
                    params![id, lease, retry]).map_err(ApiError::internal)?;
            }
            Ok(())
        }).await;
    }
}
