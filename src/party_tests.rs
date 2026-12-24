use super::*;
use std::cell::{Cell, RefCell};

/// A player that does what it is told. What it would report back waits in `reports`, as with a real player.
#[derive(Default)]
struct FakePlayer {
    file: Cell<bool>,
    paused: Cell<bool>,
    duration: Cell<f64>,
    position: Cell<f64>,
    rate: Cell<f64>,
    log: RefCell<String>,
    reports: RefCell<Vec<Option<f64>>>,   // Some: a seek
}

impl Player for FakePlayer {
    fn has_file(&self) -> bool { self.file.get() }
    fn paused(&self) -> bool { self.paused.get() }
    fn duration(&self) -> f64 { self.duration.get() }
    fn position(&self) -> f64 { self.position.get() }
    fn set_paused(&self, paused: bool) {
        self.paused.set(paused);
        *self.log.borrow_mut() += if paused { "pause " } else { "play " };
        self.reports.borrow_mut().push(None);
    }
    fn seek(&self, seconds: f64) {
        self.position.set(seconds);
        *self.log.borrow_mut() += &format!("seek{} ", seconds.round());
        self.reports.borrow_mut().push(Some(seconds));
    }
    fn set_speed(&self, rate: f64) {
        self.rate.set(rate);
        *self.log.borrow_mut() += &format!("rate{rate} ");
    }
}

struct Test { player: Rc<FakePlayer>, party: Party, time: Rc<Cell<f64>> }

impl Test {
    /// Joins as "me" with a 1000 s file open and playing at 100 s; "sam" has a file open too if asked.
    fn join(sam_watching: bool) -> Test {
        let player = Rc::new(FakePlayer::default());
        player.file.set(true);
        player.duration.set(1000.0);
        player.position.set(100.0);
        player.rate.set(1.0);
        let time = Rc::new(Cell::new(50.0));
        let clock = time.clone();
        let party = Party::new(player.clone(), "me", "room", Rc::new(move || clock.get()));
        let mut test = Test { player, party, time };
        test.party.file_opened(Share::default());
        test.receive(json!({ "Hello": { "username": "me" } }));
        test.list(sam_watching);
        test
    }

    fn report(&mut self) {
        loop {
            let reports = self.player.reports.take();
            if reports.is_empty() { return; }
            for report in reports {
                match report { Some(position) => self.party.seeked(position), None => self.party.play_state_changed() }
            }
        }
    }

    fn receive(&mut self, message: Value) {
        self.party.receive(message.as_object().unwrap()).unwrap();
        self.report();
    }

    fn list(&mut self, sam_watching: bool) {
        let sam = if sam_watching { json!({ "duration": 1000 }) } else { json!({}) };
        self.receive(json!({ "List": { "room": { "me": { "file": { "duration": self.player.duration() } }, "sam": { "file": sam } },
            "other room": { "eve": { "file": { "duration": 5 } } } } }));
    }

    fn state_by(&mut self, position: f64, paused: bool, by: &str, seek: bool, ignoring: Option<Value>) {
        let mut state = json!({ "playstate": { "position": position, "paused": paused, "doSeek": seek, "setBy": by }, "ping": { "latencyCalculation": 7.5 } });
        if let Some(ignoring) = ignoring { state["ignoringOnTheFly"] = ignoring; }
        self.player.log.borrow_mut().clear();
        self.receive(json!({ "State": state }));
    }
    fn state(&mut self, position: f64, paused: bool) { self.state_by(position, paused, "sam", false, None); }
    fn acknowledge(&mut self, position: f64) {
        let paused = self.player.paused();
        self.state_by(position, paused, "me", false, Some(json!({ "server": 1, "client": 1 })));
    }

    fn sent(&self, kind: &str) -> &Value { self.party.out.iter().rev().find_map(|m| m.get(kind)).unwrap() }
    fn play(&self) -> &Value { &self.sent("State")["playstate"] }
    fn log(&self) -> String { self.player.log.borrow().clone() }
    fn user_seeks(&mut self, position: f64) { self.player.position.set(position); self.party.seeked(position); }
    fn user_pauses(&mut self, paused: bool) { self.player.paused.set(paused); self.party.play_state_changed(); }
    fn leaves(&mut self, who: &str) { self.receive(json!({ "Set": { "user": { who: { "room": { "name": "room" }, "event": { "left": true } } } } })); }
    fn ready(&mut self, who: &str, ready: bool) { self.receive(json!({ "Set": { "ready": { "username": who, "isReady": ready } } })); }
}

#[test]
fn first_file_leads() {
    let t = Test::join(false);
    assert!(t.player.paused() && t.player.position() == 100.0, "the first file pauses where it is");
    assert!(t.play()["position"] == 100.0 && t.play()["doSeek"] == true, "the first file sets the party position");
    assert_eq!(t.party.members.keys().cloned().collect::<Vec<_>>(), ["me", "sam"], "only this party's members are listed");
}

#[test]
fn follows_friends() {
    let mut t = Test::join(true);
    t.state(400.0, false);
    assert!(t.player.position() == 400.0 && !t.player.paused(), "a newcomer follows the party");
    assert_eq!(t.sent("State")["ping"]["latencyCalculation"], 7.5, "pings are answered");

    t.time.set(51.0);
    t.player.position.set(401.0);
    t.state(401.0, true);
    assert_eq!(t.log(), "pause ");
    t.state(401.0, false);
    assert_eq!(t.log(), "play ");
    t.state_by(700.0, false, "sam", true, None);
    assert_eq!(t.log(), "seek700 ");
    t.state(699.95, false);
    assert_eq!(t.log(), "", "small differences are left alone");

    t.state(699.7, false);
    assert_eq!(t.player.rate.get(), 0.95, "slightly ahead: slow down");
    t.state(699.8, false);
    assert_eq!(t.log(), "", "keeps slowing down until caught up");
    t.state(699.98, false);
    assert_eq!(t.player.rate.get(), 1.0, "caught up: normal speed");
    t.state(690.0, false);
    assert_eq!(t.log(), "seek690 ", "far ahead: jump");

    // My own actions reach the party, and are not undone by a state that was already on its way.
    let before = t.party.out.len();
    t.user_pauses(true);
    assert!(t.party.out.len() == before + 1 && t.play()["paused"] == true, "my pause is sent");
    t.state(690.0, false);
    assert!(t.log().is_empty() && t.player.paused(), "an outdated state does not undo my pause");
    t.acknowledge(690.0);
    assert!(t.log().is_empty() && t.sent("State")["ignoringOnTheFly"].get("client").is_none(), "my change is confirmed quietly");

    // Several quick seeks: only the last position counts, sent once the first is confirmed.
    t.user_seeks(710.0);
    let before = t.party.out.len();
    t.user_seeks(720.0);
    t.user_seeks(730.0);
    assert_eq!(t.party.out.len(), before, "seeks wait for the first to be confirmed");
    t.state_by(710.0, true, "me", true, Some(json!({ "server": 1, "client": 1 })));
    assert!(t.log().is_empty() && t.play()["position"] == 730.0 && t.play()["doSeek"] == true, "the last seek wins");
    t.acknowledge(730.0);

    // Round trip of 0.4 s: the party moved on 0.2 s while the message travelled.
    t.receive(json!({ "State": { "ping": { "clientLatencyCalculation": 51.0 - 0.4 } } }));
    assert!(t.party.rtt_history.last().unwrap() > &100.0);
    t.state_by(500.0, false, "sam", true, None);
    assert!((t.player.position() - 500.2).abs() < 0.001, "travel time is added");

    // The end of the file is not a pause, and the next episode starts from its own beginning.
    t.player.position.set(999.8);
    t.state(999.8, false);
    t.party.reached_end();
    let before = t.party.out.len();
    t.user_pauses(true);
    assert_eq!(t.party.out.len(), before, "reaching the end does not pause the party");
    t.player.position.set(0.0);
    t.state(999.9, false);
    assert!(t.log().is_empty() && t.play()["position"].as_f64().unwrap() > 999.0, "a finished player neither restarts nor drags others back");
    t.party.file_closed();
    t.state(500.0, false);
    assert!(t.log().is_empty() && (t.play()["position"].as_f64().unwrap() - 500.2).abs() < 0.001, "no file: the party's own position is repeated");
    t.state(999.9, false);
    t.player.position.set(3.0);
    t.player.duration.set(1100.0);
    t.player.paused.set(false);
    t.party.file_opened(Share::default());
    t.report();
    t.list(true);
    assert!(t.player.paused() && t.play()["position"] == 3.0, "the next episode starts the party over, paused");

    t.party.disconnected();
    t.receive(json!({ "Hello": { "username": "me" } }));
    t.list(true);
    t.state(50.0, false);
    assert!((t.player.position() - 50.0).abs() < 0.001 && !t.player.paused(), "after reconnecting the party is followed again");
}

#[test]
fn a_restarted_server_does_not_rewind() {
    for by in [Value::Null, json!("sam")] {
        let mut t = Test::join(false);
        t.user_pauses(false);
        t.player.position.set(400.0);
        t.party.disconnected();
        t.receive(json!({ "Hello": { "username": "me" } }));
        t.list(true);
        t.receive(json!({ "State": { "playstate": { "position": 0, "paused": true, "doSeek": false, "setBy": by } } }));
        assert!(t.player.position.get() == 400.0 && !t.player.paused(), "{by}");
        let told = t.party.out.iter().rev().find_map(|m| m["State"].get("playstate")).unwrap();
        assert_eq!(*told, json!({ "position": 400.0, "paused": false, "doSeek": true }), "the others are told where we were");
    }
}

#[test]
fn hostile_input() {
    let mut t = Test::join(true);
    t.receive(json!({ "State": { "playstate": { "position": "x", "paused": "yes" }, "ignoringOnTheFly": { "server": 1e300 } }, "Set": { "user": { "bob": null }, "ready": 5 }, "Hello": null, "List": 3, "Chat": null }));
    let error = json!({ "Error": { "message": "no" } });
    assert_eq!(t.party.receive(error.as_object().unwrap()), Err("Server: no".into()));
}

#[test]
fn chat_and_ready() {
    let mut t = Test::join(true);
    t.party.send_chat("  hello movie night  ");
    t.party.send_chat("  ");
    assert_eq!(t.sent("Chat"), "hello movie night");
    t.party.events.clear();
    t.receive(json!({ "Chat": { "username": "sam", "message": "popcorn ready" } }));
    t.receive(json!({ "Chat": "system note" }));
    let chat = |who: &str, text: &str| PartyEvent::Chat { who: who.into(), text: text.into() };
    assert_eq!(std::mem::take(&mut t.party.events), [chat("sam", "popcorn ready"), chat("Party", "system note")]);

    t.party.set_ready(true);
    assert!(t.sent("Set")["ready"]["isReady"] == true && t.party.members["me"].ready == Some(true));
    assert!(!t.party.everyone_ready(), "one ready person is not everyone");
    t.ready("sam", true);
    assert!(t.party.everyone_ready());
    assert_eq!(std::mem::take(&mut t.party.events), [PartyEvent::Activity("sam is ready".into())]);
    t.ready("me", true);
    t.ready("sam", true);
    t.receive(json!({ "Set": { "ready": { "username": "bob", "isReady": true } } }));
    assert!(t.party.events.is_empty() && !t.party.members.contains_key("bob"), "own echoes, repeats and strangers are not announced");

    t.receive(json!({ "Set": { "user": { "bob": { "room": { "name": "room" }, "event": { "joined": true } } } } }));
    assert!(!t.party.everyone_ready(), "someone new without a video is not ready");
    t.ready("me", false);
    assert!(!t.party.is_ready, "others can change my ready state");
    t.party.set_ready(true);
    t.party.file_closed();
    t.party.file_opened(Share::default());
    assert!(!t.party.is_ready, "ready does not carry over to the next video");
    t.receive(json!({ "List": { "room": { "me": { "file": { "duration": 1000 }, "isReady": true } } } }));
    assert!(!t.party.everyone_ready(), "alone is not everyone");
}

#[test]
fn leaving() {
    let mut t = Test::join(true);
    t.state(400.0, false);
    t.leaves("sam");
    assert!(!t.player.paused(), "someone leaving does not pause by default");

    let mut t = Test::join(true);
    t.party.pause_when_someone_leaves = true;
    t.state(400.0, false);
    t.leaves("eve");
    assert!(!t.player.paused(), "someone who was not watching does not pause it");
    t.leaves("sam");
    assert!(t.player.paused() && t.play()["paused"] == true, "someone leaving pauses for everyone");
}

#[test]
fn other_release() {   // my copy has a 5 s longer intro
    let mut t = Test::join(true);
    t.state(400.0, false);
    t.party.set_offset(5.0);
    t.report();
    assert_eq!(t.player.position(), 405.0, "setting the offset moves my player");
    t.state(400.0, false);
    assert!(t.log().is_empty() && t.play()["position"] == 400.0, "the offset is not a difference, and the party's time is reported");
    t.state_by(600.0, false, "sam", true, None);
    assert_eq!(t.player.position(), 605.0, "a friend's seek includes my offset");
    t.user_seeks(705.0);
    assert_eq!(t.play()["position"], 700.0, "my seek is sent without my offset");
    t.acknowledge(700.0);
    t.party.set_offset(-5.0);
    t.report();
    t.state_by(2.0, false, "sam", true, None);
    assert_eq!(t.player.position(), 0.0, "never seeks before the start");
}

#[test]
fn password() {
    let mut t = Test::join(false);
    t.party.send_hello();
    assert!(t.sent("Hello").get("password").is_none());
    t.party.password = "abc".into();
    t.party.send_hello();
    assert_eq!(t.sent("Hello")["password"], "900150983cd24fb0d6963f7d28e17f72", "sent the way Syncplay expects");
}

#[test]
fn shared_title() {
    let title = |id: &str, at| Share { id: Some(id.into()), at, link: None };
    let mut t = Test::join(true);
    assert_eq!(t.party.title(), None);
    let states = t.party.out.len();
    t.party.set_share(title("tt0000001", 0));
    assert_eq!(t.sent("Set")["file"]["watchParty"]["id"], "tt0000001");
    assert_eq!(t.party.out.len(), states + 1, "only the file is announced again: the party must not start over");
    t.party.set_share(title("tt0000001", 0));
    assert_eq!(t.party.out.len(), states + 1, "no repeat without a change");

    let sam = |id: &str, at: u64| json!({ "Set": { "user": { "sam": { "file": { "duration": 1000, "watchParty": { "id": id, "at": at } } } } } });
    t.receive(sam("tt0000002", 5));
    assert_eq!(t.party.title().unwrap().id.as_deref(), Some("tt0000002"), "a choice beats a guess");
    t.party.set_share(title("tt0000003", 9));
    assert_eq!(t.party.title().unwrap().id.as_deref(), Some("tt0000003"), "the latest choice counts");
    t.receive(sam("tt0000004", 9));
    assert_eq!(t.party.title().unwrap().id.as_deref(), Some("tt0000004"), "a tie is settled the same way for everyone");
    t.leaves("sam");
    assert_eq!(t.party.title().unwrap().id.as_deref(), Some("tt0000003"));
}
