//! Which commit is being built, for `blindapi --version`: `$BLINDAPI_COMMIT`, which a
//! release's build sets, or the file `COMMIT` that a source distribution carries. A build
//! that has neither says that it does not know.

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=BLINDAPI_COMMIT");
    let told = std::env::var("BLINDAPI_COMMIT").ok();
    let kept = ["COMMIT", "../COMMIT"].iter().find_map(|file| {
        println!("cargo:rerun-if-changed={file}");
        std::fs::read_to_string(Path::new(file)).ok()
    });
    if let Some(commit) = told.or(kept).map(|commit| commit.trim().to_string()).filter(|commit| !commit.is_empty()) {
        assert!(commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()), "a commit is 40 hex digits");
        println!("cargo:rustc-env=BLINDAPI_COMMIT={commit}");
    }
}
