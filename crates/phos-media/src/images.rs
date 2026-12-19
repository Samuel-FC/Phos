//! Image files with live reload (M2-05).
//!
//! The [`ImageLoader`] keeps every wanted image decoded and current:
//!
//! - It watches each file's *parent directory*, because Dropbox and most
//!   editors replace a file by renaming a new one over it.
//! - Changes are debounced briefly, then the file is decoded again on the
//!   loader thread. A file that is still being written (it fails to decode,
//!   or changes while it is read) is retried with backoff; the last good
//!   image stays on screen meanwhile.
//! - A Dropbox online-only placeholder is never read, which would start a
//!   download of every such file: it is reported as [`MediaStatus::OnlineOnly`].
//! - Missing files are checked again every few seconds, in case the watcher
//!   misses them appearing (e.g. their folder did not exist yet).
//! - A file is wanted by its path, and only that path (FB-50): when it is
//!   moved, renamed or deleted, its picture is dropped (layers showing it
//!   go transparent) and it is [`MediaStatus::Missing`] until a file
//!   appears at that path again. Shown files are also checked every few
//!   seconds, in case the watcher misses a change.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Receiver, Sender};
use notify::event::{AccessKind, AccessMode, EventKind};
use notify::{RecursiveMode, Watcher as _};

/// Decoded pixels: sRGB, straight alpha, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The file is incomplete or changing: try again shortly.
    Incomplete,
    /// The file cannot be decoded (not an image, unsupported, damaged).
    Unreadable(String),
}

/// Turns an image file into pixels. Platform crates implement it (ImageIO on
/// macOS).
pub trait ImageDecoder: Send + Sync + 'static {
    fn decode(&self, path: &Path) -> Result<DecodedImage, DecodeError>;

    /// Whether the file is a cloud placeholder whose contents are not on this
    /// computer (reading it would download it).
    fn is_online_only(&self, _path: &Path) -> bool {
        false
    }

    /// The image's shape as shown (orientation applied): its width and
    /// height, or a smaller size with the same proportions (FB-44).
    fn shape(&self, path: &Path) -> Option<[u32; 2]> {
        self.decode(path).ok().map(|d| [d.width, d.height])
    }
}

/// What the operator should know about an image file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaStatus {
    Loading,
    Ready,
    Missing,
    /// A Dropbox (or iCloud) online-only file: make it available offline.
    OnlineOnly,
    Unreadable(String),
}

/// Sent by the loader thread.
#[derive(Clone, Debug)]
pub enum MediaUpdate {
    /// New or changed pixels for an image file.
    Image { path: PathBuf, image: DecodedImage },
    /// Drop the pixels of an image file: it is no longer wanted, or its
    /// file is gone from its path (FB-50).
    Gone(PathBuf),
    /// Some [`MediaStatus`] changed.
    Status,
}

/// How long to wait after a change before reading the file.
const DEBOUNCE: Duration = Duration::from_millis(60);
/// Retries of a file that is still being written: 50 ms doubling to 1.6 s.
const RETRIES: u32 = 7;
/// How often missing and online-only files are checked without an event.
const RECHECK: Duration = Duration::from_secs(3);
/// A file changed this recently may still be being written: it must end
/// where its format says it does before it is decoded.
const FRESH: Duration = Duration::from_secs(5);
/// How long a shown picture stays after its file went away, in case the
/// file is being replaced by deleting it and writing it anew.
const MISSING_GRACE: Duration = Duration::from_millis(250);

/// A file's size and modification time, to notice a change.
type Stamp = (u64, Option<SystemTime>);

enum Message {
    Want(Vec<PathBuf>),
    Changed(Vec<PathBuf>),
    Rescan,
    Stop,
}

pub type Statuses = Arc<Mutex<HashMap<PathBuf, MediaStatus>>>;

/// Keeps a set of image files decoded and up to date (see the module docs).
pub struct ImageLoader {
    tx: Sender<Message>,
    thread: Option<JoinHandle<()>>,
    statuses: Statuses,
}

impl ImageLoader {
    pub fn start(decoder: Arc<dyn ImageDecoder>, sink: Box<dyn Fn(MediaUpdate) + Send>) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let statuses: Statuses = Arc::default();
        let events = tx.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let message = match event {
                Ok(event) if event.need_rescan() => Message::Rescan,
                // Reading a file is an event too on Linux (inotify): our own
                // reads must not trigger another read. Only "closed after
                // writing" matters.
                Ok(event)
                    if matches!(event.kind, EventKind::Access(kind)
                        if kind != AccessKind::Close(AccessMode::Write)) =>
                {
                    return;
                }
                Ok(event) => Message::Changed(event.paths),
                Err(_) => Message::Rescan,
            };
            let _ = events.send(message);
        });
        if let Err(e) = &watcher {
            tracing::warn!(error = %e, "file watching is unavailable; images reload every few seconds");
        }
        let worker = Worker {
            decoder,
            sink,
            statuses: Arc::clone(&statuses),
            watcher: watcher.ok(),
            files: HashMap::new(),
            dirs: HashMap::new(),
            verified: Instant::now(),
        };
        let thread = std::thread::Builder::new()
            .name("phos-images".into())
            .spawn(move || worker.run(&rx))
            .ok();
        Self {
            tx,
            thread,
            statuses,
        }
    }

    /// The images to keep loaded; others are dropped ([`MediaUpdate::Gone`]).
    pub fn set_wanted(&self, paths: impl IntoIterator<Item = PathBuf>) {
        let _ = self.tx.send(Message::Want(paths.into_iter().collect()));
    }

    pub fn statuses(&self) -> HashMap<PathBuf, MediaStatus> {
        self.statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for ImageLoader {
    fn drop(&mut self) {
        let _ = self.tx.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct File {
    status: MediaStatus,
    /// When to read it next.
    due: Option<Instant>,
    attempts: u32,
    /// The directory it is watched through (canonical), if watched.
    dir: Option<PathBuf>,
    /// Its pixels were sent and not dropped since.
    shown: bool,
    /// The file as it was when last read, while it is shown.
    seen: Option<Stamp>,
}

struct Worker {
    decoder: Arc<dyn ImageDecoder>,
    sink: Box<dyn Fn(MediaUpdate) + Send>,
    statuses: Statuses,
    watcher: Option<notify::RecommendedWatcher>,
    files: HashMap<PathBuf, File>,
    /// Watched directories (canonical) and how many wanted files are in each.
    dirs: HashMap<PathBuf, usize>,
    /// When the shown files were last checked without an event.
    verified: Instant,
}

impl Worker {
    fn run(mut self, rx: &Receiver<Message>) {
        loop {
            let next = self.files.values().filter_map(|f| f.due).min();
            let timeout = next.map_or(RECHECK, |at| at.saturating_duration_since(Instant::now()));
            match rx.recv_timeout(timeout) {
                Ok(Message::Stop) => return,
                Ok(Message::Want(paths)) => self.want(paths),
                Ok(Message::Changed(paths)) => self.changed(&paths),
                Ok(Message::Rescan) => {
                    let soon = Instant::now() + DEBOUNCE;
                    for file in self.files.values_mut() {
                        file.due = Some(soon);
                        file.attempts = 0;
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
            }
            if self.verified.elapsed() >= RECHECK {
                self.verify();
            }
            self.load_due();
        }
    }

    /// Schedules the shown files that changed or went away without an
    /// event (the watcher can miss one, or be unavailable).
    fn verify(&mut self) {
        self.verified = Instant::now();
        for (path, file) in &mut self.files {
            if file.shown && file.due.is_none() && stamp(path) != file.seen {
                file.due = Some(Instant::now());
                file.attempts = 0;
            }
        }
    }

    fn want(&mut self, paths: Vec<PathBuf>) {
        let wanted: HashSet<PathBuf> = paths.into_iter().collect();
        let gone: Vec<PathBuf> = self
            .files
            .keys()
            .filter(|p| !wanted.contains(*p))
            .cloned()
            .collect();
        for path in gone {
            if let Some(file) = self.files.remove(&path) {
                self.unwatch(file.dir.as_deref());
            }
            self.set_status(&path, None);
            (self.sink)(MediaUpdate::Gone(path));
        }
        for path in wanted {
            if self.files.contains_key(&path) {
                continue;
            }
            let dir = self.watch(&path);
            self.files.insert(
                path.clone(),
                File {
                    status: MediaStatus::Loading,
                    due: Some(Instant::now()),
                    attempts: 0,
                    dir,
                    shown: false,
                    seen: None,
                },
            );
            self.set_status(&path, Some(MediaStatus::Loading));
        }
    }

    /// Watches the file's parent directory; returns it (canonical).
    fn watch(&mut self, path: &Path) -> Option<PathBuf> {
        let dir = path.parent()?.canonicalize().ok()?;
        let watcher = self.watcher.as_mut()?;
        let count = self.dirs.entry(dir.clone()).or_insert(0);
        if *count == 0
            && let Err(e) = watcher.watch(&dir, RecursiveMode::NonRecursive)
        {
            tracing::warn!(dir = %dir.display(), error = %e, "cannot watch a media folder");
            self.dirs.remove(&dir);
            return None;
        }
        *count += 1;
        Some(dir)
    }

    fn unwatch(&mut self, dir: Option<&Path>) {
        let Some(dir) = dir else { return };
        if let Some(count) = self.dirs.get_mut(dir) {
            *count -= 1;
            if *count == 0 {
                self.dirs.remove(dir);
                if let Some(watcher) = &mut self.watcher {
                    let _ = watcher.unwatch(dir);
                }
            }
        }
    }

    /// A watcher event: schedule the wanted files it touches.
    fn changed(&mut self, paths: &[PathBuf]) {
        let soon = Instant::now() + DEBOUNCE;
        for (path, file) in &mut self.files {
            let Some(dir) = &file.dir else { continue };
            let touched = paths
                .iter()
                .any(|p| p.parent() == Some(dir.as_path()) && p.file_name() == path.file_name());
            if touched {
                file.due = Some(soon);
                file.attempts = 0;
            }
        }
    }

    fn load_due(&mut self) {
        let now = Instant::now();
        let due: Vec<PathBuf> = self
            .files
            .iter()
            .filter(|(_, f)| f.due.is_some_and(|at| at <= now))
            .map(|(p, _)| p.clone())
            .collect();
        for path in due {
            self.load(&path);
        }
    }

    fn load(&mut self, path: &Path) {
        // A folder that did not exist before may exist now.
        if self.files.get(path).is_some_and(|f| f.dir.is_none()) {
            let dir = self.watch(path);
            if let Some(file) = self.files.get_mut(path) {
                file.dir = dir;
            }
        }
        let (status, retry, read) = self.read(path);
        let Some(file) = self.files.get_mut(path) else {
            return;
        };
        let now = Instant::now();
        // A shown picture whose file went away stays a moment, in case the
        // file is being replaced (deleted, then written anew).
        if status == MediaStatus::Missing && file.shown && file.attempts == 0 {
            file.attempts = 1;
            file.due = Some(now + MISSING_GRACE);
            return;
        }
        file.due = match (&status, retry) {
            (_, true) if file.attempts < RETRIES => {
                file.attempts += 1;
                Some(now + Duration::from_millis(25 << file.attempts))
            }
            (MediaStatus::Missing | MediaStatus::OnlineOnly, _) => Some(now + RECHECK),
            _ => None,
        };
        // While retrying, a file keeps its last status (and image).
        if retry && file.due.is_some() {
            return;
        }
        let status = match (status, retry) {
            (MediaStatus::Loading, true) => {
                MediaStatus::Unreadable("the file keeps changing or is incomplete".into())
            }
            (status, _) => status,
        };
        if status == MediaStatus::Ready {
            file.shown = true;
            file.attempts = 0;
        }
        // What was read, so `verify` looks again only after a change.
        file.seen = read;
        // Gone from its path (FB-50): the picture goes too, and the layers
        // showing it go transparent until a file is there again.
        if status == MediaStatus::Missing && file.shown {
            file.shown = false;
            file.seen = None;
            (self.sink)(MediaUpdate::Gone(path.to_path_buf()));
        }
        if file.status != status {
            file.status = status.clone();
            self.set_status(path, Some(status));
        }
    }

    /// Reads the file once: the resulting status, whether to retry, and
    /// the file as it was read.
    fn read(&self, path: &Path) -> (MediaStatus, bool, Option<Stamp>) {
        let Some(before) = stamp(path) else {
            return (MediaStatus::Missing, false, None);
        };
        let (status, retry) = self.decode(path, before);
        (status, retry, Some(before))
    }

    /// Decodes the file, which looked like `before`: the resulting status,
    /// and whether to retry.
    fn decode(&self, path: &Path, before: Stamp) -> (MediaStatus, bool) {
        if self.decoder.is_online_only(path) {
            return (MediaStatus::OnlineOnly, false);
        }
        let fresh = before
            .1
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|age| age < FRESH);
        if fresh && !looks_complete(path) {
            return (MediaStatus::Loading, true);
        }
        match self.decoder.decode(path) {
            // A file that changed while it was read may be torn.
            Ok(_) if stamp(path) != Some(before) => (MediaStatus::Loading, true),
            Ok(image) => {
                (self.sink)(MediaUpdate::Image {
                    path: path.to_path_buf(),
                    image,
                });
                (MediaStatus::Ready, false)
            }
            Err(DecodeError::Incomplete) => (MediaStatus::Loading, true),
            Err(DecodeError::Unreadable(why)) => {
                // Could be a half-written file whose header is not there yet:
                // retry a few times before believing it.
                if fresh {
                    (MediaStatus::Loading, true)
                } else {
                    (MediaStatus::Unreadable(why), false)
                }
            }
        }
    }

    fn set_status(&self, path: &Path, status: Option<MediaStatus>) {
        {
            let mut statuses = self.statuses.lock().unwrap_or_else(PoisonError::into_inner);
            match status {
                Some(status) => statuses.insert(path.to_path_buf(), status),
                None => statuses.remove(path),
            };
        }
        (self.sink)(MediaUpdate::Status);
    }
}

/// Whether a file of a known format ends where its format says it does, so
/// a file still being written in place is not shown half-drawn (decoders
/// happily draw what is there). Unknown formats pass.
pub fn looks_complete(path: &Path) -> bool {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return false;
    };
    let mut head = [0u8; 12];
    if len < 12 || file.read_exact(&mut head).is_err() {
        return false;
    }
    let mut ends_with = |marker: &[u8]| {
        let mut tail = vec![0u8; marker.len()];
        file.seek(SeekFrom::End(-(marker.len() as i64))).is_ok()
            && file.read_exact(&mut tail).is_ok()
            && tail == marker
    };
    match head {
        [0x89, b'P', b'N', b'G', ..] => {
            ends_with(&[0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82])
        }
        [0xFF, 0xD8, ..] => ends_with(&[0xFF, 0xD9]),
        [b'G', b'I', b'F', ..] => ends_with(&[0x3B]),
        // ISO base media (HEIC, HEIF, AVIF): the top-level boxes must add
        // up to the file length.
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => {
            let mut pos = 0u64;
            while pos < len {
                let mut header = [0u8; 16];
                if file.seek(SeekFrom::Start(pos)).is_err()
                    || file.read_exact(&mut header[..8]).is_err()
                {
                    return false;
                }
                let size = match u32::from_be_bytes([header[0], header[1], header[2], header[3]]) {
                    0 => return true, // the last box runs to the end
                    1 => {
                        if file.read_exact(&mut header[8..]).is_err() {
                            return false;
                        }
                        u64::from_be_bytes([
                            header[8], header[9], header[10], header[11], header[12], header[13],
                            header[14], header[15],
                        ])
                    }
                    size => u64::from(size),
                };
                if size < 8 {
                    return false;
                }
                pos = pos.saturating_add(size);
            }
            pos == len
        }
        _ => true,
    }
}

/// Size and modification time, to notice a file changing while it is read.
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file().then(|| (meta.len(), meta.modified().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for ImageIO: PNG through the `png` crate.
    struct PngDecoder;

    impl ImageDecoder for PngDecoder {
        fn decode(&self, path: &Path) -> Result<DecodedImage, DecodeError> {
            let file =
                std::fs::File::open(path).map_err(|e| DecodeError::Unreadable(e.to_string()))?;
            let decoder = png::Decoder::new(std::io::BufReader::new(file));
            let mut reader = decoder.read_info().map_err(|_| DecodeError::Incomplete)?;
            let size = reader.output_buffer_size().ok_or(DecodeError::Incomplete)?;
            let mut rgba = vec![0; size];
            let info = reader
                .next_frame(&mut rgba)
                .map_err(|_| DecodeError::Incomplete)?;
            Ok(DecodedImage {
                width: info.width,
                height: info.height,
                rgba: Arc::new(rgba),
            })
        }

        fn is_online_only(&self, path: &Path) -> bool {
            path.extension().is_some_and(|e| e == "cloud")
        }
    }

    fn png_bytes(rgba: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("header");
            writer.write_image_data(&rgba.repeat(4)).expect("data");
        }
        out
    }

    fn start() -> (ImageLoader, Receiver<MediaUpdate>) {
        let (tx, rx) = crossbeam_channel::unbounded();
        let loader = ImageLoader::start(
            Arc::new(PngDecoder),
            Box::new(move |u| {
                let _ = tx.send(u);
            }),
        );
        (loader, rx)
    }

    /// Waits for the next image of `path`; returns its first pixel.
    fn next_image(rx: &Receiver<MediaUpdate>, path: &Path, within: Duration) -> Option<[u8; 4]> {
        let deadline = Instant::now() + within;
        while let Ok(update) = rx.recv_deadline(deadline) {
            if let MediaUpdate::Image { path: p, image } = update
                && p == path
            {
                return Some([image.rgba[0], image.rgba[1], image.rgba[2], image.rgba[3]]);
            }
        }
        None
    }

    /// The next image of `path` that differs from `before`: a late file
    /// event of an earlier write may deliver the old picture once more.
    fn next_new_image(
        rx: &Receiver<MediaUpdate>,
        path: &Path,
        before: [u8; 4],
        within: Duration,
    ) -> Option<[u8; 4]> {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match next_image(rx, path, left)? {
                same if same == before => continue,
                other => return Some(other),
            }
        }
    }

    #[test]
    fn knows_when_png_jpeg_and_heif_files_are_complete() {
        let dir = temp_dir("complete");
        let check = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).expect("write");
            looks_complete(&path)
        };
        let png = png_bytes([1, 2, 3, 255]);
        assert!(check("a.png", &png));
        assert!(!check("b.png", &png[..png.len() - 3]));
        let jpeg = [&[0xFF, 0xD8, 0xFF, 0xE0][..], &[0u8; 20], &[0xFF, 0xD9]].concat();
        assert!(check("a.jpg", &jpeg));
        assert!(!check("b.jpg", &jpeg[..jpeg.len() - 1]));
        // ftyp (16 bytes) + mdat (24 bytes).
        let mut heif = Vec::new();
        heif.extend_from_slice(&16u32.to_be_bytes());
        heif.extend_from_slice(b"ftypheic\0\0\0\0");
        heif.extend_from_slice(&24u32.to_be_bytes());
        heif.extend_from_slice(b"mdat");
        heif.extend_from_slice(&[7; 16]);
        assert!(check("a.heic", &heif));
        assert!(!check("b.heic", &heif[..30]));
        assert!(check("notes.txt", b"anything else passes"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("phos-media-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// The status once a late file event has been dealt with (it may set
    /// Loading for a moment).
    fn settled(loader: &ImageLoader, path: &Path) -> Option<MediaStatus> {
        settled_as(loader, path, MediaStatus::Ready)
    }

    /// The status once it is `want`, or whatever it is after 2 s: the status
    /// can change a moment after the picture's message arrives.
    fn settled_as(loader: &ImageLoader, path: &Path, want: MediaStatus) -> Option<MediaStatus> {
        let deadline = Instant::now() + Duration::from_secs(2);
        while loader.statuses().get(path) != Some(&want) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        loader.statuses().get(path).cloned()
    }

    #[test]
    fn loads_and_reloads_on_atomic_replace_and_partial_writes() {
        let dir = temp_dir("reload");
        let path = dir.join("slide.png");
        std::fs::write(&path, png_bytes([255, 0, 0, 255])).expect("write");
        let (loader, rx) = start();
        loader.set_wanted([path.clone()]);
        assert_eq!(
            next_image(&rx, &path, Duration::from_secs(5)),
            Some([255, 0, 0, 255])
        );
        // A late event of the first write may read the file once more.
        assert_eq!(settled(&loader, &path), Some(MediaStatus::Ready));

        // Replaced the way Dropbox does it: written elsewhere, renamed over.
        std::thread::sleep(Duration::from_millis(200));
        let tmp = dir.join(".slide.png.tmp");
        std::fs::write(&tmp, png_bytes([0, 0, 255, 255])).expect("write");
        let replaced = Instant::now();
        std::fs::rename(&tmp, &path).expect("rename");
        assert_eq!(
            next_new_image(&rx, &path, [255, 0, 0, 255], Duration::from_secs(5)),
            Some([0, 0, 255, 255])
        );
        eprintln!("atomic replace shown after {:?}", replaced.elapsed());

        // Written in place in two halves: the first half fails and is
        // retried; the finished file is shown.
        let full = png_bytes([0, 255, 0, 255]);
        std::fs::write(&path, &full[..full.len() / 2]).expect("write");
        std::thread::sleep(Duration::from_millis(150));
        std::fs::write(&path, &full).expect("write");
        assert_eq!(
            next_new_image(&rx, &path, [0, 0, 255, 255], Duration::from_secs(5)),
            Some([0, 255, 0, 255])
        );
        // A late event of the second write may read the file once more.
        assert_eq!(settled(&loader, &path), Some(MediaStatus::Ready));

        // No longer wanted: freed.
        loader.set_wanted([]);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut gone = false;
        while let Ok(update) = rx.recv_deadline(deadline) {
            if matches!(&update, MediaUpdate::Gone(p) if *p == path) {
                gone = true;
                break;
            }
        }
        assert!(gone);
        drop(loader);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Waits for `path`'s picture to be dropped.
    fn dropped(rx: &Receiver<MediaUpdate>, path: &Path, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        while let Ok(update) = rx.recv_deadline(deadline) {
            if matches!(&update, MediaUpdate::Gone(p) if p == path) {
                return true;
            }
        }
        false
    }

    #[test]
    fn a_moved_file_is_not_followed_and_a_new_one_at_its_path_shows() {
        // Samuel's workflow (FB-50): show Afbeeldingen/image5.jpg, move it
        // to Archief/, later put a new image5.jpg in Afbeeldingen.
        let dir = temp_dir("moved");
        let archive = dir.join("Archief");
        std::fs::create_dir_all(&archive).expect("archive");
        let path = dir.join("image5.png");
        std::fs::write(&path, png_bytes([255, 0, 0, 255])).expect("write");
        let (loader, rx) = start();
        loader.set_wanted([path.clone()]);
        assert_eq!(
            next_image(&rx, &path, Duration::from_secs(5)),
            Some([255, 0, 0, 255])
        );
        assert_eq!(settled(&loader, &path), Some(MediaStatus::Ready));

        std::fs::rename(&path, archive.join("image5.png")).expect("move");
        assert!(
            dropped(&rx, &path, Duration::from_secs(8)),
            "the picture of a moved file stays"
        );
        assert_eq!(
            settled_as(&loader, &path, MediaStatus::Missing),
            Some(MediaStatus::Missing)
        );

        std::fs::write(&path, png_bytes([0, 255, 0, 255])).expect("write");
        assert_eq!(
            next_image(&rx, &path, Duration::from_secs(8)),
            Some([0, 255, 0, 255]),
            "the new file at the path is not found"
        );
        assert_eq!(settled(&loader, &path), Some(MediaStatus::Ready));
        drop(loader);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_replaced_by_delete_and_write_keeps_its_picture_meanwhile() {
        let dir = temp_dir("rewrite");
        let path = dir.join("slide.png");
        std::fs::write(&path, png_bytes([255, 0, 0, 255])).expect("write");
        let (loader, rx) = start();
        loader.set_wanted([path.clone()]);
        assert_eq!(
            next_image(&rx, &path, Duration::from_secs(5)),
            Some([255, 0, 0, 255])
        );
        assert_eq!(settled(&loader, &path), Some(MediaStatus::Ready));

        std::fs::remove_file(&path).expect("delete");
        std::thread::sleep(Duration::from_millis(80));
        std::fs::write(&path, png_bytes([0, 0, 255, 255])).expect("write");
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut shown = None;
        while let Ok(update) = rx.recv_deadline(deadline) {
            match update {
                MediaUpdate::Gone(p) if p == path => panic!("dropped during a rewrite"),
                MediaUpdate::Image { path: p, image } if p == path && image.rgba[2] == 255 => {
                    shown = Some(image.rgba[2]);
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(shown, Some(255));
        drop(loader);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reports_missing_and_online_only_files_and_picks_up_new_ones() {
        let dir = temp_dir("missing");
        let missing = dir.join("later.png");
        let cloud = dir.join("big.cloud");
        std::fs::write(&cloud, b"placeholder").expect("write");
        let (loader, rx) = start();
        loader.set_wanted([missing.clone(), cloud.clone()]);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let statuses = loader.statuses();
            if statuses.get(&missing) == Some(&MediaStatus::Missing)
                && statuses.get(&cloud) == Some(&MediaStatus::OnlineOnly)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(loader.statuses().get(&missing), Some(&MediaStatus::Missing));
        assert_eq!(
            loader.statuses().get(&cloud),
            Some(&MediaStatus::OnlineOnly)
        );

        std::fs::write(&missing, png_bytes([9, 9, 9, 255])).expect("write");
        assert_eq!(
            next_image(&rx, &missing, Duration::from_secs(8)),
            Some([9, 9, 9, 255])
        );
        drop(loader);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
