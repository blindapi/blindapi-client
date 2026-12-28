//! The device for a program that may wait where it stands: Rust, the command-line program,
//! the Python package. [`Device`] is [`Core`] with every call run to its end.
//!
//! The library's calls are written once, as futures over an [`AsyncTransport`] and an
//! [`AsyncStore`](crate::store::AsyncStore) ([`Core`]): first run, sessions, a step, a text,
//! a text's label, the rest of the keys, and with them every count and check that protects
//! a key. A [`Transport`] and a [`Store`] answer at once, so here each future is finished by
//! the time it is first asked, and [`Device`] hands back its value. A browser, which cannot
//! wait, drives the same [`Core`] with its own requests and storage; it writes none of the
//! sequence again, so it cannot leave a count or a check out.
//!
//! What each call does is said where it is written: the method of the same name on
//! [`Core`].
//!
//! [`AsyncTransport`]: crate::transport::AsyncTransport

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use crate::api::{Api, Session, Token, Usage};
use crate::device::{Core, Progress};
use crate::embed::{Embedding, Known};
use crate::error::Error;
#[cfg(not(target_arch = "wasm32"))]
use crate::gone::Mend;
use crate::rotation::{Renewal, Renewed};
use crate::signin::{SignInOffer, SignedIn};
use crate::store::Store;
use crate::task::{Look, Step, Task};
use crate::text::{Found, TextProgress, TextTask};
use crate::transport::Transport;
use crate::upload::{Held, RestOutcome};
use crate::vectors::{Label, Sorted, Taught};

/// A future over a transport and a store that answer at once, run to its end.
pub(crate) fn finished<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    match future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => unreachable!("a transport and a store that answer at once leave nothing to wait for"),
    }
}

/// A device: an account on a service, a place to keep things, and the calls a developer
/// makes, each of which returns when it is done.
pub struct Device<T: Transport, S: Store>(Core<T, S>);

impl<T: Transport, S: Store> Device<T, S> {
    /// `backend` is the service's address; `store` is where this device keeps its secret
    /// key and the rest (see [`crate::store`]).
    pub fn new(backend: &str, transport: T, store: S) -> Result<Device<T, S>, Error> {
        Core::new(backend, transport, store).map(Device)
    }

    /// See [`Core::keys_at_once`].
    pub fn keys_at_once(self) -> Device<T, S> {
        Device(self.0.keys_at_once())
    }

    /// See [`Core::for_model`].
    pub fn for_model(self, model: &str) -> Device<T, S> {
        Device(self.0.for_model(model))
    }

    /// The same device as the futures it is made of.
    pub fn core(&mut self) -> &mut Core<T, S> {
        &mut self.0
    }

    /// See [`Core::with_clock`].
    pub fn with_clock(self, clock: fn() -> f64) -> Device<T, S> {
        Device(self.0.with_clock(clock))
    }

    /// See [`Core::show_on`].
    pub fn show_on(&mut self, shown: Option<crate::shown::Shown>) {
        self.0.show_on(shown);
    }

    pub fn api(&self) -> &Api {
        self.0.api()
    }

    pub fn store(&self) -> &S {
        self.0.store()
    }

    /// See [`Core::store_mut`].
    pub fn store_mut(&mut self) -> &mut S {
        self.0.store_mut()
    }

    pub fn transport(&self) -> &T {
        self.0.transport()
    }

    /// See [`Core::sign`].
    pub fn sign(&mut self, token: Token) {
        self.0.sign(token)
    }

    /// See [`Core::token`].
    pub fn token(&self) -> Option<&Token> {
        self.0.token()
    }

    /// See [`Core::begin_sign_in`]: signing in from a browser, which is how a person signs
    /// a device in.
    pub fn begin_sign_in(&self, name: &str) -> Result<SignInOffer, Error> {
        finished(self.0.begin_sign_in(name))
    }

    /// See [`Core::keep_sign_in`].
    pub fn keep_sign_in(&mut self) -> Result<Option<String>, Error> {
        finished(self.0.keep_sign_in())
    }

    /// See [`Core::finish_sign_in`]. It waits where it stands between two asks; `tell`
    /// hears the seconds the code still works for.
    pub fn finish_sign_in(&mut self, offer: &SignInOffer, tell: impl FnMut(u64)) -> Result<SignedIn, Error> {
        finished(self.0.finish_sign_in(offer, async |seconds| std::thread::sleep(std::time::Duration::from_secs(seconds)), tell))
    }

    pub fn sign_out(&mut self) -> Result<(), Error> {
        finished(self.0.sign_out())
    }

    /// See [`Core::set_up`].
    pub fn set_up(&mut self, tell: impl FnMut(Progress)) -> Result<(), Error> {
        finished(self.0.set_up(tell))
    }

    /// See [`Core::load`].
    pub fn load(&mut self) -> Result<(), Error> {
        finished(self.0.load())
    }

    /// See [`Core::release`].
    pub fn release(&mut self) -> Result<&str, Error> {
        finished(self.0.release())
    }

    /// See [`Core::session`].
    pub fn session(&self, tell: impl FnMut(&Session)) -> Result<Session, Error> {
        finished(self.0.session(tell))
    }

    /// See [`Core::current_session`].
    pub fn current_session(&self) -> Result<Option<Session>, Error> {
        finished(self.0.current_session())
    }

    /// See [`Core::hold_bundle_for_tests`]: in a build with the `test-only` feature alone.
    #[cfg(feature = "test-only")]
    pub fn hold_bundle_for_tests(&mut self, bundle: &str) {
        self.0.hold_bundle_for_tests(bundle)
    }

    /// See [`Core::open_session`].
    pub fn open_session(&self) -> Result<Session, Error> {
        finished(self.0.open_session())
    }

    /// See [`Core::follow`].
    pub fn follow(&self, session: &Session) -> Result<Session, Error> {
        finished(self.0.follow(session))
    }

    /// See [`Core::end`].
    ///
    /// Where a task in a shape still owes padding pages they are sent first
    /// ([`crate::shape`]), so this returns when the last of them has gone.
    pub fn end(&mut self, session: &Session) -> Result<(), Error> {
        #[cfg(not(target_arch = "wasm32"))]
        self.pay(session, crate::shape::Shape::default())?;
        finished(self.0.end(session))
    }

    /// See [`Core::step`].
    pub fn step(&mut self, session: &Session, task: &mut Task, snapshot: &str, look: &mut dyn Look) -> Result<Step, Error> {
        // A task in a shape goes by its own clock ([`crate::shape`]); a thread that keeps it
        // to the shape goes by the same one ([`crate::pace::Keeper`]).
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(mut clock) = task.clock() {
            return finished(self.0.step_in_shape(session, task, snapshot, look, &mut clock));
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.pay(session, crate::shape::Shape::default())?;
        finished(self.0.step(session, task, snapshot, look))
    }

    /// See [`Core::text`].
    pub fn text(&mut self, session: &Session, text: &str, tell: impl FnMut(TextProgress)) -> Result<Found, Error> {
        finished(self.0.text(session, text, tell))
    }

    /// See [`Core::known_text`]: the incomplete result a text had before.
    pub fn known_text(&mut self, text: &str) -> Result<Option<Found>, Error> {
        finished(self.0.known_text(text))
    }

    /// See [`Core::text_again_by_hand`]: for a person, one text at a time, and never in a loop.
    pub fn text_again_by_hand(&mut self, session: &Session, text: &str, tell: impl FnMut(TextProgress)) -> Result<Found, Error> {
        finished(self.0.text_again_by_hand(session, text, tell))
    }

    /// See [`Core::text_task`].
    pub fn text_task(&mut self, session: &Session, task: &mut TextTask, tell: impl FnMut(TextProgress)) -> Result<Found, Error> {
        finished(self.0.text_task(session, task, tell))
    }

    /// See [`Core::usage`].
    pub fn usage(&self) -> Result<Usage, Error> {
        finished(self.0.usage())
    }

    /// See [`Core::send_rest`].
    pub fn send_rest(&mut self, tell: impl FnMut(Progress)) -> Result<RestOutcome, Error> {
        finished(self.0.send_rest(tell))
    }

    /// See [`Core::send_rest_again`].
    pub fn send_rest_again(&mut self, tell: impl FnMut(Progress)) -> Result<RestOutcome, Error> {
        finished(self.0.send_rest_again(tell))
    }

    /// See [`Core::keys_held`].
    pub fn keys_held(&self) -> Result<Option<Held>, Error> {
        finished(self.0.keys_held())
    }

    /// See [`Core::teach`].
    pub fn teach(&mut self, session: &Session, name: &str, labels: &[Label], tell: impl FnMut(TextProgress)) -> Result<Taught, Error> {
        finished(self.0.teach(session, name, labels, tell))
    }

    /// See [`Core::classify`].
    pub fn classify(&mut self, session: &Session, name: &str, text: &str, most: usize) -> Result<Option<Sorted>, Error> {
        finished(self.0.classify(session, name, text, most))
    }

    /// See [`Core::known_to_have_no_label`].
    pub fn known_to_have_no_label(&mut self, name: &str, text: &str) -> Result<bool, Error> {
        finished(self.0.known_to_have_no_label(name, text))
    }

    /// See [`Core::classify_again_by_hand`]: for a person, one text at a time, and never in a loop.
    pub fn classify_again_by_hand(&mut self, session: &Session, name: &str, text: &str, most: usize) -> Result<Option<Sorted>, Error> {
        finished(self.0.classify_again_by_hand(session, name, text, most))
    }

    /// See [`Core::embed`]: a text's vector as it may leave the device.
    pub fn embed(&mut self, session: &Session, text: &str) -> Result<Option<Embedding>, Error> {
        finished(self.0.embed(session, text))
    }

    /// See [`Core::embed_again_by_hand`]: for a person, one text at a time, and never in a loop.
    pub fn embed_again_by_hand(&mut self, session: &Session, text: &str) -> Result<Option<Embedding>, Error> {
        finished(self.0.embed_again_by_hand(session, text))
    }

    /// See [`Core::known`]: what the device knows of a text without a session.
    pub fn known(&mut self, text: &str) -> Result<Known, Error> {
        finished(self.0.known(text))
    }

    /// See [`Core::renewal_due`].
    pub fn renewal_due(&self) -> Result<Option<String>, Error> {
        finished(self.0.renewal_due())
    }

    /// See [`Core::set_up_by_itself`]: for a program whose keys the service refuses, not for a person.
    pub fn set_up_by_itself(&mut self, tell: impl FnMut(Progress)) -> Result<(), Error> {
        finished(self.0.set_up_by_itself(tell))
    }

    /// See [`Core::mend`], with this machine's time.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn mend(&mut self, code: &str) -> Result<Mend, Error> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs());
        finished(self.0.mend(code, now))
    }

    /// See [`Core::moved_on`].
    pub fn moved_on(&self) -> Result<Option<String>, Error> {
        finished(self.0.moved_on())
    }

    /// See [`Core::renew`]: this device's key renewed if it is due. It waits where it
    /// stands for the server to have the next keys prepared, unless `at_once`.
    pub fn renew(&mut self, at_once: bool, tell: impl FnMut(Renewal)) -> Result<Renewed, Error> {
        finished(self.0.renew(at_once, async |seconds| std::thread::sleep(std::time::Duration::from_secs(seconds)), tell))
    }

    /// See [`Core::check_text`]: what the call would refuse by itself, without a session.
    pub fn check_text(&mut self, text: &str) -> Result<(), Error> {
        finished(self.0.check_text(text))
    }

    /// See [`Core::check_teach`].
    pub fn check_teach(&mut self, name: &str, labels: &[Label]) -> Result<(), Error> {
        finished(self.0.check_teach(name, labels))
    }

    /// See [`Core::check_classify`].
    pub fn check_classify(&mut self, name: &str, text: &str) -> Result<(), Error> {
        finished(self.0.check_classify(name, text))
    }

    /// See [`Core::put_rest_off`].
    pub fn put_rest_off(&mut self) -> Result<(), Error> {
        finished(self.0.put_rest_off())
    }

    /// See [`Core::rest_waiting`].
    pub fn rest_waiting(&self) -> Result<bool, Error> {
        finished(self.0.rest_waiting())
    }

    /// See [`Core::check_text_again`].
    pub fn check_text_again(&mut self, text: &str) -> Result<(), Error> {
        finished(self.0.check_text_again(text))
    }

    /// See [`Core::check_classify_again`].
    pub fn check_classify_again(&mut self, name: &str, text: &str) -> Result<(), Error> {
        finished(self.0.check_classify_again(name, text))
    }

    /// See [`Core::check_embed_again`].
    pub fn check_embed_again(&mut self, text: &str) -> Result<(), Error> {
        finished(self.0.check_embed_again(text))
    }

    /// See [`Core::check_embed`].
    pub fn check_embed(&mut self, text: &str) -> Result<(), Error> {
        finished(self.0.check_embed(text))
    }

    /// See [`Core::session_now`].
    pub fn session_now<'a>(&'a self, session: &'a Session) -> &'a str {
        self.0.session_now(session)
    }

    /// See [`Core::labels`].
    pub fn labels(&self, name: &str) -> Result<Option<Vec<String>>, Error> {
        finished(self.0.labels(name))
    }

    /// See [`Core::forget`].
    pub fn forget(&mut self, name: &str) -> Result<(), Error> {
        finished(self.0.forget(name))
    }
}
