//! The link to Phos: the same server that served this page. It asks
//! `GET /api/v1/status` first (a wrong token is a 401 there, while a refused
//! WebSocket only says "closed"), then opens `/api/v1/ws`, subscribes to the
//! status and sends commands as `{"id": n, "command": {…}}`. It reconnects by
//! itself, and at once when a phone wakes up.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Duration;

use leptos::prelude::*;
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;
use wasm_bindgen_futures::JsFuture;
use web_sys::{CloseEvent, Event, Headers, MessageEvent, RequestInit, Response, WebSocket};

use crate::status::Status;

const TOKEN_KEY: &str = "phos-remote-token";
const FOLDED_KEY: &str = "phos-scenes-folded";
/// Where the token was kept while the app was called ProBS (FB-59).
const LEGACY_TOKEN_KEY: &str = "probs-remote-token";
const RETRY_MIN_MS: u32 = 1000;
const RETRY_MAX_MS: u32 = 8000;
const TOAST_MS: u64 = 3500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkState {
    Connecting,
    Connected,
    /// Phos requires a token and has none or a wrong one.
    Unauthorized,
    Offline(String),
}

/// What the page reads; every part is a signal, so this is `Copy`.
#[derive(Clone, Copy)]
pub struct Link {
    pub status: RwSignal<Status>,
    pub state: RwSignal<LinkState>,
    /// A command Phos refused, shown for a moment.
    pub toast: RwSignal<Option<String>>,
}

/// One open WebSocket and the callbacks it holds.
struct Socket {
    ws: WebSocket,
    _open: Closure<dyn FnMut(Event)>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut(CloseEvent)>,
}

thread_local! {
    static SOCKET: RefCell<Option<Socket>> = const { RefCell::new(None) };
    static LINK: RefCell<Option<Link>> = const { RefCell::new(None) };
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
    static RETRY_MS: Cell<u32> = const { Cell::new(RETRY_MIN_MS) };
    static RETRY_PENDING: Cell<bool> = const { Cell::new(false) };
    /// Command ids waiting for an answer, with the command's type.
    static PENDING: RefCell<HashMap<u64, String>> = RefCell::new(HashMap::new());
    static TOAST_SERIAL: Cell<u64> = const { Cell::new(0) };
}

/// Starts the link: call once, from the root component.
pub fn start() -> Link {
    let link = Link {
        status: RwSignal::new(Status::default()),
        state: RwSignal::new(LinkState::Connecting),
        toast: RwSignal::new(None),
    };
    LINK.with(|l| *l.borrow_mut() = Some(link));
    take_token_from_url();
    wake_on_visible();
    connect();
    link
}

/// Sends a command such as `{"type": "lyrics.next"}`.
pub fn send(command: Value) {
    let kind = command
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("command")
        .to_owned();
    let sent = SOCKET.with(|s| {
        let socket = s.borrow();
        let Some(socket) = socket.as_ref() else {
            return false;
        };
        if socket.ws.ready_state() != WebSocket::OPEN {
            return false;
        }
        let id = NEXT_ID.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        PENDING.with(|p| p.borrow_mut().insert(id, kind.clone()));
        socket
            .ws
            .send_with_str(&json!({"id": id, "command": command}).to_string())
            .is_ok()
    });
    if !sent {
        toast("Not connected to Phos".to_owned());
    }
}

pub fn token() -> String {
    storage()
        .and_then(|s| {
            s.get_item(TOKEN_KEY)
                .ok()
                .flatten()
                .or_else(|| s.get_item(LEGACY_TOKEN_KEY).ok().flatten())
        })
        .unwrap_or_default()
}

/// Keeps `token` for next time and connects with it.
pub fn set_token(token: &str) {
    if let Some(s) = storage() {
        let _ = s.set_item(TOKEN_KEY, token.trim());
    }
    close();
    RETRY_MS.with(|r| r.set(RETRY_MIN_MS));
    connect();
}

/// Whether the Scenes pane was folded away on this device (FB-67).
pub fn scenes_folded() -> bool {
    storage().is_some_and(|s| s.get_item(FOLDED_KEY).ok().flatten().is_some())
}

pub fn keep_scenes_folded(folded: bool) {
    let Some(s) = storage() else { return };
    let _ = if folded {
        s.set_item(FOLDED_KEY, "1")
    } else {
        s.remove_item(FOLDED_KEY)
    };
}

fn link() -> Option<Link> {
    LINK.with(|l| *l.borrow())
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

/// Settings → Remote control opens `/remote/#token=…`: keep the token and
/// take it out of the address bar.
fn take_token_from_url() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let hash = window.location().hash().unwrap_or_default();
    let Some(token) = hash.strip_prefix("#token=") else {
        return;
    };
    // Settings encodes it: a typed token may hold `#`, `&` or `%` (M6-02).
    let token = js_sys::decode_uri_component(token).map_or_else(|_| token.to_owned(), String::from);
    if let Some(s) = storage() {
        let _ = s.set_item(TOKEN_KEY, &token);
    }
    if let Ok(history) = window.history() {
        let path = window.location().pathname().unwrap_or_default();
        let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&path));
    }
}

/// A phone that slept dropped its socket: reconnect as soon as it shows the page.
fn wake_on_visible() {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let on_visible = Closure::<dyn FnMut(Event)>::new(move |_: Event| {
        let visible = web_sys::window()
            .and_then(|w| w.document())
            .is_some_and(|d| d.visibility_state() == web_sys::VisibilityState::Visible);
        let open = SOCKET.with(|s| {
            s.borrow()
                .as_ref()
                .is_some_and(|s| s.ws.ready_state() == WebSocket::OPEN)
        });
        if visible && !open {
            RETRY_MS.with(|r| r.set(RETRY_MIN_MS));
            connect();
        }
    });
    let _ = document
        .add_event_listener_with_callback("visibilitychange", on_visible.as_ref().unchecked_ref());
    // Lives as long as the page.
    on_visible.forget();
}

fn close() {
    if let Some(socket) = SOCKET.with(|s| s.borrow_mut().take()) {
        socket.ws.set_onclose(None);
        let _ = socket.ws.close();
    }
    PENDING.with(|p| p.borrow_mut().clear());
}

fn connect() {
    let Some(link) = link() else {
        return;
    };
    if SOCKET.with(|s| s.borrow().is_some()) {
        return;
    }
    link.state.set(LinkState::Connecting);
    wasm_bindgen_futures::spawn_local(async move {
        let token = token();
        match first_status(&token).await {
            Ok(status) => {
                link.status.set(status);
                open_socket(link, &token);
            }
            Err(Problem::Unauthorized) => {
                link.state.set(LinkState::Unauthorized);
            }
            Err(Problem::Failed(why)) => {
                link.state.set(LinkState::Offline(why));
                later();
            }
        }
    });
}

enum Problem {
    Unauthorized,
    Failed(String),
}

async fn first_status(token: &str) -> Result<Status, Problem> {
    let failed = |what: &str| Problem::Failed(what.to_owned());
    let window = web_sys::window().ok_or_else(|| failed("no window"))?;
    let init = RequestInit::new();
    init.set_method("GET");
    let headers = Headers::new().map_err(|_| failed("no headers"))?;
    if !token.is_empty() {
        let _ = headers.set("Authorization", &format!("Bearer {token}"));
    }
    init.set_headers(&headers);
    let answer = JsFuture::from(window.fetch_with_str_and_init("/api/v1/status", &init))
        .await
        .map_err(|_| failed("Phos cannot be reached"))?;
    let response: Response = answer
        .dyn_into()
        .map_err(|_| failed("Phos gave no answer"))?;
    if response.status() == 401 {
        return Err(Problem::Unauthorized);
    }
    if !response.ok() {
        return Err(Problem::Failed(format!(
            "Phos answered {}",
            response.status()
        )));
    }
    let text = JsFuture::from(response.text().map_err(|_| failed("no body"))?)
        .await
        .map_err(|_| failed("the answer was cut off"))?
        .as_string()
        .unwrap_or_default();
    serde_json::from_str(&text).map_err(|e| Problem::Failed(format!("unexpected status: {e}")))
}

fn open_socket(link: Link, token: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let location = window.location();
    let scheme = if location.protocol().unwrap_or_default() == "https:" {
        "wss"
    } else {
        "ws"
    };
    let host = location.host().unwrap_or_default();
    let mut url = format!("{scheme}://{host}/api/v1/ws");
    if !token.is_empty() {
        url.push_str("?token=");
        url.push_str(&String::from(js_sys::encode_uri_component(token)));
    }
    let Ok(ws) = WebSocket::new(&url) else {
        link.state
            .set(LinkState::Offline("cannot open the connection".to_owned()));
        later();
        return;
    };

    let opened = ws.clone();
    let open = Closure::<dyn FnMut(Event)>::new(move |_: Event| {
        RETRY_MS.with(|r| r.set(RETRY_MIN_MS));
        let _ = opened.send_with_str(r#"{"id": 0, "subscribe": ["status"]}"#);
        link.state.set(LinkState::Connected);
    });
    let message = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
        if let Some(text) = e.data().as_string() {
            receive(link, &text);
        }
    });
    let close = Closure::<dyn FnMut(CloseEvent)>::new(move |_: CloseEvent| {
        SOCKET.with(|s| s.borrow_mut().take());
        PENDING.with(|p| p.borrow_mut().clear());
        link.state.set(LinkState::Offline(
            "the connection to Phos closed".to_owned(),
        ));
        later();
    });
    ws.set_onopen(Some(open.as_ref().unchecked_ref()));
    ws.set_onmessage(Some(message.as_ref().unchecked_ref()));
    ws.set_onclose(Some(close.as_ref().unchecked_ref()));
    SOCKET.with(|s| {
        *s.borrow_mut() = Some(Socket {
            ws,
            _open: open,
            _message: message,
            _close: close,
        });
    });
}

fn receive(link: Link, text: &str) {
    let Ok(message) = serde_json::from_str::<Value>(text) else {
        return;
    };
    if message.get("event").and_then(Value::as_str) == Some("status") {
        if let Some(status) = message.get("status")
            && let Ok(status) = serde_json::from_value::<Status>(status.clone())
        {
            link.status.set(status);
        }
        return;
    }
    let Some(id) = message
        .get("id")
        .and_then(Value::as_u64)
        .filter(|id| *id > 0)
    else {
        return;
    };
    let kind = PENDING.with(|p| p.borrow_mut().remove(&id));
    if message.get("ok").and_then(Value::as_bool) == Some(false) {
        let why = message
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("refused");
        let what = kind.unwrap_or_default();
        toast(if what.is_empty() {
            why.to_owned()
        } else {
            format!("{what}: {why}")
        });
    }
}

fn toast(text: String) {
    let Some(link) = link() else {
        return;
    };
    let serial = TOAST_SERIAL.with(|s| {
        s.set(s.get() + 1);
        s.get()
    });
    link.toast.set(Some(text));
    set_timeout(
        move || {
            if TOAST_SERIAL.with(Cell::get) == serial {
                link.toast.set(None);
            }
        },
        Duration::from_millis(TOAST_MS),
    );
}

/// Tries again after a pause that doubles up to 8 s.
fn later() {
    if RETRY_PENDING.with(Cell::get) {
        return;
    }
    RETRY_PENDING.with(|r| r.set(true));
    let wait = RETRY_MS.with(|r| {
        let wait = r.get();
        r.set((wait * 2).min(RETRY_MAX_MS));
        wait
    });
    set_timeout(
        || {
            RETRY_PENDING.with(|r| r.set(false));
            connect();
        },
        Duration::from_millis(u64::from(wait)),
    );
}
