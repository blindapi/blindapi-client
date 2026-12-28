//! Where a device keeps its things: the secret key, the release's two files, and while a
//! key bundle is being sent the root its seeds grow from and a note of the upload. The caller says where
//! by handing in a [`Store`]; the library decides nothing about files itself. On a
//! computer that is a folder ([`crate::native::Folder`]); in a browser it would be the
//! site's own storage.
//!
//! What is kept under [`SECRET`] is the secret key. [`ROOT`], and [`REST`] and a renewal's note while keys
//! are on their way, are as secret, and [`ACCOUNT`] is the sign-in. Take everything for secret: a store
//! keeps it where only its owner reads it, never sends it anywhere and never writes it to a log.

use std::collections::BTreeMap;

use zeroize::Zeroizing;

use crate::class::Class;

/// The secret key for one class of model and one set of parameters, named by the class
/// ([`Class`]) and by the hash of the lines its security rests on
/// ([`blindapi_crypto::Chain::secret_id`]: the ring, the primes, the digit size and the
/// sparse secret).
///
/// One for a class and never another's: what a class lets out of the device is a way for
/// something about its decryptions to reach the server, so a leak through one class must
/// open nothing in another. A model of another class makes a new key beside this one,
/// neither in its place nor from it.
///
/// One for a set of parameters and never another's: keys made from one secret under two
/// sets of parameters would let whoever chooses the second set choose a weak one and learn
/// the secret that guards the first. A release on other parameters therefore makes a new
/// key beside the old one; a release that only asks for other keys on the same parameters
/// uses the key that is there.
pub fn secret_name(class: Class, parameters: &str) -> String {
    format!("{SECRET}-{class}-{parameters}.bin")
}

/// Where a secret key was kept before a key belonged to a class: one for every model on a
/// set of parameters. A device that still has one gives it, once, to one class and uses it
/// for no other ([`crate::Device`], `move_earlier_keys`).
pub fn secret_name_before_classes(parameters: &str) -> String {
    format!("{SECRET}-{parameters}.bin")
}

/// What the device has counted under one secret key: pages sent and replies that failed its
/// checks ([`crate::tally::Tally`]). It is the device's alone and is never sent. Its name
/// holds the key it is of ([`crate::tally::key_id`]), so no key's count is ever another's,
/// and it stays when its key is gone: a program that still holds that key ready finds there
/// that it is used for nothing more.
pub fn count_name(class: Class, parameters: &str, key: &str) -> String {
    format!("count-{class}-{parameters}-{key}.json")
}

/// Where the count was kept before a key had one of its own: one for a class and a set of
/// parameters. A device that has one gives its numbers, once, to the key they are of, and
/// leaves the file marked as retired, which programs of those versions go by: one that is
/// still running stops using the key it holds ([`crate::tally::of_key`]).
pub fn tally_name(class: Class, parameters: &str) -> String {
    format!("count-{class}-{parameters}.json")
}

/// What a device has released of the texts it embedded under its key of `embeddings` for a
/// set of parameters ([`crate::embed`]): the vectors as they left, each under a keyed hash
/// of its text, so that a text met again is given the same bytes and nothing is sent. As
/// private as the texts: a released vector says about as much as its text does. Its name
/// holds the key it belongs to ([`crate::tally::key_id`]), so that no table is another
/// key's; it is removed when its key is.
pub fn released_name(parameters: &str, key: &str) -> String {
    format!("released-embeddings-{parameters}-{key}.bin")
}

/// What a device found in the texts that came back incomplete under its key of `class`, at
/// most a few of them, so that asking again gives the same and sends nothing
/// ([`crate::incomplete`]): places and kinds, each text under a keyed hash and none of its
/// words. Named and removed as [`released_name`]'s table is.
pub fn incomplete_name(class: Class, parameters: &str, key: &str) -> String {
    format!("incomplete-{class}-{parameters}-{key}.json")
}

/// A class's rest that somebody put off ([`crate::Core::put_rest_off`]).
pub const REST_PUT_OFF: &str = "rest-put-off.json";

/// One of a class's own things ([`ROOT`], [`UPLOAD`], [`REST_ROOT`], [`REST`]): a class has
/// its own key, so its own bundle, and the notes and roots of that bundle's upload.
pub fn of_class(class: Class, name: &str) -> String {
    format!("{class}-{name}")
}

/// A set of labels a device was taught, by the caller's name for it: the head it sorts
/// texts with ([`crate::Device::teach`]). It is made of decrypted values, so it is kept as
/// the secret key is and goes nowhere. A name is 1 to 64 of `a` to `z`, digits, `-` and
/// `_`, so that it is a name in every store; `None` for any other.
pub fn head_name(name: &str) -> Option<String> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    ((1..=64).contains(&name.len()) && name.chars().all(plain)).then(|| format!("head-{name}.bin"))
}

/// Where a secret key was kept before a key belonged to a set of parameters: one for every
/// chain on a ring of `n` coefficients. A device that still has one moves it, once, to the name of the
/// one chain its own note says its keys were sent for ([`UPLOAD`]), and uses it for no
/// other.
pub fn secret_name_by_ring(n: usize) -> String {
    format!("{SECRET}-{n}.bin")
}

pub const SECRET: &str = "secret";
pub const PARAMS: &str = "params.txt";
pub const CLIENT_MODEL: &str = "client-model.bin";
/// What the release was when the two files above were fetched.
pub const RELEASE: &str = "release.json";
/// A class's ([`of_class`]). The root every seed of the key bundle being sent grows from, from when the bundle is
/// registered until the service holds every part of it; then it is removed. With the
/// secret key it makes any part of that bundle again, so an upload cut short carries on.
/// It is as secret as the secret key (half the seeds are for errors) and is kept the
/// same way. It belongs to one bundle of one chain and is never used for another.
pub const ROOT: &str = "upload-root.bin";
/// A class's. How far the bundle's upload has got.
pub const UPLOAD: &str = "upload.json";
/// For a release that takes a bundle's keys in two uploads: the `params.txt` whose keys
/// are the first, kept beside the release's own.
pub const FIRST_PARAMS: &str = "first-params.txt";
/// The sign-in a folder keeps ([`crate::Core::keep_sign_in`]): the service's address and the token, as
/// secret as a password. One for whatever programs use the folder.
pub const ACCOUNT: &str = "account.json";
/// Where a version before 0.1.0a8 kept the root the seeds of the rest of a bundle's keys grow from. It is in
/// [`REST`] now: one found here is taken over from there, and this is removed.
pub const REST_ROOT: &str = "rest-root.bin";
/// A class's. The rest of its bundle's keys: how far its upload has got, whether one was refused before, and
/// until it is over its root, one of its own and never the bundle's ([`ROOT`]). As secret as the secret key
/// for as long as it has that, and used for that one rest of that one bundle.
pub const REST: &str = "rest.json";

pub trait Store {
    /// The whole of a thing, or `None` when there is no such thing.
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String>;
    /// Keep `bytes` under `name`, in place of what was there, all or nothing.
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// Keep `bytes` under `name` only if nothing is there yet: a secret key is never
    /// written over, except at the one place where a renewal puts the next in its stead
    /// ([`crate::rotation`]), and there only over the very key it renews.
    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// Add to the end of a thing, starting it if it is not there.
    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// `length` bytes of a thing from `offset`.
    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String>;
    fn size(&self, name: &str) -> Result<Option<u64>, String>;
    /// Forget a thing; no error if it was not there.
    fn remove(&mut self, name: &str) -> Result<(), String>;
    /// Change a thing in one step: `change` is given what is kept (`None` for nothing) and
    /// returns what to keep in its place. A store that several programs may use at once
    /// (a folder) lets nobody else read or write the thing between the two, so that what
    /// is counted in it ([`crate::tally`]) is never counted short; a store with one user
    /// needs no more than this, a read and then a write.
    ///
    /// `change` may be called more than once, as by a store that tries again where another write
    /// came between, and each time it is given what is kept then: what the library passes depends
    /// on nothing else.
    fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        let kept = Store::get(self, name)?.map(Zeroizing::new);
        Store::put(self, name, &Zeroizing::new(change(kept.as_ref().map(|kept| &kept[..]))))
    }
    /// How much more this store can hold, as far as it can say without trying ([`crate::room`]).
    fn room(&self) -> Option<Room> {
        None
    }
}

/// What a store can still hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Room {
    /// Bytes that this user can still write there.
    pub free: u64,
    /// Where that is, for a person: a folder, or "this browser".
    pub place: String,
    /// How a person has things kept elsewhere, in a sentence, if there is a setting for it.
    pub setting: Option<String>,
}

impl<S: Store + ?Sized> Store for &mut S {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        (**self).get(name)
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        (**self).put(name, bytes)
    }

    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        (**self).put_new(name, bytes)
    }

    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        (**self).append(name, bytes)
    }

    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        (**self).read_at(name, offset, length)
    }

    fn size(&self, name: &str) -> Result<Option<u64>, String> {
        (**self).size(name)
    }

    fn remove(&mut self, name: &str) -> Result<(), String> {
        (**self).remove(name)
    }

    fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        (**self).update(name, change)
    }

    fn room(&self) -> Option<Room> {
        (**self).room()
    }
}

/// A [`Store`] whose answers are futures, for a place that cannot be read or written
/// where one stands (a browser's own storage). The library's calls are written over this
/// ([`crate::Core`]) and wait for every write: a count is kept before the page it counts
/// goes only if the keeping has finished. A [`Store`] is one of these whose answers are
/// there at once.
pub trait AsyncStore {
    fn get(&self, name: &str) -> impl std::future::Future<Output = Result<Option<Vec<u8>>, String>>;
    fn put(&mut self, name: &str, bytes: &[u8]) -> impl std::future::Future<Output = Result<(), String>>;
    fn put_new(&mut self, name: &str, bytes: &[u8]) -> impl std::future::Future<Output = Result<(), String>>;
    fn append(&mut self, name: &str, bytes: &[u8]) -> impl std::future::Future<Output = Result<(), String>>;
    fn read_at(&self, name: &str, offset: u64, length: usize) -> impl std::future::Future<Output = Result<Vec<u8>, String>>;
    fn size(&self, name: &str) -> impl std::future::Future<Output = Result<Option<u64>, String>>;
    fn remove(&mut self, name: &str) -> impl std::future::Future<Output = Result<(), String>>;
    /// [`Store::update`]: a thing changed in one step. As it stands here it is a read and
    /// then a write, which is one step only for a store with one user; a store that
    /// several pages or programs share gives its own (a transaction of the storage's).
    fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> impl std::future::Future<Output = Result<(), String>> {
        async move {
            let kept = AsyncStore::get(self, name).await?.map(Zeroizing::new);
            AsyncStore::put(self, name, &Zeroizing::new(change(kept.as_ref().map(|kept| &kept[..])))).await
        }
    }
    /// [`Store::room`].
    fn room(&self) -> impl std::future::Future<Output = Option<Room>> {
        async { None }
    }
}

impl<S: Store + ?Sized> AsyncStore for S {
    async fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        Store::get(self, name)
    }

    async fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        Store::put(self, name, bytes)
    }

    async fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        Store::put_new(self, name, bytes)
    }

    async fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        Store::append(self, name, bytes)
    }

    async fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        Store::read_at(self, name, offset, length)
    }

    async fn size(&self, name: &str) -> Result<Option<u64>, String> {
        Store::size(self, name)
    }

    async fn remove(&mut self, name: &str) -> Result<(), String> {
        Store::remove(self, name)
    }

    async fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        Store::update(self, name, change)
    }

    async fn room(&self) -> Option<Room> {
        Store::room(self)
    }
}

/// A store in memory: for tests, and for a device that keeps nothing between runs.
#[derive(Default)]
pub struct Memory(BTreeMap<String, Vec<u8>>);

impl Memory {
    pub fn new() -> Memory {
        Memory::default()
    }

    pub fn names(&self) -> Vec<&str> {
        self.0.keys().map(String::as_str).collect()
    }
}

impl Store for Memory {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.0.get(name).cloned())
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.insert(name.to_string(), bytes.to_vec());
        Ok(())
    }

    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if self.0.contains_key(name) {
            return Err(format!("{name} is already there"));
        }
        Store::put(self, name, bytes)
    }

    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.0
            .entry(name.to_string())
            .or_default()
            .extend_from_slice(bytes);
        Ok(())
    }

    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        let whole = self.0.get(name).ok_or_else(|| format!("no {name}"))?;
        let start = offset as usize;
        whole
            .get(start..start + length)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| format!("{name} is shorter than that"))
    }

    fn size(&self, name: &str) -> Result<Option<u64>, String> {
        Ok(self.0.get(name).map(|bytes| bytes.len() as u64))
    }

    fn remove(&mut self, name: &str) -> Result<(), String> {
        self.0.remove(name);
        Ok(())
    }
}
