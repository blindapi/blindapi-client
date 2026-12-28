//! Which sessions a device acts on. An account may have sessions of other devices open beside this
//! one's, each on its own bundle, and a session a device
//! takes for its own is one it seals pages for, counts them under its key for, and ends. So every
//! session the device acts on, from every call that brings one (opening, looking for the open one,
//! waiting for news of it, following it, the look before each page, ending it), goes through
//! [`Core::bound`], and through nothing else: the session names this device's own bundle (or, where a
//! renewal of this device's asked for a switch nobody has noted yet, that renewal's bundle, whole with this
//! device's parts), and where it was asked after by its id, it is that session. A session that names no
//! bundle is none of this device's, whatever else is true; and an answer about another session than the
//! one asked after is no answer about it. Neither is used, and nothing is sent or counted for it.
//!
//! One answer names no bundle and is taken: that the session asked after, by its id, is over. The service
//! names none for a session whose keys it has deleted (they kept their time, or a renewal took their
//! place), and a caller has to hear that its session ended, and why. It is only told: the look before a page
//! takes no such answer, and [`Core::end`] asks nothing for one.
//!
//! A session a caller hands in, to follow or to end, is told by the bundle it names and by nothing the object
//! remembers ([`Core::whose`]): any of this device's, for whichever kind of model, by the notes of its bundles
//! in the store. So it makes no difference which object, or which program on the store, opened the session or
//! heard of it first. The bundles that were this device's before a key change are in the notes too
//! ([`Upload::before`]): a session on one of them is still the device's own, though no page goes to it, and
//! what stands for it now is the session the device has open on the keys that took their place, if any.

use crate::class::Class;
use crate::device::Core;
use crate::error::Error;
use crate::gone;
use crate::store::{self, AsyncStore};
use crate::transport::AsyncTransport;
use crate::upload::Upload;
use crate::wire::Session;

/// What a session answer is an answer to.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Asked<'a> {
    /// A session opened, or looked for: whichever the service names, if it is this device's.
    Any,
    /// The session with this id, asked after by it: that one, and no other.
    Id(&'a str),
}

/// Whose keys a session is on, where they are this device's ([`Core::whose`]).
pub(crate) struct Whose {
    /// The class they are of (none only for a bundle a test holds).
    pub(crate) class: Option<Class>,
    /// This device's bundle of that class now, if it has one whole.
    pub(crate) own: Option<String>,
    /// The session is on that one, and not on one that was the device's before it.
    pub(crate) now: bool,
}

/// The error where the service, asked about the session `asked`, answers about `answered`.
pub(crate) fn another_session(asked: &str, answered: &str) -> Error {
    Error::Backend(format!("asked about the session {asked}, the service answered about {answered}"))
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// The class of this device's model, where it is set up, and its own bundle of that class, which its
    /// sessions are with. None where it has none (not set up, or no bundle of its key noted).
    pub(crate) async fn session_bundle(&self) -> Result<Option<(Option<Class>, String)>, Error> {
        let class = match self.store.get(&self.kept_as(store::RELEASE)).await.map_err(Error::Store)? {
            Some(_) => Some(self.kept_release().await?.class()?),
            None => None,
        };
        let own = match class {
            Some(class) => self.in_use_bundle(class).await?,
            None => None,
        };
        // (For the packages' tests: the bundle a device is told to hold, set up or not.)
        #[cfg(feature = "test-only")]
        let own = self.held_for_tests.clone().or(own);
        Ok(own.map(|own| (class, own)))
    }

    /// `session`, an answer of the service's to `asked`, where it is one this device acts on: it names
    /// `own`, this device's bundle of `class`, or the bundle of a renewal of this device's whose switch the
    /// service made and nobody noted yet; and asked after by its id, it is that session (which may be over,
    /// and then name no bundle, or one that was this device's: the module's first comment). Otherwise the
    /// error ([`gone::NOT_OURS`] for its bundle, the other for its id), and nothing of it is used.
    pub(crate) async fn bound(&self, class: Option<Class>, own: &str, asked: Asked<'_>, session: Session) -> Result<Session, Error> {
        if let Asked::Id(id) = asked {
            if session.id != id {
                return Err(another_session(id, &session.id));
            }
        }
        let is_own = match (session.bundle.as_deref(), class) {
            (Some(bundle), _) if bundle == own => true,
            // (A task in a shape asks nothing that would show which pages are real.)
            (Some(bundle), Some(class)) if !self.shaped => self.unnoted_switch_to(class, bundle).await?,
            _ => false,
        };
        // Over: heard, where it names no bundle, or one of this device's.
        let heard = !is_own && matches!(asked, Asked::Id(_)) && session.is_over() && (session.bundle.is_none() || self.whose(&session).await?.is_some());
        match is_own || heard {
            true => Ok(session),
            false => Err(gone::not_ours()),
        }
    }

    /// Whose keys `session` is on, by the bundle it names, where that is one of this device's: its bundle of a
    /// class of model, one it had before a key change, or that of a renewal whose switch the service made and
    /// nobody noted yet. `None` for another device's session, and for one that names no bundle.
    pub(crate) async fn whose(&self, session: &Session) -> Result<Option<Whose>, Error> {
        let Some(bundle) = session.bundle.as_deref() else { return Ok(None) };
        #[cfg(feature = "test-only")]
        if self.held_for_tests.as_deref() == Some(bundle) {
            return Ok(Some(Whose { class: None, own: Some(bundle.to_string()), now: true }));
        }
        for class in Class::ALL {
            let noted = self.store.get(&store::of_class(class, store::UPLOAD)).await.map_err(Error::Store)?;
            let noted = noted.and_then(|text| serde_json::from_slice::<Upload>(&text).ok());
            let own = noted.as_ref().filter(|noted| noted.done).map(|noted| noted.bundle.clone());
            let of = |own: Option<String>, now: bool| Ok(Some(Whose { class: Some(class), own, now }));
            if own.as_deref() == Some(bundle) {
                return of(own, true);
            }
            if self.unnoted_switch_to(class, bundle).await? {
                return of(Some(bundle.to_string()), true);
            }
            if noted.is_some_and(|noted| noted.bundles_until_now().iter().any(|before| before == bundle)) {
                return of(own, false);
            }
        }
        Ok(None)
    }

    /// The session that stands now for one on keys this device has renewed since: the one it has open on the
    /// bundle that took their place. `None` where there is none.
    pub(crate) async fn in_its_place(&self, whose: &Whose) -> Result<Option<Session>, Error> {
        let Some(own) = &whose.own else { return Ok(None) };
        self.open_on(whose.class, own).await
    }

    /// The open session on `own`, this device's bundle of `class`, if there is one.
    pub(crate) async fn open_on(&self, class: Option<Class>, own: &str) -> Result<Option<Session>, Error> {
        let session = match self.api.current_session_on(own).ask(&self.transport).await {
            Ok(session) => session,
            Err(Error::NotFound) => return Ok(None),
            Err(other) => return Err(other),
        };
        // Any other is none of this device's.
        match self.bound(class, own, Asked::Any, session).await {
            Ok(session) => Ok(Some(session)),
            Err(Error::Refused(refusal)) if refusal.is(gone::NOT_OURS) => Ok(None),
            Err(other) => Err(other),
        }
    }

    /// Whether `bundle` is that of a renewal of this device's that asked for the switch, which the service
    /// made and nobody has noted yet: in the renewal's note, read once, and in service with the digest of
    /// this device's parts (the renewal's id alone proves nothing). The next request notes the switch
    /// before it seals anything.
    async fn unnoted_switch_to(&self, class: Class, bundle: &str) -> Result<bool, Error> {
        let Some(stage) = self.stage(class).await? else { return Ok(false) };
        if stage.asked_for() != Some(bundle) {
            return Ok(false);
        }
        self.renewal_in_service(&stage).await
    }
}
