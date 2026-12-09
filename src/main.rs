mod draw;
mod model;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use draw::{Id, Pairs};
use model::{Card, Game, Role, Settings};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env, fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use uuid::Uuid;

type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug)]
struct ApiError(StatusCode, &'static str);

impl ApiError {
    fn bad(message: &'static str) -> Self {
        Self(StatusCode::BAD_REQUEST, message)
    }
    fn missing() -> Self {
        Self(
            StatusCode::NOT_FOUND,
            "Ссылка недействительна или карточка удалена.",
        )
    }
    fn internal(error: impl std::fmt::Display) -> Self {
        eprintln!("Internal error: {error}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Не удалось выполнить запрос. Попробуйте ещё раз.",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

#[derive(Clone)]
struct App {
    db: Arc<Mutex<Connection>>,
    public: PathBuf,
    mail: Option<Arc<Mail>>,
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

struct Mail {
    link: reqwest::Url,
    from: String,
    key: String,
    client: reqwest::Client,
}

impl Mail {
    fn from_env() -> Option<Self> {
        let link = reqwest::Url::parse(&env::var("PUBLIC_URL").ok()?).ok()?;
        if link.scheme() != "https"
            && !link
                .host_str()
                .is_some_and(|host| host == "localhost" || host == "127.0.0.1")
        {
            return None;
        }
        let from = env::var("MAIL_FROM").ok().filter(|v| !v.is_empty())?;
        let key = env::var("RESEND_API_KEY").ok().filter(|v| !v.is_empty())?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .ok()?;
        Some(Self {
            link,
            from,
            key,
            client,
        })
    }

    async fn send(&self, email: String, title: String, player: Uuid, drawn: bool) -> ApiResult<()> {
        let mut link = self.link.clone();
        link.set_fragment(Some(&format!("/play/{player}")));
        let action = if drawn {
            "Результат жеребьёвки"
        } else {
            "Приглашение в игру"
        };
        let response = self.client.post("https://api.resend.com/emails")
            .bearer_auth(&self.key)
            .json(&json!({
                "from": self.from, "to": [email], "subject": format!("{action} — {}", title.replace(['\n', '\r'], " ")),
                "text": format!("{action} «{title}».\n\n{link}\n\nСохраните эту ссылку для доступа к игре."),
            }))
            .send().await;
        if response.is_ok_and(|response| response.status().is_success()) {
            return Ok(());
        }
        Err(ApiError(
            StatusCode::BAD_GATEWAY,
            "Почтовый сервис не принял письмо. Можно скопировать личную ссылку.",
        ))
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
    transaction
        .execute("DELETE FROM links WHERE game_id=?1", [&id])
        .map_err(ApiError::internal)?;
    let mut statement = transaction
        .prepare_cached("INSERT INTO links (key,game_id) VALUES (?1,?2)")
        .map_err(ApiError::internal)?;
    for (key, _) in game.links() {
        statement
            .execute(params![key.to_string(), id])
            .map_err(ApiError::internal)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Create {
    settings: Settings,
    #[serde(default)]
    quick: bool,
    #[serde(default)]
    players: Vec<Card>,
    #[serde(default)]
    rules: Vec<(Id, Id)>,
}

async fn create(State(app): State<App>, Json(input): Json<Create>) -> ApiResult<impl IntoResponse> {
    let settings = input.settings.validate()?;
    let result = app
        .database(move |db| {
            let mut game = Game::new(settings, input.quick);
            for card in input.players {
                game.add(card, false)?;
            }
            if input.quick {
                game.set_rules(input.rules)?;
                game.publish(&Pairs::new())?;
            }
            let transaction = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(ApiError::internal)?;
            save(&transaction, &game)?;
            transaction.commit().map_err(ApiError::internal)?;
            Ok(json!({"token": game.owner, "title": game.settings.title }))
        })
        .await?;
    Ok((StatusCode::CREATED, Json(result)))
}

async fn view(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let key = auth(&headers)?;
    let mail = app.mail.is_some();
    app.database(move |db| {
        let (game, role) = game_from(db, key)?;
        Ok(Json(game.view(role, mail)))
    })
    .await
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
    Exclusions {
        rules: Vec<(Id, Id)>,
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
    SharedResult {
        id: Id,
    },
    Status {
        sent: bool,
        received: bool,
    },
    AddCoHost,
    RemoveCoHost {
        token: Uuid,
    },
    SetEmail {
        id: Id,
        email: String,
    },
    Chat {
        channel: String,
        target: Option<Id>,
        text: Option<String>,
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
        (role, Action::Add { card }) if role.manager() && !game.quick => {
            game.add(card, false)?;
            game.view(role, mail)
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
                r if r.manager() => id.ok_or_else(ApiError::missing)?,
                _ => return Err(ApiError::missing()),
            };
            let card = card.validate(&game.settings)?;
            let name = card.name.clone();
            game.players
                .get_mut(&id)
                .ok_or_else(ApiError::missing)?
                .card = card;
            game.event(format!("{name} — анкета обновлена"));
            game.view(role, mail)
        }
        (role, Action::Remove { id }) if !game.quick => {
            let id = match role {
                Role::Player(own) => own,
                r if r.manager() => id.ok_or_else(ApiError::missing)?,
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
            if !game.pairs.is_empty() && settings.circle != game.settings.circle {
                return Err(ApiError::bad(
                    "Чтобы изменить круговую жеребьёвку, сначала сбросьте результаты.",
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
        (role, Action::Exclusions { rules }) if role.manager() && !game.quick => {
            game.set_rules(rules)?;
            game.view(role, mail)
        }
        (role, Action::DrawPreview { pins }) if role.manager() && !game.quick => {
            changed = false;
            json!({"pairs": game.find_draw(&parse_pins(pins)?)?})
        }
        (role, Action::Draw { pins }) if role.manager() && !game.quick => {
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
        (role, Action::Pairs) if role.manager() => {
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
        (Role::Results, Action::SharedResult { id }) => {
            let recipient = game
                .pairs
                .get(&id)
                .and_then(|id| game.players.get(id))
                .ok_or_else(ApiError::missing)?;
            changed = false;
            json!({"name": recipient.card.name})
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
        (Role::Owner, Action::AddCoHost) if !game.quick => {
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
        (role, Action::SetEmail { id, email }) if role.manager() && game.quick => {
            let player = game.players.get_mut(&id).ok_or_else(ApiError::missing)?;
            let mut card = player.card.clone();
            card.email = email;
            player.card = card.validate(&game.settings)?;
            game.view(role, mail)
        }
        (
            role,
            Action::Chat {
                channel,
                target,
                text,
            },
        ) => {
            changed = text.is_some();
            game.chat(role, &channel, target, text.as_deref())?
        }
        _ => return Err(ApiError::missing()),
    };
    Ok((changed, result))
}

async fn action(
    State(app): State<App>,
    headers: HeaderMap,
    Json(action): Json<Action>,
) -> ApiResult<Json<Value>> {
    let key = auth(&headers)?;
    if let Action::Mail { id } = action {
        return send_mail(&app, key, id).await;
    }
    let mail = app.mail.is_some();
    app.database(move |db| {
        let transaction = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        let (mut game, role) = game_from(&transaction, key)?;
        let (changed, result) = apply(&mut game, role, action, mail)?;
        if changed {
            save(&transaction, &game)?;
        }
        transaction.commit().map_err(ApiError::internal)?;
        Ok(Json(result))
    })
    .await
}

async fn send_mail(app: &App, key: Uuid, id: Id) -> ApiResult<Json<Value>> {
    let config = app
        .mail
        .as_ref()
        .ok_or_else(|| ApiError::bad("Отправка писем ещё не настроена."))?;
    let (email, title, player, drawn) = app
        .database(move |db| {
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(ApiError::internal)?;
            let (game, role) = game_from(&tx, key)?;
            if !role.manager() {
                return Err(ApiError::missing());
            }
            let player = game.players.get(&id).ok_or_else(ApiError::missing)?;
            if player.card.email.is_empty() {
                return Err(ApiError::bad("Укажите почту участника."));
            }
            let now = model::now() as i64;
            tx.execute(
                "DELETE FROM mail_attempts WHERE at <= ?1",
                [now.saturating_sub(3600)],
            )
            .map_err(ApiError::internal)?;
            let recent: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM mail_attempts WHERE at > ?1",
                    [now.saturating_sub(60)],
                    |row| row.get(0),
                )
                .map_err(ApiError::internal)?;
            let same: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM mail_attempts WHERE email = ?1 COLLATE NOCASE",
                    [&player.card.email],
                    |row| row.get(0),
                )
                .map_err(ApiError::internal)?;
            if recent >= 30 || same >= 3 {
                return Err(ApiError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Слишком много писем. Повторите позже.",
                ));
            }
            tx.execute(
                "INSERT INTO mail_attempts (email,at) VALUES (?1,?2)",
                params![player.card.email, now],
            )
            .map_err(ApiError::internal)?;
            tx.commit().map_err(ApiError::internal)?;
            Ok((
                player.card.email.clone(),
                game.settings.title,
                player.key,
                game.pairs.contains_key(&id),
            ))
        })
        .await?;
    config.send(email, title, player, drawn).await?;
    Ok(Json(json!({"sent": true})))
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
    let content_type = match path.extension().and_then(|ext| ext.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("webp") => "image/webp",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let result = tokio::task::spawn_blocking(move || fs::read(app.public.join(path))).await;
    match result {
        Ok(Ok(bytes)) => ([(header::CONTENT_TYPE, content_type)], bytes).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn index(State(app): State<App>) -> Response {
    static_file(app, "index.html".into()).await
}

async fn file(State(app): State<App>, Path(file): Path<String>) -> Response {
    static_file(app, file).await
}

async fn response_headers(request: Request, next: Next) -> Response {
    let api = request.uri().path().starts_with("/api/");
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        (
            "x-robots-tag",
            if api {
                "noindex, nofollow"
            } else {
                "index, follow"
            },
        ),
        (
            "content-security-policy",
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; font-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if api {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let database =
        PathBuf::from(env::var("DATABASE_PATH").unwrap_or_else(|_| "data/santasec.sqlite3".into()));
    if let Some(parent) = database
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let db = Connection::open(database)?;
    db.busy_timeout(Duration::from_secs(4))?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA foreign_keys=ON;
         CREATE TABLE IF NOT EXISTS games (id TEXT PRIMARY KEY, data TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS links (key TEXT PRIMARY KEY, game_id TEXT NOT NULL REFERENCES games(id) ON DELETE CASCADE);
         CREATE INDEX IF NOT EXISTS links_game ON links(game_id);
         CREATE TABLE IF NOT EXISTS mail_attempts (email TEXT NOT NULL, at INTEGER NOT NULL);",
    )?;
    let app = App {
        db: Arc::new(Mutex::new(db)),
        mail: Mail::from_env().map(Arc::new),
        public: PathBuf::from(env::var("PUBLIC_DIR").unwrap_or_else(|_| "public".into())),
    };
    let address = env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let router = Router::new()
        .route("/", get(index))
        .route("/create", get(index))
        .route("/quick", get(index))
        .route("/games", get(index))
        .route("/privacy", get(index))
        .route("/api/games", post(create))
        .route("/api/game", get(view))
        .route("/api/action", post(action))
        .route("/{*file}", get(file))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn(response_headers))
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("Тайный Санта · http://{}", listener.local_addr()?);
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draw_endpoint_reads_numeric_ids_from_json_object_keys() {
        let json = r#"{"op":"draw_preview","pins":{"1":3,"2":1}}"#;
        let Action::DrawPreview { pins } = serde_json::from_str(json).unwrap() else {
            panic!("expected a draw preview action");
        };
        assert_eq!(parse_pins(pins).unwrap(), Pairs::from([(1, 3), (2, 1)]));
        assert!(parse_pins(BTreeMap::from([("01".into(), 2)])).is_err());
    }
}
