//! The service moving a model to later encryption parameters, and why a device goes with it
//! one way only.
//!
//! The chain a release is on is the server's to name, among the ones this library carries
//! ([`blindapi_crypto::chain::PINS`]). A chain on another set of parameters needs another
//! secret key and another bundle, so naming one makes a device draw a secret key, which stays
//! where it is, and send the bundle made from it. The library gives its sets of parameters an order ([`blindapi_crypto::chain::step_of`]), and
//! a class of a device's keys moves only up it:
//!
//! * A release on a later step is a reason to change the key ([`crate::rotation`]), besides
//!   the count's: the next key is made on the release's chain, while the one in use goes on
//!   for as long as the service takes it.
//! * A release on an earlier step than the class has reached is refused with a plain error,
//!   before a file is fetched, and nothing is drawn, made or sent for it.
//!
//! The step a class has begun to go to is written down before a key is drawn for it
//! (`<class>-parameters.json`), so that a server that names a later chain and takes it back
//! again finds the device where it went; a release on an earlier step is refused where it is
//! first heard of, and again in the very step of the store in which its own would be
//! written, since a server chooses how long a program waits for a file while another moves
//! on. When the move is made the step is written down as made, and from then on nothing is
//! sealed under a key on an earlier one, whatever notes and keys a program that was held up
//! has put back meanwhile ([`Core::load`]). A server can therefore cause at most one change of
//! key a step, cannot bring a device back to parameters it has left, and cannot send one to
//! and fro. A release that is rolled back to an earlier chain is refused by every device
//! that had begun to move: that is the rule working, and not a fault in it.

use blindapi_crypto::chain::step_of;
use blindapi_crypto::Chain;
use serde::{Deserialize, Serialize};

use crate::api::Release;
use crate::class::Class;
use crate::device::{sha256, Core, Kept, Progress};
use crate::error::Error;
use crate::store::{self, AsyncStore};
use crate::tally;
use crate::transport::AsyncTransport;

/// A class's: the latest step its keys have begun to go to, and the latest they are on.
pub(crate) const REACHED: &str = "parameters.json";

#[derive(Default, Serialize, Deserialize)]
struct Reached {
    /// No key is drawn for an earlier step than this.
    step: u32,
    /// And none on an earlier step than this is used.
    #[serde(default)]
    made: u32,
}

fn back(what: &str) -> Error {
    Error::Release(format!(
        "{what} is on earlier encryption parameters than this device's keys have reached, and a device does not go back; nothing was fetched or made"
    ))
}

/// The release a device is moving to, its files fetched and held to the library's list.
pub(crate) struct Ahead {
    pub(crate) kept: Kept,
    pub(crate) whole: Chain,
    pub(crate) first: Option<Chain>,
}

/// What a renewal's note holds of the parameters it leaves, where it leaves any.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Onward {
    /// The parameters of the key it renews ([`Chain::secret_id`]).
    pub(crate) from: String,
    /// The model this device names, before whose name the release's files are kept.
    pub(crate) model: Option<String>,
    /// The release it goes to.
    pub(crate) kept: Kept,
}

/// Where one of the release's files is kept for a device that names `model`; with `next`,
/// where the ones of the release it is moving to wait for the switch.
pub(crate) fn file_of(model: Option<&str>, name: &str, next: bool) -> String {
    let own = match model {
        Some(model) => format!("{model}-{name}"),
        None => name.to_string(),
    };
    if next { format!("next-{own}") } else { own }
}

const FILES: [&str; 3] = [store::PARAMS, store::FIRST_PARAMS, store::CLIENT_MODEL];

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    async fn reached(&self, class: Class) -> Result<Reached, Error> {
        let kept = self.store.get(&store::of_class(class, REACHED)).await.map_err(Error::Store)?;
        let Some(kept) = kept else { return Ok(Reached::default()) };
        // One that cannot be read says nothing of how far the class had got, and a device
        // that guessed low could be taken back.
        serde_json::from_slice(&kept).map_err(|_| Error::Store("the note of which encryption parameters this device has reached cannot be read".into()))
    }

    /// The class goes on to this chain's step, or is on it: written before anything of the
    /// release takes its place and before a key is drawn for the chain. Refused, in the same
    /// step of the store, where the class has gone further meanwhile. `made` says that a key
    /// on it is in use now.
    pub(crate) async fn go_on_to(&mut self, class: Class, chain: &str, made: bool) -> Result<(), Error> {
        // (One that cannot be read is an error and not a beginning.)
        self.reached(class).await?;
        let step = step_of(chain).unwrap_or(0);
        let mut gone = Ok(());
        // (A store may call this more than once, each time with what it holds then.)
        let mut further = |kept: Option<&[u8]>| {
            gone = Ok(());
            let had = kept.and_then(|kept| serde_json::from_slice::<Reached>(kept).ok()).unwrap_or_default();
            if step < had.step {
                gone = Err(back("this release"));
                return serde_json::to_vec(&had).expect("plain data");
            }
            serde_json::to_vec(&Reached { step, made: if made { step } else { had.made } }).expect("plain data")
        };
        self.store.update(&store::of_class(class, REACHED), &mut further).await.map_err(Error::Store)?;
        gone
    }

    /// Whether the class has a key on later parameters than this chain's, and so uses none on
    /// these any more.
    pub(crate) async fn has_left(&self, class: Class, chain: &Chain) -> Result<bool, Error> {
        Ok(step_of(chain.id()).unwrap_or(0) < self.reached(class).await?.made)
    }

    /// Whether the class has gone on from the chain of this id to a later one.
    pub(crate) async fn has_left_id(&self, class: Class, chain: &str) -> Result<bool, Error> {
        Ok(step_of(chain).unwrap_or(0) < self.reached(class).await?.made)
    }

    /// A key on this chain may be used: the class has not gone on to a later one.
    pub(crate) async fn not_left(&self, class: Class, chain: &Chain) -> Result<(), Error> {
        match self.has_left(class, chain).await? {
            true => Err(Error::NotSetUp(
                "this model's release was kept from before this device's keys went on to later encryption parameters; run the set-up".into(),
            )),
            false => Ok(()),
        }
    }

    /// A release on earlier parameters than this class of the device's keys has reached is
    /// refused.
    pub(crate) async fn not_back(&self, class: Class, release: &Release) -> Result<(), Error> {
        match step_of(&release.params.sha256) {
            Some(step) if step < self.reached(class).await?.step => Err(back(&format!("the release {}", release.name))),
            _ => Ok(()),
        }
    }

    /// The release in service, if it is on later parameters than the ones this device's key
    /// is for.
    pub(crate) async fn later_release(&self, kept: &Kept) -> Result<Option<Release>, Error> {
        let release = match self.api.release_of(&kept.model_name()).ask(&self.transport).await {
            Ok(release) => release,
            Err(Error::NotFound) => return Ok(None),
            Err(other) => return Err(other),
        };
        self.judged(Some(&kept.model_name()), &release).await?;
        Ok((step_of(&release.params.sha256) > step_of(&kept.params_sha256)).then_some(release))
    }

    /// Whether the service has moved this device's model to later encryption parameters, in
    /// a sentence: a reason to renew its key ([`Core::renew`]) besides the ones the device's
    /// own count gives ([`Core::renewal_due`]). Asks the service once and changes nothing.
    ///
    /// Not for a release of Amber that is known to hold another encoder: a renewal does not go
    /// there ([`crate::newer`]).
    pub async fn moved_on(&self) -> Result<Option<String>, Error> {
        let kept = self.kept_release().await?;
        let Some(release) = self.later_release(&kept).await? else { return Ok(None) };
        Ok(match self.fetched_encoder(kept.class()?, &release).await? {
            Some(_) => None,
            None => Some(moved_on(&release.name)),
        })
    }

    /// The release to move to, with its files fetched beside the ones in use. `None` where
    /// there is none, or where the class has a key on its parameters already (another of its
    /// models moved first), which leaves nothing to renew: a set-up takes the files.
    pub(crate) async fn ahead(&mut self, class: Class, release: Release) -> Result<Option<Ahead>, Error> {
        let (kept, whole, first) = self.take_release(class, &release, &mut |_: Progress| {}).await?;
        match self.secret(class, &whole).await? {
            Some(_) => Ok(None),
            None => Ok(Some(Ahead { kept, whole, first })),
        }
    }

    /// The release a renewal's note says it goes to, from the files fetched for it.
    pub(crate) async fn ahead_as_noted(&self, onward: &Onward) -> Result<Ahead, Error> {
        let named = |name: &str| file_of(onward.model.as_deref(), name, true);
        let whole = self.chain_kept_as(&named(store::PARAMS), &onward.kept.params_sha256).await?;
        let first = match &onward.kept.first_params_sha256 {
            Some(id) => Some(self.chain_kept_as(&named(store::FIRST_PARAMS), id).await?),
            None => None,
        };
        Ok(Ahead { kept: onward.kept.clone(), whole, first })
    }

    /// A release's files, fetched beside the ones in use ([`Core::take_release`]), take their
    /// place, and the note of the release after them. Only the files the note names: what
    /// another fetch left there goes.
    pub(crate) async fn place_files(&mut self, model: Option<&str>, kept: &Kept) -> Result<(), Error> {
        let named = [Some(&kept.params_sha256), kept.first_params_sha256.as_ref(), Some(&kept.client_model_sha256)];
        for (name, hash) in FILES.into_iter().zip(named) {
            let next = file_of(model, name, true);
            if let Some(bytes) = self.store.get(&next).await.map_err(Error::Store)? {
                if hash.is_some_and(|hash| *hash == sha256(&bytes)) {
                    self.store.put(&file_of(model, name, false), &bytes).await.map_err(Error::Store)?;
                }
                self.store.remove(&next).await.map_err(Error::Store)?;
            }
        }
        if kept.first_params_sha256.is_none() {
            self.store.remove(&file_of(model, store::FIRST_PARAMS, false)).await.map_err(Error::Store)?;
        }
        let note = serde_json::to_vec(kept).expect("plain data");
        self.store.put(&file_of(model, store::RELEASE, false), &note).await.map_err(Error::Store)
    }

    /// The files fetched for a move that is given up.
    pub(crate) async fn forget_files(&mut self, onward: &Onward) -> Result<(), Error> {
        for name in FILES {
            self.store.remove(&file_of(onward.model.as_deref(), name, true)).await.map_err(Error::Store)?;
        }
        Ok(())
    }

    /// The key a class had on parameters it has left goes, and what was released under it.
    /// Its count stays and says that it is retired: a program that still holds the key ready
    /// asks the count before it seals anything, and finds that there.
    pub(crate) async fn let_go(&mut self, class: Class, parameters: &str) -> Result<(), Error> {
        let name = store::secret_name(class, parameters);
        if let Some(key) = self.store.get(&name).await.map_err(Error::Store)?.map(zeroize::Zeroizing::new) {
            let key = tally::key_id(&key);
            let (counted_as, _) = tally::of_key(&mut self.store, class, parameters, &key).await?;
            tally::replaced(&mut self.store, &counted_as).await?;
            if class == Class::Embeddings {
                self.store.remove(&store::released_name(parameters, &key)).await.map_err(Error::Store)?;
            }
            self.store.remove(&store::incomplete_name(class, parameters, &key)).await.map_err(Error::Store)?;
        }
        self.store.remove(&name).await.map_err(Error::Store)
    }
}

pub(crate) fn moved_on(release: &str) -> String {
    format!("the service has moved this kind of model to later encryption parameters ({release}), which need a key of their own: it is made on this device and its keys are sent")
}
