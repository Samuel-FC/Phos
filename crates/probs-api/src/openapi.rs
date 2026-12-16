//! The OpenAPI 3.1 document at `/api/openapi.json` (M6-01). The schemas
//! come from the core types through schemars, so they follow the code; the
//! routes are listed in [`ENDPOINTS`], which a test calls one by one.

use probs_core::bible::Translation;
use probs_core::model::{SceneSection, Source};
use probs_core::status::{
    BibleStatus, LyricsStatus, MessageStatus, SceneStatus, ScreenStatus, Status, TimerStatus,
};
use probs_core::{Command, Event, Snapshot};
use schemars::JsonSchema;
use schemars::generate::{SchemaGenerator, SchemaSettings};
use serde_json::{Map, Value, json};

use crate::SongListing;

/// What a route answers with.
#[derive(Clone, Copy)]
pub(crate) enum Answer {
    /// `{"ok": true, "created"?: id}`.
    Ack,
    /// One of the named schemas.
    One(&'static str),
    /// A list of the named schema.
    List(&'static str),
    /// Another media type, described in the summary.
    Other(&'static str),
}

pub(crate) struct Endpoint {
    pub method: &'static str,
    pub path: &'static str,
    pub tag: &'static str,
    pub summary: &'static str,
    /// Query parameters: name and description.
    pub query: &'static [(&'static str, &'static str)],
    /// The request body: a schema name and an example.
    pub body: Option<(&'static str, &'static str)>,
    pub answer: Answer,
}

const fn get(
    path: &'static str,
    tag: &'static str,
    summary: &'static str,
    answer: Answer,
) -> Endpoint {
    Endpoint {
        method: "get",
        path,
        tag,
        summary,
        query: &[],
        body: None,
        answer,
    }
}

const fn post(path: &'static str, tag: &'static str, summary: &'static str) -> Endpoint {
    Endpoint {
        method: "post",
        path,
        tag,
        summary,
        query: &[],
        body: None,
        answer: Answer::Ack,
    }
}

const SCREEN_QUERY: &[(&str, &str)] = &[(
    "screen",
    "Only this screen (id or name). Without it, the scene's linked screens follow.",
)];

const THUMBNAIL_QUERY: &[(&str, &str)] = &[(
    "w",
    "Width in pixels, 16–1280 (default 320); never larger than the screen. The height follows the screen's shape.",
)];

const SLIDE_THUMBNAIL_QUERY: &[(&str, &str)] = &[(
    "w",
    "Width in pixels, 16–1280 (default 320). The height follows the slideshow's shape.",
)];

pub(crate) const ENDPOINTS: &[Endpoint] = &[
    get(
        "/api/v1/status",
        "State",
        "A compact view for remotes: screens with what is live and cued, scenes, sections, the song and passage with their slides, timers as shown, and messages.",
        Answer::One("Status"),
    ),
    get(
        "/api/v1/state",
        "State",
        "The whole engine snapshot: the project, the live state and this Mac's outputs.",
        Answer::One("Snapshot"),
    ),
    get(
        "/api/v1/screens",
        "State",
        "Screens in column order, with the scene live and cued on each.",
        Answer::List("ScreenStatus"),
    ),
    get(
        "/api/v1/scenes",
        "State",
        "Scenes in list order.",
        Answer::List("SceneStatus"),
    ),
    get(
        "/api/v1/sections",
        "State",
        "Scene sections in list order.",
        Answer::List("SceneSection"),
    ),
    get(
        "/api/v1/sources",
        "State",
        "Elements (sources) with their properties.",
        Answer::List("Source"),
    ),
    get(
        "/api/v1/timers",
        "State",
        "Timers with the time they show now.",
        Answer::List("TimerStatus"),
    ),
    get(
        "/api/v1/messages",
        "State",
        "Saved stage messages and which is on air.",
        Answer::List("MessageStatus"),
    ),
    get(
        "/api/v1/lyrics",
        "Lyrics",
        "The selected song, its slides in order, and the slide on air.",
        Answer::One("LyricsStatus"),
    ),
    Endpoint {
        query: &[
            (
                "q",
                "Words to search titles, writers and lyrics for. Empty: every song by title.",
            ),
            ("limit", "At most this many (1–500, default 50)."),
        ],
        ..get(
            "/api/v1/songs",
            "Lyrics",
            "Songs in this Mac's library.",
            Answer::List("SongListing"),
        )
    },
    get(
        "/api/v1/bible",
        "Bible",
        "The selected passage, its slides, and the slide on air.",
        Answer::One("BibleStatus"),
    ),
    get(
        "/api/v1/bibles",
        "Bible",
        "This Mac's Bible translations.",
        Answer::List("Translation"),
    ),
    Endpoint {
        body: Some(("Command", r#"{"type": "scene.take", "scene": "Welcome"}"#)),
        ..post(
            "/api/v1/command",
            "Commands",
            "Runs any command (see the Command schema): everything the app can do.",
        )
    },
    get(
        "/api/v1/schema/command",
        "Commands",
        "The JSON Schema of a command.",
        Answer::Other("application/json"),
    ),
    Endpoint {
        query: SCREEN_QUERY,
        ..post(
            "/api/v1/scenes/{scene}/take",
            "Scenes",
            "Puts a scene on air (scene.take).",
        )
    },
    Endpoint {
        query: SCREEN_QUERY,
        ..post(
            "/api/v1/scenes/{scene}/cue",
            "Scenes",
            "Cues a scene in preview (scene.cue).",
        )
    },
    post(
        "/api/v1/transition",
        "Scenes",
        "Takes every cued scene at once (transition.all).",
    ),
    Endpoint {
        query: THUMBNAIL_QUERY,
        ..get(
            "/api/v1/screens/{screen}/thumbnail.jpg",
            "Screens",
            "A JPEG of the screen's program now, for remotes and buttons. Pictures younger than 250 ms are shared between requests.",
            Answer::Other("image/jpeg"),
        )
    },
    Endpoint {
        query: THUMBNAIL_QUERY,
        ..get(
            "/api/v1/screens/{screen}/thumbnail.png",
            "Screens",
            "The same as a PNG (e.g. for Companion buttons).",
            Answer::Other("image/png"),
        )
    },
    Endpoint {
        query: SLIDE_THUMBNAIL_QUERY,
        ..get(
            "/api/v1/slideshows/{slideshow}/slides/{slide}/thumbnail.jpg",
            "Slideshows",
            "A JPEG of one slide of a slideshow, as the remote's Slideshows tab shows it. The picture is kept while the slide stays the same; the status gives each slide a `rev` that changes with it.",
            Answer::Other("image/jpeg"),
        )
    },
    Endpoint {
        query: SLIDE_THUMBNAIL_QUERY,
        ..get(
            "/api/v1/slideshows/{slideshow}/slides/{slide}/thumbnail.png",
            "Slideshows",
            "The same as a PNG.",
            Answer::Other("image/png"),
        )
    },
    post(
        "/api/v1/screens/{screen}/transition",
        "Screens",
        "Takes the scene cued on this screen.",
    ),
    post(
        "/api/v1/screens/{screen}/clear",
        "Screens",
        "Clears program and preview (screen.clear).",
    ),
    post(
        "/api/v1/screens/{screen}/panic/black",
        "Screens",
        "Cuts the screen to black at once (screen.panic).",
    ),
    post(
        "/api/v1/screens/{screen}/panic/logo",
        "Screens",
        "Cuts the screen to its logo at once (screen.panic).",
    ),
    post(
        "/api/v1/screens/{screen}/restore",
        "Screens",
        "Ends a panic, back to the program (screen.restore).",
    ),
    post(
        "/api/v1/lyrics/next",
        "Lyrics",
        "Shows the next slide; after another song was selected, its first (lyrics.next).",
    ),
    post(
        "/api/v1/lyrics/previous",
        "Lyrics",
        "Shows the slide before (lyrics.previous). `prev` works too.",
    ),
    post(
        "/api/v1/lyrics/clear",
        "Lyrics",
        "Hides the lyrics everywhere (lyrics.clear).",
    ),
    post(
        "/api/v1/lyrics/slides/{position}",
        "Lyrics",
        "Shows this slide of the selected song, counted from 0 in the order of /lyrics (lyrics.show_slide).",
    ),
    post(
        "/api/v1/songs/{song}/select",
        "Lyrics",
        "Selects a song by id or title; lyrics.next starts it (lyrics.select_song).",
    ),
    post(
        "/api/v1/playlist/songs/next",
        "Lyrics",
        "Selects the next song of the project's playlist (playlist.next); nothing goes on air.",
    ),
    post(
        "/api/v1/playlist/songs/previous",
        "Lyrics",
        "Selects the previous song of the playlist (playlist.previous). `prev` works too.",
    ),
    post(
        "/api/v1/playlist/passages/next",
        "Bible",
        "Selects the next passage of the project's Bible playlist (playlist.next).",
    ),
    post(
        "/api/v1/playlist/passages/previous",
        "Bible",
        "Selects the previous passage of the Bible playlist (playlist.previous).",
    ),
    Endpoint {
        body: Some((
            "ShowPassage",
            r#"{"reference": "Joh 3:16-18", "translation": "SV"}"#,
        )),
        ..post(
            "/api/v1/bible/show",
            "Bible",
            "Shows a passage (bible.show): the first slide goes on air.",
        )
    },
    post(
        "/api/v1/bible/next",
        "Bible",
        "Shows the next slide of the passage (bible.next).",
    ),
    post(
        "/api/v1/bible/previous",
        "Bible",
        "Shows the slide before (bible.previous). `prev` works too.",
    ),
    post(
        "/api/v1/bible/clear",
        "Bible",
        "Hides the verse and reference everywhere (bible.clear).",
    ),
    post(
        "/api/v1/bible/slides/{position}",
        "Bible",
        "Shows this slide of the passage, counted from 0 (bible.show_slide).",
    ),
    post(
        "/api/v1/timers/{timer}/start",
        "Timers",
        "Starts a timer (timer.start).",
    ),
    post(
        "/api/v1/timers/{timer}/stop",
        "Timers",
        "Stops a timer where it is (timer.stop).",
    ),
    post(
        "/api/v1/timers/{timer}/reset",
        "Timers",
        "Stops a timer and sets it back to its full time (timer.reset).",
    ),
    post(
        "/api/v1/messages/{message}/show",
        "Messages",
        "Shows a saved stage message (message.show).",
    ),
    post(
        "/api/v1/messages/hide",
        "Messages",
        "Hides the stage message on air (message.hide).",
    ),
    Endpoint {
        method: "put",
        body: Some(("PlainText", "12")),
        ..post(
            "/api/v1/text/{element}",
            "Messages",
            "A text element shows the body (plain text) instead of its own text, until the next one (text.feed). Send text.feed without text to show its own text again.",
        )
    },
    post(
        "/api/v1/undo",
        "Commands",
        "Undoes the last change to the project (undo).",
    ),
    post("/api/v1/redo", "Commands", "Redoes it (redo)."),
    get(
        "/api/v1/ws",
        "Events",
        "WebSocket: pushes engine events, takes {\"id\", \"command\"} and answers with an ack carrying the same id, in order. {\"subscribe\": [\"status\"]} pushes the Status whenever it changes. See the docs page.",
        Answer::Other("WebSocket upgrade"),
    ),
];

/// The document. `version` is the app's.
pub(crate) fn document(version: &str) -> Value {
    let mut settings = SchemaSettings::draft2020_12();
    settings.definitions_path = "/components/schemas".into();
    let mut generator = settings.into_generator();
    let mut named = Map::new();
    named.insert("Command".into(), schema::<Command>(&mut generator));
    named.insert("Status".into(), schema::<Status>(&mut generator));
    named.insert("Snapshot".into(), schema::<Snapshot>(&mut generator));
    named.insert("Event".into(), schema::<Event>(&mut generator));
    for (name, schema) in [
        ("ScreenStatus", schema::<ScreenStatus>(&mut generator)),
        ("SceneStatus", schema::<SceneStatus>(&mut generator)),
        ("SceneSection", schema::<SceneSection>(&mut generator)),
        ("Source", schema::<Source>(&mut generator)),
        ("TimerStatus", schema::<TimerStatus>(&mut generator)),
        ("MessageStatus", schema::<MessageStatus>(&mut generator)),
        ("LyricsStatus", schema::<LyricsStatus>(&mut generator)),
        ("BibleStatus", schema::<BibleStatus>(&mut generator)),
        ("SongListing", schema::<SongListing>(&mut generator)),
        ("Translation", schema::<Translation>(&mut generator)),
    ] {
        named.insert(name.into(), schema);
    }
    let mut schemas = generator.take_definitions(true);
    for (name, schema) in named {
        // A type the generator inlined (none today) still gets a name.
        if !schemas.contains_key(&name) {
            schemas.insert(name, schema);
        }
    }
    schemas.insert(
        "Ack".into(),
        json!({
            "type": "object",
            "description": "The command ran.",
            "properties": {
                "ok": {"const": true},
                "created": {"type": "string", "description": "The id of what it created, if anything."}
            },
            "required": ["ok"]
        }),
    );
    schemas.insert(
        "Error".into(),
        json!({
            "type": "object",
            "description": "The command was refused or the request was wrong. 400: not a valid request; 401: the token is missing or wrong; 404: nothing has that id or name; 409: the name fits more than one; 422: the command cannot be done now.",
            "properties": {
                "ok": {"const": false},
                "error": {"type": "string", "description": "not_found, ambiguous, invalid, bad_command, unauthorized, unavailable"},
                "message": {"type": "string", "description": "What went wrong, in words."}
            },
            "required": ["ok", "error", "message"]
        }),
    );
    schemas.insert(
        "ShowPassage".into(),
        json!({
            "type": "object",
            "properties": {
                "reference": {"type": "string", "description": "\"Joh 3:16-18\", \"1 Kor 13\", in English or Dutch book names."},
                "translation": {"type": ["string", "null"], "description": "An abbreviation (\"SV\"); none: the one used last."}
            },
            "required": ["reference"]
        }),
    );

    let mut paths = Map::new();
    let mut tags: Vec<&str> = Vec::new();
    for (order, endpoint) in ENDPOINTS.iter().enumerate() {
        let entry = paths
            .entry(endpoint.path)
            .or_insert_with(|| Value::Object(Map::new()));
        let mut op = operation(endpoint);
        // JSON objects lose the order; the docs page sorts by this.
        op["x-order"] = json!(order);
        entry[endpoint.method] = op;
        if !tags.contains(&endpoint.tag) {
            tags.push(endpoint.tag);
        }
    }
    let tags: Vec<Value> = tags.iter().map(|t| json!({"name": t})).collect();
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "ProBS API",
            "version": version,
            "description": "Everything ProBS can do, over HTTP and WebSocket. Every change is a command: POST /api/v1/command takes any of them, and the shortcuts send one each. Scenes, screens, timers, messages and songs are named by id or by name (case ignored). When Settings → API → Require token is on, send `Authorization: Bearer <token>` (or `?token=`)."
        },
        "servers": [{"url": "/"}],
        "components": {
            "schemas": schemas,
            "securitySchemes": {"token": {"type": "http", "scheme": "bearer"}}
        },
        "security": [{}, {"token": []}],
        "tags": tags,
        "paths": paths,
    })
}

fn schema<T: JsonSchema>(generator: &mut SchemaGenerator) -> Value {
    generator.subschema_for::<T>().to_value()
}

fn reference(name: &str) -> Value {
    json!({"$ref": format!("#/components/schemas/{name}")})
}

fn operation(endpoint: &Endpoint) -> Value {
    let mut parameters: Vec<Value> = endpoint
        .path
        .split('/')
        .filter_map(|part| part.strip_prefix('{')?.strip_suffix('}'))
        .map(|name| {
            let description = match name {
                "position" => "Counted from 0.".to_owned(),
                _ => format!("The {name}'s id or name."),
            };
            let schema = if name == "position" {
                json!({"type": "integer", "minimum": 0})
            } else {
                json!({"type": "string"})
            };
            json!({"name": name, "in": "path", "required": true, "description": description, "schema": schema})
        })
        .collect();
    parameters.extend(endpoint.query.iter().map(|(name, description)| {
        json!({"name": name, "in": "query", "required": false, "description": description, "schema": {"type": "string"}})
    }));
    let ok = match endpoint.answer {
        Answer::Ack => {
            json!({"description": "Done.", "content": {"application/json": {"schema": reference("Ack")}}})
        }
        Answer::One(name) => {
            json!({"description": "OK.", "content": {"application/json": {"schema": reference(name)}}})
        }
        Answer::List(name) => {
            json!({"description": "OK.", "content": {"application/json": {"schema": {"type": "array", "items": reference(name)}}}})
        }
        Answer::Other(kind) => json!({"description": kind}),
    };
    let mut op = json!({
        "tags": [endpoint.tag],
        "summary": endpoint.summary,
        "operationId": operation_id(endpoint),
        "parameters": parameters,
        "responses": {
            "200": ok,
            "default": {"description": "Refused.", "content": {"application/json": {"schema": reference("Error")}}}
        }
    });
    if let Some((schema, example)) = endpoint.body {
        op["requestBody"] = if schema == "PlainText" {
            json!({
                "required": true,
                "content": {"text/plain": {"schema": {"type": "string"}, "example": example}}
            })
        } else {
            let example: Value = serde_json::from_str(example).unwrap_or(Value::Null);
            json!({
                "required": true,
                "content": {"application/json": {"schema": reference(schema), "example": example}}
            })
        };
    }
    op
}

/// "post /api/v1/timers/{timer}/start" → "postTimersTimerStart".
fn operation_id(endpoint: &Endpoint) -> String {
    let mut id = endpoint.method.to_owned();
    for part in endpoint.path.trim_start_matches("/api/v1/").split('/') {
        let word = part.trim_start_matches('{').trim_end_matches('}');
        for piece in word.split(['_', '.']) {
            let mut chars = piece.chars();
            if let Some(first) = chars.next() {
                id.extend(first.to_uppercase());
                id.push_str(chars.as_str());
            }
        }
    }
    id
}
