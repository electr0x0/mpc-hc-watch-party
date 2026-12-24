//! Fetches a file a party member shared: only when asked, checked against what they said it is, never over another file.

use crate::share::Link;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::{thread, time::Duration};
use ureq::http::{Response, Uri, header};

const TYPES: &[&str] = &["mkv", "mp4", "m4v", "avi", "mov", "webm", "wmv", "flv", "ts", "m2ts", "mpg", "mpeg", "ogv", "srt", "ass", "ssa", "sub", "vtt"];

pub const RUN: u8 = 0;
pub const PAUSE: u8 = 1;
pub const CANCEL: u8 = 2;

#[derive(Debug, PartialEq)]
pub enum Stop { Paused, Cancelled, Failed(String) }

/// body: seconds a whole answer may take.
pub fn agent(body: Option<u64>) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder().tls_config(tls).http_status_as_error(false).max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(15))).timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(body.map(Duration::from_secs)).build().into()
}

pub fn valid_url(url: &str) -> bool {
    let Ok(uri) = url.parse::<Uri>() else { return false };
    // user@host is a common way to disguise where a link goes.
    let host = uri.authority().is_some_and(|a| !a.as_str().contains('@') && !a.host().is_empty());
    url.len() <= 1000 && matches!(uri.scheme_str(), Some("http" | "https")) && host
}

pub fn site(url: &str) -> String { url.parse::<Uri>().ok().and_then(|u| u.host().map(Into::into)).unwrap_or_default() }

/// A plain video or subtitle file name, or None.
pub fn clean_name(name: &str) -> Option<String> {
    let name: String = name.rsplit(['/', '\\']).next()?.chars().filter(|c| !c.is_control() && !r#"<>:"|?*"#.contains(*c))
        // Characters that reverse the text can make "gpj.exe" look like "exe.jpg".
        .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
    let (stem, kind) = name.trim().rsplit_once('.')?;
    let kind = kind.to_ascii_lowercase();
    let stem: String = stem.trim_matches(['.', ' ']).chars().take(180).collect();
    let first = stem.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&first.as_str())
        || first.len() == 4 && (first.starts_with("COM") || first.starts_with("LPT")) && first.ends_with(|c: char| c.is_ascii_digit());
    (TYPES.contains(&kind.as_str()) && !stem.is_empty()).then(|| format!("{}{}.{kind}", if reserved { "_" } else { "" }, stem.trim_end()))
}

/// Asks the site for the file's size, without downloading it. Also tells whether a download can be resumed.
pub fn probe(url: &str) -> Result<(Option<u64>, bool), String> {
    let answer = agent(Some(30)).get(url).header(header::RANGE, "bytes=0-0").call().map_err(unreachable)?;
    check(&answer)?;
    let resumable = answer.status() == 206;
    let size = if resumable { header_text(&answer, header::CONTENT_RANGE).rsplit('/').next().and_then(|n| n.parse().ok()) }
        else { header_text(&answer, header::CONTENT_LENGTH).parse().ok() };
    Ok((size, resumable))
}

fn unreachable(error: ureq::Error) -> String { format!("The site could not be reached ({error}).") }

fn check<T>(answer: &Response<T>) -> Result<(), String> {
    match answer.status().as_u16() {
        200 | 206 if header_text(answer, header::CONTENT_TYPE).starts_with("text/html") => Err("That link opens a web page, not the file itself.".into()),
        200 | 206 => Ok(()),
        404 | 410 => Err("The file is no longer there.".into()),
        401 | 403 => Err("The site does not allow this download.".into()),
        code => Err(format!("The site answered with error {code}.")),
    }
}

fn header_text<T>(answer: &Response<T>, name: header::HeaderName) -> String {
    answer.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase()
}

/// Downloads into `folder` and returns the finished file. `control` pauses or cancels; run again to go on after a pause.
/// progress: bytes so far, and whether it is now being checked.
pub fn run(link: &Link, folder: &Path, control: &AtomicU8, progress: impl Fn(u64, bool)) -> Result<PathBuf, Stop> {
    let failed = |text: String| Stop::Failed(text);
    // The start of the checksum tells two files with the same name apart.
    let mark = link.sha256.as_deref().map_or(link.size.to_string(), |h| h[..12].into());
    let part = folder.join(format!("{}.{mark}.part", link.name));
    let result = fetch(link, &part, control, &progress).and_then(|()| {
        progress(link.size, true);
        if let Some(expected) = &link.sha256 {
            match hash(&part, control) {
                Ok(Some(found)) if found == *expected => {}
                Ok(None) => return Err(if control.load(Relaxed) == CANCEL { Stop::Cancelled } else { Stop::Paused }),
                Ok(Some(_)) => {
                    let _ = fs::remove_file(&part);
                    return Err(failed("The file is not the one your friend shared, so it was deleted.".into()));
                }
                Err(error) => return Err(failed(format!("The file could not be read: {error}."))),
            }
        }
        place(&part, folder, &link.name).map_err(|error| failed(format!("The file could not be saved: {error}.")))
    });
    if result == Err(Stop::Cancelled) {
        let _ = fs::remove_file(&part);
    }
    result
}

fn fetch(link: &Link, part: &Path, control: &AtomicU8, progress: &impl Fn(u64, bool)) -> Result<(), Stop> {
    let disk = |error: io::Error| Stop::Failed(format!("The file could not be saved: {error}."));
    let mut file = OpenOptions::new().create(true).write(true).truncate(false).open(part).map_err(disk)?;
    let mut done = file.metadata().map_err(disk)?.len();
    let mut failures = 0;
    let mut problem = String::new();
    while done < link.size {
        match control.load(Relaxed) { PAUSE => return Err(Stop::Paused), CANCEL => return Err(Stop::Cancelled), _ => {} }
        if failures > 0 {
            if failures == 5 {
                return Err(Stop::Failed(problem));
            }
            thread::sleep(Duration::from_millis(if cfg!(test) { 10 } else { 2000 }));
        }
        let before = done;
        let outcome = fetch_some(link, &mut file, &mut done, control, progress);
        failures = if done > before { 1 } else { failures + 1 };
        match outcome {
            Ok(()) => problem = "The connection keeps breaking off.".into(),
            Err(Stop::Failed(text)) if text.starts_with('~') => problem = text[1..].into(),   // worth another try
            Err(stop) => return Err(stop),
        }
    }
    if done > link.size {
        drop(file);
        let _ = fs::remove_file(part);
        return Err(Stop::Failed("The file is larger than your friend said, so it was not saved.".into()));
    }
    file.sync_all().map_err(disk)
}

fn fetch_some(link: &Link, file: &mut File, done: &mut u64, control: &AtomicU8, progress: &impl Fn(u64, bool)) -> Result<(), Stop> {
    let disk = |error: io::Error| Stop::Failed(format!("The file could not be saved: {error}."));
    let again = |text: String| Stop::Failed(format!("~{text}"));
    let (size, resumable) = probe(&link.url).map_err(|text| if text.contains("reached") || text.contains("error 5") { again(text) } else { Stop::Failed(text) })?;
    if size.is_some_and(|size| size != link.size) {
        return Err(Stop::Failed("The file at this link has a different size than your friend's.".into()));
    }
    // A connection that hangs is replaced after a few minutes, if the site can go on where it stopped.
    let request = agent(resumable.then_some(300)).get(&link.url);
    let request = if resumable { request.header(header::RANGE, format!("bytes={done}-")) } else { request };
    let mut answer = request.call().map_err(|error| again(unreachable(error)))?;
    check(&answer).map_err(Stop::Failed)?;
    if !header_text(&answer, header::CONTENT_RANGE).starts_with(&format!("bytes {done}-")) {
        file.set_len(0).map_err(disk)?;
        *done = 0;
    }
    file.seek(SeekFrom::End(0)).map_err(disk)?;
    let mut body = answer.body_mut().as_reader();
    let mut buffer = vec![0; 256 << 10];
    loop {
        match control.load(Relaxed) { PAUSE => return Err(Stop::Paused), CANCEL => return Err(Stop::Cancelled), _ => {} }
        let count = match body.read(&mut buffer) { Ok(0) => return Ok(()), Ok(n) => n, Err(error) => return Err(again(format!("The connection broke off ({error})."))) };
        file.write_all(&buffer[..count]).map_err(disk)?;
        *done += count as u64;
        if *done > link.size {
            return Ok(());
        }
        progress(*done, false);
    }
}

/// None: told to stop.
pub fn hash(path: &Path, control: &AtomicU8) -> io::Result<Option<String>> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        if control.load(Relaxed) != RUN {
            return Ok(None);
        }
        match file.read(&mut buffer)? {
            0 => return Ok(Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())),
            count => hash.update(&buffer[..count]),
        }
    }
}

fn place(part: &Path, folder: &Path, name: &str) -> io::Result<PathBuf> {
    let (stem, kind) = name.rsplit_once('.').unwrap_or((name, ""));
    for number in 1..1000 {
        let target = folder.join(if number == 1 { name.to_string() } else { format!("{stem} ({number}).{kind}") });
        match File::create_new(&target) {   // reserves the name, so nothing is ever replaced
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
        if let Err(error) = fs::rename(part, &target) {
            let _ = fs::remove_file(&target);
            return Err(error);
        }
        // Tells Windows the file came from the internet.
        let mut stream = target.clone().into_os_string();
        stream.push(":Zone.Identifier");
        let _ = fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
        return Ok(target);
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn links_and_names() {
        for good in ["https://example.org/a.mkv", "http://192.168.1.5:8080/x?y=1"] { assert!(valid_url(good), "{good}"); }
        for bad in ["file:///c:/a", "ftp://a.b/c", "https://", "example.org/a", "https://example.org@evil.net/a", "javascript:alert(1)", "https://a b/c"] { assert!(!valid_url(bad), "{bad}"); }
        assert!(!valid_url(&format!("https://a.b/{}", "x".repeat(1000))));
        for (name, clean) in [("a.mkv", Some("a.mkv")), ("..\\..\\Start Menu\\a.MKV", Some("a.mkv")), ("/etc/x.srt", Some("x.srt")), ("con.mkv", Some("_con.mkv")), ("COM1.x.mkv", Some("_COM1.x.mkv")),
            ("a:b?.mp4", Some("ab.mp4")), ("a\u{202e}vkm.mkv", Some("avkm.mkv")), ("a.exe", None), ("a.mkv.exe", None), ("a.mkv ", Some("a.mkv")), (".mkv", None), ("mkv", None), ("a.mkv:evil.exe", None), ("", None)] {
            assert_eq!(clean_name(name).as_deref(), clean, "{name}");
        }
    }

    /// Serves `data`. cut: breaks off each answer after that many bytes. Returns its address and a count of requests.
    fn serve(data: Vec<u8>, ranges: bool, cut: usize, kind: &'static str) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/film.mkv", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        thread::spawn(move || for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            count.fetch_add(1, Relaxed);
            let mut range = None;
            for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                let line = line.unwrap().to_ascii_lowercase();
                if line.is_empty() { break; }
                if let Some(r) = line.strip_prefix("range: bytes=") {
                    let (from, to) = r.split_once('-').unwrap();
                    range = Some((from.parse::<usize>().unwrap(), to.parse::<usize>().map_or(data.len(), |t| t + 1)));
                }
            }
            let (from, to) = range.filter(|_| ranges).unwrap_or((0, data.len()));
            let head = if ranges && range.is_some() { format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{}", to - 1, data.len()) } else { "200 OK".into() };
            let _ = write!(stream, "HTTP/1.1 {head}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", to - from);
            let _ = stream.write_all(&data[from..to.min(from + cut)]);
        });
        (url, requests)
    }

    fn folder() -> PathBuf {
        let folder = std::env::temp_dir().join(format!("watch-party-{}", crate::text::new_code()));
        fs::create_dir(&folder).unwrap();
        folder
    }

    fn data() -> Vec<u8> { (0..700_000u32).map(|i| (i * 31 % 251) as u8).collect() }
    fn sha(data: &[u8]) -> Option<String> { Some(Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()) }
    fn link(url: String, data: &[u8]) -> Link { Link { url, name: "film.mkv".into(), size: data.len() as u64, sha256: sha(data) } }

    #[test]
    fn downloads_without_replacing() {
        let (folder, data) = (folder(), data());
        let link = link(serve(data.clone(), true, usize::MAX, "video/x-matroska").0, &data);
        fs::write(folder.join("film.mkv"), "mine").unwrap();
        let path = run(&link, &folder, &AtomicU8::new(RUN), |_, _| {}).unwrap();
        assert_eq!(path.file_name().unwrap(), "film (2).mkv");
        assert_eq!(fs::read(&path).unwrap(), data);
        assert_eq!(fs::read(folder.join("film.mkv")).unwrap(), b"mine");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2, "nothing is left behind");
        assert!(fs::read_to_string(format!("{}:Zone.Identifier", path.display())).unwrap().contains("ZoneId=3"));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn goes_on_after_a_break() {
        for ranges in [true, false] {
            let (folder, data) = (folder(), data());
            let (url, requests) = serve(data.clone(), ranges, if ranges { 300_000 } else { usize::MAX }, "video/mp4");
            let link = link(url, &data);
            let part = folder.join(format!("film.mkv.{}.part", &link.sha256.as_ref().unwrap()[..12]));
            fs::write(&part, &data[..1000]).unwrap();   // from an earlier try
            assert_eq!(fs::read(run(&link, &folder, &AtomicU8::new(RUN), |_, _| {}).unwrap()).unwrap(), data);
            assert_eq!(requests.load(Relaxed), if ranges { 6 } else { 2 }, "a question and an answer for each piece");
            fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn pause_and_cancel() {
        let (folder, data) = (folder(), data());
        let link = link(serve(data.clone(), true, usize::MAX, "video/mp4").0, &data);
        let control = AtomicU8::new(RUN);
        assert_eq!(run(&link, &folder, &control, |_, _| control.store(PAUSE, Relaxed)), Err(Stop::Paused));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1, "the part is kept");
        control.store(CANCEL, Relaxed);
        assert_eq!(run(&link, &folder, &control, |_, _| {}), Err(Stop::Cancelled));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0, "the part is removed");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn refuses_what_was_not_promised() {
        let data = data();
        let (mut other, mut shorter) = (data.clone(), data.clone());
        other[5] ^= 1;
        shorter.pop();
        for (served, kind, why) in [(other, "video/mp4", "not the one"), (shorter, "video/mp4", "different size"), (data.clone(), "text/html; charset=utf-8", "web page")] {
            let folder = folder();
            let link = link(serve(served, true, usize::MAX, kind).0, &data);
            match run(&link, &folder, &AtomicU8::new(RUN), |_, _| {}) { Err(Stop::Failed(text)) => assert!(text.contains(why), "{text}"), other => panic!("{other:?}") }
            assert!(!folder.join("film.mkv").exists());
            fs::remove_dir_all(folder).unwrap();
        }
    }
}
