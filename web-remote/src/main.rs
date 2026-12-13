//! The ProBS web remote (M6-05): a Leptos page for a phone or iPad, served by
//! the ProBS API at `/remote` (`cargo xtask remote` builds it with trunk into
//! `web-remote/dist`). It talks to ProBS over the API's WebSocket.

mod app;
mod link;
mod status;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
