//! The chain of primes and what keys the service asks for, as `params.txt` says them.
//!
//! The file comes from the server, which is the party the keys are meant to keep out. So a
//! device does not take it on trust, in three steps that each stand alone:
//!
//! * [`Chain::pinned`] is how a device reads a chain: the file's SHA-256 must be one this
//!   build of the library carries ([`PINS`]), whatever the server says its hash is.
//! * [`Chain::parse`] holds any chain a secret key is used on to hard bounds, whatever its
//!   hash: the ring, the size of the whole modulus, the sparse helper secret, and the
//!   counts ([`RING`] and the constants after it).
//! * A secret key belongs to one set of parameters, named by the hash of the lines its
//!   security rests on ([`Chain::secret_id`]); the `sdk` keeps it under that name and never
//!   uses it under another. Files that differ only in which keys they ask for, or in how a
//!   key's public seed is expanded, are one set of parameters and share the key; the
//!   bundle made for each is its own, from seeds bound to that file ([`Seeds::for_bundle`]).
//!
//! [`Chain::keyless`] reads any well-formed chain, for a program that holds no secret key;
//! nothing that takes a secret key accepts what it returns.

use crate::arith::Prime;
use crate::sample::{uniform, Seed};
use crate::seeded;
use sha2::{Digest, Sha256};

/// Rotations the client sends master keys for.
pub const MASTER_STEPS: [usize; 8] = [1, 4, 16, 64, 256, 1024, 4096, 16384];

/// The ring a secret key is made for: no other is accepted.
pub const RING: usize = 65536;
/// The most bits the ciphertext primes and the special primes may come to together. Keys are
/// encryptions under the secret key at that whole modulus, and this is where 128 bits of
/// security end for a uniform ternary secret on [`RING`] (the table of the
/// Homomorphic Encryption Standard for classical attacks). The chains this library carries
/// have 1,705.3 bits.
pub const MODULUS_BITS: f64 = 1747.0;
/// The most ciphertext primes, special primes, digits, full-size automorphism keys and model
/// rotations: what the chains carried here have (54, 9, 6, 25 and 85), with a little room.
pub const MOST_Q: usize = 64;
pub const MOST_P: usize = 16;
pub const MOST_DIGITS: usize = 8;
pub const MOST_FULL: usize = 64;
pub const MOST_MODEL: usize = 256;
/// The sparse helper secret is never lighter than this, whatever chain asks: the
/// lightest weight anyone has analysed for this ring. The weight a chain may ask for is
/// pinned with the chain ([`Pin::sparse`]); this is the floor under every pin.
pub const SPARSE_WEIGHT_AT_LEAST: usize = 32;
/// The most bits the modulus of the key down to the sparse secret may come to (its
/// ciphertext primes and the special primes it is made over). That key is an encryption
/// under the sparse secret, so its modulus is what the sparse secret's security is counted
/// at. The chains carried here make it over 2 ciphertext primes and 9 special ones, 307.64
/// bits. No published table covers a secret this sparse. The size rests on the authors' own
/// estimate, which is not in this repository and does not count the newest published attacks
/// on such keys, and no outside cryptographer has reviewed it yet. A chain that makes the key
/// larger than today's is refused.
pub const SPARSE_MODULUS_BITS: f64 = 310.0;
/// A fresh ciphertext's scale lies between 2 to these powers.
pub const SCALE_BITS: (f64, f64) = (20.0, 62.0);
/// Opening looks at as many of a ciphertext's primes as hold its scale and this many bits
/// more: values up to 2^39 in magnitude, far beyond what a model's numbers reach. A
/// reply comes on exactly those primes.
pub const HEADROOM_BITS: f64 = 40.0;
/// How far a reply's stated scale may be from the chain's own and still be that scale: the
/// rounding of a few floating-point steps.
pub const SCALE_TOLERANCE: f64 = 1e-9;

/// A chain this library makes keys for, carried in the library by the SHA-256 of its
/// `params.txt`. What the sparse helper secret is on that chain is carried with it,
/// because it is the outcome of a security estimate for that chain and not one number for
/// all: a file with the right hash and another sparse secret would be a mistake in this
/// table, and is refused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    /// A name for a person.
    pub name: &'static str,
    /// Of the chain's `params.txt`, as 64 lower-case hex digits.
    pub sha256: &'static str,
    /// The sparse secret this chain's keys are made with, or `None` for a chain that asks
    /// for no sparse-secret keys.
    pub sparse: Option<SparsePin>,
    /// Where its set of parameters stands among the ones this library has carried, counted
    /// from 0 ([`step_of`]): a device's keys go from one step to a later one and never back.
    pub step: u32,
}

/// The sparse helper secret of one chain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SparsePin {
    /// Coefficients of the sparse secret that are not zero.
    pub weight: usize,
    /// Ciphertext primes the key down to it is made over.
    pub primes: usize,
    /// Special primes that key is made over.
    pub specials: usize,
    /// The bits of that key's wide error ([`crate::sample::wide`]), or 0 for the narrow
    /// error every other key has.
    pub wide: usize,
}

/// The sparse helper secret of the chains carried: weight 32, its key made over the chain's
/// first 2 ciphertext primes and all 9 special ones.
const WEIGHT_32_OVER_2_AND_9: Option<SparsePin> = Some(SparsePin { weight: 32, primes: 2, specials: 9, wide: 0 });

/// The same with a wide error on the key down to it ([`crate::sample::wide`]), of 141 bits.
const WEIGHT_32_AND_A_WIDE_ERROR: Option<SparsePin> = Some(SparsePin { weight: 32, primes: 2, specials: 9, wide: 141 });

/// The chains a device makes keys for. They differ in how a key's seed is expanded and in
/// which keys they ask for. The files themselves, as a device receives them, are in
/// `tests/fixtures/chains`, and a test holds every pin to its file and every file to the
/// bounds.
///
/// To accept another chain, add a line: the SHA-256 of its `params.txt` and the sparse
/// secret the security estimate for it was run on, and its file beside the others. Nothing
/// else in the library changes. To stop accepting one, remove its line. A chain on another
/// set of parameters gets a [`Pin::step`] one above the last: files with one step are one
/// set of parameters, and no two sets share a step.
///
/// `library-8-8-error-141` is `library-8-8` with one line changed: the key
/// down to the sparse secret is made with a wide error, 141 bits, a defence against the
/// attacks that look for a sparse secret through that key. No number is claimed for what it
/// adds: the authors' estimate for this key ([`SPARSE_MODULUS_BITS`]) was not run again with
/// the wide error.
/// `library-2-2-error-141` is the same change to `library-2-2`, for a release that takes its
/// keys in two uploads.
pub const PINS: &[Pin] = &[
    Pin { name: "shake-8-8", sha256: "d67ee554aebbb7d5eee2544329841c500df19be4aca74f574f4bc5d7c7a712ec", sparse: WEIGHT_32_OVER_2_AND_9, step: 0 },
    Pin { name: "shake-4-4", sha256: "8c87e18b4de737cd1c33133fea1ccac3160c92cb2560bb03c255642f032258dd", sparse: WEIGHT_32_OVER_2_AND_9, step: 0 },
    Pin { name: "shake-2-2", sha256: "83c2f8fb83e9553e06fad159c0698021395c6cdd53cffb6dac1332df54918bb7", sparse: WEIGHT_32_OVER_2_AND_9, step: 0 },
    Pin { name: "library-8-8", sha256: "bf73f159535bdc4fce5cb8f37cfef0e29b7d430ab5ed938aa2483061780e61b5", sparse: WEIGHT_32_OVER_2_AND_9, step: 0 },
    Pin { name: "library-4-4", sha256: "f2f168e26b5467931930b439b22bb42876ff65d362a2c01be40bcf03c5cc0399", sparse: WEIGHT_32_OVER_2_AND_9, step: 0 },
    Pin { name: "library-2-2", sha256: "ab7e5c9c77599d19c391cf95332da06cb600a3b2dc5290e5c87ac53577cbe1ba", sparse: WEIGHT_32_OVER_2_AND_9, step: 0 },
    Pin { name: "library-8-8-error-141", sha256: "d457a3d86c5e1fab97e68724a8eac9cffc2762b6d41c7c671d248d5bf071c80a", sparse: WEIGHT_32_AND_A_WIDE_ERROR, step: 1 },
    Pin { name: "library-2-2-error-141", sha256: "0c9be7e342d56ce9eb35d240fdfc70ad818ed120c5abeb5767aee83be45e3443", sparse: WEIGHT_32_AND_A_WIDE_ERROR, step: 1 },
];

/// Where the parameters of the chain with this SHA-256 stand in the order this library
/// carries them in ([`Pin::step`]), or `None` for a chain it does not carry.
///
/// A server names the chain a release is on. That this library carries a chain says a key
/// may be made for it; the order says that a device which has keys for later parameters
/// makes none for earlier ones, so that a server cannot take a device back to parameters it
/// has left, nor move it to and fro and have it make and send keys for ever: it can cause
/// one change of key a step.
pub fn step_of(sha256: &str) -> Option<u32> {
    #[cfg(any(test, feature = "test-only"))]
    if let Some(step) = made_up_chains::step(sha256) {
        return Some(step);
    }
    PINS.iter().find(|pin| pin.sha256 == sha256).map(|pin| pin.step)
}

/// How far a chain was checked when it was read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Checked {
    /// Well formed and no more ([`Chain::keyless`]). No secret key is used on it.
    Layout,
    /// Held to the hard bounds ([`Chain::parse`]).
    Bounds,
    /// One of [`PINS`], and held to the hard bounds ([`Chain::pinned`]): what a device uses.
    Pinned,
    /// A made-up chain in a build for tests, held to nothing.
    MadeUp,
}

#[derive(Clone)]
pub struct Chain {
    pub n: usize,
    /// Ciphertext primes, then special primes, in the library's order.
    pub primes: Vec<Prime>,
    /// How many of `primes` are ciphertext primes.
    pub q: usize,
    /// Ciphertext primes to a digit.
    pub digit: usize,
    /// Automorphisms that need a key at full size.
    pub full: Vec<usize>,
    /// Keys made elsewhere, passed through as they are.
    pub raw: Vec<usize>,
    /// Ciphertext primes the keys for the rotations under `model` cover.
    pub model_limbs: usize,
    /// The rotations under `model` with their automorphisms.
    pub model: Vec<(i64, usize)>,
    /// The sparse helper secret, when the chain asks for its two keys.
    pub sparse: Option<Sparse>,
    /// A page's ciphertext: how many ciphertext primes it has and the scale of its values.
    pub fresh: Option<(usize, f64)>,
    pub slots: usize,
    /// How a key's public seed is expanded into its uniform half.
    pub seeds: SeedRule,
    /// Every scale a ciphertext of the chain can state (the line `scales`), for a chain
    /// whose scale differs from level to level; empty for one that says nothing, whose
    /// ciphertexts all state the fresh one.
    pub scales: Vec<f64>,
    /// The SHA-256 of the `params.txt` this was read from, as 64 lower-case hex digits: the
    /// name the service's calls give the chain, and what a key bundle belongs to.
    id: String,
    /// The file itself, for whoever has to hand the chain on ([`Chain::text`]).
    text: String,
    /// The SHA-256 of the lines a secret key's security rests on ([`Chain::secret_id`]).
    secret_id: String,
    checked: Checked,
}

/// What a key's 32-byte public seed means (the line `seeds` of `params.txt`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SeedRule {
    /// The first rule, and the only one for a chain that says nothing: the
    /// half's coefficients from SHAKE-256 of the seed and a label ([`crate::sample::uniform`]).
    Shake,
    /// The second: the half's values from ChaCha12 ([`crate::seeded`]).
    Library,
}

/// The line `sparse WEIGHT DOWN:PRIMES UP`: two keys, one from the main secret
/// to a helper secret with `weight` coefficients that are not zero, over `primes` ciphertext
/// primes and named `down`, and one back at full size, named `up`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sparse {
    pub weight: usize,
    pub down: usize,
    pub primes: usize,
    pub up: usize,
    /// A fourth number on the line: the key down to the sparse secret is made with a wide
    /// error of that many bits ([`crate::sample::wide`]), and no other key is. 0 where the
    /// line has three numbers.
    pub wide: usize,
}

/// The lines of a `params.txt` this code knows. A chain with any other line asks for
/// something this code would not do.
const LINES: [&str; 12] = ["n", "q", "p", "digit", "full", "raw", "model", "sparse", "fresh", "slots", "seeds", "scales"];

/// The SHA-256 of a `params.txt`, as the service's calls name a chain.
pub fn id_of(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(any(test, feature = "test-only"))]
mod made_up_chains {
    use std::sync::Mutex;

    /// The made-up chain the libraries' end-to-end tests share, and the file whose keys go
    /// first where those tests send a device's keys in two uploads: the same chain with a
    /// shorter list of keys.
    const END_TO_END: [&str; 2] = [
        include_str!("../../e2e/params.txt"),
        include_str!("../../e2e/first-params.txt"),
    ];
    static ALLOWED: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());

    pub fn allow(text: &str, step: u32) {
        let id = super::id_of(text);
        let mut allowed = ALLOWED.lock().expect("no test holds this while it fails");
        allowed.retain(|(have, _)| *have != id);
        allowed.push((id, step));
    }

    pub fn step(id: &str) -> Option<u32> {
        if END_TO_END.iter().any(|text| id == super::id_of(text)) {
            return Some(0);
        }
        ALLOWED.lock().expect("no test holds this while it fails").iter().find(|(have, _)| have == id).map(|(_, step)| *step)
    }

    pub fn allowed(id: &str) -> bool {
        step(id).is_some()
    }
}

/// In a build for tests only: let [`Chain::pinned`] take this made-up chain as if the
/// library carried it, for as long as the process runs. No build for a user has this.
#[cfg(any(test, feature = "test-only"))]
pub fn allow_made_up(text: &str) {
    made_up_chains::allow(text, 0)
}

/// The same for a made-up chain on parameters that stand at a later step ([`step_of`]).
#[cfg(any(test, feature = "test-only"))]
pub fn allow_made_up_at(text: &str, step: u32) {
    made_up_chains::allow(text, step)
}

impl Chain {
    /// A chain a secret key may be used on: well formed and within the hard bounds, whatever
    /// its hash. This is for a program whose operator names the file (`blindapi-crypto`); a
    /// device, which is handed its chain by the server, reads it with [`Chain::pinned`].
    pub fn parse(text: &str) -> Result<Chain, String> {
        Chain::read_as(text, Checked::Bounds)
    }

    /// How a device reads the chain a release names: only a `params.txt` whose SHA-256 this
    /// library carries ([`PINS`]) is a chain at all, and it is held to the hard bounds and to
    /// the sparse secret pinned with it besides. The hash is taken here, from the text
    /// itself, never from what came with it.
    pub fn pinned(text: &str) -> Result<Chain, String> {
        Chain::pinned_among(text, PINS)
    }

    fn pinned_among(text: &str, pins: &[Pin]) -> Result<Chain, String> {
        let id = id_of(text);
        if let Some(pin) = pins.iter().find(|pin| pin.sha256 == id) {
            let chain = Chain::read_as(text, Checked::Pinned)?;
            let asked = chain.sparse.map(|sparse| SparsePin { weight: sparse.weight, primes: sparse.primes, specials: chain.specials(), wide: sparse.wide });
            if asked != pin.sparse {
                return Err(format!("params: the sparse secret of the chain {} is not the one this library carries for it", pin.name));
            }
            return Ok(chain);
        }
        #[cfg(any(test, feature = "test-only"))]
        if made_up_chains::allowed(&id) {
            return Chain::read_as(text, Checked::MadeUp);
        }
        Err(format!(
            "this version of the library makes no keys for the chain the service names ({id}): it carries {} chains, and a chain is accepted only with a version that carries it",
            pins.len()
        ))
    }

    /// Whether this library carries the chain with this SHA-256: what a device asks before
    /// it fetches a release's `params.txt` at all.
    pub fn carries(sha256: &str) -> bool {
        #[cfg(any(test, feature = "test-only"))]
        if made_up_chains::allowed(sha256) {
            return true;
        }
        PINS.iter().any(|pin| pin.sha256 == sha256)
    }

    /// Any well-formed chain, for a program that holds no secret key and only reads a
    /// bundle. Nothing that takes a secret key accepts the result ([`Chain::may_hold_a_secret`]).
    pub fn keyless(text: &str) -> Result<Chain, String> {
        Chain::read_as(text, Checked::Layout)
    }

    /// In a build for tests only: a made-up chain on any ring, held to nothing, that a
    /// made-up secret key may be used on. No build for a user has this.
    #[cfg(any(test, feature = "test-only"))]
    pub fn parse_made_up(text: &str) -> Result<Chain, String> {
        Chain::read_as(text, Checked::MadeUp)
    }

    /// The SHA-256 of the `params.txt` this chain was read from: the chain as the service
    /// names it, and what a key bundle is for.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The `params.txt` this was read from, whole: what another program or thread reads the
    /// same chain from, holding it to the library's list again.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What a device names its secret key by: the SHA-256 of the lines the key's security
    /// rests on, which are the ring, the ciphertext primes, the special primes, the primes
    /// to a digit and the sparse secret (its weight and the primes of the key down to it).
    /// Two files with these lines the same are one set of parameters, whatever keys each
    /// asks for and however each expands a key's seed, and a device uses one secret key for them: the keys for a short list of
    /// rotations and the keys for a long one are then one user's keys. A file with another
    /// ring, another prime or another sparse secret is another set of parameters and gets
    /// a secret key of its own, so that nobody who chooses a second set of parameters
    /// learns anything of the key that guards the first.
    pub fn secret_id(&self) -> &str {
        &self.secret_id
    }

    pub fn checked(&self) -> Checked {
        self.checked
    }

    /// Whether a secret key may be used on this chain: not on one read without the bounds.
    pub fn may_hold_a_secret(&self) -> Result<(), String> {
        match self.checked {
            Checked::Layout => Err("the chain was read without the bounds a secret key is used within".into()),
            Checked::Bounds | Checked::Pinned | Checked::MadeUp => Ok(()),
        }
    }

    fn read_as(text: &str, checked: Checked) -> Result<Chain, String> {
        let mut rows = std::collections::HashMap::new();
        for line in text.lines() {
            let mut words = line.split_whitespace();
            if let Some(name) = words.next() {
                let again = rows.insert(name, words.collect::<Vec<_>>()).is_some();
                // Where a secret key is at stake a line is said once and is one this code
                // follows; a program that holds none reads what it knows, as it always did.
                if checked != Checked::Layout && (again || !LINES.contains(&name)) {
                    return Err(format!("params: a line this client does not follow, or one said twice ({name})"));
                }
            }
        }
        let numbers = |name: &str| -> Result<Vec<u64>, String> {
            rows.get(name)
                .map(|words| words.iter().map(|w| w.parse::<u64>().map_err(|_| format!("params: bad number {w:?} in {name}"))).collect())
                .unwrap_or_else(|| Ok(Vec::new()))
        };
        let one = |name: &str| -> Result<usize, String> {
            numbers(name)?.first().map(|&x| x as usize).ok_or_else(|| format!("params: no {name}"))
        };
        // A chain that asks for keys this code cannot make is refused, not half followed:
        // keys made another way for it would be other keys.
        let seeds = match rows.get("seeds").map(|words| words.as_slice()) {
            None | Some(["shake"]) => SeedRule::Shake,
            Some(["library"]) => SeedRule::Library,
            Some(how) => {
                return Err(format!(
                    "params: the chain asks for seeds expanded a way this client does not know ({})",
                    how.join(" ")
                ))
            }
        };
        let n = one("n")?;
        let (q, p) = (numbers("q")?, numbers("p")?);
        if q.is_empty() || p.is_empty() {
            return Err("params: no primes".into());
        }
        // Before any prime's tables are made: a file from the server does not get to ask
        // for a ring or a number of primes of its own choosing.
        if !matches!(checked, Checked::Layout | Checked::MadeUp) && (n != RING || q.len() > MOST_Q || p.len() > MOST_P) {
            return Err(format!(
                "params: ring {n} with {} and {} primes, where a secret key is used on ring {RING} with at most {MOST_Q} and {MOST_P}",
                q.len(),
                p.len()
            ));
        }
        // The same error polynomial is reduced modulo every prime of a key, so a prime said
        // twice would give the secret key away by one subtraction.
        let all: Vec<u64> = q.iter().chain(&p).copied().collect();
        if all.iter().enumerate().any(|(i, x)| all[..i].contains(x)) {
            return Err("params: a prime is in the chain twice".into());
        }
        let primes = all.iter().map(|&x| Prime::new(x, n)).collect::<Result<Vec<_>, _>>()?;
        let automorphism = |k: usize, what: &str| -> Result<usize, String> {
            if k % 2 == 1 && k < 2 * n {
                Ok(k)
            } else {
                Err(format!("params: {k} in {what} is not an automorphism of the ring"))
            }
        };
        let mut model = Vec::new();
        let mut model_limbs = 0;
        if let Some(words) = rows.get("model") {
            let bad = |w: &str| format!("params: bad model entry {w:?}");
            model_limbs = words.first().ok_or("params: empty model line")?.parse().map_err(|_| bad(words[0]))?;
            for w in &words[1..] {
                let (rotation, k) = w.split_once(':').ok_or_else(|| bad(w))?;
                model.push((rotation.parse().map_err(|_| bad(w))?, automorphism(k.parse().map_err(|_| bad(w))?, "model")?));
            }
        }
        let scale = |word: &str| -> Result<f64, String> {
            word.parse::<f64>().ok().filter(|scale| scale.is_finite() && *scale >= 1.0).ok_or_else(|| format!("params: {word:?} is not a scale"))
        };
        let fresh = match rows.get("fresh") {
            Some(words) if words.len() == 2 => Some((words[0].parse().map_err(|_| "params: bad fresh line")?, scale(words[1])?)),
            Some(_) => return Err("params: bad fresh line".into()),
            None => None,
        };
        let scales = rows.get("scales").map(|words| words.iter().map(|word| scale(word)).collect::<Result<Vec<_>, _>>()).transpose()?.unwrap_or_default();
        let sparse = match rows.get("sparse").map(|words| words.as_slice()) {
            Some([weight, down, up, wide @ ..]) if wide.len() <= 1 => {
                let bad = || "params: bad sparse line".to_string();
                let (down, primes) = down.split_once(':').ok_or_else(bad)?;
                // A fourth number is the bits of the wide error, and is never 0: a line
                // that asks for none has three numbers, so one chain has one writing.
                let wide = match wide.first() {
                    Some(bits) => bits.parse().ok().filter(|bits| crate::sample::WIDE_BITS.contains(bits)).ok_or_else(bad)?,
                    None => 0,
                };
                Some(Sparse {
                    weight: weight.parse().map_err(|_| bad())?,
                    down: down.parse().map_err(|_| bad())?,
                    primes: primes.parse().map_err(|_| bad())?,
                    up: up.parse().map_err(|_| bad())?,
                    wide,
                })
            }
            Some(_) => return Err("params: bad sparse line".into()),
            None => None,
        };
        let full = numbers("full")?.into_iter().map(|k| automorphism(k as usize, "full")).collect::<Result<Vec<_>, _>>()?;
        if full.iter().enumerate().any(|(i, k)| full[..i].contains(k)) {
            return Err("params: a key is asked for twice in full".into());
        }
        let chain = Chain {
            n,
            primes,
            q: q.len(),
            digit: one("digit")?,
            full,
            raw: numbers("raw")?.into_iter().map(|x| x as usize).collect(),
            model_limbs,
            model,
            sparse,
            fresh,
            slots: if rows.contains_key("slots") { one("slots")? } else { n / 2 },
            seeds,
            scales,
            id: id_of(text),
            text: text.to_string(),
            secret_id: String::new(),
            checked,
        };
        let chain = Chain { secret_id: chain.parameters(), ..chain };
        if chain.digit == 0 || chain.model_limbs > chain.q || chain.fresh.is_some_and(|(primes, _)| primes == 0 || primes > chain.q) {
            return Err("params: digit, model or fresh out of range".into());
        }
        // The two keys of the sparse-secret step are kept under numbers that are no
        // automorphism's, so that they take no real key's place.
        if chain.sparse.is_some_and(|s| s.weight == 0 || s.weight > n || s.primes == 0 || s.primes > chain.q || s.down == s.up || chain.full.contains(&s.down) || chain.full.contains(&s.up)) {
            return Err("params: sparse line out of range".into());
        }
        if chain.slots != n / 2 {
            return Err(format!("params: {} slots, but only full packing ({}) is supported", chain.slots, n / 2));
        }
        if !matches!(checked, Checked::Layout | Checked::MadeUp) {
            chain.within_bounds()?;
        }
        Ok(chain)
    }

    /// Whether `first` is this chain's file with a shorter list of keys at full size: the
    /// file a release names as `first`, whose keys a device may send before the rest.
    /// The two are one set of parameters
    /// and say the same in every line but `full`, and every key `first` asks for at full
    /// size this chain asks for too, with at least one more. The keys the two have in
    /// common are then the same keys, and the ones this chain adds are a file by
    /// themselves ([`crate::KeyMaker::rest`]).
    pub fn has_first(&self, first: &Chain) -> Result<(), String> {
        let same = self.secret_id == first.secret_id
            && self.seeds == first.seeds
            && self.raw == first.raw
            && self.model_limbs == first.model_limbs
            && self.model == first.model
            && self.sparse == first.sparse
            && self.fresh == first.fresh
            && self.slots == first.slots
            && self.scales == first.scales;
        if !same {
            return Err("the two files of a release differ in more than the keys they ask for at full size".into());
        }
        if first.full.iter().any(|k| !self.full.contains(k)) || first.full.len() >= self.full.len() {
            return Err("the first file of a release asks for a key at full size that the whole file does not, or for all of them".into());
        }
        // The keys that are not at full size (the masters and the encryption of zero) come with the first part. Both files must ask
        // for them or neither, or the two parts would not be the whole file's keys.
        if self.derives() != first.derives() {
            return Err("the two files of a release differ in whether the model's keys are derived".into());
        }
        Ok(())
    }

    /// Whether some rotation under `model` has no key at full size, so that the device sends
    /// master keys.
    pub fn derives(&self) -> bool {
        self.model.iter().any(|(_, k)| !self.full.contains(k))
    }

    /// The lines a secret key's security rests on, written one way, and hashed.
    fn parameters(&self) -> String {
        let primes = |range: std::ops::Range<usize>| range.map(|i| self.primes[i].p.to_string()).collect::<Vec<_>>().join(" ");
        // A wide error for the key down to the sparse secret is other parameters, and gets
        // a secret key of its own; a chain without one is written as it always was.
        let sparse = self.sparse.map_or("none".to_string(), |sparse| match sparse.wide {
            0 => format!("{} {}", sparse.weight, sparse.primes),
            wide => format!("{} {} {wide}", sparse.weight, sparse.primes),
        });
        id_of(&format!(
            "n {}\nq {}\np {}\ndigit {}\nsparse {sparse}\n",
            self.n,
            primes(0..self.q),
            primes(self.q..self.primes.len()),
            self.digit
        ))
    }

    /// The bits the primes at `positions` come to together.
    pub fn bits(&self, positions: impl Iterator<Item = usize>) -> f64 {
        positions.map(|i| (self.primes[i].p as f64).log2()).sum()
    }

    /// The hard bounds: what holds for every chain a secret key is used on, whatever its
    /// hash and whoever names it. Each is a line the server could otherwise move.
    fn within_bounds(&self) -> Result<(), String> {
        if self.n != RING {
            return Err(format!("params: ring {}, where a secret key is used on ring {RING} only", self.n));
        }
        if self.q > MOST_Q || self.specials() > MOST_P || self.digits(self.q) > MOST_DIGITS || self.full.len() > MOST_FULL || self.model.len() > MOST_MODEL {
            return Err(format!(
                "params: {} ciphertext primes, {} special primes, {} digits, {} keys at full size and {} model rotations: outside the bounds ({MOST_Q}, {MOST_P}, {MOST_DIGITS}, {MOST_FULL}, {MOST_MODEL})",
                self.q,
                self.specials(),
                self.digits(self.q),
                self.full.len(),
                self.model.len()
            ));
        }
        // Every key is an encryption under the secret key at the whole modulus.
        let whole = self.bits(0..self.primes.len());
        if whole > MODULUS_BITS {
            return Err(format!("params: a modulus of {whole:.1} bits, where ring {RING} bears {MODULUS_BITS} at 128 bits of security"));
        }
        if let Some(sparse) = self.sparse {
            let down = self.bits(self.limbs(sparse.primes).into_iter());
            if sparse.weight < SPARSE_WEIGHT_AT_LEAST || down > SPARSE_MODULUS_BITS {
                return Err(format!(
                    "params: a sparse secret of weight {} under a key of {down:.1} bits, where the weight is at least {SPARSE_WEIGHT_AT_LEAST} and the key at most {SPARSE_MODULUS_BITS} bits",
                    sparse.weight
                ));
            }
        }
        let (low, high) = SCALE_BITS;
        let in_range = |scale: f64| (low..=high).contains(&scale.log2());
        if self.fresh.is_some_and(|(_, scale)| !in_range(scale)) || self.scales.iter().any(|&scale| !in_range(scale)) {
            return Err(format!("params: a scale outside 2^{low} to 2^{high}"));
        }
        Ok(())
    }

    /// The scales a ciphertext of a reply may state: the chain's own list when it has one,
    /// else a fresh ciphertext's. A reply that states any other is not a reply.
    pub fn reply_scales(&self) -> Vec<f64> {
        match (self.scales.is_empty(), self.fresh) {
            (false, _) => self.scales.clone(),
            (true, Some((_, scale))) => vec![scale],
            (true, None) => Vec::new(),
        }
    }

    /// The chain's own scale that `stated` is, to within rounding, if it is one.
    pub fn reply_scale(&self, stated: f64) -> Option<f64> {
        self.reply_scales().into_iter().find(|own| (stated / own - 1.0).abs() <= SCALE_TOLERANCE)
    }

    /// The fewest of the chain's first primes that hold `scale` and [`HEADROOM_BITS`] more:
    /// the primes a reply comes on, and all that opening looks at.
    /// At most `most` (the primes a ciphertext has).
    pub fn primes_to_open(&self, scale: f64, most: usize) -> usize {
        let (mut count, mut bits) = (0, 0.0);
        while count < most.min(self.q) && (count == 0 || bits < scale.log2() + HEADROOM_BITS) {
            bits += (self.primes[count].p as f64).log2();
            count += 1;
        }
        count
    }

    /// The uniform half of the key with public seed `seed` at digit `d` on the chain's prime
    /// `i`, transformed. Under the library's rule the seed gives it in that form.
    pub fn half(&self, seed: &Seed, d: usize, i: usize) -> Vec<u32> {
        let prime = &self.primes[i];
        match self.seeds {
            SeedRule::Library => seeded::expand(&seeded::words_of(seed), d as u32, prime.p, self.n),
            SeedRule::Shake => {
                let mut half = uniform(seed, &format!("{d}.{i}"), prime);
                prime.ntt(&mut half);
                half
            }
        }
    }

    /// The same as coefficients, which is how a key file holds it.
    pub fn half_coefficients(&self, seed: &Seed, d: usize, i: usize) -> Vec<u32> {
        match self.seeds {
            SeedRule::Library => {
                let mut half = self.half(seed, d, i);
                self.primes[i].intt(&mut half);
                half
            }
            SeedRule::Shake => uniform(seed, &format!("{d}.{i}"), &self.primes[i]),
        }
    }

    /// A chain from a file its operator names, held to the hard bounds ([`Chain::parse`]).
    pub fn read(path: &std::path::Path) -> Result<Chain, String> {
        Chain::parse(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
    }

    /// The same for a program that holds no secret key ([`Chain::keyless`]).
    pub fn read_keyless(path: &std::path::Path) -> Result<Chain, String> {
        Chain::keyless(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
    }

    /// In a build for tests only: a made-up chain from a file ([`Chain::parse_made_up`]).
    #[cfg(any(test, feature = "test-only"))]
    pub fn read_made_up(path: &std::path::Path) -> Result<Chain, String> {
        Chain::parse_made_up(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
    }

    pub fn specials(&self) -> usize {
        self.primes.len() - self.q
    }

    /// Positions of the first `q_limbs` ciphertext primes and the special primes.
    pub fn limbs(&self, q_limbs: usize) -> Vec<usize> {
        (0..q_limbs).chain(self.q..self.primes.len()).collect()
    }

    pub fn digits(&self, q_limbs: usize) -> usize {
        q_limbs.div_ceil(self.digit)
    }

    /// The automorphism for a rotation by `rotation` slots.
    pub fn index(&self, rotation: usize) -> usize {
        let m = 2 * self.n;
        (0..rotation % (self.n / 2)).fold(1, |k, _| k * 5 % m)
    }

    /// The inverse of an odd k modulo 2n.
    pub fn inverse(&self, k: usize) -> usize {
        // Modulo a power of two, x -> x * (2 - k * x) doubles the bits that are right.
        let m = 2 * self.n;
        let mut x = 1usize;
        for _ in 0..usize::BITS.trailing_zeros() + 1 {
            x = x.wrapping_mul(2usize.wrapping_sub(k.wrapping_mul(x)));
        }
        x % m
    }

    /// A master key's primes: the model keys' own, and enough of the chain's others that their
    /// product is at least 2^24 times larger (the switching error is divided by it).
    pub fn master_limbs(&self, q_limbs: usize) -> Result<(Vec<usize>, Vec<usize>), String> {
        let target = self.limbs(q_limbs);
        let mut need = Big::one();
        for &i in &target {
            need.times(self.primes[i].p);
        }
        need.times(1 << 24);
        let (mut extra, mut have) = (Vec::new(), Big::one());
        for i in q_limbs..self.q {
            if !have.below(&need) {
                break;
            }
            extra.push(i);
            have.times(self.primes[i].p);
        }
        if have.below(&need) {
            return Err("the chain has too few primes left for master keys".into());
        }
        Ok((target, extra))
    }

    /// The product of the primes at `positions`, modulo the prime at `at`.
    pub fn product_modulo(&self, positions: impl Iterator<Item = usize>, at: usize) -> u32 {
        let prime = &self.primes[at];
        positions.fold(1, |acc, i| prime.mul(acc, prime.reduce(self.primes[i].p as u64)))
    }

    /// Whether the keys' values at this prime are packed to 28 bits.
    pub fn packed(&self, position: usize) -> bool {
        self.primes[position].p < 1 << 28
    }

    /// Bytes one polynomial takes in the bundle at this prime.
    pub fn packed_bytes(&self, position: usize) -> usize {
        if self.packed(position) {
            7 * self.n / 2
        } else {
            8 * self.n
        }
    }
}

/// The text of a made-up chain shaped like the ones carried, for tests and timings, never for a
/// user: `q` ciphertext primes and `p` special primes of 27 bits, the first that fit the ring
/// above 2^27, with no keys asked for beyond the multiplication key and no `fresh` line (a
/// caller adds the lines it wants).
pub fn made_up(n: usize, q: usize, p: usize, digit: usize) -> String {
    let is_prime = |x: u64| (2..).take_while(|d| d * d <= x).all(|d| x % d != 0);
    let step = 2 * n as u64;
    let found: Vec<String> =
        (1..).map(|k| (1u64 << 27) + 1 + k * step).filter(|&x| is_prime(x)).take(q + p).map(|x| x.to_string()).collect();
    format!("n {n}\nq {}\np {}\ndigit {digit}\nfull\nraw\nmodel 0\n", found[..q].join(" "), found[q..].join(" "))
}

/// A whole number of any size, for the one comparison of products that needs it.
struct Big(Vec<u32>);

impl Big {
    fn one() -> Big {
        Big(vec![1])
    }

    fn times(&mut self, factor: u32) {
        let mut carry = 0u64;
        for word in self.0.iter_mut() {
            let x = *word as u64 * factor as u64 + carry;
            *word = x as u32;
            carry = x >> 32;
        }
        if carry > 0 {
            self.0.push(carry as u32);
        }
    }

    fn below(&self, other: &Big) -> bool {
        // No leading zero words are ever stored, so a longer number is a larger one.
        (self.0.len(), self.0.iter().rev().collect::<Vec<_>>()) < (other.0.len(), other.0.iter().rev().collect::<Vec<_>>())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) use super::made_up as small;

    #[test]
    fn a_chain_says_how_its_keys_seeds_are_expanded() {
        // Nothing said is the first rule.
        assert_eq!(Chain::parse_made_up(&small(64, 6, 2, 2)).unwrap().seeds, SeedRule::Shake);
        assert_eq!(Chain::parse_made_up(&(small(64, 6, 2, 2) + "seeds shake\n")).unwrap().seeds, SeedRule::Shake);
        assert_eq!(Chain::parse_made_up(&(small(64, 6, 2, 2) + "seeds library\n")).unwrap().seeds, SeedRule::Library);
        // A rule this code does not know is refused: keys made another way would be
        // other keys.
        let refused = Chain::parse_made_up(&(small(64, 6, 2, 2) + "seeds other\n")).err().expect("refused");
        assert!(refused.contains("seeds") && refused.contains("other"), "{refused}");
    }

    /// Either rule gives the same half whichever form it is asked for in.
    #[test]
    fn a_half_is_one_polynomial_in_either_form() {
        for line in ["", "seeds library\n"] {
            let chain = Chain::parse_made_up(&(small(64, 6, 2, 2) + line)).unwrap();
            let seed = [7u8; 32];
            for (d, i) in [(0, 0), (2, 5), (1, 7)] {
                let mut values = chain.half_coefficients(&seed, d, i);
                chain.primes[i].ntt(&mut values);
                assert_eq!(values, chain.half(&seed, d, i), "{line:?} {d} {i}");
            }
            assert_ne!(chain.half(&seed, 0, 0), chain.half(&seed, 1, 0));
        }
    }

    #[test]
    fn reads_a_params_file() {
        let text = small(64, 6, 2, 2) + "fresh 4 18014398509481984\nslots 32\n";
        let text = text.replace("full\n", "full 127 5 25\n").replace("model 0\n", "model 3 1:5 -1:77 7:13\n");
        let chain = Chain::parse_made_up(&text).unwrap();
        assert_eq!((chain.n, chain.q, chain.specials(), chain.digit), (64, 6, 2, 2));
        assert_eq!(chain.full, vec![127, 5, 25]);
        assert_eq!(chain.model, vec![(1, 5), (-1, 77), (7, 13)]);
        assert_eq!(chain.fresh, Some((4, 18014398509481984.0)));
        assert_eq!(chain.sparse, None);
        let with = Chain::parse_made_up(&(text.clone() + "sparse 32 126:2 124\n")).unwrap();
        assert_eq!(with.sparse, Some(Sparse { weight: 32, down: 126, primes: 2, up: 124, wide: 0 }));
        assert!(Chain::parse_made_up(&(text.clone() + "sparse 32 126 124\n")).is_err());
        // A fourth number: the bits of the wide error of the key down to that secret. It is
        // other parameters, so another secret key's; 0, a number out of range and a fifth
        // number are no line at all.
        let wide = Chain::parse_made_up(&(text.clone() + "sparse 32 126:2 124 141\n")).unwrap();
        assert_eq!(wide.sparse, Some(Sparse { weight: 32, down: 126, primes: 2, up: 124, wide: 141 }));
        assert_ne!(wide.secret_id(), with.secret_id());
        for bad in ["sparse 32 126:2 124 0\n", "sparse 32 126:2 124 7\n", "sparse 32 126:2 124 513\n", "sparse 32 126:2 124 141 1\n", "sparse 32 126:2 124 wide\n"] {
            assert!(Chain::parse_made_up(&(text.clone() + bad)).is_err(), "{bad}");
        }
        assert_eq!(chain.limbs(3), vec![0, 1, 2, 6, 7]);
        assert_eq!((chain.digits(3), chain.digits(6)), (2, 3));
        assert_eq!((chain.index(0), chain.index(1), chain.index(2), chain.index(33)), (1, 5, 25, 5));
        for k in [1, 5, 25, 127, 77] {
            assert_eq!(k * chain.inverse(k) % 128, 1);
        }
    }

    #[test]
    fn master_keys_take_enough_extra_primes() {
        let chain = Chain::parse_made_up(&small(64, 12, 2, 2)).unwrap();
        // Four primes of 27 bits and 24 bits more need five primes of 27 bits.
        let (target, extra) = chain.master_limbs(2).unwrap();
        assert_eq!(target, vec![0, 1, 12, 13]);
        assert_eq!(extra, vec![2, 3, 4, 5, 6]);
        assert!(chain.master_limbs(8).is_err());
    }

    #[test]
    fn big_numbers_compare() {
        let (mut a, mut b) = (Big::one(), Big::one());
        for _ in 0..5 {
            a.times(u32::MAX);
            b.times(u32::MAX);
        }
        assert!(!a.below(&b));
        b.times(2);
        assert!(a.below(&b) && !b.below(&a));
    }

    /// A chain shaped like the ones carried, on the ring a secret key is used on: `q` and `p`
    /// primes, the sparse-secret keys and a fresh ciphertext. Within every bound.
    fn real_shaped(q: usize, p: usize, digit: usize) -> String {
        small(RING, q, p, digit) + &format!("sparse 32 {}:2 {}\nfresh 3 1099511627776\nslots 32768\n", 2 * RING - 2, 2 * RING - 4)
    }

    /// One line of a chain's text put in place of the one that begins the same way.
    fn with(text: &str, line: &str) -> String {
        let name = line.split_whitespace().next().unwrap();
        let mut found = false;
        let mut out: Vec<String> = text
            .lines()
            .map(|have| {
                if have.split_whitespace().next() == Some(name) {
                    found = true;
                    line.to_string()
                } else {
                    have.to_string()
                }
            })
            .collect();
        if !found {
            out.push(line.to_string());
        }
        out.join("\n") + "\n"
    }

    /// The bounds: whatever a chain's hash, a secret key is used only on the analysed
    /// ring, under a whole modulus the ring bears, with a sparse secret no lighter and no
    /// larger a key than the analysed one, and counts within the bounds. Each line
    /// below is one a hostile server could otherwise write.
    #[test]
    fn a_secret_key_is_used_only_within_the_hard_bounds() {
        let good = real_shaped(7, 2, 4);
        let chain = Chain::parse(&good).unwrap();
        assert_eq!((chain.checked(), chain.n, chain.sparse.unwrap().weight), (Checked::Bounds, RING, 32));
        assert!(chain.may_hold_a_secret().is_ok());
        let refused = |text: &str, word: &str| {
            let why = Chain::parse(text).err().unwrap_or_else(|| panic!("accepted, where {word} was to be refused"));
            assert!(why.contains(word), "{why}");
        };
        // Another ring: a smaller one bears a far smaller modulus.
        refused(&(small(32768, 7, 2, 4) + "slots 16384\n"), "ring");
        // A sparse secret of a handful of coefficients, which the bundle would give away
        // (and the main key with it), and anything lighter than the analysed weight.
        refused(&with(&good, &format!("sparse 4 {}:2 {}", 2 * RING - 2, 2 * RING - 4)), "weight");
        refused(&with(&good, &format!("sparse 31 {}:2 {}", 2 * RING - 2, 2 * RING - 4)), "weight");
        // The key down to the sparse secret over more primes than the analysed one's: 2 and
        // 9 primes of 27 bits are within, 5 and 9 are not.
        let wide = real_shaped(12, 9, 4);
        assert!(Chain::parse(&wide).is_ok());
        refused(&with(&wide, &format!("sparse 32 {}:5 {}", 2 * RING - 2, 2 * RING - 4)), "sparse");
        // A whole modulus past what the ring bears at 128 bits: 55 and 10 primes of 27 bits
        // are 1,755 bits; 54 and 9, the counts of the chains carried, are within.
        refused(&small(RING, 55, 10, 9), "modulus");
        let carried = Chain::parse(&real_shaped(54, 9, 9)).unwrap();
        assert!(carried.bits(0..carried.primes.len()) < MODULUS_BITS);
        // More primes, digits or keys than the bounds allow.
        refused(&small(RING, MOST_Q + 1, 2, 9), "primes");
        refused(&small(RING, 7, MOST_P + 1, 9), "primes");
        refused(&small(RING, 18, 2, 2), "digits");
        let many: Vec<String> = (0..MOST_FULL + 1).map(|k| (2 * k + 3).to_string()).collect();
        refused(&with(&good, &format!("full {}", many.join(" "))), "keys");
        // A scale nothing is encoded at.
        refused(&with(&good, "fresh 3 2"), "scale");
        refused(&with(&good, "fresh 3 1e30"), "scale");
        // A line this code does not follow, and a line said twice, where the second would
        // quietly take the first one's place.
        refused(&(good.clone() + "other light\n"), "does not follow");
        refused(&(good.clone() + "sparse 32 9:2 7\n"), "said twice");
    }

    /// What is wrong with a chain on any ring and for any reader: a prime said twice (one
    /// error polynomial is reduced modulo every prime of a key, so two equal primes give the
    /// secret key away by a subtraction), a modulus that is no prime, and a key under a
    /// number that is no automorphism.
    #[test]
    fn a_chain_is_well_formed_for_every_reader() {
        let good = small(64, 6, 2, 2);
        let primes: Vec<&str> = good.lines().nth(1).unwrap().split_whitespace().skip(1).collect();
        for read in [Chain::keyless as fn(&str) -> Result<Chain, String>, Chain::parse_made_up] {
            assert!(read(&good).is_ok());
            let twice = with(&good, &format!("q {} {}", primes.join(" "), primes[0]));
            assert!(read(&twice).err().unwrap().contains("twice"));
            // 2^27 + 1 + 128 * k with a factor: 1 modulo twice the ring and no prime.
            let composite = (1u64..).map(|k| (1 << 27) + 1 + 128 * k).find(|x| (3..1000).any(|d| x % d == 0)).unwrap();
            let fake = with(&good, &format!("q {} {composite}", primes[1..].join(" ")));
            assert!(read(&fake).err().unwrap().contains("not a prime"));
            assert!(read(&with(&good, "full 4")).err().unwrap().contains("automorphism"));
            assert!(read(&with(&good, "full 129")).err().unwrap().contains("automorphism"));
            assert!(read(&with(&good, "full 5 5")).err().unwrap().contains("twice"));
            assert!(read(&with(&good, "fresh 3 nan")).is_err());
            assert!(read(&with(&good, "scales 1e12 -4")).is_err());
        }
    }

    /// A chain read by a program that holds no secret key may be any ring, and no secret
    /// key is used on it.
    #[test]
    fn a_chain_read_without_the_bounds_takes_no_secret_key() {
        let chain = Chain::keyless(&(small(64, 6, 2, 2) + "later line\n")).unwrap();
        assert_eq!(chain.checked(), Checked::Layout);
        assert!(chain.may_hold_a_secret().is_err());
        let secret = crate::Secret::fresh(64);
        assert!(crate::KeyMaker::new(&chain, &secret, crate::Seeds::System).is_err());
        assert!(crate::Sealer::new(&chain, &secret).is_err());
        // The same text with the bounds is no chain at all.
        assert!(Chain::parse(&small(64, 6, 2, 2)).is_err());
    }

    /// The pin: a device reads a chain only if the library carries its hash, and the
    /// hash is the text's own. The text of a chain within every bound is still refused when
    /// nobody pinned it, a pinned one is still held to the bounds, and the sparse secret is
    /// the one pinned with the chain.
    #[test]
    fn a_device_reads_only_a_chain_the_library_carries() {
        let good = real_shaped(7, 2, 4);
        let id = id_of(&good);
        assert_eq!(id.len(), 64);
        assert_eq!(id, Chain::parse(&good).unwrap().id());
        // The library as built for a user carries only real chains: this one is not among them.
        let refused = Chain::pinned(&good).err().expect("a chain nobody pinned");
        assert!(refused.contains(&id) && refused.contains("makes no keys"), "{refused}");
        assert!(!Chain::carries(&id));

        let leaked: &'static str = Box::leak(id.clone().into_boxed_str());
        let sparse = Some(SparsePin { weight: 32, primes: 2, specials: 2, wide: 0 });
        let pins = [Pin { name: "a test", sha256: leaked, sparse, step: 0 }];
        let chain = Chain::pinned_among(&good, &pins).unwrap();
        assert_eq!((chain.checked(), chain.id()), (Checked::Pinned, id.as_str()));
        // One byte more is another file.
        assert!(Chain::pinned_among(&(good.clone() + "\n"), &pins).is_err());
        // The sparse secret is pinned with the chain: another weight, another number of
        // primes for its key, or none where one was analysed, is a mistake in the table.
        for other in [Some(SparsePin { weight: 64, primes: 2, specials: 2, wide: 0 }), Some(SparsePin { weight: 32, primes: 2, specials: 9, wide: 0 }), None] {
            let why = Chain::pinned_among(&good, &[Pin { name: "a test", sha256: leaked, sparse: other, step: 0 }]).err().expect("another sparse secret");
            assert!(why.contains("sparse"), "{why}");
        }
        // A pin does not lift a bound: a chain with a weak sparse secret is refused though
        // its hash is in the table.
        let weak = with(&good, &format!("sparse 4 {}:2 {}", 2 * RING - 2, 2 * RING - 4));
        let weak_id: &'static str = Box::leak(id_of(&weak).into_boxed_str());
        let pins = [Pin { name: "a weak one", sha256: weak_id, sparse: Some(SparsePin { weight: 4, primes: 2, specials: 2, wide: 0 }), step: 0 }];
        assert!(Chain::pinned_among(&weak, &pins).err().unwrap().contains("weight"));
    }

    /// Every chain the library carries: every pin has its
    /// file, the file's own hash is the pin's, and a device reads it, which holds it to
    /// every bound. A bound that would refuse one fails here and not on a user's
    /// device.
    #[test]
    fn every_pin_has_its_chain() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/chains");
        let mut files = 0;
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            let name = path.file_stem().unwrap().to_str().unwrap().strip_prefix("params-").unwrap().to_string();
            let pin = PINS.iter().find(|pin| pin.name == name).unwrap_or_else(|| panic!("{name} has a file and no pin"));
            assert_eq!(pin.sha256, id_of(&text), "{name}");
            let chain = Chain::pinned(&text).unwrap_or_else(|why| panic!("{name}: {why}"));
            assert_eq!(chain.checked(), Checked::Pinned);
            assert_eq!((chain.n, chain.q, chain.specials(), chain.digits(chain.q)), (RING, 54, 9, 6), "{name}");
            assert_eq!(chain.sparse.map(|s| (s.weight, s.primes)), Some((32, 2)), "{name}");
            assert_eq!(chain.seeds, if name.starts_with("library") { SeedRule::Library } else { SeedRule::Shake }, "{name}");
            let rotations = match name.split('-').nth(1) { Some("8") => 25, Some("4") => 13, _ => 7 };
            assert_eq!(chain.sparse.map(|s| s.wide), Some(if name.ends_with("error-141") { 141 } else { 0 }), "{name}");
            assert_eq!(chain.full.len(), rotations, "{name}");
            // 1,705.3 bits in all and 307.6 for the key down to the sparse secret.
            assert!((chain.bits(0..chain.primes.len()) - 1705.34).abs() < 0.01, "{name}");
            assert!((chain.bits(chain.limbs(2).into_iter()) - 307.64).abs() < 0.01, "{name}");
            // A page goes in at the eighteenth of the chain's 27 scales, and a reply at its
            // own place's scale is sent on four primes.
            let (primes, fresh) = chain.fresh.unwrap();
            assert_eq!((primes, chain.scales.len(), chain.scales[17]), (20, 27, fresh), "{name}");
            for place in [21, 22, 23] {
                assert_eq!(chain.primes_to_open(chain.scales[place], chain.q), 4, "{name}");
            }
            // The scales a reply can state.
            assert_eq!(chain.reply_scale(12616380150551590.0), Some(chain.scales[22]));
            assert_eq!(chain.reply_scale(16168172872634426.0), Some(chain.scales[23]));
            assert_eq!(chain.reply_scale(2f64.powi(54)), None);
            files += 1;
        }
        assert_eq!(files, PINS.len(), "a pin without its file");
    }

    /// A secret key is named by the lines its security rests on. The six files of
    /// one step differ in which keys they ask for and in how a seed is expanded, not in those
    /// lines: one secret key serves them all (a device that sends the keys of the short list of
    /// rotations first and the long list's later makes both from one key). Another ring,
    /// prime, digit size or sparse secret is another key; another list of keys is not.
    #[test]
    fn a_secret_key_is_named_by_the_parameters_its_security_rests_on() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/chains");
        let mut names = std::collections::BTreeMap::new();
        let mut files = std::collections::BTreeSet::new();
        for pin in PINS {
            let text = std::fs::read_to_string(folder.join(format!("params-{}.txt", pin.name))).unwrap();
            let chain = Chain::pinned(&text).unwrap();
            // Files of one step are one set of parameters, and no other step's.
            assert_eq!(names.entry(chain.secret_id().to_string()).or_insert(pin.step), &pin.step, "{}", pin.name);
            assert_eq!(step_of(chain.id()), Some(pin.step));
            files.insert(chain.id().to_string());
        }
        assert_eq!(names.values().copied().collect::<std::collections::BTreeSet<u32>>(), (0..names.len() as u32).collect(), "a step for each set of parameters");
        assert_eq!((names.len(), files.len()), (2, PINS.len()), "eight files, two sets of parameters");
        assert_eq!(step_of(&"0".repeat(64)), None);

        // The short file of each step is the first of its long one, and of no other step's.
        let read = |name: &str| Chain::pinned(&std::fs::read_to_string(folder.join(format!("params-{name}.txt"))).unwrap()).unwrap();
        let (long, longer) = (read("library-8-8"), read("library-8-8-error-141"));
        let (short, shorter) = (read("library-2-2"), read("library-2-2-error-141"));
        assert!(long.has_first(&short).is_ok() && longer.has_first(&shorter).is_ok());
        assert!(long.has_first(&shorter).is_err() && longer.has_first(&short).is_err());

        let good = real_shaped(7, 2, 4);
        let name = |text: &str| Chain::parse(text).unwrap().secret_id().to_string();
        let own = name(&good);
        assert_eq!(own.len(), 64);
        assert!(!names.contains_key(&own), "a made-up chain is not the real one");
        // What a file asks for beyond the parameters does not make another key.
        for same in [
            with(&good, "full 131071 5 25"),
            with(&good, "model 2 1:5 3:125"),
            good.clone() + "seeds library\n",
            with(&good, "fresh 2 1099511627776"),
            good.clone() + "scales 1099511627776 1099511650000\n",
            with(&good, &format!("sparse 32 {}:2 {}", 2 * RING - 6, 2 * RING - 8)),
        ] {
            assert_eq!(name(&same), own, "{same}");
            assert_ne!(Chain::parse(&same).unwrap().id(), Chain::parse(&good).unwrap().id());
        }
        // The parameters do.
        let primes: Vec<&str> = good.lines().nth(1).unwrap().split_whitespace().skip(1).collect();
        for other in [
            real_shaped(8, 2, 4),
            real_shaped(7, 3, 4),
            real_shaped(7, 2, 2),
            with(&good, &format!("q {} {}", primes[1..].join(" "), primes[0])),
            with(&good, &format!("sparse 64 {}:2 {}", 2 * RING - 2, 2 * RING - 4)),
            with(&good, &format!("sparse 32 {}:1 {}", 2 * RING - 2, 2 * RING - 4)),
            good.replace(&format!("sparse 32 {}:2 {}\n", 2 * RING - 2, 2 * RING - 4), ""),
        ] {
            assert_ne!(name(&other), own, "{other}");
        }
        // And another ring (in a build for tests, where one can be read at all).
        assert_ne!(Chain::parse_made_up(&small(64, 6, 2, 2)).unwrap().secret_id(), Chain::parse_made_up(&small(128, 6, 2, 2)).unwrap().secret_id());
    }

    /// Every pin is a hash, and no chain is pinned twice: the table is edited by hand.
    #[test]
    fn the_pins_are_hashes() {
        for (i, pin) in PINS.iter().enumerate() {
            assert!(pin.sha256.len() == 64 && pin.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{}", pin.name);
            assert!(PINS[..i].iter().all(|other| other.sha256 != pin.sha256), "{} is pinned twice", pin.name);
            assert!(pin.sparse.is_none_or(|sparse| sparse.weight >= SPARSE_WEIGHT_AT_LEAST), "{}", pin.name);
        }
    }

    /// In a build for tests a made-up chain is let in by name, and only that one.
    #[test]
    fn a_made_up_chain_is_let_in_only_in_a_build_for_tests() {
        let text = real_shaped(8, 2, 4);
        assert!(Chain::pinned(&text).is_err());
        allow_made_up(&text);
        let chain = Chain::pinned(&text).unwrap();
        assert_eq!(chain.checked(), Checked::MadeUp);
        assert!(Chain::carries(chain.id()));
        assert!(Chain::pinned(&real_shaped(9, 2, 4)).is_err());
        // The chain the libraries' end-to-end tests share is let in without being named, and
        // so is its first file, which is that chain's with a shorter list of keys.
        let whole = Chain::pinned(include_str!("../../e2e/params.txt")).unwrap();
        let first = Chain::pinned(include_str!("../../e2e/first-params.txt")).unwrap();
        assert_eq!(whole.has_first(&first), Ok(()));
        assert_eq!((whole.full.as_slice(), first.full.as_slice()), ([131071, 5].as_slice(), [5].as_slice()));
    }

    /// What a reply's ciphertext must state: one of the chain's own scales, and the primes
    /// that hold it with the headroom.
    #[test]
    fn a_chain_says_what_a_reply_is() {
        let text = real_shaped(7, 2, 4);
        let chain = Chain::parse(&text).unwrap();
        let fresh = 2f64.powi(40);
        assert_eq!(chain.reply_scales(), vec![fresh]);
        assert_eq!(chain.reply_scale(fresh), Some(fresh));
        assert_eq!(chain.reply_scale(fresh * (1.0 + 1e-12)), Some(fresh));
        assert_eq!(chain.reply_scale(fresh * 1.001), None);
        assert_eq!(chain.reply_scale(1.0), None);
        // 40 bits and 40 more are three primes of 27 bits; never more than a ciphertext has.
        assert_eq!(chain.primes_to_open(fresh, 7), 3);
        assert_eq!(chain.primes_to_open(fresh, 2), 2);
        assert_eq!(chain.primes_to_open(2f64.powi(54), 7), 4);
        // A chain whose scale differs from level to level lists them, and a reply states one.
        let listed = Chain::parse(&(text + "scales 1099511627776 1099511650000 1099511600000\n")).unwrap();
        assert_eq!(listed.reply_scales().len(), 3);
        assert_eq!(listed.reply_scale(1099511650000.0 * (1.0 - 1e-12)), Some(1099511650000.0));
        assert_eq!(listed.reply_scale(1099511640000.0), None);
    }
}
