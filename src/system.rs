//! Small things only Windows can do.

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DwmSetWindowAttribute};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow};
use windows::core::{HSTRING, w};

/// None: a copy that uses the same settings is already running; it is brought to the front.
pub fn only_copy() -> Option<HANDLE> {
    // Backslashes have a meaning in names.
    let name = format!("WatchParty:{}", crate::settings::data_folder().to_string_lossy().to_lowercase().replace('\\', "/"));
    unsafe {
        let mutex = CreateMutexW(None, true, &HSTRING::from(name)).ok()?;
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return Some(mutex);
        }
        if let Ok(window) = FindWindowW(None, w!("Watch Party")) {
            let _ = ShowWindow(window, if IsIconic(window).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(window);
        }
        None
    }
}

pub fn copy_text(text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let done = (|| {
            EmptyClipboard().ok()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).ok()?;
            let target = GlobalLock(memory).cast::<u16>();
            if target.is_null() {
                return None;
            }
            target.copy_from_nonoverlapping(units.as_ptr(), units.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0))).ok()
        })();
        let _ = CloseClipboard();
        done.is_some()
    }
}

/// Windows 11: the title bar in the window's own colour (0xBBGGRR).
pub fn colour_title(window: isize, colour: u32) {
    unsafe {
        let _ = DwmSetWindowAttribute(HWND(window as _), DWMWA_CAPTION_COLOR, (&raw const colour).cast(), 4);
    }
}
