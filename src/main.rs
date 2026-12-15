mod account;
mod avatar;
mod chat_image;
mod chat_live;
mod chat_mail;
mod draw;
mod draw_schedule;
mod game_links;
mod html;
mod mail;
mod metrika;
mod model;
mod moderation;
mod notifications;
mod photo;
mod tree_image;
mod trees;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use draw::{Id, Pairs};
use mail::Mail;
use model::{Card, ChatAudience, ChatInput, ChatNotification, ChatOutcome, Game, Role, Settings};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use uuid::Uuid;

type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug)]
struct ApiError(StatusCode, &'static str, Option<u64>);

impl ApiError {
    fn new(status: StatusCode, message: &'static str) -> Self {
        Self(status, message, None)
    }

    fn limited(delay: u64) -> Self {
        Self(
            StatusCode::TOO_MANY_REQUESTS,
            "Повторная отправка пока недоступна.",
            Some(delay),
        )
    }

    fn bad(message: &'static str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
    fn missing() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "Ссылка недействительна или карточка удалена.",
        )
    }
    fn internal(error: impl std::fmt::Display) -> Self {
        eprintln!("Internal error: {error}");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Не удалось выполнить запрос. Попробуйте ещё раз.",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = (self.0, Json(json!({ "error": self.1 }))).into_response();
        if let Some(delay) = self.2 {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, delay.into());
        }
        response
    }
}

#[derive(Clone)]
struct App {
    live: chat_live::Hub,
    db: Arc<Mutex<Connection>>,
    public: PathBuf,
    mail: Option<Arc<Mail>>,
    code_key: ring::hmac::Key,
}

impl App {
    async fn database<T, F>(&self, operation: F) -> ApiResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> ApiResult<T> + Send + 'static,
    {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let mut connection = db.lock().map_err(ApiError::internal)?;
            operation(&mut connection)
        })
        .await
        .map_err(ApiError::internal)?
    }
}

fn auth(headers: &HeaderMap) -> ApiResult<Uuid> {
    let raw = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or_else(ApiError::missing)?;
    Uuid::parse_str(raw).map_err(|_| ApiError::missing())
}

fn game_from(connection: &Connection, link: Uuid) -> ApiResult<(Game, Role)> {
    let data: Option<String> = connection.query_row(
        "SELECT games.data FROM links JOIN games ON games.id = links.game_id WHERE links.key = ?1",
        [link.to_string()], |row| row.get(0),
    ).optional().map_err(ApiError::internal)?;
    let game: Game =
        serde_json::from_str(&data.ok_or_else(ApiError::missing)?).map_err(ApiError::internal)?;
    let role = game.role(link).ok_or_else(ApiError::missing)?;
    Ok((game, role))
}

fn save(transaction: &Transaction<'_>, game: &Game) -> ApiResult<()> {
    let id = game.owner.to_string();
    let data = serde_json::to_string(game).map_err(ApiError::internal)?;
    transaction.execute(
        "INSERT INTO games (id,data) VALUES (?1,?2) ON CONFLICT(id) DO UPDATE SET data=excluded.data",
        params![id, data],
    ).map_err(ApiError::internal)?;
    game_links::reserve(transaction, game.owner, &game.settings.title)?;
    let keys: Vec<String> = game.links().map(|(key, _)| key.to_string()).collect();
    let retained = serde_json::to_string(&keys).map_err(ApiError::internal)?;
    transaction
        .execute(
            "DELETE FROM links WHERE game_id = ?1 AND key NOT IN (SELECT value FROM json_each(?2))",
            params![id, retained],
        )
        .map_err(ApiError::internal)?;
    let mut statement = transaction
        .prepare_cached(
            "INSERT INTO links (key, game_id) VALUES (?1, ?2) ON CONFLICT(key) DO NOTHING",
        )
        .map_err(ApiError::internal)?;
    for key in keys {
        statement
            .execute(params![key, id])
            .map_err(ApiError::internal)?;
    }
    Ok(())
}

fn initialize_owner_participant(
    transaction: &Transaction<'_>,
    game: &mut Game,
    email: &str,
) -> ApiResult<()> {
    let existing = account::membership(transaction, game, email, Some("play"))?;
    let mut player_key = existing.map(|(key, _)| key);
    if player_key.is_none() {
        for player in game.players.values() {
            if mail::address(&player.card.email).as_deref() == Some(email)
                && account::linked_email(transaction, player.key)?.is_none()
            {
                player_key = Some(player.key);
                break;
            }
        }
    }
    let key = if let Some(key) = player_key {
        key
    } else {
        let (name, avatar) = account::profile(transaction, email)?;
        let (_, key) = game.add(
            Card {
                name: if name.is_empty() {
                    "Организатор".into()
                } else {
                    name
                },
                avatar,
                email: email.to_owned(),
                ..Card::default()
            },
            false,
        )?;
        key
    };
    game.owner_participant_initialized = true;
    save(transaction, game)?;
    account::save_link(transaction, email, key, false)
}

fn backfill_owner_participant(
    transaction: &Transaction<'_>,
    game: &mut Game,
    role: Role,
    email: &str,
) -> ApiResult<()> {
    if role == Role::Owner
        && !game.quick
        && !game.owner_participant_initialized
        && game.pairs.is_empty()
        && game.players.len() < model::MAX_PLAYERS
    {
        initialize_owner_participant(transaction, game, email)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Create {
    settings: Settings,
    draw_at: Option<i64>,
    #[serde(default)]
    quick: bool,
    #[serde(default)]
    players: Vec<Card>,
}

async fn create(
    State(app): State<App>,
    headers: HeaderMap,
    Json(mut input): Json<Create>,
) -> ApiResult<impl IntoResponse> {
    let result = app
        .database(move |db| {
            let transaction = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(ApiError::internal)?;
            let email = account::signed_in(&transaction, &headers)?;
            if input.quick {
                return Err(ApiError::missing());
            }
            avatar::save(&transaction, &mut input.settings.avatar, &email, "")?;
            let mut game = Game::new(input.settings.validate()?, false);
            if input.draw_at.is_some() {
                game.schedule_draw(input.draw_at)?;
            }
            for mut card in input.players {
                avatar::save(&transaction, &mut card.avatar, &email, "")?;
                game.add(card, false)?;
            }
            initialize_owner_participant(&transaction, &mut game, &email)?;
            for player in game.players.values() {
                account::issue(&transaction, player)?;
            }
            account::save_link(&transaction, &email, game.owner, false)?;
            let slug = game_links::slug_for(&transaction, game.owner)?;
            transaction.commit().map_err(ApiError::internal)?;
            Ok(json!({"token": game.owner, "title": game.settings.title, "slug": slug }))
        })
        .await?;
    Ok((StatusCode::CREATED, Json(result)))
}

async fn view(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let mail = app.mail.is_some();
    app.database(move |db| {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        let email = account::signed_in(&tx, &headers)?;
        let key = auth(&headers)?;
        let (mut game, role) = game_from(&tx, key)?;
        if account::pending_for(&tx, &game, role, key, &email)? {
            let mut preview = invitation_details(&tx, &game)?;
            preview["invitation"] = json!(true);
            preview["title"] = json!(game.settings.title);
            preview["cohost"] = json!(role == Role::CoHost);
            return Ok(Json(preview));
        }
        account::authorize(&tx, role, key, &email)?;
        backfill_owner_participant(&tx, &mut game, role, &email)?;
        let mut result = annotate_game_view(&tx, &game, &email, game.view(role, mail))?;
        if role == Role::Join && avatar::stored_id(&game.settings.avatar).is_some() {
            result["settings"]["avatar"] = json!("");
        }
        result["slug"] = json!(game_links::slug_for(&tx, game.owner)?);
        if role == Role::Join && account::membership(&tx, &game, &email, Some("play"))?.is_some() {
            result["already_joined"] = json!(true);
        }
        tx.commit().map_err(ApiError::internal)?;
        Ok(Json(result))
    })
    .await
}

// Keep invitation data separate from participant settings and private cards.
fn invitation_details(db: &Connection, game: &Game) -> ApiResult<Value> {
    let settings = &game.settings;
    let avatar = if let Some(id) = avatar::stored_id(&settings.avatar) {
        avatar::jpeg(db, id)?
            .map(|jpeg| format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)))
            .unwrap_or_default()
    } else {
        settings.avatar.clone()
    };
    Ok(json!({
        "settings": {
            "title": settings.title, "avatar": avatar, "budget": settings.budget,
            "date": settings.date, "rules": settings.rules,
        },
        "drawn": !game.pairs.is_empty(), "draw_at": game.draw_at(),
    }))
}

async fn invitation_preview(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let key = auth(&headers)?;
    app.database(move |db| {
        let (game, role) = game_from(db, key)?;
        if role != Role::Join {
            return Err(ApiError::missing());
        }
        let already_joined = if let Some(email) = account::current(db, &headers)? {
            account::membership(db, &game, &email, Some("play"))?.is_some()
        } else {
            false
        };
        let mut preview = invitation_details(db, &game)?;
        preview["players"] = json!(
            game.players
                .values()
                .map(|p| &p.card.name)
                .collect::<Vec<_>>()
        );
        preview["count"] = json!(game.players.len());
        preview["slug"] = json!(game_links::slug_for(db, game.owner)?);
        preview["already_joined"] = json!(already_joined);
        Ok(Json(preview))
    })
    .await
}

async fn stats(State(app): State<App>) -> ApiResult<Json<Value>> {
    app.database(|db| {
        let (received, registered): (i64, i64) = db
            .query_row(
                "SELECT
                    (SELECT COUNT(*) FROM games, json_each(games.data, '$.players') AS player
                     WHERE json_extract(player.value, '$.received') = 1),
                    (SELECT COUNT(*) FROM account_profiles)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(ApiError::internal)?;
        Ok(Json(
            json!({"received_gifts": received, "registered_santas": registered}),
        ))
    })
    .await
}

fn annotate_game_view(
    db: &Connection,
    game: &Game,
    email: &str,
    mut view: Value,
) -> ApiResult<Value> {
    if view["owner"] == true {
        if let Some(players) = view["players"].as_array_mut() {
            for row in players {
                let id = row["id"].as_u64().ok_or_else(ApiError::missing)? as Id;
                let player = &game.players[&id];
                let member = account::linked_email(db, player.key)?.is_some();
                row["member"] = json!(member);
                if member
                    || !account::invited(
                        db,
                        player.key,
                        &mail::address(&player.card.email).unwrap_or_default(),
                    )?
                {
                    row.as_object_mut().unwrap().remove("token");
                }
            }
        }
        let mut hosts = Vec::new();
        for key in &game.cohosts {
            let target: Option<String> = db
                .query_row(
                    "SELECT email FROM account_links WHERE link=?1 ORDER BY invitation LIMIT 1",
                    [key.to_string()],
                    |r| r.get(0),
                )
                .optional()
                .map_err(ApiError::internal)?;
            let pending = account::invited(db, *key, target.as_deref().unwrap_or(""))?;
            hosts.push(json!({"key":key,"email":target,"pending":pending}));
        }
        view["cohosts"] = json!(hosts);
    }
    if let Some(owner) = view.get("owner").and_then(Value::as_bool)
        && let Some((token, Role::Player(id))) = account::membership(db, game, email, Some("play"))?
        && account::linked_email(db, token)?.as_deref() == Some(email)
    {
        view["can_play"] = json!(true);
        if owner && !game.quick {
            view["own_player_id"] = json!(id);
        }
    }
    if view.get("player_id").is_some()
        && account::membership(db, game, email, Some("manage"))?.is_some()
    {
        view["can_manage"] = json!(true);
    }
    Ok(view)
}

// Use the same player identity in the shared room from either dashboard.
// Pending invitations do not count as membership.
fn chat_key(
    db: &Connection,
    game: &Game,
    key: Uuid,
    role: Role,
    email: &str,
    channel: &str,
) -> ApiResult<Uuid> {
    if channel == "group"
        && role.manager()
        && let Some((player, _)) = account::membership(db, game, email, Some("play"))?
        && account::linked_email(db, player)?.as_deref() == Some(email)
    {
        return Ok(player);
    }
    Ok(key)
}

fn notify_chat(db: &Connection, game: &Game, notice: ChatNotification) -> ApiResult<()> {
    let title = if matches!(notice.audience, ChatAudience::Group(_)) {
        "Новое сообщение в общем чате"
    } else {
        "Новое сообщение"
    };
    let (recipients, sender) = match notice.audience {
        ChatAudience::Group(key) => (game.members().collect(), account::linked_email(db, key)?),
        ChatAudience::Player(id) => (vec![(game.players[&id].key, Role::Player(id))], None),
        ChatAudience::Organizers(id) => (
            std::iter::once((game.owner, Role::Owner))
                .chain(game.cohosts.iter().map(|&key| (key, Role::CoHost)))
                .collect(),
            account::linked_email(db, game.players[&id].key)?,
        ),
    };
    let slug = game_links::slug_for(db, game.owner)?;
    let mut notified = BTreeSet::new();
    for (member, role) in recipients {
        if let Some(email) = account::linked_email(db, member)?
            && sender.as_deref() != Some(&email)
            && notified.insert(email.clone())
            && notifications::allowed(db, &email, notifications::Kind::Message)?
        {
            let (path, _) = game
                .message_preview(notice.message, role)
                .ok_or_else(ApiError::missing)?;
            let href = format!("/game/{slug}/{path}");
            notifications::push(db, &email, title, &game.settings.title, &href)?;
            let thread = path.rsplit('/').next().unwrap_or(&path);
            chat_mail::enqueue_member(db, &email, member, Some(notice.message), thread)?;
        }
    }
    Ok(())
}

fn commit_chat(
    tx: Transaction<'_>,
    game: &Game,
    chat: ChatOutcome,
    live: &chat_live::Hub,
    email: &str,
) -> ApiResult<Json<Value>> {
    let kind = if chat.notification.is_some() {
        "message"
    } else {
        "receipt"
    };
    if chat.changed {
        save(&tx, game)?;
    }
    if let Some(image) = chat.discarded_image {
        chat_image::remove(&tx, image)?;
    }
    if let Some(notice) = chat.notification {
        notify_chat(&tx, game, notice)?;
    }
    tx.commit().map_err(ApiError::internal)?;
    if chat.changed {
        live.publish(game, &chat.channel, email, kind);
    }
    Ok(Json(chat.messages))
}

fn notify_draw(db: &Connection, game: &Game, previously_paired: &BTreeSet<Id>) -> ApiResult<()> {
    let slug = game_links::slug_for(db, game.owner)?;
    let href = format!("/game/{slug}/play#letter");
    for id in game
        .pairs
        .keys()
        .filter(|id| !previously_paired.contains(id))
    {
        if let Some(email) = account::linked_email(db, game.players[id].key)?
            && notifications::allowed(db, &email, notifications::Kind::Draw)?
        {
            notifications::push(
                db,
                &email,
                "Жеребьёвка проведена",
                &game.settings.title,
                &href,
            )?;
            chat_mail::enqueue_member(db, &email, game.players[id].key, None, "draw")?;
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Action {
    Join {
        card: Card,
    },
    Add {
        card: Card,
    },
    EditCard {
        card: Card,
        id: Option<Id>,
    },
    Visit,
    Remove {
        id: Option<Id>,
    },
    Settings {
        settings: Settings,
    },
    ScheduleDraw {
        at: Option<i64>,
    },
    DrawPreview {
        pins: BTreeMap<String, Id>,
    },
    Draw {
        pins: BTreeMap<String, Id>,
    },
    AddLate,
    Reset,
    Pairs,
    Reveal,
    Status {
        sent: bool,
        received: bool,
    },
    AcceptInvitation,
    RefreshInvitation {
        id: Id,
        revoke: bool,
    },
    AddCoHost {
        email: String,
    },
    RemoveCoHost {
        token: Uuid,
    },
    SetEmail {
        id: Id,
        email: String,
    },
    Typing {
        channel: String,
        target: Option<Id>,
    },
    Chat {
        channel: String,
        target: Option<Id>,
        text: Option<String>,
        #[serde(default)]
        mark_read: bool,
    },
    Mail {
        id: Id,
    },
}

fn parse_pins(pins: BTreeMap<String, Id>) -> ApiResult<Pairs> {
    pins.into_iter()
        .map(|(giver, recipient)| {
            let id: Id = giver
                .parse()
                .map_err(|_| ApiError::bad("Некорректное ручное назначение."))?;
            if id.to_string() != giver {
                return Err(ApiError::bad("Некорректное ручное назначение."));
            }
            Ok((id, recipient))
        })
        .collect()
}

fn apply(game: &mut Game, role: Role, action: Action, mail: bool) -> ApiResult<(bool, Value)> {
    let mut changed = true;
    let result = match (role, action) {
        (Role::Join, Action::Join { card }) => {
            if !game.pairs.is_empty() {
                return Err(ApiError::bad(
                    "Жеребьёвка уже состоялась. Попросите организатора добавить карточку.",
                ));
            }
            let (_, key) = game.add(card, true)?;
            json!({"token": key, "title": game.settings.title})
        }
        (Role::Owner, Action::Add { card }) if !game.quick => {
            game.add(card, false)?;
            game.view(Role::Owner, mail)
        }
        (Role::Player(id), Action::Visit) => {
            let player = game.players.get_mut(&id).ok_or_else(ApiError::missing)?;
            changed = !player.joined;
            if changed {
                player.joined = true;
                let name = player.card.name.clone();
                game.event(format!("{name} — карточка открыта"));
            }
            game.view(role, mail)
        }
        (role, Action::EditCard { card, id }) if !game.quick => {
            let id = match role {
                Role::Player(own) => own,
                Role::Owner => id.ok_or_else(ApiError::missing)?,
                _ => return Err(ApiError::missing()),
            };
            let card = card.validate(&game.settings)?;
            let name = card.name.clone();
            let player = game.players.get_mut(&id).ok_or_else(ApiError::missing)?;
            let card_changed = !player.card.same_contents(&card);
            let personal = matches!(role, Role::Player(_));
            changed = player.card != card
                || (personal && (player.filled != Some(true) || !player.joined));
            player.card = card;
            if personal {
                player.filled = Some(true);
                player.joined = true;
            }
            if changed {
                game.event(format!("{name} — анкета сохранена"));
            }
            let mut view = game.view(role, mail);
            if personal {
                view["card_changed"] = json!(card_changed);
            }
            view
        }
        (role, Action::Remove { id }) if !game.quick => {
            let id = match role {
                Role::Player(own) => own,
                Role::Owner => id.ok_or_else(ApiError::missing)?,
                _ => return Err(ApiError::missing()),
            };
            game.remove(id)?;
            if role.manager() {
                game.view(role, mail)
            } else {
                json!({})
            }
        }
        (role, Action::Settings { settings }) if role.manager() && !game.quick => {
            let settings = settings.validate()?;
            if !game.pairs.is_empty()
                && (settings.circle != game.settings.circle
                    || settings.reciprocal != game.settings.reciprocal)
            {
                return Err(ApiError::bad(
                    "Чтобы изменить режим жеребьёвки, сначала сбросьте результаты.",
                ));
            }
            if settings.questions != game.settings.questions {
                for player in game.players.values_mut() {
                    let old = &player.card.answers;
                    player.card.answers = settings
                        .questions
                        .iter()
                        .map(|question| {
                            game.settings
                                .questions
                                .iter()
                                .position(|q| q == question)
                                .and_then(|index| old.get(index))
                                .cloned()
                                .unwrap_or_default()
                        })
                        .collect();
                }
            }
            if !settings.address {
                for player in game.players.values_mut() {
                    player.card.address.clear();
                }
            }
            game.settings = settings;
            game.event("Настройки изменены");
            game.view(role, mail)
        }
        (Role::Owner, Action::DrawPreview { pins }) if !game.quick => {
            changed = false;
            json!({"pairs": game.find_draw(&parse_pins(pins)?)?})
        }
        (role, Action::ScheduleDraw { at }) if role.manager() && !game.quick => {
            game.schedule_draw(at)?;
            game.view(role, mail)
        }
        (role, Action::Draw { pins })
            if role.manager() && !game.quick && (role == Role::Owner || pins.is_empty()) =>
        {
            if !game.pairs.is_empty() {
                return Err(ApiError::bad("Жеребьёвка уже проведена."));
            }
            game.publish(&parse_pins(pins)?)?;
            game.view(role, mail)
        }
        (role, Action::AddLate) if role.manager() && !game.quick => {
            game.add_late()?;
            game.view(role, mail)
        }
        (role, Action::Reset) if role.manager() && !game.quick => {
            game.reset();
            game.view(role, mail)
        }
        (Role::Owner, Action::Pairs) => {
            changed = false;
            json!({"pairs": game.pairs})
        }
        (Role::Player(id), Action::Reveal) => {
            if !game.pairs.contains_key(&id) {
                return Err(ApiError::bad("Жеребьёвка ещё не прошла."));
            }
            let player = game.players.get_mut(&id).ok_or_else(ApiError::missing)?;
            changed = !player.revealed;
            if changed {
                player.revealed = true;
                let name = player.card.name.clone();
                game.event(format!("{name} — подопечный открыт"));
            }
            game.view(role, mail)
        }
        (Role::Player(id), Action::Status { sent, received })
            if game.pairs.contains_key(&id) && !game.quick =>
        {
            let player = game.players.get_mut(&id).ok_or_else(ApiError::missing)?;
            let was_sent = player.sent;
            let was_received = player.received;
            changed = was_sent != sent || was_received != received;
            player.sent = sent;
            player.received = received;
            let name = player.card.name.clone();
            if was_sent != sent {
                game.event(format!(
                    "{name} — {}",
                    if sent {
                        "подарок отправлен"
                    } else {
                        "отметка об отправке снята"
                    }
                ));
            }
            if was_received != received {
                game.event(format!(
                    "{name} — {}",
                    if received {
                        "подарок получен"
                    } else {
                        "отметка о получении снята"
                    }
                ));
            }
            game.view(role, mail)
        }
        (Role::Owner, Action::RefreshInvitation { revoke, .. }) => {
            game.event(if revoke {
                "Приглашение отозвано"
            } else {
                "Приглашение обновлено"
            });
            game.view(role, mail)
        }
        (Role::Owner, Action::AddCoHost { .. }) if !game.quick => {
            if game.cohosts.len() >= 2 {
                return Err(ApiError::bad("В игре может быть до трёх организаторов."));
            }
            game.cohosts.push(model::token());
            game.event("Добавлен соорганизатор");
            game.view(role, mail)
        }
        (Role::Owner, Action::RemoveCoHost { token }) => {
            game.cohosts.retain(|&key| key != token);
            game.event("Доступ соорганизатора отозван");
            game.view(role, mail)
        }
        (Role::Owner, Action::SetEmail { id, email }) if game.quick => {
            let player = game.players.get_mut(&id).ok_or_else(ApiError::missing)?;
            let mut card = player.card.clone();
            card.email = email;
            player.card = card.validate(&game.settings)?;
            game.view(Role::Owner, mail)
        }
        _ => return Err(ApiError::missing()),
    };
    Ok((changed, result))
}

async fn action(
    State(app): State<App>,
    headers: HeaderMap,
    Json(mut action): Json<Action>,
) -> ApiResult<Json<Value>> {
    if let Action::Mail { id } = action {
        return send_mail(&app, headers, id).await;
    }
    let mail = app.mail.is_some();
    let live = app.live.clone();
    app.database(move |db| {
        let transaction = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        let email = account::signed_in(&transaction, &headers)?;
        let key = auth(&headers)?;
        let (mut game, role) = game_from(&transaction, key)?;
        if matches!(action, Action::AcceptInvitation) {
            let result = account::accept(&transaction, &mut game, role, key, &email)?;
            transaction.commit().map_err(ApiError::internal)?;
            return Ok(result);
        }
        account::authorize(&transaction, role, key, &email)?;
        backfill_owner_participant(&transaction, &mut game, role, &email)?;
        if role == Role::Join
            && matches!(action, Action::Join { .. })
            && let Some((existing, _)) =
                account::membership(&transaction, &game, &email, Some("play"))?
        {
            let slug = game_links::slug_for(&transaction, game.owner)?;
            return Ok(Json(json!({"token": existing, "slug": slug})));
        }
        if let Action::Typing { channel, target } = &action {
            let author = chat_key(&transaction, &game, key, role, &email, channel)?;
            let (room, ..) = game.chat_route(author, channel, *target)?;
            transaction.commit().map_err(ApiError::internal)?;
            live.publish(&game, &room, &email, "typing");
            return Ok(Json(Value::Null));
        }
        if let Action::Chat {
            channel,
            target,
            text,
            mark_read,
        } = &action
        {
            let author = chat_key(&transaction, &game, key, role, &email, channel)?;
            let chat = game.chat(
                author,
                ChatInput {
                    name: channel,
                    target: *target,
                    text: text.as_deref(),
                    image: None,
                    mark_read: *mark_read,
                },
            )?;
            return commit_chat(transaction, &game, chat, &live, &email);
        }
        let previous = match (&action, role) {
            (Action::EditCard { .. }, Role::Player(id)) => game.players[&id].card.avatar.as_str(),
            (Action::EditCard { id: Some(id), .. }, Role::Owner) => game
                .players
                .get(id)
                .map(|p| p.card.avatar.as_str())
                .unwrap_or(""),
            _ => "",
        };
        match &mut action {
            Action::Join { card } | Action::Add { card } | Action::EditCard { card, .. } => {
                avatar::save(&transaction, &mut card.avatar, &email, previous)?;
                if matches!(role, Role::Join | Role::Player(_)) {
                    card.email.clone_from(&email);
                }
            }
            Action::Settings { settings } => avatar::save(
                &transaction,
                &mut settings.avatar,
                &email,
                &game.settings.avatar,
            )?,
            _ => {}
        }
        if !game.owner_participant_initialized
            && let Action::Remove { id } = &action
            && let Some(owner_email) = account::linked_email(&transaction, game.owner)?
            && let Some((_, Role::Player(own))) =
                account::membership(&transaction, &game, &owner_email, Some("play"))?
            && match role {
                Role::Owner => *id == Some(own),
                Role::Player(id) => id == own,
                _ => false,
            }
        {
            game.owner_participant_initialized = true;
        }
        // Reissuing rotates the invitation key. The old link and pending
        // membership disappear together via ON DELETE CASCADE in save().
        let mut issue_player = None;
        let mut cohost_email = None;
        match &action {
            Action::AddCoHost { email: target } if role == Role::Owner => {
                let target = mail::address(target)
                    .ok_or_else(|| ApiError::bad("Укажите email соорганизатора."))?;
                if target == email
                    || account::membership(&transaction, &game, &target, Some("manage"))?.is_some()
                {
                    return Err(ApiError::bad("Этот организатор уже добавлен."));
                }
                cohost_email = Some(target);
            }
            Action::RefreshInvitation { id, revoke } if role == Role::Owner => {
                let p = game.players.get_mut(id).ok_or_else(ApiError::missing)?;
                if account::linked_email(&transaction, p.key)?.is_some() || p.card.email.is_empty()
                {
                    return Err(ApiError::bad("Укажите email для свободной карточки."));
                }
                p.key = model::token();
                if !revoke {
                    issue_player = Some(*id);
                }
            }
            Action::Add { .. } if role == Role::Owner => issue_player = Some(game.next_player),
            Action::SetEmail { id, email } if role == Role::Owner && game.quick => {
                let p = game.players.get_mut(id).ok_or_else(ApiError::missing)?;
                if account::linked_email(&transaction, p.key)?.is_some() {
                    return Err(ApiError::bad("Нельзя менять email принятого участника."));
                }
                if mail::address(email).is_none() {
                    return Err(ApiError::bad("Проверьте email участника."));
                }
                p.key = model::token();
                issue_player = Some(*id);
            }
            Action::EditCard { id: Some(id), card } if role == Role::Owner => {
                let p = game.players.get_mut(id).ok_or_else(ApiError::missing)?;
                if p.card.email != model::clean(&card.email, 254) {
                    if account::linked_email(&transaction, p.key)?.is_some() {
                        return Err(ApiError::bad("Нельзя менять email принятого участника."));
                    }
                    p.key = model::token();
                    issue_player = Some(*id);
                }
            }
            _ => {}
        }
        let previously_paired = matches!(action, Action::Draw { .. } | Action::AddLate)
            .then(|| game.pairs.keys().copied().collect());
        let prune_images = matches!(
            action,
            Action::Draw { .. } | Action::AddLate | Action::Reset | Action::Remove { .. }
        );
        let (changed, mut result) = apply(&mut game, role, action, mail)?;
        if changed {
            save(&transaction, &game)?;
            if let Some(id) = issue_player {
                account::issue(&transaction, &game.players[&id])?;
            }
            if let Some(target) = cohost_email {
                account::save_link(
                    &transaction,
                    &target,
                    *game.cohosts.last().ok_or_else(ApiError::missing)?,
                    true,
                )?;
            }
            if prune_images {
                chat_image::prune(&transaction, &game)?;
            }
            if let Some(previously_paired) = previously_paired {
                notify_draw(&transaction, &game, &previously_paired)?;
            }
            if role == Role::Join {
                let player =
                    serde_json::from_value(result["token"].clone()).map_err(ApiError::internal)?;
                account::save_link(&transaction, &email, player, false)?;
            }
        }
        if result.get("settings").is_some() || role == Role::Join {
            result["slug"] = json!(game_links::slug_for(&transaction, game.owner)?);
        }
        let result = annotate_game_view(&transaction, &game, &email, result)?;
        transaction.commit().map_err(ApiError::internal)?;
        Ok(Json(result))
    })
    .await
}

async fn send_mail(app: &App, headers: HeaderMap, id: Id) -> ApiResult<Json<Value>> {
    let mail_configured = app.mail.is_some();
    let (email, title, player, drawn, attempt, slug, pending) = app
        .database(move |db| {
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(ApiError::internal)?;
            let account = account::signed_in(&tx, &headers)?;
            let key = auth(&headers)?;
            let (game, role) = game_from(&tx, key)?;
            account::authorize(&tx, role, key, &account)?;
            let slug = game_links::slug_for(&tx, game.owner)?;
            if role != Role::Owner {
                return Err(ApiError::missing());
            }
            if !mail_configured {
                return Err(ApiError::bad("Отправка писем ещё не настроена."));
            }
            let player = game.players.get(&id).ok_or_else(ApiError::missing)?;
            let drawn = game.pairs.contains_key(&id);
            if !game.pairs.is_empty() && !drawn {
                return Err(ApiError::missing());
            }
            let linked = account::linked_email(&tx, player.key)?;
            let pending = linked.is_none();
            let email = linked
                .or_else(|| mail::address(&player.card.email))
                .ok_or_else(|| ApiError::bad("Укажите действующий email участника."))?;
            if pending && !account::invited(&tx, player.key, &email)? {
                return Err(ApiError::bad("Обновите приглашение перед отправкой."));
            }
            let kind = if drawn {
                notifications::Kind::Draw
            } else {
                notifications::Kind::Invitation
            };
            if !notifications::allowed(&tx, &email, kind)? {
                return Err(ApiError::bad("Участник отключил такие уведомления."));
            }
            let attempt =
                mail::reserve_send(&tx, &email, model::now() as i64, mail::Purpose::Invitation)?;
            tx.commit().map_err(ApiError::internal)?;
            Ok((
                email,
                game.settings.title,
                player.key,
                drawn,
                attempt,
                slug,
                pending,
            ))
        })
        .await?;
    let config = app.mail.as_ref().expect("checked SMTP configuration");
    if let Err(error) = config
        .send_game(&email, &title, &slug, pending.then_some(player), drawn)
        .await
    {
        app.database(move |db| mail::record_failure(db, attempt))
            .await?;
        return Err(error);
    }
    app.database(move |db| {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        match game_from(&tx, player) {
            Ok((game, Role::Player(id)))
                if account::linked_email(&tx, player)?.is_none()
                    && game
                        .players
                        .get(&id)
                        .and_then(|entry| mail::address(&entry.card.email))
                        .as_deref()
                        == Some(&email) =>
            {
                // Access was bound before SMTP delivery. Never recreate a revoked invitation here.
                if !drawn && notifications::allowed(&tx, &email, notifications::Kind::Invitation)? {
                    notifications::push(
                        &tx,
                        &email,
                        "Приглашение в игру",
                        &game.settings.title,
                        &format!("/game/{slug}/play"),
                    )?;
                }
            }
            Err(error) if error.0 != StatusCode::NOT_FOUND => return Err(error),
            _ => {}
        }
        tx.commit().map_err(ApiError::internal)?;
        Ok(Json(json!({"sent": true})))
    })
    .await
}

async fn static_file(app: App, file: String) -> Response {
    use std::path::Component;
    let path = PathBuf::from(file);
    if !path
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let compressed_cities = path == std::path::Path::new("assets/tree-cities.json.gz");
    let content_type = match path.extension().and_then(|ext| ext.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("webp") => "image/webp",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("txt") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("onnx") => "application/octet-stream",
        Some("gz") if compressed_cities => "application/json",
        Some("woff2") => "font/woff2",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let result = tokio::task::spawn_blocking(move || fs::read(app.public.join(path))).await;
    match result {
        Ok(Ok(bytes)) => {
            let mut response = ([(header::CONTENT_TYPE, content_type)], bytes).into_response();
            if compressed_cities {
                response
                    .headers_mut()
                    .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            }
            response
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn index(State(app): State<App>) -> Response {
    static_file(app, "index.html".into()).await
}

async fn index_html(app: &App) -> ApiResult<String> {
    let path = app.public.join("index.html");
    tokio::task::spawn_blocking(move || fs::read_to_string(path))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)
}

async fn home_document(
    State(app): State<App>,
    headers: HeaderMap,
    uri: Uri,
) -> ApiResult<Html<String>> {
    let html = index_html(&app).await?;
    let html = match app.database(|db| trees::pinned_home_photo(db)).await {
        Ok(Some(photo)) => trees::render_home_photo(&html, &photo)?,
        _ => html,
    };
    Ok(Html(metrika::install(&html, &headers, &uri)))
}

async fn tree_preview(State(app): State<App>, headers: HeaderMap) -> ApiResult<Response> {
    app.database(move |db| trees::moderator(db, &headers))
        .await?;
    Ok(index(State(app)).await)
}

async fn health(State(app): State<App>) -> ApiResult<StatusCode> {
    app.database(|db| {
        db.query_row(
            "SELECT 1 FROM sqlite_schema WHERE name = 'games'",
            [],
            |_| Ok(()),
        )
        .map_err(ApiError::internal)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn file(State(app): State<App>, Path(file): Path<String>) -> Response {
    static_file(app, file).await
}

async fn response_headers(request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let home_page = path == "/";
    let api = path.starts_with("/api/");
    let tree_editor = matches!(path, "/trees/moderation" | "/trees/home");
    let tree_preview = path == "/trees/preview";
    let spruce_image = path == "/assets/envelope-small.webp";
    let metrika_page = metrika::public_page(path);
    let private = api
        || path.starts_with("/game/")
        || path.starts_with("/avatars/")
        || (path.starts_with("/trees/") && path != "/trees/")
        || matches!(
            path,
            "/create" | "/games" | "/login" | "/profile" | "/settings" | "/healthz" | "/privacy"
        );
    let mut response = next.run(request).await;
    let cache_spruce = spruce_image && response.status().is_success();
    let headers = response.headers_mut();
    for (name, value) in [
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        (
            "x-robots-tag",
            if private {
                "noindex, nofollow"
            } else {
                "index, follow"
            },
        ),
        (
            "content-security-policy",
            if metrika_page {
                metrika::PUBLIC_CSP
            } else if tree_editor {
                "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; font-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
            } else if tree_preview {
                "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; font-src 'self'; object-src 'none'; frame-ancestors 'self'; base-uri 'none'; form-action 'self'"
            } else {
                "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; font-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"
            },
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if api || tree_preview {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    } else if home_page {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    } else if cache_spruce {
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=3600"),
        );
    }
    response
}

const GAME_SCHEMA: &str = "PRAGMA journal_mode=WAL;
    PRAGMA foreign_keys=ON;
    CREATE TABLE IF NOT EXISTS games (id TEXT PRIMARY KEY, data TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS links (key TEXT PRIMARY KEY, game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE);
    CREATE INDEX IF NOT EXISTS links_game ON links(game_id);";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    match dotenvy::dotenv() {
        Ok(_) => {}
        Err(dotenvy::Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Не удалось прочитать файл .env.".into()),
    }
    let database =
        PathBuf::from(env::var("DATABASE_PATH").unwrap_or_else(|_| "data/santasec.sqlite3".into()));
    if let Some(parent) = database
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let mut db = Connection::open(database)?;
    db.busy_timeout(Duration::from_secs(4))?;
    db.execute_batch(GAME_SCHEMA)?;
    db.execute_batch(draw_schedule::SCHEMA)?;
    db.execute_batch(chat_image::SCHEMA)?;
    db.execute_batch(game_links::SCHEMA)?;
    game_links::backfill(&mut db).map_err(|error| std::io::Error::other(error.1))?;
    account::initialize(&mut db)?;
    db.execute_batch(mail::SCHEMA)?;
    db.execute_batch(avatar::SCHEMA)?;
    chat_mail::initialize(&mut db)?;
    notifications::initialize(&mut db)?;
    trees::initialize(&mut db)?;
    let app = App {
        live: Default::default(),
        code_key: account::code_key(),
        db: Arc::new(Mutex::new(db)),
        mail: Mail::from_env()?.map(Arc::new),
        public: PathBuf::from(env::var("PUBLIC_DIR").unwrap_or_else(|_| "public".into())),
    };
    tokio::spawn(avatar::cleanup(app.clone()));
    tokio::spawn(chat_mail::deliver(app.clone()));
    tokio::spawn(draw_schedule::run(app.clone()));
    let address = env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let router = Router::new()
        .route("/", get(home_document))
        .route("/index.html", get(|| async { Redirect::permanent("/") }))
        .route("/healthz", get(health))
        .route("/create", get(index))
        .route("/quick", get(|| async { Redirect::temporary("/create") }))
        .route("/game/{slug}", get(index))
        .route("/game/{slug}/{*game_path}", get(index))
        .route("/games", get(index))
        .route("/login", get(index))
        .route("/profile", get(index))
        .route("/settings", get(index))
        .route("/trees", get(trees::gallery_document))
        .route("/trees/", get(|| async { Redirect::permanent("/trees") }))
        .route("/trees/upload", get(index))
        .route("/trees/mine", get(index))
        .route("/trees/moderation", get(index))
        .route("/trees/home", get(index))
        .route("/trees/preview", get(tree_preview))
        .route("/avatars/{id}", get(avatar::file))
        .route("/privacy", get(index))
        .route("/api/games", post(create))
        .route("/api/game", get(view))
        .route("/api/game/invitation", get(invitation_preview))
        .route("/api/chat/events/{slug}/{mode}", get(chat_live::events))
        .route("/api/chat/images/{id}", get(chat_image::file))
        .route(
            "/api/chat/images",
            post(chat_image::upload).layer(DefaultBodyLimit::max(photo::MAX_UPLOAD_BODY)),
        )
        .route("/api/game/resolve/{slug}/{mode}", get(account::resolve))
        .route("/api/stats", get(stats))
        .route("/api/trees", get(trees::gallery))
        .route("/api/trees/mine", get(trees::mine))
        .route("/api/trees/moderation", get(trees::moderation))
        .route("/api/trees/featured", get(trees::featured))
        .route("/api/trees/{id}/photo", get(trees::photo))
        .route("/api/trees/{id}/mask", get(trees::mask))
        .route("/api/trees/{id}/foreground", get(trees::foreground))
        .route("/api/trees/{id}/like", post(trees::like))
        .route(
            "/api/trees/{id}/home",
            get(trees::home)
                .post(trees::update_home)
                .layer(DefaultBodyLimit::max(trees::MAX_REVIEW_BODY)),
        )
        .route(
            "/api/trees/upload",
            post(trees::upload).layer(DefaultBodyLimit::max(photo::MAX_UPLOAD_BODY)),
        )
        .route(
            "/api/trees/{id}/review",
            post(trees::review).layer(DefaultBodyLimit::max(trees::MAX_REVIEW_BODY)),
        )
        .route("/api/account", get(account::status))
        .route("/api/account/profile", post(account::update_profile))
        .route("/api/account/notifications", get(notifications::list))
        .route("/api/account/notifications/read", post(notifications::mark))
        .route(
            "/api/account/notifications/settings",
            get(notifications::settings).post(notifications::update_settings),
        )
        .route(
            "/api/account/code",
            post(account::request_code).layer(middleware::from_fn(mail::login_limit)),
        )
        .route("/api/account/verify", post(account::verify))
        .route("/api/account/logout", post(account::logout))
        .route("/api/account/logout-all", post(account::logout_all))
        .route("/api/account/games", get(account::games))
        .route("/api/action", post(action))
        .route("/{*file}", get(file))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn(response_headers))
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("Тайный Санта · http://{}", listener.local_addr()?);
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn anonymous_preview_accepts_lobby_links_and_only_shows_game_and_names() {
        let mut db = Connection::open_in_memory().unwrap();
        for schema in [
            GAME_SCHEMA,
            account::SCHEMA,
            avatar::SCHEMA,
            game_links::SCHEMA,
        ] {
            db.execute_batch(schema).unwrap();
        }
        let mut game = Game::new(
            Settings {
                title: "Подарки коллегам".into(),
                avatar: "fox".into(),
                address: true,
                rules: "Обмен в офисе\nв 18:00".into(),
                questions: vec!["Частный вопрос".into()],
                reciprocal: true,
                ..Default::default()
            },
            false,
        );
        let at = model::now() as i64 + 3600;
        game.schedule_draw(Some(at)).unwrap();
        let (_, player) = game
            .add(
                Card {
                    name: "Участник".into(),
                    email: "member@example.test".into(),
                    wishes: "Секретное пожелание".into(),
                    address: "Частный адрес".into(),
                    ..Default::default()
                },
                false,
            )
            .unwrap();
        let tx = db.transaction().unwrap();
        save(&tx, &game).unwrap();
        tx.commit().unwrap();
        let app = App {
            live: Default::default(),
            db: Arc::new(Mutex::new(db)),
            public: "public".into(),
            mail: None,
            code_key: account::code_key(),
        };
        let headers = |token| {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::AUTHORIZATION,
                format!("Bearer {token}").parse().unwrap(),
            );
            headers
        };
        let Json(preview) = invitation_preview(State(app.clone()), headers(game.lobby))
            .await
            .unwrap();
        assert_eq!(preview["players"], json!(["Участник"]));
        assert_eq!(preview["settings"]["avatar"], "fox");
        assert_eq!(preview["settings"]["rules"], "Обмен в офисе\nв 18:00");
        assert_eq!(preview["settings"].as_object().unwrap().len(), 5);
        assert_eq!(preview["draw_at"], at);
        assert_eq!(preview["drawn"], false);
        for token in [game.owner, player, Uuid::new_v4()] {
            assert_eq!(
                invitation_preview(State(app.clone()), headers(token))
                    .await
                    .unwrap_err()
                    .0,
                StatusCode::NOT_FOUND
            );
        }
        assert_eq!(
            view(State(app), headers(game.lobby)).await.unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn reciprocal_partners_have_two_separate_dialogs() {
        let mut game = Game::new(
            Settings {
                reciprocal: true,
                ..Default::default()
            },
            false,
        );
        let mut players = Vec::new();
        for name in ["Аня", "Борис", "Вера", "Глеб"] {
            players.push(
                game.add(
                    Card {
                        name: name.into(),
                        ..Default::default()
                    },
                    true,
                )
                .unwrap()
                .0,
            );
        }
        let [a, b, c, d] = players.try_into().unwrap();
        game.publish(&Pairs::from([(a, b)])).unwrap();
        game.players.get_mut(&a).unwrap().revealed = true;
        game.players.get_mut(&b).unwrap().revealed = true;
        assert!(
            !game.view(Role::Player(a), false)["settings"]
                .as_object()
                .unwrap()
                .contains_key("reciprocal")
        );
        assert_eq!(
            game.view(Role::Player(a), false)["recipient"]["name"],
            "Борис"
        );
        assert!(
            !game
                .view(Role::Player(a), false)
                .as_object()
                .unwrap()
                .contains_key("pairs")
        );

        let mut chat = |id, name, text| {
            game.chat(
                game.players[&id].key,
                ChatInput {
                    name,
                    target: None,
                    text,
                    image: None,
                    mark_read: true,
                },
            )
            .unwrap()
        };
        chat(a, "recipient", Some("Для подопечного"));
        chat(a, "santa", Some("Для Санты"));
        assert_eq!(
            chat(b, "santa", None).messages[0]["text"],
            "Для подопечного"
        );
        assert_eq!(chat(b, "recipient", None).messages[0]["text"], "Для Санты");
        assert_eq!(chat(b, "santa", None).messages.as_array().unwrap().len(), 1);
        assert_eq!(
            chat(b, "recipient", None)
                .messages
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // The same person can be on the other end of both conversations.
        // Neither opening the thread nor replying in the other one is a receipt.
        assert!(!chat(b, "recipient", None).changed);
        chat(b, "santa", Some("Ответ в другом диалоге"));
        assert_eq!(chat(a, "santa", None).messages[0]["read"], false);
        chat(b, "recipient", Some("Ответ Санты"));
        chat(a, "santa", Some("Новый вопрос"));
        assert!(!chat(b, "recipient", None).changed);
        let messages = chat(a, "santa", None).messages;
        assert_eq!(messages[0]["read"], true);
        assert_eq!(messages[2]["read"], false);

        game.remove(b).unwrap();
        assert_eq!(game.pairs, Pairs::from([(c, d), (d, c)]));
        assert!(game.add_late().is_err());
        let new = game
            .add(
                Card {
                    name: "Даша".into(),
                    ..Default::default()
                },
                true,
            )
            .unwrap()
            .0;
        game.add_late().unwrap();
        assert_eq!(game.pairs[&a], new);
        assert_eq!(game.pairs[&new], a);
    }

    #[test]
    fn draw_endpoint_reads_numeric_ids_from_json_object_keys() {
        let json = r#"{"op":"draw_preview","pins":{"1":3,"2":1}}"#;
        let Action::DrawPreview { pins } = serde_json::from_str(json).unwrap() else {
            panic!("expected a draw preview action");
        };
        assert_eq!(parse_pins(pins).unwrap(), Pairs::from([(1, 3), (2, 1)]));
        assert!(parse_pins(BTreeMap::from([("01".into(), 2)])).is_err());
    }

    #[test]
    fn group_chat_survives_draw_and_reset_without_mixing_private_messages() {
        let mut game = Game::new(Settings::default(), false);
        let (first, player) = game
            .add(
                Card {
                    name: "Оля".into(),
                    avatar: "fox".into(),
                    email: "olya@example.test".into(),
                    ..Default::default()
                },
                true,
            )
            .unwrap();
        let (_, other) = game
            .add(
                Card {
                    name: "Иван".into(),
                    ..Default::default()
                },
                true,
            )
            .unwrap();
        let cohost = model::token();
        game.cohosts.push(cohost);
        let input = |text| ChatInput {
            name: "group",
            target: None,
            text,
            image: None,
            mark_read: true,
        };
        for key in [game.lobby, game.results, model::token()] {
            assert!(game.chat(key, input(None)).is_err());
            assert!(game.chat(key, input(Some("Нет доступа"))).is_err());
        }
        let photo = model::ChatImage {
            id: model::token(),
            width: 8,
            height: 8,
        };
        let sent = game
            .chat(
                player,
                ChatInput {
                    image: Some(photo),
                    ..input(Some("Всем привет"))
                },
            )
            .unwrap();
        let message = sent.notification.unwrap().message;
        assert_eq!(sent.messages[0]["mine"], true);
        assert!(game.message_preview(message, Role::Join).is_none());
        assert_eq!(
            game.message_preview(message, Role::CoHost).unwrap().0,
            "manage/chat/group"
        );
        game.chat(game.owner, input(Some("Привет!"))).unwrap();
        let group = game.chat(cohost, input(None)).unwrap().messages;
        assert_eq!(group[0]["label"], "Оля");
        assert_eq!(group[0]["avatar"], "fox");
        assert_eq!(group[1]["mine"], false);
        assert!(!group.to_string().contains("@example.test"));
        assert!(!group.to_string().contains(&player.to_string()));
        let viewers = game.chat_image_viewers(photo.id).unwrap();
        assert_eq!(viewers.len(), 4);
        for key in [game.owner, cohost, player, other] {
            assert!(viewers.contains(&key));
        }
        game.publish(&Pairs::new()).unwrap();
        game.chat(
            other,
            ChatInput {
                name: "santa",
                ..input(Some("Секрет"))
            },
        )
        .unwrap();
        let group = game
            .chat(player, input(Some("После жеребьёвки")))
            .unwrap()
            .messages;
        assert_eq!(group[0]["read"], true);
        assert_eq!(group.as_array().unwrap().len(), 3);
        assert!(!group.to_string().contains("Секрет"));
        game.reset();
        game.remove(first).unwrap();
        assert!(game.chat(player, input(None)).is_err());
        assert!(!game.chat_image_viewers(photo.id).unwrap().contains(&player));
        assert_eq!(
            game.chat(other, input(None)).unwrap().messages[2]["text"],
            "После жеребьёвки"
        );
    }

    #[test]
    fn group_notifications_use_verified_members_once_per_account() {
        let mut db = Connection::open_in_memory().unwrap();
        for schema in [
            GAME_SCHEMA,
            account::SCHEMA,
            chat_mail::SCHEMA,
            game_links::SCHEMA,
            notifications::SCHEMA,
        ] {
            db.execute_batch(schema).unwrap();
        }
        let mut game = Game::new(Settings::default(), false);
        let mut add = |name: &str| {
            game.add(
                Card {
                    name: name.into(),
                    ..Default::default()
                },
                true,
            )
            .unwrap()
            .1
        };
        let host = add("Аня");
        let sender = add("Коля");
        let pending = add("Боря");
        let muted = add("Юля");
        let tx = db.transaction().unwrap();
        save(&tx, &game).unwrap();
        for (key, email) in [
            (game.owner, "host@example.test"),
            (host, "host@example.test"),
            (sender, "friend@example.test"),
            (pending, "pending@example.test"),
            (muted, "muted@example.test"),
        ] {
            account::save_link(&tx, email, key, key == pending).unwrap();
        }
        tx.execute("INSERT INTO notification_preferences(email,enabled,messages,draws) VALUES('muted@example.test',1,0,1)",[]).unwrap();
        let author = chat_key(
            &tx,
            &game,
            game.owner,
            Role::Owner,
            "host@example.test",
            "group",
        )
        .unwrap();
        assert_eq!(author, host);
        tx.commit().unwrap();
        for key in [sender, author] {
            let chat = game
                .chat(
                    key,
                    ChatInput {
                        name: "group",
                        target: None,
                        text: Some("Привет"),
                        image: None,
                        mark_read: false,
                    },
                )
                .unwrap();
            let tx = db.transaction().unwrap();
            let _ = commit_chat(tx, &game, chat, &Default::default(), "").unwrap();
        }
        let tx = db.transaction().unwrap();
        for table in ["chat_mail", "notifications"] {
            let total: i64 = tx
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(total, 2);
        }
        for (email, path, name) in [
            ("host@example.test", "manage/chat/group", "Коля"),
            ("friend@example.test", "play/chat/group", "Аня"),
        ] {
            let payload: String = tx
                .query_row(
                    "SELECT payload FROM chat_mail WHERE email=?1",
                    [email],
                    |r| r.get(0),
                )
                .unwrap();
            let Some(mail::Notice::Chat {
                href,
                preview: Some(preview),
                ..
            }) = chat_mail::resolve(&tx, email, &payload).unwrap()
            else {
                panic!()
            };
            assert!(href.ends_with(path));
            assert_eq!(preview.sender, name);
        }
    }

    #[tokio::test]
    async fn private_chat_enforces_roles_and_queues_one_notification_per_write() {
        let mut db = Connection::open_in_memory().unwrap();
        for schema in [
            GAME_SCHEMA,
            account::SCHEMA,
            avatar::SCHEMA,
            chat_image::SCHEMA,
            chat_mail::SCHEMA,
            game_links::SCHEMA,
            notifications::SCHEMA,
        ] {
            db.execute_batch(schema).unwrap();
        }
        let mut game = Game::new(Settings::default(), false);
        let (first, giver) = game
            .add(
                Card {
                    name: "Даритель".into(),
                    email: "giver@example.test".into(),
                    ..Card::default()
                },
                true,
            )
            .unwrap();
        let (second, recipient) = game
            .add(
                Card {
                    name: "Подопечный".into(),
                    email: "recipient@example.test".into(),
                    ..Card::default()
                },
                true,
            )
            .unwrap();
        let (third, stranger) = game
            .add(
                Card {
                    name: "Участник".into(),
                    ..Card::default()
                },
                true,
            )
            .unwrap();
        let owner = game.owner;
        let cohost = model::token();
        game.cohosts.push(cohost);
        game.publish(&Pairs::from([
            (first, second),
            (second, third),
            (third, first),
        ]))
        .unwrap();
        let tx = db.transaction().unwrap();
        save(&tx, &game).unwrap();
        account::save_link(&tx, "recipient@example.test", recipient, false).unwrap();
        tx.commit().unwrap();
        let sessions = [
            (owner, "owner@example.test"),
            (cohost, "cohost@example.test"),
            (giver, "giver@example.test"),
            (recipient, "recipient@example.test"),
            (stranger, "stranger@example.test"),
        ]
        .into_iter()
        .map(|(key, email)| {
            account::save_link(&db, email, key, false).unwrap();
            (key, account::test_session(&db, email))
        })
        .collect::<BTreeMap<_, _>>();
        let app = App {
            live: Default::default(),
            db: Arc::new(Mutex::new(db)),
            public: PathBuf::new(),
            mail: None,
            code_key: account::code_key(),
        };
        let call = |key: Uuid, body: Value| {
            let mut headers = sessions[&key].clone();
            headers.insert(
                header::AUTHORIZATION,
                format!("Bearer {key}").parse().unwrap(),
            );
            action(
                State(app.clone()),
                headers,
                Json(serde_json::from_value(body).unwrap()),
            )
        };
        for key in [cohost, giver, recipient] {
            assert_eq!(
                call(key, json!({"op":"pairs"})).await.unwrap_err().0,
                StatusCode::NOT_FOUND
            );
        }
        let cohost_view = game.view(Role::CoHost, false);
        assert!(cohost_view["events"].is_null());
        assert!(cohost_view["players"][0].get("token").is_none());
        assert_eq!(
            call(
                giver,
                json!({"op":"chat","channel":"recipient","text":"Рано"})
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(giver, json!({"op":"typing","channel":"recipient"}))
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
        let _ = call(giver, json!({"op":"reveal"})).await.unwrap();
        let Json(sent) = call(
            giver,
            json!({"op":"chat","channel":"recipient","text":"Подарок в пути"}),
        )
        .await
        .unwrap();
        assert_eq!(sent[0]["read"], false);
        let Json(incoming) = call(recipient, json!({"op":"chat","channel":"santa"}))
            .await
            .unwrap();
        assert_eq!(incoming[0]["label"], "Тайный Санта");
        assert!(incoming[0].get("avatar").is_none());
        assert!(incoming[0].get("author").is_none());
        let Json(unrelated) = call(
            stranger,
            json!({"op":"chat","channel":"santa","mark_read":true}),
        )
        .await
        .unwrap();
        assert_eq!(unrelated, json!([]));
        let Json(unread) = call(
            giver,
            json!({"op":"chat","channel":"recipient","mark_read":true}),
        )
        .await
        .unwrap();
        assert_eq!(unread[0]["read"], false);
        let _ = call(
            recipient,
            json!({"op":"chat","channel":"santa","mark_read":true}),
        )
        .await
        .unwrap();
        let Json(receipt) = call(giver, json!({"op":"chat","channel":"recipient"}))
            .await
            .unwrap();
        assert_eq!(receipt[0]["read"], true);
        assert_eq!(
            call(
                recipient,
                json!({"op":"chat","channel":"group","target":third,"text":"Всем привет"})
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(
                recipient,
                json!({"op":"chat","channel":"santa","target":third,"text":"В обход пары"})
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::NOT_FOUND
        );
        let _ = call(
            recipient,
            json!({"op":"chat","channel":"santa","text":"Спасибо!"}),
        )
        .await
        .unwrap();
        let _ = call(
            owner,
            json!({"op":"chat","channel":"host","target":second,"text":"Напоминание"}),
        )
        .await
        .unwrap();
        let Json(from_host) = call(
            recipient,
            json!({"op":"chat","channel":"host","mark_read":true}),
        )
        .await
        .unwrap();
        assert_eq!(from_host[0]["text"], "Напоминание");
        let Json(host_receipt) = call(owner, json!({"op":"chat","channel":"host","target":second}))
            .await
            .unwrap();
        assert_eq!(host_receipt[0]["read"], true);
        assert_eq!(
            call(
                recipient,
                json!({"op":"chat","channel":"host","target":third,"text":"Чужой диалог"})
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::NOT_FOUND
        );
        let _ = call(
            giver,
            json!({"op":"chat","channel":"recipient","mark_read":true}),
        )
        .await
        .unwrap();
        let _ = call(giver, json!({"op":"typing","channel":"recipient"}))
            .await
            .unwrap();
        let Json(before_reply) = call(recipient, json!({"op":"chat","channel":"santa"}))
            .await
            .unwrap();
        assert_eq!(before_reply[1]["read"], false);
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let photo = format!(
            "data:image/jpeg;base64,{}",
            STANDARD.encode(include_bytes!("santa-avatar-mail.jpg"))
        );
        let mut headers = sessions[&giver].clone();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {giver}").parse().unwrap(),
        );
        let Json(with_image) = chat_image::upload(
            State(app.clone()),
            headers,
            Json(serde_json::from_value(json!({"channel":"recipient","photo": photo})).unwrap()),
        )
        .await
        .unwrap();
        let image: Uuid = serde_json::from_value(with_image[2]["image"]["id"].clone()).unwrap();
        assert_eq!(with_image[2]["text"], "");
        let Json(incoming) = call(
            recipient,
            json!({"op":"chat","channel":"santa","mark_read":true}),
        )
        .await
        .unwrap();
        assert_eq!(incoming[2]["image"]["id"], json!(image));
        assert_eq!(incoming[1]["read"], true);
        assert_eq!(incoming[2]["label"], "Тайный Санта");
        let Json(receipt) = call(giver, json!({"op":"chat","channel":"recipient"}))
            .await
            .unwrap();
        assert_eq!(receipt[2]["read"], true);
        for key in [giver, recipient] {
            let (headers, jpeg) =
                chat_image::file(State(app.clone()), sessions[&key].clone(), Path(image))
                    .await
                    .unwrap();
            assert_eq!(headers[0].1, "image/jpeg");
            assert!(jpeg.starts_with(&[0xff, 0xd8]));
        }
        for key in [stranger, owner, cohost] {
            assert_eq!(
                chat_image::file(State(app.clone()), sessions[&key].clone(), Path(image))
                    .await
                    .unwrap_err()
                    .0,
                StatusCode::NOT_FOUND
            );
        }
        assert_eq!(
            chat_image::file(State(app.clone()), HeaderMap::new(), Path(image))
                .await
                .unwrap_err()
                .0,
            StatusCode::UNAUTHORIZED
        );
        let image_notice: String = app
            .database(|db| {
                db.query_row(
                    "SELECT payload FROM chat_mail ORDER BY id DESC LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .map_err(ApiError::internal)
            })
            .await
            .unwrap();
        let image_notice: Value = serde_json::from_str(&image_notice).unwrap();
        assert!(image_notice.get("preview").is_none());
        assert!(image_notice.get("message").is_some());
        assert!(!image_notice.to_string().contains(&image.to_string()));
        let pending_chat = image_notice.to_string();
        let check = pending_chat.clone();
        app.database(move |db| {
            let Some(mail::Notice::Chat {
                preview: Some(preview),
                ..
            }) = chat_mail::resolve(db, "recipient@example.test", &check)?
            else {
                panic!()
            };
            assert_eq!(preview.sender, "Тайный Санта");
            assert_eq!(preview.text, "Фотография");
            let host_job:String=db.query_row("SELECT payload FROM chat_mail WHERE json_extract(payload,'$.dialog')='host'",[],|r|r.get(0)).unwrap();
            let Some(mail::Notice::Chat{preview:Some(host),..})=chat_mail::resolve(db,"recipient@example.test",&host_job)? else {panic!()};
            assert_eq!(host.sender,"Организаторы игры");
            assert!(host.avatar.is_empty());
            db.execute("INSERT INTO notification_preferences(email,enabled,messages,draws,previews) VALUES ('recipient@example.test',1,1,1,0)",[]).unwrap();
            assert!(matches!(chat_mail::resolve(db,"recipient@example.test",&check)?,Some(mail::Notice::Chat{preview:None,..})));
            db.execute("DELETE FROM notification_preferences WHERE email='recipient@example.test'",[]).unwrap();
            assert!(chat_mail::resolve(db, "other@example.test", &check)?.is_none());
            Ok(())
        })
        .await
        .unwrap();
        let _ = call(
            recipient,
            json!({"op":"status","sent":false,"received":true}),
        )
        .await
        .unwrap();
        let Json(stored_stats) = stats(State(app.clone())).await.unwrap();
        assert_eq!(stored_stats["received_gifts"], 1);
        let pending = app
            .database(|db| {
                let mut query = db
                    .prepare("SELECT email FROM chat_mail ORDER BY id")
                    .unwrap();
                Ok(query
                    .query_map([], |row| row.get::<_, String>(0))
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap())
            })
            .await
            .unwrap();
        assert_eq!(
            pending,
            [
                "recipient@example.test",
                "giver@example.test",
                "recipient@example.test",
                "recipient@example.test",
            ]
        );
        let outbox = Arc::new(Mutex::new(Vec::new()));
        let mut delivery_app = app.clone();
        delivery_app.mail = Some(Arc::new(Mail::test(outbox.clone())));
        let worker = tokio::spawn(chat_mail::deliver(delivery_app));
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if !outbox.lock().unwrap().is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        worker.abort();
        {
            let messages = outbox.lock().unwrap();
            assert_eq!(messages[0].0, "recipient@example.test");
            assert!(messages[0].1.contains("Новое сообщение"));
            assert!(messages[0].2.contains("/play/chat/santa"));
            assert!(messages[0].2.contains("Тайный Санта\nПодарок в пути"));
            assert!(messages[0].2.contains("/settings"));
            assert!(
                !messages[0].2.contains("Даритель") && !messages[0].2.contains(&giver.to_string())
            );
        }
        let _ = call(owner, json!({"op":"reset"})).await.unwrap();
        app.database(move |db| {
            assert!(chat_mail::resolve(db, "recipient@example.test", &pending_chat)?.is_none());
            Ok(())
        })
        .await
        .unwrap();
        let count = app
            .database(|db| {
                db.query_row("SELECT COUNT(*) FROM chat_images", [], |row| {
                    row.get::<_, i64>(0)
                })
                .map_err(ApiError::internal)
            })
            .await
            .unwrap();
        assert_eq!(count, 0);

        let Json(question) = call(
            recipient,
            json!({"op":"chat","channel":"host","text":"Когда обмениваемся?"}),
        )
        .await
        .unwrap();
        assert_eq!(question[1]["mine"], true);
        let Json(inbox) = call(
            cohost,
            json!({"op":"chat","channel":"host","target":second}),
        )
        .await
        .unwrap();
        assert_eq!(inbox[1]["text"], "Когда обмениваемся?");
        let Json(unrelated) = call(stranger, json!({"op":"chat","channel":"host"}))
            .await
            .unwrap();
        assert_eq!(unrelated, json!([]));
        let Json(reply) = call(
            owner,
            json!({"op":"chat","channel":"host","target":second,"text":"В субботу"}),
        )
        .await
        .unwrap();
        assert_eq!(reply[2]["text"], "В субботу");
        app.database(move |db| {
            for email in ["owner@example.test", "cohost@example.test"] {
                let job: String = db
                    .query_row(
                        "SELECT payload FROM chat_mail WHERE email=?1 ORDER BY id DESC LIMIT 1",
                        [email],
                        |row| row.get(0),
                    )
                    .unwrap();
                let Some(mail::Notice::Chat {
                    href,
                    preview: Some(preview),
                    ..
                }) = chat_mail::resolve(db, email, &job)?
                else {
                    panic!()
                };
                assert!(href.ends_with(&format!("/manage/chat/{second}")));
                assert_eq!(preview.sender, "Подопечный");
                assert_eq!(preview.text, "Когда обмениваемся?");
                assert!(chat_mail::resolve(db, "stranger@example.test", &job)?.is_none());
            }
            Ok(())
        })
        .await
        .unwrap();
    }

    #[test]
    fn players_see_card_completion_and_only_opened_recipient_details() {
        let settings = Settings {
            address: true,
            ..Settings::default()
        };
        let mut game = Game::new(settings, false);
        let (first, _) = game
            .add(
                Card {
                    name: "Катя".into(),
                    ..Card::default()
                },
                false,
            )
            .unwrap();
        let (second, _) = game
            .add(
                Card {
                    name: "Антон".into(),
                    wishes: "Книга".into(),
                    address: "Личный адрес".into(),
                    email: "anton@example.test".into(),
                    avatar: "fox".into(),
                    ..Card::default()
                },
                true,
            )
            .unwrap();
        let role = Role::Player(first);
        let (_, before) = apply(&mut game, role, Action::Visit, false).unwrap();
        assert_eq!(before["filled"], false);
        assert_eq!(
            before["players"][1],
            json!({
                "id": second, "name": "Антон", "avatar": "fox", "filled": true,
            })
        );
        assert_eq!(before["draw_published"], false);
        assert!(before["recipient"].is_null());

        let invalid = Card {
            name: "Катя".into(),
            avatar: "unknown".into(),
            ..Card::default()
        };
        assert!(
            apply(
                &mut game,
                role,
                Action::EditCard {
                    card: invalid,
                    id: None
                },
                false
            )
            .is_err()
        );
        let card = Card {
            name: "Катя".into(),
            avatar: "owl".into(),
            ..Card::default()
        };
        let (_, saved) =
            apply(&mut game, role, Action::EditCard { card, id: None }, false).unwrap();
        assert_eq!(saved["filled"], true);
        assert_eq!(saved["players"][0]["avatar"], "owl");
        assert_eq!(game.view(Role::Owner, false)["players"][0]["filled"], true);

        game.publish(&Pairs::new()).unwrap();
        let drawn = game.view(role, false);
        assert_eq!(drawn["draw_published"], true);
        assert!(drawn["recipient"].is_null());
        let (_, opened) = apply(&mut game, role, Action::Reveal, false).unwrap();
        assert_eq!(
            opened["recipient"],
            json!({
                "name": "Антон", "avatar": "fox", "wishes": "Книга", "address": "Личный адрес", "answers": [],
            })
        );

        let mut legacy = serde_json::to_value(&game).unwrap();
        for player in legacy["players"].as_object_mut().unwrap().values_mut() {
            player.as_object_mut().unwrap().remove("filled");
        }
        let legacy: Game = serde_json::from_value(legacy).unwrap();
        let roster = legacy.view(role, false);
        assert_eq!(roster["players"][0]["filled"], false);
        assert_eq!(roster["players"][1]["filled"], true);
    }
}
