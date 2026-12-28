//! What a device does when the service no longer has the device's keys.
//!
//! The service keeps the keys a device sent for a limited time, and their owner can delete
//! them. The next session is then refused, with the code `no_bundle` (or `bundle_expired`,
//! from an earlier version of the service). Whoever comes back after some weeks, or has
//! deleted the keys and goes on, should not have to do anything about it: the device sends
//! new keys by itself and says why before it begins. A caller whose session was refused asks
//! [`Core::mend`], and where that says so runs [`Core::set_up_by_itself`] and asks for the
//! session once more.
//!
//! Two rules hold, whatever the service says:
//!
//! * **The new keys are of a new secret key.** The old one is retired ([`Retired`]) and seals
//!   nothing more. Its count stays with it, so that nothing the service says sets the count
//!   of a key back ([`crate::tally`]).
//! * **Not without end.** A service that goes on saying that the keys are gone, that it needs
//!   others, or that what was sent never arrived, would have a device make and send hundreds of
//!   megabytes each time it is used. So a device begins this by itself at most [`GONE_LIMIT`] times
//!   in [`GONE_DAYS`] days for a class of key, whatever reason the service gives, by its own note and
//!   its own clock ([`Sendings`]), and sends each time no more than twice the size of the keys, for
//!   what was cut off or goes again under a fresh link. After that it sends none for these reasons by itself and says so. A set-up
//!   that somebody asks for ([`Core::set_up`]) is not limited.
//!
//! A device may also find that the account holds keys, but not its own: it was signed in to another
//! account and back, or its keys were pushed out (by a sixth machine of the account, `keys:
//! "replaced"`, or by a library that keeps one set of keys an account). Pages sealed under its own key
//! would then come back as replies that cannot be opened. So before every session the device asks
//! after its own bundle, by the id it noted: an account may hold other devices' bundles beside it,
//! sent `alongside` (the protocol, section 7, "Several devices"), and those are never taken for its
//! own. Where the session is not on the bundle it noted, or the service holds that one no more, it
//! takes that as it takes keys that are gone ([`NOT_OURS`]): a new secret key, its keys, within the
//! same limit.
//!
//! The note is asked where keys begin to go, and not only where a refusal is heard: one refusal may
//! have another found on the way, and a sending that never got there is begun again by whichever
//! program is started next. What a device's own count begins is none of the times: the renewal of a
//! key that was used for most of its budget, or that had three replies which did not pass the
//! device's checks. Begun anew because the service lost it, it is one. (The second upload of a
//! release that takes two has a bound in its own note, `upload.rs`.) Bytes are counted as they go, a part
//! at a time, so programs of one device that send the same keys between them count them once.

use std::cell::Cell;

use blindapi_crypto::{Chain, Secret};
use serde::{Deserialize, Serialize};

use crate::api::{NoKeys, Session};
use crate::class::Class;
use crate::device::{id_of, Core, Progress};
use crate::error::Error;
use crate::logs;
use crate::store::{self, AsyncStore};
use crate::tally::{self, Retired};
use crate::transport::AsyncTransport;
use crate::upload::Upload;

/// How often in [`GONE_DAYS`] days a device begins to send keys again by itself because the service
/// no longer has the ones it had, or needs others.
pub const GONE_LIMIT: usize = 3;
pub const GONE_DAYS: u64 = 30;

/// The refusal a session meets that is not on this device's own keys, whether the service handed it over or
/// the caller did ([`crate::bound`]): no word of the service's, but one the device gives itself, so that a
/// caller mends it as any other ([`Core::mend`]).
pub const NOT_OURS: &str = "keys_not_ours";
pub(crate) const NOT_OURS_WORDS: &str = "this session is not on this device's keys";

pub(crate) fn not_ours() -> Error {
    Error::Refused(crate::wire::Refusal { code: NOT_OURS.into(), detail: NOT_OURS_WORDS.into() })
}

/// A class's ([`store::of_class`]): [`Sendings`].
pub(crate) const NOTE: &str = "sent-again.json";

/// What a device notes of the keys it sent again by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sendings {
    /// When each one was allowed, in seconds since 1970.
    pub times: Vec<u64>,
    /// The last one was allowed and has not begun: whoever is told the same meanwhile, another
    /// program of this device's too, goes by it and not by another.
    pub open: bool,
    /// How many bytes went for the keys that are on their way now, however often they were cut off.
    pub bytes: u64,
}

/// What it took for keys to begin to go ([`Sendings::begins`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Began {
    /// Nothing: the device's own count wanted them, or there were none before.
    Free,
    /// The time that had been allowed and had not begun.
    Allowed,
    /// One of the times, noted as this one.
    Another(u64),
}

impl Sendings {
    /// A note that cannot be read is taken as a full one, from now on. A time that lies ahead, from
    /// before the clock was put right, is taken as now.
    fn read(kept: Option<&[u8]>, now: u64) -> Sendings {
        let full = || Sendings { times: vec![now; GONE_LIMIT], open: false, bytes: u64::MAX };
        let mut noted: Sendings = kept.map_or_else(Sendings::default, |kept| serde_json::from_slice(kept).unwrap_or_else(|_| full()));
        noted.times.iter_mut().for_each(|time| *time = now.min(*time));
        noted.times.retain(|time| now - time < GONE_DAYS * 24 * 3600);
        noted.open &= !noted.times.is_empty();
        noted
    }

    /// Another one. Whether there may be.
    fn another(&mut self, now: u64) -> bool {
        let allowed = self.times.len() < GONE_LIMIT;
        if allowed {
            self.times.push(now);
            (self.open, self.bytes) = (true, 0);
        }
        allowed
    }

    /// Keys begin to go, from their first byte: the ones that were allowed; or others, which are one
    /// of the times unless it is `free`.
    fn begins(&mut self, now: u64, free: bool) -> Option<Began> {
        let began = if self.open {
            Began::Allowed
        } else if free {
            Began::Free
        } else if self.another(now) {
            Began::Another(now)
        } else {
            return None;
        };
        (self.open, self.bytes) = (false, 0);
        Some(began)
    }

    /// They did not after all: another program of this device had begun the same ones.
    fn not_after_all(&mut self, began: Began) {
        match began {
            Began::Free => {}
            Began::Allowed => self.open = true,
            Began::Another(at) => {
                if let Some(at) = self.times.iter().position(|time| *time == at) {
                    self.times.remove(at);
                }
            }
        }
    }

    /// So many more bytes are about to go, of keys of this size: a part of them, for the first time, or
    /// `again`, which begins no other time.
    fn goes(&mut self, now: u64, bytes: u64, size: u64, again: bool) -> bool {
        self.open = false;
        let allowed = self.bytes.saturating_add(bytes) <= size.saturating_mul(2) || (!again && self.another(now));
        if allowed {
            (self.open, self.bytes) = (false, self.bytes + bytes);
        }
        allowed
    }
}

/// What is to be done about a session that was refused ([`Core::mend`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mend {
    /// Nothing a device can do by itself: the refusal is the caller's to hear.
    Not,
    /// The keys are there after all, as where another program on this device has just sent
    /// them: ask for the session once more.
    AskAgain,
    /// This device is to send keys first ([`Core::set_up_by_itself`], whose progress and log
    /// say why before anything is made), and then to ask for the session once more.
    SendKeys,
}

/// Why the key in use is used for nothing more, now that the service has none of its keys.
fn retired(why: NoKeys) -> Retired {
    match why {
        NoKeys::Deleted => Retired::KeysDeleted,
        NoKeys::Expired => Retired::KeysExpired,
        NoKeys::NeverSent | NoKeys::Replaced | NoKeys::Unsaid => Retired::KeysGone,
    }
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// What to do after a session was refused with `code`; `now` is the time, in seconds
    /// since 1970. A caller does what it says and asks for the session once more: a second
    /// refusal is the caller's to hear.
    ///
    /// An error where the service has said too often that the keys are gone
    /// ([`GONE_LIMIT`]): nothing is made or sent then until somebody runs the set-up.
    pub async fn mend(&mut self, code: &str, now: u64) -> Result<Mend, Error> {
        if !["bundle_outdated", "no_bundle", "bundle_expired", NOT_OURS].contains(&code) {
            return Ok(Mend::Not);
        }
        let class = self.kept_release().await?.class()?;
        if code == "bundle_outdated" {
            // (One that is under way goes on, as far as it may.)
            if self.stage(class).await?.is_none() {
                self.note_sending(class, now, |noted| noted.open || noted.another(now)).await?;
            }
            self.mended = Some(now);
            log::info!(target: logs::SETUP, "The service has moved this kind of model to a release that needs new keys. They are made and sent now, which takes several minutes.");
            return Ok(Mend::SendKeys);
        }
        // Another program may have sent keys since.
        self.finish_switch(class).await?;
        self.settle_switch(class).await?;
        // A folder of an earlier version, whose note says nothing of its key: once, and none of the times.
        if code == NOT_OURS && self.noted_by_an_earlier_version(class).await? {
            let (_, class, chain, _) = self.set_up_as().await?;
            let (key, tally) = self.in_use(class, &chain).await?;
            if tally.retired.is_none() {
                let (counted_as, _) = tally::of_key(&mut self.store, class, chain.secret_id(), &key).await?;
                self.loaded = None;
                tally::retire(&mut self.store, &counted_as, Retired::Upgraded).await?;
            }
            self.mended = Some(now);
            return Ok(Mend::SendKeys);
        }
        let why = match code {
            NOT_OURS if self.keys_are_ours(class).await? => return Ok(Mend::AskAgain),
            NOT_OURS => NoKeys::Unsaid,
            // This device's own bundle, by its id: another device's keys in the account are none of
            // this device's. (With none noted, there is nothing to ask after.)
            _ => match self.in_use_bundle(class).await? {
                Some(own) => match self.api.bundle_by_id_or_why(&own).ask(&self.transport).await? {
                    Ok(held) if held.id == own && held.state == "ready" && !held.standby => return Ok(Mend::AskAgain),
                    Ok(_) => NoKeys::Unsaid,
                    Err(why) => why,
                },
                None => NoKeys::Unsaid,
            },
        };
        let (_, class, chain, _) = self.set_up_as().await?;
        let (key, tally) = self.in_use(class, &chain).await?;
        // A key that is retired already is being renewed, by this program or by another that
        // was told the same, and keys that never got there whole are sent on, of the same secret
        // key: that is one sending and not two.
        if tally.retired.is_none() && self.sent_whole(class).await? {
            self.note_sending(class, now, |noted| noted.open || noted.another(now)).await?;
            self.retire_gone(class, &chain, &key, why).await?;
        }
        self.mended = Some(now);
        Ok(Mend::SendKeys)
    }

    /// The bundle of the key `key` for `class`, as this device noted it whole with that key. None where
    /// nothing says so: no whole bundle noted, one of another key, a note of an earlier version that names
    /// no key (what it was sent from is not known, and a secret key made since would take it for its own),
    /// or a note from before the class went on to later parameters (a folder put back). A renewal's next
    /// bundle is none of it until the switch is noted.
    pub(crate) async fn own_bundle(&self, class: Class, key: &str) -> Result<Option<String>, Error> {
        let noted = self.store.get(&store::of_class(class, store::UPLOAD)).await.map_err(Error::Store)?;
        let Some(noted) = noted.and_then(|text| serde_json::from_slice::<Upload>(&text).ok()).filter(|upload| upload.done) else {
            return Ok(None);
        };
        if noted.key.as_deref() != Some(key) {
            return Ok(None);
        }
        if self.has_left_id(class, &noted.params_sha256).await? {
            return Ok(None);
        }
        Ok(Some(noted.bundle))
    }

    /// Whether the account holds `bundle` in service: ready, and not standing by. Asked by its id, since an
    /// account may hold other devices' bundles beside it.
    pub(crate) async fn in_service(&self, bundle: &str) -> Result<bool, Error> {
        match self.api.bundle(bundle).ask(&self.transport).await {
            Ok(held) => Ok(held.id == bundle && held.state == "ready" && !held.standby),
            Err(Error::NotFound) => Ok(false),
            Err(other) => Err(other),
        }
    }

    /// Whether the account holds this device's bundle for `class` in service ([`Core::own_bundle`]). No
    /// where the device has none noted, or the account holds it no more.
    pub(crate) async fn keys_are_ours(&self, class: Class) -> Result<bool, Error> {
        let Some(own) = self.in_use_bundle(class).await? else { return Ok(false) };
        self.in_service(&own).await
    }

    /// Whether the note of this device's bundle for `class` is whole and of an earlier version: one that
    /// names no key.
    pub(crate) async fn noted_by_an_earlier_version(&self, class: Class) -> Result<bool, Error> {
        let noted = self.store.get(&store::of_class(class, store::UPLOAD)).await.map_err(Error::Store)?;
        Ok(noted.and_then(|text| serde_json::from_slice::<Upload>(&text).ok()).is_some_and(|upload| upload.done && upload.key.is_none()))
    }

    /// [`Core::own_bundle`] of the key the store holds for the release this device is set up for. None
    /// where there is none; the error where the release's files are missing or can't be read.
    pub(crate) async fn in_use_bundle(&self, class: Class) -> Result<Option<String>, Error> {
        let (_, _, chain, _) = self.set_up_as().await?;
        match self.secret(class, &chain).await? {
            Some(secret) => self.own_bundle(class, &crate::device::id_of(&secret)).await,
            None => Ok(None),
        }
    }

    /// Before a page is sealed or counted, or a padding page sent in its place: the session is with the
    /// bundle of the key in use ([`crate::bound`]). Asked the same way for every page of a task in a shape,
    /// so that what goes to the service is the same whether a page is real or padding ([`crate::shape`]).
    pub(crate) async fn session_is_ours(&self, class: Class, key: &str, session: &Session) -> Result<(), Error> {
        let own = self.own_bundle(class, key).await?.ok_or_else(not_ours)?;
        // (And with no other of this device's: a switch that nobody noted is settled before, `settle_switch`.)
        self.bound(None, &own, crate::bound::Asked::Any, session.clone()).await.map(|_| ())
    }

    /// The time for the note: what the caller said it is, a clock's that says it, or this machine's.
    pub(crate) fn today(&self) -> Option<u64> {
        let said = self.by_itself.or_else(|| self.time().filter(|time| *time > 1e9).map(|time| time as u64));
        #[cfg(not(target_arch = "wasm32"))]
        let said = said.or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|since| since.as_secs()));
        said
    }

    /// Keys of this class are about to go from their first byte, by whichever way it came to that:
    /// noted, or the error with nothing sent where there were as many as there may be. `free` where
    /// the device's own count wants them or there were none before, and not the service.
    /// What it took, for [`Core::begins_not`].
    pub(crate) async fn begins_sending(&mut self, class: Class, free: bool) -> Result<Began, Error> {
        let began = Cell::new(Began::Free);
        self.note_going(class, |noted, now| {
            let allowed = noted.begins(now, free);
            began.set(allowed.unwrap_or(Began::Free));
            allowed.is_some()
        })
        .await?;
        Ok(began.get())
    }

    /// The keys that were to begin so are another program's of this device, which had begun the same ones:
    /// what that took is given back.
    pub(crate) async fn begins_not(&mut self, class: Class, began: Began) -> Result<(), Error> {
        self.note_going(class, |noted, _| {
            noted.not_after_all(began);
            true
        })
        .await
    }

    /// So many more bytes of this class's keys are about to go, which are of this size in all: noted, exactly
    /// the ones that go, so that programs which send the same keys between them note them once. Whether they
    /// may. The error where they may not for the first time; `again`, for a link that worked no more, that
    /// is the caller's to say.
    pub(crate) async fn bytes_go(&mut self, class: Class, bytes: u64, size: u64, again: bool) -> Result<bool, Error> {
        match self.note_going(class, |noted, now| noted.goes(now, bytes, size, again)).await {
            Err(Error::NotSetUp(_)) if again => Ok(false),
            noted => noted.map(|()| true),
        }
    }

    async fn note_going(&mut self, class: Class, change: impl Fn(&mut Sendings, u64) -> bool) -> Result<(), Error> {
        // Somebody asked: as often as they like, and what went before is over.
        if self.asked_for {
            let name = store::of_class(class, NOTE);
            if self.store.get(&name).await.map_err(Error::Store)?.is_none() {
                return Ok(());
            }
            let mut over = |kept: Option<&[u8]>| match kept.and_then(|kept| serde_json::from_slice::<Sendings>(kept).ok()) {
                Some(noted) => serde_json::to_vec(&Sendings { times: noted.times, ..Sendings::default() }).expect("plain data"),
                None => kept.unwrap_or_default().to_vec(),
            };
            return self.store.update(&name, &mut over).await.map_err(Error::Store);
        }
        // (With no time at all none is ever over.)
        let now = self.today().unwrap_or(0);
        self.note_sending(class, now, |noted| change(noted, now)).await
    }

    /// The note changed in one step, or the error where `change` says that there may be no more.
    async fn note_sending(&mut self, class: Class, now: u64, change: impl Fn(&mut Sendings) -> bool) -> Result<(), Error> {
        let mut allowed = false;
        let mut update = |kept: Option<&[u8]>| {
            let mut noted = Sendings::read(kept, now);
            allowed = change(&mut noted);
            serde_json::to_vec(&noted).expect("plain data")
        };
        self.store.update(&store::of_class(class, NOTE), &mut update).await.map_err(Error::Store)?;
        match allowed {
            true => Ok(()),
            false => Err(Error::NotSetUp(format!(
                "this device's keys would be sent once more, and they were sent again {GONE_LIMIT} times in the last {GONE_DAYS} days. No more are sent by themselves; run the set-up to send them"
            ))),
        }
    }

    /// The key `key` is used for nothing more, since the service has no keys made from it.
    async fn retire_gone(&mut self, class: Class, chain: &Chain, key: &str, why: NoKeys) -> Result<(), Error> {
        let (counted_as, _) = tally::of_key(&mut self.store, class, chain.secret_id(), key).await?;
        self.loaded = None;
        tally::retire(&mut self.store, &counted_as, retired(why)).await
    }

    /// The same for a set-up that finds the service without the keys it had: a new secret key
    /// and its keys, as a renewal sends them.
    pub(crate) async fn set_up_after_gone(
        &mut self,
        class: Class,
        chain: &Chain,
        secret: &Secret,
        why: NoKeys,
        any_encoder: bool,
        tell: &mut impl FnMut(Progress),
    ) -> Result<(), Error> {
        self.retire_gone(class, chain, &id_of(secret), why).await?;
        tell(Progress::KeyRetired(retired(why).words()));
        self.renewed_by_set_up(any_encoder, true, tell).await.map(|_| ())
    }
}
