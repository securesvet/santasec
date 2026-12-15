use crate::{
    ApiError,
    draw::{self, Id, Pairs},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub const MAX_PLAYERS: usize = 200;

pub fn token() -> Uuid {
    Uuid::new_v4()
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Owner,
    CoHost,
    Join,
    Player(Id),
    Results,
}

impl Role {
    pub fn manager(self) -> bool {
        matches!(self, Self::Owner | Self::CoHost)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub title: String,
    pub avatar: String,
    pub budget: String,
    pub date: String,
    pub rules: String,
    pub address: bool,
    pub circle: bool,
    pub reciprocal: bool,
    pub questions: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        let local =
            time::OffsetDateTime::now_utc().to_offset(time::UtcOffset::from_hms(5, 0, 0).unwrap());
        Self {
            title: String::new(),
            avatar: String::new(),
            budget: String::new(),
            date: format!("{}-01-01", local.year() + 1),
            rules: String::new(),
            address: false,
            circle: true,
            reciprocal: false,
            questions: Vec::new(),
        }
    }
}

pub fn clean(value: &str, max: usize) -> String {
    value.trim().chars().take(max).collect()
}

impl Settings {
    pub fn validate(mut self) -> Result<Self, ApiError> {
        self.title = clean(&self.title, 90);
        if self.title.is_empty() {
            return Err(ApiError::bad("Введите название игры."));
        }
        crate::avatar::validate(&self.avatar)?;
        self.budget = clean(&self.budget, 70);
        self.date = clean(&self.date, 10);
        if !self.date.is_empty()
            && (self.date.len() != 10
                || !self.date.bytes().enumerate().all(|(i, b)| {
                    if i == 4 || i == 7 {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                }))
        {
            return Err(ApiError::bad("Укажите дату в календаре."));
        }
        self.rules = clean(&self.rules, 2000);
        if self.reciprocal {
            self.circle = false;
        }
        self.questions = self
            .questions
            .iter()
            .map(|question| clean(question, 180))
            .filter(|question| !question.is_empty())
            .take(10)
            .collect();
        Ok(self)
    }

    fn participant_view(&self) -> Value {
        json!({
            "title": self.title, "avatar": self.avatar, "budget": self.budget, "date": self.date,
            "rules": self.rules, "address": self.address, "questions": self.questions,
        })
    }
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Card {
    pub name: String,
    pub wishes: String,
    pub address: String,
    pub answers: Vec<String>,
    pub email: String,
    pub avatar: String,
}

impl Card {
    pub fn same_contents(&self, other: &Self) -> bool {
        self.name == other.name
            && self.wishes == other.wishes
            && self.address == other.address
            && self.avatar == other.avatar
            && self
                .answers
                .iter()
                .rev()
                .skip_while(|answer| answer.is_empty())
                .eq(other
                    .answers
                    .iter()
                    .rev()
                    .skip_while(|answer| answer.is_empty()))
    }

    pub fn validate(mut self, settings: &Settings) -> Result<Self, ApiError> {
        self.name = clean(&self.name, 70);
        if self.name.is_empty() {
            return Err(ApiError::bad("Введите имя участника."));
        }
        self.wishes = clean(&self.wishes, 2000);
        self.address = if settings.address {
            clean(&self.address, 600)
        } else {
            String::new()
        };
        self.answers = self
            .answers
            .iter()
            .take(settings.questions.len())
            .map(|answer| clean(answer, 500))
            .collect();
        self.email = clean(&self.email, 254);
        if !self.email.is_empty() && !valid_email(&self.email) {
            return Err(ApiError::bad("Проверьте адрес электронной почты."));
        }
        crate::avatar::validate(&self.avatar)?;
        Ok(self)
    }
}

fn valid_email(email: &str) -> bool {
    email.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && domain
                .split_once('.')
                .is_some_and(|(name, zone)| !name.is_empty() && !zone.is_empty())
            && !domain.contains('@')
            && !email
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || "<>,;".contains(c))
    })
}

#[derive(Deserialize, Serialize)]
pub struct Player {
    pub id: Id,
    pub key: Uuid,
    pub card: Card,
    pub joined: bool,
    #[serde(default)]
    pub filled: Option<bool>,
    pub revealed: bool,
    pub sent: bool,
    pub received: bool,
}

impl Player {
    fn filled(&self) -> bool {
        self.filled.unwrap_or_else(|| {
            !self.card.wishes.is_empty()
                || !self.card.address.is_empty()
                || self.card.answers.iter().any(|answer| !answer.is_empty())
        })
    }

    fn roster_entry(&self) -> Value {
        json!({
            "id": self.id, "name": self.card.name, "avatar": self.card.avatar,
            "filled": self.filled(),
        })
    }

    fn safe_card(&self, address: bool) -> Value {
        let mut card = json!({
            "name": self.card.name,
            "wishes": self.card.wishes,
            "address": if address { &self.card.address } else { "" },
            "answers": self.card.answers,
        });
        if !self.card.avatar.is_empty() {
            card["avatar"] = json!(self.card.avatar);
        }
        card
    }

    fn manager_view(&self, address: bool, assigned: bool, owner: bool) -> Value {
        let mut view = json!({
            "id": self.id, "joined": self.joined, "revealed": self.revealed,
            "sent": self.sent, "received": self.received, "card": self.safe_card(address), "assigned": assigned,
            "filled": self.filled(),
        });
        if owner {
            view["email"] = json!(self.card.email);
            view["token"] = json!(self.key);
        }
        view
    }
}

#[derive(Deserialize, Serialize)]
struct Event {
    text: String,
    at: u64,
}

#[derive(Deserialize, Serialize)]
struct Message {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<Uuid>,
    channel: String,
    author: String,
    label: String,
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    image: Option<ChatImage>,
    at: u64,
    #[serde(default)]
    read: bool,
}

impl Message {
    fn group_sender<'a>(
        &'a self,
        players: &'a BTreeMap<Id, Player>,
        settings: &'a Settings,
    ) -> (&'a str, &'a str) {
        if let Ok(id) = self.author.parse::<Id>() {
            return match players.get(&id) {
                Some(player) => (&player.card.name, &player.card.avatar),
                None => (&self.label, ""),
            };
        }
        (&self.label, &settings.avatar)
    }
}

pub struct ChatOutcome {
    pub channel: String,
    pub messages: Value,
    pub notification: Option<ChatNotification>,
    pub changed: bool,
    pub discarded_image: Option<Uuid>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct ChatImage {
    pub id: Uuid,
    pub width: u32,
    pub height: u32,
}

pub struct ChatInput<'a> {
    pub name: &'a str,
    pub target: Option<Id>,
    pub text: Option<&'a str>,
    pub image: Option<ChatImage>,
    pub mark_read: bool,
}

pub struct ChatNotification {
    pub audience: ChatAudience,
    pub message: Uuid,
}

pub enum ChatAudience {
    Group(Uuid),
    Player(Id),
    Organizers(Id),
}

#[derive(Deserialize, Serialize)]
pub struct DrawSchedule {
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Game {
    pub owner: Uuid,
    #[serde(default)]
    pub owner_participant_initialized: bool,
    pub lobby: Uuid,
    pub results: Uuid,
    pub cohosts: Vec<Uuid>,
    pub quick: bool,
    pub settings: Settings,
    pub players: BTreeMap<Id, Player>,
    pub next_player: Id,
    pub pairs: Pairs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draw_schedule: Option<DrawSchedule>,
    pub rules: Vec<(Id, Id)>,
    events: Vec<Event>,
    messages: Vec<Message>,
}

impl Game {
    pub fn new(settings: Settings, quick: bool) -> Self {
        let mut game = Self {
            owner: token(),
            owner_participant_initialized: false,
            lobby: token(),
            results: token(),
            cohosts: Vec::new(),
            quick,
            settings,
            players: BTreeMap::new(),
            next_player: 1,
            pairs: Pairs::new(),
            draw_schedule: None,
            rules: Vec::new(),
            events: Vec::new(),
            messages: Vec::new(),
        };
        game.event("Игра создана");
        game
    }

    pub fn event(&mut self, text: impl Into<String>) {
        if self.events.len() >= 600 {
            self.events.remove(0);
        }
        self.events.push(Event {
            text: text.into(),
            at: now(),
        });
    }

    pub fn add(&mut self, card: Card, joined: bool) -> Result<(Id, Uuid), ApiError> {
        if self.players.len() >= MAX_PLAYERS {
            return Err(ApiError::bad("В игре может быть до 200 участников."));
        }
        let card = card.validate(&self.settings)?;
        let key = token();
        let id = self.next_player;
        self.next_player += 1;
        self.event(format!(
            "{} — {}",
            card.name,
            if joined {
                "присоединился к игре"
            } else {
                "добавлен в игру"
            }
        ));
        self.players.insert(
            id,
            Player {
                id,
                key,
                card,
                joined,
                filled: Some(joined || self.quick),
                revealed: false,
                sent: false,
                received: false,
            },
        );
        Ok((id, key))
    }

    pub fn links(&self) -> impl Iterator<Item = (Uuid, Role)> + '_ {
        let public = if self.quick {
            (self.results, Role::Results)
        } else {
            (self.lobby, Role::Join)
        };
        [(self.owner, Role::Owner), public]
            .into_iter()
            .chain(self.cohosts.iter().map(|&key| (key, Role::CoHost)))
            .chain(
                self.players
                    .values()
                    .map(|player| (player.key, Role::Player(player.id))),
            )
    }

    pub fn role(&self, key: Uuid) -> Option<Role> {
        self.links()
            .find_map(|(id, role)| (id == key).then_some(role))
    }

    pub fn find_draw(&self, pins: &Pairs) -> Result<Pairs, ApiError> {
        let ids = self.players.keys().copied().collect::<Vec<_>>();
        if ids.len() < 2 {
            return Err(ApiError::bad("Добавьте хотя бы двух участников."));
        }
        if self.settings.reciprocal {
            return self.find_mutual_pairs(&ids, pins);
        }
        draw::distribute(&ids, &self.rules, self.settings.circle, pins).ok_or_else(|| {
            ApiError::bad("Не удалось распределить участников. Проверьте ручные назначения и настройку круга.")
        })
    }

    fn find_mutual_pairs(&self, ids: &[Id], pins: &Pairs) -> Result<Pairs, ApiError> {
        if !ids.len().is_multiple_of(2) {
            return Err(ApiError::bad(
                "Для взаимных пар нужно чётное число участников.",
            ));
        }
        draw::mutual_pairs(ids, &self.rules, pins).ok_or_else(|| {
            ApiError::bad("Не удалось составить взаимные пары. Проверьте ручные назначения и ограничения игры.")
        })
    }

    pub fn schedule_draw(&mut self, at: Option<i64>) -> Result<(), ApiError> {
        if !self.pairs.is_empty() {
            return Err(ApiError::bad("Жеребьёвка уже проведена."));
        }
        if let Some(at) = at {
            if at <= now() as i64 || time::OffsetDateTime::from_unix_timestamp(at).is_err() {
                return Err(ApiError::bad("Укажите дату и время жеребьёвки в будущем."));
            }
            self.draw_schedule = Some(DrawSchedule { at, error: None });
            self.event("Автоматическая жеребьёвка запланирована");
        } else if self.draw_schedule.take().is_some() {
            self.event("Расписание жеребьёвки отменено");
        }
        Ok(())
    }

    pub fn publish(&mut self, pins: &Pairs) -> Result<(), ApiError> {
        let assignments = self.find_draw(pins)?;
        let changed = self
            .pairs
            .iter()
            .any(|(id, recipient)| assignments.get(id) != Some(recipient));
        if changed {
            self.clear_pair_messages();
            self.clear_progress();
        }
        self.pairs = assignments;
        self.draw_schedule = None;
        self.event("Жеребьёвка опубликована");
        Ok(())
    }

    pub fn add_late(&mut self) -> Result<(), ApiError> {
        let pending: Vec<_> = self
            .players
            .keys()
            .copied()
            .filter(|id| !self.pairs.contains_key(id))
            .collect();
        if self.pairs.is_empty() || pending.is_empty() {
            return Err(ApiError::bad("Нет новых участников для распределения."));
        }
        if self.settings.reciprocal {
            let matches = self.find_mutual_pairs(&pending, &Pairs::new())?;
            self.pairs.extend(matches);
            self.event("Новые участники разыграны между собой");
            return Ok(());
        }
        if pending.len() > 1
            && !self.settings.circle
            && let Some(matches) = draw::distribute(&pending, &self.rules, false, &Pairs::new())
        {
            self.pairs.extend(matches);
            self.event("Новые участники разыграны между собой");
            return Ok(());
        }
        let mut next = self.pairs.clone();
        let mut adjusted = Vec::new();
        for player in pending {
            let option = next
                .iter()
                .find(|&(&a, &b)| {
                    let fresh = !self.players[&a].revealed
                        && !self.players[&a].sent
                        && !self.players[&b].received;
                    fresh
                        && draw::allowed(&self.rules, a, player)
                        && draw::allowed(&self.rules, player, b)
                })
                .map(|(&a, &b)| (a, b));
            let (giver, recipient) = option.ok_or_else(|| ApiError::bad(
                "Не удалось добавить участников без изменения открытых пар. Проверьте исключения или проведите жеребьёвку заново.",
            ))?;
            next.insert(giver, player);
            next.insert(player, recipient);
            adjusted.push(giver);
        }
        for giver in adjusted {
            let channel = format!("pair:{giver}");
            self.messages.retain(|message| message.channel != channel);
        }
        self.pairs = next;
        self.event("Новые участники добавлены в жеребьёвку");
        Ok(())
    }

    pub fn reset(&mut self) {
        self.pairs.clear();
        self.clear_pair_messages();
        self.clear_progress();
        self.event("Жеребьёвка сброшена");
    }

    fn clear_pair_messages(&mut self) {
        self.messages
            .retain(|message| !message.channel.starts_with("pair:"));
    }

    fn clear_progress(&mut self) {
        for player in self.players.values_mut() {
            player.revealed = false;
            player.sent = false;
            player.received = false;
        }
    }

    pub fn remove(&mut self, id: Id) -> Result<(), ApiError> {
        if !self.players.contains_key(&id) {
            return Err(ApiError::missing());
        }
        if let Some(&partner) = self.pairs.get(&id).filter(|_| self.settings.reciprocal) {
            self.pairs.remove(&id);
            self.pairs.remove(&partner);
            self.messages
                .retain(|message| message.channel != format!("pair:{partner}"));
            let player = self.players.get_mut(&partner).unwrap();
            player.revealed = false;
            player.sent = false;
            player.received = false;
        } else if let Some(&next) = self.pairs.get(&id) {
            let previous = self
                .pairs
                .iter()
                .find_map(|(&a, &b)| (b == id).then_some(a));
            let previous = previous.ok_or_else(|| ApiError::bad("Сначала сбросьте жеребьёвку."))?;
            if !draw::allowed(&self.rules, previous, next) {
                return Err(ApiError::bad(
                    "Сначала попросите организатора сбросить жеребьёвку. После удаления нарушится распределение.",
                ));
            }
            self.pairs.remove(&id);
            self.pairs.insert(previous, next);
            self.messages
                .retain(|m| m.channel != format!("pair:{previous}"));
            let giver = self.players.get_mut(&previous).unwrap();
            giver.revealed = false;
            giver.sent = false;
            self.players.get_mut(&next).unwrap().received = false;
        }
        let player = self.players.remove(&id).unwrap();
        self.rules.retain(|&(a, b)| a != id && b != id);
        self.messages
            .retain(|m| m.channel != format!("host:{id}") && m.channel != format!("pair:{id}"));
        self.event(format!("{} — карточка удалена", player.card.name));
        Ok(())
    }

    pub fn members(&self) -> impl Iterator<Item = (Uuid, Role)> + '_ {
        self.links()
            .filter(|(_, role)| role.manager() || matches!(role, Role::Player(_)))
    }

    pub fn chat_route(
        &self,
        key: Uuid,
        name: &str,
        target: Option<Id>,
    ) -> Result<(String, String, &str, ChatAudience), ApiError> {
        let role = self.role(key).ok_or_else(ApiError::missing)?;
        if self.quick || (name != "host" && target.is_some()) {
            return Err(ApiError::missing());
        }
        Ok(match (role, name) {
            (Role::Player(id), "group") => (
                "group".into(),
                id.to_string(),
                self.players[&id].card.name.as_str(),
                ChatAudience::Group(key),
            ),
            (role, "group") if role.manager() => {
                // Distinguish cohosts without persisting an access token in the message.
                let digest = ring::digest::digest(&ring::digest::SHA256, key.as_bytes());
                let author =
                    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, digest);
                let label = if role == Role::Owner {
                    "Организатор"
                } else {
                    "Соорганизатор"
                };
                (
                    "group".into(),
                    format!("host:{author}"),
                    label,
                    ChatAudience::Group(key),
                )
            }
            (Role::Player(id), "recipient") => {
                let recipient = self
                    .pairs
                    .get(&id)
                    .filter(|_| self.players[&id].revealed)
                    .ok_or_else(ApiError::missing)?;
                (
                    format!("pair:{id}"),
                    id.to_string(),
                    "Тайный Санта",
                    ChatAudience::Player(*recipient),
                )
            }
            (Role::Player(id), "santa") => {
                let giver = self
                    .pairs
                    .iter()
                    .find_map(|(&from, &to)| (to == id).then_some(from))
                    .ok_or_else(ApiError::missing)?;
                (
                    format!("pair:{giver}"),
                    id.to_string(),
                    "Подопечный",
                    ChatAudience::Player(giver),
                )
            }
            (Role::Player(id), "host") if target.is_none() => (
                format!("host:{id}"),
                id.to_string(),
                "Участник",
                ChatAudience::Organizers(id),
            ),
            (role, "host") if role.manager() => {
                let id = target
                    .filter(|id| self.players.contains_key(id))
                    .ok_or_else(ApiError::missing)?;
                (
                    format!("host:{id}"),
                    "host".into(),
                    "Организаторы игры",
                    ChatAudience::Player(id),
                )
            }
            _ => return Err(ApiError::missing()),
        })
    }

    pub fn chat(&mut self, key: Uuid, input: ChatInput<'_>) -> Result<ChatOutcome, ApiError> {
        let ChatInput {
            name,
            target,
            text,
            image,
            mark_read,
        } = input;
        let (channel, author, label, destination) = self.chat_route(key, name, target)?;
        let label = label.to_owned();
        let mut notification = None;
        let mut changed = false;
        let mut discarded_image = None;
        if text.is_some() || image.is_some() {
            let text = clean(text.unwrap_or_default(), 3000);
            if text.is_empty() && image.is_none() {
                return Err(ApiError::bad("Введите сообщение."));
            }
            if self.messages.len() >= 3000 {
                discarded_image = self.messages.remove(0).image.map(|image| image.id);
            }
            let id = token();
            notification = Some(ChatNotification {
                audience: destination,
                message: id,
            });
            self.messages.push(Message {
                id: Some(id),
                channel: channel.clone(),
                author: author.clone(),
                label,
                text,
                image,
                at: now(),
                read: false,
            });
            changed = true;
        }
        // Walk newest first. Even legacy read flags must not expose when Santa
        // opened a message. Only a later reply in this exact thread counts.
        let mut santa_replied = false;
        let messages: Vec<_> = self.messages.iter_mut().rev()
            .filter(|message| message.channel == channel).take(100)
            .map(|message| {
                let mine = message.author == author;
                if name == "santa" && !mine {
                    santa_replied = true;
                }
                if mark_read && name != "recipient" && !mine && !message.read {
                    message.read = true;
                    changed = true;
                }
                let read = mine && if name == "santa" { santa_replied } else { message.read };
                let mut row = json!({"mine": mine, "label": message.label, "text": message.text, "image": message.image, "at": message.at, "read": read});
                if channel == "group" {
                    let (name, avatar) = message.group_sender(&self.players, &self.settings);
                    row["label"] = json!(name);
                    row["avatar"] = json!(avatar);
                }
                row
            })
            .collect();
        Ok(ChatOutcome {
            channel,
            messages: json!(messages.into_iter().rev().collect::<Vec<_>>()),
            notification,
            changed,
            discarded_image,
        })
    }

    pub fn message_preview(
        &self,
        id: Uuid,
        recipient: Role,
    ) -> Option<(String, crate::mail::ChatPreview)> {
        let m = self.messages.iter().find(|m| m.id == Some(id))?;
        let (path, sender, avatar) = if m.channel == "group" {
            let path = match recipient {
                Role::Player(id) if self.players.contains_key(&id) => "play/chat/group",
                role if role.manager() => "manage/chat/group",
                _ => return None,
            };
            let (name, avatar) = m.group_sender(&self.players, &self.settings);
            (path.to_owned(), name.to_owned(), avatar.to_owned())
        } else {
            let (kind, raw) = m.channel.split_once(':')?;
            let source = raw.parse::<Id>().ok()?;
            match (recipient, kind) {
                (role, "host") if role.manager() && m.author == raw => {
                    let card = &self.players.get(&source)?.card;
                    (
                        format!("manage/chat/{source}"),
                        card.name.clone(),
                        card.avatar.clone(),
                    )
                }
                (Role::Player(recipient), "host") if source == recipient && m.author == "host" => (
                    "play/chat/host".into(),
                    "Организаторы игры".to_owned(),
                    String::new(),
                ),
                (Role::Player(recipient), "pair")
                    if self.pairs.get(&source) == Some(&recipient) && m.author == raw =>
                {
                    (
                        "play/chat/santa".into(),
                        "Тайный Санта".to_owned(),
                        "santa".to_owned(),
                    )
                }
                (Role::Player(recipient), "pair")
                    if source == recipient && self.pairs.get(&source)?.to_string() == m.author =>
                {
                    let card = &self.players.get(self.pairs.get(&source)?)?.card;
                    if self.players.get(&source)?.revealed {
                        (
                            "play/chat/recipient".into(),
                            card.name.clone(),
                            card.avatar.clone(),
                        )
                    } else {
                        (
                            "play/chat/recipient".into(),
                            "Подопечный".to_owned(),
                            String::new(),
                        )
                    }
                }
                _ => return None,
            }
        };
        let text = match (m.image, m.text.is_empty()) {
            (Some(_), true) => "Фотография".into(),
            (Some(_), false) => format!("Фотография\n{}", m.text),
            (None, _) => m.text.clone(),
        };
        Some((
            path,
            crate::mail::ChatPreview {
                sender,
                avatar,
                text,
            },
        ))
    }

    pub fn chat_image_ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.messages
            .iter()
            .filter_map(|message| message.image.map(|image| image.id))
    }

    pub fn chat_image_viewers(&self, image: Uuid) -> Option<Vec<Uuid>> {
        if self.quick {
            return None;
        }
        let message = self
            .messages
            .iter()
            .find(|message| message.image.is_some_and(|photo| photo.id == image))?;
        if message.channel == "group" {
            return Some(self.members().map(|(key, _)| key).collect());
        }
        let (kind, id) = message.channel.split_once(':')?;
        let id = id.parse::<Id>().ok()?;
        let player = self.players.get(&id)?;
        match kind {
            "pair" => {
                let recipient = self.players.get(self.pairs.get(&id)?)?;
                let mut viewers = vec![recipient.key];
                if player.revealed {
                    viewers.push(player.key);
                }
                Some(viewers)
            }
            "host" => Some(
                std::iter::once(player.key)
                    .chain(std::iter::once(self.owner))
                    .chain(self.cohosts.iter().copied())
                    .collect(),
            ),
            _ => None,
        }
    }

    pub fn view(&self, role: Role, mail: bool) -> Value {
        let drawn = !self.pairs.is_empty();
        let draw_at = self.draw_at();
        let pending = self.players.len().saturating_sub(self.pairs.len());
        let manager = |owner: bool| {
            json!({
                "owner": owner, "settings": self.settings, "quick": self.quick, "drawn": drawn, "pending": pending,
                "draw_schedule": self.draw_schedule,
                "lobby": (!drawn && !self.quick).then_some(self.lobby), "mail": mail && owner,
                "cohosts": if owner { &self.cohosts[..] } else { &[] },
                "players": self.players.values().map(|player| player.manager_view(self.settings.address && owner, self.pairs.contains_key(&player.id), owner)).collect::<Vec<_>>(),
                "events": owner.then(|| self.events.iter().rev().take(100).collect::<Vec<_>>()),
            })
        };
        match role {
            Role::Owner => manager(true),
            Role::CoHost => manager(false),
            Role::Join => {
                json!({"settings": self.settings.participant_view(), "count": self.players.len(), "drawn": drawn, "draw_at": draw_at})
            }
            Role::Results => json!({"title": self.settings.title}),
            Role::Player(id) => {
                let p = &self.players[&id];
                let recipient = self
                    .pairs
                    .get(&id)
                    .filter(|_| p.revealed)
                    .and_then(|id| self.players.get(id));
                let roster = if self.quick {
                    Vec::new()
                } else {
                    self.players.values().map(Player::roster_entry).collect()
                };
                json!({
                    "settings": self.settings.participant_view(), "quick": self.quick, "drawn": self.pairs.contains_key(&id),
                    "draw_published": drawn, "filled": p.filled(), "player_id": id, "players": roster,
                    "draw_at": draw_at,
                    "host_chat": !self.quick,
                    "recipient_id": self.pairs.get(&id).filter(|_| p.revealed),
                    "card": p.safe_card(self.settings.address), "email": p.card.email,
                    "sent": p.sent, "received": p.received, "joined": p.joined, "recipient":
                        recipient.map(|p| p.safe_card(self.settings.address)),
                })
            }
        }
    }

    pub fn draw_at(&self) -> Option<i64> {
        self.draw_schedule
            .as_ref()
            .filter(|schedule| schedule.error.is_none())
            .map(|schedule| schedule.at)
    }
}
