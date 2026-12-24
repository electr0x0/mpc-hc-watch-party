//! Connects the page, the player, the party and the library. Everything here runs on one thread;
//! slow work happens elsewhere and comes back as an Event.

use crate::download::{self, CANCEL, PAUSE, RUN, Stop};
use crate::library::{Entry, Library, file_title};
use crate::movies::{self, Card};
use crate::net::{Connection, NetEvent};
use crate::party::{Party, PartyEvent};
use crate::player::{self, Player, PlayerEvent, mpc::Mpc, vlc::Vlc};
use crate::settings::{DEFAULT_SERVER, Settings, cache_folder, data_folder};
use crate::share::{Link, Share, now, valid_id};
use crate::{system, text};
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::thread;
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event_loop::EventLoopProxy;
use tao::platform::windows::WindowExtWindows;
use tao::window::{Fullscreen, Theme, Window};
use wry::WebView;

pub const MIN_SIZE: LogicalSize<u32> = LogicalSize::new(420, 600);
const VIDEOS: &[&str] = &["mkv", "mp4", "avi", "mov", "webm", "m4v", "wmv", "flv", "ts", "m2ts", "mpg", "mpeg", "ogv"];

pub enum Event {
    /// A message from the page.
    Ui(String),
    /// The number tells events of a player or connection that was replaced from the current ones.
    Player(u32, PlayerEvent),
    Net(u32, NetEvent),
    Tray(String),
    DragOver(bool),
    Dropped(Vec<PathBuf>),
    VideoChosen(PathBuf),
    PlayerChosen(PathBuf),
    FolderChosen(Link, PathBuf),
    DialogClosed,
    Found { number: u64, result: Result<Vec<Card>, String> },
    Guessed(u32, String),
    Card(String, Option<Card>),
    LinkChecked(u32, Result<Link, String>),
    Hashed(u32, Option<String>),
    Progress(u32, u64, bool),
    Downloaded(u32, Result<PathBuf, Stop>),
}

struct Transfer { number: u32, link: Link, folder: PathBuf, control: Arc<AtomicU8>, state: &'static str, done: u64, error: String, file: PathBuf }

pub struct App {
    settings: Settings,
    library: Library,
    window: Window,
    webview: WebView,
    proxy: EventLoopProxy<Event>,
    player: Rc<dyn player::App>,
    player_kind: String,
    player_number: u32,
    player_seen: bool,
    party: Option<Party>,
    connection: Option<Connection>,
    connection_number: u32,
    clock: Instant,
    server: String,
    security: String,
    connecting: &'static str,
    everyone_was_ready: bool,
    countdown: Option<(u32, Instant)>,
    /// History entry of the open video.
    current: Option<u32>,
    /// Where to start the video that is being opened.
    start_at: Option<(String, f64)>,
    offer: Option<f64>,
    link: Option<Link>,
    hashing: Arc<AtomicU8>,
    cards: HashMap<String, Option<Card>>,
    transfer: Option<Transfer>,
    transfers: u32,
    dialog_open: Cell<bool>,
    loaded: bool,
    shown: String,
    mini: Option<(PhysicalPosition<i32>, PhysicalSize<u32>, bool)>,
    last_progress: Instant,
    last_save: Instant,
    pub quitting: bool,
}

impl App {
    pub fn new(mut settings: Settings, window: Window, webview: WebView, proxy: EventLoopProxy<Event>) -> Result<App, Box<dyn std::error::Error>> {
        let library = Library::load(data_folder().join("history.json"), &settings.old_files, settings.history);
        library.save();
        settings.old_files.clear();
        settings.save();
        let player = make_player(&settings.player, 0, &proxy)?;
        let now = Instant::now();
        let app = App {
            library, window, webview, proxy, player, player_kind: settings.player.clone(), player_number: 0, player_seen: false, party: None, connection: None,
            connection_number: 0, clock: now, server: String::new(), security: String::new(), connecting: "", everyone_was_ready: false, countdown: None,
            current: None, start_at: None, offer: None, link: None, hashing: Arc::default(), cards: HashMap::new(), transfer: None, transfers: 0,
            dialog_open: Cell::new(false), loaded: false, shown: String::new(), mini: None, last_progress: now, last_save: now, quitting: false, settings,
        };
        app.apply_theme();
        Ok(app)
    }

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Ui(message) => {
                if let Ok(message) = serde_json::from_str::<Value>(&message) {
                    self.command(message["cmd"].as_str().unwrap_or(""), &message);
                }
            }
            Event::Player(number, event) if number == self.player_number => self.player_event(event),
            Event::Net(number, event) if number == self.connection_number => self.net_event(event),
            Event::Player(..) | Event::Net(..) => {}
            Event::Tray(choice) => match choice.as_str() {
                "show" => self.restore(),
                "play" => self.toggle_play(),
                "ready" => self.toggle_ready(),
                "invite" => self.copy_invite(),
                _ => self.quit(),
            },
            Event::DragOver(over) => self.tell(json!({ "type": "drop", "over": over })),
            Event::Dropped(paths) => {
                self.tell(json!({ "type": "drop", "over": false }));
                match paths.first().filter(|path| path.is_file()) {
                    Some(path) => self.open_video(&path.to_string_lossy(), None),
                    None => self.toast("Drop a video file."),
                }
            }
            Event::DialogClosed => self.dialog_open.set(false),
            Event::VideoChosen(path) => {
                self.dialog_open.set(false);
                self.open_video(&path.to_string_lossy(), None);
            }
            Event::PlayerChosen(path) => {
                self.dialog_open.set(false);
                let path = path.to_string_lossy().into_owned();
                if self.settings.player == "vlc" { self.settings.vlc_path = path } else { self.settings.mpc_path = path }
                self.settings.save();
            }
            Event::FolderChosen(link, folder) => {
                self.dialog_open.set(false);
                self.settings.download_folder = folder.to_string_lossy().into_owned();
                self.settings.save();
                self.start_download(link, folder);
            }
            Event::Found { number, result } => self.tell(match result {
                Ok(results) => json!({ "type": "found", "number": number, "results": results }),
                Err(error) => json!({ "type": "found", "number": number, "error": error }),
            }),
            Event::Guessed(key, id) => {
                // A title chosen in the meantime wins.
                if self.library.get(key).is_some_and(|e| e.id.is_none() && !e.no_info) {
                    self.set_title(key, Some(id), 0);
                }
            }
            Event::Card(id, card) => {
                if let Some(card) = &card {
                    self.library.entries.iter_mut().filter(|e| e.id.as_ref() == Some(&id)).for_each(|e| e.card = Some(card.clone()));
                    self.library.save();
                    self.send_history();
                    self.cards.insert(id, Some(card.clone()));
                } else {
                    self.cards.remove(&id);   // may be asked again
                }
            }
            Event::LinkChecked(key, result) if self.current == Some(key) => self.link_checked(key, result),
            Event::Hashed(key, hash) if self.current == Some(key) => {
                if let Some(link) = &mut self.link {
                    link.sha256 = hash;
                    self.update_share();
                }
            }
            Event::LinkChecked(..) | Event::Hashed(..) => {}
            Event::Progress(number, done, checking) => {
                if let Some(t) = self.transfer.as_mut().filter(|t| t.number == number && t.state == "running") {
                    t.done = done;
                    if checking {
                        t.state = "checking";
                    }
                }
            }
            Event::Downloaded(number, result) => {
                if let Some(t) = self.transfer.as_mut().filter(|t| t.number == number) {
                    match result {
                        Ok(file) => (t.state, t.file) = ("done", file),
                        Err(Stop::Failed(error)) => (t.state, t.error) = ("failed", error),
                        Err(Stop::Paused | Stop::Cancelled) => {}
                    }
                }
            }
        }
        self.after_party();
    }

    // ---- what the page asks for ----

    fn command(&mut self, command: &str, m: &Value) {
        let words = |key: &str| m[key].as_str().unwrap_or("").to_string();
        let key = m["key"].as_u64().unwrap_or(0) as u32;
        match command {
            "loaded" => {
                self.loaded = true;
                self.shown.clear();
                self.send_history();
                self.show();
                if self.settings.fullscreen {
                    self.window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                }
                self.window.set_visible(true);
                self.window.set_focus();
                let _ = self.webview.focus();
            }
            "join" => self.join(&words("name"), &words("code")),
            "read_invite" => {
                if let Some((code, server)) = text::read_invite(&words("text")) {
                    let changed = !server.is_empty() && server != self.settings.server;
                    if changed {
                        self.settings.server = server.clone();
                        self.settings.save();
                    }
                    self.tell(json!({ "type": "invite", "code": code, "server": changed.then_some(server) }));
                }
            }
            "leave" => self.leave(""),
            "invite" => self.copy_invite(),
            "chat" => if let Some(party) = &mut self.party { party.send_chat(&words("text")) },
            "ready" => self.toggle_ready(),
            "offset" => if let Some(party) = &mut self.party {
                let offset = (party.offset() + m["by"].as_f64().unwrap_or(0.0)).clamp(-600.0, 600.0);
                party.set_offset((offset * 10.0).round() / 10.0);
            },

            "play" => self.toggle_play(),
            "nudge" => self.seek(self.player.position() + m["by"].as_f64().unwrap_or(0.0)),
            "seek" => self.seek(m["to"].as_f64().unwrap_or(0.0)),
            "jump" => match text::read_time(&words("text")) {
                // A time said in the party is the party's time.
                Some(time) => self.seek(time + self.party.as_ref().map_or(0.0, |p| p.offset())),
                None => self.toast("Type a time like 12:30 or 1:02:30."),
            },
            "focus" => self.player.focus(),
            "open" => {
                let dialog = rfd::FileDialog::new().set_title("Open a video").add_filter("Videos", VIDEOS).add_filter("All files", &["*"]);
                self.ask(move || dialog.pick_file().map(Event::VideoChosen));
            }
            "watch" => {
                let restart = m["restart"] == true;
                let Some(entry) = self.library.get(key) else { return };
                if restart {
                    entry.position = 0.0;
                }
                let (path, resume) = (entry.path.clone(), entry.resume());
                if path.is_empty() || !Path::new(&path).is_file() {
                    self.toast("This video is no longer where it was. Open it again to go on.");
                } else {
                    self.open_video(&path, resume);
                }
            }
            "continue" => if let Some(position) = self.offer.take() { self.seek(position) },
            "no_offer" => self.offer = None,

            "mark" => self.change_history(|library| library.mark(key, m["watched"] == true)),
            "forget" => self.change_history(|library| library.remove(key)),
            "clear_history" => self.change_history(|library| library.entries.clear()),
            "find" => {
                let (query, number, proxy) = (words("query"), m["number"].as_u64().unwrap_or(0), self.proxy.clone());
                thread::spawn(move || { let _ = proxy.send_event(Event::Found { number, result: movies::search(&query) }); });
            }
            "title" => if let Some(key) = self.current.filter(|_| valid_id(&words("id"))) { self.set_title(key, Some(words("id")), now()) },
            "no_title" => if let Some(key) = self.current { self.set_title(key, None, 0) },

            "share" => self.share(words("url").trim()),
            "unshare" => {
                self.link = None;
                self.hashing.store(CANCEL, Relaxed);
                self.update_share();
            }
            "download" => {
                let link = self.party.as_ref().and_then(|p| p.members.get(&words("who"))).and_then(|m| m.share.link.clone());
                // Only exactly what was shown in the question.
                match link.filter(|link| link.url == words("url")) {
                    None => self.toast("Your friend changed or removed the link."),
                    Some(_) if self.transfer.as_ref().is_some_and(|t| matches!(t.state, "running" | "checking" | "paused")) => self.toast("Another download is still going on."),
                    Some(link) => {
                        let mut dialog = rfd::FileDialog::new().set_title("Where should the file go?");
                        if !self.settings.download_folder.is_empty() {
                            dialog = dialog.set_directory(&self.settings.download_folder);
                        }
                        self.ask(move || dialog.pick_folder().map(|folder| Event::FolderChosen(link, folder)));
                    }
                }
            }
            "download_pause" => self.stop_download(PAUSE),
            "download_cancel" => self.stop_download(CANCEL),
            "download_close" => self.transfer = None,
            "download_resume" => if let Some(t) = self.transfer.take() { self.start_download(t.link, t.folder) },
            "download_open" => if let Some(t) = self.transfer.take() { self.open_video(&t.file.to_string_lossy(), None) },

            "flag" => self.set_flag(&words("key"), m["on"] == true),
            "theme" => {
                self.settings.theme = words("theme");
                self.settings.save();
                self.apply_theme();
            }
            "player" => {
                self.settings.player = if words("player") == "vlc" { "vlc" } else { "mpc" }.into();
                self.settings.save();
                self.refresh_player();
            }
            "locate" => self.locate_player(),
            "server" => {
                let address = words("address").trim().to_string();
                self.settings.server = if address.is_empty() { DEFAULT_SERVER.into() } else { address };
                if let Some(password) = m["password"].as_str() {
                    self.settings.password = password.into();
                }
                self.settings.save();
            }
            "mini" => self.toggle_mini(),
            "fullscreen" => {
                self.settings.fullscreen = self.window.fullscreen().is_none();
                self.window.set_fullscreen(self.settings.fullscreen.then_some(Fullscreen::Borderless(None)));
                self.settings.save();
            }
            "drag" => { let _ = self.window.drag_window(); }
            _ => {}
        }
    }

    fn set_flag(&mut self, key: &str, on: bool) {
        self.settings.set_flag(key, on);
        self.settings.save();
        self.library.enabled = self.settings.history;
        self.window.set_always_on_top(self.settings.topmost);
        if let Some(party) = &mut self.party {
            party.pause_when_someone_leaves = self.settings.pause_on_leave;
            party.show_messages = self.settings.player_messages;
        }
        match key {
            "autoStart" => {
                self.everyone_was_ready = false;
                self.countdown = None;
            }
            "onlineInfo" => {
                self.look_up();   // does nothing when turned off
                self.update_share();
                self.send_history();
            }
            _ => {}
        }
    }

    /// Shows a Windows dialog without holding up the party.
    fn ask(&self, dialog: impl FnOnce() -> Option<Event> + Send + 'static) {
        if self.dialog_open.replace(true) {
            return;
        }
        let proxy = self.proxy.clone();
        thread::spawn(move || { let _ = proxy.send_event(dialog().unwrap_or(Event::DialogClosed)); });
    }

    // ---- party ----

    fn join(&mut self, name: &str, code: &str) {
        let problem = |app: &App, text: &str, field: Option<&str>| app.tell(json!({ "type": "problem", "text": text, "field": field }));
        if self.party.is_some() {
            return;
        }
        let code = match text::read_invite(code) { Some((code, _)) => code, None if code.trim().is_empty() => text::new_code(), None => code.trim().into() };
        let code: String = code.chars().take(35).collect();
        let name: String = name.trim().chars().take(16).collect();
        if name.is_empty() {
            return problem(self, "Enter your name first.", Some("nameBox"));
        }
        let Some((host, port)) = text::read_server(&self.settings.server) else { return problem(self, "The server address in Settings is not valid.", None) };
        if let Err(error) = self.start_player() {
            return problem(self, &error, None);
        }
        self.settings.name = name.clone();
        self.settings.remember_room(&code);
        self.settings.save();

        let clock = self.clock;
        let player: Rc<dyn Player> = self.player.clone();
        let mut party = Party::new(player, &name, &code, Rc::new(move || clock.elapsed().as_secs_f64()));
        party.password = self.settings.password.clone();
        party.pause_when_someone_leaves = self.settings.pause_on_leave;
        party.show_messages = self.settings.player_messages;
        party.set_share(self.my_share());
        self.party = Some(party);
        self.server = format!("{host}:{port}");
        self.security = "Connecting\u{2026}".into();
        self.connecting = "Connecting\u{2026}";
        self.everyone_was_ready = false;
        self.player_seen = false;
        self.connection_number += 1;
        let (number, proxy) = (self.connection_number, self.proxy.clone());
        self.connection = Some(Connection::open(host, port, !self.settings.password.is_empty(), move |event| { let _ = proxy.send_event(Event::Net(number, event)); }));
        self.show();   // the page needs the party before it can go there
        self.tell(json!({ "type": "joined" }));
    }

    fn leave(&mut self, reason: &str) {
        if self.party.take().is_none() {
            return;
        }
        self.connection = None;
        self.connection_number += 1;
        self.countdown = None;
        self.link = None;
        self.hashing.store(CANCEL, Relaxed);
        if self.mini.is_some() && !self.player.has_file() {
            self.toggle_mini();
        }
        self.player.set_speed(1.0);
        self.refresh_player();
        self.keep_progress();
        self.tell(json!({ "type": "left", "reason": reason }));
        self.send_history();
    }

    fn net_event(&mut self, event: NetEvent) {
        let Some(party) = &mut self.party else { return };
        match event {
            NetEvent::Open { encrypted } => {
                self.security = if encrypted { "Encrypted" } else { "Not encrypted" }.into();
                party.send_hello();
            }
            NetEvent::Message(message) => {
                if let Err(reason) = party.receive(&message) {
                    return self.leave(&reason);
                }
                self.adopt_title();
            }
            NetEvent::Lost(problem) => {
                self.security = problem.split(" (os error").next().unwrap_or_default().into();
                self.connecting = "Reconnecting\u{2026}";
                party.disconnected();
            }
            NetEvent::Refused(reason) => self.leave(&reason),
        }
    }

    /// Sends and shows what the party wants, after anything that may have changed it.
    fn after_party(&mut self) {
        let Some(party) = &mut self.party else { return };
        let (out, events) = (std::mem::take(&mut party.out), std::mem::take(&mut party.events));
        let me = party.name.clone();
        if let Some(connection) = &self.connection {
            out.iter().for_each(|message| connection.send(message));
        }
        for event in events {
            match event {
                PartyEvent::Activity(text) => self.tell(json!({ "type": "chat", "text": text })),
                PartyEvent::Chat { who, text } => {
                    if self.settings.chat_over_video && who != me {
                        self.player.show_message(&format!("{who}: {text}"));
                    }
                    self.tell(json!({ "type": "chat", "who": who, "text": text }));
                }
            }
        }
        self.check_everyone_ready();
    }

    fn toggle_ready(&mut self) {
        if let Some(party) = self.party.as_mut().filter(|p| p.connected) {
            party.set_ready(!party.is_ready);
        }
        self.after_party();
    }

    /// Counts down once each time everyone becomes ready, so pausing later does not start the video again.
    fn check_everyone_ready(&mut self) {
        let everyone = self.party.as_ref().is_some_and(|p| p.everyone_ready());
        let just_now = everyone && !std::mem::replace(&mut self.everyone_was_ready, everyone);
        if !everyone {
            self.countdown = None;
        } else if just_now && self.settings.auto_start && self.player.has_file() && self.player.paused() {
            self.countdown = Some((4, Instant::now()));
            self.count_down();
        }
    }

    fn count_down(&mut self) {
        let Some((left, at)) = self.countdown.filter(|(_, at)| *at <= Instant::now()) else { return };
        self.countdown = None;
        if !self.player.paused() {
            return;
        }
        if left > 1 {
            self.countdown = Some((left - 1, at + Duration::from_secs(1)));
            self.player.show_message(&format!("Everyone is ready. Starting in {}", left - 1));
        } else {
            self.player.set_paused(false);
        }
    }

    fn copy_invite(&self) {
        let Some(party) = &self.party else { return };
        self.toast(if !system::copy_text(&text::invite(&party.room, &self.server)) { "Another app is using the clipboard. Try again." }
            else if self.settings.password.is_empty() { "Invite copied. Paste it to your friends." }
            else { "Invite copied. Your friends also need the server password." });
    }

    // ---- player ----

    fn player_path(&self) -> Option<String> {
        let chosen = if self.settings.player == "vlc" { &self.settings.vlc_path } else { &self.settings.mpc_path };
        if Path::new(chosen).is_file() { Some(chosen.clone()) } else { player::find(&self.settings.player) }
    }

    fn start_player(&mut self) -> Result<(), String> {
        if self.player.running() || self.player.starting() {
            return Ok(());
        }
        let Some(path) = self.player_path() else {
            self.locate_player();
            return Err(format!("{} was not found. Choose its program file, or another player in Settings.", self.player.name()));
        };
        self.player.start(&path).map_err(|error| format!("{} did not start: {error}", self.player.name()))
    }

    fn locate_player(&self) {
        let name = if self.settings.player == "vlc" { "VLC" } else { "MPC-HC" };
        let dialog = rfd::FileDialog::new().set_title(format!("Where is {name}?")).add_filter(name, &["exe"]);
        self.ask(move || dialog.pick_file().map(Event::PlayerChosen));
    }

    /// Switches to the player chosen in the settings, but never in the middle of a party.
    fn refresh_player(&mut self) {
        if self.party.is_some() || self.player_kind == self.settings.player {
            return;
        }
        self.keep_progress();
        self.library.save();
        match make_player(&self.settings.player, self.player_number + 1, &self.proxy) {
            Ok(player) => {
                self.player = player;
                self.player_number += 1;
                self.player_kind = self.settings.player.clone();
                self.current = None;
                self.offer = None;
                self.send_history();
            }
            Err(error) => self.toast(&format!("The player could not be changed: {error}")),
        }
    }

    fn player_event(&mut self, event: PlayerEvent) {
        match event {
            PlayerEvent::FileOpened => self.file_opened(),
            PlayerEvent::FileClosed => {
                self.library.save();
                self.current = None;
                self.offer = None;
                self.link = None;
                self.hashing.store(CANCEL, Relaxed);
                if let Some(party) = &mut self.party {
                    party.file_closed();
                }
                self.send_history();
            }
            PlayerEvent::PlayStateChanged => {
                if let Some(party) = &mut self.party {
                    party.play_state_changed();
                }
                self.keep_progress();
                self.library.save();
            }
            PlayerEvent::Seeked(position) => if let Some(party) = &mut self.party { party.seeked(position) },
            PlayerEvent::ReachedEnd => {
                if let Some(party) = &mut self.party {
                    party.reached_end();
                }
                if let Some(key) = self.current {
                    self.library.progress(key, self.player.duration());
                    self.library.save();
                }
            }
            PlayerEvent::Closed => self.player_closed(),
        }
    }

    fn player_closed(&mut self) {
        self.player_seen = false;
        self.leave(&format!("{} was closed, so you left the party.", self.player.name()));
        if self.mini.is_some() {
            self.toggle_mini();
        }
    }

    fn file_opened(&mut self) {
        let (path, duration) = (self.player.path(), self.player.duration());
        let key = self.library.opened(&path, &self.player.title(), duration);
        self.current = Some(key);
        self.offer = None;
        self.link = None;
        self.last_progress = Instant::now();
        let resume = self.library.get(key).and_then(|e| e.resume());
        match self.start_at.take() {
            Some((wanted, position)) if wanted.eq_ignore_ascii_case(&path) => self.player.seek(position),
            _ => self.offer = resume.filter(|r| (r - self.player.position()).abs() > 10.0),
        }
        let share = self.my_share();
        if let Some(party) = &mut self.party {
            party.file_opened(share);
        }
        self.library.save();
        self.look_up();
        self.send_history();
    }

    fn open_video(&mut self, path: &str, at: Option<f64>) {
        if let Err(error) = self.start_player() {
            return self.toast(&error);
        }
        self.start_at = at.map(|at| (path.into(), at));
        self.player.open(path);
    }

    fn toggle_play(&mut self) {
        if self.player.has_file() {
            self.countdown = None;
            self.player.set_paused(!self.player.paused());
        }
    }

    fn seek(&mut self, position: f64) {
        if self.player.has_file() {
            self.offer = None;
            self.player.seek(position.clamp(0.0, self.player.duration()));
        }
    }

    // ---- history and titles ----

    fn change_history(&mut self, change: impl FnOnce(&mut Library)) {
        change(&mut self.library);
        // The open video needs an entry; start a new one if it was just removed.
        if let Some(key) = self.current && self.library.get(key).is_none() {
            self.current = Some(self.library.opened(&self.player.path(), &self.player.title(), self.player.duration()));
            self.update_share();
        }
        self.library.save();
        self.send_history();
    }

    fn keep_progress(&mut self) {
        if let Some(key) = self.current && self.player.has_file() {
            let position = self.player.position();
            self.library.progress(key, position);
            self.last_progress = Instant::now();
        }
    }

    fn set_title(&mut self, key: u32, id: Option<String>, at: u64) {
        let card = id.as_ref().and_then(|id| self.cards.get(id).cloned().flatten());
        self.library.set_title(key, id.clone(), at, card);
        self.library.save();
        if let Some(id) = id {
            self.request_card(&id);
        }
        self.update_share();
        self.send_history();
    }

    /// Finds the title of the open video.
    fn look_up(&mut self) {
        let Some(entry) = self.current.and_then(|key| self.library.get(key)) else { return };
        if !self.settings.online_info || entry.no_info {
            return;
        }
        if let Some(id) = entry.id.clone() {
            return self.request_card(&id);
        }
        let (key, guess, proxy) = (entry.key, movies::guess(&file_title(&entry.path)), self.proxy.clone());
        if guess.sure && !guess.title.is_empty() {
            thread::spawn(move || if let Some(id) = movies::search(&guess.title).ok().and_then(|found| movies::pick(&guess, &found)) {
                let _ = proxy.send_event(Event::Guessed(key, id));
            });
        }
    }

    fn request_card(&mut self, id: &str) {
        if !self.settings.online_info || self.cards.contains_key(id) {
            return;
        }
        self.cards.insert(id.into(), None);
        let (id, proxy) = (id.to_string(), self.proxy.clone());
        thread::spawn(move || {
            let card = movies::details(&cache_folder().join("titles"), &id).ok();
            let _ = proxy.send_event(Event::Card(id, card));
        });
    }

    /// Takes over a title a friend chose, if their video is the same length as mine.
    fn adopt_title(&mut self) {
        let Some(party) = self.party.as_ref().filter(|_| self.settings.online_info) else { return };
        let Some(Share { id: Some(id), at, .. }) = party.title().cloned() else { return };
        let Some(entry) = self.current.and_then(|key| self.library.get(key)) else { return self.request_card(&id) };
        let (key, newer) = (entry.key, !entry.no_info && (at, Some(&id)) > (entry.at, entry.id.as_ref()));
        let length = self.player.duration();
        let same_video = party.members.values().any(|m| m.share.id.as_ref() == Some(&id) && m.file.is_some_and(|other| (other - length).abs() < length * 0.1));
        if newer && same_video {
            self.set_title(key, Some(id), at);
        }
    }

    // ---- download links ----

    fn my_share(&mut self) -> Share {
        let link = self.link.clone();
        let online = self.settings.online_info;
        match self.current.and_then(|key| self.library.get(key)) { Some(entry) => Share { id: entry.id.clone().filter(|_| online), at: entry.at, link }, None => Share::default() }
    }

    fn update_share(&mut self) {
        let share = self.my_share();
        if let Some(party) = &mut self.party {
            party.set_share(share);
        }
    }

    fn share(&mut self, url: &str) {
        let refuse = |app: &App, text: &str| app.tell(json!({ "type": "link", "error": text }));
        let Some(entry) = self.current.and_then(|key| self.library.get(key)) else { return refuse(self, "Open the video first.") };
        let (key, size, url) = (entry.key, entry.size, url.to_string());
        let name = Path::new(&entry.path).file_name().and_then(|n| download::clean_name(&n.to_string_lossy()));
        if !download::valid_url(&url) {
            return refuse(self, "That is not a link. It should start with https://.");
        }
        let Some(name) = name.filter(|_| size > 0) else { return refuse(self, "This file cannot be shared this way.") };
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let result = match download::probe(&url) {
                Ok((Some(found), _)) if found != size => Err("The file at this link has a different size than the one you have open.".into()),
                Ok(_) => Ok(Link { url, name, size, sha256: None }),
                Err(error) => Err(error),
            };
            let _ = proxy.send_event(Event::LinkChecked(key, result));
        });
    }

    fn link_checked(&mut self, key: u32, result: Result<Link, String>) {
        let error = result.as_ref().err().cloned();
        if let Ok(link) = result && self.party.is_some() {
            self.link = Some(link);
            self.update_share();
            self.hashing = Arc::default();
            let (path, control, proxy) = (PathBuf::from(self.player.path()), self.hashing.clone(), self.proxy.clone());
            thread::spawn(move || if let Ok(Some(hash)) = download::hash(&path, &control) { let _ = proxy.send_event(Event::Hashed(key, Some(hash))); });
        }
        self.tell(json!({ "type": "link", "error": error }));
    }

    fn start_download(&mut self, link: Link, folder: PathBuf) {
        self.transfers += 1;
        let number = self.transfers;
        let control = Arc::new(AtomicU8::new(RUN));
        self.transfer = Some(Transfer { number, link: link.clone(), folder: folder.clone(), control: control.clone(), state: "running", done: 0, error: String::new(), file: PathBuf::new() });
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let last = Cell::new(None::<Instant>);
            let result = download::run(&link, &folder, &control, |done, checking| {
                if checking || last.get().is_none_or(|at| at.elapsed() > Duration::from_millis(250)) {
                    last.set(Some(Instant::now()));
                    let _ = proxy.send_event(Event::Progress(number, done, checking));
                }
            });
            let _ = proxy.send_event(Event::Downloaded(number, result));
        });
    }

    fn stop_download(&mut self, how: u8) {
        let Some(t) = &mut self.transfer else { return };
        let paused = t.state == "paused";
        t.control.store(how, Relaxed);
        t.state = "paused";
        if how == CANCEL {
            if paused {
                // Nothing is running that could clean up: do it with a run that stops at once.
                let (link, folder, control) = (t.link.clone(), t.folder.clone(), t.control.clone());
                thread::spawn(move || download::run(&link, &folder, &control, |_, _| {}));
            }
            self.transfer = None;
        }
    }

    // ---- window ----

    pub fn tick(&mut self) {
        self.count_down();
        let running = self.player.running();
        if self.player_seen && !running {
            self.player_closed();   // it crashed, so it could not say goodbye
        }
        self.player_seen = running;
        if !self.player.paused() && self.last_progress.elapsed() > Duration::from_secs(1) {
            self.keep_progress();
        }
        if self.last_save.elapsed() > Duration::from_secs(15) {
            self.last_save = Instant::now();
            if self.current.is_some() && !self.player.paused() {
                self.library.save();
            }
        }
        self.after_party();
        if self.player.has_file() && self.window.is_visible() {
            let party = self.party.as_ref();
            self.tell(json!({
                "type": "time", "position": self.player.position(), "party": party.map(|p| p.position()),
                "drift": party.filter(|p| p.synced && !self.player.paused()).map(|p| p.last_drift_ms.round()),
                "delay": party.filter(|p| !p.rtt_history.is_empty()).map(|p| p.rtt_ms().round()), "delays": party.map(|p| &p.rtt_history),
            }));
        }
    }

    fn tell(&self, message: Value) {
        if self.loaded {
            let _ = self.webview.evaluate_script(&format!("receive({message})"));
        }
    }

    fn toast(&self, text: &str) { self.tell(json!({ "type": "toast", "text": text })); }

    /// With online info turned off, saved cards must not load their pictures either.
    fn card(&self, card: Option<&Card>) -> Option<Card> {
        let mut card = card?.clone();
        if !self.settings.online_info {
            (card.poster, card.background) = (String::new(), String::new());
        }
        Some(card)
    }

    fn send_history(&self) {
        let entries: Vec<Value> = self.library.entries.iter().filter(|e| !e.private).take(200).map(|e| json!({
            "key": e.key, "title": shown_title(e), "duration": e.duration, "resume": e.resume(), "watched": e.watched, "last": e.last, "card": self.card(e.card.as_ref()),
        })).collect();
        self.tell(json!({ "type": "history", "entries": entries }));
    }

    /// Sends the page its new state, if anything changed.
    pub fn show(&mut self) {
        if !self.loaded {
            return;
        }
        let video = self.player.has_file().then_some(self.current).flatten().and_then(|key| self.library.get(key)).cloned();
        let state = json!({
            "type": "state", "version": env!("CARGO_PKG_VERSION"), "theme": if self.dark() { "dark" } else { "light" },
            "fullscreen": self.window.fullscreen().is_some(), "mini": self.mini.is_some(), "paused": self.player.paused(),
            "settings": {
                "name": self.settings.name, "server": self.settings.server, "hasPassword": !self.settings.password.is_empty(), "theme": self.settings.theme,
                "player": self.settings.player, "playerPath": self.player_path(), "flags": self.settings.flags(), "rooms": self.settings.rooms,
            },
            "video": video.map(|entry| {
                let guess = movies::guess(&file_title(&entry.path));
                let leading = self.party.as_ref().is_none_or(|p| p.members.iter().all(|(name, m)| *name == p.name || m.file.is_none()));
                json!({
                    "entry": entry.key, "title": shown_title(&entry), "duration": self.player.duration(), "card": self.card(entry.card.as_ref()), "hidden": entry.no_info, "guess": guess.title, "episode": guess.episode,
                    "offer": self.offer.filter(|_| leading),
                    "share": self.link.as_ref().map(|l| json!({ "name": l.name, "size": l.size, "site": download::site(&l.url), "checked": l.sha256.is_some() })),
                })
            }),
            "party": self.party.as_ref().map(|party| self.party_state(party)),
            "download": self.transfer.as_ref().map(|t| json!({
                "name": t.link.name, "size": t.link.size, "done": t.done, "state": t.state, "error": t.error, "checked": t.link.sha256.is_some(),
                "video": t.file.extension().is_some_and(|e| VIDEOS.contains(&e.to_string_lossy().as_ref())),
            })),
        });
        let text = state.to_string();
        if text != self.shown {
            self.tell(state);
            self.shown = text;
        }
    }

    fn party_state(&self, party: &Party) -> Value {
        let playing = self.player.has_file();
        let in_sync = party.synced && !party.slowed && party.last_drift_ms.abs() <= 150.0;
        let (status, tone) = if !party.connected { (self.connecting, if self.connecting.starts_with('R') { "warn" } else { "" }) }
            else if !playing { ("Connected", "") } else if in_sync { ("In sync", "sync") } else { ("Catching up", "warn") };
        let mut people: Vec<_> = party.members.iter().collect();
        people.sort_by_key(|(name, _)| **name != party.name);
        json!({
            "code": party.room, "server": self.server, "security": self.security, "status": status, "tone": tone, "connected": party.connected,
            "ready": party.is_ready, "offset": party.offset(), "countdown": self.countdown.map(|(left, _)| left),
            "card": party.title().and_then(|s| s.id.as_ref()).and_then(|id| self.card(self.cards.get(id)?.as_ref())),
            "people": people.iter().map(|(name, m)| {
                let different = playing && m.file.is_some_and(|length| (length - self.player.duration()).abs() > 2.5);
                json!({
                    "name": name, "me": **name == party.name, "initial": name.chars().next().map(|c| c.to_uppercase().to_string()), "ready": m.ready == Some(true), "different": different,
                    "detail": match (m.file, m.ready) {
                        (None, _) => "No video open".into(),
                        (Some(length), _) if different => format!("Different length: {}", text::format_time(length)),
                        (_, Some(true)) => "Ready".into(),
                        (_, Some(false)) => "Not ready".into(),
                        _ => "Video open".to_string(),
                    },
                    "link": m.share.link.as_ref().map(|l| json!({ "url": l.url, "name": l.name, "size": l.size, "site": download::site(&l.url), "secure": l.url.to_ascii_lowercase().starts_with("https:"), "checked": l.sha256.is_some() })),
                })
            }).collect::<Vec<_>>(),
        })
    }

    fn dark(&self) -> bool { match self.settings.theme.as_str() { "light" => false, "dark" => true, _ => self.window.theme() == Theme::Dark } }

    pub fn apply_theme(&self) {
        let wanted = match self.settings.theme.as_str() { "light" => Some(Theme::Light), "dark" => Some(Theme::Dark), _ => None };
        self.window.set_theme(wanted);
        let colour = if self.dark() { 0x1b1918 } else { 0xf4f3f3 };
        system::colour_title(self.window.hwnd(), colour);
        let [_, b, g, r] = u32::to_be_bytes(colour);
        let _ = self.webview.set_background_color((r, g, b, 255));
    }

    fn toggle_mini(&mut self) {
        if let Some((position, size, maximized)) = self.mini.take() {
            self.window.set_decorations(true);
            self.window.set_resizable(true);
            self.window.set_min_inner_size(Some(MIN_SIZE));
            self.window.set_inner_size(size);
            self.window.set_outer_position(position);
            self.window.set_maximized(maximized);
            self.window.set_always_on_top(self.settings.topmost);
        } else if self.player.has_file() {
            self.window.set_fullscreen(None);
            self.settings.fullscreen = false;
            let maximized = self.window.is_maximized();
            self.window.set_maximized(false);
            let position = self.window.outer_position().unwrap_or_default();
            self.mini = Some((position, self.window.inner_size(), maximized));
            self.window.set_min_inner_size(None::<LogicalSize<u32>>);
            self.window.set_resizable(false);
            self.window.set_decorations(false);
            self.window.set_inner_size(LogicalSize::new(440, 52));
            self.window.set_always_on_top(true);
        }
    }

    fn restore(&mut self) {
        if self.mini.is_some() {
            self.toggle_mini();
        }
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.set_focus();
        self.shown.clear();
    }

    pub fn resized(&self) {
        if self.settings.tray && self.window.is_minimized() {
            self.window.set_visible(false);
        }
    }

    pub fn close(&mut self) {
        if self.mini.is_some() {
            self.toggle_mini();
        } else if self.settings.tray {
            self.window.set_visible(false);
        } else {
            self.quit();
        }
    }

    fn quit(&mut self) {
        self.keep_progress();
        self.connection = None;
        self.quitting = true;
    }

    pub fn save(&self) { self.library.save(); }
}

/// "Sintel" instead of "Sintel.2010.1080p.BluRay.x264".
fn shown_title(entry: &Entry) -> String {
    let guess = movies::guess(&file_title(&entry.path));
    if entry.title != file_title(&entry.path) || !guess.sure || guess.title.is_empty() {
        return entry.title.clone();
    }
    match guess.episode { Some((season, number)) => format!("{} S{season} E{number}", guess.title), None => guess.title }
}

fn make_player(kind: &str, number: u32, proxy: &EventLoopProxy<Event>) -> windows::core::Result<Rc<dyn player::App>> {
    let proxy = proxy.clone();
    let notify = move |event| { let _ = proxy.send_event(Event::Player(number, event)); };
    Ok(if kind == "vlc" { Rc::new(Vlc::new(cache_folder().join("vlc"), notify)) } else { Rc::new(Mpc::new(notify)?) })
}
