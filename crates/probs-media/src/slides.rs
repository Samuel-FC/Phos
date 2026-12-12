//! Slideshow folders (M2-12): the images of each wanted folder in name order,
//! listed again when files are added, removed or renamed there (e.g. by the
//! media team in Dropbox). The files themselves are decoded and reloaded by
//! the [`crate::ImageLoader`]; this only says which files make up a show.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use notify::event::{AccessKind, AccessMode, EventKind};
use notify::{RecursiveMode, Watcher as _};

/// The images of a folder, in show order.
pub type Listing = Arc<Vec<PathBuf>>;

/// Called with a folder and its new listing.
pub type ListingSink = Box<dyn Fn(&Path, Listing) + Send>;

/// Extensions of the images a slideshow shows (lower case).
pub const IMAGE_EXTENSIONS: [&str; 10] = [
    "png", "jpg", "jpeg", "heic", "heif", "gif", "tif", "tiff", "webp", "bmp",
];

/// Changes arrive in bursts (a copy of many files): wait this long after the
/// last one before listing again.
const SETTLE: Duration = Duration::from_millis(150);
/// Folders are listed again this often anyway: a missing folder may appear,
/// and a watch can miss events.
const RESCAN: Duration = Duration::from_secs(3);

enum Message {
    Wanted(Vec<PathBuf>),
    Changed(Vec<PathBuf>),
    Stop,
}

/// Lists and watches slideshow folders. Dropping it stops its thread.
pub struct SlideFolders {
    tx: Sender<Message>,
    listings: Arc<Mutex<HashMap<PathBuf, Listing>>>,
    thread: Option<JoinHandle<()>>,
}

impl SlideFolders {
    /// `sink` is called (from the worker thread) with a folder and its new
    /// listing whenever that changes, and once for each folder when first
    /// listed.
    pub fn start(sink: ListingSink) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let events = tx.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let message = match event {
                // Reading a file is an event too on Linux (inotify).
                Ok(event)
                    if matches!(event.kind, EventKind::Access(kind)
                        if kind != AccessKind::Close(AccessMode::Write)) =>
                {
                    return;
                }
                Ok(event) => Message::Changed(event.paths),
                Err(_) => Message::Changed(Vec::new()),
            };
            let _ = events.send(message);
        })
        .map_err(|e| tracing::warn!("slideshow folders are not watched: {e}"))
        .ok();
        let listings: Arc<Mutex<HashMap<PathBuf, Listing>>> = Arc::default();
        let worker = Worker {
            watcher,
            watched: HashMap::new(),
            wanted: BTreeSet::new(),
            dirty: BTreeSet::new(),
            settle_at: None,
            listings: Arc::clone(&listings),
            sink,
        };
        let thread = std::thread::Builder::new()
            .name("probs-slides".into())
            .spawn(move || worker.run(&rx))
            .ok();
        Self {
            tx,
            listings,
            thread,
        }
    }

    /// The folders to list and watch; the others are forgotten.
    pub fn set_wanted(&self, folders: impl IntoIterator<Item = PathBuf>) {
        let _ = self.tx.send(Message::Wanted(folders.into_iter().collect()));
    }

    /// The current listing of every wanted folder.
    pub fn listings(&self) -> HashMap<PathBuf, Listing> {
        self.listings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for SlideFolders {
    fn drop(&mut self) {
        let _ = self.tx.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Worker {
    watcher: Option<notify::RecommendedWatcher>,
    /// Watched folders: canonical path → the wanted folder (as given).
    watched: HashMap<PathBuf, PathBuf>,
    wanted: BTreeSet<PathBuf>,
    dirty: BTreeSet<PathBuf>,
    settle_at: Option<Instant>,
    listings: Arc<Mutex<HashMap<PathBuf, Listing>>>,
    sink: ListingSink,
}

impl Worker {
    fn run(mut self, rx: &Receiver<Message>) {
        let mut next_rescan = Instant::now() + RESCAN;
        loop {
            let wake = self.settle_at.map_or(next_rescan, |s| s.min(next_rescan));
            match rx.recv_timeout(wake.saturating_duration_since(Instant::now())) {
                Ok(Message::Stop) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    break;
                }
                Ok(Message::Wanted(folders)) => self.want(folders),
                Ok(Message::Changed(paths)) => self.changed(&paths),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            }
            let now = Instant::now();
            if self.settle_at.is_some_and(|s| now >= s) {
                self.settle_at = None;
                for folder in std::mem::take(&mut self.dirty) {
                    self.list(&folder);
                }
            }
            if now >= next_rescan {
                next_rescan = now + RESCAN;
                // A folder that appeared (or came back) gets watched too.
                let unwatched: Vec<PathBuf> = self
                    .wanted
                    .iter()
                    .filter(|f| !self.watched.values().any(|w| w == *f))
                    .cloned()
                    .collect();
                for folder in unwatched {
                    self.watch(&folder);
                }
                for folder in self.wanted.clone() {
                    self.list(&folder);
                }
            }
        }
    }

    fn want(&mut self, folders: Vec<PathBuf>) {
        let folders: BTreeSet<PathBuf> = folders.into_iter().collect();
        let gone: Vec<PathBuf> = self.wanted.difference(&folders).cloned().collect();
        for folder in gone {
            let canonical: Vec<PathBuf> = self
                .watched
                .iter()
                .filter(|(_, w)| **w == folder)
                .map(|(c, _)| c.clone())
                .collect();
            for c in canonical {
                if let Some(watcher) = &mut self.watcher {
                    let _ = watcher.unwatch(&c);
                }
                self.watched.remove(&c);
            }
            self.listings
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&folder);
        }
        let new: Vec<PathBuf> = folders.difference(&self.wanted).cloned().collect();
        self.wanted = folders;
        for folder in new {
            self.watch(&folder);
            self.list(&folder);
        }
    }

    fn watch(&mut self, folder: &Path) {
        let (Some(watcher), Ok(canonical)) = (&mut self.watcher, folder.canonicalize()) else {
            return;
        };
        if self.watched.contains_key(&canonical) {
            return;
        }
        match watcher.watch(&canonical, RecursiveMode::NonRecursive) {
            Ok(()) => {
                self.watched.insert(canonical, folder.to_path_buf());
            }
            Err(e) => tracing::warn!(folder = %folder.display(), "not watched: {e}"),
        }
    }

    fn changed(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            // The watcher lost track: list everything again.
            self.dirty.extend(self.wanted.iter().cloned());
        }
        for path in paths {
            let dir = path.parent().unwrap_or(path);
            for candidate in [dir, path.as_path()] {
                if let Some(folder) = self.watched.get(candidate) {
                    self.dirty.insert(folder.clone());
                }
            }
        }
        if !self.dirty.is_empty() {
            self.settle_at = Some(Instant::now() + SETTLE);
        }
    }

    /// Lists a folder and reports it when it changed.
    fn list(&mut self, folder: &Path) {
        let listing = list_images(folder);
        let mut listings = self.listings.lock().unwrap_or_else(PoisonError::into_inner);
        if listings.get(folder).is_some_and(|old| **old == listing) {
            return;
        }
        let listing: Listing = Arc::new(listing);
        listings.insert(folder.to_path_buf(), Arc::clone(&listing));
        drop(listings);
        (self.sink)(folder, listing);
    }
}

/// The images directly in `folder`, in natural name order ("2" before
/// "10"). Hidden files and the partial files of downloads and syncs are
/// left out. A missing folder has none.
pub fn list_images(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| is_slide(p))
        .collect();
    files.sort_by(|a, b| natural_cmp(&file_name(a), &file_name(b)));
    files
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_slide(path: &Path) -> bool {
    let name = file_name(path);
    if name.starts_with('.') || name.starts_with('~') {
        return false;
    }
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.as_str()))
}

/// Compares names with runs of digits as numbers: "slide 2" < "slide 10".
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits
                };
                let (da, db) = (take(&mut a), take(&mut b));
                let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                let order = ta
                    .len()
                    .cmp(&tb.len())
                    .then_with(|| ta.cmp(tb))
                    .then_with(|| da.len().cmp(&db.len()));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("probs-slides-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn names(listing: &[PathBuf]) -> Vec<String> {
        listing.iter().map(|p| file_name(p)).collect()
    }

    #[test]
    fn names_sort_naturally() {
        let mut names = vec![
            "slide 10.png",
            "Slide 2.png",
            "slide 1.png",
            "a.png",
            "slide 02.png",
        ];
        names.sort_by(|a, b| natural_cmp(&a.to_lowercase(), &b.to_lowercase()));
        assert_eq!(
            names,
            [
                "a.png",
                "slide 1.png",
                "Slide 2.png",
                "slide 02.png",
                "slide 10.png"
            ]
        );
    }

    #[test]
    fn lists_only_images_and_follows_the_folder() {
        let dir = temp_dir("follow");
        for name in ["10.jpg", "2.PNG", "notes.txt", ".hidden.png", "~lock.png"] {
            std::fs::write(dir.join(name), b"x").expect("write");
        }
        std::fs::create_dir(dir.join("sub.png")).expect("dir");
        assert_eq!(names(&list_images(&dir)), ["2.png", "10.jpg"]);
        assert!(list_images(&dir.join("missing")).is_empty());

        let (tx, rx) = crossbeam_channel::unbounded();
        let folders = SlideFolders::start(Box::new(move |folder, listing| {
            let _ = tx.send((folder.to_path_buf(), listing));
        }));
        folders.set_wanted([dir.clone()]);
        let (folder, first) = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("first listing");
        assert_eq!(folder, dir);
        assert_eq!(names(&first), ["2.png", "10.jpg"]);

        // A slide added by the sync app shows up by itself.
        let added = Instant::now();
        std::fs::write(dir.join("3.heic"), b"x").expect("write");
        let (_, listing) = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("new listing");
        assert_eq!(names(&listing), ["2.png", "3.heic", "10.jpg"]);
        eprintln!("added slide listed after {:?}", added.elapsed());

        // Removed again.
        std::fs::remove_file(dir.join("2.PNG")).expect("remove");
        let (_, listing) = rx.recv_timeout(Duration::from_secs(5)).expect("listing");
        assert_eq!(names(&listing), ["3.heic", "10.jpg"]);
        assert_eq!(names(&folders.listings()[&dir]), ["3.heic", "10.jpg"]);

        // Unwanted: forgotten.
        folders.set_wanted([]);
        std::thread::sleep(Duration::from_millis(100));
        assert!(folders.listings().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
