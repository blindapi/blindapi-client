//! A store of the program's own: a database, Redis, a bucket. For a machine whose disk is
//! not kept (a container, a platform that wipes it at every restart), where a folder would
//! lose the secret key and with it every key the service holds.
//!
//! What such a store has to do ([`Own`], or [`AsyncOwn`] for one that answers later): get,
//! put and remove a thing by its name, and keep a thing only if what is there is what was
//! read, in one step (`compare_and_set`). The last is what keeps a key's count right
//! ([`crate::tally`]): several programs on one store count their pages through it, and none of
//! them counts short. And a read sees every write that has completed, from any program: a
//! count is written before its key, a retired mark before the next page, and a program that
//! read an older value could send a page under a key another has just retired. So
//! `compare_and_set` is one step for each name, and `get` is never served from a copy that
//! lags behind (no replica, no eventually consistent read). A store that can't promise both
//! is no store for this library.
//!
//! A one-step change ([`Store::update`]) is tried again where another write came between, so
//! the change it is given may be run more than once, and depends only on what it is given.
//!
//! Everything kept there is sealed with a key the program gives ([`StoreKey`], from
//! `$BLINDAPI_STORE_KEY`): XChaCha20-Poly1305, under a fresh nonce each time, with the
//! thing's name bound in. Whoever runs the store reads none of it and can't move a thing
//! under another name. Whoever has both the store's contents and the store key reads all of
//! it, the secret key too. What the store's operator can still do is give back an older
//! value it once held: a count set back so would let a key be used beyond its budget. So
//! the store has to be one that is trusted not to be rolled back, though not to be read.
//! Deleting a key's count is as bad. And the seal binds a thing's name, not the device: where
//! one storage holds several devices under prefixes the library doesn't see, each needs a store
//! key of its own, or one device's things could be copied over another's.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use std::fmt;
use zeroize::Zeroizing;

use std::future::Future;

use crate::blocking::finished;
use crate::crypto::Seeds;
use crate::store::Store;

/// What a store of the program's own does. Every method is one call to the storage.
pub trait Own {
    /// The whole of a thing, or `None` when there is no such thing.
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String>;
    /// Keep `bytes` under `name`, in place of what was there.
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// Forget a thing; no error if it was not there.
    fn remove(&mut self, name: &str) -> Result<(), String>;
    /// Keep `new` under `name` only if what is there is `expected` byte for byte (`None`:
    /// nothing is there), in one step that nobody else's write comes between; whether it
    /// was kept.
    fn compare_and_set(&mut self, name: &str, expected: Option<&[u8]>, new: &[u8]) -> Result<bool, String>;
}

/// [`Own`] for a store whose answers come later (a program's store in JavaScript).
pub trait AsyncOwn {
    fn get(&self, name: &str) -> impl Future<Output = Result<Option<Vec<u8>>, String>>;
    fn put(&mut self, name: &str, bytes: &[u8]) -> impl Future<Output = Result<(), String>>;
    fn remove(&mut self, name: &str) -> impl Future<Output = Result<(), String>>;
    fn compare_and_set(&mut self, name: &str, expected: Option<&[u8]>, new: &[u8]) -> impl Future<Output = Result<bool, String>>;
}

impl<S: Own> AsyncOwn for S {
    async fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        Own::get(self, name)
    }
    async fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        Own::put(self, name, bytes)
    }
    async fn remove(&mut self, name: &str) -> Result<(), String> {
        Own::remove(self, name)
    }
    async fn compare_and_set(&mut self, name: &str, expected: Option<&[u8]>, new: &[u8]) -> Result<bool, String> {
        Own::compare_and_set(self, name, expected, new)
    }
}

/// The key everything in a store of the program's own is sealed with: 32 bytes, given as 64
/// hexadecimal digits or in base64. Never printed.
#[derive(Clone)]
pub struct StoreKey(Zeroizing<[u8; 32]>);

impl StoreKey {
    pub fn parse(text: &str) -> Result<StoreKey, String> {
        let text = text.trim();
        let bytes = Zeroizing::new(hex(text).or_else(|| base64(text)).ok_or_else(|| {
            "the store key is not 32 bytes in hexadecimal (64 digits) or in base64; make one with: python3 -c \"import secrets; print(secrets.token_hex(32))\"".to_string()
        })?);
        let key: [u8; 32] = bytes.as_slice().try_into().map_err(|_| "the store key is not 32 bytes long".to_string())?;
        Ok(StoreKey(Zeroizing::new(key)))
    }
}

impl fmt::Debug for StoreKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StoreKey(not shown)")
    }
}

fn hex(text: &str) -> Option<Vec<u8>> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..32).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()).collect()
}

/// 32 bytes in base64, standard or URL-safe: 43 signs and at most one `=`, the last sign's
/// unused bits nothing. Anything else is no key, rather than one decoded by guesswork.
fn base64(text: &str) -> Option<Vec<u8>> {
    let text = match text.len() {
        43 => text,
        44 => text.strip_suffix('=')?,
        _ => return None,
    };
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let (mut out, mut bits, mut held) = (Vec::new(), 0u32, 0u32);
    for c in text.bytes() {
        held = (held << 6) | u32::from(value(c)?);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    (out.len() == 32 && held == 0).then_some(out)
}

/// How a sealed thing begins, so that one that is not is told apart from one that was changed.
const SEALED: &[u8] = b"blindapi-sealed-1:";
/// What every seal binds besides the thing's name.
const BOUND: &[u8] = b"blindapi store\0";
const NONCE: usize = 24;
/// How often a change is tried again where somebody else's write came between.
const TRIES: usize = 100;

/// What the library says of a store that failed: the operation and the thing's name, which are the
/// library's own, and nothing of the store's words, which may hold an address, a password or a
/// signed link.
fn failed(what: &str, name: &str) -> String {
    format!("the program's store could not {what} {name}")
}

/// What both kinds of sealed store do, written once over [`AsyncOwn`].
struct Sealer<S> {
    own: S,
    cipher: XChaCha20Poly1305,
}

impl<S: AsyncOwn> Sealer<S> {
    fn seal(&self, name: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
        let drawn = Seeds::System.draw("a nonce for a store of the program's own");
        let nonce = XNonce::from_slice(&drawn[..NONCE]);
        let aad = [BOUND, name.as_bytes()].concat();
        let sealed = self.cipher.encrypt(nonce, Payload { msg: plain, aad: &aad }).map_err(|_| "a thing could not be sealed".to_string())?;
        Ok([SEALED, &drawn[..NONCE], &sealed].concat())
    }

    fn open(&self, name: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        let wrong = || format!("{name} in the store is not sealed with this store key, or was changed there");
        let rest = sealed.strip_prefix(SEALED).ok_or_else(wrong)?;
        if rest.len() < NONCE {
            return Err(wrong());
        }
        let (nonce, sealed) = rest.split_at(NONCE);
        let aad = [BOUND, name.as_bytes()].concat();
        self.cipher.decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad: &aad }).map(Zeroizing::new).map_err(|_| wrong())
    }

    /// What is kept, sealed and opened.
    async fn read(&self, name: &str) -> Result<(Option<Vec<u8>>, Option<Zeroizing<Vec<u8>>>), String> {
        let raw = self.own.get(name).await.map_err(|_| failed("read", name))?;
        let plain = raw.as_deref().map(|raw| self.open(name, raw)).transpose()?;
        Ok((raw, plain))
    }

    /// `change` made in one step: tried again, from what is there then, while somebody else's
    /// write comes between.
    async fn changed(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        for _ in 0..TRIES {
            let (raw, plain) = self.read(name).await?;
            let next = Zeroizing::new(change(plain.as_ref().map(|plain| &plain[..])));
            let sealed = self.seal(name, &next)?;
            if self.own.compare_and_set(name, raw.as_deref(), &sealed).await.map_err(|_| failed("write", name))? {
                return Ok(());
            }
        }
        Err(format!("{name} in the store kept changing while it was being written"))
    }

    async fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.read(name).await?.1.map(|plain| plain.to_vec()))
    }

    async fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let sealed = self.seal(name, bytes)?;
        self.own.put(name, &sealed).await.map_err(|_| failed("write", name))
    }

    async fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let sealed = self.seal(name, bytes)?;
        match self.own.compare_and_set(name, None, &sealed).await.map_err(|_| failed("write", name))? {
            true => Ok(()),
            false => Err(format!("{name} is in the store already")),
        }
    }

    async fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.changed(name, &mut |kept| [kept.unwrap_or_default(), bytes].concat()).await
    }

    async fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        let kept = self.read(name).await?.1.ok_or_else(|| format!("{name} is not in the store"))?;
        let short = || format!("{name} is not that long");
        let from = usize::try_from(offset).map_err(|_| short())?;
        kept.get(from..from.checked_add(length).ok_or_else(short)?).map(<[u8]>::to_vec).ok_or_else(short)
    }

    async fn size(&self, name: &str) -> Result<Option<u64>, String> {
        Ok(self.read(name).await?.1.map(|plain| plain.len() as u64))
    }

    async fn remove(&mut self, name: &str) -> Result<(), String> {
        self.own.remove(name).await.map_err(|_| failed("remove", name))
    }
}

/// A store of the program's own as the library's [`Store`], everything in it sealed.
pub struct Sealed<S>(Sealer<S>);

impl<S: Own> Sealed<S> {
    pub fn new(own: S, key: &StoreKey) -> Sealed<S> {
        Sealed(Sealer { own, cipher: XChaCha20Poly1305::new((&*key.0).into()) })
    }

    pub fn own(&self) -> &S {
        &self.0.own
    }
}

impl<S: Own> Store for Sealed<S> {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        finished(self.0.get(name))
    }
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        finished(self.0.put(name, bytes))
    }
    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        finished(self.0.put_new(name, bytes))
    }
    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        finished(self.0.append(name, bytes))
    }
    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        finished(self.0.read_at(name, offset, length))
    }
    fn size(&self, name: &str) -> Result<Option<u64>, String> {
        finished(self.0.size(name))
    }
    fn remove(&mut self, name: &str) -> Result<(), String> {
        finished(self.0.remove(name))
    }
    fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        finished(self.0.changed(name, change))
    }
}

/// The same over a store whose answers come later ([`AsyncOwn`]).
pub struct SealedLater<S>(Sealer<S>);

impl<S: AsyncOwn> SealedLater<S> {
    pub fn new(own: S, key: &StoreKey) -> SealedLater<S> {
        SealedLater(Sealer { own, cipher: XChaCha20Poly1305::new((&*key.0).into()) })
    }
}

impl<S: AsyncOwn> crate::store::AsyncStore for SealedLater<S> {
    async fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.0.get(name).await
    }
    async fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.put(name, bytes).await
    }
    async fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.put_new(name, bytes).await
    }
    async fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.append(name, bytes).await
    }
    async fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        self.0.read_at(name, offset, length).await
    }
    async fn size(&self, name: &str) -> Result<Option<u64>, String> {
        self.0.size(name).await
    }
    async fn remove(&mut self, name: &str) -> Result<(), String> {
        self.0.remove(name).await
    }
    async fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        self.0.changed(name, change).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A store in memory that can be told to let another write come between a read and a
    /// compare-and-set, and keeps what it was given so that a test can look at it.
    #[derive(Default)]
    struct Kept {
        things: BTreeMap<String, Vec<u8>>,
        races: usize,
    }

    impl Own for Kept {
        fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(self.things.get(name).cloned())
        }
        fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
            self.things.insert(name.into(), bytes.to_vec());
            Ok(())
        }
        fn remove(&mut self, name: &str) -> Result<(), String> {
            self.things.remove(name);
            Ok(())
        }
        fn compare_and_set(&mut self, name: &str, expected: Option<&[u8]>, new: &[u8]) -> Result<bool, String> {
            if self.races > 0 {
                // Somebody else's write came first (and, for the test, left the same).
                self.races -= 1;
                return Ok(false);
            }
            if self.things.get(name).map(Vec::as_slice) != expected {
                return Ok(false);
            }
            self.things.insert(name.into(), new.to_vec());
            Ok(true)
        }
    }

    fn key() -> StoreKey {
        StoreKey::parse(&"ab".repeat(32)).unwrap()
    }

    #[test]
    fn what_is_kept_is_sealed_and_bound_to_its_name() {
        let mut store = Sealed::new(Kept::default(), &key());
        store.put("secret-x", b"a made-up secret").unwrap();
        let raw = store.own().things["secret-x"].clone();
        assert!(raw.starts_with(SEALED) && !raw.windows(8).any(|w| w == b"made-up "));
        assert_eq!(store.get("secret-x").unwrap().as_deref(), Some(&b"a made-up secret"[..]));
        // The same bytes under another name, or changed, or under another key: refused.
        store.0.own.things.insert("other".into(), raw.clone());
        assert!(store.get("other").unwrap_err().contains("not sealed with this store key"));
        let mut changed = raw.clone();
        *changed.last_mut().unwrap() ^= 1;
        store.0.own.things.insert("secret-x".into(), changed);
        assert!(store.get("secret-x").is_err());
        let other = Sealed::new(Kept { things: BTreeMap::from([("secret-x".into(), raw)]), races: 0 }, &StoreKey::parse(&"cd".repeat(32)).unwrap());
        assert!(other.get("secret-x").is_err());
        assert_eq!(store.get("nothing").unwrap(), None);
    }

    #[test]
    fn a_change_is_made_in_one_step_and_a_new_thing_only_once() {
        let mut store = Sealed::new(Kept::default(), &key());
        store.put_new("secret-x", b"one").unwrap();
        assert!(store.put_new("secret-x", b"two").unwrap_err().contains("already"));
        assert_eq!(store.get("secret-x").unwrap().as_deref(), Some(&b"one"[..]));
        // A count changed while others write: read and changed again until it goes in whole.
        store.put("count", b"1").unwrap();
        store.0.own.races = 3;
        let mut tries = 0;
        store.update("count", &mut |kept| {
            tries += 1;
            [kept.unwrap(), b"+1"].concat()
        }).unwrap();
        assert_eq!((tries, store.get("count").unwrap().as_deref()), (4, Some(&b"1+1"[..])));
        // A store where others always come first is an error, never a write unseen.
        store.0.own.races = usize::MAX;
        assert!(store.update("count", &mut |_| b"9".to_vec()).unwrap_err().contains("kept changing"));
        store.0.own.races = 0;
        store.append("file", b"abc").unwrap();
        store.append("file", b"defg").unwrap();
        assert_eq!((store.size("file").unwrap(), store.read_at("file", 2, 3).unwrap()), (Some(7), b"cde".to_vec()));
        assert!(store.read_at("file", 5, 3).is_err());
        store.remove("file").unwrap();
        assert_eq!(store.size("file").unwrap(), None);
    }

    /// A store that fails says nothing of its own words, only what failed and on which thing.
    #[test]
    fn a_store_that_fails_says_none_of_its_words() {
        struct Failing;
        impl Own for Failing {
            fn get(&self, _: &str) -> Result<Option<Vec<u8>>, String> {
                Err("postgres://user:a-made-up-password@db.example/blindapi".into())
            }
            fn put(&mut self, _: &str, _: &[u8]) -> Result<(), String> {
                Err("https://bucket.example/x?X-Amz-Signature=made-up".into())
            }
            fn remove(&mut self, _: &str) -> Result<(), String> {
                Err("made-up-secret".into())
            }
            fn compare_and_set(&mut self, _: &str, _: Option<&[u8]>, _: &[u8]) -> Result<bool, String> {
                Err("made-up-secret".into())
            }
        }
        let mut store = Sealed::new(Failing, &key());
        let said = [store.get("secret-x").unwrap_err(), store.put("secret-x", b"x").unwrap_err(), store.put_new("secret-x", b"x").unwrap_err(), store.remove("secret-x").unwrap_err(), store.update("count", &mut |_| b"1".to_vec()).unwrap_err()];
        for words in said {
            assert!(words.starts_with("the program's store could not") && !words.contains("made-up") && !words.contains("postgres"), "{words}");
        }
    }

    /// The async face does what the sync one does, over the same logic.
    #[test]
    fn a_store_that_answers_later_is_sealed_and_changed_the_same() {
        use crate::store::AsyncStore;
        let mut store = SealedLater::new(Kept::default(), &key());
        finished(AsyncStore::put_new(&mut store, "secret-x", b"one")).unwrap();
        assert!(finished(AsyncStore::put_new(&mut store, "secret-x", b"two")).is_err());
        store.0.own.races = 2;
        finished(AsyncStore::update(&mut store, "secret-x", &mut |kept| [kept.unwrap(), b"+1"].concat())).unwrap();
        assert_eq!(finished(AsyncStore::get(&store, "secret-x")).unwrap().as_deref(), Some(&b"one+1"[..]));
        assert!(store.0.own.things["secret-x"].starts_with(SEALED));
    }

    #[test]
    fn a_store_key_is_32_bytes_and_shows_nowhere() {
        let hexed = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let based = "ABEiM0RVZneImaq7zN3u/wARIjNEVWZ3iJmqu8zd7v8=";
        assert_eq!(*StoreKey::parse(hexed).unwrap().0, *StoreKey::parse(based).unwrap().0);
        assert_eq!(*StoreKey::parse(based.trim_end_matches('=')).unwrap().0, *StoreKey::parse(hexed).unwrap().0);
        for wrong in ["", "abc", &hexed[2..], "not a key at all, not a key at all, not a key at all, not a k"] {
            assert!(StoreKey::parse(wrong).is_err(), "{wrong}");
        }
        assert_eq!(format!("{:?}", StoreKey::parse(hexed).unwrap()), "StoreKey(not shown)");
        // Padding where there is none to have, or unused bits set: no key.
        for wrong in [format!("{}B=", "A".repeat(42)), format!("{based}="), format!("{}AB", &based[..42])] {
            assert!(StoreKey::parse(&wrong).is_err(), "{wrong}");
        }
    }
}
