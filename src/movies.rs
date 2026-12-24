//! Titles, posters and descriptions from Cinemeta, a public catalogue that needs no key.
//! Only a guessed title or an ID is sent there, never a file name.

use crate::share::valid_id;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs, path::Path};

const SOURCE: &str = "https://v3-cinemeta.strem.io";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub year: String,
    pub runtime: String,
    pub rating: String,
    pub genres: Vec<String>,
    pub description: String,
    pub poster: String,
    pub background: String,
    /// Such as "S1 E3 · The Unquiet Dead".
    pub episode: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guess {
    pub title: String,
    pub year: Option<u32>,
    pub episode: Option<(u32, u32)>,
    /// Named like a film or an episode. Anything else may be private, and is only looked up when asked.
    pub sure: bool,
}

/// Reads a title from a file name such as "The.Matrix.1999.1080p.BluRay.x264-GROUP" or "Doctor Who S01E03 720p".
pub fn guess(name: &str) -> Guess {
    const TAGS: &[&str] = &["2160p", "1440p", "1080p", "1080i", "720p", "576p", "480p", "4k", "uhd", "bluray", "blu-ray", "bdrip", "brrip", "webrip", "web-dl",
        "webdl", "hdtv", "dvdrip", "dvd", "hdrip", "remux", "x264", "x265", "h264", "h265", "hevc", "xvid", "hdr", "hdr10", "10bit", "aac", "dts", "ac3"];
    let mut text = String::new();
    let mut depth = 0;
    for c in name.chars() {   // drop [groups], open up (1999)
        match c {
            '[' | '{' => depth += 1,
            ']' | '}' => depth = (depth - 1).max(0),
            '.' | '_' | '(' | ')' | ',' if depth == 0 => text.push(' '),
            _ if depth == 0 => text.push(c),
            _ => {}
        }
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut guess = Guess::default();
    let mut end = words.len();
    for (i, word) in words.iter().enumerate() {
        let lower = word.to_ascii_lowercase();
        let first_tag = TAGS.contains(&lower.split('-').next().unwrap_or("")) || TAGS.contains(&lower.as_str());
        if let Some(episode) = episode(&lower) {
            guess.episode = Some(episode);
        } else if i > 0 && lower.len() == 4 && lower.parse::<u32>().is_ok_and(|y| (1900..2100).contains(&y)) {
            // "Blade Runner 2049 2017": the last year before the tags is the real one.
            guess.year = lower.parse().ok();
            guess.sure = true;
            end = i;
            continue;
        } else if !first_tag {
            continue;
        }
        guess.sure = true;
        end = end.min(i);
        break;
    }
    guess.title = words[..end].join(" ").trim_matches(['-', ' ']).to_string();
    guess
}

/// s01e03, s1e3-e4 or 1x03
fn episode(word: &str) -> Option<(u32, u32)> {
    let (season, rest) = match word.strip_prefix('s') { Some(rest) => rest.split_once('e')?, None => word.split_once('x')? };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let clean = season.len() <= 2 && !digits.is_empty() && digits.len() <= 3 && !rest[digits.len()..].starts_with(|c: char| c.is_alphanumeric() && c != 'e');
    clean.then(|| Some((season.parse().ok()?, digits.parse().ok()?)))?
}

/// The result that is clearly the guessed one.
pub fn pick(guess: &Guess, results: &[Card]) -> Option<String> {
    let plain = |s: &str| {
        let words: String = s.to_lowercase().replace('&', "and").chars().filter(|c| c.is_alphanumeric()).collect();
        words
    };
    let year = |c: &Card| c.year.get(..4).and_then(|y| y.parse::<u32>().ok());
    let card = results.iter().find(|c| {
        c.id.contains("tt") && plain(&c.name) == plain(&guess.title) && (c.episode == "series") == guess.episode.is_some()
            && guess.year.is_none_or(|y| year(c).is_some_and(|found| found.abs_diff(y) <= 1))
    })?;
    Some(match guess.episode { Some((season, number)) => format!("{}:{season}:{number}", card.id), None => card.id.clone() })
}

/// Films and shows with this name. `episode` is "series" for shows.
pub fn search(query: &str) -> Result<Vec<Card>, String> {
    let find = |kind: &str| -> Result<Vec<Card>, String> {
        let found = get(&format!("{SOURCE}/catalog/{kind}/top/search={}.json", encode(query)))?;
        Ok(found["metas"].as_array().into_iter().flatten().filter_map(|m| read(m, None))
            .map(|c| Card { episode: if kind == "series" { "series".into() } else { String::new() }, ..c }).take(12).collect())
    };
    let (films, shows) = (find("movie")?, find("series")?);
    // Best matches of both first.
    let mut mixed = vec![];
    let (mut films, mut shows) = (films.into_iter(), shows.into_iter());
    loop {
        match (films.next(), shows.next()) {
            (None, None) => return Ok(mixed),
            (film, show) => mixed.extend(film.into_iter().chain(show)),
        }
    }
}

/// The card for an ID, kept in `cache` so it is asked for once.
pub fn details(cache: &Path, id: &str) -> Result<Card, String> {
    if !valid_id(id) {
        return Err("Not a title.".into());
    }
    let file = cache.join(id.replace(':', "-") + ".json");
    if let Some(card) = fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok()) {
        return Ok(card);
    }
    let mut parts = id.split(':');
    let title = parts.next().unwrap_or("");
    let episode = parts.next().zip(parts.next()).and_then(|(s, e)| Some((s.parse().ok()?, e.parse().ok()?)));
    let kinds: &[&str] = if episode.is_some() { &["series"] } else { &["movie", "series"] };
    let mut problem = "The catalogue does not know this title.".to_string();
    for kind in kinds {
        match get(&format!("{SOURCE}/meta/{kind}/{title}.json")) {
            Ok(found) => {
                if let Some(card) = read(&found["meta"], episode) {
                    let card = Card { id: id.into(), ..card };
                    if let Ok(text) = serde_json::to_string(&card) {
                        let _ = crate::settings::write_file(&file, &text);
                    }
                    return Ok(card);
                }
            }
            Err(error) => problem = error,
        }
    }
    Err(problem)
}

fn read(meta: &Value, episode: Option<(u64, u64)>) -> Option<Card> {
    let text = |key: &str, longest: usize| meta[key].as_str().unwrap_or("").chars().take(longest).collect::<String>();
    // Pictures only from the catalogue's own host.
    let picture = |key: &str| meta[key].as_str().filter(|url| {
        url.strip_prefix("https://").and_then(|rest| rest.split('/').next()).is_some_and(|host| host.ends_with(".metahub.space"))
    }).unwrap_or("").to_string();
    let id = meta["imdb_id"].as_str().or(meta["id"].as_str()).filter(|id| valid_id(id))?;
    let mut card = Card {
        id: id.into(), name: text("name", 200), year: text("releaseInfo", 9), runtime: text("runtime", 20), rating: text("imdbRating", 4),
        genres: meta["genres"].as_array().into_iter().flatten().filter_map(|g| g.as_str()).take(4).map(|g| g.chars().take(30).collect()).collect(),
        description: text("description", 1200), poster: picture("poster"), background: picture("background"), episode: String::new(),
    };
    if card.name.is_empty() {
        return None;
    }
    if let Some((season, number)) = episode {
        let video = meta["videos"].as_array().into_iter().flatten().find(|v| v["season"].as_u64() == Some(season) && v["episode"].as_u64().or(v["number"].as_u64()) == Some(number));
        let name = video.and_then(|v| v["name"].as_str().or(v["title"].as_str())).unwrap_or("");
        card.episode = format!("S{season} E{number}{}{}", if name.is_empty() { "" } else { " \u{b7} " }, name.chars().take(120).collect::<String>());
        if let Some(about) = video.and_then(|v| v["overview"].as_str().or(v["description"].as_str())).filter(|a| !a.is_empty()) {
            card.description = about.chars().take(1200).collect();
        }
    }
    Some(card)
}

fn get(url: &str) -> Result<Value, String> {
    let problem = |_| "The movie catalogue could not be reached.".to_string();
    let mut answer = crate::download::agent(Some(20)).get(url).call().map_err(problem)?;
    let text = answer.body_mut().with_config().limit(8 << 20).read_to_string().map_err(problem)?;
    serde_json::from_str(&text).map_err(|_| "The movie catalogue gave an unreadable answer.".to_string())
}

fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guesses_titles() {
        let film = |title: &str, year| Guess { title: title.into(), year, episode: None, sure: true };
        let show = |title: &str, s, e| Guess { title: title.into(), year: None, episode: Some((s, e)), sure: true };
        for (name, expected) in [
            ("The.Matrix.1999.1080p.BluRay.x264-GROUP", film("The Matrix", Some(1999))),
            ("[Group] Blade Runner 2049 (2017) [1080p]", film("Blade Runner 2049", Some(2017))),
            ("2012 (2009) 720p", film("2012", Some(2009))),
            ("Big Buck Bunny 1080p", film("Big Buck Bunny", None)),
            ("Doctor Who S01E03 720p", show("Doctor Who", 1, 3)),
            ("doctor_who_1x03_the_unquiet_dead", show("doctor who", 1, 3)),
            ("The.Office.US.S02E01-E02.WEB-DL", show("The Office US", 2, 1)),
            ("Show - s10e100 - Name", show("Show", 10, 100)),
        ] {
            assert_eq!(guess(name), expected, "{name}");
        }
        for private in ["Anna's birthday", "IMG_4032", "screen 1920x1080", "GX010042", ""] {
            assert!(!guess(private).sure, "{private}");
        }
    }

    #[test]
    fn picks_only_clear_matches() {
        let card = |id: &str, name: &str, year: &str, kind: &str| Card { id: id.into(), name: name.into(), year: year.into(), episode: kind.into(), ..Card::default() };
        let found = [card("tt0000001", "The Matrix Reloaded", "2003", ""), card("tt0000005", "The Matrix", "2020", "series"), card("tt0133093", "The Matrix", "1999", ""), card("tt0436992", "Doctor Who", "2005-2022", "series")];
        assert_eq!(pick(&guess("The.Matrix.1999.1080p"), &found).as_deref(), Some("tt0133093"));
        assert_eq!(pick(&guess("The.Matrix.1985.1080p"), &found), None);
        assert_eq!(pick(&guess("Doctor Who S01E03"), &found).as_deref(), Some("tt0436992:1:3"));
        assert_eq!(pick(&guess("Something Else 1999"), &found), None);
    }

    #[test]
    fn reads_only_safe_answers() {
        let meta = json!({ "id": "tt0436992", "name": "Doctor Who", "poster": "https://images.metahub.space/p", "background": "https://evil.example/metahub.space",
            "videos": [{ "season": 1, "episode": 3, "name": "The Unquiet Dead", "overview": "Ghosts." }] });
        let card = read(&meta, Some((1, 3))).unwrap();
        assert_eq!((card.poster.as_str(), card.background.as_str()), ("https://images.metahub.space/p", ""));
        assert_eq!((card.episode.as_str(), card.description.as_str()), ("S1 E3 \u{b7} The Unquiet Dead", "Ghosts."));
        assert_eq!(read(&json!({ "id": "../x", "name": "x" }), None), None);
        assert_eq!(encode("a b/ä"), "a%20b%2F%C3%A4");
    }
}
