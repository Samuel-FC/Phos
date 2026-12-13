//! The ProBS control API: REST and WebSocket on port 7070, OpenAPI docs, an
//! optional bearer token, mDNS (`_probs._tcp`), screen thumbnails and hosting of
//! the web remote.
//!
//! Depends only on `probs-core`. It sends the same `Command`s as the UI to the
//! engine through a channel and forwards engine `Event`s to WebSocket clients,
//! so anything the UI can do, the API can do.
//!
//! Implemented: `GET /api/v1/state` and `/status`, the lists, `POST
//! /api/v1/command`, the shortcuts in [`rest`], `GET /api/v1/ws`, the OpenAPI
//! document at `/api/openapi.json` with a docs page at `/api/docs`, and the
//! optional bearer token.
//!
//! Design: `docs/ARCHITECTURE.md` §11.

mod openapi;
mod rest;

use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use probs_core::bible::Translation;
use probs_core::ids::{ScreenId, SongId};
use probs_core::{Command, CommandError, EngineHandle, Event, Origin};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{broadcast, oneshot};

/// The default port. 4455 is avoided because OBS WebSocket uses it.
pub const DEFAULT_PORT: u16 = 7070;

#[derive(Clone, Debug)]
pub struct ApiConfig {
    pub bind: SocketAddr,
    /// When set, every request needs `Authorization: Bearer <token>`
    /// (WebSocket clients may pass `?token=` instead).
    pub token: Option<String>,
    /// What the API reads besides the engine: the libraries, thumbnails.
    pub host: Arc<dyn ApiHost>,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([0, 0, 0, 0], DEFAULT_PORT)),
            token: None,
            host: Arc::new(NoHost),
        }
    }
}

/// What the app gives the API besides the engine: this Mac's libraries and
/// what the screens show. Calls may block; the API makes them off its
/// async threads.
pub trait ApiHost: Send + Sync + fmt::Debug {
    /// Songs matching `query` (every song by title when empty), best first.
    fn songs(&self, _query: &str, _limit: usize) -> Result<Vec<SongListing>, String> {
        Ok(Vec::new())
    }

    /// The Bible translations, bundled ones first.
    fn bibles(&self) -> Result<Vec<Translation>, String> {
        Ok(Vec::new())
    }

    /// A JPEG of what `screen` shows now, `width` pixels wide (M6-03).
    fn thumbnail(&self, _screen: ScreenId, _width: u32) -> Option<Vec<u8>> {
        None
    }
}

/// A host without libraries or thumbnails (tests).
#[derive(Debug, Default)]
pub struct NoHost;

impl ApiHost for NoHost {}

/// A song in the library, as `GET /api/v1/songs` lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SongListing {
    pub id: SongId,
    pub title: String,
    pub authors: String,
}

#[derive(Clone)]
struct AppState {
    engine: EngineHandle,
    events: broadcast::Sender<Event>,
    token: Option<Arc<str>>,
    host: Arc<dyn ApiHost>,
    /// The OpenAPI document, made once.
    openapi: Arc<Value>,
}

/// A running API server; dropping it stops the server.
pub struct ApiServer {
    addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
    stop_bridge: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ApiServer {
    /// Binds and starts serving on a background runtime.
    pub fn start(engine: EngineHandle, config: ApiConfig) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("probs-api")
            .enable_all()
            .build()?;
        let listener = runtime.block_on(tokio::net::TcpListener::bind(config.bind))?;
        let addr = listener.local_addr()?;

        // Engine events arrive on a crossbeam channel; one bridge thread
        // forwards them to every WebSocket client.
        let (events, _) = broadcast::channel(256);
        let stop_bridge = Arc::new(AtomicBool::new(false));
        let engine_events = engine.subscribe();
        let bridge_tx = events.clone();
        let bridge_stop = Arc::clone(&stop_bridge);
        std::thread::Builder::new()
            .name("probs-api-events".into())
            .spawn(move || {
                while !bridge_stop.load(Ordering::Relaxed) {
                    match engine_events.recv_timeout(Duration::from_millis(250)) {
                        Ok(event) => {
                            let _ = bridge_tx.send(event);
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    }
                }
            })?;

        let state = AppState {
            engine,
            events,
            token: config.token.map(Arc::from),
            host: config.host,
            openapi: Arc::new(openapi::document(probs_core::VERSION)),
        };
        let app = router(state);
        let (shutdown, stopped) = oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("probs-api".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let serve = axum::serve(listener, app).with_graceful_shutdown(async {
                        let _ = stopped.await;
                    });
                    if let Err(e) = serve.await {
                        tracing::warn!(error = %e, "the API server stopped");
                    }
                });
            })?;
        tracing::info!(%addr, "API listening");
        Ok(Self {
            addr,
            shutdown: Some(shutdown),
            stop_bridge,
            thread: Some(thread),
        })
    }

    /// The address actually bound (useful with port 0).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for ApiServer {
    fn drop(&mut self) {
        self.stop_bridge.store(true, Ordering::Relaxed);
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/api/v1/state", get(get_state))
        .route("/api/v1/status", get(rest::get_status))
        .route("/api/v1/screens", get(rest::screens))
        .route("/api/v1/scenes", get(rest::scenes))
        .route("/api/v1/sections", get(rest::sections))
        .route("/api/v1/sources", get(rest::sources))
        .route("/api/v1/timers", get(rest::timers))
        .route("/api/v1/messages", get(rest::messages))
        .route("/api/v1/lyrics", get(rest::lyrics))
        .route("/api/v1/songs", get(rest::songs))
        .route("/api/v1/bible", get(rest::bible))
        .route("/api/v1/bibles", get(rest::bibles))
        .route("/api/v1/command", post(post_command))
        .route("/api/v1/schema/command", get(command_schema))
        .route("/api/v1/scenes/{scene}/take", post(rest::take_scene))
        .route("/api/v1/scenes/{scene}/cue", post(rest::cue_scene))
        .route("/api/v1/transition", post(rest::transition_all))
        .route(
            "/api/v1/screens/{screen}/{action}",
            post(rest::screen_action),
        )
        .route(
            "/api/v1/screens/{screen}/panic/{to}",
            post(rest::screen_panic),
        )
        .route("/api/v1/lyrics/{action}", post(rest::lyrics_action))
        .route("/api/v1/lyrics/slides/{position}", post(rest::lyrics_slide))
        .route("/api/v1/songs/{song}/select", post(rest::select_song))
        .route("/api/v1/bible/show", post(rest::bible_show))
        .route("/api/v1/bible/{action}", post(rest::bible_action))
        .route("/api/v1/bible/slides/{position}", post(rest::bible_slide))
        .route("/api/v1/timers/{timer}/{action}", post(rest::timer_action))
        .route("/api/v1/messages/hide", post(rest::hide_message))
        .route(
            "/api/v1/messages/{message}/{action}",
            post(rest::message_action),
        )
        .route("/api/v1/undo", post(rest::undo))
        .route("/api/v1/redo", post(rest::redo))
        .route("/api/v1/ws", get(websocket))
        .fallback(|| async { rest::not_found("no such API route; see /api/docs") })
        .layer(middleware::from_fn_with_state(state.clone(), authorize));
    // The documentation holds no secrets, so it needs no token.
    let docs = Router::new()
        .route("/api/openapi.json", get(openapi_json))
        .route("/api/docs", get(docs_page))
        .route(
            "/api",
            get(|| async { axum::response::Redirect::temporary("/api/docs") }),
        );
    docs.merge(api).with_state(state)
}

async fn openapi_json(State(state): State<AppState>) -> Response {
    Json(&*state.openapi).into_response()
}

async fn docs_page() -> Response {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        include_str!("docs.html"),
    )
        .into_response()
}

pub(crate) fn bad_request(message: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"ok": false, "error": "bad_command", "message": message})),
    )
        .into_response()
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

async fn authorize(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Response {
    let Some(expected) = &state.token else {
        return next.run(request).await;
    };
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let given = bearer.or(query.token.as_deref());
    if given.is_some_and(|g| constant_time_eq(g.as_bytes(), expected.as_bytes())) {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"ok": false, "error": "unauthorized", "message": "a valid bearer token is required"})),
        )
            .into_response()
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn get_state(State(state): State<AppState>) -> Response {
    Json(&*state.engine.snapshot()).into_response()
}

async fn command_schema() -> Response {
    Json(schemars::schema_for!(Command)).into_response()
}

/// Runs a command on the engine without blocking the async runtime.
async fn run(state: &AppState, command: Command) -> Response {
    let engine = state.engine.clone();
    let result = tokio::task::spawn_blocking(move || engine.execute(command, Origin::Api)).await;
    match result {
        Ok(Ok(reply)) => {
            let mut body = json!({"ok": true});
            if let Some(created) = reply.created {
                body["created"] = Value::String(created);
            }
            Json(body).into_response()
        }
        Ok(Err(error)) => error_response(&error),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"ok": false, "error": "internal"})),
        )
            .into_response(),
    }
}

fn error_response(error: &CommandError) -> Response {
    let status = match error {
        CommandError::NotFound { .. } => StatusCode::NOT_FOUND,
        CommandError::Ambiguous { .. } => StatusCode::CONFLICT,
        CommandError::Invalid { .. } => StatusCode::UNPROCESSABLE_ENTITY,
    };
    let mut body = serde_json::to_value(error).unwrap_or_default();
    body["ok"] = Value::Bool(false);
    body["message"] = Value::String(error.to_string());
    (status, Json(body)).into_response()
}

async fn post_command(State(state): State<AppState>, body: axum::body::Bytes) -> Response {
    match serde_json::from_slice::<Command>(&body) {
        Ok(command) => run(&state, command).await,
        Err(e) => bad_request(&e.to_string()),
    }
}

async fn websocket(State(state): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| client(socket, state))
}

/// A WebSocket client: receives every engine event, and may send
/// `{"id": …, "command": {…}}` to get `{"id": …, "ok": …}` back.
async fn client(socket: WebSocket, state: AppState) {
    let (mut sink, mut stream) = socket.split();
    let mut events = state.events.subscribe();
    let (replies, mut outgoing) = tokio::sync::mpsc::channel::<Value>(32);
    let hello = json!({"event": "hello", "revision": state.engine.snapshot().revision});
    if sink
        .send(Message::Text(hello.to_string().into()))
        .await
        .is_err()
    {
        return;
    }
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => {
                    let text = serde_json::to_string(&event).unwrap_or_default();
                    if sink.send(Message::Text(text.into())).await.is_err() { break; }
                }
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    let lagged = json!({"event": "lagged", "missed": missed});
                    if sink.send(Message::Text(lagged.to_string().into())).await.is_err() { break; }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            reply = outgoing.recv() => {
                let Some(reply) = reply else { break };
                if sink.send(Message::Text(reply.to_string().into())).await.is_err() { break; }
            }
            message = stream.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    let engine = state.engine.clone();
                    let replies = replies.clone();
                    tokio::spawn(async move {
                        let reply = ws_command(engine, &text).await;
                        let _ = replies.send(reply).await;
                    });
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
        }
    }
}

async fn ws_command(engine: EngineHandle, text: &str) -> Value {
    #[derive(Deserialize)]
    struct Request {
        #[serde(default)]
        id: Value,
        command: Command,
    }
    let request: Request = match serde_json::from_str(text) {
        Ok(r) => r,
        Err(e) => {
            return json!({"ok": false, "error": "bad_command", "message": e.to_string()});
        }
    };
    let id = request.id;
    let result =
        tokio::task::spawn_blocking(move || engine.execute(request.command, Origin::Api)).await;
    match result {
        Ok(Ok(reply)) => json!({"id": id, "ok": true, "created": reply.created}),
        Ok(Err(error)) => {
            json!({"id": id, "ok": false, "message": error.to_string(), "error": error})
        }
        Err(_) => json!({"id": id, "ok": false, "error": "internal"}),
    }
}
