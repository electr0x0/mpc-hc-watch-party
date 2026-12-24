//! The texts people type, paste and share.

use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};

/// A random code without look-alike characters.
pub fn new_code() -> String {
    const LETTERS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut random = [0u8; 12];
    let status = unsafe { BCryptGenRandom(None, &mut random, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status.is_ok(), "Windows has no random numbers");
    random.iter().map(|b| LETTERS[*b as usize % LETTERS.len()] as char).collect()
}

pub fn invite(code: &str, server: &str) -> String {
    format!(
        "Join my watch party.\r\nParty code: {code}\r\nServer: {server}\r\nGet the app: https://github.com/electr0x0/mpc-hc-watch-party/releases/latest"
    )
}

/// Finds the code and the server (may be empty) in a pasted invite.
pub fn read_invite(text: &str) -> Option<(String, String)> {
    let after = |label: &str| {
        // ASCII only, so positions in the lowercase copy are valid in the original.
        let start = text.to_ascii_lowercase().find(label)? + label.len();
        let word: String = text[start..].trim_start_matches([' ', '\t']).chars().take_while(|c| !c.is_whitespace()).collect();
        (!word.is_empty()).then_some(word)
    };
    let code = after("party code:")?;
    let server = after("server:").filter(|s| read_server(s).is_some()).unwrap_or_default();
    Some((code, server))
}

/// Reads seconds, m:ss or h:mm:ss.
pub fn read_time(text: &str) -> Option<f64> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    if parts.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let longest = match parts.len() { 1 => 6, 2 => 3, 3 => 2, _ => return None };
    if parts[0].len() > longest || parts[1..].iter().any(|p| p.len() > 2) || parts.len() > 1 && parts[parts.len() - 1].len() != 2 {
        return None;
    }
    let numbers: Vec<u32> = parts.iter().map(|p| p.parse().unwrap_or(0)).collect();
    if numbers[1..].iter().any(|n| *n > 59) {
        return None;
    }
    Some(numbers.iter().fold(0, |sum, n| sum * 60 + n) as f64)
}

pub fn format_time(seconds: f64) -> String {
    let s = seconds.clamp(0.0, 359_999.0) as u32;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn read_server(text: &str) -> Option<(String, u16)> {
    let text = text.trim();
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (host, port.parse().ok()?),
        Some(_) => return None,
        None => (text, 8999),
    };
    let valid = !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
    (valid && port > 0).then(|| (host.to_string(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invites() {
        let pair = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(read_invite(&invite("abc123", "example.org:9000")), pair("abc123", "example.org:9000"));
        let old = "Join my MPC-HC Watch Party!\r\nParty code: xyz\r\nServer: syncplay.pl:8999\r\n(Works";
        assert_eq!(read_invite(old), pair("xyz", "syncplay.pl:8999"), "a version 2 invite can be read");
        assert_eq!(read_invite("İ party code: x server: a b"), pair("x", "a"));
        assert_eq!(read_invite("abc123"), None, "a plain code is not an invite");
        assert_ne!(new_code(), new_code());
    }

    #[test]
    fn times() {
        for (text, seconds) in [("90", 90.0), (" 12:30 ", 750.0), ("1:02:30", 3750.0), ("125:00", 7500.0)] {
            assert_eq!(read_time(text), Some(seconds), "{text}");
        }
        for bad in ["", "abc", "1:99", "-5", "NaN", "1:2:3:4", "1:75:00", "99999999999", "1:2", ":30"] {
            assert_eq!(read_time(bad), None, "{bad}");
        }
        assert_eq!(format_time(3750.9), "1:02:30");
        assert_eq!(format_time(59.9), "0:59");
    }

    #[test]
    fn servers() {
        assert_eq!(read_server("example.org"), Some(("example.org".into(), 8999)));
        assert_eq!(read_server(" example.org:9000 "), Some(("example.org".into(), 9000)));
        for bad in ["", ":8999", "example.org:", "example.org:0", "example.org:70000", "example.org:x", "a b"] {
            assert_eq!(read_server(bad), None, "{bad}");
        }
    }
}
