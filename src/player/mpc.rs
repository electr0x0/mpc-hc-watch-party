//! Drives MPC-HC through its remote-control API: https://github.com/clsid2/mpc-hc/blob/develop/src/mpc-hc/MpcApi.h

use super::{App, Player, PlayerEvent};
use crate::library::file_title;
use std::cell::{Cell, RefCell};
use std::process::{Child, Command};
use std::rc::Rc;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const CONNECT: u32 = 0x5000_0000;
const LOAD_STATE: u32 = 0x5000_0001;
const PLAY_MODE: u32 = 0x5000_0002;
const NOW_PLAYING: u32 = 0x5000_0003;
const CURRENT_POSITION: u32 = 0x5000_0007;
const NOTIFY_SEEK: u32 = 0x5000_0008;
const END_OF_STREAM: u32 = 0x5000_0009;
const DISCONNECT: u32 = 0x5000_000B;
const OPEN_FILE: u32 = 0xA000_0000;
const PLAY: u32 = 0xA000_0004;
const PAUSE: u32 = 0xA000_0005;
const SET_POSITION: u32 = 0xA000_2000;
const GET_CURRENT_POSITION: u32 = 0xA000_3004;
const SET_RATE: u32 = 0xA000_4008;
const OSD_MESSAGE: u32 = 0xA000_5000;

#[repr(C)]
struct OsdData { corner: i32, milliseconds: i32, text: [u16; 128] }

/// Shared with the window MPC-HC sends its messages to. Those can arrive in the middle of any call to MPC-HC,
/// so what happened is only noted here, and handled later from the event loop.
struct State {
    window: Cell<HWND>,
    mpc: Cell<HWND>,
    has_file: Cell<bool>,
    paused: Cell<bool>,
    duration: Cell<f64>,
    position: Cell<f64>,
    title: RefCell<String>,
    path: RefCell<String>,
    open_when_connected: RefCell<Option<String>>,
    notify: Box<dyn Fn(PlayerEvent)>,
}

pub struct Mpc { state: Rc<State>, process: RefCell<Option<Child>> }

pub fn find() -> Option<String> { super::installed(&[HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE], "Software\\MPC-HC\\MPC-HC", "ExePath", "MPC-HC\\mpc-hc64.exe") }

impl Mpc {
    pub fn new(notify: impl Fn(PlayerEvent) + 'static) -> windows::core::Result<Mpc> {
        let state = Rc::new(State {
            window: Cell::default(), mpc: Cell::default(), has_file: Cell::new(false), paused: Cell::new(false), duration: Cell::new(0.0),
            position: Cell::new(0.0), title: RefCell::default(), path: RefCell::default(), open_when_connected: RefCell::default(), notify: Box::new(notify),
        });
        unsafe {
            let instance = HINSTANCE::from(GetModuleHandleW(None)?);
            let class = WNDCLASSW { lpfnWndProc: Some(receive), hInstance: instance, lpszClassName: w!("WatchPartyMpc"), ..Default::default() };
            RegisterClassW(&class);   // fails harmlessly when it already exists
            let window = CreateWindowExW(WINDOW_EX_STYLE(0), class.lpszClassName, w!("Watch Party"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(instance), None)?;
            state.window.set(window);
            SetWindowLongPtrW(window, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
        }
        Ok(Mpc { state, process: RefCell::default() })
    }

    fn send_text(&self, command: u32, text: &str) {
        let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
        self.send(command, text.as_ptr().cast(), text.len() * 2);
    }

    fn send(&self, command: u32, data: *const std::ffi::c_void, size: usize) {
        if !self.running() {
            return;
        }
        let copy = COPYDATASTRUCT { dwData: command as usize, cbData: size as u32, lpData: data.cast_mut() };
        let mut result = 0;
        unsafe {
            SendMessageTimeoutW(self.state.mpc.get(), WM_COPYDATA, WPARAM(self.state.window.get().0 as usize), LPARAM(&raw const copy as isize), SMTO_ABORTIFHUNG, 2000, Some(&mut result));
        }
    }
}

impl Drop for Mpc {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.state.window.get(), GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.state.window.get());
        }
    }
}

impl Player for Mpc {
    fn has_file(&self) -> bool { self.running() && self.state.has_file.get() }
    fn paused(&self) -> bool { self.state.paused.get() }
    fn duration(&self) -> f64 { self.state.duration.get() }
    fn position(&self) -> f64 {
        self.send_text(GET_CURRENT_POSITION, "");   // MPC-HC answers before this returns
        self.state.position.get()
    }
    fn set_paused(&self, paused: bool) { self.send_text(if paused { PAUSE } else { PLAY }, ""); }
    fn seek(&self, seconds: f64) { self.send_text(SET_POSITION, &format!("{seconds:.3}")); }
    fn set_speed(&self, rate: f64) { self.send_text(SET_RATE, &rate.to_string()); }

    fn show_message(&self, text: &str) {
        let mut osd = OsdData { corner: 1, milliseconds: 3000, text: [0; 128] };
        let short: String = text.chars().take(60).collect::<String>() + if text.chars().count() > 60 { "\u{2026}" } else { "" };
        for (to, from) in osd.text[..127].iter_mut().zip(short.encode_utf16()) {
            *to = from;
        }
        self.send(OSD_MESSAGE, (&raw const osd).cast(), size_of::<OsdData>());
    }
}

impl App for Mpc {
    fn name(&self) -> &'static str { "MPC-HC" }

    fn start(&self, exe: &str) -> std::io::Result<()> {
        // /new: without it an MPC-HC that is already open swallows the command line.
        let process = Command::new(exe).args(["/new", "/slave", &(self.state.window.get().0 as isize).to_string()]).spawn()?;
        *self.process.borrow_mut() = Some(process);
        Ok(())
    }

    fn running(&self) -> bool { unsafe { IsWindow(Some(self.state.mpc.get())).as_bool() } }
    fn starting(&self) -> bool { !self.running() && self.process.borrow_mut().as_mut().is_some_and(|p| matches!(p.try_wait(), Ok(None))) }

    fn open(&self, path: &str) {
        if self.running() { self.send_text(OPEN_FILE, path) } else { *self.state.open_when_connected.borrow_mut() = Some(path.into()) }
    }

    fn focus(&self) {
        unsafe { let _ = SetForegroundWindow(self.state.mpc.get()); }
    }
    fn path(&self) -> String { self.state.path.borrow().clone() }
    fn title(&self) -> String { self.state.title.borrow().clone() }
}

unsafe extern "system" fn receive(window: HWND, message: u32, sender: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *const State;
        if message == WM_TIMER && !state.is_null() {
            // Only now, because MPC-HC was still waiting for us when it connected.
            let _ = KillTimer(Some(window), 1);
            let path = (*state).open_when_connected.take();
            if let Some(path) = path {
                let text: Vec<u16> = path.encode_utf16().chain([0]).collect();
                let copy = COPYDATASTRUCT { dwData: OPEN_FILE as usize, cbData: text.len() as u32 * 2, lpData: text.as_ptr().cast_mut().cast() };
                SendMessageTimeoutW((*state).mpc.get(), WM_COPYDATA, WPARAM(window.0 as usize), LPARAM(&raw const copy as isize), SMTO_ABORTIFHUNG, 2000, None);
            }
            return LRESULT(0);
        }
        if message != WM_COPYDATA || state.is_null() {
            return DefWindowProcW(window, message, sender, data);
        }
        let copy = &*(data.0 as *const COPYDATASTRUCT);
        let text = if copy.lpData.is_null() { String::new() } else {
            // Copied byte by byte: nothing promises that the sender's text is aligned.
            let bytes = std::slice::from_raw_parts(copy.lpData as *const u8, copy.cbData as usize);
            let units: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|u| *u != 0).collect();
            String::from_utf16_lossy(&units)
        };
        (*state).receive(HWND(sender.0 as _), copy.dwData as u32, &text);
        LRESULT(1)
    }
}

impl State {
    fn receive(&self, from: HWND, command: u32, text: &str) {
        let running = unsafe { IsWindow(Some(self.mpc.get())).as_bool() };
        if command == CONNECT && !running {
            self.mpc.set(from);
            self.has_file.set(false);
            unsafe { SetTimer(Some(self.window.get()), 1, 1, None); }
        }
        if from != self.mpc.get() {
            return;
        }
        let number = || text.trim().parse::<f64>().ok().filter(|n| n.is_finite()).unwrap_or(0.0);
        match command {
            LOAD_STATE if text != "2" => self.close_file(),
            NOW_PLAYING => {   // title|author|description|path|duration, sent again when track details change
                let parts: Vec<&str> = text.split('|').collect();
                let [first, .., path, duration] = parts[..] else { return };
                self.duration.set(duration.trim().parse().ok().filter(|n: &f64| n.is_finite()).unwrap_or(0.0));
                *self.path.borrow_mut() = path.into();
                *self.title.borrow_mut() = if first.trim().is_empty() { file_title(path) } else { first.trim().into() };
                if !self.has_file.replace(true) {
                    (self.notify)(PlayerEvent::FileOpened);
                }
            }
            PLAY_MODE => {
                self.paused.set(text != "0");
                (self.notify)(PlayerEvent::PlayStateChanged);
            }
            CURRENT_POSITION => self.position.set(number()),
            NOTIFY_SEEK => {
                self.position.set(number());
                (self.notify)(PlayerEvent::Seeked(number()));
            }
            END_OF_STREAM => (self.notify)(PlayerEvent::ReachedEnd),
            DISCONNECT => {
                self.mpc.set(HWND::default());
                self.close_file();
                (self.notify)(PlayerEvent::Closed);
            }
            _ => {}
        }
    }

    fn close_file(&self) {
        if self.has_file.replace(false) {
            (self.notify)(PlayerEvent::FileClosed);
        }
    }
}
