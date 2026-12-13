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
    // A legacy game notification has no message / membership reference to validate.
    tx.execute(
        "DELETE FROM chat_mail WHERE payload IS NULL OR NOT json_valid(payload)",
        [],
    )?;
    tx.execute(
        "DELETE FROM chat_mail WHERE json_extract(payload,'$.kind') IN ('chat','draw')",
        [],
    )?;
    tx.commit()
}

#[derive(serde::Serialize, serde::Deserialize)]
struct MemberNotice {
    member: Uuid,
    message: Option<Uuid>,
    dialog: String,
}

pub fn enqueue_member(
    db: &Connection,
    email: &str,
    member: Uuid,
    message: Option<Uuid>,
    dialog: &str,
) -> ApiResult<()> {
    let payload = serde_json::to_string(&MemberNotice {
        member,
        message,
        dialog: dialog.to_owned(),
    })
    .map_err(ApiError::internal)?;
    queue(db, email, payload, Some((member, dialog)))
}

pub fn enqueue(db: &Connection, email: &str, notice: &Notice) -> ApiResult<()> {
    queue(
        db,
        email,
        serde_json::to_string(notice).map_err(ApiError::internal)?,
        None,
    )
}

fn queue(
    db: &Connection,
    email: &str,
    payload: String,
    thread: Option<(Uuid, &str)>,
) -> ApiResult<()> {
    let (total, personal): (i64, i64) = db
        .query_row(
            "SELECT COUNT(*),COUNT(*) FILTER (WHERE email=?1) FROM chat_mail",
            [email],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(ApiError::internal)?;
    if (personal >= 20 || total >= 2000)
        && let Some((member, dialog)) = thread
    {
        let changed = db
            .execute(
                "UPDATE chat_mail SET payload=?1 WHERE id=(SELECT id FROM chat_mail
            WHERE email=?2 AND lease IS NULL AND json_extract(payload,'$.member')=?3
            AND json_extract(payload,'$.dialog')=?4 ORDER BY id DESC LIMIT 1)",
                params![payload, email, member.to_string(), dialog],
            )
            .map_err(ApiError::internal)?;
        if changed > 0 {
            return Ok(());
        }
    }
    if total >= 5000 || personal >= 100 {
        eprintln!("notification queue full, retained in-app notice");
        return Ok(());
    }
    db.execute(
        "INSERT INTO chat_mail(email,next_try,payload) VALUES (?1,?2,?3)",
        params![email, now() as i64, payload],
    )
    .map_err(ApiError::internal)?;
    Ok(())
}

pub fn resolve(db: &Connection, email: &str, payload: &str) -> ApiResult<Option<Notice>> {
    if let Ok(notice @ Notice::TreeReview { .. }) = serde_json::from_str::<Notice>(payload) {
        return Ok(notifications::allowed(db, email, notice.kind())?.then_some(notice));
    }
    let Ok(job) = serde_json::from_str::<MemberNotice>(payload) else {
        return Ok(None);
    };
    if crate::account::linked_email(db, job.member)?.as_deref() != Some(email) {
        return Ok(None);
    }
    let (game, role) = crate::game_from(db, job.member)?;
    let slug = crate::game_links::slug_for(db, game.owner)?;
    let notice = if let Some(message) = job.message {
        let Some((path, preview)) = game.message_preview(message, role) else {
            return Ok(None);
        };
        let settings = notifications::preferences(db, email)?;
        Notice::Chat {
            title: game.settings.title,
            href: format!("/game/{slug}/{path}"),
            preview: settings.previews.then_some(preview),
        }
    } else {
        let crate::Role::Player(id) = role else {
            return Ok(None);
        };
        if !game.pairs.contains_key(&id) {
            return Ok(None);
        }
        Notice::Draw {
            title: game.settings.title,
            href: format!("/game/{slug}/play#letter"),
        }
    };
    Ok(notifications::allowed(db, email, notice.kind())?.then_some(notice))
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
        let address = email.clone();
        let delivery = app
            .database(move |db| {
                let Some(notice) = resolve(db, &address, payload.as_deref().unwrap_or_default())?
                else {
                    return Ok(None);
                };
                let photo = notice
                    .photo_id()
                    .map(|id| avatar::jpeg(db, id))
                    .transpose()?
                    .flatten();
                Ok(Some((notice, photo)))
            })
            .await;
        let finished = match delivery {
            Ok(Some((notice, photo))) => {
                mail.send_notice(&email, Some(&notice), photo).await.is_ok()
            }
            Ok(None) => true,
            Err(_) => false,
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn busy_thread_coalesces_without_overwriting_other_dialogs() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let member = Uuid::new_v4();
        for _ in 0..25 {
            enqueue_member(
                &db,
                "member@example.test",
                member,
                Some(Uuid::new_v4()),
                "host",
            )
            .unwrap();
        }
        enqueue_member(
            &db,
            "member@example.test",
            member,
            Some(Uuid::new_v4()),
            "santa",
        )
        .unwrap();
        let rows: u32 = db
            .query_row("SELECT COUNT(*) FROM chat_mail", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 21);
    }
}
