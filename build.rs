//! Builds the Svelte front end into OUT_DIR, from where `web/assets.rs` puts it in the binary.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    for path in [
        "web/src",
        "web/index.html",
        "web/package.json",
        "web/bun.lock",
        "web/vite.config.js",
        "web/svelte.config.js",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("ui");
    bun(&["install", "--frozen-lockfile"]);
    bun(&["run", "build", "--outDir", out.to_str().expect("OUT_DIR is not UTF-8")]);
}

fn bun(args: &[&str]) {
    let status = Command::new("bun").args(args).current_dir("web").status();
    assert!(status.is_ok_and(|s| s.success()), "`bun {}` failed: building Dozy needs Bun", args.join(" "));
}
