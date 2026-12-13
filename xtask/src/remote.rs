//! `cargo xtask remote`: builds the web remote (`web-remote/`, Leptos) with
//! trunk into `web-remote/dist`, which `probs-api` serves at `/remote` and
//! embeds in release builds (M6-05). `bundle` runs it first, so every app it
//! builds has the remote.

use std::process::Command;

use anyhow::{Context as _, Result};

use crate::util::{self, Args};

pub fn run(args: Args) -> Result<()> {
    args.finish()?;
    build()
}

pub fn build() -> Result<()> {
    let mut trunk = Command::new("trunk");
    // Release mode with the size-optimised `wasm-release` profile (Trunk.toml).
    trunk
        .current_dir(util::root().join("web-remote"))
        .args(["build", "--release"]);
    if std::env::var_os("CI").is_some() {
        trunk.arg("--locked");
    }
    util::run(&mut trunk).context(
        "building the web remote needs trunk (`cargo install trunk --locked`) \
         and the wasm32-unknown-unknown target (rust-toolchain.toml lists it)",
    )
}
