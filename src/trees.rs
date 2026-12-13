use crate::{
    ApiError, ApiResult, App, account, chat_mail, html::escape_html, index_html, mail::Notice,
    metrika, notifications, photo::prepare_photo, tree_image,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{Html, IntoResponse},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageEncoder, codecs::png::PngEncoder};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use uuid::Uuid;

pub const MAX_REVIEW_BODY: usize = 150_000;
const MASK_EDGE: u32 = 320;
const PAGE_SIZE: usize = 18;
const FOREGROUND_VERSION: i64 = 2;

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS tree_photos (
        id TEXT PRIMARY KEY, email TEXT NOT NULL, city TEXT NOT NULL, country TEXT NOT NULL,
        jpeg BLOB NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL,
        mask BLOB, focus REAL, status TEXT NOT NULL DEFAULT 'pending'
            CHECK(status IN ('pending', 'approved', 'rejected'))
    );
    CREATE INDEX IF NOT EXISTS tree_photos_status ON tree_photos(status);
    CREATE INDEX IF NOT EXISTS tree_photos_owner ON tree_photos(email);
    CREATE TABLE IF NOT EXISTS tree_likes (
        photo_id TEXT NOT NULL REFERENCES tree_photos(id) ON DELETE CASCADE,
        email TEXT NOT NULL,
        PRIMARY KEY (photo_id, email)
    );
    CREATE TABLE IF NOT EXISTS tree_home_choice (
        slot INTEGER PRIMARY KEY CHECK(slot = 1),
        photo_id TEXT NOT NULL REFERENCES tree_photos(id) ON DELETE CASCADE
    );
    CREATE TABLE IF NOT EXISTS tree_home_default (slot INTEGER PRIMARY KEY CHECK(slot = 1));
    CREATE TABLE IF NOT EXISTS tree_foregrounds (
        photo_id TEXT PRIMARY KEY REFERENCES tree_photos(id) ON DELETE CASCADE,
        webp BLOB NOT NULL,
        version INTEGER NOT NULL DEFAULT 1
    );
";

pub fn initialize(db: &mut Connection) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(SCHEMA)?;
    let versioned: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('tree_foregrounds') WHERE name = 'version')",
        [],
        |row| row.get(0),
    )?;
    if !versioned {
        tx.execute(
            "ALTER TABLE tree_foregrounds ADD COLUMN version INTEGER NOT NULL DEFAULT 1",
            [],
        )?;
    }
    tx.commit()
}

pub fn moderator(db: &Connection, headers: &HeaderMap) -> ApiResult<()> {
    let email = account::signed_in(db, headers)?;
    if crate::moderation::is_moderator(&email) {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Модерация доступна только модератору сайта.",
        ))
    }
}

fn missing() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "Фотография недоступна.")
}

#[derive(Deserialize)]
pub struct Upload {
    photo: String,
    city: String,
    country: String,
}

pub async fn upload(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Upload>,
) -> ApiResult<StatusCode> {
    let initial = headers.clone();
    app.database(move |db| account::signed_in(db, &initial))
        .await?;
    let city = input.city.trim().to_owned();
    if city.is_empty() || city.chars().count() > 80 || city.chars().any(char::is_control) {
        return Err(ApiError::bad("Укажите город."));
    }
    let country = input.country.to_ascii_uppercase();
    if country.len() != 2 || !country.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err(ApiError::bad("Укажите страну."));
    }
    let photo = prepare_photo(input.photo).await?;
    app.database(move |db| {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        let email = account::signed_in(&tx, &headers)?;
        let used = tx
            .query_row(
                "SELECT COUNT(*),COALESCE(SUM(length(jpeg)),0) FROM tree_photos WHERE email=?1",
                [&email],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(ApiError::internal)?;
        crate::photo::quota(used, photo.jpeg.len(), 30, 30)?;
        tx.execute(
            "INSERT INTO tree_photos(id, email, city, country, jpeg, width, height)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                Uuid::new_v4().to_string(),
                email,
                city,
                country,
                photo.jpeg,
                photo.width,
                photo.height
            ],
        )
        .map_err(ApiError::internal)?;
        tx.commit().map_err(ApiError::internal)?;
        Ok(StatusCode::CREATED)
    })
    .await
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum ReviewStatus {
    Pending,
    Approved,
    Rejected,
}

impl ReviewStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Deserialize)]
pub struct PageQuery {
    before: Option<i64>,
    status: Option<ReviewStatus>,
}

#[derive(Serialize)]
struct PhotoItem {
    id: String,
    city: String,
    country: String,
    width: u32,
    height: u32,
    status: String,
    featured: bool,
    pinned: bool,
    likes: i64,
    liked: bool,
}

#[derive(Serialize)]
pub struct PhotoPage {
    items: Vec<PhotoItem>,
    next: Option<i64>,
}

fn page(
    db: &Connection,
    viewer: Option<&str>,
    owner: Option<&str>,
    status: Option<ReviewStatus>,
    before: Option<i64>,
) -> ApiResult<Json<PhotoPage>> {
    let mut statement = db
        .prepare(
            "SELECT rowid, id, city, country, width, height, status, mask IS NOT NULL,
                (SELECT COUNT(*) FROM tree_likes WHERE photo_id = p.id),
                EXISTS(SELECT 1 FROM tree_likes WHERE photo_id = p.id AND email = ?1),
                EXISTS(SELECT 1 FROM tree_home_choice WHERE slot = 1 AND photo_id = p.id)
         FROM tree_photos p
         WHERE (?2 IS NULL OR email = ?2) AND (?3 IS NULL OR status = ?3)
           AND (?4 IS NULL OR rowid < ?4)
         ORDER BY rowid DESC LIMIT ?5",
        )
        .map_err(ApiError::internal)?;
    let mut rows = statement
        .query_map(
            params![
                viewer,
                owner,
                status.map(ReviewStatus::as_str),
                before,
                PAGE_SIZE as i64 + 1
            ],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    PhotoItem {
                        id: row.get(1)?,
                        city: row.get(2)?,
                        country: row.get(3)?,
                        width: row.get(4)?,
                        height: row.get(5)?,
                        status: row.get(6)?,
                        featured: row.get(7)?,
                        likes: row.get(8)?,
                        liked: row.get(9)?,
                        pinned: row.get(10)?,
                    },
                ))
            },
        )
        .map_err(ApiError::internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(ApiError::internal)?;
    let next = if rows.len() > PAGE_SIZE {
        rows.pop();
        rows.last().map(|(cursor, _)| *cursor)
    } else {
        None
    };
    Ok(Json(PhotoPage {
        items: rows.into_iter().map(|(_, photo)| photo).collect(),
        next,
    }))
}

pub async fn gallery(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> ApiResult<Json<PhotoPage>> {
    app.database(move |db| {
        let email = account::current(db, &headers)?;
        page(
            db,
            email.as_deref(),
            None,
            Some(ReviewStatus::Approved),
            query.before,
        )
    })
    .await
}

const GALLERY_HEAD: &str = r#"
  <title>Витрина новогодних ёлок · Тайный Санта</title>
  <meta name="description" content="Фотографии новогодних ёлок от участников Тайного Санты. Посмотрите, как украшают ёлки в разных городах, и добавьте свою фотографию.">
  <link rel="canonical" href="https://santasec.ru/trees">
  <meta property="og:type" content="website">
  <meta property="og:site_name" content="Тайный Санта">
  <meta property="og:locale" content="ru_RU">
  <meta property="og:url" content="https://santasec.ru/trees">
  <meta property="og:title" content="Витрина новогодних ёлок · Тайный Санта">
  <meta property="og:description" content="Фотографии новогодних ёлок от участников Тайного Санты.">
  <meta property="og:image" content="https://santasec.ru/assets/share.jpg">
  <meta property="og:image:alt" content="Новогодняя ёлка у Дома Севастьянова в Екатеринбурге">
  <meta name="twitter:card" content="summary_large_image">
"#;

pub async fn gallery_document(
    State(app): State<App>,
    headers: HeaderMap,
    uri: Uri,
) -> ApiResult<Html<String>> {
    let gallery = app
        .database(|db| page(db, None, None, Some(ReviewStatus::Approved), None))
        .await?;
    let template = index_html(&app).await?;
    let html = render_gallery(&template, &gallery.0)?;
    Ok(Html(metrika::install(&html, &headers, &uri)))
}

fn render_gallery(template: &str, page: &PhotoPage) -> ApiResult<String> {
    let (beginning, head) = template
        .split_once("<!-- page-seo -->")
        .ok_or_else(|| ApiError::internal("Missing page metadata marker"))?;
    let (_, body) = head
        .split_once("<!-- /page-seo -->")
        .ok_or_else(|| ApiError::internal("Missing closing page metadata marker"))?;
    let data = serde_json::to_string(page)
        .map_err(ApiError::internal)?
        .replace('<', "\\u003c");
    let mut gallery = String::from(
        r#"<main id="app" class="app wrap tree-gallery-page" tabindex="-1">
        <h1 class="visually-hidden">Витрина ёлок</h1>"#,
    );
    if page.items.is_empty() {
        gallery.push_str(r#"<p class="tree-empty">Фотографий пока нет.</p>"#);
    } else {
        gallery.push_str(r#"<div class="tree-masonry">"#);
        for item in &page.items {
            let city = escape_html(&item.city);
            let id = escape_html(&item.id);
            write!(gallery,
                r#"<a class="tree-photo-link" href="/api/trees/{id}/photo">
                       <img src="/api/trees/{id}/photo" alt="Новогодняя ёлка · {city}" width="{}" height="{}" loading="lazy" decoding="async">
                     </a>"#, item.width, item.height,
            ).map_err(ApiError::internal)?;
        }
        gallery.push_str("</div>");
    }
    write!(
        gallery,
        r#"<a class="tree-add" href="/trees/upload" title="Добавить свою ёлку" aria-label="Добавить свою ёлку"><span aria-hidden="true">+</span></a>
        <script type="application/json" id="tree-gallery-data">{data}</script></main>"#
    )
    .map_err(ApiError::internal)?;
    let (header, landing) = body
        .split_once("<main id=\"home\">")
        .ok_or_else(|| ApiError::internal("Missing landing page container"))?;
    let (_, after_landing) = landing
        .split_once("</main>")
        .ok_or_else(|| ApiError::internal("Missing end of landing page container"))?;
    let (between, footer) = after_landing
        .split_once(r#"<main id="app" class="app wrap ym-hide-content ym-disable-clickmap" hidden tabindex="-1"></main>"#)
        .ok_or_else(|| ApiError::internal("Missing application container"))?;
    let header = header.replacen("<body>", "<body class=\"in-app\">", 1);
    Ok(format!(
        r#"{beginning}{GALLERY_HEAD}{header}<main id="home" hidden></main>{between}{gallery}{footer}"#
    ))
}

pub async fn mine(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> ApiResult<Json<PhotoPage>> {
    app.database(move |db| {
        let email = account::signed_in(db, &headers)?;
        page(db, Some(&email), Some(&email), None, query.before)
    })
    .await
}

pub async fn moderation(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> ApiResult<Json<PhotoPage>> {
    app.database(move |db| {
        moderator(db, &headers)?;
        page(
            db,
            None,
            None,
            Some(query.status.unwrap_or(ReviewStatus::Pending)),
            query.before,
        )
    })
    .await
}

#[derive(Serialize)]
pub struct Featured {
    id: String,
    city: String,
    country: String,
    focus: Option<f32>,
    pinned: bool,
    width: u32,
    height: u32,
}

fn featured_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Featured> {
    Ok(Featured {
        id: row.get(0)?,
        city: row.get(1)?,
        country: row.get(2)?,
        focus: row.get(3)?,
        pinned: row.get(4)?,
        width: row.get(5)?,
        height: row.get(6)?,
    })
}

#[derive(Deserialize)]
pub struct FeatureQuery {
    previous: Option<Uuid>,
}

pub async fn featured(
    State(app): State<App>,
    Query(query): Query<FeatureQuery>,
) -> ApiResult<Json<Option<Featured>>> {
    app.database(move |db| {
        db.query_row(
            "SELECT p.id, p.city, p.country, p.focus, h.photo_id IS NOT NULL, p.width, p.height
             FROM tree_photos p LEFT JOIN tree_home_choice h ON h.slot = 1 AND h.photo_id = p.id
             WHERE p.status = 'approved' AND (h.photo_id IS NOT NULL OR (
                 p.mask IS NOT NULL AND NOT EXISTS(SELECT 1 FROM tree_home_default WHERE slot = 1)
             ))
             ORDER BY (h.photo_id IS NOT NULL) DESC, (p.id = ?1), RANDOM() LIMIT 1",
            [query.previous.map(|id| id.to_string())],
            featured_row,
        )
        .optional()
        .map(Json)
        .map_err(ApiError::internal)
    })
    .await
}

fn home_photo(db: &Connection, id: &str) -> ApiResult<Featured> {
    db.query_row(
        "SELECT id, city, country, focus,
                EXISTS(SELECT 1 FROM tree_home_choice WHERE slot = 1 AND photo_id = ?1), width, height
         FROM tree_photos WHERE id = ?1 AND status = 'approved'",
        [id],
        featured_row,
    )
    .optional()
    .map_err(ApiError::internal)?
    .ok_or_else(missing)
}

pub fn pinned_home_photo(db: &Connection) -> ApiResult<Option<Featured>> {
    db.query_row(
        "SELECT p.id, p.city, p.country, p.focus, 1, p.width, p.height
         FROM tree_home_choice h JOIN tree_photos p ON p.id = h.photo_id
         WHERE h.slot = 1 AND p.status = 'approved'",
        [],
        featured_row,
    )
    .optional()
    .map_err(ApiError::internal)
}

pub fn render_home_photo(template: &str, photo: &Featured) -> ApiResult<String> {
    let (beginning, rest) = template
        .split_once("<!-- hero-picture -->")
        .ok_or_else(|| ApiError::internal("Missing hero picture marker"))?;
    let (default, end) = rest
        .split_once("<!-- /hero-picture -->")
        .ok_or_else(|| ApiError::internal("Missing closing hero picture marker"))?;
    let id = escape_html(&photo.id);
    let city = escape_html(&photo.city);
    let country = escape_html(&photo.country);
    let focus = photo
        .focus
        .map(|value| format!(" data-focus=\"{value}\""))
        .unwrap_or_default();
    let beginning = beginning.replacen(
        r#"<section class="hero" "#,
        r#"<section class="hero" data-featured-tree "#,
        1,
    );
    let end = end.replacen(
        r#"data-hero-tree-credit href="/trees" hidden></a>"#,
        &format!(r#"data-hero-tree-credit href="/trees">{city}</a>"#),
        1,
    );
    Ok(format!(
        r#"{beginning}<picture class="hero-scene" data-visual data-home-photo="{id}" data-country="{country}"{focus}>
      <img src="/api/trees/{id}/photo" width="{}" height="{}" fetchpriority="high" alt="Новогодняя ёлка из витрины · {city}">
    </picture><template data-hero-fallback>{default}</template>{end}"#,
        photo.width, photo.height
    ))
}

pub async fn home(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Featured>> {
    app.database(move |db| {
        moderator(db, &headers)?;
        home_photo(db, &id.to_string()).map(Json)
    })
    .await
}

pub async fn photo(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let jpeg: Vec<u8> = app
        .database(move |db| {
            let email = account::current(db, &headers)?;
            db.query_row(
                "SELECT jpeg FROM tree_photos WHERE id = ?1
             AND (status = 'approved' OR email = ?2 OR ?3)",
                params![
                    id.to_string(),
                    email,
                    email
                        .as_deref()
                        .is_some_and(crate::moderation::is_moderator)
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(ApiError::internal)?
            .ok_or_else(missing)
        })
        .await?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], jpeg))
}

pub async fn mask(State(app): State<App>, Path(id): Path<Uuid>) -> ApiResult<impl IntoResponse> {
    let png: Vec<u8> = app.database(move |db| {
        db.query_row(
            "SELECT mask FROM tree_photos WHERE id = ?1 AND status = 'approved' AND mask IS NOT NULL",
            [id.to_string()],
            |row| row.get(0),
        ).optional().map_err(ApiError::internal)?.ok_or_else(missing)
    }).await?;
    Ok(([(header::CONTENT_TYPE, "image/png")], png))
}

enum Foreground {
    Cached(Vec<u8>),
    FromMask { jpeg: Vec<u8>, mask: Vec<u8> },
}

pub async fn foreground(
    State(app): State<App>,
    Path(id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let id = id.to_string();
    let key = id.clone();
    let source = app.database(move |db| {
        let cached = db.query_row(
            "SELECT f.webp FROM tree_foregrounds f JOIN tree_photos p ON p.id = f.photo_id
             WHERE p.id = ?1 AND p.status = 'approved' AND f.version = ?2",
            params![key, FOREGROUND_VERSION],
            |row| row.get(0),
        ).optional().map_err(ApiError::internal)?;
        if let Some(webp) = cached {
            return Ok(Foreground::Cached(webp));
        }
        db.query_row(
            "SELECT jpeg, mask FROM tree_photos WHERE id = ?1 AND status = 'approved' AND mask IS NOT NULL",
            [&key],
            |row| Ok(Foreground::FromMask { jpeg: row.get(0)?, mask: row.get(1)? }),
        ).optional().map_err(ApiError::internal)?.ok_or_else(missing)
    }).await?;
    let webp = match source {
        Foreground::Cached(webp) => webp,
        Foreground::FromMask { jpeg, mask } => {
            let (webp, mask) = tokio::task::spawn_blocking(move || {
                tree_image::from_stored_mask(&jpeg, &mask).map(|webp| (webp, mask))
            })
            .await
            .map_err(ApiError::internal)??;
            app.database(move |db| {
                let inserted = db.execute(
                    "INSERT INTO tree_foregrounds(photo_id, webp, version)
                     SELECT id, ?2, ?4 FROM tree_photos WHERE id = ?1 AND status = 'approved' AND mask = ?3
                     ON CONFLICT(photo_id) DO UPDATE SET webp = excluded.webp, version = excluded.version",
                    params![id, webp, mask, FOREGROUND_VERSION],
                ).map_err(ApiError::internal)?;
                if inserted == 0 { return Err(missing()); }
                Ok(webp)
            }).await?
        }
    };
    Ok(([(header::CONTENT_TYPE, "image/webp")], webp))
}

#[derive(Deserialize, Serialize)]
pub struct Like {
    liked: bool,
}

#[derive(Serialize)]
pub struct Likes {
    likes: i64,
    liked: bool,
}

pub async fn like(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<Like>,
) -> ApiResult<Json<Likes>> {
    app.database(move |db| {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        let email = account::signed_in(&tx, &headers)?;
        let id = id.to_string();
        let approved: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM tree_photos WHERE id = ?1 AND status = 'approved')",
                [&id],
                |row| row.get(0),
            )
            .map_err(ApiError::internal)?;
        if !approved {
            return Err(missing());
        }
        let sql = if input.liked {
            "INSERT INTO tree_likes(photo_id, email) VALUES (?1, ?2) ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM tree_likes WHERE photo_id = ?1 AND email = ?2"
        };
        tx.execute(sql, params![id, email])
            .map_err(ApiError::internal)?;
        let likes = tx
            .query_row(
                "SELECT COUNT(*) FROM tree_likes WHERE photo_id = ?1",
                [&id],
                |row| row.get(0),
            )
            .map_err(ApiError::internal)?;
        tx.commit().map_err(ApiError::internal)?;
        Ok(Json(Likes {
            likes,
            liked: input.liked,
        }))
    })
    .await
}

#[derive(Deserialize)]
pub struct Review {
    approved: bool,
    previous: ReviewStatus,
    mask: Option<String>,
}

fn prepare_mask(encoded: &str) -> ApiResult<(Vec<u8>, f32)> {
    let invalid = || ApiError::bad("Не удалось выделить ёлку. Можно опубликовать фото в витрине.");
    let pixels = STANDARD.decode(encoded).map_err(|_| invalid())?;
    if pixels.len() != (MASK_EDGE * MASK_EDGE) as usize {
        return Err(invalid());
    }
    let (mut count, mut x_sum) = (0, 0);
    for (index, &alpha) in pixels.iter().enumerate() {
        if alpha >= 128 {
            count += 1;
            x_sum += index % MASK_EDGE as usize;
        }
    }
    if count < pixels.len() / 100 || count > pixels.len() * 9 / 10 {
        return Err(invalid());
    }
    let mut png = Vec::new();
    let rgba: Vec<_> = pixels
        .into_iter()
        .flat_map(|alpha| [255, 255, 255, alpha])
        .collect();
    PngEncoder::new(&mut png)
        .write_image(&rgba, MASK_EDGE, MASK_EDGE, image::ExtendedColorType::Rgba8)
        .map_err(ApiError::internal)?;
    Ok((png, x_sum as f32 / count as f32 / MASK_EDGE as f32))
}

fn clear_foreground(db: &Connection, id: &str) -> ApiResult<()> {
    db.execute("DELETE FROM tree_foregrounds WHERE photo_id = ?1", [id])
        .map_err(ApiError::internal)?;
    Ok(())
}

async fn decode_mask(mask: Option<String>) -> ApiResult<Option<(Vec<u8>, f32)>> {
    match mask {
        Some(mask) => tokio::task::spawn_blocking(move || prepare_mask(&mask))
            .await
            .map_err(ApiError::internal)?
            .map(Some),
        None => Ok(None),
    }
}

#[derive(Deserialize)]
pub struct HomeChoice {
    pinned: bool,
    mask: Option<String>,
    #[serde(default)]
    use_default: bool,
}

pub async fn update_home(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<HomeChoice>,
) -> ApiResult<Json<Featured>> {
    let initial = headers.clone();
    app.database(move |db| moderator(db, &initial)).await?;
    if input.pinned && input.use_default {
        return Err(ApiError::bad("Выберите один фон для главной."));
    }
    let mask = decode_mask(input.mask.filter(|_| input.pinned)).await?;
    app.database(move |db| {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        moderator(&tx, &headers)?;
        let id = id.to_string();
        let mut photo = home_photo(&tx, &id)?;
        if input.pinned {
            if let Some((png, focus)) = mask {
                tx.execute(
                    "UPDATE tree_photos SET mask = ?2, focus = ?3 WHERE id = ?1",
                    params![id, png, focus],
                )
                .map_err(ApiError::internal)?;
                clear_foreground(&tx, &id)?;
                photo.focus = Some(focus);
            }
            tx.execute(
                "INSERT INTO tree_home_choice(slot, photo_id) VALUES (1, ?1)
                 ON CONFLICT(slot) DO UPDATE SET photo_id = excluded.photo_id",
                [&id],
            )
            .map_err(ApiError::internal)?;
            tx.execute("DELETE FROM tree_home_default WHERE slot = 1", [])
                .map_err(ApiError::internal)?;
        } else {
            let removed = tx
                .execute(
                    "DELETE FROM tree_home_choice WHERE slot = 1 AND photo_id = ?1",
                    [&id],
                )
                .map_err(ApiError::internal)?;
            if removed > 0 {
                let sql = if input.use_default {
                    "INSERT INTO tree_home_default(slot) VALUES (1) ON CONFLICT(slot) DO NOTHING"
                } else {
                    "DELETE FROM tree_home_default WHERE slot = 1"
                };
                tx.execute(sql, []).map_err(ApiError::internal)?;
            } else if input.use_default {
                let already_default: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM tree_home_default WHERE slot = 1)",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(ApiError::internal)?;
                if !already_default {
                    return Err(ApiError::new(
                        StatusCode::CONFLICT,
                        "Ёлка на главной уже изменилась. Обновите страницу.",
                    ));
                }
            }
        }
        photo.pinned = input.pinned;
        tx.commit().map_err(ApiError::internal)?;
        Ok(Json(photo))
    })
    .await
}

pub async fn review(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<Review>,
) -> ApiResult<StatusCode> {
    let initial = headers.clone();
    app.database(move |db| moderator(db, &initial)).await?;
    let approved = input.approved;
    let previous = input.previous.as_str();
    let featured = decode_mask(input.mask.filter(|_| approved)).await?;
    app.database(move |db| {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(ApiError::internal)?;
        moderator(&tx, &headers)?;
        let (mask, focus) = featured.unzip();
        let next = if approved { "approved" } else { "rejected" };
        let id = id.to_string();
        let email: String = tx
            .query_row(
                "UPDATE tree_photos SET status = ?2, mask = ?3, focus = ?4
             WHERE id = ?1 AND status = ?5 AND status <> ?2 RETURNING email",
                params![id, next, mask, focus, previous],
                |row| row.get(0),
            )
            .optional()
            .map_err(ApiError::internal)?
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::CONFLICT,
                    "Статус фотографии уже изменился. Обновите список.",
                )
            })?;
        clear_foreground(&tx, &id)?;
        if !approved {
            tx.execute(
                "DELETE FROM tree_home_choice WHERE slot = 1 AND photo_id = ?1",
                [&id],
            )
            .map_err(ApiError::internal)?;
        }
        if notifications::allowed(&tx, &email, notifications::Kind::TreeReview)? {
            let title = if approved {
                "Фото ёлки опубликовано"
            } else {
                "Фото ёлки отклонено"
            };
            let detail = if approved {
                "Ваше фото теперь видно в витрине ёлок."
            } else {
                "Ваше фото не показывается в витрине ёлок."
            };
            notifications::push(&tx, &email, title, detail, "/trees/mine")?;
            chat_mail::enqueue(&tx, &email, &Notice::TreeReview { approved })?;
        }
        tx.commit().map_err(ApiError::internal)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_home_photo_is_the_first_rendered_picture() {
        let photo = Featured {
            id: Uuid::nil().to_string(),
            city: "Город <район> & область".into(),
            country: "RU".into(),
            focus: Some(0.5),
            pinned: true,
            width: 640,
            height: 480,
        };
        let html = render_home_photo(include_str!("../public/index.html"), &photo).unwrap();
        let (rendered, rest) = html.split_once("<template data-hero-fallback>").unwrap();
        let (fallback, _) = rest.split_once("</template>").unwrap();
        assert!(rendered.contains("data-featured-tree"));
        assert!(rendered.contains(&format!("/api/trees/{}/photo", photo.id)));
        assert!(rendered.contains("Город &lt;район&gt; &amp; область"));
        assert!(!rendered.contains("/assets/yekaterinburg-new-year"));
        assert!(fallback.contains("/assets/yekaterinburg-new-year.webp"));
    }

    #[test]
    fn public_gallery_has_its_own_canonical_and_safe_photo_text() {
        let template = include_str!("../public/index.html");
        let page = PhotoPage {
            items: vec![PhotoItem {
                id: Uuid::nil().to_string(),
                city: "Город <район> & область".to_owned(),
                country: "RU".to_owned(),
                width: 640,
                height: 480,
                status: "approved".to_owned(),
                featured: false,
                pinned: false,
                likes: 0,
                liked: false,
            }],
            next: None,
        };
        let html = render_gallery(template, &page).unwrap();
        assert!(html.contains(r#"<link rel="canonical" href="https://santasec.ru/trees">"#));
        assert_eq!(html.matches("rel=\"canonical\"").count(), 1);
        assert!(html.contains("Город &lt;район&gt; &amp; область"));
        assert!(!html.contains("<район>"));
        assert!(html.contains("id=\"tree-gallery-data\""));
        assert!(html.contains(r#"<h1 class="visually-hidden">Витрина ёлок</h1>"#));
        assert_eq!(html.matches("href=\"/trees/upload\"").count(), 1);
        assert!(!html.contains("id=\"hero-title\""));
    }

    #[test]
    fn mask_keeps_photo_coordinates() {
        let mut pixels = vec![0; (MASK_EDGE * MASK_EDGE) as usize];
        for row in pixels.chunks_exact_mut(MASK_EDGE as usize) {
            row[160..240].fill(255);
        }
        let (png, focus) = prepare_mask(&STANDARD.encode(&pixels)).unwrap();
        assert!((focus - 0.624).abs() < 0.005);
        let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.get_pixel(159, 10).0[3], 0);
        assert_eq!(decoded.get_pixel(160, 10).0[3], 255);
        assert!(prepare_mask(&STANDARD.encode(vec![0; pixels.len()])).is_err());
    }
}
