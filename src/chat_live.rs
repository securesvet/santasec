// Streams carry only invalidations and transient typing indicators. The transcript
// is always loaded through the existing, authorized chat endpoint.
use crate::{ApiError, ApiResult, App, Game, Role, account, draw::Id};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
};
use futures_util::stream;
use serde_json::json;
use std::{
    collections::BTreeMap,
    convert::Infallible,
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast;
use uuid::Uuid;

#[derive(Clone)]
struct Update {
    dialog: String,
    kind: &'static str,
    sender: Arc<str>,
}

#[derive(Clone, Default)]
pub struct Hub(Arc<Mutex<BTreeMap<Uuid, broadcast::Sender<Update>>>>);

impl Hub {
    fn subscribe(&self, key: Uuid) -> broadcast::Receiver<Update> {
        let mut streams = self.0.lock().unwrap();
        streams.retain(|_, stream| stream.receiver_count() > 0);
        streams
            .entry(key)
            .or_insert_with(|| broadcast::channel(64).0)
            .subscribe()
    }

    pub fn publish(&self, game: &Game, channel: &str, email: &str, kind: &'static str) {
        let streams = self.0.lock().unwrap();
        if streams.is_empty() {
            return;
        }
        let sender: Arc<str> = email.into();
        let send = |key: Uuid, dialog: &str| {
            if let Some(stream) = streams.get(&key) {
                let _ = stream.send(Update {
                    dialog: dialog.into(),
                    kind,
                    sender: sender.clone(),
                });
            }
        };
        if channel == "group" {
            for (key, _) in game.members() {
                send(key, "group");
            }
            return;
        }
        let Some((prefix, raw)) = channel.split_once(':') else {
            return;
        };
        let Ok(id) = raw.parse::<Id>() else { return };
        let Some(player) = game.players.get(&id) else {
            return;
        };
        match prefix {
            "host" => {
                send(player.key, "host");
                send(game.owner, channel);
                for key in &game.cohosts {
                    send(*key, channel);
                }
            }
            "pair" => {
                if player.revealed {
                    send(player.key, "recipient");
                }
                if let Some(recipient) = game.pairs.get(&id).and_then(|id| game.players.get(id)) {
                    send(recipient.key, "santa");
                }
            }
            _ => {}
        }
    }
}

pub async fn events(
    State(app): State<App>,
    headers: HeaderMap,
    Path((slug, mode)): Path<(String, String)>,
) -> ApiResult<Response> {
    // EventSource authenticates with the session cookie. Never put access keys in URLs.
    let initial = headers.clone();
    let (key, role) = app
        .database(move |db| {
            let email = account::signed_in(db, &initial)?;
            let game = account::game_for_slug(db, &slug)?;
            let (key, role) = account::membership(db, &game, &email, Some(&mode))?
                .ok_or_else(ApiError::missing)?;
            if game.quick || !(role.manager() || matches!(role, Role::Player(_))) {
                return Err(ApiError::missing());
            }
            account::authorize(db, role, key, &email)?;
            Ok((key, role))
        })
        .await?;
    let rx = app.live.subscribe(key);
    let events = stream::unfold(
        (rx, app, headers),
        move |(mut rx, app, headers)| async move {
            loop {
                let update = match rx.recv().await {
                    Ok(update) => Some(update),
                    Err(broadcast::error::RecvError::Lagged(_)) => None,
                    Err(broadcast::error::RecvError::Closed) => return None,
                };
                let current = headers.clone();
                let email = app
                    .database(move |db| {
                        let email = account::signed_in(db, &current)?;
                        account::authorize(db, role, key, &email)?;
                        Ok(email)
                    })
                    .await
                    .ok()?;
                let payload = if let Some(update) = update {
                    let mine = update.sender.as_ref() == email;
                    if mine && update.kind == "typing" {
                        continue;
                    }
                    json!({"kind":update.kind, "dialog":update.dialog, "mine":mine})
                } else {
                    json!({"kind":"sync"})
                };
                let event = Event::default().data(payload.to_string());
                return Some((Ok::<_, Infallible>(event), (rx, app, headers)));
            }
        },
    );
    let mut response = Sse::new(events)
        .keep_alive(KeepAlive::default())
        .into_response();
    response
        .headers_mut()
        .insert("x-accel-buffering", "no".parse().unwrap());
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        draw::Pairs,
        model::{Card, Settings},
    };

    #[test]
    fn live_events_are_scoped_to_the_conversation_and_role() {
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
        };
        let (a, giver) = add("Аня");
        let (b, ward) = add("Борис");
        let (c, other) = add("Вера");
        game.publish(&Pairs::from([(a, b), (b, c), (c, a)]))
            .unwrap();
        let hub = Hub::default();
        let mut santa = hub.subscribe(giver);
        let mut recipient = hub.subscribe(ward);
        let observer = hub.subscribe(other);
        let mut owner = hub.subscribe(game.owner);
        let pair = format!("pair:{a}");
        hub.publish(&game, &pair, "ward@example.test", "typing");
        assert!(santa.is_empty()); // The letter is still sealed.
        assert_eq!(recipient.try_recv().unwrap().dialog, "santa");
        game.players.get_mut(&a).unwrap().revealed = true;
        hub.publish(&game, &pair, "giver@example.test", "message");
        assert_eq!(santa.try_recv().unwrap().dialog, "recipient");
        assert_eq!(recipient.try_recv().unwrap().dialog, "santa");
        assert!(owner.is_empty() && observer.is_empty());

        let host = format!("host:{b}");
        hub.publish(&game, &host, "ward@example.test", "typing");
        assert_eq!(owner.try_recv().unwrap().dialog, host);
        assert_eq!(recipient.try_recv().unwrap().dialog, "host");
        assert!(santa.is_empty() && observer.is_empty());

        hub.publish(&game, "group", "ward@example.test", "message");
        for mut member in [santa, recipient, observer, owner] {
            assert_eq!(member.try_recv().unwrap().dialog, "group");
        }
    }
}
