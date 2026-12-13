//! The REST routes besides `/command`: lists to read, and shortcuts that
//! each send one [`Command`] (M6-01). `openapi.rs` documents every route
//! here; its test calls each one.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use probs_core::live::Panic;
use probs_core::status::{self, Status};
use probs_core::{Command, Ref, clock};
use serde::Deserialize;
use serde_json::json;

use crate::{AppState, run};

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

pub(crate) async fn undo(State(state): State<AppState>) -> Response {
    run(&state, Command::Undo).await
}

pub(crate) async fn redo(State(state): State<AppState>) -> Response {
    run(&state, Command::Redo).await
}
