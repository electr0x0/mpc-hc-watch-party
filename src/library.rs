//! What was watched on this PC, and where it stopped. Stays on this PC.

use crate::movies::Card;
use crate::share::now;
use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}};

const KEEP: usize = 500;
const FINISHED: f64 = 0.92;   // the rest is credits

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub key: u32,
    pub path: String,
    pub title: String,
    pub size: u64,
    pub duration: f64,
    pub position: f64,
    pub watched: bool,
    /// Last watched, Unix seconds.
    pub last: u64,
    pub id: Option<String>,
    /// When the title was chosen by hand; 0 for a guess.
    pub at: u64,
    /// The person said this has no matching title.
    pub no_info: bool,
    pub card: Option<Card>,
    /// Opened while history was turned off: never saved.
    #[serde(skip)]
    pub private: bool,
}

impl Entry {
    /// Before this point it was hardly watched.
    fn begun(&self) -> f64 { (self.duration * 0.05).min(60.0) }

    /// Where to go on, if it was left in the middle.
    pub fn resume(&self) -> Option<f64> {
        (self.duration > 0.0 && self.position > self.begun() && self.position < self.duration * FINISHED).then_some(self.position)
    }
}

pub struct Library { file: PathBuf, pub entries: Vec<Entry>, pub enabled: bool }

impl Library {
    /// old_files: the recent files that versions 2 and 3 kept, taken over the first time.
    pub fn load(file: PathBuf, old_files: &[String], enabled: bool) -> Library {
        let mut entries: Vec<Entry> = match fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| {
                let _ = fs::rename(&file, file.with_extension("damaged"));   // keep it: the next save would replace it
                vec![]
            }),
            Err(_) => old_files.iter().map(|path| Entry { path: path.clone(), title: file_title(path), ..Entry::default() }).collect(),
        };
        for (i, entry) in entries.iter_mut().enumerate() {
            entry.key = i as u32 + 1;
        }
        Library { file, entries, enabled }
    }

    pub fn save(&self) {
        if let Ok(text) = serde_json::to_string(&self.entries.iter().filter(|e| !e.private).collect::<Vec<_>>()) {
            let _ = crate::settings::write_file(&self.file, &text);
        }
    }

    pub fn get(&mut self, key: u32) -> Option<&mut Entry> { self.entries.iter_mut().find(|e| e.key == key) }

    /// A video was opened. Returns its entry's key; an earlier entry for the same file is continued.
    pub fn opened(&mut self, path: &str, title: &str, duration: f64) -> u32 {
        let size = fs::metadata(path).map_or(0, |m| m.len());
        let same = |e: &Entry| (!path.is_empty() && e.path.eq_ignore_ascii_case(path))
            || ((e.duration - duration).abs() < 1.0 && if size > 0 { e.size == size } else { e.title == title });
        let mut entry = match self.entries.iter().position(same).filter(|_| self.enabled) {
            Some(i) => self.entries.remove(i),
            None => Entry { key: self.entries.iter().map(|e| e.key).max().unwrap_or(0) + 1, ..Entry::default() },
        };
        if entry.size != size || (entry.duration - duration).abs() >= 1.0 && entry.duration > 0.0 {
            // The file at this path was replaced by another one.
            if entry.size != 0 {
                entry = Entry { key: entry.key, ..Entry::default() };
            }
        }
        entry.path = path.into();
        entry.title = title.into();
        entry.size = size;
        entry.duration = duration;
        entry.last = now();
        entry.private = !self.enabled;
        let key = entry.key;
        self.entries.insert(0, entry);
        self.entries.truncate(KEEP);
        key
    }

    pub fn progress(&mut self, key: u32, position: f64) {
        let Some(entry) = self.get(key) else { return };
        // Opening a video starts it at 0:00. That must not wipe the place to go on from.
        if entry.resume().is_some() && position <= entry.begun() {
            return;
        }
        entry.last = now();
        entry.position = position;
        if entry.duration > 0.0 && position >= entry.duration * FINISHED {
            entry.watched = true;
        }
    }

    /// Sets the title of an entry. Another copy of the same title is merged into it, with its resume point.
    pub fn set_title(&mut self, key: u32, id: Option<String>, at: u64, card: Option<Card>) {
        let other = id.as_ref().and_then(|_| self.entries.iter().position(|e| e.key != key && e.id == id)).map(|i| self.entries.remove(i));
        let Some(entry) = self.get(key) else { return };
        if let Some(other) = other {
            entry.watched |= other.watched;
            if let Some(position) = other.resume().filter(|p| entry.resume().is_none() && *p < entry.duration) {
                entry.position = position;
            }
        }
        entry.no_info = id.is_none();
        (entry.id, entry.at, entry.card) = (id, at, card);
    }

    pub fn mark(&mut self, key: u32, watched: bool) {
        if let Some(entry) = self.get(key) {
            entry.watched = watched;
            entry.position = 0.0;
        }
    }

    pub fn remove(&mut self, key: u32) { self.entries.retain(|e| e.key != key); }
}

pub fn file_title(path: &str) -> String {
    Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_where_it_stopped() {
        let folder = std::env::temp_dir().join(format!("watch-party-{}", crate::text::new_code()));
        fs::create_dir(&folder).unwrap();
        let video = |name: &str, size: usize| { let p = folder.join(name); fs::write(&p, vec![0; size]).unwrap(); p.to_string_lossy().into_owned() };
        let (a, moved, b) = (video("a.mkv", 10), video("moved.mkv", 10), video("b.mkv", 20));
        let file = folder.join("history.json");
        let mut library = Library::load(file.clone(), &["C:\\old\\Film.mkv".into()], true);
        assert_eq!((library.entries[0].title.as_str(), library.entries[0].resume()), ("Film", None), "old recent files are taken over");

        let key = library.opened(&a, "a", 6000.0);
        library.progress(key, 30.0);
        assert_eq!(library.get(key).unwrap().resume(), None, "barely started");
        library.progress(key, 2534.0);
        library.progress(key, 0.5);
        library.enabled = false;
        let secret = library.opened(&b, "b", 50.0);
        library.progress(secret, 20.0);
        library.save();
        let mut library = Library::load(file.clone(), &[], true);
        assert_eq!(library.entries.len(), 2, "nothing is kept while history is off");
        let key = library.opened(&moved, "moved", 6000.4);
        assert_eq!((library.entries.len(), library.get(key).unwrap().resume()), (2, Some(2534.0)), "a moved file is the same video");

        let other = library.opened(&b, "b", 6120.0);
        assert_eq!(library.get(other).unwrap().resume(), None);
        library.set_title(key, Some("tt0133093".into()), 0, None);
        library.set_title(other, Some("tt0133093".into()), 0, None);
        assert_eq!((library.entries.len(), library.get(other).unwrap().resume()), (2, Some(2534.0)), "another cut of the same title goes on where the first stopped");

        library.progress(other, 6000.0);
        assert!(library.get(other).unwrap().watched && library.get(other).unwrap().resume().is_none(), "finished");
        library.mark(other, false);
        assert!(!library.get(other).unwrap().watched);
        fs::write(&b, [0; 21]).unwrap();
        library.progress(other, 3000.0);
        let replaced = library.opened(&b, "b", 100.0);
        assert!(library.get(replaced).unwrap().id.is_none() && library.get(replaced).unwrap().position == 0.0, "another file under the same name starts fresh");

        fs::write(&file, "not json").unwrap();
        assert!(Library::load(file.clone(), &[], true).entries.is_empty());
        assert!(folder.join("history.damaged").exists(), "a damaged history is kept aside");
        fs::remove_dir_all(folder).unwrap();
    }
}
