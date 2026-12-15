use crate::{ApiError, ApiResult, App, Game, Role, game_from, mail, model};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
};
use rand::RngExt;
use ring::{
    digest, hmac,
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

const CODE_TTL: i64 = 10 * 60;
const MAX_ATTEMPTS: u8 = 5;
const SESSION_TTL: i64 = 30 * 24 * 60 * 60;
const COOKIE: &str = "santasec_session";

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS login_codes (
        id TEXT PRIMARY KEY, email TEXT NOT NULL, tag BLOB NOT NULL,
        expires INTEGER NOT NULL, attempts INTEGER NOT NULL DEFAULT 0,
        delivered INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS login_codes_email ON login_codes(email);
    CREATE TABLE IF NOT EXISTS account_sessions (
        token BLOB PRIMARY KEY, email TEXT NOT NULL, expires INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS account_sessions_expires ON account_sessions(expires);
    CREATE TABLE IF NOT EXISTS account_links (
        email TEXT NOT NULL, link TEXT NOT NULL REFERENCES links(key) ON DELETE CASCADE,
        invitation INTEGER NOT NULL DEFAULT 0, added INTEGER NOT NULL,
        PRIMARY KEY(email, link)
    );
    CREATE INDEX IF NOT EXISTS account_links_link ON account_links(link);
    CREATE TABLE IF NOT EXISTS account_profiles (
        email TEXT PRIMARY KEY, name TEXT NOT NULL, avatar TEXT NOT NULL
    );
";

pub fn initialize(db: &mut Connection) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(SCHEMA)?;
    tx.execute(
        "INSERT OR IGNORE INTO account_profiles (email, name, avatar)
         SELECT email, '', '' FROM account_sessions
         UNION
         SELECT email, '', '' FROM account_links WHERE invitation = 0",
        [],
    )?;
    tx.commit()
}

pub fn code_key() -> hmac::Key {
    let mut secret = [0; 32];
    SystemRandom::new()
        .fill(&mut secret)
        .expect("system randomness");
    hmac::Key::new(hmac::HMAC_SHA256, &secret)
}

fn code_message(id: Uuid, code: &str) -> Vec<u8> {
    let mut message = id.as_bytes().to_vec();
    message.extend_from_slice(code.as_bytes());
    message
}

fn session_key(raw: &str) -> digest::Digest {
    digest::digest(&digest::SHA256, raw.as_bytes())
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    let token = headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(name, token)| (name == COOKIE).then_some(token))?;
    (token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| token.to_owned())
}

fn session_cookie(raw: &str, max_age: i64, secure: bool) -> ApiResult<HeaderMap> {
    let secure = if secure { "; Secure" } else { "" };
    let value =
        format!("{COOKIE}={raw}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Lax{secure}");
    let mut headers = HeaderMap::new();
    headers.insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&value).map_err(ApiError::internal)?,
    );
    Ok(headers)
}

pub fn current(connection: &Connection, headers: &HeaderMap) -> ApiResult<Option<String>> {
    let Some(token) = cookie_token(headers) else {
        return Ok(None);
    };
    connection
        .query_row(
            "SELECT email FROM account_sessions WHERE token = ?1 AND expires > ?2",
            params![session_key(&token).as_ref(), model::now() as i64],
            |row| row.get(0),
        )
        .optional()
        .map_err(ApiError::internal)
}

pub fn signed_in(connection: &Connection, headers: &HeaderMap) -> ApiResult<String> {
    current(connection, headers)?
        .ok_or(ApiError::new(StatusCode::UNAUTHORIZED, "Войдите по email."))
}

pub fn save_link(
    connection: &Connection,
    email: &str,
    link: Uuid,
    invitation: bool,
) -> ApiResult<()> {
    connection
        .execute(
            "INSERT INTO account_links (email, link, invitation, added)
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT(email, link)
         DO UPDATE SET invitation = MIN(account_links.invitation, excluded.invitation)",
            params![email, link.to_string(), invitation, model::now() as i64],
        )
        .map_err(ApiError::internal)?;
    Ok(())
}

pub async fn status(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let mail = app.mail.is_some();
    app.database(move |db| {
        let email = current(db, &headers)?;
        let (name, avatar) = match &email {
            Some(email) => profile(db, email)?,
            None => Default::default(),
        };
        let tree_moderator = email.as_deref().is_some_and(crate::moderation::is_moderator);
        Ok(Json(json!({
            "email": email, "mail": mail, "name": name, "avatar": avatar, "tree_moderator": tree_moderator,
        })))
    })
    .await
}

pub fn profile(db: &Connection, email: &str) -> ApiResult<(String, String)> {
    db.query_row(
        "SELECT name, avatar FROM account_profiles WHERE email = ?1",
        [email],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map(|value| value.unwrap_or_default())
    .map_err(ApiError::internal)
}

pub fn linked_email(db: &Connection, key: Uuid) -> ApiResult<Option<String>> {
    db.query_row(
        "SELECT email FROM account_links WHERE link = ?1 AND invitation = 0 ORDER BY added, email LIMIT 1",
        [key.to_string()], |row| row.get(0),
    ).optional().map_err(ApiError::internal)
}

#[derive(Deserialize)]
pub struct ProfileRequest {
    name: String,
    avatar: String,
}

pub async fn update_profile(
    State(app): State<App>,
    headers: HeaderMap,
    Json(mut input): Json<ProfileRequest>,
) -> ApiResult<Json<Value>> {
    app.database(move |db| {
        let tx = db.transaction().map_err(ApiError::internal)?;
        let email = signed_in(&tx, &headers)?;
        let name = model::clean(&input.name, 70);
        crate::avatar::save(&tx, &mut input.avatar, &email, "")?;
        tx.execute(
            "INSERT INTO account_profiles (email, name, avatar) VALUES (?1, ?2, ?3)
             ON CONFLICT(email) DO UPDATE SET name = excluded.name, avatar = excluded.avatar",
            params![email, name, input.avatar],
        )
        .map_err(ApiError::internal)?;
        tx.commit().map_err(ApiError::internal)?;
        Ok(Json(
            json!({"email": email, "name": name, "avatar": input.avatar}),
        ))
    })
    .await
}

#[derive(Deserialize)]
pub struct CodeRequest {
    email: String,
}

pub async fn request_code(
    State(app): State<App>,
    Json(input): Json<CodeRequest>,
) -> ApiResult<Json<Value>> {
    let mailer = app.mail.as_ref().ok_or(ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "Отправка кодов ещё не настроена.",
    ))?;
    let email = mail::address(&input.email)
        .ok_or_else(|| ApiError::bad("Проверьте адрес электронной почты."))?;
    let id = Uuid::new_v4();
    let code = format!("{:06}", rand::rng().random_range(0..1_000_000));
    let tag = hmac::sign(&app.code_key, &code_message(id, &code));
    let target = email.clone();
    let (attempt, requested_at) = app
        .database(move |db| {
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(ApiError::internal)?;
            let now = model::now() as i64;
            let attempt = mail::reserve_send(&tx, &target, now, mail::Purpose::Login)?;
            tx.execute("DELETE FROM login_codes WHERE expires <= ?1", [now])
                .map_err(ApiError::internal)?;
            tx.execute(
                "INSERT INTO login_codes (id,email,tag,expires) VALUES (?1,?2,?3,?4)",
                params![id.to_string(), target, tag.as_ref(), now + CODE_TTL],
            )
            .map_err(ApiError::internal)?;
            tx.commit().map_err(ApiError::internal)?;
            Ok((attempt, now))
        })
        .await?;

    if let Err(error) = mailer.send_code(&email, &code).await {
        app.database(move |db| {
            let tx = db.transaction().map_err(ApiError::internal)?;
            mail::record_failure(&tx, attempt)?;
            tx.execute("DELETE FROM login_codes WHERE id = ?1", [id.to_string()])
                .map_err(ApiError::internal)?;
            tx.commit().map_err(ApiError::internal)
        })
        .await?;
        return Err(error);
    }
    app.database(move |db| {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        let key = id.to_string();
        tx.execute(
            "DELETE FROM login_codes WHERE email = ?1 AND id <> ?2",
            params![email, key],
        )
        .map_err(ApiError::internal)?;
        tx.execute("UPDATE login_codes SET delivered = 1 WHERE id = ?1", [&key])
            .map_err(ApiError::internal)?;
        tx.commit().map_err(ApiError::internal)?;
        let elapsed = (model::now() as i64 - requested_at).max(0);
        Ok(Json(json!({
            "challenge": id,
            "expires_in": (CODE_TTL - elapsed).max(0),
            "retry_after": (mail::LOGIN_RETRY_SECONDS - elapsed).max(0),
        })))
    })
    .await
}

#[derive(Deserialize)]
pub struct VerifyCode {
    challenge: Uuid,
    code: String,
}

fn verify_code(
    tx: &Transaction<'_>,
    key: &hmac::Key,
    input: VerifyCode,
    now: i64,
) -> ApiResult<Option<String>> {
    let id = input.challenge.to_string();
    let record: Option<(String, Vec<u8>, u8)> = tx.query_row(
        "SELECT email, tag, attempts FROM login_codes WHERE id = ?1 AND expires > ?2 AND delivered = 1",
        params![id, now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).optional().map_err(ApiError::internal)?;
    let Some((email, tag, attempts)) = record else {
        return Ok(None);
    };
    let valid = hmac::verify(key, &code_message(input.challenge, &input.code), &tag).is_ok();
    if valid || attempts + 1 >= MAX_ATTEMPTS {
        tx.execute("DELETE FROM login_codes WHERE id = ?1", [&id])
            .map_err(ApiError::internal)?;
    } else {
        tx.execute(
            "UPDATE login_codes SET attempts = attempts + 1 WHERE id = ?1",
            [&id],
        )
        .map_err(ApiError::internal)?;
    }
    Ok(valid.then_some(email))
}

pub async fn verify(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<VerifyCode>,
) -> ApiResult<(HeaderMap, Json<Value>)> {
    if input.code.len() != 6 || !input.code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ApiError::bad("Введите шесть цифр из письма."));
    }
    let old_token = cookie_token(&headers);
    let secure = app.mail.as_deref().is_some_and(mail::Mail::secure_cookie);
    let key = app.code_key.clone();
    let verified = app
        .database(move |db| {
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(ApiError::internal)?;
            let now = model::now() as i64;
            let email = verify_code(&tx, &key, input, now)?;
            let session = if let Some(email) = email {
                let raw = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
                tx.execute(
                    "INSERT OR IGNORE INTO account_profiles (email, name, avatar) VALUES (?1, '', '')",
                    [&email],
                )
                .map_err(ApiError::internal)?;
                tx.execute("DELETE FROM account_sessions WHERE expires <= ?1", [now])
                    .map_err(ApiError::internal)?;
                if let Some(old) = old_token {
                    tx.execute(
                        "DELETE FROM account_sessions WHERE token = ?1",
                        [session_key(&old).as_ref()],
                    )
                    .map_err(ApiError::internal)?;
                }
                tx.execute(
                    "INSERT INTO account_sessions (token, email, expires) VALUES (?1, ?2, ?3)",
                    params![session_key(&raw).as_ref(), email, now + SESSION_TTL],
                )
                .map_err(ApiError::internal)?;
                Some((email, raw))
            } else {
                None
            };
            tx.commit().map_err(ApiError::internal)?;
            Ok(session)
        })
        .await?;
    let (email, raw) = verified.ok_or(ApiError::new(
        StatusCode::UNAUTHORIZED,
        "Код неверный или истёк. Запросите новый, если нужно.",
    ))?;
    Ok((
        session_cookie(&raw, SESSION_TTL, secure)?,
        Json(json!({"email": email})),
    ))
}

pub async fn logout_all(
    State(app): State<App>,
    headers: HeaderMap,
    Json(_): Json<Value>,
) -> ApiResult<(HeaderMap, Json<Value>)> {
    let secure = app.mail.as_deref().is_some_and(mail::Mail::secure_cookie);
    app.database(move |db| {
        let tx = db.transaction().map_err(ApiError::internal)?;
        let email = signed_in(&tx, &headers)?;
        tx.execute("DELETE FROM account_sessions WHERE email=?1", [&email])
            .map_err(ApiError::internal)?;
        tx.execute("DELETE FROM login_codes WHERE email=?1", [&email])
            .map_err(ApiError::internal)?;
        tx.commit().map_err(ApiError::internal)
    })
    .await?;
    Ok((session_cookie("", 0, secure)?, Json(json!({}))))
}

pub async fn logout(
    State(app): State<App>,
    headers: HeaderMap,
    Json(_): Json<Value>,
) -> ApiResult<(HeaderMap, Json<Value>)> {
    let secure = app.mail.as_deref().is_some_and(mail::Mail::secure_cookie);
    if let Some(token) = cookie_token(&headers) {
        app.database(move |db| {
            db.execute(
                "DELETE FROM account_sessions WHERE token = ?1",
                [session_key(&token).as_ref()],
            )
            .map_err(ApiError::internal)?;
            Ok(())
        })
        .await?;
    }
    Ok((session_cookie("", 0, secure)?, Json(json!({}))))
}

fn role_name(role: Role) -> Option<&'static str> {
    match role {
        Role::Owner | Role::CoHost => Some("manage"),
        Role::Player(_) => Some("play"),
        _ => None,
    }
}

const INVITATION_TTL: i64 = 7 * 86400;

pub fn invited(db: &Connection, key: Uuid, email: &str) -> ApiResult<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM account_links WHERE link=?1 AND email=?2
        AND invitation=1 AND added>?3) AND NOT EXISTS(SELECT 1 FROM account_links WHERE link=?1 AND invitation=0)",
        params![key.to_string(), email, model::now() as i64 - INVITATION_TTL], |row| row.get(0))
        .map_err(ApiError::internal)
}

pub fn pending_for(
    db: &Connection,
    game: &Game,
    role: Role,
    key: Uuid,
    email: &str,
) -> ApiResult<bool> {
    let matches = match role {
        Role::Player(id) => {
            game.players
                .get(&id)
                .and_then(|p| mail::address(&p.card.email))
                .as_deref()
                == Some(email)
        }
        Role::CoHost => true,
        _ => false,
    };
    Ok(matches && invited(db, key, email)?)
}

pub fn authorize(db: &Connection, role: Role, key: Uuid, email: &str) -> ApiResult<()> {
    if role_name(role).is_none() || linked_email(db, key)?.as_deref() == Some(email) {
        Ok(())
    } else {
        Err(ApiError::missing())
    }
}

pub fn issue(db: &Connection, player: &model::Player) -> ApiResult<()> {
    if !player.card.email.is_empty() && linked_email(db, player.key)?.is_none() {
        let address = mail::address(&player.card.email)
            .ok_or_else(|| ApiError::bad("Проверьте email участника."))?;
        save_link(db, &address, player.key, true)?;
    }
    Ok(())
}

pub fn accept(
    tx: &Transaction<'_>,
    game: &mut Game,
    role: Role,
    key: Uuid,
    email: &str,
) -> ApiResult<Json<Value>> {
    if !pending_for(tx, game, role, key, email)? {
        return Err(ApiError::missing());
    }
    let member = model::token();
    match role {
        Role::Player(id) => {
            let player = game.players.get_mut(&id).ok_or_else(ApiError::missing)?;
            player.joined = true;
            player.key = member;
        }
        Role::CoHost => {
            let slot = game
                .cohosts
                .iter_mut()
                .find(|k| **k == key)
                .ok_or_else(ApiError::missing)?;
            *slot = member;
        }
        _ => return Err(ApiError::missing()),
    }
    game.event("Приглашение принято");
    crate::save(tx, game)?;
    save_link(tx, email, member, false)?;
    let slug = crate::game_links::slug_for(tx, game.owner)?;
    Ok(Json(json!({"slug":slug, "role":role_name(role)})))
}

pub fn membership(
    db: &Connection,
    game: &Game,
    email: &str,
    mode: Option<&str>,
) -> ApiResult<Option<(Uuid, Role)>> {
    let mut query = db
        .prepare(
            "SELECT a.link, a.invitation FROM account_links a
         JOIN links l ON l.key = a.link WHERE l.game_id = ?1 AND a.email = ?2
         ORDER BY a.invitation, a.added, a.link",
        )
        .map_err(ApiError::internal)?;
    let records = query
        .query_map(params![game.owner.to_string(), email], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
        })
        .map_err(ApiError::internal)?;
    let mut found = None;
    for record in records {
        let (raw, invitation) = record.map_err(ApiError::internal)?;
        let key = Uuid::parse_str(&raw).map_err(ApiError::internal)?;
        let Some(role) = game.role(key) else {
            continue;
        };
        let Some(view) = role_name(role) else {
            continue;
        };
        if mode.is_some_and(|mode| mode != view)
            || invitation && !pending_for(db, game, role, key, email)?
        {
            continue;
        }
        let priority = match role {
            Role::Player(_) if !invitation => 0,
            Role::Owner => 1,
            Role::CoHost => 2,
            _ => 3,
        };
        if found.is_none_or(|(rank, _, _)| priority < rank) {
            found = Some((priority, key, role));
        }
    }
    Ok(found.map(|(_, key, role)| (key, role)))
}

pub fn game_for_slug(db: &Connection, slug: &str) -> ApiResult<Game> {
    let owner: String = db
        .query_row(
            "SELECT game_id FROM game_slugs WHERE slug = ?1",
            [slug],
            |r| r.get(0),
        )
        .optional()
        .map_err(ApiError::internal)?
        .ok_or_else(ApiError::missing)?;
    let owner = Uuid::parse_str(&owner).map_err(ApiError::internal)?;
    Ok(game_from(db, owner)?.0)
}

pub async fn resolve(
    State(app): State<App>,
    headers: HeaderMap,
    axum::extract::Path((slug, mode)): axum::extract::Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    app.database(move |db| {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        let email = signed_in(&tx, &headers)?;
        let mut game = game_for_slug(&tx, &slug)?;
        let mode = (mode != "default").then_some(mode.as_str());
        let (mut token, mut role) =
            membership(&tx, &game, &email, mode)?.ok_or_else(ApiError::missing)?;
        if mode.is_none() && role == Role::Owner && !game.owner_participant_initialized {
            crate::backfill_owner_participant(&tx, &mut game, role, &email)?;
            (token, role) = membership(&tx, &game, &email, None)?.ok_or_else(ApiError::missing)?;
        }
        tx.commit().map_err(ApiError::internal)?;
        Ok(Json(
            json!({"token": token, "role": role_name(role), "slug": slug}),
        ))
    })
    .await
}

pub async fn games(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    app.database(move |db| {
        let email = signed_in(db, &headers)?;
        let mut query = db.prepare(
            "SELECT l.game_id, s.slug FROM account_links a JOIN links l ON l.key = a.link
             JOIN game_slugs s ON s.game_id = l.game_id WHERE a.email = ?1
             GROUP BY l.game_id, s.slug ORDER BY MAX(a.added) DESC, s.slug",
        ).map_err(ApiError::internal)?;
        let rows = query.query_map([&email], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }).map_err(ApiError::internal)?;
        let mut games = Vec::new();
        for row in rows {
            let (raw, slug) = row.map_err(ApiError::internal)?;
            let owner = Uuid::parse_str(&raw).map_err(ApiError::internal)?;
            let (game, _) = game_from(db, owner)?;
            let Some((token, role)) = membership(db, &game, &email, None)? else { continue; };
            let Some(mode) = role_name(role) else { continue; };
            let player = match role { Role::Player(id) => game.players.get(&id), _ => None };
            let pending = invited(db,token,&email)?;
            games.push(json!({
                "title": game.settings.title, "avatar": (!pending).then_some(&game.settings.avatar), "role": mode,
                "href": format!("/game/{slug}"),
                "invitation": pending,
                "participant": player.map(|p| &p.card.name),
            }));
        }
        Ok(Json(json!(games)))
    }).await
}

#[cfg(test)]
pub fn test_session(db: &Connection, email: &str) -> HeaderMap {
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    db.execute(
        "INSERT INTO account_sessions (token, email, expires) VALUES (?1, ?2, ?3)",
        params![
            session_key(&token).as_ref(),
            email,
            model::now() as i64 + SESSION_TTL
        ],
    )
    .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, format!("{COOKIE}={token}").parse().unwrap());
    headers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, GAME_SCHEMA, action, auth, create, send_mail};
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn email_session_uses_a_single_code_and_opens_delivered_games() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(GAME_SCHEMA).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch(mail::SCHEMA).unwrap();
        db.execute_batch(crate::avatar::SCHEMA).unwrap();
        db.execute_batch(crate::chat_image::SCHEMA).unwrap();
        db.execute_batch(crate::game_links::SCHEMA).unwrap();
        db.execute_batch(crate::notifications::SCHEMA).unwrap();
        let outbox = Arc::new(Mutex::new(Vec::new()));
        let app = App {
            live: Default::default(),
            db: Arc::new(Mutex::new(db)),
            code_key: code_key(),
            public: Default::default(),
            mail: Some(Arc::new(mail::Mail::test(outbox.clone()))),
        };
        let email = "katya@example.test";
        let Json(challenge) = request_code(
            State(app.clone()),
            Json(CodeRequest {
                email: email.into(),
            }),
        )
        .await
        .unwrap();
        let challenge: Uuid = serde_json::from_value(challenge["challenge"].clone()).unwrap();
        let code = outbox.lock().unwrap()[0]
            .2
            .split_whitespace()
            .nth(3)
            .unwrap()
            .to_owned();
        assert_eq!(
            request_code(
                State(app.clone()),
                Json(CodeRequest {
                    email: email.into()
                })
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::TOO_MANY_REQUESTS
        );
        let wrong_code = if code == "123456" { "654321" } else { "123456" };
        assert_eq!(
            verify(
                State(app.clone()),
                HeaderMap::new(),
                Json(VerifyCode {
                    challenge,
                    code: wrong_code.into()
                })
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::UNAUTHORIZED
        );

        let (cookie, Json(user)) = verify(
            State(app.clone()),
            HeaderMap::new(),
            Json(VerifyCode {
                challenge,
                code: code.clone(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(user["email"], email);
        let Json(stats) = crate::stats(State(app.clone())).await.unwrap();
        assert_eq!(stats["registered_santas"], 1);
        let cookie = cookie[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.contains("HttpOnly; SameSite=Lax"));
        assert_eq!(
            verify(
                State(app.clone()),
                HeaderMap::new(),
                Json(VerifyCode { challenge, code })
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::UNAUTHORIZED
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            cookie.split(';').next().unwrap().parse().unwrap(),
        );
        {
            use base64::{Engine as _, engine::general_purpose::STANDARD};
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
                .encode_image(&image::RgbImage::new(8, 8))
                .unwrap();
            let Json(saved) = update_profile(
                State(app.clone()),
                headers.clone(),
                Json(ProfileRequest {
                    name: "Катя".into(),
                    avatar: format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)),
                }),
            )
            .await
            .unwrap();
            assert!(crate::avatar::stored_id(saved["avatar"].as_str().unwrap()).is_some());
            let Json(loaded) = status(State(app.clone()), headers.clone()).await.unwrap();
            assert_eq!(loaded["name"], "Катя");
            assert_eq!(loaded["avatar"], saved["avatar"]);
        }

        let game = serde_json::from_value(json!({"settings":{"title":"Семейный обмен"}})).unwrap();
        assert_eq!(
            axum::response::IntoResponse::into_response(
                create(State(app.clone()), headers.clone(), Json(game))
                    .await
                    .unwrap()
            )
            .status(),
            StatusCode::CREATED
        );
        let Json(saved) = games(State(app.clone()), headers.clone()).await.unwrap();
        let links = saved.as_array().unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0]["href"], "/game/semeynyy-obmen");
        assert_eq!(links[0]["role"], "play");
        let Json(preferred) = resolve(
            State(app.clone()),
            headers.clone(),
            axum::extract::Path(("semeynyy-obmen".into(), "default".into())),
        )
        .await
        .unwrap();
        assert_eq!(preferred["role"], "play");
        let Json(resolved) = resolve(
            State(app.clone()),
            headers.clone(),
            axum::extract::Path(("semeynyy-obmen".into(), "manage".into())),
        )
        .await
        .unwrap();
        let owner: Uuid = serde_json::from_value(resolved["token"].clone()).unwrap();
        let mut manager = headers.clone();
        manager.insert(
            header::AUTHORIZATION,
            format!("Bearer {owner}").parse().unwrap(),
        );
        assert_eq!(auth(&manager).unwrap(), owner);

        let Json(initial) = crate::view(State(app.clone()), manager.clone())
            .await
            .unwrap();
        let organizer_id: crate::Id =
            serde_json::from_value(initial["own_player_id"].clone()).unwrap();
        assert_eq!(initial["players"][0]["id"], organizer_id);
        assert_eq!(initial["can_play"], true);
        assert_eq!(initial["players"][0]["card"]["name"], "Катя");
        assert_eq!(initial["players"][0]["filled"], false);
        assert!(
            crate::avatar::stored_id(initial["players"][0]["card"]["avatar"].as_str().unwrap())
                .is_some()
        );
        let _ = action(
            State(app.clone()),
            manager.clone(),
            Json(Action::Remove {
                id: Some(organizer_id),
            }),
        )
        .await
        .unwrap();
        let Json(reopened) = crate::view(State(app.clone()), manager.clone())
            .await
            .unwrap();
        assert_eq!(reopened["players"], json!([]));
        assert!(reopened.get("own_player_id").is_none());
        let Json(saved) = games(State(app.clone()), headers.clone()).await.unwrap();
        assert_eq!(saved[0]["href"], "/game/semeynyy-obmen");
        assert_eq!(saved[0]["role"], "manage");
        assert_eq!(saved.as_array().unwrap().len(), 1);

        let card = json!({"op":"add","card":{"name":"Катя","email":email}});
        let Json(updated) = action(
            State(app.clone()),
            manager.clone(),
            Json(serde_json::from_value(card).unwrap()),
        )
        .await
        .unwrap();
        let player_id: crate::Id =
            serde_json::from_value(updated["players"][0]["id"].clone()).unwrap();
        let player: Uuid = serde_json::from_value(updated["players"][0]["token"].clone()).unwrap();
        let mut participant = headers.clone();
        participant.insert(
            header::AUTHORIZATION,
            format!("Bearer {player}").parse().unwrap(),
        );
        assert_eq!(
            send_mail(&app, participant, player_id).await.unwrap_err().0,
            StatusCode::NOT_FOUND
        );
        let _ = send_mail(&app, manager.clone(), player_id).await.unwrap();
        {
            let messages = outbox.lock().unwrap();
            assert_eq!(messages[1].0, email);
            assert!(messages[1].1.contains("Приглашение"));
            assert!(messages[1].2.contains(&format!("#/play/{player}")));
            assert!(messages[1].2.contains("/settings"));
        }
        let Json(saved) = games(State(app.clone()), headers.clone()).await.unwrap();
        assert_eq!(saved.as_array().unwrap().len(), 1);
        assert_eq!(saved[0]["role"], "manage");
        let Json(invitation) = resolve(
            State(app.clone()),
            headers.clone(),
            axum::extract::Path(("semeynyy-obmen".into(), "play".into())),
        )
        .await
        .unwrap();
        assert_eq!(invitation["token"], player.to_string());

        let _ = action(
            State(app.clone()),
            manager,
            Json(Action::Remove {
                id: Some(player_id),
            }),
        )
        .await
        .unwrap();
        let Json(saved) = games(State(app.clone()), headers.clone()).await.unwrap();
        assert_eq!(saved.as_array().unwrap().len(), 1);
        let _ = logout(State(app.clone()), headers.clone(), Json(json!({})))
            .await
            .unwrap();
        let Json(stats) = crate::stats(State(app.clone())).await.unwrap();
        assert_eq!(stats["registered_santas"], 1);
        assert_eq!(
            games(State(app), headers).await.unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn existing_verified_accounts_are_counted_once() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(GAME_SCHEMA).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch(
            "INSERT INTO games VALUES ('game', '{}');
             INSERT INTO links VALUES ('owner', 'game'), ('invitation', 'game');
             INSERT INTO account_sessions VALUES
                (x'00', 'session@example.test', 0), (x'01', 'session@example.test', 1);
             INSERT INTO account_profiles VALUES ('owner@example.test', 'Катя', 'fox');
             INSERT INTO account_links VALUES
                ('owner@example.test', 'owner', 0, 0), ('invitee@example.test', 'invitation', 1, 0);
             INSERT INTO links VALUES ('player', 'game');
             INSERT INTO account_links VALUES ('player@example.test', 'player', 0, 0);",
        )
        .unwrap();
        initialize(&mut db).unwrap();
        initialize(&mut db).unwrap();
        let count: u32 = db
            .query_row("SELECT COUNT(*) FROM account_profiles", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 3);
        assert_eq!(profile(&db, "owner@example.test").unwrap().0, "Катя");
    }

    #[test]
    fn expired_codes_and_codes_with_five_failed_attempts_are_rejected() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(GAME_SCHEMA).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let tx = db.transaction().unwrap();
        let key = code_key();
        let now = 1000;
        for expires in [now, now + 60] {
            let challenge = Uuid::new_v4();
            let code = "654321";
            let tag = hmac::sign(&key, &code_message(challenge, code));
            tx.execute(
                "INSERT INTO login_codes (id,email,tag,expires,delivered) VALUES (?1,?2,?3,?4,1)",
                params![
                    challenge.to_string(),
                    "katya@example.test",
                    tag.as_ref(),
                    expires
                ],
            )
            .unwrap();
            if expires > now {
                for _ in 0..MAX_ATTEMPTS {
                    assert!(
                        verify_code(
                            &tx,
                            &key,
                            VerifyCode {
                                challenge,
                                code: "123456".into()
                            },
                            now
                        )
                        .unwrap()
                        .is_none()
                    );
                }
            }
            assert!(
                verify_code(
                    &tx,
                    &key,
                    VerifyCode {
                        challenge,
                        code: code.into()
                    },
                    now
                )
                .unwrap()
                .is_none()
            );
        }
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use crate::{
        GAME_SCHEMA, action, game_links,
        model::{Card, Settings},
    };
    use std::sync::{Arc, Mutex};

    fn setup() -> (App, HeaderMap, HeaderMap, Uuid) {
        let mut db = Connection::open_in_memory().unwrap();
        for schema in [
            GAME_SCHEMA,
            SCHEMA,
            game_links::SCHEMA,
            crate::avatar::SCHEMA,
        ] {
            db.execute_batch(schema).unwrap();
        }
        let mut game = Game::new(
            Settings {
                title: "Друзья".into(),
                ..Default::default()
            },
            false,
        );
        game.owner_participant_initialized = true;
        let tx = db.transaction().unwrap();
        crate::save(&tx, &game).unwrap();
        save_link(&tx, "host@example.test", game.owner, false).unwrap();
        tx.commit().unwrap();
        let owner = test_session(&db, "host@example.test");
        let guest = test_session(&db, "guest@example.test");
        let app = App {
            live: Default::default(),
            db: Arc::new(Mutex::new(db)),
            code_key: code_key(),
            mail: None,
            public: Default::default(),
        };
        (app, owner, guest, game.owner)
    }
    fn with_key(headers: &HeaderMap, key: Uuid) -> HeaderMap {
        let mut result = headers.clone();
        result.insert(
            header::AUTHORIZATION,
            format!("Bearer {key}").parse().unwrap(),
        );
        result
    }
    async fn call(app: &App, h: &HeaderMap, key: Uuid, input: Value) -> ApiResult<Value> {
        Ok(action(
            State(app.clone()),
            with_key(h, key),
            Json(serde_json::from_value(input).unwrap()),
        )
        .await?
        .0)
    }
    fn uuid(value: &Value) -> Uuid {
        serde_json::from_value(value.clone()).unwrap()
    }

    #[tokio::test]
    async fn copied_invitations_require_consent_and_rotate_on_acceptance() {
        let (app, owner, guest, key) = setup();
        let at = crate::model::now() as i64 + 3600;
        call(&app, &owner, key, json!({"op":"schedule_draw", "at":at}))
            .await
            .unwrap();
        let card = Card {
            name: "Друг".into(),
            email: "guest@example.test".into(),
            ..Default::default()
        };
        let result = call(&app, &owner, key, json!({"op":"add","card":card}))
            .await
            .unwrap();
        let invite = uuid(&result["players"][0]["token"]);
        assert!(
            crate::view(State(app.clone()), with_key(&owner, invite))
                .await
                .is_err()
        );
        let info = crate::view(State(app.clone()), with_key(&guest, invite))
            .await
            .unwrap()
            .0;
        assert_eq!(info["invitation"], true);
        assert_eq!(info["settings"]["title"], "Друзья");
        assert_eq!(info["draw_at"], at);
        assert_eq!(info["drawn"], false);
        assert!(info["settings"].get("reciprocal").is_none());
        assert!(info.get("players").is_none());
        assert!(
            call(&app, &guest, invite, json!({"op":"visit"}))
                .await
                .is_err()
        );
        let accept = json!({"op":"accept_invitation"});
        assert!(call(&app, &owner, invite, accept.clone()).await.is_err());
        assert_eq!(
            call(&app, &guest, invite, accept.clone()).await.unwrap()["role"],
            "play"
        );
        assert!(call(&app, &guest, invite, accept).await.is_err());
        let resolved = resolve(
            State(app.clone()),
            guest.clone(),
            axum::extract::Path((result["slug"].as_str().unwrap().into(), "play".into())),
        )
        .await
        .unwrap()
        .0;
        let permanent = uuid(&resolved["token"]);
        assert_ne!(permanent, invite);
        assert!(
            crate::view(State(app.clone()), with_key(&guest, permanent))
                .await
                .is_ok()
        );
        let changed = Card {
            email: "other@example.test".into(),
            ..card
        };
        assert!(
            call(
                &app,
                &owner,
                key,
                json!({"op":"edit_card","card":changed,"id":1})
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn revoked_expired_and_readdressed_links_stay_invalid() {
        let (app, owner, guest, key) = setup();
        let result = call(
            &app,
            &owner,
            key,
            json!({"op":"add","card":{"name":"Друг","email":"guest@example.test"}}),
        )
        .await
        .unwrap();
        let first = uuid(&result["players"][0]["token"]);
        let accept = json!({"op":"accept_invitation"});
        let renew = json!({"op":"refresh_invitation","id":1,"revoke":false});
        let revoke = json!({"op":"refresh_invitation","id":1,"revoke":true});
        let revoked = call(&app, &owner, key, revoke).await.unwrap();
        assert!(revoked["players"][0].get("token").is_none());
        assert!(call(&app, &guest, first, accept.clone()).await.is_err());
        let second =
            uuid(&call(&app, &owner, key, renew.clone()).await.unwrap()["players"][0]["token"]);
        app.database(|db| {
            db.execute("UPDATE account_links SET added=0 WHERE invitation=1", [])
                .unwrap();
            Ok(())
        })
        .await
        .unwrap();
        assert!(call(&app, &guest, second, accept.clone()).await.is_err());
        let third = uuid(&call(&app, &owner, key, renew).await.unwrap()["players"][0]["token"]);
        let updated = call(
            &app,
            &owner,
            key,
            json!({"op":"edit_card","id":1,"card":{"name":"Друг","email":"new@example.test"}}),
        )
        .await
        .unwrap();
        assert_ne!(third, uuid(&updated["players"][0]["token"]));
        assert!(call(&app, &guest, third, accept).await.is_err());
    }

    #[tokio::test]
    async fn cohost_needs_named_account_and_can_be_revoked() {
        let (app, owner, guest, key) = setup();
        let result = call(
            &app,
            &owner,
            key,
            json!({"op":"add_co_host","email":"guest@example.test"}),
        )
        .await
        .unwrap();
        let invite = uuid(&result["cohosts"][0]["key"]);
        let accept = json!({"op":"accept_invitation"});
        assert!(call(&app, &owner, invite, accept.clone()).await.is_err());
        assert_eq!(
            call(&app, &guest, invite, accept).await.unwrap()["role"],
            "manage"
        );
        let state = crate::view(State(app.clone()), with_key(&owner, key))
            .await
            .unwrap()
            .0;
        let member = uuid(&state["cohosts"][0]["key"]);
        assert_ne!(member, invite);
        assert!(
            crate::view(State(app.clone()), with_key(&guest, member))
                .await
                .is_ok()
        );
        call(
            &app,
            &owner,
            key,
            json!({"op":"remove_co_host","token":member}),
        )
        .await
        .unwrap();
        assert!(
            crate::view(State(app.clone()), with_key(&guest, member))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn logout_everywhere_only_revokes_own_sessions() {
        let (app, owner, guest, _) = setup();
        let second = app
            .database(|db| Ok(test_session(db, "host@example.test")))
            .await
            .unwrap();
        let _ = logout_all(State(app.clone()), owner.clone(), Json(json!({})))
            .await
            .unwrap();
        app.database(move |db| {
            assert!(current(db, &owner)?.is_none());
            assert!(current(db, &second)?.is_none());
            assert!(current(db, &guest)?.is_some());
            Ok(())
        })
        .await
        .unwrap();
    }
}
