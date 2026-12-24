//! What the service's answers hold, as a device reads
//! them. Plain data: nothing here is a secret except a [`Link`]'s address and a
//! [`crate::api::Token`], and neither shows in `Debug` output.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;

use crate::shown::took;

/// A storage link: one request, with exactly this method, address and headers and no
/// account's token, moves one object. Its address is the whole permission, so `Debug`
/// leaves it out.
#[derive(Clone, Deserialize, PartialEq)]
pub struct Link {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub expires_at: String,
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Link({} until {})", self.method, self.expires_at)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ReleaseFile {
    pub sha256: String,
    pub size: u64,
    pub download: Link,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, serde::Serialize)]
pub struct Limits {
    pub bundle_bytes: u64,
    pub page_ciphertexts: u64,
    pub page_bytes: u64,
    /// The longest a waiting call waits.
    pub wait_seconds: f64,
}

/// A model in service and its chain.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Release {
    /// The model with its number: `tacet-1`.
    pub name: String,
    /// The model without its number, as calls name it: `tacet`.
    pub model: String,
    /// The class of secret key the service has the model in (`actions`, `spans`,
    /// `embeddings`): its bookkeeping, which says which of an account's bundles the model's
    /// sessions run on. A device takes its class from its own table
    /// ([`crate::class::Class`]) and refuses a release that states another.
    #[serde(default)]
    pub class: Option<String>,
    /// The chain it is on: the SHA-256 of its `params.txt`. Models of one class on one chain
    /// take the same key bundle.
    pub chain: String,
    pub params: ReleaseFile,
    pub client_model: ReleaseFile,
    /// The size of one fresh ciphertext, when `params.txt` says what one is.
    pub ciphertext_bytes: Option<u64>,
    pub limits: Limits,
    /// For a release that takes a bundle's keys in two uploads: the second `params.txt`,
    /// the release's own but for a shorter `full` line, whose keys a device may send first.
    #[serde(default)]
    pub first: Option<First>,
}

/// The file whose keys are a release's first upload. Held to the device's own list like any `params.txt`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct First {
    /// The SHA-256 of that file: the chain the first part is registered for.
    pub chain: String,
    pub params: ReleaseFile,
}

/// A part of a bundle that the service holds whole, with the SHA-256 it was stated with.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Arrived {
    pub number: u32,
    pub sha256: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Bundle {
    pub id: String,
    /// `uploading` or `ready`.
    pub state: String,
    /// The class of model its keys are for, as the service has it. Nothing is taken from
    /// it: a device knows its own bundles by the ids it was given.
    #[serde(default)]
    pub class: Option<String>,
    /// The chain its keys are for: the SHA-256 of that chain's `params.txt`. Every model
    /// of its class on the chain takes it.
    pub chain: String,
    pub size: u64,
    pub part_size: u64,
    pub parts: u32,
    /// What names its contents: the SHA-256 of its parts' SHA-256s in order, each as 32
    /// bytes. `None` until every part's has been stated.
    pub digest: Option<String>,
    /// While it is being uploaded: the parts that have arrived.
    #[serde(default)]
    pub arrived: Vec<Arrived>,
    /// While it is being uploaded: the account's ready bundle, which completing this one
    /// replaces. An account has one a class, so these are another device's keys for the class,
    /// or this device's for another chain.
    #[serde(default)]
    pub replaces: Option<String>,
    /// On the answer that completes it: the bundle it replaced.
    #[serde(default)]
    pub replaced: Option<String>,
    /// It was registered to stand by: completing it replaces nothing, and it takes the
    /// current bundle's place only when the device says so. `false` from a service that knows no such thing.
    #[serde(default)]
    pub standby: bool,
    /// For a bundle that stands by: when the service had it ready, or `None`.
    #[serde(default)]
    pub prepared: Option<String>,
    pub created_at: String,
    pub completed_at: Option<String>,
    /// The chains its keys are whole for: its own, and once a rest has arrived the one
    /// the rest completes it for. Empty from a service that does not say.
    #[serde(default)]
    pub serves: Vec<String>,
    /// The rest of its keys, when one has been registered: the keys a release's whole
    /// `params.txt` asks for and this bundle's own does not.
    #[serde(default)]
    pub rest: Option<Rest>,
}

impl Bundle {
    /// Whether its keys are whole for `chain`. A service that lists nothing under `serves`
    /// knows bundles of one file only: such a bundle serves its own chain.
    pub fn serves(&self, chain: &str) -> bool {
        match self.serves.is_empty() {
            true => self.state == "ready" && self.chain == chain,
            false => self.serves.iter().any(|served| served == chain),
        }
    }
}

/// The second upload of a bundle's keys.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Rest {
    /// `uploading`, `ready`, or `refused`: it arrived and could not be used, and was
    /// deleted.
    pub state: String,
    /// The chain it completes the bundle for: the release's own.
    pub chain: String,
    pub size: u64,
    /// In parts of the bundle's `part_size`.
    pub parts: u32,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
    /// While it is being uploaded: the parts that have arrived.
    #[serde(default)]
    pub arrived: Vec<Arrived>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PartLink {
    pub number: u32,
    pub size: u64,
    pub upload: Link,
}

/// Where a session is, as far as a device does something else for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState {
    /// Waiting for its turn; [`Session::reason`] says why, where there is more to say.
    Queued,
    /// Being made ready. Also whatever else a service may say that is none of the others.
    Starting,
    Ready,
    Ended,
    Failed,
}

/// Why a session waits, ended or failed, as far as a caller does something else for it.
/// Whatever is not one of these is [`Reason::Service`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The service is short of capacity.
    Capacity,
    /// Nothing was sent for a while.
    Idle,
    /// Somebody ended it from this account.
    EndedByAccount,
    /// Other keys of this account took the place of the ones it used.
    KeysReplaced,
    KeysRemoved,
    /// The service has deleted them.
    KeysExpired,
    /// The account may not use BlindAPI any more.
    AccessRemoved,
    /// The account reached a limit of its own.
    AccountLimit,
    /// Something on the service's side.
    Service,
}

impl Reason {
    const ALL: [Reason; 9] = [
        Reason::Capacity,
        Reason::Idle,
        Reason::EndedByAccount,
        Reason::KeysReplaced,
        Reason::KeysRemoved,
        Reason::KeysExpired,
        Reason::AccessRemoved,
        Reason::AccountLimit,
        Reason::Service,
    ];

    /// The reason in one word, for a caller in another language.
    pub fn word(self) -> &'static str {
        match self {
            Reason::Capacity => "capacity",
            Reason::Idle => "idle",
            Reason::EndedByAccount => "ended_by_account",
            Reason::KeysReplaced => "keys_replaced",
            Reason::KeysRemoved => "keys_removed",
            Reason::KeysExpired => "keys_expired",
            Reason::AccessRemoved => "access_removed",
            Reason::AccountLimit => "account_limit",
            Reason::Service => "service",
        }
    }

    /// `None` for no word, and [`Reason::Service`] for one that is not in the list.
    fn of(word: &str) -> Option<Reason> {
        (!word.is_empty()).then(|| Reason::ALL.into_iter().find(|reason| reason.word() == word).unwrap_or(Reason::Service))
    }
}

/// An open session with a model, or one that is over.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(from = "SessionAsSent")]
pub struct Session {
    pub id: String,
    /// The release whose model it is with.
    pub release: Option<String>,
    pub state: SessionState,
    /// Goes up with every change.
    pub revision: u64,
    pub reason: Option<Reason>,
    /// About how many seconds until it is ready, where the service says.
    pub estimate: Option<f64>,
    pub created_at: String,
    pub ready_at: Option<String>,
    pub idle_ends_at: Option<String>,
    pub ended_at: Option<String>,
    /// The plan the account is on, as the service says it: `on_demand` (what an answer
    /// that says nothing means) or `enterprise`. Only for wording a wait: nothing a device
    /// does rests on it.
    pub plan: Option<String>,
    /// The key bundle the session computes with, where the service says.
    pub bundle: Option<String>,
    /// The request that gave it made it (`201`), where it was not open already.
    pub created: bool,
    /// What the service said was neither that it waits nor that it starts: it is on its way,
    /// and that is all there is to say of it.
    under_way: bool,
    /// Set by the library on the first news of a session that has to be waited for
    /// ([`crate::Core::session`]): [`Session::describe`] then says, once, what the wait is.
    pub explain_wait: bool,
    /// Set by the library on a session it opened because this device's key had just changed:
    /// what is waited for then is the new key.
    pub switching: bool,
    /// Set by the library where the estimate is longer than one it has said already for this
    /// session: a time that goes up reads as a fault, so that is said in words.
    pub slower: bool,
}

/// A session as it arrives: more or less of it, from a service that is older or newer than
/// this library.
#[derive(Deserialize)]
struct SessionAsSent {
    id: String,
    #[serde(default)]
    release: Option<String>,
    state: String,
    revision: u64,
    #[serde(default)]
    reason: Option<String>,
    /// The reason in the words of this library, where the service gives it.
    #[serde(default)]
    reason_kind: Option<String>,
    #[serde(default)]
    estimate: Option<Seconds>,
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    ready_at: Option<String>,
    #[serde(default)]
    idle_ends_at: Option<String>,
    #[serde(default)]
    ended_at: Option<String>,
    #[serde(default)]
    plan: Option<String>,
    #[serde(default)]
    bundle: Option<String>,
}

/// A number of seconds, by itself or with more said of it.
#[derive(Deserialize)]
#[serde(untagged)]
enum Seconds {
    Plain(f64),
    Said { seconds: f64 },
}

impl From<SessionAsSent> for Session {
    fn from(sent: SessionAsSent) -> Session {
        let (state, under_way) = match sent.state.as_str() {
            "queued" => (SessionState::Queued, false),
            "starting" => (SessionState::Starting, false),
            "ready" => (SessionState::Ready, false),
            "ended" => (SessionState::Ended, false),
            "failed" => (SessionState::Failed, false),
            // A state this library does not know is a step on the way, unless it is over.
            _ if sent.ended_at.is_some() => (SessionState::Ended, false),
            _ => (SessionState::Starting, true),
        };
        let word = |word: &Option<String>| word.as_deref().and_then(Reason::of);
        Session {
            id: sent.id,
            release: sent.release,
            state,
            revision: sent.revision,
            reason: word(&sent.reason_kind).or_else(|| word(&sent.reason)),
            // (Not one that nobody could mean: below nothing, or longer than a day.)
            estimate: sent
                .estimate
                .map(|seconds| match seconds {
                    Seconds::Plain(seconds) | Seconds::Said { seconds } => seconds,
                })
                .filter(|seconds| (0.0..=86_400.0).contains(seconds)),
            created_at: sent.created_at,
            ready_at: sent.ready_at,
            idle_ends_at: sent.idle_ends_at,
            ended_at: sent.ended_at,
            plan: sent.plan,
            bundle: sent.bundle,
            created: false,
            under_way,
            explain_wait: false,
            switching: false,
            slower: false,
        }
    }
}

/// `, about N s to go`.
fn to_go(seconds: f64) -> String {
    format!(", about {seconds:.0} s to go")
}

/// Where to ask about the enterprise plan. The library's
/// own constant: nothing a server sends is shown as an address to write to.
pub const ENTERPRISE: &str = "https://blindapi.ai";

// What a person is told where a session does not start, or stops.
const SHORT: &str = "We're short of machines right now. This is a capacity problem on our side. We'll keep trying, and your request starts as soon as a machine is free.";
const STAYED_SHORT: &str = "No machine came free in time. This is a capacity problem on our side. Please try again later; nothing needs to be uploaded again.";
// (No promise about what was uploaded: this is also said where the library does not know what
// went wrong.)
const OUR_SIDE: &str = "Something went wrong on our side. Please try again.";
/// Where the library stops waiting by itself ([`crate::Core::session`]).
pub(crate) const TOO_LONG: &str = "The session took too long to get ready, so it was ended. Please try again later. If it happens again, update blindapi.";

/// A wait for a new key longer than this is said as minutes.
const MINUTES: f64 = 120.0;

impl Session {
    pub fn is_ready(&self) -> bool {
        self.state == SessionState::Ready
    }

    /// On its way, and past the wait for a machine as far as the library can tell.
    pub(crate) fn is_under_way(&self) -> bool {
        self.under_way || (self.state == SessionState::Queued && self.reason.is_some_and(|reason| reason != Reason::Capacity))
    }

    /// Over, one way or the other; a new one may be asked for.
    pub fn is_over(&self) -> bool {
        matches!(self.state, SessionState::Ended | SessionState::Failed)
    }

    /// [`Session::reason`] in one word ([`Reason::word`]), or nothing.
    pub fn reason_word(&self) -> &'static str {
        self.reason.map_or("", Reason::word)
    }

    /// What the wait at the start of a session is, in plain words, while it starts or the
    /// service takes up a key this device has just changed to; `None` in any other state. To
    /// be said once for a session, not at every piece of news: [`crate::Core::session`] sees
    /// to that for [`Session::describe`], and a caller that follows a session itself says it
    /// when it first gets one.
    pub fn cold_start(&self) -> Option<String> {
        let starting = match self.state {
            SessionState::Starting => !self.under_way,
            SessionState::Queued => self.reason.is_none(),
            _ => false,
        };
        if !starting {
            return None;
        }
        if self.switching {
            return Some(match self.estimate.is_some_and(|seconds| seconds > MINUTES) {
                true => "Switching to this device's new key. This request takes a few minutes. After that, requests take seconds.".into(),
                false => "Switching to this device's new key. This usually takes about a minute. After that, requests take seconds.".into(),
            });
        }
        // An account on the enterprise plan is told nothing about plans.
        if self.on_enterprise() {
            return None;
        }
        // Nor one on a plan this library does not know.
        if self.plan.as_deref().is_some_and(|plan| plan != "on_demand") {
            return Some("Starting a machine for this session. This takes a few minutes, once per session; after that, requests take seconds.".into());
        }
        Some(format!(
            "Starting a machine for this session. This takes a few minutes, once per session; after that, requests take seconds. You're on the on-demand plan, which doesn't keep a machine running between sessions. The enterprise plan keeps one ready, with no wait: contact us at {ENTERPRISE}."
        ))
    }

    /// One line on where the session is, for a person; before it, once for a session that has
    /// to be waited for, what that wait is ([`Session::cold_start`]).
    pub fn describe(&self) -> String {
        match (self.explain_wait, self.cold_start()) {
            (true, Some(wait)) => format!("{wait}\n{}", self.state_line()),
            _ => self.state_line(),
        }
    }

    pub(crate) fn on_enterprise(&self) -> bool {
        self.plan.as_deref() == Some("enterprise")
    }

    /// Why a session waits, ended or failed, in a sentence, where there is one for it.
    pub(crate) fn why(&self) -> Option<&'static str> {
        Some(match (self.state, self.reason?) {
            (SessionState::Queued, Reason::Capacity) => SHORT,
            (SessionState::Ended | SessionState::Failed, Reason::Capacity) => STAYED_SHORT,
            (SessionState::Ended | SessionState::Failed, reason) => match reason {
                Reason::Idle => "The session ended after a few minutes without a request.",
                Reason::EndedByAccount => "The session was ended from this account.",
                Reason::KeysReplaced => "The session ended because other keys of this account replaced the ones it used.",
                Reason::KeysRemoved => "The session ended because this account's keys were deleted. The next request makes and sends new ones.",
                Reason::KeysExpired => "The session ended because the service has deleted this account's keys, which it keeps for a limited time. The next request makes and sends new ones.",
                Reason::AccessRemoved => "The session ended because this account no longer has access to BlindAPI.",
                Reason::AccountLimit => "The session ended because this account reached its limit.",
                Reason::Capacity | Reason::Service => OUR_SIDE,
            },
            _ => return None,
        })
    }

    /// Why a session that is over is, for an error.
    pub(crate) fn why_over(&self) -> String {
        match (self.why(), self.state) {
            (Some(why), _) => why.to_string(),
            (None, SessionState::Failed) => OUR_SIDE.to_string(),
            (None, _) => "The session has ended.".to_string(),
        }
    }

    /// What is waited for, for a line that says only that it goes on, after so many seconds.
    pub(crate) fn still(&self, waited: f64) -> String {
        let what = match self.state {
            _ if self.switching => "waiting for the service to take up the new key",
            _ if self.is_under_way() => "getting your session ready",
            SessionState::Queued => "waiting for a machine",
            _ => "starting a machine",
        };
        format!("still {what}, {} so far", took(waited))
    }

    fn state_line(&self) -> String {
        if let Some(why) = self.why() {
            return why.to_string();
        }
        let mut text = match self.state {
            SessionState::Queued if self.switching => "waiting for the service to take up the new key",
            SessionState::Queued if self.reason.is_some() => "getting your session ready",
            SessionState::Queued => "waiting for a machine",
            SessionState::Starting if self.switching => "the service is taking up the new key",
            SessionState::Starting if self.under_way => "getting your session ready",
            SessionState::Starting if self.on_enterprise() => "starting a machine",
            // Worded so that nobody takes the seconds that follow for a request's time.
            SessionState::Starting => "starting a machine (once per session)",
            SessionState::Ready => "ready",
            SessionState::Ended | SessionState::Failed => return self.why_over(),
        }
        .to_string();
        if let (Some(seconds), false) = (self.estimate, self.is_ready()) {
            match self.slower {
                true => text.push_str(", slower than usual"),
                false => text.push_str(&to_go(seconds)),
            }
        }
        text
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PageState {
    Uploading,
    Queued,
    Computing,
    Done,
    Failed,
    #[serde(other)]
    Other,
}

/// A page as the service records it: sizes and times. Never its contents.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PageRecord {
    pub id: String,
    pub state: PageState,
    pub ciphertexts: u64,
    pub size: u64,
    pub reply_ciphertexts: u64,
    pub reply_size: Option<u64>,
    /// How long the service computed on it; `None` until it is done, and from a service that
    /// does not say.
    #[serde(default)]
    pub compute_seconds: Option<f64>,
    /// The streams the page's ciphertexts carried (a stream is 64 tokens, of a page or of a
    /// text's window, and a ciphertext carries one or two);
    /// `None` until the page is done, and from a service that does not count them.
    #[serde(default)]
    pub streams: Option<u64>,
    pub created_at: String,
    pub finished_at: Option<String>,
    /// Where to send the page's ciphertexts: on the answer that registers it.
    pub upload: Option<Link>,
    /// Where the reply is: once the page is done.
    pub download: Option<Link>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Totals {
    pub pages: u64,
    pub ciphertexts: u64,
    /// The streams served over all done pages; `None` from a service that does not count them.
    #[serde(default)]
    pub streams: Option<u64>,
    /// How long the service computed on all of them; `None` from one that does not say.
    #[serde(default)]
    pub compute_seconds: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Usage {
    pub totals: Totals,
    /// The last 200 finished pages, newest first.
    pub pages: Vec<PageRecord>,
}

/// A refusal: a stable code for a program (the accounts have their own) and words for a person.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Refusal {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub detail: String,
}

impl Refusal {
    pub fn is(&self, code: &str) -> bool {
        self.code == code
    }
}
