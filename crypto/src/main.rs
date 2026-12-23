//! `blindapi-crypto`: a small program around the library. What it does and how it is called is the comment at the top of `program.rs`.
//!
//! It reads the chain its operator names within the hard bounds a secret key is used in
//! (`Chain::parse`): the analysed ring and nothing a real chain is not, and makes keys from
//! the system's randomness only. A test's made-up chain on a small ring, and keys from a
//! root the caller names (`--root`), go to `blindapi-crypto-test`, which only a build for
//! tests has.

mod program;

fn main() {
    program::run(&program::Build {
        name: "blindapi-crypto",
        read: blindapi_crypto::Chain::read,
        hint: "\n(a test's made-up chain is for the program built for tests: cargo build --release -p blindapi-crypto --features test-only --bin blindapi-crypto-test)",
        roots: false,
    });
}
