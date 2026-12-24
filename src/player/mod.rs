//! Video players the app can drive.

pub mod mpc;
pub mod vlc;

use std::path::Path;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY, RegGetValueW};
use windows::core::HSTRING;

/// Methods take &self: a player answers while it is being asked, and keeps its own state.
pub trait Player {
    fn has_file(&self) -> bool;
    fn paused(&self) -> bool;
    fn duration(&self) -> f64;
    /// Seconds into the file.
    fn position(&self) -> f64;
    fn set_paused(&self, paused: bool);
    fn seek(&self, seconds: f64);
    fn set_speed(&self, rate: f64);
    /// Shows text over the video.
    fn show_message(&self, _text: &str) {}
}

/// What the app needs besides keeping in step.
pub trait App: Player {
    fn name(&self) -> &'static str;
    fn start(&self, exe: &str) -> std::io::Result<()>;
    fn running(&self) -> bool;
    /// Started, but not answering yet.
    fn starting(&self) -> bool;
    /// Opens a video now, or as soon as the player has started.
    fn open(&self, path: &str);
    fn focus(&self);
    /// Full path of the open file; may be empty.
    fn path(&self) -> String;
    fn title(&self) -> String;
}

/// What a player reports.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent { FileOpened, FileClosed, PlayStateChanged, Seeked(f64), ReachedEnd, Closed }

pub fn find(kind: &str) -> Option<String> { if kind == "vlc" { vlc::find() } else { mpc::find() } }

/// The first of these that exists: a registry value, or a path below Program Files.
fn installed(roots: &[HKEY], key: &str, value: &str, usual: &str) -> Option<String> {
    let mut found = vec![];
    for root in roots {
        for view in [RRF_SUBKEY_WOW6464KEY, RRF_SUBKEY_WOW6432KEY] {
            let mut text = [0u16; 1024];
            let mut size = size_of_val(&text) as u32;
            let result = unsafe { RegGetValueW(*root, &HSTRING::from(key), &HSTRING::from(value), RRF_RT_REG_SZ | view, None, Some(text.as_mut_ptr().cast()), Some(&mut size)) };
            if result == ERROR_SUCCESS {
                found.push(String::from_utf16_lossy(&text[..(size as usize / 2).saturating_sub(1)]));
            }
        }
    }
    found.extend(std::env::var("ProgramW6432").map(|folder| format!("{folder}\\{usual}")));
    found.into_iter().find(|path| Path::new(path).is_file())
}
