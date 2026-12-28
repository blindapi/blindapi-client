//! A device: an account on a service, a place to keep things, and the calls a developer
//! makes. First run, session, step, usage. Sending the keys is in [`crate::upload`], and
//! giving a text its label in [`crate::labels`].

use blindapi_crypto::chain::step_of;
use blindapi_crypto::{Chain, Secret};
use blindapi_page::Answer;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::api::{Api, Limits, Release, ReleaseFile, Session, Token, Usage};
use crate::wire::{Reason, Refusal};
use crate::api::PageState;
use crate::wire::TOO_LONG;
use crate::class::{Class, Work, MODELS};
use crate::error::Error;
use crate::bound::Asked;
use crate::gone;
use crate::logs;
use crate::model_files::{self, ModelFile};
use crate::onward::file_of;
use crate::newer::{goes_over, stays_with_its_encoder};
use crate::rotation::{Renewal, Renewed};
use crate::shown::{Doing, News, Shown};
use crate::parts::{hex, Lend};
use crate::upload::{Bundled, Upload};
use crate::step::{Keys, Sealed};
use crate::vectors::EncoderKeys;
use crate::store::{self, AsyncStore};
use crate::tally::{self, Retired, Tally};
use crate::task::{AsyncLook, Next, Seen, Step, Task};
use crate::transport::AsyncTransport;

/// How many times a session is asked for where the service says to ask again (`session_retry`).
const SESSION_TRIES: u32 = 3;

/// How many times a page is asked after before the device gives up on it.
const PAGE_ASKS: usize = 60;

/// The longest a device waits in one call for news, in seconds, whatever the service says of its
/// own.
const LONGEST_WAIT: f64 = 60.0;
/// When a device stops waiting for a session that neither gets ready nor ends, whatever the
/// service says of it: after an hour where there is a clock, after so many answers in a row that
/// say nothing new, and after so many answers in all.
const SESSION_SECONDS: f64 = 3600.0;
const SESSION_NO_NEWS: usize = 300;
const SESSION_ANSWERS: usize = 5000;
/// The longest the log says nothing of a session that is waited for, in seconds, where there is a
/// clock: somebody who watches sees that it goes on.
const SESSION_QUIET: f64 = 30.0;

/// Seconds from some moment on.
#[cfg(not(target_arch = "wasm32"))]
fn seconds() -> f64 {
    static BEGAN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    BEGAN.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}

/// What the first run is doing, for a progress line.
#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    /// The release in service, by name.
    Release(String),
    /// One of the release's two files is being fetched: its size in bytes.
    Fetching(&'static str, u64),
    /// A new secret key was made and kept. It never leaves the store.
    SecretMade,
    /// The account already has keys on the service, under this id, and the ones about to
    /// be sent will take their place: another device's, or this device's for an earlier
    /// release. A device has one set of keys at a time for a kind of model, beside other devices' of the account.
    Replaces(String),
    /// Keys made so far, of how many.
    MakingKeys { made: usize, of: usize },
    /// Bytes of the key bundle sent so far, of how many.
    Uploading { sent: u64, of: u64 },
    /// The service holds this device's keys for the release in service.
    Ready,
    /// The release offers its keys in two uploads and this device sends them in one: why
    /// the first file was not used. Nothing was made for that file.
    AtOnce(String),
    /// Bytes of the rest of the keys sent so far, of how many ([`Core::send_rest`]).
    Rest { sent: u64, of: u64 },
    /// The service holds every key the release asks for: the first part and the rest.
    Whole,
    /// The device's secret key for the model's class was retired ([`crate::tally`]) and is
    /// used for nothing more; why, for a person. A new key is made and its keys sent, which
    /// is what follows.
    KeyRetired(String),
}

/// A session a key change ended, and the one opened in its place.
struct Moved {
    from: String,
    to: String,
    /// The release that one is with.
    release: Option<String>,
    /// And the bundle, as its last answer said, where it says.
    bundle: Option<String>,
}

/// What the release was when its files were fetched.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Kept {
    pub(crate) name: String,
    /// The model without its number, as calls name it. A note from before releases said
    /// it has none, and the name gives it.
    #[serde(default)]
    pub(crate) model: String,
    pub(crate) params_sha256: String,
    pub(crate) client_model_sha256: String,
    pub(crate) ciphertext_bytes: Option<u64>,
    pub(crate) limits: Limits,
    /// The file whose keys this device sends first, when the release offers one and the
    /// device uses it ([`store::FIRST_PARAMS`]).
    #[serde(default)]
    pub(crate) first_params_sha256: Option<String>,
}

impl Kept {
    /// The class of secret key this release's model is in, by the library's own table.
    pub(crate) fn class(&self) -> Result<Class, Error> {
        Class::for_model(&self.model_name())
    }

    /// What this release's model does, by the same table.
    pub(crate) fn work(&self) -> Result<Work, Error> {
        let model = self.model_name();
        // (A model the table does not have is refused in the words for its class.)
        Work::of(&model).ok_or_else(|| Class::for_model(&model).err().unwrap_or_else(no_tagger))
    }

    pub(crate) fn model_name(&self) -> String {
        match self.model.as_str() {
            "" => self
                .name
                .rsplit_once('-')
                .map_or(self.name.as_str(), |(model, _)| model)
                .to_string(),
            model => model.to_string(),
        }
    }
}

/// The keys a device holds ready, by what its model does: a tagger's (a page's controls, a
/// text's words) or an encoder's (a text's vector). Which it is follows from the model's
/// work in the library's own table ([`Work`]), and each is handed only to the calls of its
/// kind, whatever other models share its secret key.
pub(crate) enum Ready {
    Tagger(Keys),
    Encoder(EncoderKeys),
}

pub(crate) struct Loaded {
    pub(crate) kept: Kept,
    keys: Ready,
    /// Where the count of what was sent under these keys' secret is kept
    /// ([`store::tally_name`]).
    pub(crate) counted_as: String,
    /// Which key these were made from ([`tally::key_id`]).
    pub(crate) key: String,
}

pub(crate) fn no_tagger() -> Error {
    Error::Unusable("this device's model gives a text its label (teach, classify); it reads no page and marks nothing in a text".into())
}

pub(crate) fn no_encoder() -> Error {
    Error::Unusable("this device's model reads a page or marks what it finds in a text; it gives no text a label".into())
}

impl Loaded {
    fn chain(&self) -> &Chain {
        match &self.keys {
            Ready::Tagger(keys) => keys.chain(),
            Ready::Encoder(keys) => keys.chain(),
        }
    }

    /// The keys for a step on a page or a text's windows, which an encoder's are not.
    pub(crate) fn tagger(&self) -> Result<&Keys, Error> {
        match &self.keys {
            Ready::Tagger(keys) => Ok(keys),
            Ready::Encoder(_) => Err(no_tagger()),
        }
    }

    /// The keys for a text's vector, which a tagger's are not.
    pub(crate) fn encoder(&self) -> Result<&EncoderKeys, Error> {
        match &self.keys {
            Ready::Encoder(keys) => Ok(keys),
            Ready::Tagger(_) => Err(no_encoder()),
        }
    }
}

pub struct Core<T: AsyncTransport, S: AsyncStore> {
    pub(crate) api: Api,
    pub(crate) transport: T,
    pub(crate) store: S,
    /// The model this device is for, when the caller named one.
    pub(crate) model: Option<String>,
    /// Send every key in one upload even where a release offers two.
    at_once: bool,
    /// What makes a bundle's parts beside this device ([`Core::with_part_maker`]).
    pub(crate) lend: Option<Lend>,
    pub(crate) loaded: Option<Loaded>,
    /// A session a key change ended, and the one opened in its place: calls that name the
    /// first go to the second.
    moved: Option<Moved>,
    /// The key the last request was for ([`tally::key_id`]).
    last_key: Option<String>,
    /// Who watches ([`crate::shown`]).
    pub(crate) shown: Option<Shown>,
    /// The time, where somebody has it ([`Core::with_clock`]).
    clock: Option<fn() -> f64>,
    /// When a refusal was last answered with keys to be sent, in seconds since 1970 ([`Core::mend`]),
    /// and the same while the set-up runs that sends them by itself.
    pub(crate) mended: Option<u64>,
    pub(crate) by_itself: Option<u64>,
    /// Somebody asked for the keys that are being sent ([`crate::gone`]).
    pub(crate) asked_for: bool,
    /// While a set-up runs a renewal: the renewal says each line itself, in its own words, and the
    /// set-up only passes them on ([`logs::said`]). With `why_told`, the set-up has said why already.
    pub(crate) quiet: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) why_told: bool,
    /// While a task in a shape is at work: which keys a session is with may not be asked of the service
    /// ([`crate::shape`]).
    pub(crate) shaped: bool,
    /// For the packages' own tests, in a build with the `test-only` feature alone: a bundle the current
    /// session's lookup takes for this device's own ([`Core::hold_bundle_for_tests`]).
    #[cfg(feature = "test-only")]
    pub(crate) held_for_tests: Option<String>,
}

/// A request on its way, for the log and for whoever watches: what it is called, what it is
/// for, and how many of its call's `of` parts are answered (`done`) and are with it (`out`).
pub(crate) struct Asking<'a> {
    pub(crate) what: &'a str,
    pub(crate) doing: Doing,
    pub(crate) done: usize,
    pub(crate) out: usize,
    pub(crate) of: usize,
}

/// Whether a device can do anything with this client model. A model whose vectors leave the
/// device releases none unless its file states what the release rule needs
/// ([`EncoderModel::release_rule`]): the reason is known from the file alone, so it is said
/// before a key is made or sent and before a machine is started, not at the first text.
pub(crate) fn of_use(class: Class, client_model: &ModelFile) -> Result<(), Error> {
    if class == Class::Embeddings {
        client_model.encoder()?.release_rule()?;
    }
    Ok(())
}

/// The name a count gives this key ([`tally::key_id`]).
pub(crate) fn id_of(secret: &Secret) -> String {
    tally::key_id(&Zeroizing::new(secret.to_bytes()))
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// `backend` is the service's address; `store` is where this device keeps its secret
    /// key and the rest (see [`crate::store`]).
    pub fn new(backend: &str, transport: T, store: S) -> Result<Core<T, S>, Error> {
        Ok(Core {
            api: Api::new(backend)?,
            transport,
            store,
            model: None,
            at_once: false,
            lend: None,
            loaded: None,
            moved: None,
            last_key: None,
            shown: None,
            #[cfg(not(target_arch = "wasm32"))]
            clock: Some(seconds),
            #[cfg(target_arch = "wasm32")]
            clock: None,
            mended: None,
            by_itself: None,
            asked_for: false,
            quiet: Default::default(),
            why_told: false,
            shaped: false,
            #[cfg(feature = "test-only")]
            held_for_tests: None,
        })
    }

    /// For the packages' own tests, in a build with the `test-only` feature alone (never one for a user):
    /// the calls about a session (opening, looking for the open one, following and ending it) take `bundle`
    /// for this device's own ready bundle of its class, with nothing set up or sent, so that a test's canned
    /// answers can name it. No page is sealed for it.
    #[cfg(feature = "test-only")]
    pub fn hold_bundle_for_tests(&mut self, bundle: &str) {
        self.held_for_tests = Some(bundle.to_string());
    }

    /// The same device with a clock: seconds since 1970, or from any other fixed moment on. A build
    /// for WebAssembly has none of its own, and without one it says nothing while a session's news
    /// stays the same, and gives up on a session by the number of answers alone.
    pub fn with_clock(mut self, clock: fn() -> f64) -> Core<T, S> {
        self.clock = Some(clock);
        self
    }

    pub(crate) fn time(&self) -> Option<f64> {
        self.clock.map(|clock| clock())
    }

    /// The same device, sending every key in one upload even where a release takes them
    /// in two. Without this a device that is offered a first file sends that file's keys,
    /// is ready, and sends the rest afterwards ([`Core::send_rest`]).
    pub fn keys_at_once(mut self) -> Core<T, S> {
        self.at_once = true;
        self
    }

    /// The same device, with something beside it to make a key bundle's parts: threads
    /// beside a web page, which would stand still if it made them itself. `lend` is asked once a
    /// bundle. What it lends is handed this device's secret key and the bundle's root
    /// ([`crate::parts::PartOrder`]), which nothing else outside the library ever is, so
    /// this is the one place that says who may have them. Without it the library makes the
    /// parts itself: on a thread of its own, and in a browser where it stands.
    pub fn with_part_maker(mut self, lend: Lend) -> Core<T, S> {
        self.lend = Some(lend);
        self
    }

    /// The same device for the model named, without its number (`tacet`): its set-up,
    /// its sessions and its pages are that model's. A device that names none is for the
    /// one model the service has in service, as it was before there were several.
    ///
    /// One store serves every model. A secret key is one for a class of model and a set of
    /// parameters, and a key bundle one for a class and a chain ([`Class`]): a second model
    /// of the first one's class on its chain is set up without making or sending a key, and
    /// a model of another class makes a key and sends a bundle of its own. The model's own
    /// two files are kept apart, by its name.
    pub fn for_model(mut self, model: &str) -> Core<T, S> {
        self.model = Some(model.to_string());
        self.loaded = None;
        self
    }

    /// Where one of the release's files is kept: under its usual name for a device that
    /// names no model, with the model's name before it otherwise.
    pub(crate) fn kept_as(&self, name: &str) -> String {
        file_of(self.model.as_deref(), name, false)
    }

    /// The model to ask the service for: the one named, else the one this device was set
    /// up for, else whichever is the only one in service.
    async fn wanted(&self) -> Result<Option<String>, Error> {
        if self.model.is_some() {
            return Ok(self.model.clone());
        }
        let noted = self.store.get(store::RELEASE).await.map_err(Error::Store)?;
        Ok(noted
            .and_then(|text| serde_json::from_slice::<Kept>(&text).ok())
            .map(|kept| kept.model_name()))
    }

    /// Tell this display what the device is doing ([`crate::shown`]), or none. It is the
    /// caller's to draw, and only while a call of theirs is running.
    pub fn show_on(&mut self, shown: Option<Shown>) {
        self.shown = shown;
    }

    pub(crate) fn news(&self, news: impl FnOnce() -> News) {
        if let Some(shown) = &self.shown {
            shown.hear(news());
        }
    }

    pub fn api(&self) -> &Api {
        &self.api
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    /// The store, for keeping something of the caller's own beside the device's things
    /// (an account's token, say). The names in [`crate::store`] are the device's.
    pub fn store_mut(&mut self) -> &mut S {
        &mut self.store
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    // The account.

    /// Use an account's token from an earlier sign-in.
    pub fn sign(&mut self, token: Token) {
        self.api.sign(token);
    }

    /// The token that signs this device's calls, for keeping it (with care) between runs.
    pub fn token(&self) -> Option<&Token> {
        self.api.token()
    }

    /// Ends a device's sign-in on the service's side. An API key is not ended so: other programs
    /// may use it, and it is revoked in the app. Then nothing is asked.
    pub async fn sign_out(&mut self) -> Result<(), Error> {
        if self.api.token().is_some_and(Token::is_api_key) {
            return Ok(());
        }
        self.api.sign_out().ask(&self.transport).await
    }

    // First run.

    /// Everything a device needs before its first step, and nothing if it is all there:
    /// fetch the release's `params.txt` and client model and check them against their
    /// hashes, make a secret key if the store has none for the chain, make the key bundle
    /// and send it in parts. Safe to call at every start: it asks the service which release
    /// is in service (one on other parameters than the last needs a new bundle, and one on the
    /// same parameters none: [`crate::newer`]), and an upload that was cut short carries on
    /// with the parts still missing.
    ///
    /// The service says which chain; it does not get to choose one. A release on a chain
    /// this library does not carry ([`blindapi_crypto::chain::PINS`]) is refused before a
    /// file is fetched or a key made, and each chain has a secret key of its own, so a new
    /// chain never gets keys made from an old chain's secret.
    ///
    /// A release may take its keys in two uploads. Then this sends the smaller first one, the keys of the release's first
    /// file, and returns: sessions and pages work from there. The rest is
    /// [`Core::send_rest`]'s, at any time afterwards and from any run of the program.
    /// Both files are held to the library's list, and to being a pair.
    ///
    /// Where the service has another encoder in Amber's place, this goes over to it, since
    /// somebody asked, and says so in a line at WARNING: earlier vectors cannot be compared
    /// with the ones made from then on ([`crate::newer`]).
    pub async fn set_up(&mut self, tell: impl FnMut(Progress)) -> Result<(), Error> {
        (self.by_itself, self.asked_for) = (None, true);
        let done = self.set_up_onto(true, tell).await;
        self.asked_for = false;
        done
    }

    /// The set-up a program runs by itself, where the service has moved the model on and
    /// refuses this device's keys (`bundle_outdated`), or no longer has them ([`Core::mend`]
    /// says when). The same, but that Amber stays with its
    /// encoder: where the service has only another one, that is the error, and it is for
    /// somebody to run [`Core::set_up`]. And that it is done a few times a month at the most
    /// ([`crate::gone`]).
    pub async fn set_up_by_itself(&mut self, tell: impl FnMut(Progress)) -> Result<(), Error> {
        (self.by_itself, self.asked_for) = (self.mended.take(), false);
        let done = self.set_up_onto(false, tell).await;
        self.by_itself = None;
        done
    }

    async fn set_up_onto(&mut self, any_encoder: bool, tell: impl FnMut(Progress)) -> Result<(), Error> {
        let mut tell = logs::said(tell, false, self.shown.clone(), Some(self.quiet.clone()));
        // Before anything is made or kept: keys are for an account.
        if !self.api.signed_in() {
            return Err(Error::NotSignedIn);
        }
        // Before the release's files take the place of the ones kept: a key from before keys
        // were named by their parameters goes under the name of the ones it was used for.
        let kept = self.store.get(&self.kept_as(store::PARAMS)).await;
        self.move_earlier_keys(kept.map_err(Error::Store)?).await?;
        let wanted = self.wanted().await?;
        // Before anything is asked: a model this library has no class for gets no key.
        if let Some(model) = &wanted {
            Class::for_model(model)?;
        }
        let release = match &wanted {
            Some(model) => self.api.release_of(model),
            None => self.api.release(),
        }
        .ask(&self.transport).await?;
        tell(Progress::Release(release.name.clone()));
        let class = self.judged(wanted.as_deref(), &release).await?;
        if let Some(what) = self.another_encoder(class, &release, &mut tell).await? {
            match any_encoder {
                true => goes_over(&what),
                false => return Err(stays_with_its_encoder(&what)),
            }
        }
        // Before anything kept is read: a switch half done may have moved some of it, and one
        // that the service made and nobody noted decides whose bundle it has.
        self.finish_switch(class).await?;
        self.settle_switch(class).await?;
        // The parameters this device's key was for, if the release is on later ones: the key
        // is then changed as a renewal changes it, so that the old one is let go where the new
        // one takes its place and not before.
        let mut left = None;
        if let Ok(kept) = self.kept_release().await {
            if step_of(&release.params.sha256) > step_of(&kept.params_sha256) {
                let chain = match self.kept_chain(store::PARAMS, &kept.params_sha256).await {
                    Ok(chain) => Some(chain),
                    // A note beside the files of another release, as a program that came late can
                    // leave it: it says nothing of a key, and this set-up writes it anew.
                    Err(Error::NotSetUp(_)) => None,
                    Err(other) => return Err(other),
                };
                let used = match &chain {
                    Some(chain) => self.secret(class, chain).await?.is_some(),
                    None => false,
                };
                if let Some(chain) = chain.filter(|_| used) {
                    // (Unless the class has gone on already, with another of its models or
                    // before the folder was put back: its key is there, and this one only goes.)
                    if !self.has_left(class, &chain).await? && self.renewed_by_set_up(any_encoder, false, &mut tell).await? == Renewed::Done {
                        return Ok(());
                    }
                    left = Some(chain);
                }
            }
        }
        let (kept, chain, first) = self.take_release(class, &release, &mut tell).await?;
        // The class goes to this release's parameters or is on them. Asked again here, and not
        // only where the release was judged: the server chose how long its files took, and
        // another program may have gone on to later ones meanwhile.
        self.go_on_to(class, chain.id(), left.is_some()).await?;
        // The key left behind goes before the note that says which it was is written over.
        if let Some(left) = left {
            self.let_go(class, left.secret_id()).await?;
        }
        self.place_files(self.model.clone().as_deref(), &kept).await?;
        self.loaded = None;

        // A key that was retired is used for nothing more, a new bundle included: a set-up
        // renews it, by the same steps as a request does.
        if let Some(secret) = self.secret(class, &chain).await? {
            let (_, tally) = tally::of_key(&mut self.store, class, chain.secret_id(), &id_of(&secret)).await?;
            if let Some(retired) = tally.retired {
                tell(Progress::KeyRetired(retired.words()));
                self.renewed_by_set_up(any_encoder, true, &mut tell).await?;
                return Ok(());
            }
        }
        let kept_secret = self.secret(class, &chain).await?;
        // A program signed with an API key whose folder is new: on a machine that is set up anew
        // each time (a container whose folder is not kept), every start sends all keys again.
        let anew = kept_secret.is_none() && self.api.token().is_some_and(Token::is_api_key);
        let secret = match kept_secret {
            Some(secret) => secret,
            None => {
                self.enough_room(0).await?;
                // A key of this class's own: from the system's randomness, never from
                // another class's key.
                let secret = Secret::fresh(chain.n);
                let key = id_of(&secret);
                // Its count first, so that nobody finds the key without one; and the count
                // from before each key had its own is marked, for a program that goes by it.
                let earlier = self.store.get(&store::tally_name(class, chain.secret_id())).await.map_err(Error::Store)?;
                let keys_before = Tally::read(earlier.as_deref()).next().keys_before;
                tally::begin(&mut self.store, &store::count_name(class, chain.secret_id(), &key), keys_before).await?;
                tally::mark_earlier(&mut self.store, class, chain.secret_id(), &key).await?;
                let mut bytes = secret.to_bytes();
                let kept = self
                    .store
                    .put_new(&store::secret_name(class, chain.secret_id()), &bytes).await;
                bytes.zeroize();
                kept.map_err(Error::Store)?;
                // And once more: a key drawn while the class went on is not left behind.
                if let Err(refused) = self.go_on_to(class, chain.id(), false).await {
                    self.let_go(class, chain.secret_id()).await?;
                    return Err(refused);
                }
                tell(Progress::SecretMade);
                secret
            }
        };
        let mut tell = |progress: Progress| {
            if anew && matches!(progress, Progress::Replaces(_)) {
                log::warn!(target: logs::SETUP, "This folder had no keys yet, so this device sends all of its keys again, and they replace the ones the account had. A program signed with an API key on a machine that starts anew each time (a container, a job) does this at every start: keep its folder ($BLINDAPI_HOME) on a disk that stays.");
            }
            tell(progress);
        };
        if let Bundled::Gone(why) = self.bundle(class, &release, &chain, first.as_ref(), &secret, &mut tell).await? {
            return self.set_up_after_gone(class, &chain, &secret, why, any_encoder, &mut tell).await;
        }
        self.put_away_former(class, chain.secret_id()).await?;
        tell(Progress::Ready);
        Ok(())
    }

    /// A renewal that a set-up runs, told as a set-up's progress. `why_told` where the set-up has said
    /// why already: each line is said once.
    pub(crate) async fn renewed_by_set_up(&mut self, any_encoder: bool, why_told: bool, tell: &mut impl FnMut(Progress)) -> Result<Renewed, Error> {
        let mut drawn = false;
        let sent = |renewal: Renewal| {
            if let Renewal::Upload(progress) = renewal {
                if !std::mem::replace(&mut drawn, true) {
                    tell(Progress::SecretMade);
                }
                tell(progress);
            }
        };
        let quiet = self.quiet.clone();
        quiet.store(true, std::sync::atomic::Ordering::Relaxed);
        self.why_told = why_told;
        let renewed = self.renew_onto(any_encoder, true, async |_| {}, sent).await;
        (quiet.store(false, std::sync::atomic::Ordering::Relaxed), self.why_told = false);
        let renewed = renewed?;
        if renewed == Renewed::Done {
            tell(Progress::Ready);
        }
        Ok(renewed)
    }

    /// Whether this device makes keys for this release at all, from what the library itself
    /// knows of the model and of the chain, before a file is fetched: the class of its key.
    pub(crate) async fn judged(&self, wanted: Option<&str>, release: &Release) -> Result<Class, Error> {
        // The class of secret key is the library's to say, from the model this device asked
        // for (or, for a device that names none, the one in service). The release is the
        // server's: it is held to the model asked for, and what it says of a class is its
        // own bookkeeping, taken for nothing and refused when it is not the library's.
        if wanted.is_some_and(|model| *model != release.model) {
            return Err(Error::Release(format!(
                "the release that came back, {}, is not the model that was asked for; nothing was fetched or made",
                release.name
            )));
        }
        let class = Class::for_model(&release.model)?;
        if release.class.as_ref().is_some_and(|stated| stated != class.name()) {
            return Err(Error::Release(format!(
                "the release {} says its keys are of the class `{}`, and this library has the model in `{class}`; nothing was fetched or made",
                release.name,
                release.class.as_deref().unwrap_or_default()
            )));
        }
        // The server names the chain, and is the party the keys are to keep out: only a
        // chain this library carries by its hash is one a key is made for.
        if !Chain::carries(&release.params.sha256) {
            return Err(Error::Release(format!(
                "the release {} is on a chain this version of the library makes no keys for ({}); nothing was fetched or made. A newer version of the library may carry it",
                release.name, release.params.sha256
            )));
        }
        // So is the client model file, which says how a text becomes what is sent.
        model_files::accepted(&release.name, &release.client_model.sha256)?;
        self.not_back(class, release).await?;
        Ok(class)
    }

    /// The files of a release that was judged fit, fetched and checked, and kept beside the
    /// ones in use until [`Core::place_files`] puts them in their place. A file that is in
    /// use already is not fetched again.
    pub(crate) async fn take_release(
        &mut self,
        class: Class,
        release: &Release,
        tell: &mut impl FnMut(Progress),
    ) -> Result<(Kept, Chain, Option<Chain>), Error> {
        // Before the first of them is fetched.
        let mut files = 0;
        let first = release.first.as_ref().filter(|_| !self.at_once).map(|first| (store::FIRST_PARAMS, &first.params));
        for (name, file) in [(store::PARAMS, &release.params), (store::CLIENT_MODEL, &release.client_model)].into_iter().chain(first) {
            files += if self.there_already(name, file).await?.is_some() { 0 } else { file.size };
        }
        if files > 0 {
            self.enough_room(files).await?;
        }
        let params = self.release_file(store::PARAMS, "params.txt", &release.params, tell).await?;
        // The hash is taken from the file itself here, whatever the release said of it.
        let params = String::from_utf8(params)
            .map_err(|_| Error::Release("params.txt is not text".into()))?;
        let chain = Chain::pinned(&params).map_err(Error::Release)?;
        // Before the note of the release is written over: a key from before keys belonged to
        // a class goes to the one class this device's notes say it was used for.
        self.move_keys_from_before_classes(&chain).await?;
        let first = self.first_of(release, &chain, tell).await?;
        let model = self.release_file(store::CLIENT_MODEL, "the client model", &release.client_model, tell).await?;
        let model = ModelFile::of(&release.name, model)?;
        // Before a key is made: a model that could do nothing here gets none.
        of_use(class, &model)?;
        let kept = Kept {
            name: release.name.clone(),
            model: release.model.clone(),
            params_sha256: release.params.sha256.clone(),
            client_model_sha256: release.client_model.sha256.clone(),
            ciphertext_bytes: release.ciphertext_bytes,
            limits: release.limits.clone(),
            first_params_sha256: first.as_ref().map(|first| first.id().to_string()),
        };
        Ok((kept, chain, first))
    }

    /// The file whose keys this device sends first, if the release offers one and it is
    /// one to make keys for: on the library's list, by the hash taken from the file
    /// itself, and the release's own file but for a shorter list of keys
    /// ([`Chain::has_first`]). Anything else is not used, and the keys go in one upload
    /// for the release's own file, which stands by itself; `tell` hears why.
    async fn first_of(
        &mut self,
        release: &Release,
        whole: &Chain,
        tell: &mut impl FnMut(Progress),
    ) -> Result<Option<Chain>, Error> {
        let name = file_of(self.model.as_deref(), store::FIRST_PARAMS, true);
        let offered = release.first.as_ref().filter(|_| !self.at_once);
        let Some(offered) = offered else {
            return self.first_unused(&name, None, tell).await;
        };
        if offered.chain != offered.params.sha256 || !Chain::carries(&offered.params.sha256) {
            let why = format!(
                "the release's first file is on a chain this version of the library makes no keys for ({})",
                offered.params.sha256
            );
            return self.first_unused(&name, Some(why), tell).await;
        }
        let text = self.release_file(store::FIRST_PARAMS, "the first params.txt", &offered.params, tell).await?;
        let read = String::from_utf8(text)
            .map_err(|_| "the first params.txt is not text".to_string())
            .and_then(|text| Chain::pinned(&text))
            .and_then(|first| whole.has_first(&first).map(|()| first));
        match read {
            Ok(first) => Ok(Some(first)),
            Err(why) => self.first_unused(&name, Some(why), tell).await,
        }
    }

    /// The release's first file is not used: `tell` hears why, when there is a why, and
    /// what was fetched of one goes. (One in use before goes when the release's files take
    /// their place.)
    async fn first_unused(
        &mut self,
        name: &str,
        why: Option<String>,
        tell: &mut impl FnMut(Progress),
    ) -> Result<Option<Chain>, Error> {
        if let Some(why) = why {
            tell(Progress::AtOnce(why));
        }
        self.store.remove(name).await.map_err(Error::Store)?;
        Ok(None)
    }

    /// The store's copy of one of the release's files, in use or fetched before, if it is the one
    /// the release names: by its hash, and not by its size.
    async fn there_already(&self, name: &str, file: &ReleaseFile) -> Result<Option<Vec<u8>>, Error> {
        for next in [false, true] {
            let kept = file_of(self.model.as_deref(), name, next);
            if self.store.size(&kept).await.map_err(Error::Store)? != Some(file.size) {
                continue;
            }
            if let Some(have) = self.store.get(&kept).await.map_err(Error::Store)?.filter(|have| sha256(have) == file.sha256) {
                return Ok(Some(have));
            }
        }
        Ok(None)
    }

    /// One of the release's files: the store's copy if it is the one the release names, in
    /// use or fetched before, else fetched, checked and kept beside the one in use.
    pub(crate) async fn release_file(
        &mut self,
        name: &str,
        what: &'static str,
        file: &ReleaseFile,
        tell: &mut impl FnMut(Progress),
    ) -> Result<Vec<u8>, Error> {
        if let Some(have) = self.there_already(name, file).await? {
            return Ok(have);
        }
        let next = file_of(self.model.as_deref(), name, true);
        tell(Progress::Fetching(what, file.size));
        let bytes = self.api.fetch(&file.download)?.ask(&self.transport).await?;
        if bytes.len() as u64 != file.size || sha256(&bytes) != file.sha256 {
            return Err(Error::Release(format!(
                "{what} that arrived is not the file the release names; nothing was kept"
            )));
        }
        self.store.put(&next, &bytes).await.map_err(Error::Store)?;
        Ok(bytes)
    }

    /// The secret key of this class for this chain's parameters, if the device has one. A
    /// key is kept by the name of its class and its parameters ([`Chain::secret_id`]) and
    /// read for no others.
    pub(crate) async fn secret(&self, class: Class, chain: &Chain) -> Result<Option<Secret>, Error> {
        let name = store::secret_name(class, chain.secret_id());
        let Some(mut bytes) = self.store.get(&name).await.map_err(Error::Store)? else {
            return Ok(None);
        };
        let secret = Secret::from_bytes(&bytes, chain.n);
        bytes.zeroize();
        secret.map(Some).map_err(|_| {
            Error::Store("what is kept as the secret key is not one; it was left as it is".into())
        })
    }

    /// A device set up before a key belonged to its parameters has one key under its ring's
    /// name ([`store::secret_name_by_ring`]). It is moved, once, to the name of the
    /// parameters of the one chain the device knows it made keys for with it: the chain of
    /// the `params.txt` it still keeps (`kept`), if that is the file its own note of an
    /// upload names ([`store::UPLOAD`], which this device wrote when it registered those
    /// keys). The key then goes on serving those parameters and no others. With no such
    /// note, or a kept file that is not the one the note names, nothing says what the old
    /// key was used for: it is left where it is and never read.
    ///
    /// The kept file is read within the hard bounds and not against the library's list: it
    /// is the device's own file from before there was a list, and all that is taken from it
    /// is the name its key goes under. A key is used only on a chain the list has. The name
    /// it goes under here is the one from before keys belonged to a class;
    /// [`Core::move_keys_from_before_classes`] takes it on from there.
    async fn move_earlier_keys(&mut self, kept: Option<Vec<u8>>) -> Result<(), Error> {
        let noted = self.store.get(store::UPLOAD).await.map_err(Error::Store)?;
        let Some(upload) = noted.and_then(|text| serde_json::from_slice::<Upload>(&text).ok())
        else {
            return Ok(());
        };
        let Some(chain) = kept
            .filter(|bytes| sha256(bytes) == upload.params_sha256)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| Chain::parse(&text).ok())
        else {
            return Ok(());
        };
        let (earlier, name) = (
            store::secret_name_by_ring(chain.n),
            store::secret_name_before_classes(chain.secret_id()),
        );
        self.move_a_key(&earlier, &name, chain.n).await.map(|_| ())
    }

    /// A key under `earlier` goes under `name`, if one is there and nothing is under
    /// `name`: under the new name first, then gone from the old one, never in neither. Only
    /// a key is moved. Whether one was.
    async fn move_a_key(&mut self, earlier: &str, name: &str, n: usize) -> Result<bool, Error> {
        let from = self.store.size(earlier).await.map_err(Error::Store)?;
        if from.is_none() || self.store.size(name).await.map_err(Error::Store)?.is_some() {
            return Ok(false);
        }
        let Some(mut bytes) = self.store.get(earlier).await.map_err(Error::Store)? else {
            return Ok(false);
        };
        let moved = match Secret::from_bytes(&bytes, n) {
            Ok(_) => Some(self.store.put_new(name, &bytes).await),
            Err(_) => None,
        };
        bytes.zeroize();
        let Some(moved) = moved else {
            return Ok(false);
        };
        moved.map_err(Error::Store)?;
        self.store.remove(earlier).await.map_err(Error::Store)?;
        Ok(true)
    }

    /// The one class a device from before keys belonged to a class used its key for, as far
    /// as its own notes say: `actions` if it was ever set up for Scribe, and otherwise the
    /// class of the one model it was set up for. `None` when its
    /// notes name models of several classes and Scribe is not among them, or name none: then
    /// nothing says whose the key was.
    async fn class_before_classes(&self) -> Result<Option<Class>, Error> {
        let mut classes = Vec::new();
        // A device that named no model kept its release's note under the plain name.
        let mut names = vec![store::RELEASE.to_string()];
        names.extend(MODELS.iter().map(|(model, ..)| format!("{model}-{}", store::RELEASE)));
        for name in names {
            let noted = self.store.get(&name).await.map_err(Error::Store)?;
            classes.extend(
                noted
                    .and_then(|text| serde_json::from_slice::<Kept>(&text).ok())
                    .and_then(|kept| kept.class().ok()),
            );
        }
        classes.sort_unstable();
        classes.dedup();
        Ok(match classes[..] {
            [only] => Some(only),
            _ if classes.contains(&Class::Actions) => Some(Class::Actions),
            _ => None,
        })
    }

    /// A device set up before a key belonged to a class has one key for a set of
    /// parameters ([`store::secret_name_before_classes`]), with the notes and roots of its
    /// one bundle under their plain names. They are moved, once, to the one class
    /// [`Core::class_before_classes`] finds, whichever model this device is for: the key
    /// goes on serving that class with the bundle it sent, and every other class makes a
    /// key of its own. With no class to give it to, the key is left where it is and never
    /// read.
    async fn move_keys_from_before_classes(&mut self, chain: &Chain) -> Result<(), Error> {
        let earlier = store::secret_name_before_classes(chain.secret_id());
        if self.store.size(&earlier).await.map_err(Error::Store)?.is_none() {
            return Ok(());
        }
        let Some(class) = self.class_before_classes().await? else {
            return Ok(());
        };
        let name = store::secret_name(class, chain.secret_id());
        if !self.move_a_key(&earlier, &name, chain.n).await? {
            return Ok(());
        }
        // The bundle that key made, and what is left of sending it: the same class's. The
        // roots are as secret as the key and are moved as it was.
        for plain in [store::ROOT, store::REST_ROOT, store::UPLOAD, store::REST] {
            let moved = store::of_class(class, plain);
            let Some(mut bytes) = self.store.get(plain).await.map_err(Error::Store)? else {
                continue;
            };
            let kept = match self.store.size(&moved).await.map_err(Error::Store)? {
                None => self.store.put(&moved, &bytes).await,
                Some(_) => Ok(()),
            };
            bytes.zeroize();
            kept.map_err(Error::Store)?;
            self.store.remove(plain).await.map_err(Error::Store)?;
        }
        Ok(())
    }

    /// The release the set-up kept a note of.
    pub(crate) async fn kept_release(&self) -> Result<Kept, Error> {
        let kept = self.kept(&self.kept_as(store::RELEASE)).await?;
        serde_json::from_slice(&kept).map_err(|_| Error::NotSetUp("a readable note of the release is not there; run the set-up".into()))
    }

    /// One of the things the set-up kept, or the error that says to run it.
    pub(crate) async fn kept(&self, name: &str) -> Result<Vec<u8>, Error> {
        let kept = self.store.get(name).await.map_err(Error::Store)?;
        kept.ok_or_else(|| Error::NotSetUp(format!("{name} is not there; run the set-up")))
    }

    /// Read what [`Core::set_up`] kept, with no call to the service. A step does this
    /// by itself the first time.
    pub async fn load(&mut self) -> Result<(), Error> {
        if self.loaded.is_some() {
            return Ok(());
        }
        let missing = |what: &str| Error::NotSetUp(format!("{what} is not there; run the set-up"));
        let kept = self.kept_release().await?;
        // The class is the library's to say, from the model the note names; a device that
        // names its model is held to it.
        let class = kept.class()?;
        let work = kept.work()?;
        if let Some(model) = &self.model {
            Class::for_model(model)?.only(class, "this device's model")?;
            if Work::of(model) != Some(work) {
                return Err(Error::NotSetUp(format!("the note of the release is {}'s, and this device is for {model}; run the set-up", kept.name)));
            }
        }
        // A renewal whose switch was cut off between the server and this store is finished
        // here before anything is read: until it is, the store holds the key that was
        // renewed, and perhaps the files of the release it was for.
        if self.finish_switch(class).await? {
            return Box::pin(self.load()).await;
        }
        let params = self.kept(&self.kept_as(store::PARAMS)).await?;
        self.move_earlier_keys(Some(params.clone())).await?;
        let params = String::from_utf8(params).map_err(|_| missing("a readable params.txt"))?;
        // What the store holds is held to the same list as what the service names: a
        // file put there by an earlier version of the library, or by anything else, is
        // no more a chain than one the service hands out.
        let chain = Chain::pinned(&params).map_err(Error::Unusable)?;
        self.move_keys_from_before_classes(&chain).await?;
        let model = self.client_model(&kept).await?;
        of_use(class, &model)?;
        self.not_left(class, &chain).await?;
        let secret = self
            .secret(class, &chain).await?
            .ok_or_else(|| missing("the secret key for the release's chain and class"))?;
        let key = id_of(&secret);
        // A retired key seals nothing more: not loaded, so nothing reaches a page.
        let (counted_as, tally) = tally::of_key(&mut self.store, class, chain.secret_id(), &key).await?;
        if let Some(retired) = tally.retired {
            return Err(Error::KeyRetired(retired.words()));
        }
        // An encoder's file for the models that are one, a tagger's for the others: each
        // reader refuses the other's file, whatever the release called it.
        let keys = match work.by_encoder() {
            true => Ready::Encoder(EncoderKeys::on(class, chain, &model, &secret)?),
            false => Ready::Tagger(Keys::on(class, chain, &model, &secret)?),
        };
        self.loaded = Some(Loaded {
            kept,
            keys,
            counted_as,
            key,
        });
        Ok(())
    }

    /// The device's keys ready for a request, as they are in the store now, and a session
    /// for it. Every request begins here.
    ///
    /// A program may hold keys ready for a long time while another renews the key beside
    /// it. So the key's count is asked first whether it is still to be used, and keys that
    /// were renewed or retired are dropped and taken from the store again. (A renewal between
    /// this and the page is caught where the page is counted, [`tally::page`].)
    ///
    /// A key that was retired is renewed here, before the request ([`crate::rotation`]).
    /// That is a new bundle on its way, so this one request takes as long as a first run
    /// does; the log says so. If the renewal does not go through, the caller hears why, the
    /// old key stays unused, and the next request tries again from where it got to.
    ///
    /// A key change ends the sessions that were with the old key's bundle. The caller goes
    /// on using the session it has: this opens the one that takes its place, and what is
    /// sent goes to that ([`Core::session_now`]).
    pub(crate) async fn current(&mut self, session: &Session) -> Result<(), Error> {
        if let Some(loaded) = &self.loaded {
            // And the key itself, whether it is still the one the store has: one that was put in
            // its place by anything but a renewal (a set-up by an earlier version of the
            // library, which knows no counts of single keys) retired no count.
            let (class, chain) = (loaded.kept.class()?, loaded.chain().secret_id());
            let there = self.store.get(&store::secret_name(class, chain)).await.map_err(Error::Store)?.map(Zeroizing::new);
            let gone = there.is_none_or(|there| tally::key_id(&there) != loaded.key);
            if gone || tally::kept(&self.store, &loaded.counted_as).await?.retired.is_some() {
                self.loaded = None;
            }
        }
        let mut changed = false;
        match self.load().await {
            Err(Error::KeyRetired(why)) => {
                self.renew(true, async |_| {}, |_| {}).await.map_err(|failed| match failed {
                    // Not for now, but until somebody decides.
                    Error::Release(why) => Error::Release(why),
                    failed => Error::KeyRetired(format!("{why}. It could not be renewed just now: {failed}")),
                })?;
                self.load().await?;
                changed = true;
            }
            other => other?,
        }
        // Where a switch was asked for and nobody noted the answer, which key the service's
        // bundle is of is settled first.
        let class = self.loaded.as_ref().expect("just loaded").kept.class()?;
        self.settle_switch(class).await?;
        self.load().await?;
        if self.last_key.is_none() {
            let parameters = self.loaded.as_ref().expect("just loaded").chain().secret_id().to_string();
            self.put_away_former(class, &parameters).await?;
        }
        let key = self.loaded.as_ref().expect("just loaded").key.clone();
        changed |= self.last_key.as_ref().is_some_and(|last| *last != key);
        // Or the session is on keys this device has renewed since, beside this object and before its first
        // request ([`crate::bound`]).
        changed |= self.whose(&self.effective(session)).await?.is_some_and(|whose| !whose.now);
        if changed {
            let next = self.session_after(true, |_| {}).await?;
            self.moved = Some(Moved { from: session.id.clone(), to: next.id, release: next.release, bundle: next.bundle });
        }
        self.last_key = Some(key);
        // And the files are the ones of the release that serves it.
        let served = match &self.moved {
            Some(moved) if moved.from == session.id => moved.release.clone(),
            _ => session.release.clone(),
        };
        self.on_release_of(served.as_deref()).await?;
        // Last, before anything is counted or sealed: the session it goes to is with the bundle of the
        // key now in use, whichever session the caller has and however it came by it, and the one the
        // library opened in its place as its last answer named it ([`crate::gone`]).
        let effective = self.effective(session);
        let loaded = self.loaded.as_ref().expect("just loaded");
        let (class, key) = (loaded.kept.class()?, loaded.key.clone());
        self.session_is_ours(class, &key, &effective).await
    }

    /// The session that stands for `session` now, as its last answer named its keys: its own, or the one
    /// the library opened in its place when a key change ended it.
    pub(crate) fn effective(&self, session: &Session) -> Session {
        let mut effective = session.clone();
        if let Some(moved) = self.moved.as_ref().filter(|moved| moved.from == session.id) {
            (effective.id, effective.bundle) = (moved.to.clone(), moved.bundle.clone());
        }
        effective
    }

    /// The id of the session that stands for `session` now: its own, or that of the one the
    /// library opened in its place when a key change ended it. A caller goes on naming the
    /// session it has in every call, [`Core::end`] included; this is for one that keeps
    /// account of what is open.
    pub fn session_now<'a>(&'a self, session: &'a Session) -> &'a str {
        match &self.moved {
            Some(moved) if moved.from == session.id => &moved.to,
            _ => &session.id,
        }
    }

    /// After a request of this device's failed on the service's side: whether that was while
    /// its key was being changed, so that the request is to be sent once more, under the new
    /// key and with the session that goes with it. The keys are then ready as
    /// [`Core::current`] leaves them.
    ///
    /// At a switch the service ends the sessions of the old bundle, with whatever was on its
    /// way in them. What decides is this device's own store and nothing the service says of
    /// why: that the switch was asked for ([`crate::rotation`] notes it before it asks), or
    /// that another key has the place of the one it was sent under. No reply is involved, so sending again says
    /// nothing of a decryption; the request is counted again like any other, and a caller
    /// sends it at most once more. A request whose answer was lost on the way
    /// ([`Error::Unreachable`]) is not one of these.
    pub(crate) async fn changed_meanwhile(&mut self, failed: &Error, session: &Session) -> Result<bool, Error> {
        if !matches!(failed, Error::Refused(_) | Error::Server(_) | Error::NotFound) {
            return Ok(false);
        }
        let Some(loaded) = &self.loaded else {
            return Ok(false);
        };
        let (class, key, counted_as) = (loaded.kept.class()?, loaded.key.clone(), loaded.counted_as.clone());
        let model = loaded.kept.client_model_sha256.clone();
        // Asked for by a program that is still waiting for the answer, or that was stopped:
        // asking again is harmless, and the switch is then finished here.
        if self.switch_asked_for(class, &key).await? && self.renew(true, async |_| {}, |_| {}).await.is_err() {
            return Ok(false);
        }
        self.finish_switch(class).await?;
        if tally::kept(&self.store, &counted_as).await?.retired != Some(Retired::Replaced) {
            return Ok(false);
        }
        self.current(session).await?;
        // What was read for one model is not sent to another.
        Ok(self.loaded.as_ref().is_some_and(|loaded| loaded.kept.client_model_sha256 == model))
    }

    /// The name of the release this device is set up for.
    pub async fn release(&mut self) -> Result<&str, Error> {
        self.load().await?;
        Ok(&self.loaded.as_ref().expect("just loaded").kept.name)
    }

    fn wait_seconds(&self) -> f64 {
        self.loaded
            .as_ref()
            .map_or(25.0, |l| l.kept.limits.wait_seconds.clamp(1.0, LONGEST_WAIT))
    }

    // Sessions.

    /// Ask for a session and follow it until pages can be sent. `tell` hears of every
    /// change on the way ([`Session::describe`] words one for a person): waiting,
    /// starting, ready. A session that ends or fails on the way is [`Error::Server`], or
    /// [`Error::Capacity`] where the service was short of capacity; asking again is allowed. It
    /// waits for an hour at the most (where there is no clock, [`Core::with_clock`], for so many answers),
    /// and then ends the session; a caller with less patience
    /// uses [`Core::open_session`] and [`Core::follow`] and stops when it likes.
    pub async fn session(&self, tell: impl FnMut(&Session)) -> Result<Session, Error> {
        self.session_after(false, tell).await
    }

    /// The same; `switching` for the one that takes the place of a session a key change ended,
    /// whose wait is worded as what it is.
    async fn session_after(&self, switching: bool, mut tell: impl FnMut(&Session)) -> Result<Session, Error> {
        let mut session = self.open_session().await?;
        // What every later answer is held to ([`crate::bound`]): the device's own bundle, and this session.
        let (class, own) = self.session_bundle().await?.ok_or_else(gone::not_ours)?;
        // Whether the request made it, kept for the whole wait: later answers don't say.
        let (made, created) = (session.id.clone(), session.created);
        let now = || self.clock.map(|clock| clock());
        let since = |then: Option<f64>| Some((now()? - then?).max(0.0));
        let began = now();
        // What the wait for a machine is, is said once: with the first news that a machine
        // is being started.
        let mut explained = false;
        let (mut said, mut said_at) = (String::new(), began);
        // The shortest time that was said to be left.
        let mut least = f64::INFINITY;
        let (mut answers, mut no_news) = (0, 0);
        loop {
            session.switching = switching;
            session.explain_wait = !explained && session.cold_start().is_some();
            explained |= session.explain_wait;
            if let Some(seconds) = session.estimate {
                session.slower = seconds > least;
                least = least.min(seconds);
            }
            // A record for each line: a log puts its prefix before a record, not a line. And none
            // that reads as the last did.
            let mut changed = false;
            for line in session.describe().lines() {
                if line != said {
                    log::info!(target: logs::SESSION, "{line}");
                    (said, said_at, changed) = (line.to_string(), now(), true);
                }
            }
            let waits = !session.is_ready() && !session.is_over();
            if let Some(waited) = since(began).filter(|_| waits && since(said_at).is_some_and(|quiet| quiet >= SESSION_QUIET)) {
                log::info!(target: logs::SESSION, "{}", session.still(waited));
                said_at = now();
            }
            self.news(|| News::Session(Box::new(session.clone())));
            // (An answer that brings no news of the service's may still say another time.)
            if changed || no_news == 0 {
                tell(&session);
            }
            if session.is_ready() {
                return Ok(session);
            }
            if session.is_over() {
                return Err(match session.reason {
                    Some(Reason::Capacity) => Error::Capacity(session.why_over()),
                    // The same as where the service refuses the session for it: the caller
                    // sends new keys ([`Core::mend`]).
                    Some(Reason::KeysExpired) => Error::Refused(Refusal { code: "bundle_expired".into(), detail: session.why_over() }),
                    _ => Error::Server(session.why_over()),
                });
            }
            if since(began).is_some_and(|waited| waited >= SESSION_SECONDS) || no_news >= SESSION_NO_NEWS || answers >= SESSION_ANSWERS {
                // (Whether or not the service takes this, nothing more is asked of it.) Only one this request
                // made: one that was open already may be another caller's, who is waiting for it too.
                if created {
                    let _ = self.api.end_session(&made).ask(&self.transport).await;
                }
                return Err(Error::Server(TOO_LONG.into()));
            }
            // No longer than until something is to be said again.
            let longest = self.wait_seconds();
            let wait = since(said_at).map_or(longest, |quiet| (SESSION_QUIET - quiet).ceil().clamp(1.0, longest));
            let id = self.session_now(&session).to_string();
            let asked = match self.api.session(&id, wait, Some(session.revision)).ask(&self.transport).await {
                Ok(next) => self.bound(class, &own, Asked::Id(&id), next).await,
                Err(failed) => Err(failed),
            };
            let next = match asked {
                Ok(next) => next,
                Err(failed) => {
                    // One this request made is ended: nobody else knows of it. The error is the one told.
                    if created {
                        let _ = self.api.end_session(&made).ask(&self.transport).await;
                    }
                    return Err(failed);
                }
            };
            answers += 1;
            no_news = if next.revision == session.revision { no_news + 1 } else { 0 };
            session = next;
        }
    }

    /// The open session on this device's keys, if there is one. None where this device has no bundle of
    /// its own for its model's class (not set up for it, or its keys are gone): the account's session is
    /// then another device's, never this one's to use or end. A session the service names on another
    /// bundle, or on none, is none either. Asks for nothing: no session is made and no machine started.
    pub async fn current_session(&self) -> Result<Option<Session>, Error> {
        let Some((class, own)) = self.session_bundle().await? else { return Ok(None) };
        self.open_on(class, &own).await
    }

    /// A session asked for, with the model and the bundle where they are named. Where keys or sessions
    /// changed at that very moment the service says to ask again (`session_retry`): asked so up to
    /// [`SESSION_TRIES`] times in all, and the last refusal is the caller's.
    async fn ask_session(&self, model: Option<&str>, bundle: Option<&str>) -> Result<Session, Error> {
        let mut tries = 1;
        loop {
            match self.api.open_session_for(model, bundle).ask(&self.transport).await {
                Err(Error::Refused(refusal)) if refusal.is("session_retry") && tries < SESSION_TRIES => tries += 1,
                answered => return answered,
            }
        }
    }

    /// A new session with this device's model on this device's own keys, or its open one with it, as
    /// it is now. A device has one session at a time for each class of model: while one with another model
    /// of the class is open this is refused (`session_open`), and that one is to be ended first. The answer is taken only
    /// where it names this device's own bundle ([`crate::bound`]); a device with no bundle of its own
    /// asks for none: [`Error::NotSetUp`] where it was never set up, and [`gone::NOT_OURS`] where
    /// nothing says which keys on the service are those of the key it holds, which [`Core::mend`] settles.
    pub async fn open_session(&self) -> Result<Session, Error> {
        if !self.api.signed_in() {
            return Err(Error::NotSignedIn);
        }
        // Before a machine is started: a device set up for a model that can do nothing
        // here (set up by an earlier version, or by a file that has since changed).
        // One that is set up has its release's files, readable, or it is the error before a machine starts.
        // (A device never set up has no keys for a session to be with, and opens none: below.)
        let kept = match self.store.get(&self.kept_as(store::RELEASE)).await.map_err(Error::Store)? {
            Some(_) => Some(self.kept_release().await?),
            None => None,
        };
        let class = match &kept {
            Some(kept) => Some(kept.class()?),
            None => None,
        };
        if let Some(kept) = &kept {
            let model = self.kept_as(store::CLIENT_MODEL);
            if class == Some(Class::Embeddings) {
                of_use(Class::Embeddings, &ModelFile::of(&kept.name, self.kept(&model).await?)?)?;
            } else if self.store.size(&model).await.map_err(Error::Store)?.is_none() {
                return Err(Error::NotSetUp(format!("{model} is not there; run the set-up")));
            }
        }
        // The keys this device computes with are named, and the session is one this device acts on, or
        // none ([`crate::bound`]): a device with no bundle of its own opens none.
        let Some((_, own)) = self.session_bundle().await? else {
            let Some(class) = class else {
                return Err(Error::NotSetUp("it has no keys for a session to be with; run the set-up".into()));
            };
            // (A folder put back to parameters the device has left is said as that.)
            let (_, _, chain, _) = self.set_up_as().await?;
            self.not_left(class, &chain).await?;
            // Set up, and nothing says which bundle is the bundle of the key in the store: a note of an
            // earlier version, an upload or a renewal that was cut short, a key put there since. Its
            // keys are settled first ([`Core::mend`], which a caller runs for this refusal), as where
            // the account holds another device's.
            return Err(gone::not_ours());
        };
        let wanted = self.wanted().await?;
        let session = self.ask_session(wanted.as_deref(), Some(&own)).await?;
        let created = (session.created, session.id.clone());
        match self.bound(class, &own, Asked::Any, session).await {
            Ok(session) => Ok(session),
            Err(failed) => {
                // One that this request made is ended, whatever went wrong after: nobody else knows of it.
                // One that was open already may be another program's.
                if created.0 {
                    let _ = self.api.end_session(&created.1).ask(&self.transport).await;
                }
                Err(failed)
            }
        }
    }

    /// Wait once for news of a session: the answer comes when it has changed, or after
    /// the service's longest wait with the session as it was. Any session of this device's, whichever kind
    /// of model it is with and whichever object opened it ([`crate::bound`]). The answer is that session's, or
    /// it is the error and no session: an answer about another session is never handed on in its place. One
    /// that has ended is told as over. Where its key was renewed since, the answer is the session this device
    /// has open on the next one, which stands for it from then on.
    pub async fn follow(&self, session: &Session) -> Result<Session, Error> {
        if session.is_over() && session.bundle.is_none() {
            return Ok(session.clone());
        }
        let whose = self.whose(session).await?.ok_or_else(gone::not_ours)?;
        if !whose.now {
            if let Some(next) = self.in_its_place(&whose).await? {
                return Ok(next);
            }
        }
        let next = self.api.session(&session.id, self.wait_seconds(), Some(session.revision)).ask(&self.transport).await?;
        self.bound(whose.class, whose.own.as_deref().unwrap_or_default(), Asked::Id(&session.id), next).await
    }

    /// End a session: any of this device's, whichever kind of model it is with and whichever object opened
    /// it ([`crate::bound`]). Another device's is refused ([`gone::NOT_OURS`]) and nothing is asked of the
    /// service. For one that says it is over nothing is asked either. Where its key was renewed since, what
    /// is ended is the session this device has open on the next one, which stands for it.
    ///
    /// Not while padding pages are owed ([`crate::shape`]): a session that ended when the
    /// task did would show when that was.
    pub async fn end(&self, session: &Session) -> Result<(), Error> {
        if session.is_over() {
            return self.nothing_owed(None).await;
        }
        let whose = self.whose(session).await?.ok_or_else(gone::not_ours)?;
        self.nothing_owed(whose.class).await?;
        if whose.now {
            return self.api.end_session(&session.id).ask(&self.transport).await;
        }
        let standing = self.in_its_place(&whose).await?;
        match self.api.end_session(standing.as_ref().map_or(&session.id, |next| &next.id)).ask(&self.transport).await {
            // (The service ended it when the key changed, and has it no more.)
            Err(Error::NotFound) if standing.is_none() => Ok(()),
            ended => ended,
        }
    }

    // A step.

    /// One step of a task on a page: the snapshot is read and sealed, the ciphertexts go
    /// up, the reply comes down and is opened, its labels become actions, and the rules
    /// judge each one with what `look` sees of the page's controls. See [`crate::task`]
    /// for the loop this is one turn of, and for when nothing is sent at all.
    ///
    /// `snapshot` is the text of the browser's snapshot (Playwright MCP's
    /// `browser_snapshot`). An `Err` is the network's or the server's doing and leaves
    /// the task as it was; a reply that does not open is not an error but the end of the
    /// task ([`crate::Stop::Dropped`]).
    pub async fn step(
        &mut self,
        session: &Session,
        task: &mut Task,
        snapshot: &str,
        look: &mut (impl AsyncLook + ?Sized),
    ) -> Result<Step, Error> {
        if task.shape().is_some() {
            return Err(Error::Unusable("this task has a shape, and its pages need a pace to go at (`step_in_shape`)".into()));
        }
        // A task that is over is told so from what this device holds, and the service is asked nothing.
        if task.stopped().is_some() {
            self.load().await?;
            let model = &self.loaded.as_ref().expect("just loaded").tagger()?.model;
            if let Next::Stop(stop) = task.read(model, snapshot)? {
                return Ok(Step::Stop(stop));
            }
        }
        self.current(session).await?;
        self.nothing_owed(None).await?;
        let model = &self.loaded.as_ref().expect("just loaded").tagger()?.model;
        let seen = match task.read(model, snapshot)? {
            Next::Send(seen) => seen,
            Next::Stop(stop) => return Ok(Step::Stop(stop)),
        };
        let answer = match self.page(session, &seen, task.sent()).await {
            Err(failed) => match self.changed_meanwhile(&failed, session).await? {
                true => self.page(session, &seen, task.sent()).await?,
                false => {
                    if matches!(&failed, Error::Refused(refusal) if refusal.is("session_not_ready")) {
                        task.not_taken();
                    }
                    return Err(failed);
                }
            },
            answer => answer?,
        };
        Ok(task.finish_looking(seen, answer, look).await)
    }

    /// One page of a form, the task's `number`th: sealed, counted, sent, and its reply opened. `None` for a reply
    /// that did not open.
    async fn page(&mut self, session: &Session, seen: &Seen, number: usize) -> Result<Option<Answer>, Error> {
        let loaded = self.loaded.as_ref().expect("loaded by the caller");
        let keys = loaded.tagger()?;
        let sealed = keys.seal(seen)?;
        let sent = sealed.ciphertexts;
        if sent as u64 > loaded.kept.limits.page_ciphertexts {
            return Err(Error::Unusable(format!(
                "the page is {sent} ciphertexts long and the backend takes {}",
                loaded.kept.limits.page_ciphertexts
            )));
        }
        // Counted under the key before it goes: a key has a budget of pages, and a retired
        // key sends nothing ([`crate::tally`]).
        let now = self.today();
        let opening = tally::page(&mut self.store, &loaded.counted_as, now).await?;
        let counted_as = loaded.counted_as.clone();
        let what = format!("page {number}");
        let reply = match self.asks(session, sealed, Asking { what: &what, doing: Doing::Page, done: 0, out: 1, of: 1 }).await {
            Ok(reply) => reply,
            Err(failed) => {
                // No reply to open: nothing failed. (Where even this can't be noted, the request counts as
                // failed once it is old, [`tally::STALE`].)
                let _ = tally::settled(&mut self.store, &counted_as, &opening, 0, None).await;
                return Err(failed);
            }
        };
        let loaded = self.loaded.as_ref().expect("loaded by the caller");
        let keys = loaded.tagger()?;
        // From here on nothing is sent, whatever the reply turns out to be.
        let answer = keys.open(seen, sent, &reply);
        // A reply that did not pass the device's checks is counted under the key. The task
        // ends as it always did for such a reply, whether or not this one retired the key. (One
        // that never gets here counts against the key all the same: [`tally::Tally::opening`].)
        tally::failures(&mut self.store, &loaded.counted_as, &opening, u32::from(answer.is_none())).await?;
        Ok(answer)
    }

    /// [`Core::exchange`], with whoever watches told before it and after. What they are told
    /// after it is that the answer has arrived: nobody has looked at it yet.
    pub(crate) async fn asks(&self, session: &Session, sealed: Sealed, asking: Asking<'_>) -> Result<Vec<u8>, Error> {
        let Asking { what, doing, done, out, of } = asking;
        self.news(|| News::Asks { doing, done, of });
        let reply = self.exchange(session, sealed, what).await;
        self.news(|| match &reply {
            Ok(_) => News::Answered { doing, done: out, of },
            Err(_) => News::Lost { doing },
        });
        reply
    }

    /// A page's ciphertexts up and its reply's down: register, send, submit, wait, fetch.
    /// The same requests for every page.
    ///
    /// `what` names it in the log: that it is on its way, and that its answer has arrived.
    /// Both lines come from here, before anybody has looked at the answer, so they are the
    /// same whatever it turns out to be ([`crate::logs`]).
    pub(crate) async fn exchange(&self, session: &Session, sealed: Sealed, what: &str) -> Result<Vec<u8>, Error> {
        let size = sealed.body.len() as u64;
        let page = self
            .api
            .new_page(self.session_now(session), sealed.ciphertexts as u64, size)
            .ask(&self.transport).await?;
        let no_link = || Error::Backend("a page came with no link".into());
        self.api.store(page.upload.as_ref().ok_or_else(no_link)?, sealed.body)?
            .ask(&self.transport).await?;
        self.api.submit_page(&page.id).ask(&self.transport).await?;
        log::info!(target: logs::REQUEST, "{what} sent, waiting for the answer (usually under a minute)");
        for _ in 0..PAGE_ASKS {
            let now = self
                .api
                .page(&page.id, self.wait_seconds())
                .ask(&self.transport).await?;
            match now.state {
                PageState::Done => {
                    let reply = self.api.fetch(now.download.as_ref().ok_or_else(no_link)?)?
                        .ask(&self.transport).await?;
                    log::info!(target: logs::REQUEST, "{what} answered");
                    return Ok(reply);
                }
                PageState::Failed => {
                    // Whatever it was, it was on the service's side, or the session ended first.
                    return Err(Error::Server("This request got no answer. Something went wrong on our side. Send it again.".into()));
                }
                _ => {}
            }
        }
        Err(Error::Backend(
            "the page was neither done nor failed after a long wait".into(),
        ))
    }

    // Usage.

    /// What the account's pages have used: counts, sizes and seconds.
    pub async fn usage(&self) -> Result<Usage, Error> {
        self.api.usage().ask(&self.transport).await
    }
}
