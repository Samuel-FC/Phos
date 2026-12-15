//! Text from a URL (FB-38): a text element with a `text_url` shows what
//! that URL returns, fetched every few seconds in the background. The
//! value goes to the engine as `text.feed`, as a push through the API does.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use probs_core::command::Ref;
use probs_core::ids::SourceId;
use probs_core::model::SourceKind;
use probs_core::props::{PropValue, keys};
use probs_core::{Command, EngineHandle, Origin};

/// What the Inspector shows under a URL: the last value, or why it failed.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Status {
    pub value: Option<String>,
    pub error: Option<String>,
}

static STATUS: Mutex<BTreeMap<SourceId, Status>> = Mutex::new(BTreeMap::new());

/// The fetch status of a text element's URL.
pub(crate) fn status(source: SourceId) -> Option<Status> {
    STATUS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&source)
        .cloned()
}

fn set_status(source: SourceId, update: impl FnOnce(&mut Status)) {
    let mut all = STATUS.lock().unwrap_or_else(PoisonError::into_inner);
    update(all.entry(source).or_default());
}

/// Seconds between fetches when the element doesn't say.
const DEFAULT_EVERY_S: f64 = 5.0;
const MIN_EVERY_S: f64 = 1.0;

/// One text element's URL settings.
#[derive(Clone, Debug, PartialEq)]
struct Wanted {
    url: String,
    path: String,
    every: Duration,
}

fn wanted(engine: &EngineHandle) -> HashMap<SourceId, Wanted> {
    let snap = engine.snapshot();
    snap.project
        .sources
        .values()
        .filter(|s| matches!(s.kind, SourceKind::Text))
        .filter_map(|s| {
            let text = |key| match s.props.get(key) {
                Some(PropValue::Text(t)) => t.trim().to_owned(),
                _ => String::new(),
            };
            let url = text(keys::TEXT_URL);
            if url.is_empty() {
                return None;
            }
            let every = match s.props.get(keys::TEXT_URL_EVERY) {
                Some(PropValue::Number(n)) if n.is_finite() => n.max(MIN_EVERY_S),
                _ => DEFAULT_EVERY_S,
            };
            Some((
                s.id,
                Wanted {
                    url,
                    path: text(keys::TEXT_URL_PATH),
                    every: Duration::from_secs_f64(every),
                },
            ))
        })
        .collect()
}

/// The background fetcher; stops when dropped.
pub(crate) struct Feeds {
    stop: Arc<AtomicBool>,
}

impl Feeds {
    pub(crate) fn start(engine: EngineHandle) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let spawned = std::thread::Builder::new()
            .name("probs-text-feeds".into())
            .spawn(move || run(&engine, &stopped));
        if let Err(e) = spawned {
            tracing::error!("could not start fetching text from URLs: {e}");
        }
        Self { stop }
    }
}

impl Drop for Feeds {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    ureq::Agent::config_builder()
        .user_agent(format!("ProBS/{}", probs_core::VERSION))
        .timeout_global(Some(Duration::from_secs(4)))
        .http_status_as_error(true)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn run(engine: &EngineHandle, stop: &AtomicBool) {
    let agent = agent();
    // Per element: its settings at the last fetch, and when the next is due.
    let mut known: HashMap<SourceId, (Wanted, Instant)> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        let wanted = wanted(engine);
        // A URL taken away: back to the element's own text.
        known.retain(|id, _| {
            let keep = wanted.contains_key(id);
            if !keep {
                let _ = engine.execute(
                    Command::TextFeed {
                        source: Ref::from(*id),
                        text: None,
                    },
                    Origin::Internal,
                );
                STATUS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(id);
            }
            keep
        });
        for (id, want) in wanted {
            // New or changed settings fetch at once.
            let due = known
                .get(&id)
                .is_none_or(|(had, next)| *had != want || now >= *next);
            if !due {
                continue;
            }
            fetch(engine, &agent, id, &want);
            known.insert(id, (want.clone(), Instant::now() + want.every));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn fetch(engine: &EngineHandle, agent: &ureq::Agent, id: SourceId, want: &Wanted) {
    let body = agent
        .get(&want.url)
        .call()
        .map_err(|e| e.to_string())
        .and_then(|mut r| r.body_mut().read_to_string().map_err(|e| e.to_string()));
    match body.and_then(|body| probs_core::feed::pick(&body, &want.path)) {
        Ok(text) => {
            let changed = status(id).and_then(|s| s.value) != Some(text.clone());
            set_status(id, |s| {
                s.value = Some(text.clone());
                s.error = None;
            });
            if changed {
                let _ = engine.execute(
                    Command::TextFeed {
                        source: Ref::from(id),
                        text: Some(text),
                    },
                    Origin::Internal,
                );
            }
        }
        // The last value stays up.
        Err(error) => set_status(id, |s| s.error = Some(error)),
    }
}
