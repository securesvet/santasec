use crate::{ApiError, ApiResult};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS game_slugs (
        slug TEXT PRIMARY KEY, game_id TEXT NOT NULL UNIQUE REFERENCES games(id) ON DELETE CASCADE
    );
";

fn transliterate(title: &str) -> String {
    let mut slug = String::new();
    let mut space = false;
    for ch in title.chars().flat_map(char::to_lowercase) {
        let letters = match ch {
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' => "g",
            'д' => "d",
            'е' => "e",
            'ё' => "yo",
            'ж' => "zh",
            'з' => "z",
            'и' => "i",
            'й' => "y",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' => "u",
            'ф' => "f",
            'х' => "kh",
            'ц' => "ts",
            'ч' => "ch",
            'ш' => "sh",
            'щ' => "shch",
            'ы' => "y",
            'э' => "e",
            'ю' => "yu",
            'я' => "ya",
            'ъ' | 'ь' => continue,
            'a'..='z' | '0'..='9' => {
                if space && !slug.is_empty() {
                    slug.push('-');
                }
                space = false;
                slug.push(ch);
                if slug.len() >= 64 {
                    break;
                }
                continue;
            }
            _ => {
                space = true;
                continue;
            }
        };
        if space && !slug.is_empty() {
            slug.push('-');
        }
        space = false;
        slug.push_str(letters);
        if slug.len() >= 64 {
            break;
        }
    }
    slug.truncate(64);
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "igra".into()
    } else {
        slug.into()
    }
}

pub fn slug_for(db: &Connection, game: Uuid) -> ApiResult<String> {
    db.query_row(
        "SELECT slug FROM game_slugs WHERE game_id = ?1",
        [game.to_string()],
        |row| row.get(0),
    )
    .optional()
    .map_err(ApiError::internal)?
    .ok_or_else(ApiError::missing)
}

pub fn reserve(db: &Connection, game: Uuid, title: &str) -> ApiResult<String> {
    let game_id = game.to_string();
    let existing: Option<String> = db
        .query_row(
            "SELECT slug FROM game_slugs WHERE game_id = ?1",
            [&game_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(ApiError::internal)?;
    if let Some(slug) = existing {
        return Ok(slug);
    }
    let base = transliterate(title);
    let mut slug = base.clone();
    loop {
        let inserted = db.execute(
            "INSERT INTO game_slugs (slug, game_id) VALUES (?1, ?2) ON CONFLICT(slug) DO NOTHING",
            params![slug, game_id],
        ).map_err(ApiError::internal)?;
        if inserted == 1 {
            return Ok(slug);
        }
        slug = format!("{base}-{}", &Uuid::new_v4().simple().to_string()[..8]);
    }
}

pub fn backfill(db: &mut Connection) -> ApiResult<()> {
    let tx = db.transaction().map_err(ApiError::internal)?;
    let records = {
        let mut query = tx
            .prepare(
                "SELECT id, json_extract(data, '$.settings.title') FROM games
             WHERE NOT EXISTS (SELECT 1 FROM game_slugs WHERE game_id = games.id)
             ORDER BY games.rowid",
            )
            .map_err(ApiError::internal)?;
        query
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .map_err(ApiError::internal)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(ApiError::internal)?
    };
    for (id, name) in records {
        reserve(
            &tx,
            Uuid::parse_str(&id).map_err(ApiError::internal)?,
            name.as_deref().unwrap_or_default(),
        )?;
    }
    tx.commit().map_err(ApiError::internal)
}
