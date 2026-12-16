//! The REST routes besides `/command`: lists to read, and shortcuts that
//! each send one [`Command`] (M6-01). `openapi.rs` documents every route
//! here; its test calls each one.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use probs_core::ids::{ScreenId, SlideId, SourceId};
use probs_core::live::Panic;
use probs_core::model::PlaylistKind;
use probs_core::status::{self, Status};
use probs_core::{Command, Ref, clock};
use serde::Deserialize;
use serde_json::json;

use crate::{AppState, ImageFormat, error_response, run};

/// The status now, timers read at this moment.
pub(crate) fn current(state: &AppState) -> Status {
    status::status(&state.engine.snapshot(), clock::now_ms(), clock::wall_ms())
}

pub(crate) fn not_found(what: &str) -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({"ok": false, "error": "not_found", "message": what})),
    )
        .into_response()
}

fn host_error(message: String) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({"ok": false, "error": "unavailable", "message": message})),
    )
        .into_response()
}

// ── Reading ────────────────────────────────────────────────────────────

pub(crate) async fn get_status(State(state): State<AppState>) -> Response {
    Json(current(&state)).into_response()
}

pub(crate) async fn screens(State(state): State<AppState>) -> Response {
    Json(current(&state).screens).into_response()
}

pub(crate) async fn scenes(State(state): State<AppState>) -> Response {
    Json(current(&state).scenes).into_response()
}

pub(crate) async fn sections(State(state): State<AppState>) -> Response {
    Json(&state.engine.snapshot().project.sections).into_response()
}

pub(crate) async fn sources(State(state): State<AppState>) -> Response {
    let snapshot = state.engine.snapshot();
    let sources: Vec<_> = snapshot.project.sources.values().collect();
    Json(sources).into_response()
}

pub(crate) async fn timers(State(state): State<AppState>) -> Response {
    Json(current(&state).timers).into_response()
}

pub(crate) async fn messages(State(state): State<AppState>) -> Response {
    Json(current(&state).messages).into_response()
}

pub(crate) async fn lyrics(State(state): State<AppState>) -> Response {
    Json(current(&state).lyrics).into_response()
}

pub(crate) async fn bible(State(state): State<AppState>) -> Response {
    Json(current(&state).bible).into_response()
}

#[derive(Deserialize)]
pub(crate) struct SongQuery {
    #[serde(default)]
    q: String,
    limit: Option<usize>,
}

pub(crate) async fn songs(
    State(state): State<AppState>,
    Query(query): Query<SongQuery>,
) -> Response {
    let host = state.host.clone();
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let found = tokio::task::spawn_blocking(move || host.songs(&query.q, limit)).await;
    match found {
        Ok(Ok(songs)) => Json(songs).into_response(),
        Ok(Err(e)) => host_error(e),
        Err(e) => host_error(e.to_string()),
    }
}

pub(crate) async fn bibles(State(state): State<AppState>) -> Response {
    let host = state.host.clone();
    match tokio::task::spawn_blocking(move || host.bibles()).await {
        Ok(Ok(translations)) => Json(translations).into_response(),
        Ok(Err(e)) => host_error(e),
        Err(e) => host_error(e.to_string()),
    }
}

// ── Shortcuts ──────────────────────────────────────────────────────────

#[derive(Deserialize, Default)]
pub(crate) struct ScreenQuery {
    screen: Option<String>,
}

pub(crate) async fn take_scene(
    State(state): State<AppState>,
    Path(scene): Path<String>,
    Query(q): Query<ScreenQuery>,
) -> Response {
    let command = Command::SceneTake {
        scene: Some(Ref(scene)),
        screen: q.screen.map(Ref),
    };
    run(&state, command).await
}

pub(crate) async fn cue_scene(
    State(state): State<AppState>,
    Path(scene): Path<String>,
    Query(q): Query<ScreenQuery>,
) -> Response {
    let command = Command::SceneCue {
        scene: Ref(scene),
        screen: q.screen.map(Ref),
    };
    run(&state, command).await
}

pub(crate) async fn transition_all(State(state): State<AppState>) -> Response {
    run(&state, Command::TransitionAll).await
}

/// `transition`, `clear`, `restore`, or `panic/black` and `panic/logo`.
pub(crate) async fn screen_action(
    State(state): State<AppState>,
    Path((screen, action)): Path<(String, String)>,
) -> Response {
    let screen = Some(Ref(screen));
    let command = match action.as_str() {
        // Takes what is cued (Studio mode), like the screen's Take button.
        "transition" => Command::SceneTake {
            scene: None,
            screen,
        },
        "clear" => Command::ScreenClear { screen },
        "restore" => Command::ScreenRestore { screen },
        _ => return not_found(&format!("no screen action \"{action}\"")),
    };
    run(&state, command).await
}

pub(crate) async fn screen_panic(
    State(state): State<AppState>,
    Path((screen, to)): Path<(String, String)>,
) -> Response {
    let to = match to.as_str() {
        "black" => Panic::Black,
        "logo" => Panic::Logo,
        _ => return not_found(&format!("no panic \"{to}\"; use black or logo")),
    };
    let command = Command::ScreenPanic {
        screen: Some(Ref(screen)),
        to,
    };
    run(&state, command).await
}

/// `next`, `previous` (or `prev`) and `clear`.
pub(crate) async fn lyrics_action(
    State(state): State<AppState>,
    Path(action): Path<String>,
) -> Response {
    let command = match action.as_str() {
        "next" => Command::LyricsNext,
        "previous" | "prev" => Command::LyricsPrevious,
        "clear" => Command::LyricsClear,
        _ => return not_found(&format!("no lyrics action \"{action}\"")),
    };
    run(&state, command).await
}

/// `POST /api/v1/playlist/{songs|passages}/{next|previous}` (FB-13).
pub(crate) async fn playlist_step(
    State(state): State<AppState>,
    Path((list, action)): Path<(String, String)>,
) -> Response {
    let list = match list.as_str() {
        "songs" => PlaylistKind::Songs,
        "passages" => PlaylistKind::Passages,
        _ => {
            return not_found(&format!(
                "no playlist \"{list}\"; there are songs and passages"
            ));
        }
    };
    let command = match action.as_str() {
        "next" => Command::PlaylistNext { list, show: false },
        "previous" | "prev" => Command::PlaylistPrevious { list, show: false },
        _ => return not_found(&format!("no playlist action \"{action}\"")),
    };
    run(&state, command).await
}

pub(crate) async fn lyrics_slide(
    State(state): State<AppState>,
    Path(position): Path<usize>,
) -> Response {
    let command = Command::LyricsShowSlide {
        song: None,
        position,
    };
    run(&state, command).await
}

pub(crate) async fn select_song(
    State(state): State<AppState>,
    Path(song): Path<String>,
) -> Response {
    run(&state, Command::LyricsSelectSong { song: Ref(song) }).await
}

/// `next`, `previous` (or `prev`) and `clear`.
pub(crate) async fn bible_action(
    State(state): State<AppState>,
    Path(action): Path<String>,
) -> Response {
    let command = match action.as_str() {
        "next" => Command::BibleNext,
        "previous" | "prev" => Command::BiblePrevious,
        "clear" => Command::BibleClear,
        _ => return not_found(&format!("no Bible action \"{action}\"")),
    };
    run(&state, command).await
}

pub(crate) async fn bible_slide(
    State(state): State<AppState>,
    Path(position): Path<usize>,
) -> Response {
    run(&state, Command::BibleShowSlide { position }).await
}

#[derive(Deserialize)]
pub(crate) struct ShowPassage {
    reference: String,
    #[serde(default)]
    translation: Option<String>,
}

pub(crate) async fn bible_show(State(state): State<AppState>, body: axum::body::Bytes) -> Response {
    match serde_json::from_slice::<ShowPassage>(&body) {
        Ok(p) => {
            let command = Command::BibleShow {
                reference: p.reference,
                translation: p.translation,
            };
            run(&state, command).await
        }
        Err(e) => crate::bad_request(&e.to_string()),
    }
}

/// `start`, `stop` and `reset`.
pub(crate) async fn timer_action(
    State(state): State<AppState>,
    Path((timer, action)): Path<(String, String)>,
) -> Response {
    let timer = Ref(timer);
    let command = match action.as_str() {
        "start" => Command::TimerStart { timer },
        "stop" => Command::TimerStop { timer },
        "reset" => Command::TimerReset { timer },
        _ => return not_found(&format!("no timer action \"{action}\"")),
    };
    run(&state, command).await
}

/// `show`, or `hide` (whichever message is on air).
pub(crate) async fn message_action(
    State(state): State<AppState>,
    Path((message, action)): Path<(String, String)>,
) -> Response {
    let command = match action.as_str() {
        "show" => Command::MessageShow {
            message: Ref(message),
        },
        "hide" => Command::MessageHide,
        _ => return not_found(&format!("no message action \"{action}\"")),
    };
    run(&state, command).await
}

pub(crate) async fn hide_message(State(state): State<AppState>) -> Response {
    run(&state, Command::MessageHide).await
}

/// FB-38: a text element shows the request's body (plain text) instead of
/// its own text, e.g. the number a nursery caller sends.
pub(crate) async fn text_feed(
    State(state): State<AppState>,
    Path(element): Path<String>,
    body: String,
) -> Response {
    let command = Command::TextFeed {
        source: Ref(element),
        text: Some(body.trim_end_matches(['\r', '\n']).to_owned()),
    };
    run(&state, command).await
}

pub(crate) async fn undo(State(state): State<AppState>) -> Response {
    run(&state, Command::Undo).await
}

pub(crate) async fn redo(State(state): State<AppState>) -> Response {
    run(&state, Command::Redo).await
}

// ── Thumbnails (M6-03) ─────────────────────────────────────────────────

/// A thumbnail younger than this is served again instead of a new one, so
/// many remotes polling one screen cost one picture.
const THUMBNAIL_REUSE: Duration = Duration::from_millis(250);
/// At most this many pictures are made at once; more requests wait.
const THUMBNAILS_AT_ONCE: usize = 2;

type ThumbnailKey = (ScreenId, u32, ImageFormat);
type Recent = HashMap<ThumbnailKey, (Instant, Arc<Vec<u8>>)>;
/// A slide thumbnail: the slideshow, the slide, its revision, the width
/// and the format (FB-47).
type SlideKey = (SourceId, SlideId, String, u32, ImageFormat);
type RecentSlides = HashMap<SlideKey, (Instant, Arc<Vec<u8>>)>;
/// A slide's picture is kept this long while the slide stays the same, so
/// remotes flipping between slideshows don't redraw it each time.
const SLIDE_THUMBNAIL_KEEP: Duration = Duration::from_secs(60);

/// Recent thumbnails, and the limit on making them.
pub(crate) struct Thumbnails {
    recent: Mutex<Recent>,
    slides: Mutex<RecentSlides>,
    making: tokio::sync::Semaphore,
}

impl Default for Thumbnails {
    fn default() -> Self {
        Self {
            recent: Mutex::default(),
            slides: Mutex::default(),
            making: tokio::sync::Semaphore::new(THUMBNAILS_AT_ONCE),
        }
    }
}

impl Thumbnails {
    fn recent(&self, key: ThumbnailKey) -> Option<Arc<Vec<u8>>> {
        let recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        recent
            .get(&key)
            .filter(|(made, _)| made.elapsed() < THUMBNAIL_REUSE)
            .map(|(_, bytes)| Arc::clone(bytes))
    }

    fn keep(&self, key: ThumbnailKey, bytes: Arc<Vec<u8>>) {
        let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        recent.retain(|_, (made, _)| made.elapsed() < THUMBNAIL_REUSE);
        recent.insert(key, (Instant::now(), bytes));
    }

    fn slide(&self, key: &SlideKey) -> Option<Arc<Vec<u8>>> {
        let slides = self.slides.lock().unwrap_or_else(PoisonError::into_inner);
        slides
            .get(key)
            .filter(|(made, _)| made.elapsed() < SLIDE_THUMBNAIL_KEEP)
            .map(|(_, bytes)| Arc::clone(bytes))
    }

    fn keep_slide(&self, key: SlideKey, bytes: Arc<Vec<u8>>) {
        let mut slides = self.slides.lock().unwrap_or_else(PoisonError::into_inner);
        slides.retain(|_, (made, _)| made.elapsed() < SLIDE_THUMBNAIL_KEEP);
        slides.insert(key, (Instant::now(), bytes));
    }
}

#[derive(Deserialize)]
pub(crate) struct ThumbnailQuery {
    w: Option<u32>,
}

pub(crate) async fn thumbnail_jpeg(
    state: State<AppState>,
    screen: Path<String>,
    query: Query<ThumbnailQuery>,
) -> Response {
    thumbnail(state, screen, query, ImageFormat::Jpeg).await
}

pub(crate) async fn thumbnail_png(
    state: State<AppState>,
    screen: Path<String>,
    query: Query<ThumbnailQuery>,
) -> Response {
    thumbnail(state, screen, query, ImageFormat::Png).await
}

async fn thumbnail(
    State(state): State<AppState>,
    Path(screen): Path<String>,
    Query(query): Query<ThumbnailQuery>,
    format: ImageFormat,
) -> Response {
    let snapshot = state.engine.snapshot();
    let screen = match probs_core::apply::resolve_screen(&snapshot.project, &Ref(screen)) {
        Ok(screen) => screen,
        Err(e) => return error_response(&e),
    };
    let key = (screen, query.w.unwrap_or(320).clamp(16, 1280), format);
    let picture = |bytes: Arc<Vec<u8>>| {
        (
            [
                (header::CONTENT_TYPE, format.mime()),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes.as_ref().clone(),
        )
            .into_response()
    };
    if let Some(bytes) = state.thumbnails.recent(key) {
        return picture(bytes);
    }
    let Ok(_permit) = state.thumbnails.making.acquire().await else {
        return host_error("the API is stopping".into());
    };
    // Another request may have made it while this one waited.
    if let Some(bytes) = state.thumbnails.recent(key) {
        return picture(bytes);
    }
    let host = Arc::clone(&state.host);
    let made = tokio::task::spawn_blocking(move || host.thumbnail(key.0, key.1, key.2)).await;
    match made {
        Ok(Some(bytes)) => {
            let bytes = Arc::new(bytes);
            state.thumbnails.keep(key, Arc::clone(&bytes));
            picture(bytes)
        }
        _ => host_error("no picture of this screen yet".into()),
    }
}

// ── Slide thumbnails (FB-47) ───────────────────────────────────────────

pub(crate) async fn slide_thumbnail_jpeg(
    state: State<AppState>,
    path: Path<(String, String)>,
    query: Query<ThumbnailQuery>,
) -> Response {
    slide_thumbnail(state, path, query, ImageFormat::Jpeg).await
}

pub(crate) async fn slide_thumbnail_png(
    state: State<AppState>,
    path: Path<(String, String)>,
    query: Query<ThumbnailQuery>,
) -> Response {
    slide_thumbnail(state, path, query, ImageFormat::Png).await
}

/// A slide of a slideshow as the remote's Slideshows tab shows it. The
/// slide is named by its id or its name; the picture is kept while the
/// slide stays the same.
async fn slide_thumbnail(
    State(state): State<AppState>,
    Path((slideshow, slide)): Path<(String, String)>,
    Query(query): Query<ThumbnailQuery>,
    format: ImageFormat,
) -> Response {
    use probs_core::apply::CommandError;
    use probs_core::model::SourceKind;
    let snapshot = state.engine.snapshot();
    let project = &snapshot.project;
    let source = match probs_core::apply::resolve_source(project, &Ref(slideshow)) {
        Ok(source) => source,
        Err(e) => return error_response(&e),
    };
    let Some(SourceKind::Slideshow(show)) = project.sources.get(&source).map(|s| &s.kind) else {
        return error_response(&CommandError::Invalid {
            message: "not a slideshow".into(),
        });
    };
    let found = show
        .slides
        .iter()
        .find(|s| s.id.to_string() == slide)
        .or_else(|| {
            show.slides
                .iter()
                .enumerate()
                .find(|(i, s)| s.label(*i).eq_ignore_ascii_case(&slide))
                .map(|(_, s)| s)
        });
    let Some(found) = found else {
        return error_response(&CommandError::NotFound {
            kind: "slide".into(),
            reference: slide,
        });
    };
    let width = query.w.unwrap_or(320).clamp(16, 1280);
    let key: SlideKey = (
        source,
        found.id,
        status::slide_rev(project, found),
        width,
        format,
    );
    let picture = |bytes: Arc<Vec<u8>>| {
        (
            [
                (header::CONTENT_TYPE, format.mime()),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            bytes.as_ref().clone(),
        )
            .into_response()
    };
    if let Some(bytes) = state.thumbnails.slide(&key) {
        return picture(bytes);
    }
    let Ok(_permit) = state.thumbnails.making.acquire().await else {
        return host_error("the API is stopping".into());
    };
    if let Some(bytes) = state.thumbnails.slide(&key) {
        return picture(bytes);
    }
    let host = Arc::clone(&state.host);
    let (slide, made_key) = (found.id, key.clone());
    let made =
        tokio::task::spawn_blocking(move || host.slide_thumbnail(source, slide, width, format))
            .await;
    match made {
        Ok(Some(bytes)) => {
            let bytes = Arc::new(bytes);
            state.thumbnails.keep_slide(made_key, Arc::clone(&bytes));
            picture(bytes)
        }
        _ => host_error("no picture of this slide".into()),
    }
}
