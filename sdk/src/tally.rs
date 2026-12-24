//! What a device counts under each of its secret keys, and when it stops using one:
//! a budget of pages, and a small number of replies that failed its checks.
//!
//! Why. CKKS noise depends on the secret key, so whether a reply opens says something
//! about the key, and a server that returns wrong answers on purpose can read that off what
//! a device does next. Published attacks do this. For a key like our main one at this ring
//! they needed about 109,000 replies, most of which must fail on the device; whether such a
//! method reaches the sparse helper key, and with how many, nobody has shown either way. The
//! published remedy for a client that cannot make its traffic the same whatever came back is
//! to count rejections per key. So a device does, and it retires a key long before that
//! number.
//!
//! The rule is the device's alone. The two limits are constants of this library. Nothing a
//! server sends is read for them: not a release, not its `limits`, not a model file, not a
//! bundle, not a session. A count is kept in the device's store under the key's own name,
//! is written before the page it counts is sent, lasts across runs of the program, and is
//! set to nothing only where a new secret key takes the old one's place.
//!
//! The limits were chosen by the authors, to stop a key long before a published attack of
//! this kind has what it needs. No outside cryptographer has reviewed them yet.
//!
//! Every key has a count of its own, in a file with the key's name in it ([`key_id`],
//! [`crate::store::count_name`]). Keys are renewed ([`crate::rotation`]) while other programs
//! on the same store may still hold the old one ready, and those go on counting where that
//! key is counted, whatever has happened since: they find it retired there, and send
//! nothing. A key's count is begun once, before the key itself is kept, and is never set
//! back; it stays when the key is gone; and a key that has none is not used.
//!
//! # The two numbers
//!
//! [`PAGE_BUDGET`], 10,000 pages under one key: under a tenth of the
//! replies the published method needs against the main key. It is a ceiling on any slow
//! method, counted in what a device sends: a page of a form, or a page of a text (one
//! ciphertext, one window or two). It does not by itself bound a server that steers a form
//! task's ordinary choices instead of failing replies: a page can then carry a bit whether
//! or not anything fails, and the remedy for that is traffic of one shape, which is not
//! this.
//!
//! For an encoder a page is one text as the server sees it, which is one window of a text
//! of the caller's: a request of eight texts counts eight, a long text cut into four
//! windows counts four, and a text of a model of a longer reach, which goes as two or four
//! streams, counts one. The reason is the next number's: each of them is
//! answered by itself and can be made to fail by itself, so each is one of the replies a
//! server chooses among, and counting them a request would let it choose among eight times
//! as many.
//!
//! [`FAILED_REPLIES`], 3 replies that did not pass the device's checks: a reply is what
//! answers a page of a form, one window of a text, or one text of an encoder's request
//! whatever number of streams it went as. The reasons:
//!
//! * **What k failures can carry.** A server that can make any reply of a key fail, and sees
//!   which did, can learn at most which k of the key's n replies those were. The more
//!   failures a key is allowed, the more ways there are to choose them (the test below counts
//!   the ways, as powers of two). With k = 3 it can learn which three requests of a key
//!   failed, after which that key is not used again. That protects nothing already sent under
//!   it, so all of it is taken as known to the server.
//! * **How an honest reply could fail.** By which check: the chain's shape (degree, scale, primes) is the
//!   server's own writing and does not fail by chance; the spread of the second polynomial
//!   is held to 20 standard deviations in each of 16 stretches, which chance fails with a
//!   probability near 1e-87; the scores' range and the root they are divided by are the
//!   model file's, set wider than honest replies are.
//! * **What a false alarm costs.** A fresh key and its upload (899.6 MB before the device
//!   is ready again where the release takes keys in two parts, 2,460 MB otherwise), and
//!   nothing else. So the number is chosen for what it lets out, not for comfort: even if
//!   honest replies failed once in a thousand, ten times oftener than anything suggests, a
//!   key would last about 3,000 pages at k = 3. At one in 100,000 a key is retired early by
//!   chance once in 6,000 keys; at one in 10,000, one key in twelve.
//!
//! What it does not do: it does not tell an honest failure from a made one, so a server
//! that fails every reply makes a device draw a new key every three pages (it can refuse
//! every page more cheaply). And a retirement shows: the device's next set-up sends a new
//! bundle. That says that three replies failed under a key that is by then never used
//! again, which the count above already takes as known to the server.

use blindapi_crypto::Seeds;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::class::Class;
use crate::error::Error;
use crate::unanswered::{Asked, Unanswered};
use crate::store::{count_name, tally_name, AsyncStore};

/// The most pages a device sends under one secret key.
pub const PAGE_BUDGET: u64 = 10_000;
/// The most pages a device sends under one secret key of the class `embeddings`, each of
/// which may end in a vector handed to the caller ([`crate::embed`]). Smaller than
/// [`PAGE_BUDGET`] because of what a released vector can carry: a small part of a vector's
/// error is the same under one key whatever the text (about 0.00006 a coordinate between two keys), and
/// the device's noise does not hide what is the same every time, it only limits how well
/// it can be averaged out of many releases: over 10,000 releases about twice as finely as
/// over 2,500. The number is the authors' choice, and no outside cryptographer has reviewed it
/// yet.
pub const RELEASE_BUDGET: u64 = 2_500;

/// The pages a key of `class` is used for.
pub fn budget_of(class: Class) -> u64 {
    match class {
        Class::Embeddings => RELEASE_BUDGET,
        Class::Actions | Class::Spans => PAGE_BUDGET,
    }
}

/// The replies that fail the device's checks under one secret key before it is retired.
pub const FAILED_REPLIES: u32 = 3;

/// How the reason ends where the service has none of the keys any more.
pub(crate) const NEW_ONES: &str = "New ones are made and sent now, which takes several minutes.";

/// Why a key was retired.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Retired {
    /// [`FAILED_REPLIES`] replies under it failed the device's checks.
    FailedReplies,
    /// [`PAGE_BUDGET`] pages were sent under it.
    PageBudget,
    /// [`RELEASE_BUDGET`] pages were sent under a key whose vectors leave the device.
    ReleaseBudget,
    /// The count kept for it could not be read, so nothing says how far it had got.
    CountUnreadable,
    /// A renewal put another key in its place ([`crate::rotation`]).
    Replaced,
    /// The account deleted the keys made from it on the service ([`crate::gone`], as the next
    /// two).
    KeysDeleted,
    /// The service deleted them: it keeps them for a limited time.
    KeysExpired,
    /// The service has none of them, and did not say why.
    KeysGone,
    /// In the one count there was for a class and a set of parameters before each key had its
    /// own: its numbers have gone to the key's own count.
    CountedByKey,
    /// Its bundle was sent by an earlier version, whose note of it says nothing of the key it is of: once,
    /// on the first request after the update, the device makes a new key and sends its keys
    /// ([`crate::gone`]). Not the service's doing, and none of the times it may say so.
    Upgraded,
}

impl Retired {
    /// For a person: why the key is no longer used, and what to do.
    pub fn words(self) -> String {
        let why = match self {
            Retired::KeysDeleted => return format!("You deleted the keys the service held for this device. {NEW_ONES}"),
            Retired::KeysExpired => return format!("The service has deleted this device's keys, which it keeps for a limited time. {NEW_ONES}"),
            Retired::KeysGone => return format!("The service holds no keys of this device for this account. {NEW_ONES}"),
            Retired::Upgraded => return "This device's keys were sent by an earlier version of the library, which noted no word of which key they are of. New ones are made and sent now, once after the update, which takes several minutes.".to_string(),
            Retired::FailedReplies => format!("{FAILED_REPLIES} replies under it did not pass this device's checks"),
            Retired::PageBudget => format!("{PAGE_BUDGET} pages were sent under it, which is as many as one key is used for"),
            Retired::ReleaseBudget => format!("{RELEASE_BUDGET} texts were sent under it to be embedded, which is as many as one key is used for when its vectors leave the device (fewer than for other models, since each vector handed out says a little of the key)"),
            Retired::CountUnreadable => "the count of what was sent under it could not be read".to_string(),
            Retired::Replaced | Retired::CountedByKey => "another key has taken its place".to_string(),
        };
        format!("this device's secret key was retired: {why}. The next request renews it first: it makes a new key and sends its keys")
    }
}

/// What a device has counted under one secret key. Kept in the store beside the key
/// ([`crate::store::tally_name`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    /// Pages sent under the key.
    pub pages: u64,
    /// Replies under it that failed the device's checks.
    pub failed: u32,
    /// Padding pages sent under it ([`crate::shape`]). No reply to one is ever opened, so
    /// they are no part of the budget; a server that counts pages counts them, so they are
    /// part of what a renewal's moment is reckoned from.
    #[serde(default, skip_serializing_if = "is_none")]
    pub padding: u64,
    /// Set once, and for good: the key is used for nothing more.
    #[serde(default)]
    pub retired: Option<Retired>,
    /// Keys of this class and these parameters retired before this one.
    #[serde(default)]
    pub keys_before: u32,
    /// Only in the count from before each key had its own, once its numbers have gone to the
    /// key they were of: that key ([`key_id`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Requests under it whose replies are not yet opened and counted: noted with the pages, in
    /// the same step, and taken off with the failures, in the same step ([`settled`]). Each counts
    /// against the key as every reply of it that may not open (`of`): held to the limit with the
    /// failures while it is unsettled, so that nothing more is sent that could pass it, and taken
    /// for that many failed replies once it is old ([`STALE`]), where the program never got back
    /// to it (it stopped, or its store failed).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opening: Vec<Opening>,
    /// The names of the last of those that were taken for failed whole as they grew old: one that comes
    /// back afterwards is counted already. (One that is in neither list was taken off by a writer of an
    /// earlier version, which keeps neither, and counts as a failed reply.)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aged: Vec<String>,
    /// What gave no usable reply under it, and is not sent under it again.
    #[serde(default, skip_serializing_if = "Unanswered::is_empty")]
    pub unanswered: Unanswered,
}

fn is_none(padding: &u64) -> bool {
    *padding == 0
}

/// A request whose replies are on their way ([`Tally::opening`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opening {
    /// Its own random name.
    pub id: String,
    /// How many of its replies could fail.
    pub of: u32,
    /// When it was counted, in seconds since 1970.
    pub at: u64,
}

/// Seconds after which a request whose replies were never counted counts as all of them failed:
/// longer than any request takes.
pub const STALE: u64 = 3600;

/// How many names of requests taken for failed whole are kept ([`Tally::aged`]).
const AGED_KEPT: usize = 64;

/// What a key that is busy with replies it has not opened yet says: the next request waits for
/// those, and nothing more goes under it meanwhile.
pub(crate) const BUSY: &str = "replies under this device's key are still being opened; send this again in a moment";

/// The name of a secret key, for its count and wherever two keys are told apart: the first 16 bytes, as hex digits, of the SHA-256
/// of a fixed line and the key as it is kept. It tells one key from the next and says
/// nothing else of either: a key is 65,536 coefficients from the system's randomness, and
/// what the name lets somebody do (find out whether a guess at the whole key is right) the
/// public key bundle lets them do already. It is kept beside the key and goes nowhere.
pub fn key_id(secret: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"blindapi count of a key\n");
    hash.update(secret);
    hash.finalize()[..16].iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Tally {
    /// The count as it is kept, or a new one where nothing is kept yet (a key from before
    /// counts were kept starts counting now). A count that cannot be read retires its key:
    /// nothing then says how far it had got.
    pub fn read(kept: Option<&[u8]>) -> Tally {
        let Some(bytes) = kept else {
            return Tally::default();
        };
        serde_json::from_slice(bytes).unwrap_or(Tally {
            retired: Some(Retired::CountUnreadable),
            ..Tally::default()
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("plain data")
    }

    /// Before a page is sent under the key: it is counted, or the key is retired and the
    /// page is not sent. The count is to be kept before the page goes.
    pub fn page(&mut self) -> Result<(), Retired> {
        self.page_of(Class::Actions)
    }

    /// The same under a key of `class`, whose budget may be its own ([`budget_of`]).
    pub fn page_of(&mut self, class: Class) -> Result<(), Retired> {
        if let Some(retired) = self.retired {
            return Err(retired);
        }
        if self.pages >= budget_of(class) {
            let why = match class {
                Class::Embeddings => Retired::ReleaseBudget,
                _ => Retired::PageBudget,
            };
            self.retired = Some(why);
            return Err(why);
        }
        self.pages += 1;
        Ok(())
    }

    /// After `failed` replies under the key did not pass the device's checks: whether that
    /// retires it.
    pub fn failures(&mut self, failed: u32) -> Option<Retired> {
        self.failed = self.failed.saturating_add(failed);
        if self.retired.is_none() && self.failed >= FAILED_REPLIES {
            self.retired = Some(Retired::FailedReplies);
        }
        self.retired
    }

    /// Requests whose replies were never counted, and are older than [`STALE`] at `now`: counted as all
    /// of their replies failed. (With no time at all none is ever old.)
    pub fn age(&mut self, now: Option<u64>) {
        let Some(now) = now else { return };
        let (old, new): (Vec<Opening>, Vec<Opening>) = std::mem::take(&mut self.opening).into_iter().partition(|one| now.saturating_sub(one.at) >= STALE);
        self.opening = new;
        old.iter().for_each(|one| {
            self.failures(one.of);
            self.aged.push(one.id.clone());
        });
        let extra = self.aged.len().saturating_sub(AGED_KEPT);
        self.aged.drain(..extra);
    }

    /// Whether one more request waits: the replies that failed, and every reply of a request not counted
    /// yet as one that may fail, are short of [`FAILED_REPLIES`], or nothing more goes until they are
    /// counted. (So requests go one after another where a few of their replies could end the key, and side
    /// by side only where they couldn't.)
    pub fn busy(&self) -> bool {
        let unresolved: u64 = self.opening.iter().map(|one| u64::from(one.of)).sum();
        self.retired.is_none() && u64::from(self.failed) + unresolved >= u64::from(FAILED_REPLIES)
    }

    /// The count for the key drawn after this one's was retired.
    pub fn next(&self) -> Tally {
        Tally {
            keys_before: self.keys_before + u32::from(self.retired.is_some()),
            ..Tally::default()
        }
    }
}

/// The count kept as `name`. A key without one is not used: its count was begun before the
/// key was kept, so one that is not there says nothing of how far the key had got.
fn found(kept: Option<&[u8]>) -> Tally {
    match kept {
        Some(kept) => Tally::read(Some(kept)),
        None => Tally { retired: Some(Retired::CountUnreadable), ..Tally::default() },
    }
}

pub(crate) async fn kept<S: AsyncStore>(store: &S, name: &str) -> Result<Tally, Error> {
    Ok(found(store.get(name).await.map_err(Error::Store)?.as_deref()))
}

/// Count a page under the key whose count is kept as `name`, before the page is sent. The
/// count is written first: a page that went and a program that then stopped is a page
/// counted. With the key retired nothing is counted and nothing may be sent.
pub async fn page<S: AsyncStore>(store: &mut S, name: &str, now: Option<u64>) -> Result<String, Error> {
    pages(store, name, 1, now).await
}

/// Why nothing was sent under a key that a renewal has replaced: not the key's end but the
/// next one's beginning, and what was to be sent is sent under that ([`Error::Server`] as
/// for anything that asking again mends).
pub(crate) fn renewed_meanwhile() -> Error {
    Error::Server("this device's key was renewed by another program while this was on its way, so it was not sent under the old one: send it again".into())
}

/// [`pages`] under a key of `class`, within that class's budget.
///
/// It is noted as a request whose replies are on their way, with `now`'s time where there is one
/// ([`Tally::opening`]), and its name comes back for [`settled`].
pub async fn pages_of<S: AsyncStore>(store: &mut S, name: &str, count: usize, class: Class, now: Option<u64>) -> Result<String, Error> {
    replies_of(store, name, count, u32::try_from(count).unwrap_or(u32::MAX), class, now).await
}

/// The same, where the request's replies that could fail are `of`, and not one a page: a page of a
/// text that carries two of its windows, say.
pub async fn replies_of<S: AsyncStore>(store: &mut S, name: &str, count: usize, of: u32, class: Class, now: Option<u64>) -> Result<String, Error> {
    let id = hex_of(&Seeds::System.draw("the name of a request on its way")[..8]);
    let mut counted = Ok(());
    let mut add = |kept: Option<&[u8]>| {
        let mut tally = found(kept);
        tally.age(now);
        counted = match tally.busy() {
            true => Err(None),
            false => (0..count).try_for_each(|_| tally.page_of(class)).map_err(Some),
        };
        if counted.is_ok() {
            tally.opening.push(Opening { id: id.clone(), of, at: now.unwrap_or(0) });
        }
        tally.to_bytes()
    };
    store.update(name, &mut add).await.map_err(Error::Store)?;
    counted.map_err(|retired| match retired {
        None => Error::Server(BUSY.into()),
        Some(Retired::Replaced) => renewed_meanwhile(),
        Some(retired) => Error::KeyRetired(retired.words()),
    })?;
    Ok(id)
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Count `count` pages that go in one request, before it is sent: the texts of an encoder's
/// request, each of which is a page of its own and is answered, and can fail, by itself
/// ([`crate::vectors`]). All of them are counted or the request is not sent: where the
/// budget does not hold them all the key is retired with what was counted.
///
/// The count is read, added to and kept in one step of the store ([`Store::update`]): two
/// programs that send under one key at the same time each count their own pages, and
/// neither's count is lost to the other's.
///
/// [`Store::update`]: crate::store::Store::update
pub async fn pages<S: AsyncStore>(store: &mut S, name: &str, count: usize, now: Option<u64>) -> Result<String, Error> {
    pages_of(store, name, count, Class::Actions, now).await
}

/// Count `failed` replies that did not pass the device's checks under that key, in one step
/// of the store as pages are. Whether that retired it is found at the next page, not said
/// here: whoever is told of a reply that did not open is told the same whether or not it
/// was the last one.
pub async fn failures<S: AsyncStore>(store: &mut S, name: &str, opening: &str, failed: u32) -> Result<(), Error> {
    settled(store, name, opening, failed, None).await
}

/// The same of a text that is not to be sent under this key again ([`crate::unanswered`]):
/// noted in the step that counts them, so that there is never the one without the other.
///
/// The request `opening` ([`pages_of`]) is taken off what is on its way in the same step. One that
/// was taken for failed whole meanwhile ([`STALE`]) has its failures counted already, and more.
pub(crate) async fn settled<S: AsyncStore>(store: &mut S, name: &str, opening: &str, failed: u32, asked: Option<&Asked<'_>>) -> Result<(), Error> {
    let salt = Seeds::System.draw("the salt of what gave no usable reply");
    let mut add = |kept: Option<&[u8]>| {
        let mut tally = found(kept);
        let before = tally.opening.len();
        tally.opening.retain(|one| one.id != opening);
        if tally.opening.len() < before {
            tally.failures(failed);
        } else if let Some(at) = tally.aged.iter().position(|one| one == opening) {
            // Counted as failed whole already.
            tally.aged.remove(at);
        } else {
            // Taken off by a writer that keeps no such list: nothing says it was counted.
            tally.failures(failed.max(1));
        }
        if let (Some(asked), true) = (asked, failed > 0) {
            tally.unanswered.note(asked, &salt);
        }
        tally.to_bytes()
    };
    store.update(name, &mut add).await.map_err(Error::Store)
}

/// What was sent again by hand under that key and has a whole result now is noted no more.
pub(crate) async fn answered<S: AsyncStore>(store: &mut S, name: &str, asked: &Asked<'_>) -> Result<(), Error> {
    let mut forget = |kept: Option<&[u8]>| {
        let mut tally = found(kept);
        tally.unanswered.forget(asked);
        tally.to_bytes()
    };
    store.update(name, &mut forget).await.map_err(Error::Store)
}

/// Count a padding page under the key counted as `name` ([`Tally::padding`]): its reply is
/// opened by nobody, so a retired key sends these too.
pub async fn padded<S: AsyncStore>(store: &mut S, name: &str) -> Result<(), Error> {
    let mut add = |kept: Option<&[u8]>| {
        let mut tally = found(kept);
        tally.padding += 1;
        tally.to_bytes()
    };
    store.update(name, &mut add).await.map_err(Error::Store)
}

/// Begin the count of a new key, `keys_before` of its class and parameters before it: before
/// the key itself is kept, so that nobody ever finds the key without it. One that is there
/// is that key's and is left as it is, however often and however late this is asked for.
pub async fn begin<S: AsyncStore>(store: &mut S, name: &str, keys_before: u32) -> Result<(), Error> {
    let mut new = |kept: Option<&[u8]>| match kept {
        Some(kept) => kept.to_vec(),
        None => Tally { keys_before, ..Tally::default() }.to_bytes(),
    };
    store.update(name, &mut new).await.map_err(Error::Store)
}

/// The key counted as `name` is used for nothing more: another has its place. Why it was
/// retired before stays; what gave no usable reply under it goes.
pub async fn replaced<S: AsyncStore>(store: &mut S, name: &str) -> Result<(), Error> {
    let mut over = |kept: Option<&[u8]>| {
        let mut tally = found(kept);
        if tally.retired.is_none_or(|why| why == Retired::CountUnreadable) {
            tally.retired = Some(Retired::Replaced);
        }
        tally.unanswered = Unanswered::default();
        tally.to_bytes()
    };
    store.update(name, &mut over).await.map_err(Error::Store)
}

/// The count begun for a next key that is put in place by nobody now: gone where nothing was counted
/// under it, and retired where something was.
pub(crate) async fn unbegin<S: AsyncStore>(store: &mut S, name: &str) -> Result<(), Error> {
    let Some(kept) = store.get(name).await.map_err(Error::Store)? else { return Ok(()) };
    let counted = Tally::read(Some(&kept));
    match counted == (Tally { keys_before: counted.keys_before, ..Tally::default() }) {
        true => store.remove(name).await.map_err(Error::Store),
        false => replaced(store, name).await,
    }
}

/// The key counted as `name` is used for nothing more, for the reason `why`. Its numbers stay,
/// and why it was retired before, if it was.
pub(crate) async fn retire<S: AsyncStore>(store: &mut S, name: &str, why: Retired) -> Result<(), Error> {
    let mut over = |kept: Option<&[u8]>| {
        let mut tally = found(kept);
        tally.retired = tally.retired.or(Some(why));
        tally.to_bytes()
    };
    store.update(name, &mut over).await.map_err(Error::Store)
}

/// What the count from before each key had its own says of `key`, whose own count is not there: its
/// numbers where that count has numbers of no single key yet (a device of those versions), and a key
/// that is retired otherwise. A key's count is begun before the key is kept, so a key without one,
/// with nothing before it either or with the numbers before it gone to a key's own count already, had
/// its count deleted or put back: nothing says how far it had got. (A device stopped while it moved
/// the numbers is taken so as well.)
fn from_before(earlier: Option<&[u8]>, _key: &str) -> Tally {
    let unknown = Tally { retired: Some(Retired::CountUnreadable), ..Tally::default() };
    let Some(earlier) = earlier else { return unknown };
    let earlier = Tally::read(Some(earlier));
    match earlier.key {
        Some(_) => unknown,
        None => earlier,
    }
}

/// The count of `key`, which the store holds as the key of `class` for `parameters`, as it
/// is, with nothing written: for showing.
pub async fn seen<S: AsyncStore>(store: &S, class: Class, parameters: &str, key: &str) -> Result<Tally, Error> {
    if let Some(own) = store.get(&count_name(class, parameters, key)).await.map_err(Error::Store)? {
        return Ok(Tally::read(Some(&own)));
    }
    let earlier = store.get(&tally_name(class, parameters)).await.map_err(Error::Store)?;
    Ok(from_before(earlier.as_deref(), key))
}

/// The same for using the key: its count's name, and the count. A device from before each
/// key had a count of its own has one for the class and the parameters
/// ([`crate::store::tally_name`]); its numbers go to this key's own, once.
///
/// The earlier file is marked first, with the numbers left in it, and the key's own is
/// begun from them after: a program of those versions that is still running finds its count
/// retired from then on, and a device stopped between the two finds the numbers again. The
/// mark is made where there was no such file too, for a program of those versions that is
/// started later and would begin at nothing.
pub async fn of_key<S: AsyncStore>(store: &mut S, class: Class, parameters: &str, key: &str) -> Result<(String, Tally), Error> {
    let own = count_name(class, parameters, key);
    if let Some(kept) = store.get(&own).await.map_err(Error::Store)? {
        return Ok((own, Tally::read(Some(&kept))));
    }
    let tally = mark_earlier(store, class, parameters, key).await?;
    let mut begin = |kept: Option<&[u8]>| match kept {
        Some(kept) => kept.to_vec(),
        None => tally.to_bytes(),
    };
    store.update(&own, &mut begin).await.map_err(Error::Store)?;
    let tally = kept(store, &own).await?;
    Ok((own, tally))
}

/// The count from before each key had its own, marked as retired, and what it says of `key`.
pub async fn mark_earlier<S: AsyncStore>(store: &mut S, class: Class, parameters: &str, key: &str) -> Result<Tally, Error> {
    let mut tally = Tally::default();
    let mut mark = |kept: Option<&[u8]>| {
        tally = from_before(kept, key);
        let marked = Tally::read(kept);
        match marked.retired {
            // Marked already, or retired for good under those versions: it stays as it is.
            Some(_) => marked.to_bytes(),
            None => Tally { retired: Some(Retired::CountedByKey), key: Some(key.to_string()), ..marked }.to_bytes(),
        }
    };
    store.update(&tally_name(class, parameters), &mut mark).await.map_err(Error::Store)?;
    Ok(tally)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// log2 of the number of ways to choose at most `k` of `n`: the most that which of
    /// `n` replies failed can say, when at most `k` may.
    fn bits(n: u64, k: u64) -> f64 {
        let (mut ways, mut term) = (0f64, 1f64);
        for i in 0..=k {
            if i > 0 {
                term *= (n - i + 1) as f64 / i as f64;
            }
            ways += term;
        }
        ways.log2()
    }

    /// The ways to choose at most k failed replies of a key's budget, as powers of two.
    #[test]
    fn what_k_failures_in_a_budget_can_carry() {
        let said = [(1, 13.3), (2, 25.6), (3, 37.3), (5, 59.5), (8, 91.0), (11, 120.9)];
        for (k, expected) in said {
            assert!((bits(PAGE_BUDGET, k) - expected).abs() < 0.05, "{k}: {}", bits(PAGE_BUDGET, k));
        }
    }

    #[test]
    fn a_key_is_retired_at_the_third_failed_reply_or_the_last_page_and_stays_so() {
        let mut tally = Tally::default();
        assert_eq!(tally.failures(1), None);
        assert_eq!(tally.failures(1), None);
        assert_eq!(tally.page(), Ok(()));
        assert_eq!(tally.failures(1), Some(Retired::FailedReplies));
        assert_eq!(tally.page(), Err(Retired::FailedReplies));
        assert_eq!((tally.pages, tally.failed), (1, 3));
        // Kept and read again, it is as it was.
        assert_eq!(Tally::read(Some(&tally.to_bytes())), tally);
        // Two windows of one page failing at once count as two.
        let mut tally = Tally::default();
        assert_eq!(tally.failures(2), None);
        assert_eq!(tally.failures(2), Some(Retired::FailedReplies));

        // A key whose vectors leave the device has the smaller budget, and says which.
        let mut tally = Tally { pages: RELEASE_BUDGET - 1, ..Tally::default() };
        assert_eq!(tally.page_of(Class::Embeddings), Ok(()));
        assert_eq!(tally.page_of(Class::Embeddings), Err(Retired::ReleaseBudget));
        assert!(Retired::ReleaseBudget.words().contains("2500 texts") && budget_of(Class::Spans) == PAGE_BUDGET);
        let mut tally = Tally { pages: RELEASE_BUDGET, ..Tally::default() };
        assert_eq!(tally.page_of(Class::Spans), Ok(()));

        // The budget: exactly that many pages, and not one more.
        let mut tally = Tally { pages: PAGE_BUDGET - 1, ..Tally::default() };
        assert_eq!(tally.page(), Ok(()));
        assert_eq!(tally.page(), Err(Retired::PageBudget));
        assert_eq!((tally.pages, tally.retired), (PAGE_BUDGET, Some(Retired::PageBudget)));

        // Nothing kept is a key that starts counting; something kept that cannot be read is
        // a key that is retired. A count with fields this library does not know is read
        // for the ones it does, and none of them is a limit.
        assert_eq!(Tally::read(None), Tally::default());
        assert_eq!(Tally::read(Some(b"{")).retired, Some(Retired::CountUnreadable));
        let offered = br#"{"pages": 7, "failed": 1, "page_budget": 1000000000, "failed_replies": 1000000000}"#;
        let mut tally = Tally::read(Some(offered));
        assert_eq!((tally.pages, tally.failed), (7, 1));
        assert_eq!(tally.failures(2), Some(Retired::FailedReplies));
        // The key after a retired one starts at nothing, and knows it is not the first.
        assert_eq!(tally.next(), Tally { keys_before: 1, ..Tally::default() });
        assert!(Retired::FailedReplies.words().contains("The next request renews it"));
    }
    /// Each key has a count of its own, begun once and never set back, and a key without one
    /// is not used.
    #[test]
    fn a_count_is_of_one_key_and_is_begun_once() {
        use crate::blocking::finished;
        use crate::store::{Memory, Store};
        let mut store = Memory::new();
        let (old, new) = (key_id(b"one key"), key_id(b"the next"));
        assert!(old != new && old.len() == 32);
        let (old, new) = (count_name(Class::Spans, "p", &old), count_name(Class::Spans, "p", &new));
        let read = |store: &Memory, name: &str| Tally::read(Store::get(store, name).unwrap().as_deref());
        for _ in 0..2 {
            finished(begin(&mut store, &old, 0)).unwrap();
            let opening = finished(pages(&mut store, &old, 3, None)).unwrap();
            finished(failures(&mut store, &old, &opening, 0)).unwrap();
        }
        assert_eq!(read(&store, &old), Tally { pages: 6, ..Tally::default() });
        // Its place is another's: nothing more goes under it, its failures stay its own, and
        // the other's count begins at nothing.
        finished(replaced(&mut store, &old)).unwrap();
        finished(begin(&mut store, &new, 1)).unwrap();
        let opening = finished(pages(&mut store, &old, 3, None)).unwrap_err();
        assert!(matches!(&opening, Error::Server(why) if why.contains("send it again")), "{opening:?}");
        assert_eq!(read(&store, &old), Tally { pages: 6, retired: Some(Retired::Replaced), ..Tally::default() });
        assert_eq!(read(&store, &new), Tally { keys_before: 1, ..Tally::default() });
        // Begun late, by a program that was held up: nothing is set back.
        finished(begin(&mut store, &old, 0)).unwrap();
        assert_eq!(read(&store, &old).retired, Some(Retired::Replaced));
        // A key that was retired for good says so and not that it was replaced.
        let opening = finished(pages(&mut store, &new, 3, None)).unwrap();
        finished(failures(&mut store, &new, &opening, 3)).unwrap();
        finished(replaced(&mut store, &new)).unwrap();
        assert!(matches!(finished(page(&mut store, &new, None)), Err(Error::KeyRetired(_))));
        // A key without a count.
        assert!(matches!(finished(page(&mut store, "count-spans-p-nobody.json", None)), Err(Error::KeyRetired(why)) if why.contains("could not be read")));
    }

    /// A device from before each key had its own count: the numbers go to the key they are of, and the
    /// file they were in is retired for the programs that go by it.
    #[test]
    fn a_count_from_before_goes_to_its_key_and_is_retired_where_it_was() {
        use crate::blocking::finished;
        use crate::store::{Memory, Store};
        let (key, other) = (key_id(b"one key"), key_id(b"the next"));
        let earlier = tally_name(Class::Spans, "p");
        let take = |store: &mut Memory, key: &str| finished(of_key(store, Class::Spans, "p", key)).unwrap();
        let mut store = Memory::new();
        Store::put(&mut store, &earlier, br#"{"pages": 9999, "failed": 2}"#).unwrap();
        assert_eq!(finished(seen(&store, Class::Spans, "p", &key)).unwrap().pages, 9_999);
        assert_eq!(store.names().len(), 1, "showing it writes nothing");
        let (own, tally) = take(&mut store, &key);
        assert_eq!(tally, Tally { pages: 9_999, failed: 2, ..Tally::default() });
        finished(page(&mut store, &own, None)).unwrap();
        assert_eq!(take(&mut store, &key).1.pages, PAGE_BUDGET);
        // What a program of those versions finds: a count it obeys, whatever it reads of it.
        let marked: serde_json::Value = serde_json::from_slice(&Store::get(&store, &earlier).unwrap().unwrap()).unwrap();
        assert!(marked["retired"].is_string(), "{marked}");
        // The next key's numbers are not in it.
        assert_eq!(take(&mut store, &other).1.retired, Some(Retired::CountUnreadable));
        // One that was retired under those versions is retired now.
        let mut store = Memory::new();
        Store::put(&mut store, &earlier, br#"{"pages": 9, "failed": 3, "retired": "failed_replies", "keys_before": 2}"#).unwrap();
        assert_eq!(take(&mut store, &key).1, Tally { pages: 9, failed: 3, retired: Some(Retired::FailedReplies), keys_before: 2, ..Tally::default() });
    }

    /// A key whose own count is not there had it deleted or put back, or was stopped while its numbers
    /// moved: nothing says how far it had got, and it is retired, never counted anew from nothing. That
    /// holds with the count before it gone as well, and with a mark of an earlier version of this one.
    #[test]
    fn a_key_without_its_count_is_retired_however_it_lost_it() {
        use crate::blocking::finished;
        use crate::store::{Memory, Store};
        let key = key_id(b"one key");
        let own = count_name(Class::Spans, "p", &key);
        let earlier = tally_name(Class::Spans, "p");
        let take = |store: &mut Memory| finished(of_key(store, Class::Spans, "p", &key)).unwrap().1;
        let made = |store: &mut Memory| {
            finished(begin(store, &own, 0)).unwrap();
            finished(mark_earlier(store, Class::Spans, "p", &key)).unwrap();
            let opening = finished(page(store, &own, None)).unwrap();
            finished(failures(store, &own, &opening, 0)).unwrap();
        };
        // Its own count gone, the mark before it there.
        let mut store = Memory::new();
        made(&mut store);
        Store::remove(&mut store, &own).unwrap();
        assert_eq!((take(&mut store).retired, take(&mut store).pages), (Some(Retired::CountUnreadable), 0));
        // Both gone.
        let mut store = Memory::new();
        made(&mut store);
        Store::remove(&mut store, &own).unwrap();
        Store::remove(&mut store, &earlier).unwrap();
        assert_eq!(take(&mut store).retired, Some(Retired::CountUnreadable));
        // The mark of an earlier version (no more than the key's name), and its own count gone before
        // this version read it.
        let mut store = Memory::new();
        Store::put(&mut store, &earlier, format!(r#"{{"pages": 0, "failed": 0, "retired": "counted_by_key", "key": "{key}"}}"#).as_bytes()).unwrap();
        assert_eq!(take(&mut store).retired, Some(Retired::CountUnreadable));
        // Stopped between the mark and its own count, as the numbers moved.
        let mut store = Memory::new();
        Store::put(&mut store, &earlier, br#"{"pages": 7}"#).unwrap();
        finished(mark_earlier(&mut store, Class::Spans, "p", &key)).unwrap();
        assert_eq!(take(&mut store).retired, Some(Retired::CountUnreadable));
    }

    /// A request whose replies were never opened and counted (its program stopped, or its store failed just
    /// then) counts against the key: each of its replies as one that may fail while it is new, so that nothing
    /// goes where three could have failed, whether or not one has failed before; and all of them as failed once
    /// it is old. (Three rejected replies whose counts were lost let a fourth request go; and so did one request
    /// of nine windows after a failure, counted as one.)
    #[test]
    fn replies_never_counted_count_against_the_key() {
        use crate::blocking::finished;
        use crate::store::{Memory, Store};
        let name = count_name(Class::Spans, "p", &key_id(b"one key"));
        let read = |store: &Memory| Tally::read(Store::get(store, &name).unwrap().as_deref());
        let fresh = || {
            let mut store = Memory::new();
            finished(begin(&mut store, &name, 0)).unwrap();
            store
        };
        let busy = |result: Result<String, Error>| matches!(&result, Err(Error::Server(why)) if why == BUSY);
        // Three requests whose counts were lost, none failed before: no fourth.
        let mut store = fresh();
        for _ in 0..3 {
            finished(page(&mut store, &name, Some(1000))).unwrap();
        }
        assert!(busy(finished(page(&mut store, &name, Some(1001)))));
        // One failure before, and one request of nine replies not counted: none after it.
        let mut store = fresh();
        let opening = finished(page(&mut store, &name, Some(1000))).unwrap();
        finished(failures(&mut store, &name, &opening, 1)).unwrap();
        finished(pages(&mut store, &name, 9, Some(1000))).unwrap();
        assert!(busy(finished(page(&mut store, &name, Some(1001)))));
        // Requests that are counted as they come back go one after another, as always.
        let mut store = fresh();
        for _ in 0..10 {
            let opening = finished(page(&mut store, &name, Some(1000))).unwrap();
            finished(failures(&mut store, &name, &opening, 0)).unwrap();
        }
        assert_eq!((read(&store).pages, read(&store).failed, read(&store).opening.len()), (10, 0, 0));
        // A page of a text that carries two windows: both failed once it is old.
        let mut store = fresh();
        finished(replies_of(&mut store, &name, 1, 2, Class::Actions, Some(1000))).unwrap();
        let _ = finished(page(&mut store, &name, Some(1000 + STALE)));
        assert_eq!(read(&store).failed, 2);
        // Old: all of its replies failed, and one that comes back after that adds nothing more.
        let mut store = fresh();
        let opening = finished(page(&mut store, &name, Some(1000))).unwrap();
        finished(page(&mut store, &name, Some(1000 + STALE))).map(drop).unwrap_or_default();
        finished(failures(&mut store, &name, &opening, 1)).unwrap();
        assert_eq!(read(&store).failed, 1);
        // Taken off by a writer of an earlier version, which keeps no such list: a failed reply, whatever
        // the reply was.
        let mut store = fresh();
        let opening = finished(page(&mut store, &name, Some(1000))).unwrap();
        let mut earlier: serde_json::Value = serde_json::from_slice(&Store::get(&store, &name).unwrap().unwrap()).unwrap();
        earlier.as_object_mut().unwrap().remove("opening");
        Store::put(&mut store, &name, &serde_json::to_vec(&earlier).unwrap()).unwrap();
        finished(failures(&mut store, &name, &opening, 0)).unwrap();
        assert_eq!(read(&store).failed, 1);
    }
}
