//! `blindapi-crypto-test`: the program as tests use it, on any made-up chain and with
//! `keygen --root` (keys from a root the caller names). It exists only
//! in a build with the `test-only` feature, and is never the program a user is given:
//!
//!     cargo build --release -p blindapi-crypto --features test-only --bin blindapi-crypto-test
//!
//! What it does and how it is called is the comment at the top of `program.rs`. It holds a
//! chain to nothing, so a key it makes is a test's key and no more.

#[path = "../program.rs"]
mod program;

fn main() {
    program::run(&program::Build { name: "blindapi-crypto-test", read: blindapi_crypto::Chain::read_made_up, hint: "", roots: true });
}
