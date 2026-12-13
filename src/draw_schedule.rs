use crate::{ApiError, ApiResult, App, Game, Pairs, model::now, notify_draw, save};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use std::{collections::BTreeSet, time::Duration};

pub const SCHEMA: &str = "
    CREATE INDEX IF NOT EXISTS games_draw_schedule ON games (json_extract(data, '$.draw_schedule.at'))
    WHERE json_extract(data, '$.draw_schedule.at') IS NOT NULL
      AND json_extract(data, '$.draw_schedule.error') IS NULL;
";

fn due_games(db: &Connection, cutoff: i64) -> ApiResult<Vec<String>> {
    let mut statement = db
        .prepare_cached(
            "SELECT id FROM games
         WHERE json_extract(data, '$.draw_schedule.at') <= ?1
           AND json_extract(data, '$.draw_schedule.error') IS NULL
         ORDER BY json_extract(data, '$.draw_schedule.at')",
        )
        .map_err(ApiError::internal)?;
    statement
        .query_map([cutoff], |row| row.get(0))
        .map_err(ApiError::internal)?
        .collect::<Result<_, _>>()
        .map_err(ApiError::internal)
}

fn publish_due(db: &mut Connection, id: &str, cutoff: i64) -> ApiResult<()> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(ApiError::internal)?;
    let data: Option<String> = tx
        .query_row("SELECT data FROM games WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .optional()
        .map_err(ApiError::internal)?;
    let Some(data) = data else { return Ok(()) };
    let mut game: Game = serde_json::from_str(&data).map_err(ApiError::internal)?;
    if game.quick
        || !game.pairs.is_empty()
        || !game
            .draw_schedule
            .as_ref()
            .is_some_and(|schedule| schedule.at <= cutoff && schedule.error.is_none())
    {
        return Ok(());
    }
    match game.publish(&Pairs::new()) {
        Ok(()) => {
            save(&tx, &game)?;
            notify_draw(&tx, &game, &BTreeSet::new())?;
        }
        Err(ApiError(_, message, _)) => {
            if let Some(schedule) = &mut game.draw_schedule {
                schedule.error = Some(message.into());
            }
            game.event(format!(
                "Автоматическая жеребьёвка не состоялась. {message}"
            ));
            save(&tx, &game)?;
        }
    }
    tx.commit().map_err(ApiError::internal)
}

pub async fn run(app: App) {
    let mut interval = tokio::time::interval(Duration::from_secs(5));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let cutoff = now() as i64;
        let Ok(ids) = app.database(move |db| due_games(db, cutoff)).await else {
            continue;
        };
        for id in ids {
            let _ = app.database(move |db| publish_due(db, &id, cutoff)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GAME_SCHEMA, account, chat_mail, game_from, game_links, model, notifications};

    fn setup() -> (Connection, Game) {
        let db = Connection::open_in_memory().unwrap();
        for schema in [
            GAME_SCHEMA,
            SCHEMA,
            game_links::SCHEMA,
            account::SCHEMA,
            notifications::SCHEMA,
            chat_mail::SCHEMA,
        ] {
            db.execute_batch(schema).unwrap();
        }
        let game = Game::new(
            model::Settings {
                title: "Праздничный обмен".into(),
                ..Default::default()
            },
            false,
        );
        (db, game)
    }

    fn add_player(game: &mut Game, name: &str) -> uuid::Uuid {
        game.add(
            model::Card {
                name: name.into(),
                ..Default::default()
            },
            true,
        )
        .unwrap()
        .1
    }

    #[test]
    fn pending_draw_publishes_once_and_queues_notifications() {
        let (mut db, mut game) = setup();
        let player = add_player(&mut game, "Первый");
        let opted_out = add_player(&mut game, "Второй");
        let at = now() as i64 + 600;
        game.schedule_draw(Some(at)).unwrap();
        let tx = db.transaction().unwrap();
        save(&tx, &game).unwrap();
        account::save_link(&tx, "first@example.test", player, false).unwrap();
        account::save_link(&tx, "second@example.test", opted_out, false).unwrap();
        tx.execute("INSERT INTO notification_preferences (email, enabled, messages, draws) VALUES ('second@example.test', 1, 1, 0)", []).unwrap();
        tx.commit().unwrap();

        let id = game.owner.to_string();
        assert!(due_games(&db, at - 1).unwrap().is_empty());
        assert_eq!(due_games(&db, at).unwrap(), std::slice::from_ref(&id));
        publish_due(&mut db, &id, at - 1).unwrap();
        assert!(game_from(&db, game.owner).unwrap().0.pairs.is_empty());

        publish_due(&mut db, &id, at).unwrap();
        publish_due(&mut db, &id, at + 5).unwrap();
        let (published, _) = game_from(&db, game.owner).unwrap();
        assert_eq!(published.pairs.len(), 2);
        assert!(published.draw_schedule.is_none());
        let counts: (u32, u32) = db
            .query_row(
                "SELECT (SELECT COUNT(*) FROM notifications), (SELECT COUNT(*) FROM chat_mail)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(counts, (1, 1));
    }

    #[test]
    fn a_failed_or_cancelled_draw_does_not_run_on_later_ticks() {
        let (mut db, mut game) = setup();
        add_player(&mut game, "Первый");
        let at = now() as i64 + 600;
        game.schedule_draw(Some(at)).unwrap();
        let tx = db.transaction().unwrap();
        save(&tx, &game).unwrap();
        tx.commit().unwrap();

        let id = game.owner.to_string();
        publish_due(&mut db, &id, at).unwrap();
        let (mut game, _) = game_from(&db, game.owner).unwrap();
        assert!(game.draw_schedule.as_ref().unwrap().error.is_some());
        assert!(due_games(&db, at).unwrap().is_empty());

        add_player(&mut game, "Второй");
        game.schedule_draw(Some(at)).unwrap();
        game.schedule_draw(None).unwrap();
        let tx = db.transaction().unwrap();
        save(&tx, &game).unwrap();
        tx.commit().unwrap();
        publish_due(&mut db, &id, at).unwrap();
        assert!(game_from(&db, game.owner).unwrap().0.pairs.is_empty());
    }
}
