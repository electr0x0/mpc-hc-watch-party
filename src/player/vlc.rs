//! Drives VLC 3 through its web interface, which only listens on this PC and wants a random password.

use super::{App, Player, PlayerEvent};
use crate::{library::file_title, settings::base64, text::new_code};
use serde::Deserialize;
use std::collections::VecDeque;
use std::process::{Child, Command};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use std::{fs, io, net::TcpListener, path::PathBuf, thread};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, SetForegroundWindow};
use windows::core::BOOL;

type Notify = Arc<dyn Fn(PlayerEvent) + Send + Sync>;

#[derive(Deserialize, Debug, Clone)]
struct Status { state: String, time: f64, length: f64, uri: String }

struct State {
    running: bool,
    has_file: bool,
    paused: bool,
    duration: f64,
    rate: f64,
    uri: String,
    clock: Clock,
    /// Commands on their way: an answer from before them is outdated.
    pending: u32,
    /// A seek that VLC may not have carried out yet, and until when that is normal.
    seeking: Option<(f64, Instant)>,
    /// The same for pausing and playing.
    switching: Option<Instant>,
}

/// VLC updates its position four times a second. This works out the position in between.
struct Clock { position: f64, at: Instant, last: f64, offsets: VecDeque<f64>, start: Instant }

impl Clock {
    fn new(now: Instant) -> Clock { Clock { position: 0.0, at: now, last: -1.0, offsets: VecDeque::new(), start: now } }

    fn set(&mut self, position: f64, now: Instant) {
        self.position = position;
        self.at = now;
        self.last = position;
        self.offsets.clear();
    }

    fn read(&self, now: Instant, rate: f64) -> f64 { self.position + (now - self.at).as_secs_f64() * rate }

    /// A new value is seen some time after it was true, never before. So of the last few, the furthest ahead is the best.
    fn see(&mut self, position: f64, now: Instant, rate: f64) {
        if position == self.last {
            return;
        }
        self.last = position;
        let elapsed = (now - self.start).as_secs_f64() * rate;
        self.offsets.push_back(position - elapsed);
        if self.offsets.len() > 8 {
            self.offsets.pop_front();
        }
        self.position = elapsed + self.offsets.iter().copied().fold(f64::MIN, f64::max);
        self.at = now;
    }
}

pub struct Vlc {
    state: Arc<Mutex<State>>,
    notify: Notify,
    commands: Mutex<Option<Sender<String>>>,
    process: Mutex<Option<u32>>,
    open_when_started: Mutex<Option<String>>,
    page: PathBuf,
}

pub fn find() -> Option<String> { super::installed(&[HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER], "Software\\VideoLAN\\VLC", "", "VideoLAN\\VLC\\vlc.exe") }

impl Vlc {
    /// folder: where to put the page VLC serves.
    pub fn new(folder: PathBuf, notify: impl Fn(PlayerEvent) + Send + Sync + 'static) -> Vlc {
        Vlc { state: Arc::new(Mutex::new(State::new(false))), notify: Arc::new(notify), commands: Mutex::default(), process: Mutex::default(), open_when_started: Mutex::default(), page: folder }
    }

    fn lock(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap() }

    fn send(&self, state: &mut State, command: String) {
        if let Some(commands) = &*self.commands.lock().unwrap() && commands.send(command).is_ok() {
            state.pending += 1;
        }
    }
}

impl Player for Vlc {
    fn has_file(&self) -> bool { self.lock().has_file }
    fn paused(&self) -> bool { self.lock().paused }
    fn duration(&self) -> f64 { self.lock().duration }
    fn position(&self) -> f64 { self.lock().position(Instant::now()) }

    fn set_paused(&self, paused: bool) {
        let mut state = self.lock();
        if !state.has_file || state.paused == paused {
            return;
        }
        let now = Instant::now();
        let position = state.position(now);
        state.clock.set(position, now);
        state.paused = paused;
        state.switching = Some(now + Duration::from_millis(1500));
        self.send(&mut state, format!("pause={}", paused as u8));
        (self.notify)(PlayerEvent::PlayStateChanged);
    }

    fn seek(&self, seconds: f64) {
        let mut state = self.lock();
        if !state.has_file {
            return;
        }
        let now = Instant::now();
        state.clock.set(seconds, now);
        state.seeking = Some((seconds, now + Duration::from_secs(3)));
        self.send(&mut state, format!("time={seconds:.3}"));
        (self.notify)(PlayerEvent::Seeked(seconds));
    }

    fn set_speed(&self, rate: f64) {
        let mut state = self.lock();
        let now = Instant::now();
        let position = state.position(now);
        state.clock.set(position, now);
        state.rate = rate;
        self.send(&mut state, format!("rate={rate}"));
    }

    fn show_message(&self, text: &str) { self.send(&mut self.lock(), format!("say={}", encode(text))); }
}

impl App for Vlc {
    fn name(&self) -> &'static str { "VLC" }

    fn start(&self, exe: &str) -> io::Result<()> {
        fs::create_dir_all(&self.page)?;
        fs::write(self.page.join("status.json"), include_str!("vlc.lua"))?;
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let password = new_code();
        // qt-continue: VLC's own offer to resume would move the whole party. This app has one that does not.
        let process = Command::new(exe).args(["--extraintf=http", "--http-host=127.0.0.1", "--no-one-instance", "--play-and-pause", "--qt-continue=0"])
            .args([format!("--http-port={port}"), format!("--http-password={password}"), format!("--http-src={}", self.page.display())]).spawn()?;
        *self.process.lock().unwrap() = Some(process.id());
        let (sender, receiver) = channel();
        *self.commands.lock().unwrap() = Some(sender);
        *self.lock() = State::new(true);
        if let Some(path) = self.open_when_started.lock().unwrap().take() {
            self.open(&path);
        }
        let (state, notify) = (self.state.clone(), self.notify.clone());
        let auth = format!("Basic {}", base64(format!(":{password}").as_bytes()));
        thread::spawn(move || watch(process, &format!("http://127.0.0.1:{port}/status.json"), &auth, &state, &receiver, &notify));
        Ok(())
    }

    fn running(&self) -> bool { self.lock().running }
    fn starting(&self) -> bool { false }

    fn open(&self, path: &str) {
        let mut state = self.lock();
        if state.running { self.send(&mut state, format!("open={}", encode(&to_uri(path)))) } else { *self.open_when_started.lock().unwrap() = Some(path.into()) }
    }

    fn focus(&self) {
        unsafe extern "system" fn check(window: HWND, wanted: LPARAM) -> BOOL {
            unsafe {
                let mut process = 0;
                GetWindowThreadProcessId(window, Some(&mut process));
                if process as isize == wanted.0 && IsWindowVisible(window).as_bool() && GetWindowTextLengthW(window) > 0 {
                    let _ = SetForegroundWindow(window);
                    return false.into();
                }
                true.into()
            }
        }
        if let Some(process) = *self.process.lock().unwrap() {
            unsafe { let _ = EnumWindows(Some(check), LPARAM(process as isize)); }
        }
    }

    fn path(&self) -> String { from_uri(&self.lock().uri) }
    fn title(&self) -> String { file_title(&self.path()) }
}

/// Asks VLC how it is doing until it closes.
fn watch(mut process: Child, page: &str, auth: &str, state: &Mutex<State>, commands: &Receiver<String>, notify: &Notify) {
    let agent = crate::download::agent(Some(5));
    let mut waiting: VecDeque<String> = VecDeque::new();
    loop {
        waiting.extend(commands.try_iter());
        let command = waiting.front();
        let url = match command { Some(command) => format!("{page}?{command}"), None => page.into() };
        let answer = agent.get(url).header("Authorization", auth).call().ok().filter(|a| a.status() == 200).and_then(|mut a| a.body_mut().read_to_string().ok());
        let status = answer.and_then(|text| serde_json::from_str::<Status>(&text).ok());
        let now = Instant::now();
        let mut wait = 250;
        if let Some(status) = status {
            let mut state = state.lock().unwrap();
            if waiting.pop_front().is_some() {
                state.pending = state.pending.saturating_sub(1);
            }
            let events = if state.pending == 0 { state.see(&status, now) } else { vec![] };
            wait = if !waiting.is_empty() { 0 } else if state.paused { 80 } else { 35 };
            drop(state);
            events.into_iter().for_each(|event| notify(event));
        }
        if !matches!(process.try_wait(), Ok(None)) {
            break;
        }
        thread::sleep(Duration::from_millis(wait));
    }
    let mut state = state.lock().unwrap();
    state.running = false;
    let had_file = std::mem::take(&mut state.has_file);
    drop(state);
    if had_file {
        notify(PlayerEvent::FileClosed);
    }
    notify(PlayerEvent::Closed);
}

impl State {
    fn new(running: bool) -> State {
        State { running, has_file: false, paused: true, duration: 0.0, rate: 1.0, uri: String::new(), clock: Clock::new(Instant::now()), pending: 0, seeking: None, switching: None }
    }

    fn position(&self, now: Instant) -> f64 {
        let position = if self.paused { self.clock.position } else { self.clock.read(now, self.rate) };
        position.clamp(0.0, self.duration.max(0.0))
    }

    /// While paused VLC keeps repeating its last update, which is up to half a second older than the picture it stopped at.
    fn stopped_at(&self, reported: f64, now: Instant) -> f64 {
        let position = self.position(now);
        if (0.0..0.5).contains(&(position - reported)) { position } else { reported }
    }

    /// Takes in what VLC says, and returns what the person did there.
    fn see(&mut self, status: &Status, now: Instant) -> Vec<PlayerEvent> {
        let mut events = vec![];
        if status.state == "stopped" || status.time < 0.0 || status.length <= 0.0 || status.uri != self.uri {
            if std::mem::take(&mut self.has_file) {
                events.push(PlayerEvent::FileClosed);
            }
            if status.state == "stopped" || status.time < 0.0 || status.length <= 0.0 {
                self.uri.clear();
                return events;
            }
        }
        let paused = status.state == "paused";
        self.duration = status.length;
        if !self.has_file {
            self.has_file = true;
            self.uri = status.uri.clone();
            self.paused = paused;
            self.rate = 1.0;
            self.clock.set(status.time, now);
            (self.seeking, self.switching) = (None, None);
            events.push(PlayerEvent::FileOpened);
            return events;
        }

        if paused == self.paused {
            self.switching = None;
        } else if self.switching.is_none_or(|until| now > until) {
            let position = if paused { self.stopped_at(status.time, now) } else { self.position(now) };
            self.clock.set(position, now);
            self.paused = paused;
            self.switching = None;
            if paused && status.time > self.duration - 1.0 {
                events.push(PlayerEvent::ReachedEnd);
            }
            events.push(PlayerEvent::PlayStateChanged);
        }

        if let Some((target, until)) = self.seeking {
            let arrived = (status.time - target).abs() < 1.5;
            if !arrived && now < until {
                return events;
            }
            if status.time != target && arrived || now >= until {
                self.seeking = None;
            } else {
                return events;
            }
        }
        if (status.time - self.position(now)).abs() > 1.0 && status.time != self.clock.last {
            self.clock.set(status.time, now);
            events.push(PlayerEvent::Seeked(status.time));
        } else if self.paused {
            self.clock.position = self.stopped_at(status.time, now);
            self.clock.last = status.time;
        } else {
            self.clock.see(status.time, now, self.rate);
        }
        events
    }
}

fn encode(text: &str) -> String { text.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

fn to_uri(path: &str) -> String {
    let path: String = path.replace('\\', "/").bytes().map(|b| if b.is_ascii_alphanumeric() || b"/:-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    if path.starts_with("//") { format!("file:{path}") } else { format!("file:///{path}") }
}

fn from_uri(uri: &str) -> String {
    // The page encodes the address once more.
    let uri = decode(uri);
    let Some(path) = uri.strip_prefix("file://") else { return String::new() };
    let path = decode(path).replace('/', "\\");
    match path.strip_prefix('\\') { Some(local) if local.contains(':') => local.into(), _ => format!("\\\\{path}") }
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten().and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for path in ["C:\\Films\\A & B 100% (é) #1.mkv", "\\\\server\\share\\x.mkv"] {
            assert_eq!(from_uri(&encode(&to_uri(path))), path);
        }
        assert_eq!(from_uri("http%3A%2F%2Fa"), "");
    }

    #[test]
    fn position_between_updates() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut state = State::new(true);
        let status = |state: &str, time: f64| Status { state: state.into(), time, length: 7000.0, uri: "a".into() };
        assert_eq!(state.see(&status("playing", 0.0), at(0)), [PlayerEvent::FileOpened]);
        // The true position is t; VLC updates it every 250 ms and we look every 35 ms.
        for ms in (0..4000).step_by(35) {
            assert_eq!(state.see(&status("playing", (ms / 250) as f64 * 0.25), at(ms)), [], "nobody did anything");
            if ms > 2000 {
                assert!((state.position(at(ms)) - ms as f64 / 1000.0).abs() < 0.04, "{ms}: {}", state.position(at(ms)));
            }
        }
        assert_eq!(state.see(&status("playing", 900.0), at(4000)), [PlayerEvent::Seeked(900.0)], "the person jumped");
        assert_eq!(state.see(&status("paused", 900.2), at(4200)), [PlayerEvent::PlayStateChanged]);
        assert_eq!(state.position(at(9000)), 900.2);
        state.see(&status("paused", 900.0), at(9010));
        assert_eq!(state.position(at(9010)), 900.2, "an older update does not move the paused picture back");

        // Our own jump: VLC first repeats the old position, which must not count as the person jumping back.
        state.clock.set(100.0, at(9000));
        state.seeking = Some((100.0, at(12000)));
        assert_eq!(state.see(&status("paused", 900.2), at(9050)), []);
        assert_eq!(state.see(&status("paused", 100.0), at(9100)), []);
        assert_eq!(state.position(at(9100)), 100.0);
        state.see(&status("playing", 100.0), at(9200));
        state.seeking = None;
        state.clock.set(6999.8, at(9300));
        assert_eq!(state.see(&status("paused", 6999.9), at(9400)), [PlayerEvent::ReachedEnd, PlayerEvent::PlayStateChanged]);
        assert_eq!(state.see(&status("stopped", -1.0), at(9500)), [PlayerEvent::FileClosed]);
    }
}
