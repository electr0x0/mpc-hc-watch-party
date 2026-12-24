//! Keeps one player in step with a party. Speaks the Syncplay protocol (JSON messages); has no I/O of its own:
//! messages to send collect in `out`, things to show in `events`.

use crate::player::Player;
use crate::share::Share;
use crate::text::format_time;
use md5::{Digest, Md5};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, rc::Rc};

const SEEK_DRIFT: f64 = 2.0;      // further off than this: jump
const SLOW_DRIFT: f64 = 0.15;     // further ahead than this: play slower until caught up
const CAUGHT_UP: f64 = 0.04;
const SLOW_RATE: f64 = 0.95;
const USER_SEEK: f64 = 1.0;       // the player moved further than this from the party: a person did it
const NEXT_EPISODE: f64 = 0.8;    // party is past this share of the old file: a newly opened file starts over

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Member {
    /// Length of the file they have open.
    pub file: Option<f64>,
    /// None: unknown, or the server has this turned off.
    pub ready: Option<bool>,
    pub share: Share,
}

#[derive(Debug, PartialEq)]
pub enum PartyEvent { Chat { who: String, text: String }, Activity(String) }

pub struct Party {
    player: Rc<dyn Player>,
    clock: Rc<dyn Fn() -> f64>,
    pub room: String,
    pub name: String,
    /// Password of the server, if it has one.
    pub password: String,
    pub pause_when_someone_leaves: bool,
    /// Tell over the video who did what.
    pub show_messages: bool,
    pub members: BTreeMap<String, Member>,
    /// Recent smoothed round trips, in milliseconds.
    pub rtt_history: Vec<f64>,
    pub last_drift_ms: f64,
    pub out: Vec<Value>,
    pub events: Vec<PartyEvent>,
    pub connected: bool,
    pub synced: bool,
    pub slowed: bool,
    pub is_ready: bool,
    share: Share,
    offset: f64,
    waiting_for_list: bool,
    adopt_next: bool,
    /// Was in step before the connection was lost.
    returning: bool,
    ended: bool,
    file_just_opened: bool,
    switched_file: bool,
    unsent_change: bool,
    unsent_seek: bool,
    last_duration: f64,
    party_position: f64,
    party_updated: f64,
    party_paused: bool,
    client_ignoring: i64,
    server_ignoring: i64,
    rtt: f64,
    average_rtt: f64,
}

impl Party {
    pub fn new(player: Rc<dyn Player>, name: &str, room: &str, clock: Rc<dyn Fn() -> f64>) -> Self {
        Party {
            player, clock, room: room.into(), name: name.into(), password: String::new(), pause_when_someone_leaves: false, show_messages: true,
            members: BTreeMap::new(), rtt_history: vec![], last_drift_ms: 0.0, out: vec![], events: vec![],
            connected: false, synced: false, slowed: false, is_ready: false, share: Share::default(), offset: 0.0,
            waiting_for_list: false, adopt_next: false, returning: false, ended: false, file_just_opened: false, switched_file: false,
            unsent_change: false, unsent_seek: false, last_duration: 0.0, party_position: 0.0, party_updated: 0.0,
            party_paused: true, client_ignoring: 0, server_ignoring: 0, rtt: 0.0, average_rtt: 0.0,
        }
    }

    /// Where the party is.
    pub fn position(&self) -> f64 {
        self.party_position + if self.party_paused { 0.0 } else { (self.clock)() - self.party_updated }
    }

    pub fn offset(&self) -> f64 { self.offset }
    pub fn rtt_ms(&self) -> f64 { self.average_rtt * 1000.0 }

    /// How many seconds later things happen in this copy than in everyone else's (another release, a longer intro).
    pub fn set_offset(&mut self, offset: f64) {
        self.offset = offset;
        if self.synced && !self.ended {
            self.seek_player(self.position());
        }
    }

    /// Everyone (at least two people) has a video open and is marked ready.
    pub fn everyone_ready(&self) -> bool {
        self.members.len() > 1 && self.members.values().all(|m| m.file.is_some() && m.ready == Some(true))
    }

    /// What I tell the others about my file, besides its length.
    pub fn set_share(&mut self, share: Share) {
        if self.share == share {
            return;
        }
        self.share = share;
        if self.connected && self.player.has_file() {
            self.send_file();
        }
    }

    /// The title the party is watching: the latest choice counts.
    pub fn title(&self) -> Option<&Share> {
        let others = self.members.iter().filter(|(name, _)| **name != self.name).map(|(_, m)| &m.share);
        others.chain([&self.share]).filter(|s| s.id.is_some()).max_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)))
    }

    // Where this player is, in the party's time.
    fn own_position(&self) -> f64 { (self.player.position() - self.offset).max(0.0) }
    fn seek_player(&self, party_time: f64) { self.player.seek((party_time + self.offset).max(0.0)) }
    fn near_end(&self, position: f64) -> bool {
        self.player.duration() > 0.0 && position + self.offset > self.player.duration() - 1.0
    }

    pub fn send_hello(&mut self) {
        let mut hello = json!({
            "username": self.name,
            "room": { "name": self.room },
            "version": "1.2.255",       // what Syncplay clients send for old servers
            "realversion": "1.7.6",     // the protocol level spoken here
            "features": { "featureList": true, "sharedPlaylists": false, "chat": true, "readiness": true,
                "managedRooms": false, "persistentRooms": false, "uiMode": "GUI" },
        });
        if !self.password.is_empty() {
            let hash = Md5::digest(self.password.as_bytes());   // the protocol asks for MD5
            hello["password"] = hash.iter().map(|b| format!("{b:02x}")).collect::<String>().into();
        }
        self.out.push(json!({ "Hello": hello }));
    }

    pub fn send_chat(&mut self, text: &str) {
        if self.connected && !text.trim().is_empty() {
            self.out.push(json!({ "Chat": text.trim() }));
        }
    }

    pub fn set_ready(&mut self, ready: bool) {
        self.is_ready = ready;
        if self.connected {
            self.members.entry(self.name.clone()).or_default().ready = Some(ready);
            self.out.push(json!({ "Set": { "ready": { "isReady": ready, "manuallyInitiated": true } } }));
        }
    }

    /// Err: the server refused us, with its reason.
    pub fn receive(&mut self, message: &Map<String, Value>) -> Result<(), String> {
        for (kind, body) in message {
            if kind == "Chat" {
                self.receive_chat(body);
                continue;
            }
            let Some(body) = body.as_object() else { continue };
            match kind.as_str() {
                "Hello" => {
                    self.connected = true;
                    if let Some(name) = text(body, "username") {
                        self.name = name.into();
                    }
                    self.announce_file();
                    if self.is_ready {
                        self.set_ready(true);
                    }
                }
                "List" => self.receive_list(body),
                "Set" => {
                    if let Some(users) = object(body, "user") {
                        self.receive_users(users);
                    }
                    if let Some(ready) = object(body, "ready") {
                        self.receive_ready(ready);
                    }
                }
                "State" => self.receive_state(body),
                "Error" => return Err(format!("Server: {}", text(body, "message").unwrap_or("unknown error"))),
                _ => {}
            }
        }
        Ok(())
    }

    fn receive_chat(&mut self, body: &Value) {
        let (who, words) = match body {
            Value::Object(chat) => (text(chat, "username").unwrap_or("System"), text(chat, "message").unwrap_or("")),
            Value::String(words) => ("Party", words.as_str()),
            _ => return,
        };
        if !words.is_empty() {
            self.events.push(PartyEvent::Chat { who: who.into(), text: words.into() });
        }
    }

    pub fn disconnected(&mut self) {
        self.connected = false;
        self.returning |= self.synced;
        self.synced = false;
        self.adopt_next = false;
        self.unsent_change = false;
        self.unsent_seek = false;
        self.client_ignoring = 0;
        self.server_ignoring = 0;
        self.rtt = 0.0;
        self.average_rtt = 0.0;
        self.last_drift_ms = 0.0;
        self.members.clear();
        self.normal_speed();
    }

    // ---- what happens in the player ----

    pub fn file_opened(&mut self, share: Share) {
        self.share = share;
        self.file_just_opened = true;
        self.switched_file = self.last_duration > 0.0;
        self.ended = false;
        self.synced = false;
        if self.switched_file && self.is_ready {
            self.set_ready(false);   // ready for the last video, not for this one
        }
        self.announce_file();
    }

    pub fn file_closed(&mut self) {
        self.synced = false;
        self.adopt_next = false;
        self.ended = false;
        self.slowed = false;
        self.last_drift_ms = 0.0;
        self.share = Share::default();
        if self.connected {
            self.out.push(json!({ "Set": { "file": null } }));
            let me = self.members.entry(self.name.clone()).or_default();
            me.file = None;
            me.share = Share::default();
        }
    }

    pub fn play_state_changed(&mut self) {
        let paused = self.player.paused();
        if !paused {
            self.ended = false;
        }
        if !self.synced || self.ended || paused == self.party_paused || (paused && self.near_end(self.own_position())) {
            return;
        }
        self.party_paused = paused;
        self.send_change(false, None);
    }

    pub fn seeked(&mut self, position: f64) {
        if self.synced && !self.ended && (position - self.offset - self.position()).abs() > USER_SEEK {
            self.send_change(true, None);
        }
    }

    pub fn reached_end(&mut self) { self.ended = true; }

    // ---- what happens in the party ----

    fn send_file(&mut self) {
        // Syncplay's own marker for a private file name; size 0 means "not shared".
        let mut file = json!({ "name": "**Hidden filename**", "duration": self.player.duration(), "size": 0 });
        if self.share != Share::default() {
            file["watchParty"] = self.share.write();   // servers pass it on, other clients ignore it
        }
        self.out.push(json!({ "Set": { "file": file } }));
    }

    fn announce_file(&mut self) {
        if !self.connected {
            return;
        }
        if self.player.has_file() {
            self.send_file();
        }
        self.waiting_for_list = true;
        self.out.push(json!({ "List": null }));
    }

    fn receive_list(&mut self, rooms: &Map<String, Value>) {
        self.members.clear();
        for (name, info) in object(rooms, &self.room).into_iter().flatten() {
            let info = info.as_object();
            let (file, share) = read_file(info);
            let ready = info.and_then(|i| i.get("isReady")).and_then(Value::as_bool);
            self.members.insert(name.clone(), Member { file, ready, share });
        }
        if self.waiting_for_list && self.player.has_file() {
            self.start_sync();
        }
        self.waiting_for_list = false;
    }

    fn receive_users(&mut self, users: &Map<String, Value>) {
        for (name, info) in users {
            let Some(info) = info.as_object() else { continue };
            let elsewhere = object(info, "room").is_some_and(|room| text(room, "name") != Some(&self.room));
            if elsewhere || object(info, "event").is_some_and(|event| event.contains_key("left")) {
                let Some(gone) = self.members.remove(name) else { continue };
                self.events.push(PartyEvent::Activity(format!("{name} left")));
                if self.pause_when_someone_leaves && gone.file.is_some() && self.synced && !self.party_paused && *name != self.name {
                    self.player.set_paused(true);
                }
                continue;
            }
            let is_new = !self.members.contains_key(name);
            let member = self.members.entry(name.clone()).or_default();
            if info.contains_key("file") {
                (member.file, member.share) = read_file(Some(info));
            }
            if is_new && *name != self.name {
                self.events.push(PartyEvent::Activity(format!("{name} joined")));
            }
        }
    }

    fn receive_ready(&mut self, info: &Map<String, Value>) {
        let Some(who) = text(info, "username") else { return };
        let ready = info.get("isReady").and_then(Value::as_bool);
        // Only people the server listed: a late message about someone who left must not bring them back.
        let Some(member) = self.members.get_mut(who) else { return };
        let before = std::mem::replace(&mut member.ready, ready);
        let Some(ready) = ready else { return };
        if who == self.name {
            self.is_ready = ready;   // Syncplay users can mark others ready
        } else if before != Some(ready) {
            self.events.push(PartyEvent::Activity(format!("{who} is {}", if ready { "ready" } else { "not ready" })));
        }
    }

    /// Decides who leads: a newcomer follows the party, but the first file (or the next episode) sets the position.
    fn start_sync(&mut self) {
        let others_watching = self.members.iter().any(|(name, m)| *name != self.name && m.file.is_some());
        let next_episode = self.file_just_opened && self.switched_file && self.position() > self.last_duration * NEXT_EPISODE;
        let pause = std::mem::take(&mut self.file_just_opened);
        self.last_duration = self.player.duration();
        if others_watching && !next_episode {
            self.adopt_next = true;
            return;
        }
        self.lead(pause);
    }

    fn lead(&mut self, pause: bool) {
        self.adopt_next = false;
        self.returning = false;
        self.party_paused = pause || self.player.paused();
        self.synced = true;
        if self.player.paused() != self.party_paused {
            self.player.set_paused(self.party_paused);
        }
        self.send_change(true, None);
    }

    fn receive_state(&mut self, state: &Map<String, Value>) {
        let mut echo = None;
        if let Some(ping) = object(state, "ping") {
            echo = ping.get("latencyCalculation").filter(|v| !v.is_null()).cloned();
            let sent = number(ping.get("clientLatencyCalculation"));
            if sent > 0.0 {
                self.rtt = ((self.clock)() - sent).max(0.0);
                self.average_rtt = if self.average_rtt == 0.0 { self.rtt } else { self.average_rtt * 0.85 + self.rtt * 0.15 };
                self.rtt_history.push(self.average_rtt * 1000.0);
                if self.rtt_history.len() > 40 {
                    self.rtt_history.remove(0);
                }
            }
        }

        // Both sides number their changes, so a state sent before the other side saw a change is not applied over it.
        if let Some(ignoring) = object(state, "ignoringOnTheFly") {
            if ignoring.contains_key("server") {
                self.server_ignoring = number(ignoring.get("server")) as i64;
                self.client_ignoring = 0;
            } else if ignoring.contains_key("client") && number(ignoring.get("client")) as i64 == self.client_ignoring {
                self.client_ignoring = 0;
            }
        }

        if self.client_ignoring == 0 && self.unsent_change {
            self.send_change(self.unsent_seek, echo);
            return;
        }
        if self.client_ignoring == 0
            && let Some(play) = object(state, "playstate")
            && let Some(paused) = play.get("paused").and_then(Value::as_bool)
        {
            let seek = play.get("doSeek") == Some(&Value::Bool(true));
            self.follow(number(play.get("position")), paused, seek, text(play, "setBy"));
        }
        self.send_state(false, echo, false);
    }

    fn follow(&mut self, mut position: f64, paused: bool, mut seek: bool, by: Option<&str>) {
        // The server was restarted and everyone came back at once, each waiting for the others:
        // its empty new room must not send the film back to the start.
        if self.adopt_next && (by.is_none() || (self.returning && paused && position == 0.0)) {
            return self.lead(false);
        }
        if !paused {
            position += self.average_rtt / 2.0;
        }
        self.party_position = position;
        self.party_paused = paused;
        self.party_updated = (self.clock)();
        if std::mem::take(&mut self.adopt_next) {
            self.synced = true;
            self.returning = false;
            seek = true;
        }
        if !self.synced || (self.near_end(position) && (self.ended || self.near_end(self.own_position()))) {
            return;
        }
        self.ended = false;

        let ahead = self.own_position() - position;
        self.last_drift_ms = ahead * 1000.0;
        let mine = by == Some(&self.name);
        let toggle = self.player.paused() != paused;
        let jump = (seek && !mine) || ahead.abs() > SEEK_DRIFT || (toggle && ahead.abs() > SLOW_DRIFT);
        if jump {
            self.seek_player(position);
        }
        if toggle {
            self.player.set_paused(paused);
        }
        if jump || paused {
            self.normal_speed();
        } else if !self.slowed && !mine && ahead > SLOW_DRIFT {
            self.slowed = true;
            self.player.set_speed(SLOW_RATE);
        } else if self.slowed && ahead < CAUGHT_UP {
            self.normal_speed();
        }

        let Some(by) = by.filter(|_| !mine) else { return };
        if seek {
            self.tell(&format!("{by} is at {}", format_time(position)));
            self.events.push(PartyEvent::Activity(format!("{by} jumped to {}", format_time(position))));
        } else if toggle {
            let what = format!("{by} {}", if paused { "paused" } else { "resumed" });
            self.tell(&what);
            self.events.push(PartyEvent::Activity(what));
        }
    }

    fn tell(&self, text: &str) {
        if self.show_messages {
            self.player.show_message(text);
        }
    }

    fn send_change(&mut self, seek: bool, echo: Option<Value>) {
        self.party_position = self.own_position();
        self.party_updated = (self.clock)();
        if self.client_ignoring != 0 {
            // The server drops a change that overtakes its last answer: wait for that answer, then send where we ended up.
            self.unsent_change = true;
            self.unsent_seek |= seek;
            return;
        }
        self.unsent_change = false;
        self.unsent_seek = false;
        self.client_ignoring += 1;
        self.send_state(seek, echo, true);
    }

    fn send_state(&mut self, seek: bool, echo: Option<Value>, change: bool) {
        let mut state = Map::new();
        // Without a file we repeat the party's own position: the server remembers our last one, and would pull
        // everyone back to it when we open a file again.
        if change || self.client_ignoring == 0 {
            let position = if self.synced && !self.ended { self.own_position() } else { self.position() };
            state.insert("playstate".into(), json!({ "position": position, "paused": self.party_paused, "doSeek": seek }));
        }
        let mut ping = json!({ "clientLatencyCalculation": (self.clock)(), "clientRtt": self.rtt });
        if let Some(echo) = echo {
            ping["latencyCalculation"] = echo;
        }
        state.insert("ping".into(), ping);
        let mut ignoring = Map::new();
        if self.server_ignoring != 0 {
            ignoring.insert("server".into(), self.server_ignoring.into());
        }
        if self.client_ignoring != 0 {
            ignoring.insert("client".into(), self.client_ignoring.into());
        }
        if !ignoring.is_empty() {
            state.insert("ignoringOnTheFly".into(), ignoring.into());
        }
        self.server_ignoring = 0;
        self.out.push(json!({ "State": state }));
    }

    fn normal_speed(&mut self) {
        if std::mem::take(&mut self.slowed) {
            self.player.set_speed(1.0);
        }
    }
}

fn read_file(user: Option<&Map<String, Value>>) -> (Option<f64>, Share) {
    match user.and_then(|user| object(user, "file")).filter(|file| !file.is_empty()) {
        Some(file) => (Some(number(file.get("duration"))), Share::read(file.get("watchParty"))),
        None => (None, Share::default()),
    }
}

fn object<'a>(from: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> { from.get(key)?.as_object() }
fn text<'a>(from: &'a Map<String, Value>, key: &str) -> Option<&'a str> { from.get(key)?.as_str() }
fn number(value: Option<&Value>) -> f64 { value.and_then(Value::as_f64).filter(|n| n.is_finite() && *n > 0.0).unwrap_or(0.0) }

#[cfg(test)]
#[path = "party_tests.rs"]
mod tests;
