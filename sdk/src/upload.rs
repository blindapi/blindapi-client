//! A device's keys on their way to the backend: the bundle in parts, an upload cut short
//! carried on, and for a release that takes its keys in two uploads the rest of them. The other half of [`Core`]'s first run.

use std::io::Read;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::sync_channel;

use blindapi_crypto::keys::Entry;
use blindapi_crypto::{Chain, KeyMaker, Secret, Seeds};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::api::{Api, Release};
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
    /// A rest arrived twice and the service could not use it either time. The device goes on with the first part and does not try a third time by
    /// itself ([`Core::send_rest_again`] does, when a person asks).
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
}

/// The upload of the rest of a bundle's keys, kept with its own root
/// ([`store::REST_ROOT`]) as a bundle's upload is.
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
}

/// The bytes that `arrived` parts come to, of `parts` parts of `part_size` that make
/// `size` bytes: the last part is the short one.
fn bytes_of(arrived: &[u32], parts: u32, part_size: u64, size: u64) -> u64 {
    let whole = arrived.len() as u64 * part_size;
    match arrived.contains(&parts) {
        true => whole - (parts as u64 * part_size - size),
        false => whole,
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
        &self,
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
            if bytes.len() as u64 != bytes_of(&[number], job.parts, job.part_size, job.size) {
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

    /// Make sure the service holds this device's key bundle for the release: nothing to
    /// do when it does, the missing parts of an upload cut short when there is one, a new
    /// bundle otherwise. Each part is sent while the next is being made, so making the
    /// keys adds nothing to the time the upload takes.
    ///
    /// With `first`, the release's first file, a new bundle is that file's keys: an
    /// ordinary bundle, ready by itself. A bundle this device already sent for either
    /// file is the release's bundle and is left as it is.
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
    ) -> Result<(), Error> {
        if !whole.raw.is_empty() {
            return Err(Error::Unusable(
                "the release's chain asks for keys that only the server's library makes".into(),
            ));
        }
        let files: Vec<&Chain> = [Some(whole), first].into_iter().flatten().collect();
        let ids: Vec<&str> = files.iter().map(|chain| chain.id()).collect();
        let noted = self.noted(class, &ids).await?;
        let root_name = store::of_class(class, store::ROOT);
        // The file the noted bundle was made for; a new one is for the first if there is one.
        let made_for = |upload: &Upload| files.iter().copied().find(|chain| chain.id() == upload.params_sha256);
        let chain = first.unwrap_or(whole);
        let current = match self
            .api
            .current_bundle_of(class.name())
            .ask(&self.transport).await
        {
            Ok(bundle) => Some(bundle),
            Err(Error::NotFound) => None,
            Err(other) => return Err(other),
        };
        // The service already holds the bundle this device made for this class and chain.
        // The device knows its own by the id it noted for this class, whatever class the
        // service says a bundle is: another class's bundle is never taken for this one's.
        if let (Some(upload), Some(current)) = (&noted, &current) {
            if current.id == upload.bundle && current.chain == upload.params_sha256 {
                self.store.remove(&root_name).await.map_err(Error::Store)?;
                if !upload.done || upload.digest.is_none() {
                    self.save(class, &Upload {
                        done: true,
                        digest: current.digest.clone(),
                        ..upload.clone()
                    }).await?;
                }
                return Ok(());
            }
        }
        // An upload cut short carries on, if the service still has it and the root that
        // makes its parts again is here.
        if let (Some(upload), Some(root)) = (
            noted.filter(|upload| !upload.done && upload.seeds == SEEDS),
            self.root(&root_name).await?,
        ) {
            let held = match self.api.bundle(&upload.bundle).ask(&self.transport).await {
                // (Ready: another program has sent what was missing since the account's bundle
                // was asked for above.)
                Ok(held) if ["uploading", "ready"].contains(&held.state.as_str()) && held.size == upload.size => Some(held),
                Ok(_) | Err(Error::NotFound) => None,
                Err(other) => return Err(other),
            };
            let held = held.filter(|held| held.part_size == upload.part_size);
            if let (Some(held), Some(chain)) = (held, made_for(&upload)) {
                let arrived: Vec<u32> = match held.state.as_str() {
                    "ready" => (1..=upload.parts).collect(),
                    _ => held.arrived.iter().map(|part| part.number).collect(),
                };
                return self.send_bundle(class, &upload, chain, secret, &root, arrived, None, tell).await;
            }
        }
        self.still_in_use(class, chain, secret).await?;
        // A new bundle, from a new root. What is left of an earlier one goes first, its
        // rest's root with it: a root is for one bundle.
        for name in [store::UPLOAD, store::ROOT, store::REST, store::REST_ROOT] {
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
        let upload = Upload {
            release: release.name.clone(),
            params_sha256: chain.id().to_string(),
            bundle: registered.id,
            size: keys.0,
            part_size: registered.part_size.max(1),
            parts: registered.parts,
            done: false,
            digest: None,
            seeds: SEEDS,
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
            Vec::new(),
            Some(keys.1),
            tell,
        ).await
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
        arrived: Vec<u32>,
        keys: Option<usize>,
        tell: &mut impl FnMut(Progress),
    ) -> Result<(), Error> {
        let job = Job {
            bundle: &upload.bundle,
            size: upload.size,
            part_size: upload.part_size,
            parts: upload.parts,
            chain,
            first: None,
        };
        self.send_parts(&job, secret, root, arrived, keys, tell).await?;
        self.still_in_use(class, chain, secret).await?;
        let digest = self.completed(&upload.bundle).await?;
        self.still_in_use(class, chain, secret).await?;
        // The service holds every part: the root has done its work.
        let root_name = store::of_class(class, store::ROOT);
        self.store.remove(&root_name).await.map_err(Error::Store)?;
        self.save(class, &Upload {
            done: true,
            digest,
            ..upload.clone()
        }).await
    }

    /// A bundle whose every part has arrived made whole, by this call or by another program
    /// of this device a moment before it. Its digest.
    pub(crate) async fn completed(&self, bundle: &str) -> Result<Option<String>, Error> {
        match self.api.complete_bundle(bundle).ask(&self.transport).await {
            Ok(completed) => Ok(completed.digest),
            Err(refused) if whole_already(&refused) => Ok(self.api.bundle(bundle).ask(&self.transport).await?.digest),
            Err(other) => Err(other),
        }
    }

    /// Make and send every part of `job` that has not `arrived`. Completing is the caller's.
    /// Two programs of one device may be sending the same bundle: the one that hears that it
    /// is whole already has nothing left to send.
    pub(crate) async fn send_parts(
        &self,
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

    /// Each part that has not `arrived`: a link for exactly a part's bytes, then the bytes,
    /// while the next part is being made.
    async fn send_each(
        &self,
        job: &Job<'_>,
        secret: &Secret,
        root: &[u8; 32],
        mut arrived: Vec<u32>,
        keys: Option<usize>,
        tell: &mut impl FnMut(Progress),
    ) -> Result<(), Error> {
        let wanted: Vec<u32> = (1..=job.parts)
            .filter(|number| !arrived.contains(number))
            .collect();
        let rest = job.first.is_some();
        let sent = |arrived: &[u32]| {
            let (sent, of) = (
                bytes_of(arrived, job.parts, job.part_size, job.size),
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
        tell(sent(&arrived));
        let lent = match &self.lend {
            Some(lend) if !wanted.is_empty() => lend().await,
            _ => None,
        };
        if let Some(maker) = lent {
            self.parts_from(&*maker, job, secret, root, &wanted, async |made| {
                self.send_part(job, made, &mut arrived).await?;
                tell(sent(&arrived));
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
                let job = Job { bundle: &bundle, size, part_size, parts: count, chain: &chain, first: first.as_ref() };
                // Handing a part on waits for nothing but the sender's own pace.
                finished(make_parts(&job, &secret, *root, &wanted, &mut async |made| hand_on.send(made).is_ok()));
            });
            let mut outcome: Result<usize, Error> = Ok(0);
            while let Ok(made) = parts.recv() {
                outcome = self.send_part(job, made, &mut arrived).await;
                let Ok(made) = outcome else { break };
                if let Some(of) = keys.filter(|of| made < *of) {
                    tell(Progress::MakingKeys { made, of });
                }
                tell(sent(&arrived));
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
                outcome = self.send_part(job, made, &mut arrived).await;
                let Ok(made) = outcome else { return false };
                if let Some(of) = keys.filter(|of| made < *of) {
                    tell(Progress::MakingKeys { made, of });
                }
                tell(sent(&arrived));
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

    /// One part: a link for exactly these bytes, then the bytes. How many keys were wholly
    /// made when the part was.
    async fn send_part(&self, job: &Job<'_>, made: Made, arrived: &mut Vec<u32>) -> Result<usize, Error> {
        let (part, made) = made.map_err(Error::Unusable)?;
        let stated = [(part.number, part.sha256.clone())];
        let none = || Error::Backend("no link for a part that was asked for".into());
        let asked = |api: &Api| match job.first.is_some() {
            true => api.rest_part_links(job.bundle, &stated),
            false => api.part_links(job.bundle, &stated),
        };
        let link = asked(&self.api).ask(&self.transport).await?.into_iter().next().ok_or_else(none)?;
        match self.api.store(&link.upload, part.bytes.clone())?.ask(&self.transport).await {
            // The link no longer works: one fresh one.
            Err(Error::Refused(_)) => {
                let link = asked(&self.api).ask(&self.transport).await?.into_iter().next().ok_or_else(none)?;
                self.api.store(&link.upload, part.bytes)?.ask(&self.transport).await?
            }
            other => other?,
        };
        arrived.push(part.number);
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
    /// upload cut short carries on with the parts still missing. It stops for good when
    /// the bundle is no longer the account's ([`RestOutcome::Gone`]). A rest the server
    /// could not use is made anew and sent once more; after a second such refusal nothing
    /// more is sent by this call ([`RestOutcome::Refused`]), since each try is an upload
    /// of the whole rest.
    ///
    /// It works from what the set-up kept and asks the service for no release: both files
    /// are read from the store and held to the library's list again.
    pub async fn send_rest(&mut self, tell: impl FnMut(Progress)) -> Result<RestOutcome, Error> {
        self.rest(false, logs::said(tell, true)).await
    }

    /// The same, when a person asks for it: a rest is made and sent again even after two
    /// were refused.
    pub async fn send_rest_again(&mut self, tell: impl FnMut(Progress)) -> Result<RestOutcome, Error> {
        self.rest(true, logs::said(tell, true)).await
    }

    async fn rest_note(&self, class: Class, bundle: &str) -> Result<RestNote, Error> {
        let name = store::of_class(class, store::REST);
        let noted = self.store.get(&name).await.map_err(Error::Store)?;
        Ok(noted
            .and_then(|text| serde_json::from_slice::<RestNote>(&text).ok())
            .filter(|note| note.bundle == bundle)
            .unwrap_or_default())
    }

    async fn save_rest(&mut self, class: Class, note: &RestNote) -> Result<(), Error> {
        let text = serde_json::to_vec(note).expect("plain data");
        let name = store::of_class(class, store::REST);
        self.store.put(&name, &text).await.map_err(Error::Store)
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
    async fn two_files(&self) -> Result<Option<(Kept, Upload, Chain, Chain)>, Error> {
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
        Ok(Some((kept, upload, whole, first)))
    }

    /// The bundle is no longer the account's: nothing more is sent, and what was kept for
    /// sending its rest goes. (What is there may be the rest of the bundle that took its place,
    /// begun by another program that changed the key meanwhile: that stays.)
    async fn rest_gone(&mut self, class: Class, bundle: &str) -> Result<RestOutcome, Error> {
        let noted = self.store.get(&store::of_class(class, store::REST)).await.map_err(Error::Store)?;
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
            Ok(Some((kept, upload, whole, _))) => {
                let class = kept.class()?;
                let put_off = self.store.get(&store::of_class(class, store::REST_PUT_OFF)).await.map_err(Error::Store)?.is_some();
                Ok(!put_off && self.rest_note(class, &upload.bundle).await?.over != whole.id())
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
            Some((kept, upload, whole, _)) => Some((kept.class()?, upload.bundle, whole.id().to_string())),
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
                    there => serde_json::to_vec(&RestNote { bundle: bundle.clone(), over: whole.clone(), ..there.unwrap_or_default() }).expect("plain data"),
                }
            };
            self.store.update(&store::of_class(class, store::REST), &mut note).await.map_err(Error::Store)?;
        }
        Ok(outcome)
    }

    async fn sent_rest(&mut self, asked: bool, mut tell: impl FnMut(Progress)) -> Result<RestOutcome, Error> {
        if !self.api.signed_in() {
            return Err(Error::NotSignedIn);
        }
        let Some((kept, upload, whole, first)) = self.two_files().await? else {
            return Ok(RestOutcome::NotNeeded);
        };
        // The rest is the same class's as the bundle it completes: made from that class's
        // secret key, with a root kept under that class's name.
        let class = kept.class()?;
        let root_name = store::of_class(class, store::REST_ROOT);
        let root_name = root_name.as_str();
        let secret = self.secret(class, &whole).await?.ok_or_else(|| {
            Error::NotSetUp("the secret key for the release's chain is not there; run the set-up".into())
        })?;
        // The bundle is no longer the account's: nothing more is sent, and what was kept
        // for sending goes.
        // The service may give a rest up, or find it unusable, between two calls here; then
        // the bundle is read again. Never more than a few times.
        for _ in 0..3 {
            let held = match self.api.bundle(&upload.bundle).ask(&self.transport).await {
                Ok(held) => held,
                Err(Error::NotFound) => return self.rest_gone(class, &upload.bundle).await,
                Err(other) => return Err(other),
            };
            if held.chain != upload.params_sha256 || held.state != "ready" {
                return Err(Error::Backend(
                    "the bundle is not the ready one this device sent".into(),
                ));
            }
            if held.serves(whole.id()) {
                self.store.remove(root_name).await.map_err(Error::Store)?;
                tell(Progress::Whole);
                return Ok(RestOutcome::Arrived);
            }
            let mut note = RestNote {
                bundle: upload.bundle.clone(),
                ..self.rest_note(class, &upload.bundle).await?
            };
            let mut carry_on = None;
            match &held.rest {
                None => {}
                Some(rest) if rest.state == "refused" => {
                    // The root of a rest that was refused is never used again: the next
                    // one is made anew.
                    self.store.remove(root_name).await.map_err(Error::Store)?;
                    if !note.counted {
                        note.refused += 1;
                        note.counted = true;
                        self.save_rest(class, &note).await?;
                    }
                    if note.refused >= 2 && !asked {
                        return Ok(RestOutcome::Refused);
                    }
                }
                Some(rest) if rest.chain != whole.id() => {
                    return Ok(RestOutcome::Taken(rest.chain.clone()));
                }
                Some(rest) if rest.state == "uploading" => {
                    // An upload cut short carries on, if it is the one this device began
                    // and the root that makes its parts again is here.
                    let same = (note.size, note.parts, note.part_size)
                        == (rest.size, rest.parts, held.part_size)
                        && note.seeds == SEEDS;
                    if let (true, Some(root)) = (same, self.root(root_name).await?) {
                        let arrived = rest.arrived.iter().map(|part| part.number).collect();
                        carry_on = Some((root, arrived));
                    }
                }
                Some(rest) => {
                    return Err(Error::Backend(format!(
                        "a rest in a state this library does not know: {}",
                        rest.state
                    )));
                }
            }
            let (root, arrived): (_, Vec<u32>) = match carry_on {
                Some(kept) => kept,
                None => {
                    // A new rest, from a new root of its own. Never the bundle's root, and
                    // never a root an earlier rest was made from.
                    self.store.remove(root_name).await.map_err(Error::Store)?;
                    let root = Zeroizing::new(Seeds::System.draw("the root of the rest of a key bundle"));
                    let size = {
                        let maker = KeyMaker::new(&whole, &secret, Seeds::for_bundle(&root, &whole, &secret))
                            .map_err(Error::Unusable)?;
                        KeyMaker::size(&maker.rest(&first).map_err(Error::Unusable)?)
                    };
                    if upload.size + size > kept.limits.bundle_bytes {
                        return Err(Error::Unusable(format!(
                            "the keys would be {} bytes in all and the backend takes {}",
                            upload.size + size,
                            kept.limits.bundle_bytes
                        )));
                    }
                    let digest = upload.digest.clone().or(held.digest.clone()).ok_or_else(|| {
                        Error::Backend("the bundle has no digest to register a rest against".into())
                    })?;
                    let registered = self
                        .api
                        .register_rest(&upload.bundle, size, whole.id(), &digest)
                        .ask(&self.transport).await;
                    let registered = match registered {
                        Ok(registered) => registered,
                        Err(Error::NotFound) => return self.rest_gone(class, &upload.bundle).await,
                        // It arrived meanwhile, by another run of this program.
                        Err(Error::Refused(refusal)) if refusal.is("bundle_complete") => continue,
                        Err(other) => return Err(other),
                    };
                    let parts = registered.rest.as_ref().map(|rest| rest.parts).ok_or_else(|| {
                        Error::Backend("a rest was registered and the bundle shows none".into())
                    })?;
                    note = RestNote {
                        size,
                        part_size: registered.part_size.max(1),
                        parts,
                        counted: false,
                        seeds: SEEDS,
                        over: String::new(),
                        ..note
                    };
                    // The root before the note, as for a bundle.
                    self.store
                        .put(root_name, &root[..]).await
                        .map_err(Error::Store)?;
                    self.save_rest(class, &note).await?;
                    (root, Vec::new())
                }
            };
            let job = Job {
                bundle: &upload.bundle,
                size: note.size,
                part_size: note.part_size,
                parts: note.parts,
                chain: &whole,
                first: Some(&first),
            };
            let sent = match self.send_parts(&job, &secret, &root, arrived, None, &mut tell).await {
                Ok(()) => self.api.complete_rest(&upload.bundle).ask(&self.transport).await,
                Err(failed) => Err(failed),
            };
            match sent {
                Ok(_) => {
                    // The service holds every part: the root has done its work.
                    self.store.remove(root_name).await.map_err(Error::Store)?;
                    tell(Progress::Whole);
                    return Ok(RestOutcome::Arrived);
                }
                Err(Error::NotFound) => return self.rest_gone(class, &upload.bundle).await,
                Err(Error::Refused(refusal)) if refusal.is("rest_not_uploading") => continue,
                Err(other) => return Err(other),
            }
        }
        Err(Error::Backend(
            "the rest of the keys kept changing on the backend while it was sent".into(),
        ))
    }

    /// What the service holds of the account's keys, for showing: whether they are this
    /// device's, whether they are whole for its release, and how far a rest has got.
    /// `None` when the account has no ready bundle. Asks the service once and changes
    /// nothing.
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
        let current = match self
            .api
            .current_bundle_of(class.name())
            .ask(&self.transport).await
        {
            Ok(bundle) => bundle,
            Err(Error::NotFound) => return Ok(None),
            Err(other) => return Err(other),
        };
        let upload = self.store.get(&store::of_class(class, store::UPLOAD)).await.map_err(Error::Store)?;
        let upload = upload.and_then(|text| serde_json::from_slice::<Upload>(&text).ok());
        let rest = current.rest.as_ref();
        let arrived: Vec<u32> = rest
            .map(|rest| rest.arrived.iter().map(|part| part.number).collect())
            .unwrap_or_default();
        Ok(Some(Held {
            mine: upload.is_some_and(|upload| upload.bundle == current.id),
            whole: kept.is_some_and(|kept| current.serves(&kept.params_sha256)),
            rest_state: rest.map(|rest| rest.state.clone()),
            rest_sent: match rest {
                Some(rest) if rest.state == "ready" => rest.size,
                Some(rest) => bytes_of(&arrived, rest.parts, current.part_size, rest.size),
                None => 0,
            },
            rest_size: rest.map_or(0, |rest| rest.size),
            bundle: current.id,
        }))
    }
}
