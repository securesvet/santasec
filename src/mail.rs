use crate::{ApiError, ApiResult, html::escape_html, notifications::Kind};
use axum::http::StatusCode;
use lettre::{
    Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Attachment, Mailbox, MultiPart, SinglePart, header::ContentType},
    transport::smtp::authentication::{Credentials, Mechanism},
};
use rusqlite::{Connection, Transaction, params};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use std::{env, io};
use url::Url;
use uuid::Uuid;

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS mail_delivery_attempts (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        email TEXT NOT NULL COLLATE NOCASE,
        purpose TEXT NOT NULL,
        at INTEGER NOT NULL,
        failed INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS mail_delivery_at ON mail_delivery_attempts(at);
    CREATE INDEX IF NOT EXISTS mail_delivery_target ON mail_delivery_attempts(email, purpose);
";
pub const LOGIN_RETRY_SECONDS: i64 = 60;
const FAILED_RETRY_SECONDS: i64 = 10;

pub enum Purpose {
    Login,
    Invitation,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Notice {
    Chat {
        title: String,
        href: String,
        preview: Option<ChatPreview>,
    },
    Draw {
        title: String,
        href: String,
    },
    TreeReview {
        approved: bool,
    },
}

impl Notice {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Chat { .. } => Kind::Message,
            Self::Draw { .. } => Kind::Draw,
            Self::TreeReview { .. } => Kind::TreeReview,
        }
    }

    pub fn photo_id(&self) -> Option<Uuid> {
        match self {
            Self::Chat {
                preview: Some(preview),
                ..
            } => crate::avatar::stored_id(&preview.avatar),
            _ => None,
        }
    }
}

#[derive(Deserialize, Serialize)]
pub struct ChatPreview {
    pub sender: String,
    pub avatar: String,
    pub text: String,
}

struct RichBody {
    html: String,
    avatar: Option<Vec<u8>>,
}

const AVATAR_CID: &str = "sender-avatar@santasec.ru";
const SETTINGS_PROMPT: &str = "Хотите отключить уведомление?";

fn wrap_label(text: &str) -> String {
    let mut html = String::new();
    for word in text.split_inclusive(char::is_whitespace) {
        let mut start = 0;
        for (index, (offset, ch)) in word.char_indices().enumerate() {
            if index != 0 && index % 16 == 0 && !ch.is_whitespace() {
                html.push_str(&escape_html(&word[start..offset]));
                html.push_str("&#8203;");
                start = offset;
            }
        }
        html.push_str(&escape_html(&word[start..]));
    }
    html
}

fn avatar_text(avatar: &str, name: &str) -> String {
    match avatar {
        "fox" => "🦊",
        "bear" => "🐻",
        "deer" => "🦌",
        "owl" => "🦉",
        "rabbit" => "🐰",
        "penguin" => "🐧",
        "cat" => "🐱",
        "snowman" => "⛄",
        _ => return name.chars().next().unwrap_or('•').to_uppercase().collect(),
    }
    .into()
}

pub struct Mail {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
    base: Url,
    #[cfg(test)]
    outbox: Option<TestOutbox>,
}

#[cfg(test)]
type TestOutbox = std::sync::Arc<std::sync::Mutex<Vec<(String, String, String)>>>;

fn invalid_config(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

pub fn address(email: &str) -> Option<String> {
    let email = email.trim();
    if email.len() > 254 || !email.is_ascii() {
        return None;
    }
    let (local, domain) = email.rsplit_once('@')?;
    if !domain.contains('.') {
        return None;
    }
    Address::new(local, domain.to_ascii_lowercase())
        .ok()
        .map(|value| value.to_string())
}

impl Mail {
    pub fn from_env() -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let Ok(password) = env::var("SMTP_PASSWORD") else {
            return Ok(None);
        };
        if password.is_empty() {
            return Ok(None);
        }
        let host = env::var("SMTP_HOST").unwrap_or_else(|_| "mail.netangels.ru".into());
        let user = env::var("SMTP_USER").unwrap_or_else(|_| "noreply@santasec.ru".into());
        let from = address(&user)
            .ok_or_else(|| invalid_config("Некорректный SMTP_USER."))?
            .parse()?;
        let port = env::var("SMTP_PORT")
            .ok()
            .map(|value| value.parse::<u16>())
            .transpose()?;
        let default_tls = if host.eq_ignore_ascii_case("mail.netangels.ru")
            && !matches!(port, Some(465 | 2525))
        {
            "starttls"
        } else {
            "implicit"
        };
        let relay = match env::var("SMTP_TLS").as_deref().unwrap_or(default_tls) {
            "implicit" => AsyncSmtpTransport::<Tokio1Executor>::relay(&host)?,
            "starttls" => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&host)?,
            _ => return Err(invalid_config("SMTP_TLS должен быть implicit или starttls.").into()),
        };
        let relay = if let Some(port) = port {
            relay.port(port)
        } else {
            relay
        };
        let base = Url::parse(
            &env::var("PUBLIC_URL").unwrap_or_else(|_| "http://127.0.0.1:8080/".into()),
        )?;
        let local = matches!(base.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if !(base.scheme() == "https" || base.scheme() == "http" && local)
            || !base.username().is_empty()
            || base.password().is_some()
            || base.fragment().is_some()
            || base.query().is_some()
        {
            return Err(invalid_config(
                "PUBLIC_URL должен быть HTTPS-адресом сайта или HTTP-адресом localhost.",
            )
            .into());
        }
        Ok(Some(Self {
            base,
            from: Mailbox::new(Some("Тайный Санта".into()), from),
            transport: relay
                .credentials(Credentials::new(user, password))
                .authentication(vec![Mechanism::Plain])
                .timeout(Some(Duration::from_secs(10)))
                .build(),
            #[cfg(test)]
            outbox: None,
        }))
    }

    pub fn secure_cookie(&self) -> bool {
        self.base.scheme() == "https"
    }

    fn message(
        &self,
        email: &str,
        subject: &str,
        text: String,
        rich: Option<RichBody>,
    ) -> ApiResult<Message> {
        let recipient = email
            .parse::<Address>()
            .map_err(|_| ApiError::bad("Проверьте адрес электронной почты."))?;
        let builder = Message::builder()
            .from(self.from.clone())
            .to(Mailbox::new(None, recipient))
            .subject(subject);
        match rich {
            Some(RichBody {
                html,
                avatar: Some(avatar),
            }) => builder.multipart(
                MultiPart::alternative()
                    .singlepart(SinglePart::plain(text))
                    .multipart(
                        MultiPart::related()
                            .singlepart(SinglePart::html(html))
                            .singlepart(Attachment::new_inline(AVATAR_CID.into()).body(
                                avatar,
                                ContentType::parse("image/jpeg").expect("JPEG media type"),
                            )),
                    ),
            ),
            Some(RichBody { html, avatar: None }) => {
                builder.multipart(MultiPart::alternative_plain_html(text, html))
            }
            None => builder.header(ContentType::TEXT_PLAIN).body(text),
        }
        .map_err(ApiError::internal)
    }

    async fn send(
        &self,
        email: &str,
        subject: &str,
        text: String,
        rich: Option<RichBody>,
    ) -> ApiResult<()> {
        #[cfg(test)]
        if let Some(outbox) = &self.outbox {
            self.message(email, subject, text.clone(), rich)?;
            outbox
                .lock()
                .unwrap()
                .push((email.into(), subject.into(), text));
            return Ok(());
        }
        let message = self.message(email, subject, text, rich)?;

        // The overall deadline also bounds DNS resolution and the whole SMTP exchange.
        let delivery =
            tokio::time::timeout(Duration::from_secs(15), self.transport.send(message)).await;
        let message = match delivery {
            Ok(Ok(_)) => return Ok(()),
            Ok(Err(error)) => {
                let status = error.status().map(u16::from);
                let tls = error.is_tls();
                let timeout = error.is_timeout();
                eprintln!("SMTP delivery failed (status={status:?}, tls={tls}, timeout={timeout})");
                match status {
                    Some(534 | 535) => "Почтовый сервер отклонил авторизацию отправителя.",
                    _ if tls => "Не удалось установить защищённое соединение с почтовым сервером.",
                    _ if timeout => "Почтовый сервер не ответил вовремя.",
                    _ => "Почтовый сервер не принял письмо. Попробуйте позже.",
                }
            }
            Err(_) => {
                eprintln!("SMTP delivery timed out");
                "Почтовый сервер не ответил вовремя."
            }
        };
        Err(ApiError::new(StatusCode::BAD_GATEWAY, message))
    }

    pub async fn send_code(&self, email: &str, code: &str) -> ApiResult<()> {
        self.send(
            email,
            "Код входа в «Тайного Санту»",
            format!("Ваш код входа: {code}\n\nОн действует 10 минут. Если вы не запрашивали код, просто проигнорируйте письмо."),
            None,
        ).await
    }

    pub async fn send_game(
        &self,
        email: &str,
        title: &str,
        slug: &str,
        invitation: Option<Uuid>,
        drawn: bool,
    ) -> ApiResult<()> {
        let mut link = self.base.clone();
        link.set_path(&format!("/game/{slug}"));
        let hint = if let Some(player) = invitation {
            link.set_fragment(Some(&format!("/play/{player}")));
            "Примите приглашение с тем же email. Ссылка действует семь дней с момента создания."
        } else {
            link.set_path(&format!("/game/{slug}/play"));
            "Войдите с email участника, чтобы открыть игру."
        };
        let action = if drawn {
            "Результат жеребьёвки"
        } else {
            "Приглашение в игру"
        };
        let subject = format!("{action} — {}", title.replace(['\n', '\r'], " "));
        let settings = self.settings_url();
        let text =
            format!("{action} «{title}».\n\n{link}\n\n{hint}\n\n{SETTINGS_PROMPT} {settings}");
        self.send(email, &subject, text, None).await
    }

    fn settings_url(&self) -> Url {
        let mut link = self.base.clone();
        link.set_path("/settings");
        link
    }

    fn notice_content(
        &self,
        notice: Option<&Notice>,
        mut photo: Option<Vec<u8>>,
    ) -> ApiResult<(&'static str, String, RichBody)> {
        let (subject, title, href, cta, preview) = match notice {
            Some(Notice::Chat {
                title,
                href,
                preview,
            }) => (
                "Новое сообщение в «Тайном Санте»",
                title.as_str(),
                href.as_str(),
                "Перейти в диалог",
                preview.as_ref(),
            ),
            Some(Notice::Draw { title, href }) => (
                "Жеребьёвка проведена",
                title.as_str(),
                href.as_str(),
                "Открыть жеребьёвку",
                None,
            ),
            Some(Notice::TreeReview { approved }) => {
                let (subject, detail) = if *approved {
                    (
                        "Фото ёлки опубликовано",
                        "Ваше фото теперь видно в витрине ёлок.",
                    )
                } else {
                    (
                        "Фото ёлки отклонено",
                        "Ваше фото не показывается в витрине ёлок.",
                    )
                };
                (subject, detail, "/trees/mine", "Посмотреть мои фото", None)
            }
            None => (
                "Новое сообщение в «Тайном Санте»",
                "",
                "/games",
                "Открыть мои игры",
                None,
            ),
        };
        let link = self.base.join(href).map_err(ApiError::internal)?;
        if link.origin() != self.base.origin() {
            return Err(ApiError::internal(
                "Notification link has a different origin",
            ));
        }
        let settings = self.settings_url();
        let mut text = subject.to_owned();
        if !title.is_empty() {
            text.push_str(&format!("\n{title}"));
        }
        let card = if let Some(preview) = preview {
            text.push_str(&format!("\n\n{}\n{}", preview.sender, preview.text));
            if preview.avatar == "santa" {
                photo = Some(include_bytes!("santa-avatar-mail.jpg").to_vec());
            }
            let face = if photo.is_some() {
                format!(
                    r#"<img src="cid:{AVATAR_CID}" alt="" width="44" height="44" style="display:block;border-radius:22px">"#
                )
            } else {
                escape_html(&avatar_text(&preview.avatar, &preview.sender))
            };
            let sender = wrap_label(&preview.sender);
            let message = escape_html(&preview.text).replace('\n', "<br>");
            format!(
                r##"
                <table role="presentation" width="100%" cellpadding="0" cellspacing="0"
                       style="table-layout:fixed;background:#fff8eb;border:1px solid #e6d9c5;border-radius:8px">
                  <tr><td style="padding:16px">
                    <table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="table-layout:fixed"><tr>
                      <td align="center" bgcolor="#e6ecdf" width="44" height="44"
                          style="border-radius:22px;font-size:23px;font-weight:bold">{face}</td>
                      <td style="padding-left:12px;font-size:16px;font-weight:bold;overflow-wrap:anywhere;word-break:break-word">{sender}</td>
                    </tr></table>
                    <p style="margin:14px 0 0;overflow-wrap:anywhere;word-break:break-word">{message}</p>
                  </td></tr>
                </table>"##
            )
        } else {
            String::new()
        };
        text.push_str(&format!(
            "\n\n{cta}: {link}\n\n{SETTINGS_PROMPT} {settings}"
        ));
        let title = wrap_label(title);
        let link = escape_html(link.as_str());
        let settings = escape_html(settings.as_str());
        let subtitle = if title.is_empty() {
            String::new()
        } else {
            format!(
                r#"<p style="color:#526057;margin:0 0 18px;overflow-wrap:anywhere;word-break:break-word">{title}</p>"#
            )
        };
        let html = format!(
            r##"<!doctype html>
            <html lang="ru">
              <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width,initial-scale=1">
              </head>
              <body style="margin:0;padding:16px;background:#efece3;font-family:Arial,sans-serif;color:#21332a;font-size:16px;line-height:1.55">
                <table role="presentation" width="100%" cellpadding="0" cellspacing="0"><tr><td align="center">
                  <table role="presentation" width="100%" cellpadding="0" cellspacing="0"
                         style="table-layout:fixed;max-width:560px;background:#fffdf8;border:1px solid #e5dccc;border-radius:10px">
                    <tr><td style="padding:22px">
                      <h1 style="font-size:23px;line-height:1.25;color:#21332a;margin:0 0 8px">{subject}</h1>
                      {subtitle}{card}
                      <table role="presentation" cellpadding="0" cellspacing="0" style="margin:20px 0">
                        <tr><td bgcolor="#9c3036" style="border-radius:8px">
                          <a href="{link}" style="display:inline-block;padding:11px 16px;color:#ffffff;text-decoration:none;font-weight:bold">{cta}</a>
                        </td></tr>
                      </table>
                      <p style="margin:0;padding-top:16px;border-top:1px solid #e5dccc;color:#526057;font-size:14px">
                        {SETTINGS_PROMPT} <a href="{settings}" style="color:#86282e;text-decoration:underline">Открыть настройки</a>
                      </p>
                    </td></tr>
                  </table>
                </td></tr></table>
              </body>
            </html>"##
        );
        Ok((
            subject,
            text,
            RichBody {
                html,
                avatar: photo,
            },
        ))
    }

    pub async fn send_notice(
        &self,
        email: &str,
        notice: Option<&Notice>,
        avatar: Option<Vec<u8>>,
    ) -> ApiResult<()> {
        let (subject, text, rich) = self.notice_content(notice, avatar)?;
        self.send(email, subject, text, Some(rich)).await
    }

    #[cfg(test)]
    pub(crate) fn test(outbox: TestOutbox) -> Self {
        Self {
            base: "http://127.0.0.1:8080/".parse().unwrap(),
            from: "noreply@santasec.ru".parse().unwrap(),
            transport: AsyncSmtpTransport::<Tokio1Executor>::relay("localhost")
                .unwrap()
                .build(),
            outbox: Some(outbox),
        }
    }
}

// Only a directly connected, explicitly trusted proxy may supply a client IP.
pub async fn login_limit(
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> ApiResult<axum::response::Response> {
    use std::{
        collections::HashMap,
        net::IpAddr,
        sync::{LazyLock, Mutex},
    };
    static LIMITS: LazyLock<Mutex<HashMap<IpAddr, (u64, u32)>>> = LazyLock::new(Default::default);
    let proxy = env::var("TRUSTED_PROXY_IP")
        .ok()
        .and_then(|v| v.parse::<IpAddr>().ok());
    let client = if proxy == Some(peer.ip()) {
        request
            .headers()
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok())
            .unwrap_or(peer.ip())
    } else {
        peer.ip()
    };
    {
        let now = crate::model::now();
        let mut limits = LIMITS.lock().map_err(ApiError::internal)?;
        if limits.len() >= 4096 {
            limits.retain(|_, v| v.0 > now);
            if limits.len() >= 4096 && !limits.contains_key(&client) {
                return Err(ApiError::limited(60));
            }
        }
        let entry = limits.entry(client).or_default();
        if entry.0 <= now {
            *entry = (now + 60, 0);
        }
        if entry.1 >= 15 {
            eprintln!("login limit: source");
            return Err(ApiError::limited(entry.0 - now));
        }
        entry.1 += 1;
    }
    Ok(next.run(request).await)
}

pub fn reserve_send(
    tx: &Transaction<'_>,
    email: &str,
    now: i64,
    purpose: Purpose,
) -> ApiResult<i64> {
    let (purpose, limit, cooldown) = match purpose {
        Purpose::Login => ("login", 6, LOGIN_RETRY_SECONDS),
        Purpose::Invitation => ("invitation", 3, 0),
    };
    tx.execute(
        "DELETE FROM mail_delivery_attempts WHERE at <= ?1",
        [now - 3600],
    )
    .map_err(ApiError::internal)?;
    let global: Option<i64> = tx
        .query_row(
            "SELECT CASE WHEN COUNT(*) >= 30 THEN MIN(at) + 60 END
         FROM mail_delivery_attempts WHERE at > ?1 AND purpose = ?2",
            params![now - 60, purpose],
            |r| r.get(0),
        )
        .map_err(ApiError::internal)?;
    let (quota, next): (Option<i64>, Option<i64>) = tx
        .query_row(
            "SELECT CASE WHEN COUNT(*) FILTER (WHERE failed = 0) >= ?3
                     THEN MIN(at) FILTER (WHERE failed = 0) + 3600 END,
                    MAX(at + CASE WHEN failed = 1 THEN ?4 ELSE ?5 END)
             FROM mail_delivery_attempts WHERE email = ?1 AND purpose = ?2",
            params![email, purpose, limit, FAILED_RETRY_SECONDS, cooldown],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(ApiError::internal)?;
    if let Some(deadline) = global.into_iter().chain(quota).chain(next).max()
        && deadline > now
    {
        let reason = if global == Some(deadline) {
            "global"
        } else {
            "recipient"
        };
        eprintln!("mail limit: {purpose} {reason}");
        return Err(ApiError::limited((deadline - now) as u64));
    }
    tx.query_row(
        "INSERT INTO mail_delivery_attempts (email, purpose, at) VALUES (?1, ?2, ?3) RETURNING id",
        params![email, purpose, now],
        |r| r.get(0),
    )
    .map_err(ApiError::internal)
}

pub fn record_failure(connection: &Connection, attempt: i64) -> ApiResult<()> {
    connection
        .execute(
            "UPDATE mail_delivery_attempts SET failed = 1 WHERE id = ?1",
            [attempt],
        )
        .map_err(ApiError::internal)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{http::header, response::IntoResponse};

    #[test]
    fn chat_email_embeds_anonymous_avatar_and_escapes_preview() {
        let mail = Mail::test(Default::default());
        let notice = Notice::Chat {
            title: "Игрушки & подарки".into(),
            href: "/game/igra/play#chat/santa".into(),
            preview: Some(ChatPreview {
                sender: "Тайный Санта".into(),
                avatar: "santa".into(),
                text: "Привет!\n<img src=x>".into(),
            }),
        };
        let (subject, text, rich) = mail.notice_content(Some(&notice), None).unwrap();
        assert!(text.contains("Привет!\n<img src=x>"));
        assert!(rich.html.contains("Игрушки &amp; подарки"));
        assert!(rich.html.contains("Привет!<br>&lt;img src=x&gt;"));
        assert!(
            rich.html
                .contains("http://127.0.0.1:8080/game/igra/play#chat/santa")
        );
        assert!(rich.html.contains("http://127.0.0.1:8080/settings"));
        assert!(rich.html.contains(&format!("cid:{AVATAR_CID}")));
        assert!(rich.avatar.is_some());
        let mime = mail
            .message("player@example.test", subject, text, Some(rich))
            .unwrap()
            .formatted();
        let mime = String::from_utf8_lossy(&mime).to_ascii_lowercase();
        assert!(mime.contains("multipart/alternative"));
        assert!(mime.contains("text/plain"));
        assert!(mime.contains("multipart/related"));
        assert!(mime.contains("text/html"));
        assert!(mime.contains("image/jpeg"));
        assert!(mime.contains(&format!("content-id: <{AVATAR_CID}>")));
    }

    #[test]
    fn long_chat_labels_can_wrap_in_email_tables() {
        let mail = Mail::test(Default::default());
        let sender = format!("{}<3", "ДлинныйНик".repeat(6));
        let notice = Notice::Chat {
            title: "СнежныйОбмен".repeat(7),
            href: "/games".into(),
            preview: Some(ChatPreview {
                sender: sender.clone(),
                avatar: "fox".into(),
                text: "Фотография".into(),
            }),
        };
        let (_, text, rich) = mail.notice_content(Some(&notice), None).unwrap();
        assert!(text.contains(&sender));
        assert!(rich.html.contains("table-layout:fixed"));
        assert!(rich.html.contains(&wrap_label(&sender)));
        assert!(wrap_label(&sender).contains("&#8203;"));
        assert!(wrap_label(&sender).contains("&lt;3"));
    }

    #[test]
    fn failed_mail_keeps_a_short_delay_and_invitations_do_not_delay_login() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let tx = db.transaction().unwrap();
        let email = "katya@example.test";
        let start = 10_000;
        reserve_send(&tx, email, start, Purpose::Invitation).unwrap();
        for offset in (0..70).step_by(10) {
            let id = reserve_send(&tx, email, start + offset, Purpose::Login).unwrap();
            record_failure(&tx, id).unwrap();
            let throttled = reserve_send(&tx, email, start + offset + 1, Purpose::Login)
                .unwrap_err()
                .into_response();
            assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(throttled.headers()[header::RETRY_AFTER], "9");
        }
        reserve_send(&tx, email, start + 70, Purpose::Login).unwrap();
        let throttled = reserve_send(&tx, email, start + 71, Purpose::Login)
            .unwrap_err()
            .into_response();
        assert_eq!(throttled.headers()[header::RETRY_AFTER], "59");
    }

    #[test]
    fn failed_attempts_still_count_toward_the_global_limit() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let tx = db.transaction().unwrap();
        let start = 10_000;
        for index in 0..30 {
            let id = reserve_send(
                &tx,
                &format!("guest{index}@example.test"),
                start,
                Purpose::Login,
            )
            .unwrap();
            record_failure(&tx, id).unwrap();
        }
        reserve_send(&tx, "katya@example.test", start + 20, Purpose::Invitation).unwrap();
        let throttled = reserve_send(&tx, "katya@example.test", start + 20, Purpose::Login)
            .unwrap_err()
            .into_response();
        assert_eq!(throttled.headers()[header::RETRY_AFTER], "40");
    }
}
