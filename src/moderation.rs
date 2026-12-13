use crate::{ApiError, ApiResult, App, account, mail, model};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use rusqlite::{Connection, params};
use serde::Deserialize;
use totp_rs::{Algorithm, Secret, TOTP};

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS moderator_grants(
        token BLOB PRIMARY KEY REFERENCES account_sessions(token) ON DELETE CASCADE,
        expires INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS moderator_checks(
        email TEXT PRIMARY KEY, last_step INTEGER NOT NULL DEFAULT -1,
        failures INTEGER NOT NULL DEFAULT 0, reset_at INTEGER NOT NULL DEFAULT 0
    );
    DELETE FROM moderator_grants;
";

fn factor(email: &str) -> Option<TOTP> {
    let configured = mail::address(&std::env::var("TREE_MODERATOR_EMAIL").ok()?)?;
    if configured != email {
        return None;
    }
    let encoded = std::env::var("TREE_MODERATOR_TOTP_SECRET").ok()?;
    let key = Secret::Encoded(encoded.trim().to_ascii_uppercase())
        .to_bytes()
        .ok()?;
    TOTP::new(Algorithm::SHA1, 6, 0, 30, key).ok()
}

pub fn configured(email: &str) -> bool {
    factor(email).is_some()
}

pub fn unlocked(db: &Connection, headers: &HeaderMap, email: &str) -> ApiResult<bool> {
    if !configured(email) {
        return Ok(false);
    }
    let token = account::session_digest(headers)?;
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM moderator_grants WHERE token=?1 AND expires>?2)",
        params![token.as_ref(), model::now() as i64],
        |r| r.get(0),
    )
    .map_err(ApiError::internal)
}

#[derive(Deserialize)]
pub struct Verification {
    code: String,
}

fn verify(db: &Connection, email: &str, factor: &TOTP, code: &str, now: i64) -> ApiResult<bool> {
    db.execute(
        "INSERT OR IGNORE INTO moderator_checks(email) VALUES (?1)",
        [email],
    )
    .map_err(ApiError::internal)?;
    let (last, failures, reset): (i64, i64, i64) = db
        .query_row(
            "SELECT last_step, failures, reset_at FROM moderator_checks WHERE email=?1",
            [email],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(ApiError::internal)?;
    if reset > now && failures >= 5 {
        return Err(ApiError::limited((reset - now) as u64));
    }
    let step = now / 30;
    if step > last && code.len() == 6 && factor.check(code, now as u64) {
        db.execute(
            "UPDATE moderator_checks SET last_step=?2, failures=0, reset_at=0 WHERE email=?1",
            params![email, step],
        )
        .map_err(ApiError::internal)?;
        Ok(true)
    } else {
        db.execute("UPDATE moderator_checks SET failures=CASE WHEN reset_at<=?2 THEN 1 ELSE failures+1 END,
             reset_at=CASE WHEN reset_at<=?2 THEN ?2+300 ELSE reset_at END WHERE email=?1",params![email,now]).map_err(ApiError::internal)?;
        Ok(false)
    }
}

pub async fn unlock(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Verification>,
) -> ApiResult<StatusCode> {
    app.database(move |db| {
        let tx = db.transaction().map_err(ApiError::internal)?;
        let email = account::signed_in(&tx, &headers)?;
        let factor = factor(&email).ok_or_else(ApiError::missing)?;
        let now = model::now() as i64;
        let passed = verify(&tx, &email, &factor, &input.code, now)?;
        if passed {
            let token = account::session_digest(&headers)?;
            tx.execute(
                "INSERT OR REPLACE INTO moderator_grants(token,expires) VALUES (?1,?2)",
                params![token.as_ref(), now + 1800],
            )
            .map_err(ApiError::internal)?;
        }
        tx.commit().map_err(ApiError::internal)?;
        if !passed {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "Введите новый код из приложения.",
            ));
        }
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moderator_code_is_single_use_and_throttled() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(account::SCHEMA).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let factor = TOTP::new(Algorithm::SHA1, 6, 0, 30, vec![42; 20]).unwrap();
        let code = factor.generate(3000);
        assert!(verify(&db, "mod", &factor, &code, 3000).unwrap());
        for _ in 0..5 {
            assert!(!verify(&db, "mod", &factor, &code, 3001).unwrap());
        }
        assert_eq!(
            verify(&db, "mod", &factor, &code, 3002).unwrap_err().0,
            StatusCode::TOO_MANY_REQUESTS
        );
        assert!(verify(&db, "mod", &factor, &factor.generate(3330), 3330).unwrap());
    }
}
