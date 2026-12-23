//! A key bundle cut into the parts the service takes: each a
//! fixed number of bytes but the last, each with its own SHA-256. The parts are pulled one
//! at a time from whatever makes the bundle, so the whole of it never has to exist: a
//! device hands a part on (to its store, or straight to the service's link) and only then
//! is the next made.

use std::cell::RefCell;
use std::future::Future;
use std::io::Read;
use std::pin::Pin;
use std::rc::Rc;

use blindapi_crypto::{Chain, Secret};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One part of a bundle, ready to send.
pub struct Part {
    /// Counted from 1, as the service counts them.
    pub number: u32,
    /// Of `bytes`, as 64 hex digits.
    pub sha256: String,
    pub bytes: Vec<u8>,
}

pub struct Parts<R: Read> {
    input: R,
    part_size: u64,
    /// The first part's number: 1 for a whole bundle.
    first: u32,
    hashes: Vec<String>,
}

impl<R: Read> Parts<R> {
    /// The parts of everything `input` gives, `part_size` bytes each but the last.
    pub fn new(input: R, part_size: u64) -> Parts<R> {
        Parts::from(input, part_size, 1)
    }

    /// The same for an input that starts where part `first` does.
    pub fn from(input: R, part_size: u64, first: u32) -> Parts<R> {
        Parts {
            input,
            part_size: part_size.max(1),
            first,
            hashes: Vec::new(),
        }
    }

    /// The next part, or `None` when the input has given everything.
    pub fn next_part(&mut self) -> std::io::Result<Option<Part>> {
        // Room for a whole part at once: a buffer left to grow would be twice the part
        // for a moment, which is what a browser tab has least of.
        let mut bytes = Vec::with_capacity(self.part_size.min(1 << 28) as usize);
        (&mut self.input)
            .take(self.part_size)
            .read_to_end(&mut bytes)?;
        if bytes.is_empty() {
            return Ok(None);
        }
        let sha256 = hex(&Sha256::digest(&bytes));
        self.hashes.push(sha256.clone());
        Ok(Some(Part {
            number: self.first + self.hashes.len() as u32 - 1,
            sha256,
            bytes,
        }))
    }

    /// What the parts are read from.
    pub fn input(&self) -> &R {
        &self.input
    }

    /// The SHA-256 of every part handed out so far, in order.
    pub fn hashes(&self) -> &[String] {
        &self.hashes
    }
}

/// What names a bundle's contents: the SHA-256 of its parts' SHA-256s in order, each as
/// its 32 bytes.
pub fn digest<H: AsRef<str>>(hashes: impl IntoIterator<Item = H>) -> String {
    let mut all = Sha256::new();
    for hash in hashes {
        let hash = hash.as_ref();
        let bytes: Vec<u8> = (0..hash.len() / 2)
            .map(|i| u8::from_str_radix(&hash[2 * i..2 * i + 2], 16).unwrap_or(0))
            .collect();
        all.update(bytes);
    }
    hex(&all.finalize())
}

/// One part of a key bundle asked of a [`PartMaker`]: everything the making needs and
/// nothing else. It holds the secret key and the root the bundle's seeds grow from, as
/// copies made for this order alone, which are wiped when it is dropped. It can be neither
/// printed nor copied.
pub struct PartOrder {
    /// The `params.txt` the keys are for.
    pub params: String,
    /// For the rest of a bundle's keys: the file whose keys the bundle already brought.
    pub first: Option<String>,
    pub secret: Zeroizing<Vec<u8>>,
    pub root: Zeroizing<[u8; 32]>,
    /// The whole bundle's size in bytes, and a part's.
    pub size: u64,
    pub part_size: u64,
    /// Which part, counted from 1.
    pub number: u32,
}

/// The SHA-256 of a part's bytes, taken here.
pub fn hash_of(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The SHA-256 of a part's bytes, on its way.
pub type Hashing<'a> = Pin<Box<dyn Future<Output = Result<[u8; 32], String>> + 'a>>;

/// The bytes of the part asked for, or why there are none; never anything of the order.
pub type Making = Pin<Box<dyn Future<Output = Result<Vec<u8>, String>>>>;

/// Something that makes a bundle's parts beside whoever asks: threads beside a web
/// page, which would stand still if it made them itself. What it runs is [`make_part`], so a part
/// is the same bytes whoever made it; the core holds each to the size it should have. It is handed the secret key and the root, so nothing gets to
/// be one but by whoever builds the device saying so ([`crate::Core::with_part_maker`]). It
/// is lent for one bundle and dropped with it on every way out, which is when it stops what
/// it still has at work.
pub trait PartMaker {
    /// How many parts it makes at a time, at least one.
    fn width(&self) -> usize;
    /// One part. The making begins at the call, whether or not the answer is waited for.
    fn make(&self, order: PartOrder) -> Making;
    /// The SHA-256 of a part the core holds and is about to send. It names the bytes to the
    /// storage, which refuses a part that was damaged on the way; it is no check on whoever
    /// made the part. Taken by the library ([`hash_of`]) unless these surroundings have a
    /// quicker way: a browser's `crypto.subtle`, which does it beside the page.
    fn hash<'a>(&'a self, bytes: &'a [u8]) -> Hashing<'a> {
        Box::pin(std::future::ready(Ok(hash_of(bytes))))
    }
}

/// Lends a [`PartMaker`] for one bundle. `None`, when there is none to be had just then:
/// the library makes the parts itself.
#[cfg(not(target_arch = "wasm32"))]
pub type Lend = Box<dyn Fn() -> Pin<Box<dyn Future<Output = Option<Box<dyn PartMaker>>>>> + Send>;
/// Lends a [`PartMaker`] for one bundle. `None`, when there is none to be had just then:
/// the library makes the parts itself.
#[cfg(target_arch = "wasm32")]
pub type Lend = Box<dyn Fn() -> Pin<Box<dyn Future<Output = Option<Box<dyn PartMaker>>>>>>;

thread_local! {
    /// The files the parts made on this thread were for: a thread makes many parts of one
    /// bundle, and reading its file takes as long as a third of making one. Nothing secret.
    static READ: RefCell<Vec<(String, Rc<Chain>)>> = const { RefCell::new(Vec::new()) };
}

/// A `params.txt` the library carries, read once a thread for as long as it is in use.
fn read(params: &str) -> Result<Rc<Chain>, String> {
    let known = READ.with_borrow(|read| read.iter().find(|(text, _)| text == params).map(|(_, chain)| chain.clone()));
    if let Some(chain) = known {
        return Ok(chain);
    }
    let chain = Rc::new(Chain::pinned(params)?);
    READ.with_borrow_mut(|read| {
        // A bundle's two files, and no more.
        read.truncate(1);
        read.insert(0, (params.to_string(), chain.clone()));
    });
    Ok(chain)
}

/// The part `order` asks for, made here. The bundle is the one [`crate::Core`] makes by
/// itself: the same function, and so the same seeds, bound to the file and to the key.
pub fn make_part(order: &PartOrder) -> Result<Vec<u8>, String> {
    let chain = read(&order.params)?;
    let first = order.first.as_deref().map(read).transpose()?;
    if let Some(first) = &first {
        chain.has_first(first)?;
    }
    let secret = Secret::from_bytes(&order.secret, chain.n)?;
    crate::upload::one_part(&chain, first.as_deref(), &secret, *order.root, (order.size, order.part_size), order.number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_the_input_cut_and_hashed() {
        let input: Vec<u8> = (0..2500u32).map(|i| (i % 251) as u8).collect();
        let mut parts = Parts::new(&input[..], 1000);
        let mut back = Vec::new();
        let mut sizes = Vec::new();
        while let Some(part) = parts.next_part().unwrap() {
            assert_eq!(part.number as usize, sizes.len() + 1);
            assert_eq!(part.sha256, hex(&Sha256::digest(&part.bytes)));
            sizes.push(part.bytes.len());
            back.extend(part.bytes);
        }
        assert_eq!((sizes, back), (vec![1000, 1000, 500], input.clone()));
        assert_eq!(parts.hashes().len(), 3);
        // The digest is of the hashes' bytes, in order.
        let mut all = Sha256::new();
        for chunk in input.chunks(1000) {
            all.update(Sha256::digest(chunk));
        }
        assert_eq!(digest(parts.hashes()), hex(&all.finalize()));
        // A stretch that starts at a later part counts from there.
        let mut later = Parts::from(&input[2000..], 1000, 3);
        assert_eq!(later.next_part().unwrap().unwrap().number, 3);
        assert!(later.next_part().unwrap().is_none());
    }
}
