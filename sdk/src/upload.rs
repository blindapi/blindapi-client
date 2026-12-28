//! A device's keys on their way to the backend: the bundle in parts, an upload cut short
//! carried on, and for a release that takes its keys in two uploads the rest of them. The other half of [`Core`]'s first run.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::Ordering;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::sync_channel;

use blindapi_crypto::keys::Entry;
use blindapi_crypto::{Chain, KeyMaker, Secret, Seeds};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::api::{Api, NoKeys, Release};
#[cfg(not(target_arch = "wasm32"))]
use crate::blocking::finished;
use crate::class::Class;
use crate::device::{id_of, Core, Kept, Progress};
use crate::error::Error;
use crate::logs;
use crate::parts::{hex, Making, Part, PartMaker, PartOrder, Parts};
use crate::rotation::another_program;
use crate::store::{self, AsyncStore};
use crate::transport::AsyncTransport;
use crate::wire::{Arrived, Bundle};

/// How sending the rest of a bundle's keys came out ([`Core::send_rest`]).
#[derive(Clone, Debug, PartialEq)]
pub enum RestOutcome {
    /// There is no rest to send: the release takes its keys in one upload, or this device
    /// sent them in one.
    NotNeeded,
    /// The service holds the rest: the keys are whole.
    Arrived,
    /// The bundle is no longer the account's (another device's keys took its place, or it
    /// was deleted). Nothing more is sent; a new set-up makes this device's keys the
    /// account's again.
    Gone,
    /// The service could not use the rest twice, or it was sent as often as a device does so by
    /// itself and has not got there. The device goes on with the first part and sends no more of it
    /// by itself ([`Core::send_rest_again`] does, when a person asks).
    Refused,
    /// The bundle has a rest for another chain, named here: another model's. It is left
    /// alone.
    Taken(String),
}

/// What the service holds of the account's keys, for showing ([`Core::keys_held`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub bundle: String,
    /// Whether the bundle is the one this device made. If not, another device's keys have
    /// taken their place and this device needs a new set-up.
    pub mine: bool,
    /// Whether the keys are whole for this device's release, or the first part only.
    pub whole: bool,
    /// The rest, if one was registered: `uploading`, `ready` or `refused`.
    pub rest_state: Option<String>,
    /// Bytes of the rest that have arrived, and its size.
    pub rest_sent: u64,
    pub rest_size: u64,
}

/// How the seeds of a bundle are grown from its root, as a note of an upload says it: 2 is
/// bound to the file and to the secret key ([`Seeds::for_bundle`]). An upload that an
/// earlier version of the library began (a note that says nothing) cannot be carried on,
/// since its missing parts would be made from other seeds than the ones sent: it is begun
/// again.
pub(crate) const SEEDS: u32 = 2;

/// A key bundle's upload. Kept in the store, with the root the bundle's seeds grow from
/// ([`store::ROOT`]), so that an upload cut short carries on where it stopped, in another
/// run of the program if need be. Which parts have arrived is not kept here: the service
/// says.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Upload {
    pub(crate) release: String,
    /// The chain the root was drawn for. A root makes one bundle of one chain: when the
    /// release's `params.txt` is another, the root is removed and never used.
    pub(crate) params_sha256: String,
    /// The bundle's id on the service.
    pub(crate) bundle: String,
    pub(crate) size: u64,
    pub(crate) part_size: u64,
    pub(crate) parts: u32,
    /// The service holds the whole bundle; the root is gone.
    pub(crate) done: bool,
    /// What names the bundle's contents, as the service said when it was completed. A
    /// rest is registered against it.
    #[serde(default)]
    pub(crate) digest: Option<String>,
    /// [`SEEDS`], of the version that began it.
    #[serde(default)]
    pub(crate) seeds: u32,
    /// The secret key the bundle is of ([`crate::tally::key_id`]): a session is used only where it is
    /// with the bundle of the key in use ([`crate::gone`]). Not in notes of earlier versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) key: Option<String>,
    /// This device's bundle before this one, which the service may still hold: keys sent `alongside`
    /// other devices' take the place of none, the device's own earlier ones included (the protocol,
    /// section 7, "Several devices"). Removed once this one is whole, and then no longer noted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) left: Option<String>,
    /// The parts of it this device made and sent, or began to send, by number: each one's SHA-256, as this
    /// device made it, noted before the part goes ([`Share`]). What ties a bundle the service holds to
    /// this upload ([`Upload::own_digest`]); which of them the service has, the service says
    /// ([`Upload::own_receipts`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) taken: BTreeMap<u32, String>,
    /// The root the bundle is made from, by [`root_id`]: of two set-ups that began at once, one's note can
    /// end up beside the other's root. Not in notes of earlier versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) root: Option<String>,
    /// The bundles of this class that were this device's before this one, the last few: a session on one of
    /// them is still this device's own, to hear that it is over and to end ([`crate::bound`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) before: Vec<String>,
    /// Whose turn it is to do what one program does for all ([`Share`]): who counts it on, does it.
    #[serde(default)]
    pub(crate) turn: u32,
}

/// How many of a device's earlier bundles of a class its note remembers.
const BEFORE: usize = 8;

impl Upload {
    /// Whether `root` is the one this bundle's note names (or a note of an earlier version, which names none).
    fn is_of(&self, root: &[u8; 32]) -> bool {
        self.root.as_ref().is_none_or(|noted| *noted == root_id(root))
    }

    /// The bundles that were this device's once this upload's is no longer: [`Upload::before`] of the note
    /// that takes this one's place.
    pub(crate) fn bundles_until_now(&self) -> Vec<String> {
        let mut before = self.before.clone();
        before.extend(self.left.iter().chain(Some(&self.bundle).filter(|bundle| self.done && !bundle.is_empty())).cloned());
        let mut once: Vec<String> = Vec::new();
        before.into_iter().for_each(|bundle| if !once.contains(&bundle) { once.push(bundle) });
        once.split_off(once.len().saturating_sub(BEFORE))
    }

    /// The digest of the bundle made of this device's own parts, where the service took every one of
    /// them from it. A bundle the
    /// service holds is this upload's only where it names this digest: never by the id an answer gave,
    /// or by a digest an answer gave alone.
    pub(crate) fn own_digest(&self) -> Option<String> {
        own_digest(&self.taken, self.parts)
    }

    /// Of the parts the service says have arrived, the ones it took from this device: with the SHA-256
    /// this device made. Any other is made and sent again.
    pub(crate) fn own_receipts(&self, arrived: &[Arrived]) -> Vec<u32> {
        own_receipts(&self.taken, arrived, self.parts)
    }

    /// Of the parts the service says have arrived, the ones this device has no note of sending with that
    /// hash, with the hash the service gives: for [`Job::claimed`].
    pub(crate) fn claimed(&self, arrived: &[Arrived]) -> BTreeMap<u32, String> {
        claimed(&self.taken, arrived, self.parts)
    }

    /// Whether `held`, the service's answer about this upload's bundle, is that bundle whole and of this
    /// device's parts.
    pub(crate) fn is_whole_in(&self, held: &Bundle) -> bool {
        held.id == self.bundle && held.state == "ready" && held.digest.is_some() && held.digest == self.own_digest()
    }

    /// The same upload with the parts the service took in `job` noted too.
    pub(crate) fn with_taken(&self, job: &Job<'_>) -> Upload {
        let mut taken = self.taken.clone();
        taken.extend(job.taken.lock().expect("a lock nobody panics in").clone());
        Upload { taken, ..self.clone() }
    }
}

/// [`Upload::own_digest`] of `parts` parts with these hashes; for the rest of a bundle's keys too.
fn own_digest(taken: &BTreeMap<u32, String>, parts: u32) -> Option<String> {
    let hashes: Option<Vec<&String>> = (1..=parts).map(|number| taken.get(&number)).collect();
    hashes.filter(|hashes| !hashes.is_empty()).map(crate::parts::digest)
}

/// [`Upload::own_receipts`], for the rest too.
fn own_receipts(taken: &BTreeMap<u32, String>, arrived: &[Arrived], parts: u32) -> Vec<u32> {
    let own: Vec<Arrived> = arrived.iter().filter(|part| taken.get(&part.number) == Some(&part.sha256)).cloned().collect();
    receipts(&own, parts)
}

/// [`Upload::claimed`], for the rest too.
fn claimed(taken: &BTreeMap<u32, String>, arrived: &[Arrived], parts: u32) -> BTreeMap<u32, String> {
    let said = arrived.iter().filter(|part| (1..=parts).contains(&part.number));
    said.filter(|part| taken.get(&part.number) != Some(&part.sha256)).map(|part| (part.number, part.sha256.clone())).collect()
}

/// Part `number` noted in `taken` as on its way from this device, with the hash this device made for it.
/// Whether it is the caller's to send: not where it is noted already, with that hash, unless the caller
/// takes it `anyway` ([`Share`]).
pub(crate) fn takes(taken: &mut BTreeMap<u32, String>, number: u32, sha256: &str, anyway: bool) -> bool {
    if !anyway && taken.get(&number).is_some_and(|noted| noted == sha256) {
        return false;
    }
    taken.insert(number, sha256.to_string());
    true
}

/// What a note names a root by, which says nothing of the root: a hash of it. So that a root kept beside a
/// note is used with the bundle it was drawn for and no other.
fn root_id(root: &[u8; 32]) -> String {
    hex(&Sha256::new().chain_update(b"blindapi root of a bundle's keys\n").chain_update(root).finalize())
}

/// `upload` with the SHA-256 of each of its parts that it lacks, made again from `secret` and `root` on
/// `chain`, and nothing sent ([`Upload::own_digest`]). It takes as long as making the keys.
pub(crate) async fn hashes_made_again(upload: &Upload, chain: &Chain, secret: &Secret, root: &[u8; 32]) -> Result<Upload, Error> {
    let job = Job::to_make(&upload.bundle, (upload.size, upload.part_size, upload.parts), chain, None);
    Ok(Upload { taken: hashes_again(&job, &upload.taken, secret, root).await?, ..upload.clone() })
}

/// The hashes `taken`, and those of the parts of `job` that it lacks, made again; for the rest too.
async fn hashes_again(job: &Job<'_>, taken: &BTreeMap<u32, String>, secret: &Secret, root: &[u8; 32]) -> Result<BTreeMap<u32, String>, Error> {
    let wanted: Vec<u32> = (1..=job.parts).filter(|number| !taken.contains_key(number)).collect();
    let (mut again, mut failed) = (taken.clone(), None);
    make_parts(job, secret, *root, &wanted, &mut async |made: Made| match made {
        Ok((part, _)) => {
            again.insert(part.number, part.sha256);
            true
        }
        Err(why) => {
            failed = Some(why);
            false
        }
    })
    .await;
    match failed {
        Some(why) => Err(Error::Unusable(why)),
        None => Ok(again),
    }
}

/// The error where the service, asked about the bundle `asked`, answers about `answered`: nothing of the
/// answer is used.
pub(crate) fn answered_about_another(asked: &str, answered: &str) -> Error {
    Error::Backend(format!("asked about the bundle {asked}, the service answered about {answered}"))
}

/// The error where the service says a bundle this device sends is whole, but not with this device's
/// parts: it is not taken for this device's, and nothing of it is used.
pub(crate) fn not_these_parts(bundle: &str) -> Error {
    Error::Backend(format!("the service says the bundle {bundle} is complete, but not with the parts this device made; it is not taken for this device's"))
}

/// What a set-up found or did about its bundle ([`Core::bundle`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bundled {
    /// The service holds this device's keys.
    There,
    /// It held them and has none of this class now, and what it says of why.
    Gone(NoKeys),
}

/// The upload of the rest of a bundle's keys, with the root its keys grow from. In the note, and not beside
/// it, as a renewal's is ([`crate::rotation`]): so a rest and its root are never two programs'. The note is
/// as secret as the key while it holds one. It changes in one step of the store, and only where it is still
/// the one that was read, or still of the same root.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct RestNote {
    /// The bundle the rest completes.
    bundle: String,
    size: u64,
    part_size: u64,
    parts: u32,
    /// How many rests of this bundle came back as unusable.
    refused: u32,
    /// Whether the rest registered last is among them already.
    counted: bool,
    /// [`SEEDS`], of the version that began it.
    #[serde(default)]
    seeds: u32,
    /// The whole chain, by hash, for which there is nothing left to send with this bundle: its
    /// rest arrived, or came to nothing in a way that sending again does not mend
    /// ([`Core::rest_waiting`]). A note of a version before this one does not say.
    #[serde(default)]
    over: String,
    /// How often this device began a rest of this bundle by itself, and how many bytes went for
    /// them.
    #[serde(default)]
    begun: u32,
    #[serde(default)]
    bytes: u64,
    /// The root, until the rest is over. (A version before this kept it in [`store::REST_ROOT`].)
    #[serde(default)]
    root: RestRoot,
    /// The service answered the registration of the rest this root makes. Before that, what it holds may be
    /// an earlier one.
    #[serde(default)]
    registered: bool,
    /// The parts this device made and sent, or began to send, each with its SHA-256 ([`Upload::taken`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    taken: BTreeMap<u32, String>,
    /// [`Upload::turn`], for the rest.
    #[serde(default)]
    turn: u32,
}

/// A root in a note: wiped when it is let go of, and shown nowhere.
#[derive(Clone, Default, Serialize, Deserialize)]
struct RestRoot(Option<[u8; 32]>);

impl Drop for RestRoot {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for RestRoot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "a root" } else { "none" })
    }
}

impl RestNote {
    fn root_id(&self) -> Option<String> {
        self.root.0.as_ref().map(root_id)
    }

    /// One of its parts is about to go, for the first time or `again`: noted as this program's, and counted,
    /// in this one step. A device sends so much of a bundle's rests by itself and no more, but as much as
    /// somebody `asked` for.
    fn part_goes(&mut self, number: u32, sha256: &str, bytes: u64, (anyway, again, asked): (bool, bool, bool)) -> Goes {
        if !takes(&mut self.taken, number, sha256, anyway || again) {
            return Goes::FromAnother;
        }
        if !asked && self.bytes.saturating_add(bytes) > self.size.saturating_mul(RESTS_SENT) {
            return Goes::NoMore;
        }
        self.bytes = self.bytes.saturating_add(bytes);
        Goes::FromHere
    }
}

/// How often a device begins the rest of one bundle by itself, and how much of it it sends in all, as
/// a multiple of its size: what a service loses or never says has arrived is not sent without end
/// ([`crate::gone`] has the like for the bundles).
const RESTS: u32 = 3;
const RESTS_SENT: u64 = 3;

/// How often sending a rest looks again at what the note and the service say.
const REST_ROUNDS: usize = 32;

/// The words of [`no_more`].
const NO_MORE: &str = "as much of these keys was sent as a device sends by itself, and they have not arrived";

fn no_more() -> Error {
    Error::NotSetUp(NO_MORE.into())
}

/// The error where the service has no rest of a bundle whose rest is being sent.
fn no_rest(bundle: &str) -> Error {
    Error::Backend(format!("the service has no rest of the bundle {bundle}, which was being sent"))
}

/// How often a program looks whether another does what it was about to do (register keys, send a part), with
/// nothing of it happening meanwhile, before it takes the turn; and the seconds before each look, where there
/// is a clock to wait by. (In a browser the asking itself is the wait.)
pub(crate) const LOOKS: usize = 4;
#[cfg(not(any(target_arch = "wasm32", feature = "test-only")))]
const LOOK_SECONDS: [u64; LOOKS] = [1, 2, 3, 4];

pub(crate) fn wait_for_look(_look: usize) {
    #[cfg(not(any(target_arch = "wasm32", feature = "test-only")))]
    std::thread::sleep(std::time::Duration::from_secs(LOOK_SECONDS[_look.min(LOOKS - 1)]));
}

/// Whether a part goes now, and from where ([`Core::part_goes`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Goes {
    FromHere,
    /// Another program of this device noted it since this one began, and sends it.
    FromAnother,
    /// As much went as a device sends by itself.
    NoMore,
}

/// What is being sent: a bundle's parts, or the parts of its rest.
pub(crate) struct Job<'a> {
    pub(crate) bundle: &'a str,
    pub(crate) size: u64,
    pub(crate) part_size: u64,
    pub(crate) parts: u32,
    /// The file the keys are made for; a rest is made for the whole file.
    pub(crate) chain: &'a Chain,
    /// For a rest: the file whose keys the bundle already brought.
    pub(crate) first: Option<&'a Chain>,
    /// The parts the service took in this job, by number: their SHA-256s ([`Upload::taken`]).
    pub(crate) taken: std::sync::Mutex<BTreeMap<u32, String>>,
    /// Parts the service says it has that this device has no note of sending (another program of this
    /// device sent them, or this one was stopped before it noted them), by number, with the SHA-256 the
    /// service gives: each is made again here, and counts as arrived, unsent, only where this device makes
    /// that very hash ([`Upload::claimed`]).
    pub(crate) claimed: BTreeMap<u32, String>,
    /// How its parts are shared with another program of this device that sends the same keys now.
    pub(crate) share: Share,
}

impl<'a> Job<'a> {
    /// Parts to be made and not sent: for their hashes, or for a sender elsewhere.
    fn to_make(bundle: &'a str, (size, part_size, parts): (u64, u64, u32), chain: &'a Chain, first: Option<&'a Chain>) -> Job<'a> {
        Job { bundle, size, part_size, parts, chain, first, taken: Default::default(), claimed: Default::default(), share: Share::default() }
    }

    /// Parts to be sent, of a bundle or of its rest.
    pub(crate) fn to_send(bundle: &'a str, cut: (u64, u64, u32), chain: &'a Chain, first: Option<&'a Chain>, claimed: BTreeMap<u32, String>, share: Share) -> Job<'a> {
        Job { claimed, share, ..Job::to_make(bundle, cut, chain, first) }
    }
}

/// Which note a job's parts are noted in, each before it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotedIn {
    /// The class's upload ([`store::UPLOAD`]).
    Upload,
    /// The renewal of the class's key ([`crate::rotation`]).
    Renewal,
    /// The rest of its bundle's keys ([`RestNote`]); `asked` where somebody asked for it, who gets it sent
    /// however much went before.
    Rest { asked: bool },
}

/// Two programs of one device may send the same keys at the same moment, a bundle or its rest: both carry on
/// one upload from the one root its note has, so both make the same parts. Each part is noted in that note
/// with the hash this device makes for it, in one step of the store, before it goes ([`Core::part_goes`]). A
/// part that is noted and has not arrived may be on its way from another program: it is left, and when this
/// program has no other part to send, the service is asked for it a few times ([`LOOKS`]). What has not
/// arrived then is nobody's (the program that noted it was stopped), and one of them goes from one program:
/// the one that counts the note's turn on. The others go on looking. So the keys go once between them,
/// however many programs there are, and not once from each.
#[derive(Default)]
pub(crate) struct Share {
    /// The note, and the class it is of. None for a job that sends nothing.
    pub(crate) note: Option<(Class, NotedIn)>,
    /// The root the parts are made from, by [`root_id`], where the note of a rest is to be of it still.
    root: String,
    /// The parts left to another program, each with the hash this device makes for it: the ones that note had
    /// when this job began, and those it had when their turn came.
    pub(crate) left: std::sync::Mutex<BTreeMap<u32, String>>,
    /// From here on every part is this program's: what was noted and does not arrive.
    pub(crate) all: std::sync::atomic::AtomicBool,
}

impl Share {
    /// For a job whose parts are noted in the note `within` of `class`, which has these parts `noted` now.
    pub(crate) fn through(class: Class, within: NotedIn, noted: &BTreeMap<u32, String>) -> Share {
        Share { note: Some((class, within)), left: std::sync::Mutex::new(noted.clone()), ..Share::default() }
    }
}

/// The bytes that `arrived` parts come to, of parts of `part_size` that make `size` bytes: the last
/// one is the short one.
fn bytes_of(arrived: &[u32], part_size: u64, size: u64) -> u64 {
    let up_to = |parts: u32| (u64::from(parts) * part_size).min(size);
    arrived.iter().filter(|number| **number > 0).map(|number| up_to(*number) - up_to(number - 1)).sum()
}

/// The parts that the service says have arrived, of `parts`: each once, and none that there is not.
/// What is still to go, and how much of it is noted ([`crate::gone`]), are both worked out from
/// these. (A receipt for a part that never went leaves the bundle short, and it is never whole.)
pub(crate) fn receipts(arrived: &[Arrived], parts: u32) -> Vec<u32> {
    let there: BTreeSet<u32> = arrived.iter().map(|part| part.number).filter(|number| (1..=parts).contains(number)).collect();
    there.into_iter().collect()
}

/// How the service cuts so many bytes of keys: into parts of one size, of which the last may be
/// shorter. An error for any other cut.
pub(crate) fn cut(size: u64, part_size: u64, parts: u32) -> Result<(u64, u32), Error> {
    match part_size > 0 && size.div_ceil(part_size) == u64::from(parts) {
        true => Ok((part_size, parts)),
        false => Err(Error::Backend(format!("{parts} parts of {part_size} bytes are not the {size} bytes of the keys"))),
    }
}

/// What the maker hands the sender: a part, and how many keys are wholly made.
type Made = Result<(Part, usize), String>;

/// Runs of part numbers that follow one another, as (first, last).
fn stretches(numbers: &[u32]) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &number in numbers {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == number => *last = number,
            _ => runs.push((number, number)),
        }
    }
    runs
}

/// Makes the parts `wanted` of the bundle that `root` and the secret make, in order, and
/// hands each to `emit` as soon as it is whole. Stops when `emit` says so. Nothing but
/// the stretch asked for is made, so parts that have arrived cost nothing again.
///
/// `emit` may wait: where there is a thread for the making it hands the part to the
/// sender and returns; in a browser, which has none, it sends the part itself.
async fn make_parts(
    job: &Job<'_>,
    secret: &Secret,
    root: [u8; 32],
    wanted: &[u32],
    emit: &mut impl AsyncFnMut(Made) -> bool,
) {
    if let Err(why) = each_part(job, secret, root, wanted, emit).await {
        emit(Err(why)).await;
    }
}

/// What makes a bundle's keys, and which they are: the one place both are decided, for a
/// bundle made here and for a part made beside the library.
fn keys_of<'a>(chain: &'a Chain, first: Option<&Chain>, secret: &'a Secret, root: [u8; 32]) -> Result<(KeyMaker<'a>, Vec<Entry>), String> {
    // The seeds of this bundle are this file's and this key's alone: the root is bound to
    // both.
    let maker = KeyMaker::new(chain, secret, Seeds::for_bundle(&root, chain, secret))?;
    // A rest is the keys the whole file adds to the first, and never one the first part
    // brought: a key is made and sent once.
    let entries = match first {
        Some(first) => maker.rest(first)?,
        None => maker.plan(Path::new(""))?,
    };
    Ok((maker, entries))
}

/// [`make_parts`], up to the first thing that goes wrong in the making.
async fn each_part(
    job: &Job<'_>,
    secret: &Secret,
    root: [u8; 32],
    wanted: &[u32],
    emit: &mut impl AsyncFnMut(Made) -> bool,
) -> Result<(), String> {
    let (part_size, size) = (job.part_size, job.size);
    {
        let (maker, entries) = keys_of(job.chain, job.first, secret, root)?;
        for (first, last) in stretches(wanted) {
            let start = (first as u64 - 1) * part_size;
            let end = (last as u64 * part_size).min(size);
            let mut stream = maker.range(&entries, start, end)?;
            let mut parts = Parts::from(&mut stream, part_size, first);
            while let Some(part) = parts.next_part().map_err(|e| e.to_string())? {
                let made = parts.input().keys_made();
                if !emit(Ok((part, made))).await {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

/// Part `number` alone, of the bundle of `size` bytes in parts of `part_size` that
/// [`each_part`] makes: what a [`PartMaker`] runs ([`crate::parts::make_part`]).
pub(crate) fn one_part(
    chain: &Chain,
    first: Option<&Chain>,
    secret: &Secret,
    root: [u8; 32],
    (size, part_size): (u64, u64),
    number: u32,
) -> Result<Vec<u8>, String> {
    if part_size == 0 || number == 0 || u64::from(number - 1) * part_size >= size {
        return Err("no such part in this bundle".into());
    }
    let start = u64::from(number - 1) * part_size;
    let end = (start + part_size).min(size);
    let (maker, entries) = keys_of(chain, first, secret, root)?;
    let mut bytes = Vec::with_capacity((end - start) as usize);
    maker.range(&entries, start, end)?.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Whether the server refused something of a bundle because every part of it is there.
fn whole_already(refused: &Error) -> bool {
    matches!(refused, Error::Refused(refusal) if refusal.is("bundle_not_uploading"))
}

/// The first of what is `out` to come back, taken out of it.
async fn next_of(out: &mut Vec<(u32, Making)>) -> (u32, Result<Vec<u8>, String>) {
    std::future::poll_fn(|context| {
        for at in 0..out.len() {
            if let std::task::Poll::Ready(made) = out[at].1.as_mut().poll(context) {
                return std::task::Poll::Ready((out.swap_remove(at).0, made));
            }
        }
        std::task::Poll::Pending
    })
    .await
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// The parts `wanted`, made by `maker` as many at a time as it makes and sent one after
    /// another as they come, in whatever order that is. No more are held than are being
    /// made: the next is asked for when one is taken to be sent. A part is taken for what
    /// it is by its number and its size, and is named by the hash the library takes of it
    /// here; one that was not made, or is not the size it should be, ends the upload, which
    /// carries on later with the parts that arrived.
    async fn parts_from(
        maker: &dyn PartMaker,
        job: &Job<'_>,
        secret: &Secret,
        root: &[u8; 32],
        wanted: &[u32],
        mut sent: impl AsyncFnMut(Made) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let order = |number: u32| PartOrder {
            params: job.chain.text().to_string(),
            first: job.first.map(|first| first.text().to_string()),
            secret: Zeroizing::new(secret.to_bytes()),
            root: Zeroizing::new(*root),
            size: job.size,
            part_size: job.part_size,
            number,
        };
        let mut left = wanted.iter().copied();
        let mut out: Vec<(u32, Making)> = left.by_ref().take(maker.width().max(1)).map(|number| (number, maker.make(order(number)))).collect();
        while !out.is_empty() {
            let (number, made) = next_of(&mut out).await;
            let bytes = made.map_err(|why| Error::Unusable(format!("a part of the keys was not made: {why}")))?;
            if bytes.len() as u64 != bytes_of(&[number], job.part_size, job.size) {
                return Err(Error::Unusable("a part of the keys came back in another size than it has".into()));
            }
            out.extend(left.next().map(|number| (number, maker.make(order(number)))));
            let hash = maker.hash(&bytes).await.map_err(|why| Error::Unusable(format!("a part of the keys was not hashed: {why}")))?;
            let part = Part { number, sha256: hex(&hash), bytes };
            // How many keys are whole cannot be said while parts come in any order; the
            // bytes that have arrived are what is told.
            sent(Ok((part, 0))).await?;
        }
        Ok(())
    }

    async fn save(&mut self, class: Class, upload: &Upload) -> Result<(), Error> {
        let text = serde_json::to_vec(upload).expect("plain data");
        let name = store::of_class(class, store::UPLOAD);
        self.store.put(&name, &text).await.map_err(Error::Store)
    }

    /// The upload this device has noted for this class, if it is for one of these chains.
    /// A bundle is for a class and a chain: the one made when another model of the class
    /// was set up on the chain is this model's too.
    async fn noted(&self, class: Class, chains: &[&str]) -> Result<Option<Upload>, Error> {
        let name = store::of_class(class, store::UPLOAD);
        let noted = self.store.get(&name).await.map_err(Error::Store)?;
        Ok(noted
            .and_then(|text| serde_json::from_slice::<Upload>(&text).ok())
            .filter(|upload| chains.contains(&upload.params_sha256.as_str())))
    }

    /// The root kept for an upload in hand, if it is there and whole.
    async fn root(&self, name: &str) -> Result<Option<Zeroizing<[u8; 32]>>, Error> {
        let kept = self.store.get(name).await.map_err(Error::Store)?;
        Ok(kept.and_then(|bytes| {
            let bytes = Zeroizing::new(bytes);
            <[u8; 32]>::try_from(&bytes[..]).ok().map(Zeroizing::new)
        }))
    }

    /// Whether every key of the class's bundle was sent at some time, as this device noted.
    pub(crate) async fn sent_whole(&self, class: Class) -> Result<bool, Error> {
        let noted = self.store.get(&store::of_class(class, store::UPLOAD)).await.map_err(Error::Store)?;
        Ok(noted.and_then(|text| serde_json::from_slice::<Upload>(&text).ok()).is_some_and(|upload| upload.done))
    }

    /// Make sure the service holds this device's key bundle for the release: nothing to
    /// do when it does, the missing parts of an upload cut short when there is one, a new
    /// bundle otherwise. Each part is sent while the next is being made, so making the
    /// keys adds nothing to the time the upload takes.
    ///
    /// With `first`, the release's first file, a new bundle is that file's keys: an
    /// ordinary bundle, ready by itself. A bundle this device already sent for either
    /// file is the release's bundle and is left as it is.
    ///
    /// A bundle that was sent whole and that the service has no more is not sent again:
    /// [`Bundled::Gone`], and nothing is made or sent.
    ///
    /// The key is looked at again before the new bundle is registered, before its note is
    /// written and before it is completed: another program may be renewing it, and the
    /// bundle of a key that is gone must not take the place of the next one's.
    pub(crate) async fn bundle(
        &mut self,
        class: Class,
        release: &Release,
        whole: &Chain,
        first: Option<&Chain>,
        secret: &Secret,
        tell: &mut impl FnMut(Progress),
    ) -> Result<Bundled, Error> {
        if !whole.raw.is_empty() {
            return Err(Error::Unusable(
                "the release's chain asks for keys this library doesn't make".into(),
            ));
        }
        let files: Vec<&Chain> = [Some(whole), first].into_iter().flatten().collect();
        let ids: Vec<&str> = files.iter().map(|chain| chain.id()).collect();
        // Only a note of this key's: one of another (a secret key made since) or of an earlier version,
        // which names none, says nothing of the bundle this key needs.
        let key = id_of(secret);
        let noted = self.noted(class, &ids).await?.filter(|upload| upload.key.as_deref() == Some(key.as_str()));
        let root_name = store::of_class(class, store::ROOT);
        // The file the noted bundle was made for; a new one is for the first if there is one.
        let made_for = |upload: &Upload| files.iter().copied().find(|chain| chain.id() == upload.params_sha256);
        let chain = first.unwrap_or(whole);
        // The bundle noted, asked after by its id: the account may hold other devices' beside it.
        let current = match &noted {
            Some(upload) => Some(self.api.bundle_by_id_or_why(&upload.bundle).ask(&self.transport).await?),
            None => None,
        };
        // (An answer about another bundle says nothing of this one, and nothing is done on it.)
        if let (Some(upload), Some(Ok(current))) = (&noted, &current) {
            if current.id != upload.bundle {
                return Err(answered_about_another(&upload.bundle, &current.id));
            }
        }
        // The service already holds the bundle this device made for this class and chain, in service.
        // The device knows its own by the id it noted for this class, whatever class the
        // service says a bundle is: another class's bundle is never taken for this one's.
        // An upload not yet noted whole is taken as whole only where the bundle is made of this device's
        // parts ([`Upload::own_digest`]).
        if let (Some(upload), Some(Ok(current))) = (&noted, &current) {
            // (Another program of this device may have finished it, and noted what the service took from it,
            // since the note was read: the note as it is now.)
            let now = match upload.done || upload.is_whole_in(current) {
                true => Some(upload.clone()),
                false => match self.noted(class, &ids).await?.filter(|now| now.bundle == upload.bundle && (now.done || now.is_whole_in(current))) {
                    Some(now) => Some(now),
                    // A program stopped while the bundle was completed, before it noted what the service took:
                    // the hashes of this device's parts, made again from the root kept for them.
                    None => match made_for(upload) {
                        Some(made) if current.id == upload.bundle && current.state == "ready" && upload.seeds == SEEDS => {
                            self.with_hashes_made_again(class, upload, made, secret).await?.filter(|again| again.is_whole_in(current))
                        }
                        _ => None,
                    },
                },
            };
            if let Some(upload) = now.filter(|_| current.id == upload.bundle && current.chain == upload.params_sha256 && current.state == "ready" && !current.standby) {
                // (The note first, and the root after it: a program stopped between the two has the root to
                // prove the bundle with again.)
                let upload = Upload { done: true, digest: current.digest.clone(), ..upload };
                self.save(class, &upload).await?;
                self.store.remove(&root_name).await.map_err(Error::Store)?;
                self.remove_left(class, &upload).await?;
                return Ok(Bundled::There);
            }
        }
        // The service had every key of it, and has none of this class now: the next ones are of
        // a new secret key ([`crate::gone`]).
        if let (Some(true), Some(Err(why))) = (noted.as_ref().map(|upload| upload.done), &current) {
            return Ok(Bundled::Gone(*why));
        }
        // An upload cut short carries on, if the service still has it and the root that
        // makes its parts again is here.
        let root = self.root(&root_name).await?;
        let cut_short = noted.filter(|upload| !upload.done && upload.seeds == SEEDS).zip(root);
        if let Some((upload, root)) = cut_short.filter(|(upload, root)| upload.is_of(root)) {
            // What the service said of it above. (Ready: another program of this device sent what was
            // missing, and it is made of this device's parts; one that is not is begun anew.)
            let held = match current {
                Some(Ok(held)) if held.state == "uploading" && held.size == upload.size => Some(held),
                Some(Ok(held)) if held.state == "ready" && held.size == upload.size && upload.is_whole_in(&held) => Some(held),
                _ => None,
            };
            let held = held.filter(|held| held.part_size == upload.part_size);
            if let (Some(held), Some(chain)) = (held, made_for(&upload)) {
                // Of what arrived, what this device noted sending; what it has no note of is made again and
                // counts, unsent, where this device makes the same hash ([`Job::claimed`]).
                let (arrived, claimed): (Vec<u32>, _) = match held.state.as_str() {
                    "ready" => ((1..=upload.parts).collect(), BTreeMap::new()),
                    _ => (upload.own_receipts(&held.arrived), upload.claimed(&held.arrived)),
                };
                return self.send_bundle(class, &upload, chain, secret, &root, (arrived, claimed), None, tell).await.map(|()| Bundled::There);
            }
        }
        self.still_in_use(class, chain, secret).await?;
        // Where there was one before, this is not the first time these keys go.
        let before = self.store.get(&store::of_class(class, store::UPLOAD)).await.map_err(Error::Store)?;
        let none_before = before.is_none();
        // The device's own bundle before, whole, or the one an upload cut short was to take the place of; and
        // all there were ([`Upload::before`]).
        let before = before.and_then(|text| serde_json::from_slice::<Upload>(&text).ok());
        let until_now = before.as_ref().map(Upload::bundles_until_now).unwrap_or_default();
        let left = before.and_then(|before| match before.done {
            true => Some(before.bundle),
            false => before.left,
        });
        self.begins_sending(class, none_before).await?;
        // A new bundle, from a new root. What is left of an earlier one goes first, its
        // rest's root with it: a root is for one bundle. The note keeps the bundle that is left to remove,
        // and nothing else, until the new one is registered: a registration that fails loses nothing of it.
        if let Some(left) = &left {
            self.save(class, &Upload { left: Some(left.clone()), before: until_now.clone(), ..Upload::default() }).await?;
        }
        for name in [store::UPLOAD, store::ROOT, store::REST, store::REST_ROOT] {
            if name == store::UPLOAD && left.is_some() {
                continue;
            }
            let name = store::of_class(class, name);
            self.store.remove(&name).await.map_err(Error::Store)?;
        }
        let root = Zeroizing::new(Seeds::System.draw("the root of a key bundle"));
        let keys = {
            let maker =
                KeyMaker::new(chain, secret, Seeds::for_bundle(&root, chain, secret)).map_err(Error::Unusable)?;
            let entries = maker.plan(Path::new("")).map_err(Error::Unusable)?;
            (KeyMaker::size(&entries), entries.len())
        };
        if keys.0 > release.limits.bundle_bytes {
            return Err(Error::Unusable(format!(
                "the key bundle would be {} bytes and the backend takes {}",
                keys.0, release.limits.bundle_bytes
            )));
        }
        // The size is known before a key is made; how it is cut into parts is the service's to say.
        let registered = self
            .api
            .register_bundle_of(class.name(), keys.0, chain.id(), &release.model)
            .ask(&self.transport).await?;
        if let Some(replaces) = &registered.replaces {
            tell(Progress::Replaces(replaces.clone()));
        }
        let (part_size, parts) = cut(keys.0, registered.part_size, registered.parts)?;
        let upload = Upload {
            release: release.name.clone(),
            params_sha256: chain.id().to_string(),
            bundle: registered.id,
            size: keys.0,
            part_size,
            parts,
            done: false,
            digest: None,
            seeds: SEEDS,
            key: Some(id_of(secret)),
            left,
            taken: BTreeMap::new(),
            root: Some(root_id(&root)),
            before: until_now,
            turn: 0,
        };
        self.still_in_use(class, chain, secret).await?;
        // The root before the note: a note without its root starts over, never the reverse.
        self.store
            .put(&root_name, &root[..]).await
            .map_err(Error::Store)?;
        self.save(class, &upload).await?;
        self.send_bundle(
            class,
            &upload,
            chain,
            secret,
            &root,
            (Vec::new(), BTreeMap::new()),
            Some(keys.1),
            tell,
        ).await.map(|()| Bundled::There)
    }

    /// Whether `secret` is still the key the store has for the class and the chain.
    async fn still_in_use(&self, class: Class, chain: &Chain, secret: &Secret) -> Result<(), Error> {
        match self.secret(class, chain).await?.is_some_and(|now| id_of(&now) == id_of(secret)) {
            true => Ok(()),
            false => Err(another_program()),
        }
    }

    /// Make and send every part of `upload` that has not `arrived`, then complete. `keys`
    /// is how many keys the bundle has, when the whole of it is being made.
    #[allow(clippy::too_many_arguments)]
    async fn send_bundle(
        &mut self,
        class: Class,
        upload: &Upload,
        chain: &Chain,
        secret: &Secret,
        root: &[u8; 32],
        (arrived, claimed): (Vec<u32>, BTreeMap<u32, String>),
        keys: Option<usize>,
        tell: &mut impl FnMut(Progress),
    ) -> Result<(), Error> {
        let share = Share::through(class, NotedIn::Upload, &upload.taken);
        let job = Job::to_send(&upload.bundle, (upload.size, upload.part_size, upload.parts), chain, None, claimed, share);
        // Where the sending stops short, what the service took is noted all the same (where the store
        // takes it), so that a part it took is not sent again; and the sending's own error is the one said.
        if let Err(failed) = self.send_parts(&job, secret, root, arrived, keys, tell).await {
            let _ = self.note_taken(class, upload, &job).await;
            return Err(failed);
        }
        // The hashes of this device's parts are in the note before the bundle is completed: those this
        // program's parts went with, those another program of this device noted, and those of parts the
        // service had already. A completion that fails, or whose answer never comes, or a program stopped
        // there, may have made the bundle whole all the same, and the next set-up knows it by them
        // ([`Upload::own_digest`]).
        let upload = self.note_taken(class, upload, &job).await?;
        self.still_in_use(class, chain, secret).await?;
        let digest = self.completed(&upload.bundle).await?;
        // Whole before this program had made every part (another program of this device sent the others):
        // the hashes it lacks are made now, and nothing is sent.
        let upload = match upload.own_digest() {
            Some(_) => upload,
            None => hashes_made_again(&upload, chain, secret, root).await?,
        };
        // This device's only where the bundle is made of its own parts: an answer that named another
        // bundle's id (another device's, whole already) is no proof of anything.
        if digest.is_none() || digest != upload.own_digest() {
            return Err(not_these_parts(&upload.bundle));
        }
        self.still_in_use(class, chain, secret).await?;
        // The service holds every part: the root has done its work, and goes once the note says so (a
        // program stopped between the two has the root to prove the bundle with again).
        let upload = Upload { done: true, digest, ..upload.clone() };
        self.save(class, &upload).await?;
        self.store.remove(&store::of_class(class, store::ROOT)).await.map_err(Error::Store)?;
        self.remove_left(class, &upload).await
    }

    /// `upload` with the SHA-256 of each of its parts that its note lacks, made again from `secret` and the
    /// root kept for it, and nothing sent: for a bundle the service holds whole whose completion this
    /// device never noted (a program stopped there). It takes as long as making the keys. None where the
    /// root is not there.
    async fn with_hashes_made_again(&self, class: Class, upload: &Upload, chain: &Chain, secret: &Secret) -> Result<Option<Upload>, Error> {
        let Some(root) = self.root(&store::of_class(class, store::ROOT)).await?.filter(|root| upload.is_of(root)) else { return Ok(None) };
        hashes_made_again(upload, chain, secret, &root).await.map(Some)
    }

    /// The parts the service took in `job` noted in the note of `upload`, where it is still this
    /// bundle's (another program of this device may have noted others). The upload as it is now.
    pub(crate) async fn note_taken(&mut self, class: Class, upload: &Upload, job: &Job<'_>) -> Result<Upload, Error> {
        let name = store::of_class(class, store::UPLOAD);
        let mut merged = upload.with_taken(job);
        let mut keep = |kept: Option<&[u8]>| match kept.and_then(|text| serde_json::from_slice::<Upload>(text).ok()).filter(|noted| noted.bundle == upload.bundle) {
            Some(noted) => {
                merged.taken.extend(noted.taken.clone());
                serde_json::to_vec(&Upload { taken: merged.taken.clone(), ..noted }).expect("plain data")
            }
            None => kept.unwrap_or_default().to_vec(),
        };
        self.store.update(&name, &mut keep).await.map_err(Error::Store)?;
        Ok(merged)
    }

    /// This device's bundle before `upload`, which is whole: removed from the service where it is there
    /// (another program may have removed it, or the service replaced it), and then no longer noted.
    pub(crate) async fn remove_left(&mut self, class: Class, upload: &Upload) -> Result<(), Error> {
        let Some(left) = upload.left.as_ref().filter(|left| **left != upload.bundle) else {
            return Ok(());
        };
        match self.api.delete_bundle(left).ask(&self.transport).await {
            Ok(()) | Err(Error::NotFound) => {}
            Err(other) => return Err(other),
        }
        self.save(class, &Upload { left: None, ..upload.clone() }).await
    }

    /// A bundle whose every part has arrived made whole, by this call or by another program
    /// of this device a moment before it. Its digest.
    pub(crate) async fn completed(&self, bundle: &str) -> Result<Option<String>, Error> {
        let completed = match self.api.complete_bundle(bundle).ask(&self.transport).await {
            Ok(completed) => completed,
            Err(refused) if whole_already(&refused) => self.api.bundle(bundle).ask(&self.transport).await?,
            Err(other) => return Err(other),
        };
        // (An answer about another bundle says nothing of this one.)
        match completed.id == bundle {
            true => Ok(completed.digest),
            false => Err(not_these_parts(bundle)),
        }
    }

    /// Make and send every part of `job` that has not `arrived`. Completing is the caller's.
    /// Two programs of one device may be sending the same bundle: the one that hears that it
    /// is whole already has nothing left to send.
    pub(crate) async fn send_parts(
        &mut self,
        job: &Job<'_>,
        secret: &Secret,
        root: &[u8; 32],
        arrived: Vec<u32>,
        keys: Option<usize>,
        tell: &mut impl FnMut(Progress),
    ) -> Result<(), Error> {
        match self.send_each(job, secret, root, arrived, keys, tell).await {
            Err(refused) if whole_already(&refused) => Ok(()),
            ended => ended,
        }
    }

    /// Each part that has not `arrived`, but for those another program of this device is sending now;
    /// then, of those, the ones the service has not got ([`Share`]).
    async fn send_each(
        &mut self,
        job: &Job<'_>,
        secret: &Secret,
        root: &[u8; 32],
        mut arrived: Vec<u32>,
        keys: Option<usize>,
        tell: &mut impl FnMut(Progress),
    ) -> Result<(), Error> {
        let left = || job.share.left.lock().expect("a lock nobody panics in");
        left().retain(|number, _| !arrived.contains(number));
        let wanted: Vec<u32> = (1..=job.parts).filter(|number| !arrived.contains(number) && !left().contains_key(number)).collect();
        self.send_round(job, secret, root, wanted, &mut arrived, keys, tell).await?;
        // What was left to another program: there by now, with the hash this device makes for it, or it
        // goes from here, a part at a time.
        if left().is_empty() {
            return Ok(());
        }
        job.share.all.store(true, Ordering::Relaxed);
        let (mut looks, mut turn) = (0, self.turn_of(job, None).await?.0);
        while !left().is_empty() {
            let came = self.arrived_of_left(job, &mut arrived).await?;
            let now = self.turn_of(job, None).await?.0;
            looks = if came > 0 || now != turn { 0 } else { looks + 1 };
            turn = now;
            if left().is_empty() || looks < LOOKS {
                if !left().is_empty() && looks > 0 {
                    wait_for_look(looks - 1);
                }
                continue;
            }
            let (now, mine) = self.turn_of(job, Some(turn)).await?;
            (looks, turn) = (0, now);
            if mine {
                // Another one each turn, so that several programs that take theirs do not send the same.
                let missing: Vec<u32> = left().keys().copied().collect();
                let missing = missing.get(now as usize % missing.len().max(1)).copied();
                self.send_round(job, secret, root, missing.into_iter().collect(), &mut arrived, None, tell).await?;
                left().retain(|number, _| !arrived.contains(number));
            }
        }
        Ok(())
    }

    /// Whose turn it is by the note of `job`; with `taking`, counted on in one step where it is still that
    /// one, and whether it was. (A note that is another bundle's by now holds nobody up: what became of this
    /// bundle, the next request about it says. One of another rest is the error, as in [`Core::part_goes`].)
    async fn turn_of(&mut self, job: &Job<'_>, taking: Option<u32>) -> Result<(u32, bool), Error> {
        let Some((class, within)) = job.share.note else { return Ok((0, true)) };
        let said = Cell::new((taking.unwrap_or(0), true));
        let count = |turn: &mut u32| {
            let mine = taking == Some(*turn);
            *turn += u32::from(mine);
            said.set((*turn, mine));
        };
        match within {
            NotedIn::Rest { .. } => {
                self.change_rest(class, job.bundle, &job.share.root, |note| count(&mut note.turn)).await?.ok_or_else(another_program)?;
            }
            NotedIn::Renewal => self.renewals_turn(class, job.bundle, &count).await?,
            NotedIn::Upload => {
                let mut note = |kept: Option<&[u8]>| match kept.and_then(|text| serde_json::from_slice::<Upload>(text).ok()).filter(|noted| noted.bundle == job.bundle) {
                    Some(mut noted) => {
                        count(&mut noted.turn);
                        serde_json::to_vec(&noted).expect("plain data")
                    }
                    None => kept.unwrap_or_default().to_vec(),
                };
                self.store.update(&store::of_class(class, store::UPLOAD), &mut note).await.map_err(Error::Store)?;
            }
        }
        Ok(said.get())
    }

    /// Of the parts left to another program ([`Share`]), the ones the service has now, with the hash this
    /// device makes for them: noted as arrived, and left no more. How many.
    async fn arrived_of_left(&self, job: &Job<'_>, arrived: &mut Vec<u32>) -> Result<usize, Error> {
        // (An answer about another bundle says nothing of this one.)
        let held = self.api.bundle(job.bundle).ask(&self.transport).await?;
        if held.id != job.bundle {
            return Err(answered_about_another(job.bundle, &held.id));
        }
        let (state, arrived_there) = match (job.first.is_some(), &held.rest) {
            (true, Some(rest)) => (rest.state.as_str(), rest.arrived.as_slice()),
            (true, None) => return Err(no_rest(job.bundle)),
            (false, _) => (held.state.as_str(), held.arrived.as_slice()),
        };
        // (Whole: whether it is with these parts is for whoever completes it to look at.)
        let whole = state != "uploading";
        let there = |number: &u32, sha256: &String| whole || arrived_there.iter().any(|part| part.number == *number && part.sha256 == *sha256);
        let mut left = job.share.left.lock().expect("a lock nobody panics in");
        let (there, missing): (BTreeMap<u32, String>, BTreeMap<u32, String>) = std::mem::take(&mut *left).into_iter().partition(|(number, sha256)| there(number, sha256));
        *left = missing;
        arrived.extend(there.keys());
        let came = there.len();
        job.taken.lock().expect("a lock nobody panics in").extend(there);
        Ok(came)
    }

    /// Each of the parts `wanted`: a link for exactly a part's bytes, then the bytes, while the next part
    /// is being made.
    #[allow(clippy::too_many_arguments)]
    async fn send_round(
        &mut self,
        job: &Job<'_>,
        secret: &Secret,
        root: &[u8; 32],
        wanted: Vec<u32>,
        arrived: &mut Vec<u32>,
        keys: Option<usize>,
        tell: &mut impl FnMut(Progress),
    ) -> Result<(), Error> {
        let rest = job.first.is_some();
        let sent = |arrived: &[u32]| {
            let (sent, of) = (
                bytes_of(arrived, job.part_size, job.size),
                job.size,
            );
            match rest {
                true => Progress::Rest { sent, of },
                false => Progress::Uploading { sent, of },
            }
        };
        if let Some(of) = keys {
            tell(Progress::MakingKeys { made: 0, of });
        }
        tell(sent(arrived));
        let lent = match &self.lend {
            Some(lend) if !wanted.is_empty() => lend().await,
            _ => None,
        };
        if let Some(maker) = lent {
            Self::parts_from(&*maker, job, secret, root, &wanted, async |made| {
                self.send_part(job, made, arrived).await?;
                tell(sent(arrived));
                Ok(())
            })
            .await?;
            if let Some(of) = keys {
                tell(Progress::MakingKeys { made: of, of });
            }
            return Ok(());
        }
        // On another thread the parts are made, one ahead of the one being sent. The thread
        // has the job's things as its own, the secret key among them, and wipes them when
        // it ends, which is before this returns.
        #[cfg(not(target_arch = "wasm32"))]
        let outcome = {
            let (hand_on, parts) = sync_channel::<Made>(1);
            let (bundle, chain, first) = (job.bundle.to_string(), job.chain.clone(), job.first.cloned());
            let (size, part_size, count) = (job.size, job.part_size, job.parts);
            let secret = Secret::from_bytes(&Zeroizing::new(secret.to_bytes()), job.chain.n).map_err(Error::Unusable)?;
            let (root, wanted) = (Zeroizing::new(*root), wanted.clone());
            let maker = std::thread::spawn(move || {
                let job = Job::to_make(&bundle, (size, part_size, count), &chain, first.as_ref());
                // Handing a part on waits for nothing but the sender's own pace.
                finished(make_parts(&job, &secret, *root, &wanted, &mut async |made| hand_on.send(made).is_ok()));
            });
            let mut outcome: Result<usize, Error> = Ok(0);
            while let Ok(made) = parts.recv() {
                outcome = self.send_part(job, made, arrived).await;
                let Ok(made) = outcome else { break };
                if let Some(of) = keys.filter(|of| made < *of) {
                    tell(Progress::MakingKeys { made, of });
                }
                tell(sent(arrived));
            }
            // The maker, if it is still at work, finds nobody waiting and stops.
            drop(parts);
            let _ = maker.join();
            outcome.map(|_| ())
        };
        // A browser has no threads of this kind: a part is made, then sent, then the next.
        #[cfg(target_arch = "wasm32")]
        let outcome = {
            let mut outcome: Result<usize, Error> = Ok(0);
            let mut send = async |made: Made| {
                outcome = self.send_part(job, made, arrived).await;
                let Ok(made) = outcome else { return false };
                if let Some(of) = keys.filter(|of| made < *of) {
                    tell(Progress::MakingKeys { made, of });
                }
                tell(sent(arrived));
                true
            };
            make_parts(job, secret, *root, &wanted, &mut send).await;
            outcome.map(|_| ())
        };
        outcome?;
        if let Some(of) = keys {
            tell(Progress::MakingKeys { made: of, of });
        }
        Ok(())
    }

    /// Before a part of `job` goes, for the first time or `again`: it is noted with the hash this device made
    /// for it, in one step of the store ([`Share`]), and its bytes are counted against what a device sends by
    /// itself, exactly the ones that go ([`crate::gone`], [`RestNote`]). Whether it goes from here. A note
    /// that is another bundle's by now takes nothing, and the part goes: what became of this bundle, the
    /// next request about it says. A rest whose note is another's by now is not sent on: its parts would land
    /// in the upload of the other's.
    async fn part_goes(&mut self, job: &Job<'_>, number: u32, sha256: &str, bytes: u64, again: bool) -> Result<Goes, Error> {
        let Some((class, within)) = job.share.note else { return Ok(Goes::FromHere) };
        let anyway = job.share.all.load(Ordering::Relaxed);
        let ours = match within {
            NotedIn::Rest { asked } => {
                let goes = Cell::new(None);
                self.change_rest(class, job.bundle, &job.share.root, |note| goes.set(Some(note.part_goes(number, sha256, bytes, (anyway, again, asked))))).await?;
                return goes.get().ok_or_else(another_program);
            }
            NotedIn::Renewal => again || self.renewals_part(class, job.bundle, number, sha256, anyway).await?,
            NotedIn::Upload => again || {
                let mut ours = true;
                let mut note = |kept: Option<&[u8]>| match kept.and_then(|text| serde_json::from_slice::<Upload>(text).ok()).filter(|noted| noted.bundle == job.bundle) {
                    Some(mut noted) => {
                        ours = takes(&mut noted.taken, number, sha256, anyway);
                        serde_json::to_vec(&noted).expect("plain data")
                    }
                    None => kept.unwrap_or_default().to_vec(),
                };
                self.store.update(&store::of_class(class, store::UPLOAD), &mut note).await.map_err(Error::Store)?;
                ours
            },
        };
        if !ours {
            return Ok(Goes::FromAnother);
        }
        Ok(match self.bytes_go(class, bytes, job.size, again).await? {
            true => Goes::FromHere,
            false => Goes::NoMore,
        })
    }

    /// One part: a link for exactly these bytes, then the bytes. How many keys were wholly
    /// made when the part was.
    async fn send_part(&mut self, job: &Job<'_>, made: Made, arrived: &mut Vec<u32>) -> Result<usize, Error> {
        let (part, made) = made.map_err(Error::Unusable)?;
        let size = part.bytes.len() as u64;
        // A part the service says it has, with the very hash this device makes for it: taken, and not sent
        // again. One it has with another hash: this device's goes in its place, as a part that goes again.
        let other_bytes = match job.claimed.get(&part.number) {
            Some(claimed) if *claimed == part.sha256 => {
                arrived.push(part.number);
                job.taken.lock().expect("a lock nobody panics in").insert(part.number, part.sha256);
                return Ok(made);
            }
            other => other.is_some(),
        };
        match self.part_goes(job, part.number, &part.sha256, size, other_bytes).await? {
            Goes::FromHere => {}
            // One that another program of this device is sending now is left to it.
            Goes::FromAnother => {
                job.share.left.lock().expect("a lock nobody panics in").insert(part.number, part.sha256);
                return Ok(made);
            }
            Goes::NoMore if other_bytes && job.first.is_none() => {
                return Err(Error::Backend(format!("the service holds other bytes for part {} than this device made, and no more of the keys may go by themselves now", part.number)));
            }
            Goes::NoMore => return Err(no_more()),
        }
        let stated = [(part.number, part.sha256.clone())];
        let none = || Error::Backend("no link for a part that was asked for".into());
        let asked = |api: &Api| match job.first.is_some() {
            true => api.rest_part_links(job.bundle, &stated),
            false => api.part_links(job.bundle, &stated),
        };
        let link = asked(&self.api).ask(&self.transport).await?.into_iter().next().ok_or_else(none)?;
        match self.api.store(&link.upload, part.bytes.clone())?.ask(&self.transport).await {
            // The link no longer works: one fresh one, while the bytes may go a second time. It is asked
            // for whether or not they may: a bundle another program made whole meanwhile says so here, and
            // that is no error ([`Core::send_parts`]).
            Err(Error::Refused(refusal)) => {
                let link = asked(&self.api).ask(&self.transport).await?.into_iter().next().ok_or_else(none)?;
                if self.part_goes(job, part.number, &part.sha256, size, true).await? != Goes::FromHere {
                    return Err(Error::Refused(refusal));
                }
                self.api.store(&link.upload, part.bytes)?.ask(&self.transport).await?
            }
            other => other?,
        };
        arrived.push(part.number);
        job.taken.lock().expect("a lock nobody panics in").insert(part.number, part.sha256);
        Ok(made)
    }

    // The rest of the keys.

    /// Send the rest of this device's keys, for a release that takes them in two uploads:
    /// the keys the release's own `params.txt` asks for and the first part did not bring,
    /// and only those, made from the same secret key and a root of their own. It is meant
    /// to run beside the device's work, after [`Core::set_up`]: sessions and pages do
    /// not wait for it, and sealing and opening are the same before and after.
    ///
    /// Safe to call again at any time, from any run of the program: what has arrived is
    /// not sent again ([`RestOutcome::Arrived`] with no upload when all of it has), and an
    /// upload cut short carries on with the parts still missing, within bounds. It stops for good when
    /// the bundle is no longer the account's ([`RestOutcome::Gone`]). A rest the server
    /// could not use is made anew and sent once more; after a second such refusal nothing
    /// more is sent by this call ([`RestOutcome::Refused`]), since each try is an upload
    /// of the whole rest.
    ///
    /// It works from what the set-up kept and asks the service for no release: both files
    /// are read from the store and held to the library's list again.
    pub async fn send_rest(&mut self, tell: impl FnMut(Progress)) -> Result<RestOutcome, Error> {
        self.rest(false, logs::said(tell, true, self.shown.clone(), None)).await
    }

    /// The same, when a person asks for it: a rest is made and sent again even after two
    /// were refused.
    pub async fn send_rest_again(&mut self, tell: impl FnMut(Progress)) -> Result<RestOutcome, Error> {
        self.rest(true, logs::said(tell, true, self.shown.clone(), None)).await
    }

    /// The note of the rest of `bundle`, or an empty one, and the bytes it was read from: what is there at
    /// all, for [`Core::put_rest_over`].
    async fn rest_note(&self, class: Class, bundle: &str) -> Result<(RestNote, Option<Zeroizing<Vec<u8>>>), Error> {
        let kept = self.store.get(&store::of_class(class, store::REST)).await.map_err(Error::Store)?.map(Zeroizing::new);
        let noted = kept.as_ref().and_then(|text| serde_json::from_slice::<RestNote>(text).ok()).filter(|note| note.bundle == bundle);
        Ok((noted.unwrap_or_else(|| RestNote { bundle: bundle.to_string(), ..RestNote::default() }), kept))
    }

    /// `note` in the place of the one that was `found`, in one step, if that is still what is there. Whether
    /// it was; what is there now is then `found`.
    async fn put_rest_over(&mut self, class: Class, found: &mut Option<Zeroizing<Vec<u8>>>, note: &RestNote) -> Result<bool, Error> {
        let mut same = false;
        let mut write = |kept: Option<&[u8]>| {
            same = kept.unwrap_or_default() == found.as_ref().map(|found| found.as_slice()).unwrap_or_default();
            match same {
                true => serde_json::to_vec(note).expect("plain data"),
                false => kept.unwrap_or_default().to_vec(),
            }
        };
        self.store.update(&store::of_class(class, store::REST), &mut write).await.map_err(Error::Store)?;
        if same {
            *found = Some(Zeroizing::new(serde_json::to_vec(note).expect("plain data")));
        }
        Ok(same)
    }

    /// The note of `bundle`'s rest changed in one step, where it is still of the root named `root`: the note
    /// as it is then, or `None` where it is another's.
    async fn change_rest(&mut self, class: Class, bundle: &str, root: &str, change: impl Fn(&mut RestNote)) -> Result<Option<RestNote>, Error> {
        let mut now = None;
        let mut write = |kept: Option<&[u8]>| {
            let noted = kept.and_then(|text| serde_json::from_slice::<RestNote>(text).ok());
            match noted.filter(|note| note.bundle == bundle && note.root_id().as_deref() == Some(root)) {
                Some(mut note) => {
                    change(&mut note);
                    let text = serde_json::to_vec(&note).expect("plain data");
                    now = Some(note);
                    text
                }
                None => {
                    now = None;
                    kept.unwrap_or_default().to_vec()
                }
            }
        };
        self.store.update(&store::of_class(class, store::REST), &mut write).await.map_err(Error::Store)?;
        Ok(now)
    }

    /// One of the release's files as the set-up kept it, held to the library's list again
    /// and to being the file the note of the release names.
    pub(crate) async fn kept_chain(&self, name: &str, id: &str) -> Result<Chain, Error> {
        self.chain_kept_as(&self.kept_as(name), id).await
    }

    /// The same for the file kept as `name`, whole.
    pub(crate) async fn chain_kept_as(&self, name: &str, id: &str) -> Result<Chain, Error> {
        let missing = |what: &str| Error::NotSetUp(format!("{what} is not there; run the set-up"));
        let text = String::from_utf8(self.kept(name).await?).map_err(|_| missing("a readable params.txt"))?;
        let chain = Chain::pinned(&text).map_err(Error::Unusable)?;
        match chain.id() == id {
            true => Ok(chain),
            false => Err(missing("the params.txt the release was set up with")),
        }
    }

    /// The release's two files as the set-up kept them, and the bundle this device sent
    /// for the first: `None` when there is no rest to send.
    async fn two_files(&self) -> Result<Option<(Kept, Upload, Chain, Chain, Secret)>, Error> {
        let missing = |what: &str| Error::NotSetUp(format!("{what} is not there; run the set-up"));
        let kept = self.kept_release().await?;
        let Some(first_id) = kept.first_params_sha256.clone() else {
            return Ok(None);
        };
        let Some(upload) = self.noted(kept.class()?, &[&kept.params_sha256, &first_id]).await? else {
            return Err(missing("a note of this device's key bundle"));
        };
        if upload.params_sha256 != first_id {
            // This device's bundle was made for the release's own file: it is whole.
            return Ok(None);
        }
        if !upload.done {
            return Err(Error::NotSetUp(
                "the first part of the keys has not arrived; run the set-up".into(),
            ));
        }
        let whole = self.kept_chain(store::PARAMS, &kept.params_sha256).await?;
        let first = self.kept_chain(store::FIRST_PARAMS, &first_id).await?;
        whole.has_first(&first).map_err(Error::Unusable)?;
        // The note is of the key in use, or it says nothing of the bundle a rest is for: one of another key
        // (a secret key made since) or of an earlier version, which names none.
        // (And that key is the one the rest is made from: read once, here.)
        let secret = self.secret(kept.class()?, &whole).await?.ok_or_else(|| missing("the secret key for the release's chain"))?;
        if upload.key.as_deref() != Some(id_of(&secret).as_str()) {
            return Err(missing("a note of this key's bundle"));
        }
        Ok(Some((kept, upload, whole, first, secret)))
    }

    /// The bundle is no longer the account's: nothing more is sent, and what was kept for
    /// sending its rest goes. (What is there may be the rest of the bundle that took its place,
    /// begun by another program that changed the key meanwhile: that stays.)
    async fn rest_gone(&mut self, class: Class, bundle: &str) -> Result<RestOutcome, Error> {
        let noted = self.store.get(&store::of_class(class, store::REST)).await.map_err(Error::Store)?.map(Zeroizing::new);
        let noted = noted.and_then(|text| serde_json::from_slice::<RestNote>(&text).ok());
        if noted.is_none_or(|noted| noted.bundle == bundle) {
            for name in [store::REST, store::REST_ROOT] {
                self.store.remove(&store::of_class(class, name)).await.map_err(Error::Store)?;
            }
        }
        Ok(RestOutcome::Gone)
    }

    /// Whether keys of the second upload are still to be sent, from what this device keeps:
    /// nothing is asked of the service, and the log says nothing. For a program that has had
    /// its first answer: a rest that an earlier run did not get to, or was stopped in, is
    /// carried on by [`Core::send_rest`].
    ///
    /// `false` where the release takes its keys in one upload or the bundle is whole, while it
    /// is put off ([`Core::put_rest_off`]), once the
    /// rest has arrived, and once [`Core::send_rest`] has said that it is over in another way
    /// ([`RestOutcome`]). A folder that an earlier version left says `true` until then. Also
    /// `false` on a device that is not set up.
    pub async fn rest_waiting(&self) -> Result<bool, Error> {
        match self.two_files().await {
            Ok(Some((kept, upload, whole, _, _))) => {
                let class = kept.class()?;
                let put_off = self.store.get(&store::of_class(class, store::REST_PUT_OFF)).await.map_err(Error::Store)?.is_some();
                Ok(!put_off && self.rest_note(class, &upload.bundle).await?.0.over != whole.id())
            }
            Ok(None) | Err(Error::NotSetUp(_)) => Ok(false),
            Err(other) => Err(other),
        }
    }

    /// Leave the second upload for later: no program on this folder begins it by itself
    /// ([`Core::rest_waiting`] says that nothing waits), until somebody asks for it, which
    /// [`Core::send_rest`] is. The device works with the first part meanwhile. For the class of
    /// the model this device is set up for.
    pub async fn put_rest_off(&mut self) -> Result<(), Error> {
        let class = self.kept_release().await?.class()?;
        self.store.put(&store::of_class(class, store::REST_PUT_OFF), b"{}").await.map_err(Error::Store)
    }

    async fn rest(&mut self, asked: bool, tell: impl FnMut(Progress)) -> Result<RestOutcome, Error> {
        // Which bundle's rest it is, from before: a renewal may put another in its place
        // meanwhile, whose own rest is still to go.
        let about = match self.two_files().await? {
            Some((kept, upload, whole, _, _)) => Some((kept.class()?, upload.bundle, whole.id().to_string())),
            None => None,
        };
        // Asked for now, it is put off no more.
        if let Some((class, ..)) = &about {
            self.store.remove(&store::of_class(*class, store::REST_PUT_OFF)).await.map_err(Error::Store)?;
        }
        let outcome = self.sent_rest(asked, tell).await?;
        // However it came out, by itself there is nothing more to send with this bundle.
        if let Some((class, bundle, whole)) = about {
            let mut note = |kept: Option<&[u8]>| {
                let there = kept.and_then(|kept| serde_json::from_slice::<RestNote>(kept).ok());
                match there {
                    Some(there) if there.bundle != bundle => kept.unwrap_or_default().to_vec(),
                    there => serde_json::to_vec(&RestNote { bundle: bundle.clone(), over: whole.clone(), root: RestRoot::default(), ..there.unwrap_or_default() }).expect("plain data"),
                }
            };
            self.store.update(&store::of_class(class, store::REST), &mut note).await.map_err(Error::Store)?;
            // (Where a version before this kept its root.)
            self.store.remove(&store::of_class(class, store::REST_ROOT)).await.map_err(Error::Store)?;
        }
        Ok(outcome)
    }

    async fn sent_rest(&mut self, asked: bool, mut tell: impl FnMut(Progress)) -> Result<RestOutcome, Error> {
        if !self.api.signed_in() {
            return Err(Error::NotSignedIn);
        }
        let Some((kept, upload, whole, first, secret)) = self.two_files().await? else {
            return Ok(RestOutcome::NotNeeded);
        };
        // The rest is the same class's as the bundle it completes: made from that class's secret key.
        let class = kept.class()?;
        // The service may give a rest up, or find it unusable, between two calls here, and another program of
        // this device may begin one or change the note: then both are read again. Never without end.
        for round in 0..REST_ROUNDS {
            // The note before the service: a rest this note says was registered, and the service then has
            // none of, was given up; and one it was asked for since is in the note by the next round.
            let (mut note, mut found) = self.rest_note(class, &upload.bundle).await?;
            let held = match self.api.bundle(&upload.bundle).ask(&self.transport).await {
                Ok(held) => held,
                Err(Error::NotFound) => return self.rest_gone(class, &upload.bundle).await,
                Err(other) => return Err(other),
            };
            if held.id != upload.bundle || held.chain != upload.params_sha256 || held.state != "ready" {
                return Err(Error::Backend(
                    "the bundle is not the ready one this device sent".into(),
                ));
            }
            // A root that a version before this kept beside its note: into the note.
            if note.root.0.is_none() && note.over.is_empty() && note.parts > 0 && note.seeds == SEEDS {
                if let Some(root) = self.root(&store::of_class(class, store::REST_ROOT)).await? {
                    (note.root, note.registered) = (RestRoot(Some(*root)), true);
                    if !self.put_rest_over(class, &mut found, &note).await? {
                        continue;
                    }
                }
            }
            if held.serves(whole.id()) {
                match self.rest_is_own(class, &note, &held, (&whole, &first), &secret).await {
                    // (Another program may have sent it all since the note was read.)
                    Err(Error::Backend(_)) if self.rest_note(class, &upload.bundle).await?.1 != found => continue,
                    own => own?,
                }
                tell(Progress::Whole);
                return Ok(RestOutcome::Arrived);
            }
            let uploading = match &held.rest {
                None => None,
                Some(rest) if rest.state == "refused" => {
                    // The root of a rest that was refused is never used again: the next
                    // one is made anew.
                    // (Not the rest of a root noted since, which the service has not heard of.)
                    if !note.counted && (note.registered || note.root.0.is_none()) {
                        (note.refused, note.counted, note.registered, note.root) = (note.refused + 1, true, false, RestRoot::default());
                        if !self.put_rest_over(class, &mut found, &note).await? {
                            continue;
                        }
                    }
                    if note.refused >= 2 && !asked && note.root.0.is_none() {
                        return Ok(RestOutcome::Refused);
                    }
                    None
                }
                Some(rest) if rest.chain != whole.id() => {
                    return Ok(RestOutcome::Taken(rest.chain.clone()));
                }
                Some(rest) if rest.state == "uploading" => Some(rest),
                Some(rest) => {
                    return Err(Error::Backend(format!(
                        "a rest in a state this library does not know: {}",
                        rest.state
                    )));
                }
            };
            // An upload cut short, or begun by another program of this device, carries on where it is the one
            // this note's root is for. One that isn't noted as registered is looked at the same way: its parts
            // count by their hashes alone.
            let there = uploading.filter(|rest| note.size == rest.size && (!note.registered || (note.parts, note.part_size) == (rest.parts, held.part_size)));
            // The service gave up the one that was registered, or a version before this began it with other
            // seeds: its root is never used again.
            if note.registered && there.is_none() || note.seeds != SEEDS {
                note.root = RestRoot::default();
            }
            let begins = note.root.0.is_none();
            if begins {
                // A new rest, from a new root of its own: never the bundle's root, and never a root an earlier
                // rest was made from. Noted before the service hears of it, and only over the note that was
                // read: of two programs that begin one at once, one's is there, and both send that.
                note = match self.new_rest(&kept, &upload, (&whole, &first), &secret, &note, asked)? {
                    Some(new) => new,
                    None => return Ok(RestOutcome::Refused),
                };
                if !self.put_rest_over(class, &mut found, &note).await? {
                    continue;
                }
            } else if !note.registered && there.is_none() {
                // Another program noted it and is about to register it, or was stopped before it did: then one
                // of those that waited does, the one that counts the turn on.
                if self.rest_changes(class, &upload.bundle, &found).await? {
                    continue;
                }
                note.turn += 1;
                if !self.put_rest_over(class, &mut found, &note).await? {
                    continue;
                }
            }
            let root = Zeroizing::new(note.root.0.expect("there, or put there"));
            let named = root_id(&root);
            let (part_size, parts, there) = match there.filter(|_| !begins) {
                Some(rest) => (held.part_size, rest.parts, rest.arrived.clone()),
                None => {
                    let digest = upload.digest.clone().or(held.digest.clone()).ok_or_else(|| {
                        Error::Backend("the bundle has no digest to register a rest against".into())
                    })?;
                    let registered = match self.api.register_rest(&upload.bundle, note.size, whole.id(), &digest).ask(&self.transport).await {
                        Ok(registered) if registered.id != upload.bundle => return Err(answered_about_another(&upload.bundle, &registered.id)),
                        Ok(registered) => registered,
                        Err(Error::NotFound) => return self.rest_gone(class, &upload.bundle).await,
                        // It arrived meanwhile, by another run of this program.
                        Err(Error::Refused(refusal)) if refusal.is("bundle_complete") => continue,
                        Err(other) => return Err(other),
                    };
                    let rest = registered.rest.as_ref().ok_or_else(|| Error::Backend("a rest was registered and the bundle shows none".into()))?;
                    (registered.part_size, rest.parts, rest.arrived.clone())
                }
            };
            let (part_size, parts) = cut(note.size, part_size, parts)?;
            let noted = self
                .change_rest(class, &upload.bundle, &named, |note| {
                    (note.part_size, note.parts, note.registered, note.counted) = (part_size, parts, true, false);
                    // Somebody asked: what went before is over.
                    if asked && round == 0 {
                        note.bytes = 0;
                    }
                })
                .await?;
            let Some(note) = noted else { continue };
            let arrived = own_receipts(&note.taken, &there, parts);
            let share = Share { root: named.clone(), ..Share::through(class, NotedIn::Rest { asked }, &note.taken) };
            let job = Job::to_send(&upload.bundle, (note.size, part_size, parts), &whole, Some(&first), claimed(&note.taken, &there, parts), share);
            let gone = self.send_parts(&job, &secret, &root, arrived, None, &mut tell).await;
            // The hashes of this device's parts are in the note before the rest is completed, the ones of
            // parts the service had already too, and whatever stopped the sending.
            let taken = job.taken.lock().expect("a lock nobody panics in").clone();
            let Some(mut note) = self.change_rest(class, &upload.bundle, &named, |note| note.taken.extend(taken.clone())).await? else {
                // Another program began another rest, or this one is over.
                match gone {
                    Err(Error::Store(why)) => return Err(Error::Store(why)),
                    _ => continue,
                }
            };
            let sent = match gone {
                Ok(()) => {
                    if own_digest(&note.taken, parts).is_none() {
                        let again = hashes_again(&job, &note.taken, &secret, &root).await?;
                        match self.change_rest(class, &upload.bundle, &named, |note| note.taken.extend(again.clone())).await? {
                            Some(now) => note = now,
                            None => continue,
                        }
                    }
                    self.api.complete_rest(&upload.bundle).ask(&self.transport).await
                }
                Err(failed) => Err(failed),
            };
            match sent {
                Ok(answered) if answered.id != upload.bundle => return Err(answered_about_another(&upload.bundle, &answered.id)),
                Ok(answered) => {
                    self.rest_is_own(class, &note, &answered, (&whole, &first), &secret).await?;
                    tell(Progress::Whole);
                    return Ok(RestOutcome::Arrived);
                }
                Err(Error::NotFound) => return self.rest_gone(class, &upload.bundle).await,
                // Whole already, or given up; or parts of it went with an upload another program's
                // registration took the place of.
                Err(Error::Refused(refusal)) if refusal.is("rest_not_uploading") || refusal.is("parts_missing") => continue,
                Err(Error::NotSetUp(why)) if why == NO_MORE => return Ok(RestOutcome::Refused),
                Err(other) => return Err(other),
            }
        }
        Err(Error::Backend(
            "the rest of the keys kept changing on the backend while it was sent".into(),
        ))
    }

    /// Whether the note of `bundle`'s rest becomes another than the one that was `found`, or the service has a
    /// rest of it, while this program looks a few times.
    async fn rest_changes(&self, class: Class, bundle: &str, found: &Option<Zeroizing<Vec<u8>>>) -> Result<bool, Error> {
        for look in 0..LOOKS {
            wait_for_look(look);
            let held = self.api.bundle(bundle).ask(&self.transport).await?;
            if held.rest.is_some_and(|rest| rest.state != "refused") || self.rest_note(class, bundle).await?.1 != *found {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A rest to begin after the one `before` it, with a root drawn for it, not yet registered; `None` where
    /// a device begins no more of them by itself.
    fn new_rest(&self, kept: &Kept, upload: &Upload, (whole, first): (&Chain, &Chain), secret: &Secret, before: &RestNote, asked: bool) -> Result<Option<RestNote>, Error> {
        if before.begun >= RESTS && !asked {
            return Ok(None);
        }
        let root = Zeroizing::new(Seeds::System.draw("the root of the rest of a key bundle"));
        let size = {
            let maker = KeyMaker::new(whole, secret, Seeds::for_bundle(&root, whole, secret)).map_err(Error::Unusable)?;
            KeyMaker::size(&maker.rest(first).map_err(Error::Unusable)?)
        };
        if upload.size + size > kept.limits.bundle_bytes {
            return Err(Error::Unusable(format!(
                "the keys would be {} bytes in all and the backend takes {}",
                upload.size + size,
                kept.limits.bundle_bytes
            )));
        }
        Ok(Some(RestNote {
            bundle: upload.bundle.clone(),
            size,
            refused: before.refused,
            seeds: SEEDS,
            begun: if asked { 1 } else { before.begun + 1 },
            bytes: if asked { 0 } else { before.bytes },
            root: RestRoot(Some(*root)),
            ..RestNote::default()
        }))
    }

    /// The service says the rest of `held` is whole: it is this device's only where it is made of this
    /// device's parts, every one of them, by the digest of their hashes (or where this device looked at that
    /// before, and noted it). Hashes that the note lacks are made again from its root, and nothing is sent.
    /// The error otherwise, and the rest is not taken as arrived.
    async fn rest_is_own(&mut self, class: Class, note: &RestNote, held: &Bundle, (whole, first): (&Chain, &Chain), secret: &Secret) -> Result<(), Error> {
        let said = held.rest.as_ref().and_then(|rest| rest.digest.clone());
        let own = match (own_digest(&note.taken, note.parts), &note.root.0) {
            (Some(own), _) => Some(own),
            (None, Some(root)) => {
                let rest = held.rest.as_ref().ok_or_else(|| no_rest(&held.id))?;
                let (part_size, parts) = cut(note.size, held.part_size, rest.parts)?;
                let job = Job::to_make(&held.id, (note.size, part_size, parts), whole, Some(first));
                let taken = hashes_again(&job, &note.taken, secret, root).await?;
                self.change_rest(class, &held.id, &root_id(root), |note| (note.part_size, note.parts, note.taken) = (part_size, parts, taken.clone())).await?;
                own_digest(&taken, parts)
            }
            (None, None) if note.over == whole.id() => return Ok(()),
            // 0.1.0a7 noted no hashes, took the root away once the service had the rest it completed, and noted
            // the end after that: stopped between the two, it left this. (A note of this version has the
            // hashes or the root for as long as the rest is not over.)
            (None, None) if note.parts > 0 => {
                log::info!(target: logs::SETUP, "The rest of this device's keys arrived under an earlier version of the library, which was stopped before it noted that.");
                return Ok(());
            }
            (None, None) => None,
        };
        match own.is_some() && own == said {
            true => Ok(()),
            false => Err(Error::Backend(format!("the service says the rest of the bundle {} has arrived, but not with the parts this device made; it is not taken for this device's", held.id))),
        }
    }

    /// What the service holds of the account's keys, for showing: whether they are this
    /// device's, whether they are whole for its release, and how far a rest has got.
    /// This device's bundle, asked after by its id, where it has one noted: `None` where the service holds
    /// it no more. With none noted, the account's one of the class, which is then another device's, or
    /// `None` (also where the account holds several of other devices', none of which is to be told from
    /// the others). Asks the service once and changes nothing.
    pub async fn keys_held(&self) -> Result<Option<Held>, Error> {
        let kept = self.store.get(&self.kept_as(store::RELEASE)).await.map_err(Error::Store)?;
        let kept = kept.and_then(|text| serde_json::from_slice::<Kept>(&text).ok());
        // The bundle of this device's class: a class has its own. A device that is not set
        // up has no class to ask after.
        let Some(class) = kept.as_ref().and_then(|kept| kept.class().ok()) else {
            return Err(Error::NotSetUp(
                "a readable note of the release is not there; run the set-up".into(),
            ));
        };
        // This device's by its note of the key in use, and by nothing less. (What can't be read is the error,
        // and never taken for a bundle of somebody else's.)
        let upload = self.in_use_bundle(class).await?;
        // Where it has one, its own and nothing else: gone, it holds none of this device's. (An answer about
        // another bundle is the error.)
        let current = match &upload {
            Some(own) => match self.api.bundle(own).ask(&self.transport).await {
                Ok(held) if held.id != *own => return Err(answered_about_another(own, &held.id)),
                Ok(held) if held.state == "ready" && !held.standby => held,
                Ok(_) | Err(Error::NotFound) => return Ok(None),
                Err(other) => return Err(other),
            },
            // With none of its own, the account's one, which is another device's.
            None => match self.api.current_bundle_of(class.name()).ask(&self.transport).await {
                Ok(bundle) => bundle,
                Err(Error::NotFound) => return Ok(None),
                Err(Error::Refused(refusal)) if refusal.is("update_needed") => return Ok(None),
                Err(other) => return Err(other),
            },
        };
        let rest = current.rest.as_ref();
        let arrived: Vec<u32> = rest
            .map(|rest| receipts(&rest.arrived, rest.parts))
            .unwrap_or_default();
        Ok(Some(Held {
            mine: upload.is_some_and(|upload| upload == current.id),
            whole: kept.is_some_and(|kept| current.serves(&kept.params_sha256)),
            rest_state: rest.map(|rest| rest.state.clone()),
            rest_sent: match rest {
                Some(rest) if rest.state == "ready" => rest.size,
                Some(rest) => bytes_of(&arrived, current.part_size, rest.size),
                None => 0,
            },
            rest_size: rest.map_or(0, |rest| rest.size),
            bundle: current.id,
        }))
    }
}
