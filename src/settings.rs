//! What the app remembers on this PC. Never sent anywhere.

use std::{env, fs, io, path::{Path, PathBuf}};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData};

pub const DEFAULT_SERVER: &str = "syncplay.pl:8999";

/// Where settings and history live, under the app's first name so nobody loses them. WATCH_PARTY_HOME lets two copies run side by side for testing.
pub fn data_folder() -> PathBuf {
    match env::var_os("WATCH_PARTY_HOME") {
        Some(folder) => folder.into(),
        None => PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("mpc-hc-watch-party"),
    }
}

/// Things that can be made again: pictures and film details.
pub fn cache_folder() -> PathBuf {
    match env::var_os("WATCH_PARTY_HOME") {
        Some(folder) => PathBuf::from(folder).join("cache"),
        None => PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default()).join("mpc-hc-watch-party"),
    }
}

/// Never leaves a half-written file behind.
pub fn write_file(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

/// Declares the settings once: field, name in the file, default.
macro_rules! settings {
    ($($text:ident $text_key:literal $text_default:expr;)* - $($flag:ident $flag_key:literal $flag_default:literal;)*) => {
        #[derive(Clone)]
        pub struct Settings { path: PathBuf, pub password: String, pub rooms: Vec<String>, pub old_files: Vec<String>, $(pub $text: String,)* $(pub $flag: bool,)* }

        impl Settings {
            fn defaults(path: PathBuf) -> Self {
                Settings { path, password: String::new(), rooms: vec![], old_files: vec![], $($text: $text_default.into(),)* $($flag: $flag_default,)* }
            }

            fn set(&mut self, key: &str, value: &str) {
                match key {
                    $($text_key => self.$text = value.into(),)*
                    $($flag_key => self.$flag = value == "1",)*
                    "password" => self.password = unprotect(value).unwrap_or_default(),
                    "room" => self.rooms.push(value.into()),
                    "recentFile" => self.old_files.push(value.into()),
                    _ => {}
                }
            }

            /// Changes a switch by its name in the file.
            pub fn set_flag(&mut self, key: &str, on: bool) {
                match key { $($flag_key => self.$flag = on,)* _ => {} }
            }

            pub fn flags(&self) -> serde_json::Value { serde_json::json!({ $($flag_key: self.$flag,)* }) }

            fn lines(&self) -> Vec<String> {
                vec![$(format!("{}={}", $text_key, self.$text),)* $(format!("{}={}", $flag_key, self.$flag as u8),)*]
            }
        }
    };
}

settings! {
    name "name" "";
    server "server" DEFAULT_SERVER;
    theme "theme" "system";
    player "player" "mpc";
    mpc_path "mpcPath" "";
    vlc_path "vlcPath" "";
    download_folder "downloadFolder" "";
    -
    topmost "topmost" false;
    tray "tray" false;
    confirm_leave "confirmLeave" true;
    player_messages "osd" true;
    chat_over_video "chatOverVideo" true;
    pause_on_leave "pauseOnLeave" false;
    auto_start "autoStart" false;
    online_info "onlineInfo" true;
    history "history" true;
    fullscreen "fullscreen" false;
}

impl Settings {
    pub fn load(path: PathBuf) -> Self {
        let mut settings = Settings::defaults(path);
        // Not valid UTF-8 or not there: start fresh.
        let text = fs::read_to_string(&settings.path).unwrap_or_default();
        for line in text.trim_start_matches('\u{feff}').lines() {
            if let Some((key, value)) = line.split_once('=').filter(|(_, value)| !value.trim().is_empty()) {
                settings.set(key.trim(), value.trim());
            }
        }
        settings.name = settings.name.chars().take(16).collect();
        settings.theme = match settings.theme.as_str() {
            "light" | "studio-light" => "light",   // version 2 had four named themes
            "system" => "system",
            _ => "dark",
        }.into();
        settings
    }

    pub fn save(&self) {
        let mut lines = self.lines();
        lines.push(format!("password={}", protect(&self.password).unwrap_or_default()));
        lines.extend(self.rooms.iter().map(|room| format!("room={room}")));
        lines.extend(self.old_files.iter().map(|file| format!("recentFile={file}")));
        // Losing a preference must not interrupt a film.
        let _ = write_file(&self.path, &(lines.join("\r\n") + "\r\n"));
    }

    pub fn remember_room(&mut self, code: &str) {
        self.rooms.retain(|old| !old.eq_ignore_ascii_case(code));
        self.rooms.insert(0, code.into());
        self.rooms.truncate(5);
    }
}

/// Encrypted by Windows for this user account.
fn protect(text: &str) -> Option<String> {
    if text.is_empty() {
        return Some(String::new());
    }
    crypt(text.as_bytes(), true).map(|data| base64(&data))
}

fn unprotect(text: &str) -> Option<String> {
    String::from_utf8(crypt(&unbase64(text)?, false)?).ok()
}

fn crypt(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if protect {
            CryptProtectData(&input, None, None, None, None, 0, &mut output).ok()?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, 0, &mut output).ok()?;
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(output.pbData as _)));
        Some(result)
    }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(data: &[u8]) -> String {
    let mut text = String::new();
    for chunk in data.chunks(3) {
        let bits = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            text.push(if i <= chunk.len() { BASE64[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    text
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut data = vec![];
    let (mut bits, mut count) = (0u32, 0);
    for byte in text.trim_end_matches('=').bytes() {
        bits = bits << 6 | BASE64.iter().position(|b| *b == byte)? as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            data.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_are_kept() {
        let folder = env::temp_dir().join(format!("watch-party-{}", crate::text::new_code()));
        let path = folder.join("settings.txt");
        assert!(Settings::load(path.clone()).confirm_leave, "defaults without a file");
        fs::create_dir(&folder).unwrap();
        fs::write(&path, "name=Maya\r\nserver=example.org:9000\r\ntheme=studio-light\r\ntopmost=1\r\nosd=0\r\ntray=1\r\nconfirmLeave=0\r\nmpcPath=\r\nroom=a\r\nroom=b\r\nrecentFile=C:\\x=y.mkv\r\njunk\r\n").unwrap();
        let mut old = Settings::load(path.clone());
        assert_eq!((old.name.as_str(), old.server.as_str(), old.theme.as_str()), ("Maya", "example.org:9000", "light"));
        assert!(old.topmost && !old.player_messages && old.tray && !old.confirm_leave && old.online_info);
        assert_eq!((old.rooms.join(","), old.old_files[0].as_str()), ("a,b".into(), "C:\\x=y.mkv"));
        old.password = "päss=".into();
        old.set_flag("autoStart", true);
        old.remember_room("B");
        old.save();
        old.save();
        let saved = Settings::load(path.clone());
        assert_eq!((saved.password.as_str(), saved.auto_start, saved.rooms.join(",")), ("päss=", true, "B,a".into()));
        assert!(!fs::read_to_string(&path).unwrap().contains("ss="), "the password is not readable in the file");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn base64_works() {
        for (plain, coded) in [("", ""), ("a", "YQ=="), ("ab", "YWI="), ("abc", "YWJj"), (":pass", "OnBhc3M=")] {
            assert_eq!(base64(plain.as_bytes()), coded);
            assert_eq!(unbase64(coded).unwrap(), plain.as_bytes());
        }
        assert_eq!(unbase64("a b"), None);
    }
}
