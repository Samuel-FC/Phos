//! Drives the engine over HTTP and WebSocket (M1-12).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;

use futures_util::{SinkExt, StreamExt};
use probs_api::{ApiConfig, ApiServer};
use probs_core::model::Project;
use probs_core::{Engine, EngineConfig};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

fn start(token: Option<&str>) -> (Engine, ApiServer) {
    let engine = Engine::start(Project::default(), None, EngineConfig::default());
    let config = ApiConfig {
        bind: SocketAddr::from(([127, 0, 0, 1], 0)),
        token: token.map(str::to_owned),
        ..ApiConfig::default()
    };
    let server = ApiServer::start(engine.handle(), config).expect("binds");
    (engine, server)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

fn post(addr: SocketAddr, path: &str, body: &Value) -> (u16, Value) {
    let mut response = agent()
        .post(&format!("http://{addr}{path}"))
        .send_json(body)
        .unwrap();
    let status = response.status().as_u16();
    (status, response.body_mut().read_json().unwrap())
}

#[test]
fn rest_commands_change_the_state() {
    let (_engine, server) = start(None);
    let addr = server.addr();
    let (status, reply) = post(
        addr,
        "/api/v1/command",
        &json!({"type": "screen.create", "name": "Wall"}),
    );
    assert_eq!(status, 200, "{reply}");
    assert!(reply["created"].is_string());
    post(
        addr,
        "/api/v1/command",
        &json!({"type": "scene.create", "name": "Welcome"}),
    );

    let (status, _) = post(addr, "/api/v1/scenes/welcome/take", &json!({}));
    assert_eq!(status, 200);
    let state: Value = agent()
        .get(&format!("http://{addr}/api/v1/state"))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let screen_id = state["project"]["screens"][0]["id"].as_str().unwrap();
    let scene_id = state["project"]["scenes"][0]["id"].as_str().unwrap();
    assert_eq!(
        state["live"]["screens"][screen_id]["program"],
        json!(scene_id)
    );

    let (status, reply) = post(addr, "/api/v1/scenes/nope/take", &json!({}));
    assert_eq!(status, 404);
    assert_eq!(reply["message"], "no scene matches \"nope\"");
    let (status, _) = post(addr, "/api/v1/command", &json!({"type": "no.such"}));
    assert_eq!(status, 400);
}

#[test]
fn the_token_is_enforced() {
    let (_engine, server) = start(Some("s3cret"));
    let url = format!("http://{}/api/v1/state", server.addr());
    assert_eq!(agent().get(&url).call().unwrap().status().as_u16(), 401);
    let ok = agent()
        .get(&url)
        .header("Authorization", "Bearer s3cret")
        .call()
        .unwrap();
    assert_eq!(ok.status().as_u16(), 200);
}

fn get(addr: SocketAddr, path: &str, token: Option<&str>) -> (u16, Value) {
    let mut request = agent().get(&format!("http://{addr}{path}"));
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let mut response = request.call().unwrap();
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

/// Every route in the OpenAPI document answers (M6-01), with names for
/// the path parameters, and every `$ref` in it points at a schema.
#[test]
fn every_documented_route_answers() {
    let (_engine, server) = start(None);
    let addr = server.addr();
    for command in [
        json!({"type": "screen.create", "name": "Wall"}),
        json!({"type": "scene.create", "name": "Welcome"}),
        json!({"type": "scene.create", "name": "Worship"}),
        json!({"type": "timer.create", "name": "Walk-in", "kind": {"type": "countdown", "seconds": 300}}),
        json!({"type": "message.create", "name": "Car", "text": "Car AB-12"}),
        json!({"type": "source.create", "name": "Nursery", "kind": {"type": "text"}}),
        json!({"type": "song.create", "song": {"title": "Morning", "sections": [{"label": "Verse 1", "slides": ["One", "Two"]}]}}),
        json!({"type": "source.create", "name": "Photos", "kind": {"type": "slideshow"}}),
        json!({"type": "slideshow.slide_add", "source": "Photos"}),
    ] {
        let (status, reply) = post(addr, "/api/v1/command", &command);
        assert_eq!(status, 200, "{command}: {reply}");
    }
    let (status, doc) = get(addr, "/api/openapi.json", None);
    assert_eq!(status, 200);
    assert_eq!(doc["openapi"], "3.1.0");

    let mut refs = Vec::new();
    collect_refs(&doc, &mut refs);
    for r in &refs {
        let name = r.strip_prefix("#/components/schemas/").expect(r);
        assert!(
            doc["components"]["schemas"][name].is_object(),
            "{r} is missing"
        );
    }
    let commands = &doc["components"]["schemas"]["Command"]["oneOf"];
    assert!(
        commands.as_array().is_some_and(|c| c.len() > 80),
        "{commands}"
    );

    let paths = doc["paths"].as_object().unwrap();
    assert!(paths.len() > 30);
    for (path, item) in paths {
        if path.ends_with("/ws") {
            continue;
        }
        let concrete = path
            .replace("{scene}", "Welcome")
            .replace("{screen}", "Wall")
            .replace("{timer}", "walk-in")
            .replace("{message}", "Car")
            .replace("{song}", "Morning")
            .replace("{position}", "0")
            .replace("{element}", "Nursery")
            .replace("{slideshow}", "Photos")
            .replace("{slide}", "Slide%201");
        for (method, op) in item.as_object().unwrap() {
            let (status, reply) = if method == "get" {
                get(addr, &concrete, None)
            } else if method == "put" {
                let text = op["requestBody"]["content"]["text/plain"]["example"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let mut response = agent()
                    .put(&format!("http://{addr}{concrete}"))
                    .send(text)
                    .unwrap();
                let status = response.status().as_u16();
                (status, response.body_mut().read_json().unwrap())
            } else {
                let body = op["requestBody"]["content"]["application/json"]["example"].clone();
                let body = if body.is_null() { json!({}) } else { body };
                post(addr, &concrete, &body)
            };
            // 422: refused for now (no Bible translations in tests), and
            // 503: no pictures without a render thread; but the route and
            // the names were right.
            let thumbnail = concrete.contains("/thumbnail.");
            assert!(
                status == 200 || status == 422 || (thumbnail && status == 503),
                "{method} {concrete}: {status} {reply}"
            );
        }
    }
    let (status, reply) = post(addr, "/api/v1/timers/walk-in/explode", &json!({}));
    assert_eq!(status, 404, "{reply}");
    let (status, reply) = get(addr, "/api/v1/nothing", None);
    assert_eq!(status, 404);
    assert_eq!(reply["error"], "not_found");

    // The shortcuts did what they say.
    let (_, status) = get(addr, "/api/v1/status", None);
    assert_eq!(status["timers"][0]["name"], "Walk-in");
    assert_eq!(status["lyrics"]["song"]["title"], "Morning");
}

fn collect_refs(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, v) in map {
                match (key.as_str(), v) {
                    ("$ref", Value::String(r)) => out.push(r.clone()),
                    _ => collect_refs(v, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|v| collect_refs(v, out)),
        _ => {}
    }
}

#[test]
fn the_docs_need_no_token() {
    let (_engine, server) = start(Some("s3cret"));
    let addr = server.addr();
    let (status, page) = get(addr, "/api/docs", None);
    assert_eq!(status, 200);
    assert!(
        page.as_str()
            .is_some_and(|p| p.contains("<title>ProBS API</title>"))
    );
    assert_eq!(get(addr, "/api/openapi.json", None).0, 200);
    assert_eq!(get(addr, "/api/v1/status", None).0, 401);
    assert_eq!(get(addr, "/api/v1/status", Some("s3cret")).0, 200);
    // Nor does the web remote's page, which `/` redirects to. Without
    // `cargo xtask remote` it says how to build the remote (503).
    let (status, page) = get(addr, "/", None);
    assert!(status == 200 || status == 503, "{status}");
    assert!(
        page.as_str()
            .is_some_and(|p| p.contains("<title>ProBS Remote</title>"))
    );
    assert_eq!(get(addr, "/remote/missing.js", None).0, 404);
}

#[test]
fn websocket_clients_get_events_and_acks() {
    // The server runs its own runtime, so start it outside the test's one.
    let (_engine, server) = start(None);
    let url = format!("ws://{}/api/v1/ws", server.addr());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(websocket_session(url));
}

async fn websocket_session(url: String) {
    let (mut ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("connects");
    let mut next = async || -> Value {
        loop {
            match ws.next().await.expect("open").expect("message") {
                Message::Text(text) => return serde_json::from_str(&text).unwrap(),
                _ => continue,
            }
        }
    };
    assert_eq!(next().await["event"], "hello");
    drop(next);

    let request = json!({"id": 7, "command": {"type": "scene.create", "name": "Prayer"}});
    ws.send(Message::Text(request.to_string().into()))
        .await
        .unwrap();
    let mut seen_ack = false;
    let mut seen_event = false;
    while !(seen_ack && seen_event) {
        let Message::Text(text) = ws.next().await.unwrap().unwrap() else {
            continue;
        };
        let value: Value = serde_json::from_str(&text).unwrap();
        if value["id"] == 7 {
            assert_eq!(value["ok"], true);
            seen_ack = true;
        } else if value["event"] == "changed" {
            assert_eq!(value["command"], "scene.create");
            assert_eq!(value["origin"], "api");
            seen_event = true;
        }
    }
}

/// A status subscriber gets the status at once, after changes, and while a
/// timer runs (M6-02).
#[test]
fn status_subscribers_follow_changes_and_timers() {
    let (_engine, server) = start(None);
    let url = format!("ws://{}/api/v1/ws", server.addr());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async move {
            let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
            let send = async |ws: &mut _, value: Value| {
                let ws: &mut tokio_tungstenite::WebSocketStream<_> = ws;
                ws.send(Message::Text(value.to_string().into())).await.unwrap();
            };
            send(&mut ws, json!({"id": 1, "subscribe": ["status"]})).await;
            send(&mut ws, json!({"id": 2, "subscribe": ["nonsense"]})).await;
            send(&mut ws, json!({"id": 3, "command": {"type": "timer.create", "name": "Walk-in", "kind": {"type": "countdown", "seconds": 300}}})).await;
            send(&mut ws, json!({"id": 4, "command": {"type": "timer.start", "timer": "Walk-in"}})).await;
            let mut texts = Vec::new();
            let mut acks = std::collections::BTreeMap::new();
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            // Until the timer has been seen counting down by itself.
            while !texts.iter().any(|t: &String| t == "4:59") {
                let message = tokio::time::timeout_at(deadline, ws.next())
                    .await
                    .expect("the timer ticks within 5 s")
                    .unwrap()
                    .unwrap();
                let Message::Text(text) = message else { continue };
                let value: Value = serde_json::from_str(&text).unwrap();
                if let Some(id) = value["id"].as_i64() {
                    acks.insert(id, value["ok"].as_bool().unwrap());
                } else if value["event"] == "status"
                    && let Some(t) = value["status"]["timers"][0]["text"].as_str()
                {
                    texts.push(t.to_owned());
                }
            }
            assert_eq!(acks.get(&1), Some(&true));
            assert_eq!(acks.get(&2), Some(&false));
            // In the order sent: the timer existed when it was started.
            assert_eq!(acks.get(&3), Some(&true));
            assert_eq!(acks.get(&4), Some(&true));
            assert_eq!(texts[0], "5:00");
            // Sent only when it changed.
            let fives = texts.iter().filter(|t| *t == "5:00").count();
            assert!(fives <= 2, "{texts:?}");
        });
}

/// Stopping the server does not wait for open WebSockets (Companion stays
/// connected), which would hang a restart or quitting.
#[test]
fn stopping_does_not_wait_for_websockets() {
    let (_engine, server) = start(None);
    let url = format!("ws://{}/api/v1/ws", server.addr());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _ws = runtime
        .block_on(tokio_tungstenite::connect_async(url))
        .unwrap();
    let started = std::time::Instant::now();
    drop(server);
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
}

/// Makes "pictures" that say what was asked, and counts them.
#[derive(Debug, Default)]
struct Pictures {
    made: std::sync::atomic::AtomicUsize,
}

impl probs_api::ApiHost for Pictures {
    fn thumbnail(
        &self,
        _screen: probs_core::ids::ScreenId,
        width: u32,
        format: probs_api::ImageFormat,
    ) -> Option<Vec<u8>> {
        self.made.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(format!("{format:?} {width}").into_bytes())
    }
}

/// Thumbnails (M6-03): typed, clamped, and shared between requests that
/// come close together.
#[test]
fn thumbnails_are_shared_between_requests() {
    let pictures = std::sync::Arc::new(Pictures::default());
    let engine = Engine::start(Project::default(), None, EngineConfig::default());
    let config = ApiConfig {
        bind: SocketAddr::from(([127, 0, 0, 1], 0)),
        host: pictures.clone(),
        ..ApiConfig::default()
    };
    let server = ApiServer::start(engine.handle(), config).expect("binds");
    let addr = server.addr();
    post(
        addr,
        "/api/v1/command",
        &json!({"type": "screen.create", "name": "Wall"}),
    );
    let fetch = |path: &str| {
        let mut response = agent().get(&format!("http://{addr}{path}")).call().unwrap();
        let kind = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let status = response.status().as_u16();
        (status, kind, response.body_mut().read_to_string().unwrap())
    };
    let made = || pictures.made.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        fetch("/api/v1/screens/wall/thumbnail.jpg?w=100"),
        (200, "image/jpeg".into(), "Jpeg 100".into())
    );
    assert_eq!(
        fetch("/api/v1/screens/wall/thumbnail.jpg?w=100").2,
        "Jpeg 100"
    );
    assert_eq!(made(), 1, "the second request got the first picture");
    assert_eq!(
        fetch("/api/v1/screens/Wall/thumbnail.png"),
        (200, "image/png".into(), "Png 320".into())
    );
    assert_eq!(
        fetch("/api/v1/screens/wall/thumbnail.jpg?w=99999").2,
        "Jpeg 1280"
    );
    assert_eq!(made(), 3);
    assert_eq!(fetch("/api/v1/screens/nope/thumbnail.jpg").0, 404);
}

/// One MCP JSON-RPC request to `/mcp` (L-01): the status and the reply
/// (a JSON body, or the data of a one-event stream).
fn mcp(
    addr: SocketAddr,
    token: Option<&str>,
    id: u64,
    method: &str,
    params: &Value,
) -> (u16, Value) {
    let mut request = agent()
        .post(&format!("http://{addr}/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-06-18");
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let mut response = request
        .send_json(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
        .unwrap();
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().unwrap();
    let body = text
        .lines()
        .find_map(|l| l.strip_prefix("data:"))
        .map_or(text.as_str(), str::trim);
    (
        status,
        serde_json::from_str(body).unwrap_or(Value::String(text.clone())),
    )
}

/// L-01: an MCP client starts, lists a tool per command, reads the status
/// and runs commands; the token guards it like the rest of the API.
#[test]
fn mcp_clients_list_and_call_tools() {
    let (_engine, server) = start(Some("s3cret"));
    let addr = server.addr();
    let token = Some("s3cret");
    let (status, _) = mcp(addr, None, 1, "tools/list", &json!({}));
    assert_eq!(status, 401, "the token is needed");

    let (status, reply) = mcp(
        addr,
        token,
        1,
        "initialize",
        &json!({"protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}}),
    );
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["result"]["serverInfo"]["name"], "ProBS", "{reply}");
    assert!(reply["result"]["capabilities"]["tools"].is_object());

    let (_, reply) = mcp(addr, token, 2, "tools/list", &json!({}));
    let tools = reply["result"]["tools"].as_array().expect("tools");
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for wanted in ["get_status", "scene_take", "screen_create", "lyrics_next"] {
        assert!(names.contains(&wanted), "{wanted} in {names:?}");
    }

    let call = |id, name: &str, arguments: Value| {
        mcp(
            addr,
            token,
            id,
            "tools/call",
            &json!({"name": name, "arguments": arguments}),
        )
        .1
    };
    let reply = call(3, "screen_create", json!({"name": "Wall"}));
    assert_eq!(reply["result"]["isError"], json!(false), "{reply}");
    let reply = call(4, "scene_create", json!({"name": "Welcome"}));
    assert_eq!(reply["result"]["isError"], json!(false), "{reply}");
    let reply = call(5, "scene_take", json!({"scene": "Welcome"}));
    assert_eq!(reply["result"]["isError"], json!(false), "{reply}");
    let reply = call(6, "get_status", json!({}));
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    let status: Value = serde_json::from_str(text).unwrap();
    assert_eq!(status["scenes"][0]["name"], "Welcome", "{status}");
    assert_eq!(
        status["screens"][0]["program"], status["scenes"][0]["id"],
        "{status}"
    );

    // A command that fails is a tool error the model can read.
    let reply = call(7, "scene_take", json!({"scene": "Nope"}));
    assert_eq!(reply["result"]["isError"], json!(true), "{reply}");
    assert!(
        reply["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|t| t.contains("Nope"))
    );

    let (_, reply) = mcp(
        addr,
        token,
        8,
        "resources/read",
        &json!({"uri": "probs://status"}),
    );
    assert!(
        reply["result"]["contents"][0]["text"]
            .as_str()
            .is_some_and(|t| t.contains("Welcome")),
        "{reply}"
    );
}
