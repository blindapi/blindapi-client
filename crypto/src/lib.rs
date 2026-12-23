//! BlindAPI client, encryption half: the secret key, the evaluation keys the server needs, and
//! a page's ciphertexts, made here and opened here.
//!
//! The scheme is CKKS, on a chain of primes below 2^31 that the service names in `params.txt`
//! and this library carries by hash.

pub mod arith;
pub mod chain;
pub mod ct;
pub mod encode;
pub mod keys;
pub mod sample;
pub mod secret;
pub mod seeded;

pub use chain::{Chain, SeedRule};

/// Whether this is a build for tests, which takes made-up chains (the `test-only` feature).
/// A build for a user says `false`; whatever packs or ships the library checks it.
pub const TEST_ONLY: bool = cfg!(feature = "test-only");
pub use ct::{Ciphertext, Sealer};
pub use keys::KeyMaker;
pub use sample::Seeds;
pub use secret::Secret;
