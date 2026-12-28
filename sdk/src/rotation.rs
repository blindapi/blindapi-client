//! A device renews its own keys. Under one secret key a device sends a limited number of
//! pages, and it stops using a key under which three replies failed its checks
//! ([`crate::tally`], which has the reasons). Renewal is what happens around those two
//! limits, so that a caller does not meet them as a device that has stopped: before a key's
//! pages run out the device draws the next key, sends its bundle while the old key goes on
//! working, and switches; a key that was retired is renewed before the next request.
//!
//! The limits themselves do not move. Whatever stage a renewal is at, and whatever a
//! server says or withholds, the old key seals nothing past its budget or after its third
//! failed reply, but for what is left of a shaped task's padding ([`crate::shape`]), no reply
//! to which is ever opened. Everything here is the device's own decision.
//!
//! # The states, and the order of the steps
//!
//! For one class of key ([`Class`]) the device's store holds three things this is about: the
//! key in use ([`store::secret_name`]), a count for every key the class has had
//! ([`store::count_name`]), and while a renewal is under way its note (`Stage`, kept as
//! `<class>-rotation.json`), which holds the next key and is as secret as a key. A renewal
//! is in one of three states:
//!
//! * **None.** No note, or an empty one.
//! * **Under way.** A note with `switched: false`. The old key is in use, within its
//!   limits; the next key exists and seals no page. [`Core::renew`] moves it on.
//! * **Switched.** A note with `switched: true`: the server was asked to make the new
//!   bundle the account's and said that it did. What is left is on the device alone.
//!   Whoever next reads the keys finishes it before anything else ([`Core::load`],
//!   [`Core::set_up`] and [`Core::renew`] all begin with `finish_switch`), so no page is
//!   sealed by a program that finds this state.
//!
//! The steps, each kept before the next begins:
//!
//! 1. **It is due** ([`renew_from`]): the device's own count says that the key has been
//!    used for [`RENEW_AFTER`] of its budget, or that it is retired. The count is of what
//!    was sent, so the first of these tells a server nothing it has not seen; the second
//!    tells it that a third reply failed, which the limit of three takes as known to it.
//!    One or two failed replies start nothing. There are two more reasons, the only ones
//!    a server can give. One is that the release in service is on a chain of later parameters, of
//!    the ones this library carries. The next key is then made on that chain. The library
//!    has them in an order and a device goes up it only, so a server can cause this once a
//!    step (`crate::onward`, the module that has the rule). The other is that the server no longer
//!    has the keys made from this one: the key is then retired, a few times a month at most
//!    ([`crate::gone`]). Nothing else a server sends starts a renewal, and nothing holds one
//!    back.
//! 2. **The next key** is drawn from the system's randomness, never made from the old one.
//!    For a move to a later chain, the step the class goes to is written down before that.
//! 3. **It is noted**, and then its bundle registered. The next key's count is begun (for a key
//!    drawn in step 2, never for one a note held already: its count was begun with that note),
//!    and the note is written: which key it renews (`old`) and which it puts in its
//!    place (`next`), by their names ([`tally::key_id`]); that key; and the root the bundle's
//!    seeds grow from, drawn for this one bundle. Only where there is no note: of two programs
//!    that begin at once one's is there, and both go on with that key and that root. Nothing of
//!    either has left the device before, so a program stopped before that has lost nothing.
//!    Then the bundle is registered to stand by, naming the bundle it renews (`renews`: the
//!    device's own, so that the switch takes the place of that one and of no other device's of
//!    the account), and put into the note. Where two register it, they settle on one: the one
//!    in the note while the server has it, and else the other's. Every later change to the note
//!    is made only if it is still this bundle's: a program
//!    whose answer comes late finds another's note and leaves it alone. The seeds
//!    are bound to the chain and to the secret key ([`Seeds::for_bundle`]), so that no
//!    root, whatever becomes of it, makes keys of two secrets from the same seeds (see "The
//!    seeds" below).
//! 4. **The parts are sent**, each noted in the note with its hash before it goes, and the
//!    bundle is completed, which replaces nothing. For a planned renewal the device then
//!    waits a while for the server to have it prepared.
//! 5. **The server's switch.** The device looks once more that the key in use is still the
//!    one this renewal renews, notes that it is about to ask (`asked`), asks the server to
//!    make the new bundle the account's (`promote`), and notes `switched`. Asking twice is
//!    harmless. Between the two notes the device does not know which bundle the server
//!    has: a request that finds only the first asks the server that before it seals
//!    anything (`settle_switch`).
//! 6. **The device's switch** (`finish_switch`): the old key's count is marked as replaced (the
//!    next key's was begun with the note that holds it, step 3); the next key takes the place of the old
//!    one in one step of the store, and only of that one; the old bundle's notes and roots
//!    and the old key's table of released vectors are removed, and at last the renewal's
//!    note is emptied, if it is still this renewal's. After a
//!    move to a later chain the release's files change places too, and the key on the
//!    earlier parameters is removed, its count kept and marked retired. Every one of these
//!    can be done twice, and by two programs at once, without harm. Whoever comes finishes
//!    this before it reads anything else the store keeps for the class.
//!
//! The rest of the keys, where a release takes them in two parts, follows after the switch,
//! as after a first set-up ([`Core::send_rest`]).
//!
//! The server's switch ends the sessions of the old bundle and whatever was on its way in
//! them. A request of this device's that fails on the server's side while the store says
//! that the switch was asked for, or that the key is another by now, is sent once more under
//! the new key (`Core::changed_meanwhile`). That is decided from the store and not from what
//! the server says of the failure, and no reply is involved: a reply that came and did not
//! open is dropped, here as everywhere.
//!
//! # The seeds: what a server sees when parts are sent twice
//!
//! A key of a bundle is `b = -a * s + e + m`, with `a` uniform and `e` the error. Both `a`
//! and `e` grow from the bundle's root, never one from the root and the other anew: a
//! device has no way to make a part of a bundle again but from the root it was begun with.
//! So there are two cases and no third.
//!
//! * The same root, chain and secret key: the same `a`, the same `e`, and so the same bytes.
//!   A part that is sent again, by an upload carried on or by two programs at once, tells
//!   the server nothing it did not have.
//! * Any other root, chain or secret key: another `a` and another `e`, both as good as drawn
//!   anew. Two bundles of one secret key are then two sets of independent samples under it,
//!   which is what key switching keys are and what the estimate of the parameters is for.
//!
//! What would be a leak is one `a` with many errors (they average away, and what is left is
//! `-a * s + m` with none) or one `e` under two `a` or two `s` (the
//! difference is linear in a secret with no error at all). Neither can come about: `a` and
//! `e` are both functions of the bound root, and the bound root is a hash of all three.
//!
//! # What holds, whatever the order in which programs and servers do things
//!
//! * **A page is counted on the count of the key it is sealed under, or is not sent.** Every
//!   key has its own count, begun before the key is kept and never set back or removed. A
//!   program that has held the old key ready since before the switch goes on counting
//!   there, and from step 6 on finds that the key was replaced: it sends nothing under it.
//!   So does a program of a version from before each key had its own count, for which the
//!   one count of those versions stands there marked as retired ([`tally::of_key`]).
//! * **A device does not go back to earlier parameters**, whoever asks it to and at
//!   whatever stage of a move (`crate::onward`).
//! * **An old key does not come back.** The switch replaces the key `old` and no other. A
//!   key that has no count is taken as retired.
//! * **A bundle that goes up is of the key in use, or of the one about to be.** A set-up
//!   looks at the key again before it registers a bundle and before it completes it, and
//!   gives way to a renewal it finds there ([`Core::set_up`]).
//! * **A renewal that was cut off carries on** from its note, in another run of the program
//!   if need be. What the server holds of the bundle says what is left to send. A note for
//!   a key or a chain that is no longer the one in use is thrown away and begun again.
//! * **Two programs at one renewal do it once.** Both carry on the same bundle from the same
//!   root, and send it once between them: a part that one of them has noted as on its way is
//!   left to it by the other, which asks at the end whether it arrived
//!   ([`crate::upload::Share`]). The one that finds, wherever it has got to, that the bundle
//!   is whole already or that the key was renewed takes that for its own end: it registers
//!   nothing over it, and its caller hears of no refusal. (Not so two first set-ups at once: each
//!   registers before it notes anything, and sends a bundle of its own.)
//!
//! # A server that does otherwise
//!
//! It stalls the upload, or never says the new keys are prepared: the device waits for
//! "prepared" no longer than [`PREPARED_WAIT`] and then switches without it, and if the
//! bundle cannot be sent at all the old key stops at its budget and the caller is told the
//! renewal did not go through. It has no bundle of the class for the new one to stand by
//! (it was deleted there), or knows no standing by (an older server): the parts go up
//! beside the old bundle and it is completed only at step 5, where it replaces the old one
//! as a second device's would. It says the switch was made and made none: replies under
//! the new key fail, are counted against the new key, and that key is renewed in its turn.
//! Renewals a server forces by failing replies are counted ([`Tally::keys_before`]) and not
//! limited: each is of a key drawn fresh, and what the server learned from the replies it
//! failed is about a key that is never used again.

use std::path::Path;

use blindapi_crypto::{Chain, KeyMaker, Secret, Seeds};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::class::Class;
use crate::device::{id_of, of_use, Core, Kept, Progress};
use crate::error::Error;
use crate::logs;
use crate::model_files::ModelFile;
use crate::newer::stays_with_its_encoder;
use crate::parts::hex;
use crate::onward::{moved_on, Onward};
use crate::shown::News;
use crate::store::{self, AsyncStore};
use crate::tally::{self, Retired, Tally};
use crate::transport::AsyncTransport;
use crate::upload::{cut, takes, wait_for_look, Job, NotedIn, Share, Upload, LOOKS, SEEDS};
use crate::words::SetUpLines;

/// The share of a key's page budget after which its renewal begins: three quarters. What
/// is left (2,500 pages of 10,000) is far more than a device sends while the next key's
/// first part goes up, which is some minutes.
pub const RENEW_AFTER: (u64, u64) = (3, 4);
/// The longest a device waits, in seconds, for a server to say the next keys are prepared,
/// and how often it asks.
pub const PREPARED_WAIT: u64 = 900;
pub const PREPARED_ASK: u64 = 15;

/// The pages after which a key of `class` is renewed.
pub fn renew_from(class: Class) -> u64 {
    tally::budget_of(class) / RENEW_AFTER.1 * RENEW_AFTER.0
}

/// What a renewal is doing, for a line of progress.
#[derive(Clone, Debug, PartialEq)]
pub enum Renewal {
    /// A renewal is under way, and why, in a sentence.
    Due(String),
    /// The next key's bundle on its way: bytes sent.
    Upload(Progress),
    /// Waiting for the server to have the next keys prepared: seconds waited so far.
    Preparing(u64),
    /// The device is on its next key. The rest of its keys, where there is one, is sent
    /// as after a set-up ([`Core::send_rest`]).
    Switched,
}

impl Renewal {
    /// A line for a person, or `None` where the progress needs none.
    pub fn line(&self, lines: &mut SetUpLines) -> Option<String> {
        match self {
            Renewal::Due(why) => Some(why.clone()),
            Renewal::Upload(progress @ Progress::Uploading { sent, of }) => {
                let line = lines.line(progress);
                match sent {
                    0 => Some(format!(
                        "Renewing this device's key: its new keys are made here and uploaded ({:.1} MB). This takes several minutes.",
                        *of as f64 / 1e6
                    )),
                    _ => line.map(|line| line.replace("one-time set-up", "key renewal")),
                }
            }
            Renewal::Upload(_) => None,
            Renewal::Preparing(0) => Some("the new keys are uploaded; waiting for the service to get them ready".to_string()),
            Renewal::Preparing(_) => None,
            Renewal::Switched => Some("this device is on its next key; the old one is destroyed".to_string()),
        }
    }
}

/// How a call to [`Core::renew`] ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Renewed {
    /// The key in use has pages to spare and no renewal was under way: nothing was done.
    NotDue,
    /// The device is on a new key.
    Done,
}

/// Where a renewal stands, as the store keeps it. As secret as a secret key: it holds one,
/// and the root of its bundle.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Stage {
    /// The parameters the next key is for ([`Chain::secret_id`]), and the old one too unless
    /// `onward` says others.
    parameters: String,
    /// The key this renews, and the one it puts in its place ([`tally::key_id`]).
    old: String,
    next: String,
    /// The next key itself, as a key is kept, in hex digits.
    key: String,
    /// Keys of the class before the next one.
    keys_before: u32,
    /// The root the next bundle's seeds grow from. In the note, and not beside it, so that
    /// a bundle and its root are never two programs'.
    root: [u8; 32],
    /// The next key's bundle, with the chain it is for and how it is cut.
    upload: Upload,
    /// The server registered it to stand by. Otherwise it is completed only at the switch.
    standby: bool,
    /// Every part has arrived and the server is about to be asked to make it the account's.
    asked: bool,
    /// The server was asked to, and said that it did.
    switched: bool,
    /// Where the next key is on later parameters than the one it renews: what is left and
    /// what is gone to.
    onward: Option<Onward>,
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.root.zeroize();
        self.key.zeroize();
    }
}

impl Stage {
    /// The id of the bundle this renewal sends, once it has asked the service to put it in place.
    pub(crate) fn asked_for(&self) -> Option<&str> {
        self.asked.then_some(self.upload.bundle.as_str())
    }

    /// The note with something changed in it.
    fn with(&self, change: impl FnOnce(&mut Stage)) -> Option<Stage> {
        let mut changed = self.clone();
        change(&mut changed);
        Some(changed)
    }

    /// Whether its bundle was registered. The note is there before: the key and the root in it are the ones
    /// every program that finds it goes on with.
    fn registered(&self) -> bool {
        !self.upload.bundle.is_empty()
    }

    /// Whether it is the same renewal as `other`, with the same bundle, at the same turn.
    fn is_still(&self, other: &Stage) -> bool {
        self.next == other.next && self.upload.bundle == other.upload.bundle && self.upload.turn == other.upload.turn
    }

    /// The next key, if what is kept is the one the note names.
    fn key(&self) -> Option<Secret> {
        let digits = self.key.as_bytes();
        let nibble = |digit: u8| (digit as char).to_digit(16).map(|value| value as u8);
        let bytes: Option<Vec<u8>> = digits.chunks_exact(2).map(|pair| Some(nibble(pair[0])? << 4 | nibble(pair[1])?)).collect();
        let bytes = Zeroizing::new(bytes?);
        Secret::from_bytes(&bytes, digits.len() / 2).ok().filter(|key| id_of(key) == self.next)
    }
}

pub(crate) const STAGE: &str = "rotation.json";

/// The bundle of the next key in a renewal's note, if there is one.
/// The count name of the next key a renewal's note was making, on the parameters it names.
pub(crate) fn next_count(class: Class, note: &[u8]) -> Option<String> {
    let stage = serde_json::from_slice::<Option<Stage>>(note).ok().flatten()?;
    (!stage.next.is_empty()).then(|| store::count_name(class, &stage.parameters, &stage.next))
}

pub(crate) fn next_bundle(note: &[u8]) -> Option<String> {
    let stage = serde_json::from_slice::<Option<Stage>>(note).ok().flatten()?;
    stage.registered().then(|| stage.upload.bundle.clone())
}

/// A renewal's note with nothing left in it but that bundle: no key, and no root.
pub(crate) fn only_the_bundle(bundle: &str) -> Vec<u8> {
    let mut left = Stage::default();
    left.upload.bundle = bundle.to_string();
    serde_json::to_vec(&left).expect("plain data")
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// The release this device is set up for, its class and its file or files, from the
    /// store alone, each held to the library's list again.
    pub(crate) async fn set_up_as(&self) -> Result<(Kept, Class, Chain, Option<Chain>), Error> {
        let kept = self.kept_release().await?;
        let class = kept.class()?;
        let whole = self.kept_chain(store::PARAMS, &kept.params_sha256).await?;
        let first = match &kept.first_params_sha256 {
            Some(id) => {
                let first = self.kept_chain(store::FIRST_PARAMS, id).await?;
                whole.has_first(&first).map_err(Error::Unusable)?;
                Some(first)
            }
            None => None,
        };
        Ok((kept, class, whole, first))
    }

    /// The key in use for `class` on `chain`, by its name, and its count.
    pub(crate) async fn in_use(&self, class: Class, chain: &Chain) -> Result<(String, Tally), Error> {
        let secret = self.secret(class, chain).await?.ok_or_else(|| {
            Error::NotSetUp("the secret key for the release's chain is not there; run the set-up".into())
        })?;
        let key = id_of(&secret);
        let tally = tally::seen(&self.store, class, chain.secret_id(), &key).await?;
        Ok((key, tally))
    }

    /// Why this device's key is due for renewal, in a sentence, or `None` while it is not.
    /// From the device's own count, and from nothing else.
    pub async fn renewal_due(&self) -> Result<Option<String>, Error> {
        // (Before the release's files are read: a switch half done may have moved some.)
        let class = self.kept_release().await?.class()?;
        if self.stage(class).await?.is_some_and(|stage| stage.switched) {
            return Ok(Some("the renewal of this device's key has a last step to do on this device".into()));
        }
        let (_, class, whole, _) = self.set_up_as().await?;
        Ok(due(class, &self.in_use(class, &whole).await?.1))
    }

    /// Renew this device's key if it is due, or carry on a renewal that was cut off: the
    /// module's first comment has the steps. Meant to run beside the device's work, in
    /// another program or on another device object over the same store, as the rest of the
    /// keys does. A request made on a retired key runs it itself first.
    ///
    /// `pause` waits the seconds it is given, between asks whether the server has the next
    /// keys prepared; with `at_once` the device does not wait for that. `tell` hears what
    /// is going on, and the log does. An error leaves the renewal where it got to, to be
    /// carried on by the next call; the key in use is untouched until the switch.
    ///
    /// A key of Amber's is never renewed onto a release with another encoder ([`crate::newer`]):
    /// where the service serves no other any more, that is the error.
    pub async fn renew(&mut self, at_once: bool, pause: impl AsyncFnMut(u64), tell: impl FnMut(Renewal)) -> Result<Renewed, Error> {
        (self.by_itself, self.asked_for) = (None, false);
        self.renew_onto(false, at_once, pause, tell).await
    }

    /// The same; `any_encoder` for a set-up that somebody asked for.
    pub(crate) async fn renew_onto(
        &mut self,
        any_encoder: bool,
        at_once: bool,
        mut pause: impl AsyncFnMut(u64),
        mut tell: impl FnMut(Renewal),
    ) -> Result<Renewed, Error> {
        if !self.api.signed_in() {
            return Err(Error::NotSignedIn);
        }
        let (mut lines, shown) = (SetUpLines::new(), self.shown.clone());
        // (A set-up that runs this has said why already, where `why_told`.)
        let why_told = self.why_told;
        // (In a set-up, which somebody waits for, its upload is told as a set-up's is.)
        let in_set_up = self.quiet.load(std::sync::atomic::Ordering::Relaxed);
        let mut tell = move |renewal: Renewal| {
            if let Some(line) = renewal.line(&mut lines).filter(|_| !(why_told && matches!(renewal, Renewal::Due(_)))) {
                // Its start and its end, as with the rest of the keys: it mostly runs while
                // its user does something else.
                let level = match &renewal {
                    Renewal::Upload(Progress::Uploading { sent, .. }) if *sent > 0 && !in_set_up => log::Level::Debug,
                    _ => log::Level::Info,
                };
                log::log!(target: logs::SETUP, level, "{line}");
            }
            if let Some(shown) = &shown {
                shown.hear(match &renewal {
                    Renewal::Switched => News::Renewed,
                    Renewal::Upload(progress) => News::Renewal(Some(progress.clone())),
                    Renewal::Due(_) | Renewal::Preparing(_) => News::Renewal(None),
                });
            }
            tell(renewal)
        };
        // Before the release's files are read: a switch half done may have moved some.
        let class = self.kept_release().await?.class()?;
        if self.finish_switch(class).await? {
            tell(Renewal::Switched);
            return Ok(Renewed::Done);
        }
        let (kept, class, whole, first) = self.set_up_as().await?;
        // A folder put back to parameters the device has left gets no further key on them.
        self.not_left(class, &whole).await?;
        of_use(class, &ModelFile::of(&kept.name, self.kept(&self.kept_as(store::CLIENT_MODEL)).await?)?)?;
        let in_hand = whole.clone();
        let (old, tally) = self.in_use(class, &in_hand).await?;
        let mut stage = self.stage(class).await?;
        // The release's own chain, or a later one the service has moved the model to
        // ([`crate::onward`]). A renewal that has got to asking for the switch goes through
        // with the one it is for.
        let asked = stage.as_ref().filter(|stage| stage.asked);
        // Why it does not go to the later one there is, where it does not.
        let mut stays = None;
        let ahead = match asked.map(|stage| stage.onward.clone()) {
            Some(Some(onward)) => Some(self.ahead_as_noted(&onward).await?),
            Some(None) => None,
            None => match self.later_release(&kept).await? {
                Some(release) => {
                    if !any_encoder {
                        stays = self.another_encoder(class, &release, &mut |_| {}).await?;
                    }
                    match stays {
                        Some(_) => None,
                        None => self.ahead(class, release).await?,
                    }
                }
                None => None,
            },
        };
        let moved = ahead.as_ref().map(|ahead| moved_on(&ahead.kept.name));
        let onward = ahead.as_ref().map(|ahead| Onward {
            from: in_hand.secret_id().to_string(),
            model: self.model.clone(),
            kept: ahead.kept.clone(),
        });
        let (kept, whole, first) = match ahead {
            Some(ahead) => (ahead.kept, ahead.whole, ahead.first),
            None => (kept, whole, first),
        };
        let chain = first.as_ref().unwrap_or(&whole);
        // A renewal of another key than the one in use, or for another file than this
        // release's, is nobody's any more.
        let whole_and_ours = |stage: &Stage| stage.old == old && stage.upload.params_sha256 == chain.id() && stage.upload.seeds == SEEDS;
        let secret = stage.as_ref().filter(|stage| whole_and_ours(stage)).and_then(Stage::key);
        // What the device's own count wants goes whatever the service says; what the service had it
        // begin, or lost of it, is bounded ([`crate::gone`]).
        let service_said = matches!(tally.retired, Some(Retired::KeysDeleted | Retired::KeysExpired | Retired::KeysGone));
        let free = stage.is_none() && onward.is_none() && !service_said;
        if secret.is_none() {
            self.forget_renewal(class, stage.take().as_ref()).await?;
        }
        tell(Renewal::Due(match (due(class, &tally), moved, &stage) {
            (_, Some(moved), _) => moved,
            (Some(why), ..) => why,
            (None, None, Some(_)) => "carrying on the renewal of this device's key".to_string(),
            (None, None, None) => return Ok(Renewed::NotDue),
        }));
        // A renewal that has not begun does not where it could not be kept.
        if stage.is_none() {
            self.enough_room(0).await?;
        }
        // Written before the next key is drawn, so that from here on the device does not go
        // back ([`crate::onward`]).
        if onward.is_some() {
            self.go_on_to(class, chain.id(), false).await?;
        }

        // A new key is drawn and noted before the service hears of it, and only where no other program has
        // noted one: of two that begin at once, one's is there, and both go on with that.
        let mut drawn = None;
        if secret.is_none() {
            // (Unless another program has renewed it since it was looked at above. It may
            // have moved on to later parameters: nothing is begun on earlier ones.)
            if self.renewed(class, &in_hand, &old).await? {
                self.loaded = None;
                tell(Renewal::Switched);
                return Ok(Renewed::Done);
            }
            drawn = self.note_next_key(&kept, class, chain, &old, tally.keys_before + 1, onward, free).await?;
        }

        // Its bundle: the one the note has, where what the server holds of it says what is left to send; or
        // registered, where nobody has yet, or the server has it no more: by one program for all, the one
        // that noted the key or else counted the note's turn on. What this program registered and
        // did not get into the note, since another had taken the turn from it meanwhile:
        let mut mine: Option<Stage> = None;
        let mut turn = drawn.is_some();
        let mut failed: Option<Error> = None;
        for _ in 0..ROUNDS {
            let Some(mut stage) = self.stage(class).await?.filter(whole_and_ours) else {
                break;
            };
            let Some(secret) = stage.key() else { break };
            let held = match stage.registered() {
                true => match self.api.bundle(&stage.upload.bundle).ask(&self.transport).await {
                    // (An answer about another bundle says nothing of this one.)
                    Ok(held) if held.id != stage.upload.bundle => return Err(crate::upload::answered_about_another(&stage.upload.bundle, &held.id)),
                    Ok(held) if held.size != stage.upload.size || held.part_size != stage.upload.part_size => None,
                    Ok(held) if held.state == "uploading" => Some(held),
                    // Whole already, it is the next key's only where it is made of this device's parts; one that
                    // is not is registered again, as one the service no longer has. Where the note lacks some of
                    // their hashes (a program stopped as the bundle was completed), they are made again from the
                    // note's key and root, and nothing is sent.
                    Ok(held) => {
                        if held.digest.is_some() && stage.upload.own_digest().is_none() {
                            stage.upload = crate::upload::hashes_made_again(&stage.upload, chain, &secret, &stage.root).await?;
                        }
                        Some(held).filter(|held| held.digest.is_some() && held.digest == stage.upload.own_digest())
                    }
                    Err(Error::NotFound) => None,
                    Err(other) => return Err(other),
                },
                false => None,
            };
            let arrived = match held {
                Some(held) => {
                    // The one this program registered beside it is nobody's.
                    if let Some(mine) = mine.take().filter(|mine| mine.upload.bundle != stage.upload.bundle) {
                        let _ = self.api.delete_bundle(&mine.upload.bundle).ask(&self.transport).await;
                    }
                    // Of what arrived, what this device noted sending; what it has no note of is made again and
                    // counts, unsent, where this device makes the same hash.
                    match held.state.as_str() {
                        "uploading" => (stage.upload.own_receipts(&held.arrived), stage.upload.claimed(&held.arrived)),
                        _ => ((1..=stage.upload.parts).collect(), Default::default()),
                    }
                }
                None => {
                    if self.renewed(class, &in_hand, &old).await? {
                        self.loaded = None;
                        tell(Renewal::Switched);
                        return Ok(Renewed::Done);
                    }
                    // (Another program may have put another in the note while the service was asked.)
                    if self.stage(class).await?.is_none_or(|now| !now.is_still(&stage)) {
                        continue;
                    }
                    let own = mine.take().filter(|mine| mine.root == stage.root && mine.upload.bundle != stage.upload.bundle);
                    if own.is_none() && !std::mem::take(&mut turn) {
                        // Another program registers it now, or has just put another in its place: looked at for
                        // a while. (After this call's own bundle went from under it, for that alone.)
                        if self.renewal_changes(class, &stage).await? {
                            continue;
                        }
                        // What became of the bundle this call was sending is its caller's to hear.
                        if let Some(failed) = failed.take() {
                            return Err(failed);
                        }
                        let mut taken_over = stage.clone();
                        taken_over.upload.turn += 1;
                        // Begun again, from another root, where the service lost it: one of the times.
                        let began = match stage.registered() {
                            false => None,
                            true => {
                                (taken_over.upload.bundle, taken_over.upload.taken) = (String::new(), Default::default());
                                taken_over.root = Seeds::System.draw("the root of the next key bundle");
                                Some(self.begins_sending(class, false).await?)
                            }
                        };
                        if !self.note_over(class, &stage, Some(&taken_over)).await? {
                            if let Some(began) = began {
                                self.begins_not(class, began).await?;
                            }
                            continue;
                        }
                        stage = taken_over;
                    }
                    let next = match own {
                        // The server keeps the later of two that stand by for one bundle: this program's.
                        Some(mut mine) => {
                            (mine.upload.taken, mine.upload.turn) = (stage.upload.taken.clone(), stage.upload.turn);
                            mine
                        }
                        None => match self.register_next(&kept, class, chain, &secret, &stage).await {
                            Ok(next) => next,
                            Err(refused) => {
                                // Nothing came of the key drawn now: it is nobody's, and so is its count.
                                if drawn.as_ref() == Some(&stage.next) && self.note_over(class, &stage, None).await? {
                                    let _ = tally::unbegin(&mut self.store, &store::count_name(class, &stage.parameters, &stage.next)).await;
                                }
                                return Err(match (refused, &stays) {
                                    (Error::Refused(refusal), Some(what)) if refusal.is("no_such_chain") => stays_with_its_encoder(what),
                                    (refused, _) => refused,
                                });
                            }
                        },
                    };
                    if !self.note_over(class, &stage, Some(&next)).await? {
                        mine = Some(next);
                        continue;
                    }
                    let before = next.upload.taken.clone();
                    stage = next;
                    // (Parts noted for it already are looked at like any: a program that stands on the same
                    // root may have sent them.)
                    match before.is_empty() {
                        true => (Vec::new(), Default::default()),
                        false => continue,
                    }
                }
            };

            let ended = self.send_and_switch(class, (&in_hand, &whole), chain, &old, (&secret, &mut stage), arrived, at_once, &mut pause, &mut tell).await;
            match ended {
                Ok(()) => {
                    tell(Renewal::Switched);
                    return Ok(Renewed::Done);
                }
                Err(Error::Store(why)) => return Err(Error::Store(why)),
                // Another program carried the same renewal to its end while this one was at it:
                // whatever this one was refused then, the key is renewed.
                Err(_) if self.renewed(class, &in_hand, &old).await? => break,
                // The bundle is there no more, or the note has another by now: another program registered it too.
                Err(why) if why == Error::NotFound || self.stage(class).await?.is_some_and(|now| now.next == stage.next && now.upload.bundle != stage.upload.bundle) => failed = Some(why),
                Err(why) => return Err(why),
            }
        }
        // Whatever the note says now, it is not this renewal's: the key was renewed, or somebody else's
        // renewal of it is there. What this program registered for it is nobody's.
        if let Some(mine) = mine {
            let _ = self.api.delete_bundle(&mine.upload.bundle).ask(&self.transport).await;
        }
        if !self.renewed(class, &in_hand, &old).await? {
            return Err(failed.unwrap_or_else(another_program));
        }
        self.loaded = None;
        tell(Renewal::Switched);
        Ok(Renewed::Done)
    }

    /// Whether the key `old`, which was in use on `chain`, has been renewed since by another
    /// program: another key is in its place, or it is gone and the device has one on the
    /// parameters it is on now.
    async fn renewed(&self, class: Class, chain: &Chain, old: &str) -> Result<bool, Error> {
        match self.secret(class, chain).await? {
            Some(now) => Ok(id_of(&now) != old),
            None => {
                let (_, class, now, _) = self.set_up_as().await?;
                self.in_use(class, &now).await.map(|_| true)
            }
        }
    }

    /// Steps 4 to 6 of the module's first comment: what is missing of the next bundle, the
    /// time the server gets to have it ready, and the switch.
    #[allow(clippy::too_many_arguments)]
    async fn send_and_switch(
        &mut self,
        class: Class,
        (in_hand, whole): (&Chain, &Chain),
        chain: &Chain,
        old: &str,
        (secret, stage): (&Secret, &mut Stage),
        (arrived, claimed): (Vec<u32>, std::collections::BTreeMap<u32, String>),
        at_once: bool,
        pause: &mut impl AsyncFnMut(u64),
        tell: &mut impl FnMut(Renewal),
    ) -> Result<(), Error> {
        let bundle = stage.upload.bundle.clone();
        let share = Share::through(class, NotedIn::Renewal, &stage.upload.taken);
        let job = Job::to_send(&bundle, (stage.upload.size, stage.upload.part_size, stage.upload.parts), chain, None, claimed, share);
        let root = Zeroizing::new(stage.root);
        let sent = self.send_parts(&job, secret, &root, arrived, None, &mut |progress| tell(Renewal::Upload(progress))).await;
        // The hashes of this device's parts ([`Upload::own_digest`]): here, and in the store, where each
        // was noted as it went. The ones of parts the service had already are noted now. Where the sending
        // stops short, they are noted all the same (where the store takes it), so that a part the service
        // took is not sent again; and the sending's own error is the one said.
        stage.upload = stage.upload.with_taken(&job);
        let taken = stage.upload.taken.clone();
        if let Err(failed) = sent {
            let _ = self.change_stage(class, Some(&bundle), |noted| noted.with(|noted| noted.upload.taken.extend(taken.clone()))).await;
            return Err(failed);
        }
        // Standing by, it is completed now, which changes nothing, and the server gets some
        // time to have it ready. Not standing by, completing it is the switch.
        if stage.standby {
            // Every hash is in the note before the bundle is completed: a program stopped there, or one
            // whose answer never comes, has left what the next one knows the bundle by. (Another
            // program's hashes come with it: the two made the same parts.)
            let noted = std::cell::RefCell::new(None);
            self.change_stage(class, Some(&bundle), |stage| {
                let changed = stage.with(|stage| stage.upload.taken.extend(taken.clone()));
                *noted.borrow_mut() = changed.as_ref().map(|stage| stage.upload.taken.clone());
                changed
            })
            .await?;
            stage.upload.taken.extend(noted.into_inner().unwrap_or_default());
            self.complete_next(stage, chain, secret).await?;
            let mut waited = 0;
            while !at_once && waited < PREPARED_WAIT {
                let held = self.api.bundle(&bundle).ask(&self.transport).await?;
                if held.id != bundle {
                    return Err(crate::upload::answered_about_another(&bundle, &held.id));
                }
                if held.prepared.is_some() {
                    break;
                }
                // A key that was retired meanwhile has nothing left to wait for.
                if self.in_use(class, in_hand).await?.1.retired.is_some() {
                    break;
                }
                tell(Renewal::Preparing(waited));
                pause(PREPARED_ASK).await;
                waited += PREPARED_ASK;
            }
        }
        // The key in use is still the one this renews: another program may have renewed it
        // while this one was sending, and its bundle is then the one to stay.
        if self.renewed(class, in_hand, old).await? {
            self.loaded = None;
            return Ok(());
        }
        // And this renewal is still the one the store holds, with its key: the server is not
        // asked to go over to a key that this device will not find. Noted before it is asked:
        // from here on a request of this device's may find its session ended by the switch,
        // and must be able to tell that it was this (`Core::changed_meanwhile`).
        self.change_stage(class, Some(&bundle), |stage| stage.with(|stage| {
            stage.asked = true;
            stage.upload.taken.extend(taken.clone());
        })).await?;
        match stage.standby {
            true => {
                let promoted = self.api.promote_bundle(&bundle).ask(&self.transport).await?;
                if promoted.id != bundle {
                    return Err(crate::upload::answered_about_another(&bundle, &promoted.id));
                }
            }
            false => self.complete_next(stage, chain, secret).await?,
        }
        // The answer may have been long on its way: another program may have finished this
        // switch by now, and even begun the next renewal, whose note is not this one's to
        // write in.
        let digest = stage.upload.digest.clone();
        let noted = self
            .change_stage(class, Some(&bundle), |stage| {
                stage.with(|stage| {
                    stage.upload.digest = digest.clone();
                    stage.switched = true;
                })
            })
            .await;
        match noted {
            Ok(()) => {
                self.finish_switch(class).await?;
            }
            Err(Error::Store(why)) => return Err(Error::Store(why)),
            Err(_) => self.loaded = None,
        }
        // Whoever finished it: the key is the next one, or one after it.
        if self.in_use(class, whole).await?.0 == old {
            return Err(another_program());
        }
        Ok(())
    }

    /// The device's half of the switch, once the server has made its own: step 6 of the
    /// module's first comment. Whether there was one to finish. Everything in it can be
    /// done again from the start, and is by whoever finds it half done.
    pub(crate) async fn finish_switch(&mut self, class: Class) -> Result<bool, Error> {
        let Some(stage) = self.stage(class).await?.filter(|stage| stage.switched) else {
            return Ok(false);
        };
        self.loaded = None;
        let from = stage.onward.as_ref().map_or(stage.parameters.as_str(), |onward| onward.from.as_str()).to_string();
        // The counts before the key: whoever finds the next key finds its count, and from
        // here on nobody seals a page under the old one.
        // (Its count was begun before the note that this renewal can be carried on from was written: one
        // that is gone now was deleted or put back, and is never begun here.)
        tally::mark_earlier(&mut self.store, class, &stage.parameters, &stage.next).await?;
        let (counted_as, _) = tally::of_key(&mut self.store, class, &from, &stage.old).await?;
        tally::replaced(&mut self.store, &counted_as).await?;
        // The next key in the place of the old one, in one step, and of the old one only: a
        // key that is there and is another is somebody else's doing, and stays.
        let current = store::secret_name(class, &stage.parameters);
        if let Some(next) = stage.key() {
            let next = Zeroizing::new(next.to_bytes());
            let mut take = |kept: Option<&[u8]>| match kept {
                Some(kept) if tally::key_id(kept) != stage.old => kept.to_vec(),
                _ => next.to_vec(),
            };
            self.store.update(&current, &mut take).await.map_err(Error::Store)?;
        }
        let there = self.store.get(&current).await.map_err(Error::Store)?.map(Zeroizing::new);
        if there.is_none_or(|key| tally::key_id(&key) != stage.next) {
            // Not this renewal's key: it was finished long ago, or its key is not here.
            // Nothing of it is of use.
            self.forget_renewal(class, Some(&stage)).await?;
            return Ok(false);
        }
        // The new bundle's note is the class's bundle note from here on; what was kept for
        // the old bundle and its rest is nothing's any more.
        let upload_name = store::of_class(class, store::UPLOAD);
        let noted = self.store.get(&upload_name).await.map_err(Error::Store)?;
        let noted = noted.and_then(|text| serde_json::from_slice::<Upload>(&text).ok());
        if noted.as_ref().is_none_or(|noted| noted.bundle != stage.upload.bundle) {
            for gone in [store::ROOT, store::REST, store::REST_ROOT] {
                self.store.remove(&store::of_class(class, gone)).await.map_err(Error::Store)?;
            }
            // (With the bundles that were this device's until now, on this key and the ones before it.)
            let before = noted.as_ref().map(Upload::bundles_until_now).unwrap_or_default();
            let note = serde_json::to_vec(&Upload { done: true, before, ..stage.upload.clone() }).expect("plain data");
            self.store.put(&upload_name, &note).await.map_err(Error::Store)?;
        }
        if class == Class::Embeddings {
            self.store.remove(&store::released_name(&from, &stage.old)).await.map_err(Error::Store)?;
        }
        self.store.remove(&store::incomplete_name(class, &from, &stage.old)).await.map_err(Error::Store)?;
        if let Some(onward) = &stage.onward {
            self.go_on_to(class, &onward.kept.params_sha256, true).await?;
            self.place_files(onward.model.as_deref(), &onward.kept).await?;
            self.let_go(class, &onward.from).await?;
        }
        self.forget_renewal(class, Some(&stage)).await?;
        Ok(true)
    }

    /// Before anything is sent under the key in use or for it, where a renewal has asked the
    /// server for the switch and its answer was never noted: the program was stopped, or the
    /// store was full, or it is still waiting for it. The server may have the new bundle by
    /// now, and what it computes with that from a page sealed under the old key opens to
    /// nothing, which would count against the old key. So the server is asked whether it holds
    /// the renewal's bundle in service. If it does, the switch is finished here; if not, the
    /// old key is still the one in use, and the renewal carries on by itself later. A server
    /// that says the wrong thing gets the failed replies it would have got anyway.
    pub(crate) async fn settle_switch(&mut self, class: Class) -> Result<(), Error> {
        let Some(asked) = self.stage(class).await?.filter(|stage| stage.asked && !stage.switched) else {
            return Ok(());
        };
        let bundle = asked.upload.bundle.clone();
        if !self.renewal_in_service(&asked).await? {
            return Ok(());
        }
        // The answer is about the renewal that was asked after, and no other.
        match self.change_stage(class, Some(&bundle), |stage| stage.with(|stage| stage.switched = true)).await {
            Ok(()) => self.finish_switch(class).await.map(|_| ()),
            Err(Error::Store(why)) => Err(Error::Store(why)),
            Err(_) => Ok(()),
        }
    }

    /// Whether a renewal of `key` has got to asking the server for the switch, and not yet
    /// heard that it was made.
    pub(crate) async fn switch_asked_for(&self, class: Class, key: &str) -> Result<bool, Error> {
        Ok(self.stage(class).await?.is_some_and(|stage| stage.asked && !stage.switched && stage.old == key))
    }

    /// A renewal's note emptied, if it is still that renewal's, and the files fetched for it
    /// removed. (Emptied and not removed: a store has no step that removes a thing only if it
    /// is what it was, and another renewal's note must not go by accident.)
    async fn forget_renewal(&mut self, class: Class, stage: Option<&Stage>) -> Result<(), Error> {
        let Some(stage) = stage else { return Ok(()) };
        // (Told by its next key too: every renewal whose bundle is not registered yet names none.)
        let own = std::cell::Cell::new(true);
        let empty = |now: &Stage| {
            own.set(now.next == stage.next);
            (!own.get()).then(|| now.clone())
        };
        match self.change_stage(class, Some(&stage.upload.bundle), empty).await {
            Ok(()) if !own.get() => Ok(()),
            Ok(()) => {
                // The count begun for its next key, where that key was never put in place and nothing was
                // counted under it: nobody's.
                let current = self.store.get(&store::secret_name(class, &stage.parameters)).await.map_err(Error::Store)?.map(Zeroizing::new);
                if current.is_none_or(|key| tally::key_id(&key) != stage.next) {
                    tally::unbegin(&mut self.store, &store::count_name(class, &stage.parameters, &stage.next)).await?;
                }
                match &stage.onward {
                    Some(onward) => self.forget_files(onward).await,
                    None => Ok(()),
                }
            }
            Err(Error::Store(why)) => Err(Error::Store(why)),
            Err(_) => Ok(()),
        }
    }

    /// Whether the service holds the bundle of `stage`, a renewal's, in service and made of this device's
    /// parts: ready, not standing by, and with the digest of the parts the note says the service took from
    /// this device ([`Upload::own_digest`]). Never by its id alone: a registration's answer may have named
    /// another device's bundle, and the switch noted on it would make that bundle this device's.
    pub(crate) async fn renewal_in_service(&self, stage: &Stage) -> Result<bool, Error> {
        match self.api.bundle(&stage.upload.bundle).ask(&self.transport).await {
            Ok(held) => Ok(held.id == stage.upload.bundle && held.state == "ready" && !held.standby && held.digest.is_some() && held.digest == stage.upload.own_digest()),
            Err(Error::NotFound) => Ok(false),
            Err(other) => Err(other),
        }
    }

    pub(crate) async fn stage(&self, class: Class) -> Result<Option<Stage>, Error> {
        let noted = self.store.get(&store::of_class(class, STAGE)).await.map_err(Error::Store)?.map(Zeroizing::new);
        Ok(noted.and_then(|text| serde_json::from_slice(&text).ok()))
    }

    /// The renewal's note, where it is still `stage` (the same key and the same bundle, or none yet), changed
    /// to `next` in one step, or emptied. Whether it was.
    async fn note_over(&mut self, class: Class, stage: &Stage, next: Option<&Stage>) -> Result<bool, Error> {
        let mut same = false;
        let mut write = |kept: Option<&[u8]>| {
            same = kept.and_then(|kept| serde_json::from_slice::<Stage>(kept).ok()).is_some_and(|now| now.is_still(stage));
            match same {
                true => next.map_or(Vec::new(), |next| serde_json::to_vec(next).expect("plain data")),
                false => kept.unwrap_or_default().to_vec(),
            }
        };
        self.store.update(&store::of_class(class, STAGE), &mut write).await.map_err(Error::Store)?;
        Ok(same)
    }

    /// The renewal's note changed in one step of the store, if it is the one of `bundle`
    /// (`None`: if there is none). `change` says what it becomes, or `None` to empty it.
    /// [`another_program`]'s error where it is another renewal's.
    async fn change_stage(&mut self, class: Class, bundle: Option<&str>, change: impl Fn(&Stage) -> Option<Stage>) -> Result<(), Error> {
        let mut changed = false;
        let mut write = |kept: Option<&[u8]>| {
            let noted: Option<Stage> = kept.and_then(|kept| serde_json::from_slice(kept).ok());
            changed = noted.as_ref().map(|noted| noted.upload.bundle.as_str()) == bundle;
            match changed {
                true => change(&noted.unwrap_or_default()).map_or(Vec::new(), |stage| serde_json::to_vec(&stage).expect("plain data")),
                false => kept.unwrap_or_default().to_vec(),
            }
        };
        self.store.update(&store::of_class(class, STAGE), &mut write).await.map_err(Error::Store)?;
        match changed {
            true => Ok(()),
            false => Err(another_program()),
        }
    }

    /// Part `number` of the renewal's bundle `bundle` noted in the renewal's note as on its way, with the
    /// hash this device made for it ([`crate::upload::Share`]). Whether it is the caller's to send. A note
    /// that is another renewal's by now takes nothing, and the part goes: the renewal's next step finds
    /// whose it is.
    pub(crate) async fn renewals_part(&mut self, class: Class, bundle: &str, number: u32, sha256: &str, anyway: bool) -> Result<bool, Error> {
        let ours = std::cell::Cell::new(true);
        match self.change_stage(class, Some(bundle), |stage| stage.with(|stage| ours.set(takes(&mut stage.upload.taken, number, sha256, anyway)))).await {
            Ok(()) => Ok(ours.get()),
            Err(Error::Store(why)) => Err(Error::Store(why)),
            Err(_) => Ok(true),
        }
    }

    /// The next bundle completed, unless it is already.
    async fn complete_next(&mut self, stage: &mut Stage, chain: &Chain, secret: &Secret) -> Result<(), Error> {
        let held = self.api.bundle(&stage.upload.bundle).ask(&self.transport).await?;
        if held.id != stage.upload.bundle {
            return Err(crate::upload::answered_about_another(&stage.upload.bundle, &held.id));
        }
        let digest = match held.state.as_str() {
            "uploading" => self.completed(&stage.upload.bundle).await?,
            _ => held.digest,
        };
        // Whole before this program had made every part (another program of this device sent the others):
        // the hashes it lacks are made now, and nothing is sent.
        if stage.upload.own_digest().is_none() {
            stage.upload = crate::upload::hashes_made_again(&stage.upload, chain, secret, &stage.root).await?;
        }
        // The next key's bundle only where it is made of this device's parts: the switch, and every later
        // renewal of it, would take an answer's id for this device's ([`Upload::own_digest`]).
        if digest.is_none() || digest != stage.upload.own_digest() {
            return Err(crate::upload::not_these_parts(&stage.upload.bundle));
        }
        stage.upload.digest = digest;
        Ok(())
    }

    /// The next key drawn, with the root its bundle's seeds grow from, and noted, where there is no note yet:
    /// its count is begun before the note that anybody can carry this renewal on from, so whoever finishes it
    /// finds the count there, and begins none. (A key taken from a note has had its count since that note was
    /// written; begun again, it could start at nothing after another program had finished the renewal and
    /// counted under it. Where it is not there, the key is taken as used up, [`tally::from_before`].) The
    /// key's name, or `None` where another program noted one first.
    #[allow(clippy::too_many_arguments)]
    async fn note_next_key(&mut self, kept: &Kept, class: Class, chain: &Chain, old: &str, keys_before: u32, onward: Option<Onward>, free: bool) -> Result<Option<String>, Error> {
        let secret = Secret::fresh(chain.n);
        let root = Seeds::System.draw("the root of the next key bundle");
        let size = size_of_next(kept, chain, &secret, &root)?;
        let began = self.begins_sending(class, free).await?;
        let next = id_of(&secret);
        let count = store::count_name(class, chain.secret_id(), &next);
        tally::begin(&mut self.store, &count, keys_before).await?;
        let key = Zeroizing::new(secret.to_bytes());
        let stage = Stage {
            parameters: chain.secret_id().to_string(),
            old: old.to_string(),
            next: next.clone(),
            key: hex(&key),
            keys_before,
            root,
            upload: Upload { release: kept.name.clone(), params_sha256: chain.id().to_string(), size, seeds: SEEDS, key: Some(next.clone()), ..Upload::default() },
            standby: false,
            asked: false,
            switched: false,
            onward,
        };
        match self.change_stage(class, None, |_| Some(stage.clone())).await {
            Ok(()) => Ok(Some(next)),
            // Where it can't be written, or another's is there, the key drawn now is nobody's, and so is the
            // count begun for it; and where another's is there, what it took to begin is given back.
            // (Unless what is there is this very one: a store whose step was made, and that says it was not.)
            Err(Error::Server(_)) if self.stage(class).await?.is_some_and(|now| now.next == next) => Ok(Some(next)),
            Err(failed) => {
                let _ = tally::unbegin(&mut self.store, &count).await;
                match failed {
                    Error::Store(why) => Err(Error::Store(why)),
                    _ => self.begins_not(class, began).await.map(|()| None),
                }
            }
        }
    }

    /// The next key's bundle, registered to stand by, in what the renewal's note says of it: from the root
    /// that note has.
    async fn register_next(&mut self, kept: &Kept, class: Class, chain: &Chain, secret: &Secret, stage: &Stage) -> Result<Stage, Error> {
        let size = size_of_next(kept, chain, secret, &stage.root)?;
        // The bundle it renews: this device's own, as noted whole with the old key (on the parameters
        // the class goes on from, too, where it moves), or by an earlier version of the library, which
        // named no key, so that the switch takes the place of that one and of no other device's.
        let noted = self.store.get(&store::of_class(class, store::UPLOAD)).await.map_err(Error::Store)?;
        let renews = noted.and_then(|text| serde_json::from_slice::<Upload>(&text).ok()).filter(|upload| upload.done && upload.key.as_deref().is_none_or(|key| key == stage.old)).map(|upload| upload.bundle);
        // A standby goes only with the bundle it renews named: without one, the service would take the
        // account's one ready bundle of the class, which may be another device's, and the switch would
        // remove it. With none of its own known, the next key's bundle is registered as a first one is,
        // alongside the account's others, and replaces nothing.
        let first = |this: &Self| this.api.register_bundle_of(class.name(), size, chain.id(), &kept.model_name());
        let registered = match &renews {
            Some(renews) => match self.api.register_standby_of(class.name(), size, chain.id(), &kept.model_name(), Some(renews)).ask(&self.transport).await {
                // The bundle it renews is there no more (it was deleted there): there is nothing to stand
                // by, and this one is registered as a first one is.
                Err(Error::Refused(refusal)) if refusal.is("nothing_to_stand_by") => first(self).ask(&self.transport).await?,
                registered => registered?,
            },
            None => first(self).ask(&self.transport).await?,
        };
        let (part_size, parts) = cut(size, registered.part_size, registered.parts)?;
        // (Nothing of this device's is left beside it: the switch takes the place of the bundle it renews,
        // and where the service had none to stand by, that one was gone already.)
        let mut next = stage.clone();
        next.upload = Upload { bundle: registered.id, size, part_size, parts, ..stage.upload.clone() };
        next.standby = registered.standby;
        Ok(next)
    }

    /// Whether the renewal's note becomes another than `stage` while this program looks a few times.
    async fn renewal_changes(&self, class: Class, stage: &Stage) -> Result<bool, Error> {
        let noted = self.store.get(&store::of_class(class, store::UPLOAD)).await.map_err(Error::Store)?;
        let own = noted.and_then(|text| serde_json::from_slice::<Upload>(&text).ok()).map(|upload| upload.bundle).filter(|bundle| !bundle.is_empty());
        for look in 0..LOOKS {
            wait_for_look(look);
            // (Asked for the time it takes: what it says of the bundle in use is nothing to this.)
            if let Some(own) = &own {
                match self.api.bundle(own).ask(&self.transport).await {
                    Ok(_) | Err(Error::NotFound) => {}
                    Err(other) => return Err(other),
                }
            }
            if self.stage(class).await?.is_none_or(|now| !now.is_still(stage)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// [`Core`]'s turn of a job, by the note of the renewal that sends `bundle`.
    pub(crate) async fn renewals_turn(&mut self, class: Class, bundle: &str, count: &impl Fn(&mut u32)) -> Result<(), Error> {
        match self.change_stage(class, Some(bundle), |stage| stage.with(|stage| count(&mut stage.upload.turn))).await {
            Err(Error::Store(why)) => Err(Error::Store(why)),
            _ => Ok(()),
        }
    }
}

/// How large the next key's bundle is, or the error where the service takes none as large.
fn size_of_next(kept: &Kept, chain: &Chain, secret: &Secret, root: &[u8; 32]) -> Result<u64, Error> {
    if !chain.raw.is_empty() {
        return Err(Error::Unusable("the release's chain asks for keys this library doesn't make".into()));
    }
    let maker = KeyMaker::new(chain, secret, Seeds::for_bundle(root, chain, secret)).map_err(Error::Unusable)?;
    let size = KeyMaker::size(&maker.plan(Path::new("")).map_err(Error::Unusable)?);
    match size > kept.limits.bundle_bytes {
        true => Err(Error::Unusable(format!("the key bundle would be {size} bytes and the backend takes {}", kept.limits.bundle_bytes))),
        false => Ok(size),
    }
}

/// How often a renewal looks again at which bundle its note has.
const ROUNDS: usize = 32;

pub(crate) fn another_program() -> Error {
    Error::Server("another program on this device is renewing the same key, and this one left it to it".into())
}

/// Why a key with this count is due for renewal, or `None`.
fn due(class: Class, tally: &Tally) -> Option<String> {
    match tally.retired {
        Some(retired) => Some(retired.words()),
        // Padding included: the moment is then one a server can work out from what it saw go,
        // and says nothing of how much of it was padding.
        None if tally.pages + tally.padding >= renew_from(class) => Some(format!(
            "this device's secret key has sent {} of the {} pages one key is used for; its next key is being made and its keys sent, while this one goes on working",
            tally.pages + tally.padding,
            tally::budget_of(class)
        )),
        None => None,
    }
}
