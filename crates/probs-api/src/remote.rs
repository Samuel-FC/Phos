//! Serves the web remote (M6-05) at `/remote/`: the files `trunk` builds into
//! `web-remote/dist` (`cargo xtask remote`). Release builds embed them; debug
//! builds read them from disk on every request, so a rebuilt remote shows on
//! the next reload. The files hold no secrets and need no token; the remote
//! asks for one when the API requires it.

use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

/// Relative to this crate's Cargo.toml. Missing until `cargo xtask remote`
/// ran; then the page says how to build it.
#[derive(Embed)]
#[folder = "../../web-remote/dist"]
#[allow_missing = true]
struct Files;

pub(crate) async fn index() -> Response {
    file("index.html")
}

pub(crate) async fn asset(Path(path): Path<String>) -> Response {
    file(if path.is_empty() { "index.html" } else { &path })
}

fn file(path: &str) -> Response {
    let Some(file) = Files::get(path) else {
        return if path == "index.html" {
            not_built()
        } else {
            (StatusCode::NOT_FOUND, "not found").into_response()
        };
    };
    // trunk puts a hash in every other file name, so they never change.
    let cache = if path == "index.html" {
        "no-cache"
    } else {
        "public, max-age=31536000, immutable"
    };
    (
        [
            (header::CONTENT_TYPE, content_type(path)),
            (header::CACHE_CONTROL, cache),
        ],
        file.data,
    )
        .into_response()
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("webmanifest") => "application/manifest+json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn not_built() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        "<!doctype html><meta charset=utf-8><title>ProBS Remote</title>\
         <body style=\"font-family:system-ui;background:#0f1115;color:#e6e8eb;padding:24px\">\
         <h1>ProBS Remote</h1><p>This build of ProBS has no web remote. \
         Build it with <code>cargo xtask remote</code> and start ProBS again.</p>\
         <p><a style=\"color:#8ab4f8\" href=\"/api/docs\">API docs</a></p></body>",
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::{Embed as _, Files, content_type};

    #[test]
    fn a_built_remote_is_served() {
        // `allow_missing` hides a wrong folder: check it whenever the remote
        // has been built.
        let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web-remote/dist/index.html")
            .exists();
        assert_eq!(Files::get("index.html").is_some(), built);
    }

    #[test]
    fn wasm_is_served_as_wasm() {
        // Browsers stream-compile only `application/wasm`.
        assert_eq!(content_type("app-1a2b_bg.wasm"), "application/wasm");
        assert_eq!(content_type("index.html"), "text/html; charset=utf-8");
        assert_eq!(content_type("noext"), "application/octet-stream");
    }
}
