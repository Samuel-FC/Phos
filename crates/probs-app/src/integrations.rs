//! Integrations (FB-49): the church's own planning apps fill the playlists.
//! Voordienst gives the song setlists, Vertaling a sermon's Bible
//! references. Each is reached over its HTTP API with a token kept in this
//! Mac's Keychain; the addresses are in Settings → Integrations.
//!
//! The calls run on their own threads ([`Job`]), so the UI never waits on
//! the network. What they bring back only becomes a playlist through
//! `playlist.import`, like every other change.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock, mpsc};
use std::time::{Duration, Instant};

use probs_lyrics::SongSummary;
use serde::{Deserialize, Serialize};

/// Where the apps are (Settings → Integrations). The tokens are in the
/// Keychain, never here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Addresses {
    pub(crate) voordienst: String,
    pub(crate) vertaling: String,
}

impl Default for Addresses {
    fn default() -> Self {
        Self {
            voordienst: "https://voordienst.samuelcoste.nl".into(),
            vertaling: "https://vertaling.samuelcoste.nl".into(),
        }
    }
}

/// The addresses, shared by Settings (which changes them) and the
/// workspace's import windows.
pub(crate) type SharedAddresses = Arc<RwLock<Addresses>>;

/// One of the apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum App {
    Voordienst,
    Vertaling,
}

impl App {
    pub(crate) const ALL: [Self; 2] = [Self::Voordienst, Self::Vertaling];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Voordienst => "Voordienst",
            Self::Vertaling => "Vertaling",
        }
    }

    /// Its account in the Keychain.
    pub(crate) fn account(self) -> &'static str {
        match self {
            Self::Voordienst => "voordienst",
            Self::Vertaling => "vertaling",
        }
    }

    pub(crate) fn address(self, addresses: &Addresses) -> String {
        match self {
            Self::Voordienst => addresses.voordienst.clone(),
            Self::Vertaling => addresses.vertaling.clone(),
        }
    }

    pub(crate) fn set_address(self, addresses: &mut Addresses, address: String) {
        match self {
            Self::Voordienst => addresses.voordienst = address,
            Self::Vertaling => addresses.vertaling = address,
        }
    }

    /// The token saved in the Keychain, if any.
    pub(crate) fn token(self) -> Option<String> {
        probs_platform_macos::keychain::integration_token(self.account())
    }

    /// The address and token to call it with.
    pub(crate) fn connection(self, addresses: &SharedAddresses) -> Result<Connection, Failure> {
        let address = self.address(
            &addresses
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let token = self.token().ok_or(Failure::NoToken)?;
        Ok(Connection { address, token })
    }
}

/// An address typed in Settings: trimmed, without a trailing slash, and
/// starting with http:// or https://. `None` if it is not one.
pub(crate) fn clean_address(typed: &str) -> Option<String> {
    let address = typed.trim().trim_end_matches('/');
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))?;
    (!rest.is_empty() && !address.contains(char::is_whitespace)).then(|| address.to_owned())
}

/// Why a call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// No token in Settings → Integrations.
    NoToken,
    /// The app refused the token (HTTP 401).
    Refused,
    /// Anything else, in a short English sentence.
    Other(String),
}

/// Where to call an app, and with which token.
#[derive(Clone, Debug)]
pub(crate) struct Connection {
    pub(crate) address: String,
    pub(crate) token: String,
}

/// How long one request may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// How long Vertaling may take to read a sermon (10–30 s, its docs say).
const READ_LIMIT: Duration = Duration::from_secs(180);

fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    ureq::Agent::config_builder()
        .user_agent(format!("ProBS/{}", probs_core::VERSION))
        .timeout_global(Some(REQUEST_TIMEOUT))
        // 202 (still reading) and the apps' error answers are read here.
        .http_status_as_error(false)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

/// An answer: its status, how long to wait before asking again
/// (`Retry-After`, in seconds) and its body.
struct Answer {
    status: u16,
    retry_after: Option<u64>,
    body: String,
}

impl Connection {
    /// GETs `path` (with its query). 401 and other errors are failures.
    fn get(&self, path: &str) -> Result<Answer, Failure> {
        let url = format!("{}{path}", self.address.trim_end_matches('/'));
        let mut response = agent()
            .get(&url)
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Accept", "application/json")
            .call()
            .map_err(|e| Failure::Other(e.to_string()))?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse().ok());
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|e| Failure::Other(e.to_string()))?;
        match status {
            200..=299 => Ok(Answer {
                status,
                retry_after,
                body,
            }),
            401 => Err(Failure::Refused),
            _ => Err(Failure::Other(error_text(status, &body))),
        }
    }
}

/// An error answer in a sentence: the apps send `{"error": "…"}` (and
/// Vertaling a `code`).
fn error_text(status: u16, body: &str) -> String {
    #[derive(Deserialize)]
    struct Error {
        #[serde(default)]
        error: String,
        #[serde(default)]
        code: String,
    }
    match serde_json::from_str::<Error>(body) {
        Ok(e) if !e.error.is_empty() => format!("{} (HTTP {status})", e.error),
        Ok(e) if !e.code.is_empty() => format!("{} (HTTP {status})", e.code),
        _ => format!("HTTP {status}"),
    }
}

fn parse<T: serde::de::DeserializeOwned>(body: &str) -> Result<T, Failure> {
    serde_json::from_str(body).map_err(|e| Failure::Other(format!("an unexpected answer: {e}")))
}

// ── Voordienst ─────────────────────────────────────────────────────────

/// A released setlist of Voordienst.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Setlist {
    pub(crate) id: i64,
    /// Local time without a zone: "2026-12-20T10:00:00".
    #[serde(default)]
    pub(crate) date: String,
    #[serde(default)]
    pub(crate) service_type: Option<String>,
    #[serde(default)]
    pub(crate) leader: Option<String>,
    #[serde(default)]
    pub(crate) songs: Vec<SetlistSong>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct SetlistSong {
    #[serde(default)]
    pub(crate) position: i64,
    pub(crate) title: String,
    /// The song an arrangement is based on, often in another language.
    #[serde(default)]
    pub(crate) original_title: Option<String>,
}

impl Setlist {
    /// "Sun 20 Dec · 10:00", and its kind of service and leader.
    pub(crate) fn label(&self) -> (String, String) {
        let when = when(&self.date).unwrap_or_else(|| self.date.clone());
        let about = [&self.service_type, &self.leader]
            .into_iter()
            .flatten()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        (when, about)
    }
}

/// "2026-12-20T10:00:00" → "Sun 20 Dec · 10:00".
fn when(date: &str) -> Option<String> {
    let (day, time) = date.split_once('T').unwrap_or((date, ""));
    let mut parts = day.splitn(3, '-').map(str::parse::<i32>);
    let (Some(Ok(year)), Some(Ok(month)), Some(Ok(mday))) =
        (parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&mday) {
        return None;
    }
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // Sakamoto's method: 0 is Sunday.
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let weekday = (y + y / 4 - y / 100 + y / 400 + T[(month - 1) as usize] + mday).rem_euclid(7);
    let mut text = format!(
        "{} {mday} {}",
        DAYS[weekday as usize],
        MONTHS[(month - 1) as usize]
    );
    if let Some(hm) = time
        .get(..5)
        .filter(|hm| hm.as_bytes().get(2) == Some(&b':'))
    {
        text.push_str(" · ");
        text.push_str(hm);
    }
    Some(text)
}

/// The released setlists from today on, oldest first, each with its songs
/// in order.
pub(crate) fn setlists(connection: &Connection) -> Result<Vec<Setlist>, Failure> {
    let answer = connection.get("/api/external/v1/setlists?scope=upcoming&limit=50")?;
    let mut lists: Vec<Setlist> = parse(&answer.body)?;
    for list in &mut lists {
        list.songs.sort_by_key(|s| s.position);
    }
    Ok(lists)
}

/// A title to compare by: lower case, accents, punctuation and extra
/// spaces taken out ("Heer, U bent mijn Leven!" → "heer u bent mijn leven").
fn title_key(title: &str) -> String {
    probs_lyrics::library::fold(title)
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// How a setlist song was found in this Mac's library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// The same title (case, accents and punctuation ignored).
    Exact(SongSummary),
    /// The library title closest to it: to be checked (FB-49).
    Close(SongSummary),
    /// Nothing near enough.
    Missing,
}

impl Found {
    #[cfg(test)]
    pub(crate) fn song(&self) -> Option<&SongSummary> {
        match self {
            Self::Exact(song) | Self::Close(song) => Some(song),
            Self::Missing => None,
        }
    }
}

/// How alike two titles must be (0 to 1, [`similarity`]) to count as the
/// closest match.
const CLOSE_ENOUGH: f32 = 0.6;

/// This Mac's song for each setlist song: the same title or else original
/// title (case, accents and punctuation ignored); otherwise the most alike
/// title, if it is alike enough. `library` is in A–Z order, and the first
/// of equally good songs is taken.
pub(crate) fn match_songs(setlist: &[SetlistSong], library: &[SongSummary]) -> Vec<Found> {
    let keys: Vec<(String, Vec<char>)> = library
        .iter()
        .map(|song| {
            let key = title_key(&song.title);
            let chars = key.chars().collect();
            (key, chars)
        })
        .collect();
    let mut by_title: HashMap<&str, &SongSummary> = HashMap::new();
    for (song, (key, _)) in library.iter().zip(&keys) {
        by_title.entry(key.as_str()).or_insert(song);
    }
    setlist
        .iter()
        .map(|song| {
            let wanted: Vec<String> = std::iter::once(song.title.as_str())
                .chain(song.original_title.as_deref())
                .map(title_key)
                .filter(|key| !key.is_empty())
                .collect();
            if let Some(found) = wanted.iter().find_map(|key| by_title.get(key.as_str())) {
                return Found::Exact((*found).clone());
            }
            let mut best: Option<(f32, &SongSummary)> = None;
            for want in &wanted {
                let want_chars: Vec<char> = want.chars().collect();
                for (candidate, (key, chars)) in library.iter().zip(&keys) {
                    let score = similarity(want, &want_chars, key, chars);
                    if score >= CLOSE_ENOUGH && best.is_none_or(|(b, _)| score > b) {
                        best = Some((score, candidate));
                    }
                }
            }
            best.map_or(Found::Missing, |(_, song)| Found::Close(song.clone()))
        })
        .collect()
}

/// How alike two title keys are, from 0 to 1: the best of their spelling
/// (edit distance), their words in common, and one holding the whole of
/// the other ("tienduizend redenen" in "opwekking 733 tienduizend redenen").
fn similarity(a: &str, a_chars: &[char], b: &str, b_chars: &[char]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let longest = a_chars.len().max(b_chars.len()) as f32;
    let spelling = 1.0 - edit_distance(a_chars, b_chars) as f32 / longest;
    let a_words: std::collections::HashSet<&str> = a.split(' ').collect();
    let b_words: std::collections::HashSet<&str> = b.split(' ').collect();
    let common = a_words.intersection(&b_words).count() as f32;
    let words = 2.0 * common / (a_words.len() + b_words.len()) as f32;
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let held = short.contains(' ')
        && short.len() >= 8
        && format!(" {long} ").contains(&format!(" {short} "));
    let holds = if held { 0.9 } else { 0.0 };
    spelling.max(words).max(holds)
}

/// The Levenshtein distance between two strings of characters.
fn edit_distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if ca == cb {
                diagonal
            } else {
                1 + diagonal.min(above).min(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

// ── Vertaling ──────────────────────────────────────────────────────────

/// A service of Vertaling: a folder of sermon files, named by its date
/// ("2026-11-29 Zondagochtend").
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Service {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) files: Vec<SermonFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct SermonFile {
    pub(crate) id: String,
    pub(crate) name: String,
    /// When it was last uploaded or changed (in Dropbox), ISO 8601.
    #[serde(default)]
    pub(crate) modified: Option<String>,
}

/// When a sermon file changed, in this Mac's time zone, and how many days
/// before `today` that was: ("Fri 11 Dec · 22:14", 5). The time may carry
/// a zone ("…Z", "…+01:00") or not (then it is local already).
pub(crate) fn changed(
    modified: &str,
    zone: &jiff::tz::TimeZone,
    today: jiff::civil::Date,
) -> Option<(String, i32)> {
    let modified = modified.trim();
    let when = match modified.parse::<jiff::Timestamp>() {
        Ok(at) => at.to_zoned_datetime(zone.clone()),
        Err(_) => modified
            .parse::<jiff::civil::DateTime>()
            .ok()?
            .to_zoned_datetime(zone.clone())
            .ok()?,
    };
    let days = when.date().until(today).ok()?.get_days();
    Some((when.strftime("%a %-d %b · %H:%M").to_string(), days))
}

/// The services, newest first.
pub(crate) fn services(connection: &Connection) -> Result<Vec<Service>, Failure> {
    #[derive(Deserialize)]
    struct Services {
        #[serde(default)]
        folders: Vec<Service>,
    }
    let answer = connection.get("/api/v1/services")?;
    Ok(parse::<Services>(&answer.body)?.folders)
}

/// A Bible reference Vertaling found in a sermon.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct BibleRef {
    /// As Vertaling writes it ("Johannes 3:16-18").
    pub(crate) reference: String,
    /// USFM book code ("JHN").
    pub(crate) book: String,
    pub(crate) chapter: u16,
    pub(crate) verse_start: u16,
    #[serde(default)]
    pub(crate) verse_end: Option<u16>,
    /// Only for a passage over two chapters ("5:43-6:4").
    #[serde(default)]
    pub(crate) chapter_end: Option<u16>,
    /// "reading", "quote" or "mention".
    #[serde(default)]
    pub(crate) kind: String,
}

impl BibleRef {
    /// The language-neutral reference ProBS reads in any translation
    /// ("JHN 3:16-3:18", "MAT 5:43-6:4").
    pub(crate) fn spec(&self) -> String {
        let start = format!("{} {}:{}", self.book.trim(), self.chapter, self.verse_start);
        match (self.chapter_end, self.verse_end) {
            (Some(chapter), Some(verse)) => format!("{start}-{chapter}:{verse}"),
            (None, Some(verse)) if verse != self.verse_start => {
                format!("{start}-{}:{verse}", self.chapter)
            }
            _ => start,
        }
    }

    pub(crate) fn is_reading(&self) -> bool {
        self.kind == "reading"
    }
}

/// One look at a file's references.
enum Reading {
    /// Vertaling is still reading the sermon: ask again after this long.
    Busy(Duration),
    Done(Vec<BibleRef>),
}

/// Asks once for a sermon file's references.
fn refs_once(connection: &Connection, file: &str) -> Result<Reading, Failure> {
    #[derive(Deserialize)]
    struct Refs {
        #[serde(default)]
        status: String,
        #[serde(default)]
        references: Vec<BibleRef>,
        #[serde(default)]
        error_code: Option<String>,
    }
    let answer = connection.get(&format!("/api/v1/files/{}/bible-refs", encode(file)))?;
    if answer.status == 202 {
        let wait = answer.retry_after.unwrap_or(5).clamp(1, 15);
        return Ok(Reading::Busy(Duration::from_secs(wait)));
    }
    let refs: Refs = parse(&answer.body)?;
    match refs.status.as_str() {
        "queued" | "running" => Ok(Reading::Busy(Duration::from_secs(5))),
        "failed" => {
            Err(Failure::Other(refs.error_code.unwrap_or_else(|| {
                "Vertaling could not read the sermon".into()
            })))
        }
        _ => Ok(Reading::Done(refs.references)),
    }
}

/// A sermon file's references, in the order of the sermon. The first time,
/// Vertaling reads the sermon (10–30 s): this asks again until it is done,
/// for at most [`READ_LIMIT`], or until `cancel`.
pub(crate) fn sermon_refs(
    connection: &Connection,
    file: &str,
    cancel: &AtomicBool,
) -> Result<Vec<BibleRef>, Failure> {
    let started = Instant::now();
    loop {
        match refs_once(connection, file)? {
            Reading::Done(refs) => return Ok(refs),
            Reading::Busy(wait) => {
                if started.elapsed() + wait > READ_LIMIT {
                    return Err(Failure::Other(
                        "Vertaling is still reading the sermon: try again in a minute".into(),
                    ));
                }
                let until = Instant::now() + wait;
                while Instant::now() < until {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(Failure::Other("stopped".into()));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }
}

/// A path segment with everything but unreserved characters (and ':')
/// percent-encoded: Dropbox ids look like "id:Hc4kQ2mX0aAAAAAAAAAFbQ".
fn encode(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~:".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// One row per reference, in the sermon's order, each passage once; a
/// passage read aloud anywhere counts as a reading.
pub(crate) fn unique_refs(refs: Vec<BibleRef>) -> Vec<BibleRef> {
    let mut out: Vec<BibleRef> = Vec::with_capacity(refs.len());
    for r in refs {
        match out.iter_mut().find(|o| o.spec() == r.spec()) {
            Some(seen) => {
                if r.is_reading() {
                    seen.kind = r.kind;
                }
            }
            None => out.push(r),
        }
    }
    out
}

// ── Jobs ───────────────────────────────────────────────────────────────

/// A call on its own thread. The UI looks at it each frame; dropping it
/// asks the work to stop (a sermon still being read).
pub(crate) struct Job<T> {
    rx: mpsc::Receiver<Result<T, Failure>>,
    cancel: Arc<AtomicBool>,
}

impl<T: Send + 'static> Job<T> {
    /// Runs `work` and repaints `ctx` when it is done.
    pub(crate) fn start(
        ctx: &egui::Context,
        work: impl FnOnce(&AtomicBool) -> Result<T, Failure> + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("probs-integration".into())
            .spawn(move || {
                let _ = tx.send(work(&stop));
                ctx.request_repaint();
            });
        if let Err(e) = spawned {
            let (tx, failed) = mpsc::channel();
            let _ = tx.send(Err(Failure::Other(e.to_string())));
            return Self { rx: failed, cancel };
        }
        Self { rx, cancel }
    }

    /// The result, once it is there.
    pub(crate) fn poll(&self) -> Option<Result<T, Failure>> {
        match self.rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err(Failure::Other("the call stopped".into())))
            }
        }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use probs_core::ids::SongId;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// A tiny HTTP server for one test: answers each request in turn with
    /// the next (status, extra headers, body), and records what was asked.
    fn server(answers: Vec<(u16, &'static str, &'static str)>) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
        let address = format!("http://{}", listener.local_addr().expect("address"));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for (status, headers, body) in answers {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut request = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    request.push_str(&line);
                }
                let _ = tx.send(request);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (address, rx)
    }

    fn connection(address: String) -> Connection {
        Connection {
            address,
            token: "vd_test".into(),
        }
    }

    #[test]
    fn setlists_come_with_their_songs_in_order() {
        let (address, asked) = server(vec![(
            200,
            "",
            r#"[{"id":7,"date":"2026-12-20T10:00:00","service_type":"Zondagochtend",
                "leader":"Anna","songs":[
                {"position":1,"title":"Second","tone":"D"},
                {"position":0,"title":"First","original_title":"Erste"}],"live":null}]"#,
        )]);
        let lists = setlists(&connection(address)).expect("reads");
        let request = asked.recv().expect("asked");
        assert!(request.starts_with("GET /api/external/v1/setlists?scope=upcoming"));
        assert!(request.contains("Bearer vd_test"), "{request}");
        assert_eq!(lists.len(), 1);
        let titles: Vec<_> = lists[0].songs.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["First", "Second"]);
        assert_eq!(
            lists[0].label(),
            ("Sun 20 Dec · 10:00".into(), "Zondagochtend · Anna".into())
        );
    }

    #[test]
    fn a_refused_token_and_errors_are_told_apart() {
        let (address, _asked) = server(vec![
            (
                401,
                "",
                r#"{"error":"Ongeldige of ontbrekende API-sleutel"}"#,
            ),
            (404, "", r#"{"error":"Not found"}"#),
        ]);
        assert_eq!(
            setlists(&connection(address.clone())),
            Err(Failure::Refused)
        );
        assert_eq!(
            services(&connection(address)),
            Err(Failure::Other("Not found (HTTP 404)".into()))
        );
    }

    #[test]
    fn a_sermon_is_read_until_vertaling_is_done() {
        let (address, asked) = server(vec![
            (
                202,
                "Retry-After: 1\r\n",
                r#"{"file":{},"status":"running"}"#,
            ),
            (
                200,
                "",
                r#"{"file":{"id":"id:abc","name":"Preek.docx"},"status":"done","references":[
                    {"reference":"Lukas 15:11-20","as_written":"Luk. 15:11-20","book":"LUK",
                     "chapter":15,"chapter_end":null,"verse_start":11,"verse_end":20,"kind":"reading"},
                    {"reference":"Mattheüs 5:43-6:4","book":"MAT","chapter":5,"chapter_end":6,
                     "verse_start":43,"verse_end":4,"kind":"quote"},
                    {"reference":"Johannes 3:16","book":"JHN","chapter":3,"verse_start":16,
                     "verse_end":null,"kind":"mention"},
                    {"reference":"Lukas 15:11-20","book":"LUK","chapter":15,"verse_start":11,
                     "verse_end":20,"kind":"mention"}]}"#,
            ),
        ]);
        let started = Instant::now();
        let refs =
            sermon_refs(&connection(address), "id:abc", &AtomicBool::new(false)).expect("reads");
        assert!(started.elapsed() >= Duration::from_millis(900), "waited");
        let first = asked.recv().expect("asked");
        assert!(
            first.starts_with("GET /api/v1/files/id:abc/bible-refs "),
            "{first}"
        );
        let specs: Vec<_> = refs.iter().map(BibleRef::spec).collect();
        assert_eq!(
            specs,
            [
                "LUK 15:11-15:20",
                "MAT 5:43-6:4",
                "JHN 3:16",
                "LUK 15:11-15:20"
            ]
        );
        let unique = unique_refs(refs);
        assert_eq!(unique.len(), 3);
        assert!(unique[0].is_reading());
    }

    #[test]
    fn songs_are_found_by_title_or_original_title() {
        let song = |title: &str| SongSummary {
            id: SongId::new(),
            title: title.into(),
            authors: String::new(),
        };
        let library = [
            song("Amazing Grace"),
            song("Heer, U bent mijn leven"),
            song("Tienduizend redenen"),
        ];
        let wanted = |title: &str, original: Option<&str>| SetlistSong {
            position: 0,
            title: title.into(),
            original_title: original.map(Into::into),
        };
        let found = match_songs(
            &[
                wanted("heer u bent mijn Leven!", None),
                wanted("Tien duizend redenen", Some("Tienduizend Redenen")),
                wanted("Unknown", None),
                wanted("Genade zo oneindig groot", Some("Amazing grace")),
            ],
            &library,
        );
        let titles: Vec<_> = found
            .iter()
            .map(|f| f.song().map(|s| s.title.as_str()))
            .collect();
        assert_eq!(
            titles,
            [
                Some("Heer, U bent mijn leven"),
                Some("Tienduizend redenen"),
                None,
                Some("Amazing Grace")
            ]
        );
        assert!(found.iter().all(|f| !matches!(f, Found::Close(_))));
    }

    /// FB-49: a title that is not the same finds the closest one, if it is
    /// close enough.
    #[test]
    fn a_title_finds_the_closest_song() {
        let song = |title: &str| SongSummary {
            id: SongId::new(),
            title: title.into(),
            authors: String::new(),
        };
        let library = [
            song("Heer, U bent mijn leven"),
            song("Heer ik kom tot U"),
            song("Tienduizend redenen"),
            song("Wat een vriend"),
        ];
        let wanted = |title: &str| SetlistSong {
            position: 0,
            title: title.into(),
            original_title: None,
        };
        let found = match_songs(
            &[
                wanted("Heer, jij bent mijn leven"),
                wanted("Opwekking 733 - Tienduizend redenen"),
                wanted("Tienduizend redene"),
                wanted("Groot is uw trouw"),
                wanted("Heer"),
            ],
            &library,
        );
        let close = |f: &Found| match f {
            Found::Close(s) => Some(s.title.clone()),
            _ => None,
        };
        let titles: Vec<_> = found.iter().map(close).collect();
        assert_eq!(
            titles,
            [
                Some("Heer, U bent mijn leven".into()),
                Some("Tienduizend redenen".into()),
                Some("Tienduizend redenen".into()),
                None,
                None
            ]
        );
        assert_eq!(found[3], Found::Missing);
    }

    #[test]
    fn a_change_is_told_in_local_time_and_days() {
        let zone = jiff::tz::TimeZone::UTC;
        let today = jiff::civil::date(2026, 12, 16);
        assert_eq!(
            changed("2026-12-11T22:14:03Z", &zone, today),
            Some(("Fri 11 Dec · 22:14".into(), 5))
        );
        assert_eq!(
            changed("2026-12-16T08:00:00", &zone, today),
            Some(("Wed 16 Dec · 08:00".into(), 0))
        );
        assert_eq!(changed("yesterday", &zone, today), None);
    }

    #[test]
    fn addresses_are_cleaned_and_ids_encoded() {
        assert_eq!(
            clean_address(" https://voordienst.example.nl/ "),
            Some("https://voordienst.example.nl".into())
        );
        assert_eq!(clean_address("voordienst.example.nl"), None);
        assert_eq!(clean_address("https://"), None);
        assert_eq!(encode("id:Hc4k Q/2"), "id:Hc4k%20Q%2F2");
        assert_eq!(
            when("2026-12-24T19:30:00").as_deref(),
            Some("Thu 24 Dec · 19:30")
        );
        assert_eq!(when("2027-01-03").as_deref(), Some("Sun 3 Jan"));
        assert_eq!(when("soon"), None);
    }
}
