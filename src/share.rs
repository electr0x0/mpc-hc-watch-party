//! What party members tell each other about their file, beyond Syncplay's own fields: which title it is, and where to get it.
//! It comes from other people, so everything is checked when it is read.

use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Share {
    /// An IMDb number such as tt0133093, or tt0436992:1:3 for an episode.
    pub id: Option<String>,
    /// When the title was chosen by hand (Unix seconds); 0 for a guess.
    pub at: u64,
    pub link: Option<Link>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub url: String,
    pub name: String,
    pub size: u64,
    pub sha256: Option<String>,
}

pub fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

pub fn valid_id(id: &str) -> bool {
    let mut parts = id.split(':');
    let digits = |text: &str, longest: usize| !text.is_empty() && text.len() <= longest && text.bytes().all(|b| b.is_ascii_digit());
    let title = parts.next().and_then(|t| t.strip_prefix("tt")).is_some_and(|t| t.len() >= 5 && digits(t, 10));
    let rest: Vec<&str> = parts.collect();
    title && (rest.is_empty() || rest.len() == 2 && rest.iter().all(|p| digits(p, 4)))
}

impl Share {
    pub fn read(value: Option<&Value>) -> Share {
        let Some(value) = value.filter(|v| v.is_object()) else { return Share::default() };
        Share {
            id: value["id"].as_str().filter(|id| valid_id(id)).map(Into::into),
            at: value["at"].as_u64().unwrap_or(0).min(now() + 60),   // a clock far ahead must not win forever
            link: Link::read(&value["link"]),
        }
    }

    pub fn write(&self) -> Value {
        json!({ "id": self.id, "at": self.at, "link": self.link.as_ref().map(|l| json!({ "url": l.url, "name": l.name, "size": l.size, "sha256": l.sha256 })) })
    }
}

impl Link {
    fn read(value: &Value) -> Option<Link> {
        let url = value["url"].as_str().filter(|url| crate::download::valid_url(url))?;
        let name = crate::download::clean_name(value["name"].as_str()?)?;
        let size = value["size"].as_u64().filter(|size| *size > 0)?;
        let sha256 = value["sha256"].as_str().filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()));
        Some(Link { url: url.into(), name, size, sha256: sha256.map(str::to_ascii_lowercase) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        for good in ["tt0133093", "tt0436992:1:3", "tt43518493:0:31"] { assert!(valid_id(good), "{good}"); }
        for bad in ["", "tt", "tt12", "0133093", "tt0133093/../x", "tt0133093:1", "tt0133093:1:2:3", "tt0133093:a:1", "tt0133093::", "tt0133093?x=1"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn survives_the_trip_and_hostile_values() {
        let link = Link { url: "https://example.org/a.mkv".into(), name: "a.mkv".into(), size: 5, sha256: Some("ab".repeat(32)) };
        let share = Share { id: Some("tt0133093".into()), at: 7, link: Some(link) };
        assert_eq!(Share::read(Some(&share.write())), share);
        assert_eq!(Share::read(Some(&json!("x"))), Share::default());
        assert!(Share::read(Some(&json!({ "at": u64::MAX }))).at <= now() + 60);
        for bad in [json!({"url": "file:///c:/x.mkv", "name": "x.mkv", "size": 1}), json!({"url": "https://a.b/x", "name": "x.exe", "size": 1}),
            json!({"url": "https://a.b/x", "name": "x.mkv", "size": 0}), json!({"url": "https://a.b/x"}), json!(5)] {
            assert_eq!(Share::read(Some(&json!({ "id": "../x", "link": bad }))), Share::default());
        }
    }
}
