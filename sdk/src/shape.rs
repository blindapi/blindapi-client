//! A form task whose traffic has one shape, whatever comes back: the same number of pages,
//! each of the same size, at the same pace. A mode of the library, for a caller who asks
//! for it ([`Task::in_shape`]); off otherwise ([`BY_DEFAULT`]).
//!
//! Why. How many pages a form task sends, how large they are and when they come follow from
//! what the replies said. A server cannot read a page, but it computes the replies, so it
//! can steer them: the budget and the count of failed replies ([`crate::tally`]) bound what
//! it learns from replies that fail, and not what it learns from a task that goes on for
//! three pages instead of two. A task in a shape sends what the shape says and nothing that
//! depends on a reply.
//!
//! What a task in a shape does:
//!
//! * **Size.** Every page is the shape's number of streams (a stream is what the model reads
//!   at a time, 64 tokens of Scribe-1's). A shorter page is filled with whole streams of one
//!   token ([`FILLER`]), which a model that reads one way never lets reach the page before
//!   them. A page longer than the shape is not sent: the task stops for the caller
//!   ([`Stop::PageTooLong`]), and its traffic goes on as any task's.
//! * **Number.** The slots the task does not use are filled with padding pages: the same
//!   requests with the same number of bytes, ciphertexts of the same make under the same
//!   key, which nobody without the key can tell from a page. Their replies are fetched and
//!   dropped unread, so nothing is judged by them and the key's budget does not count them.
//!   The caller has its result as soon as there is one; the padding goes on after it.
//! * **Pace.** A page's first request goes a fixed time after the last page's reply had
//!   arrived ([`Shape::every`]), and not before. A caller that is not ready by then gives up
//!   its slot to a padding page, if somebody is there to send one ([`Pace`] says who).
//! * **The debt.** What a task owes is written in the device's store before its first page
//!   goes, and struck off a page at a time. A caller that walks away and a program that is
//!   stopped leave it there, and the device pays it before it sends another page under a key
//!   of this class. It is the device's own note: nothing a server sends is read for the
//!   shape, the pace or the debt, and nothing it sends ends them early.
//!
//! What it does not do, to be said wherever the mode is offered:
//!
//! 1. A page that is not ready at its moment has lost its slot to padding. A site that takes
//!    longer than the pace between two pages therefore uses the shape up, and the task ends
//!    at its step limit with the form half filled. [`EVERY`] is meant for what happens
//!    within a page, and can be too short where a step opens another. A caller with a slow site
//!    gives the shape more pages or more seconds, before the task.
//! 2. The pace needs somebody to send at the deadline while the caller is still busy in the
//!    browser. On a computer a thread does ([`crate::pace::Keeper`]). A program that has none,
//!    or a computer that is too slow or asleep, is seen to be late, and a run of late pages
//!    says that they were real.
//! 3. It covers form tasks and a model that reads one way. How many tasks there are and when
//!    they start is the user's and is seen.
//! 4. It closes the wire and nothing else. A site that tells the server what happened in the
//!    browser tells it which step did what.
//! 5. An error of the server's own (a page it fails, a session it ends) is its to see. A
//!    page that failed that way has had its slot; the task goes on with the ones left.
//! 6. A key that three failed replies retired is renewed before the next task, which the
//!    server sees as it does in every mode ([`crate::rotation`]). The task in which it
//!    happened still sends its whole shape: the padding that is left is sealed under the
//!    retired key, whose replies are not opened any more.

use blindapi_page::model::{ClientModel, MAX_STREAMS};
use blindapi_page::Answer;
use serde::{Deserialize, Serialize};

use crate::api::Session;
use crate::class::Class;
use crate::device::{id_of, Core};
use crate::error::Error;
use crate::model_files::ModelFile;
use crate::step::{Keys, Sealed};
use crate::store::{self, AsyncStore};
use crate::tally;
use crate::task::{AsyncLook, Next, Seen, Step, Stop, Task};
use crate::transport::AsyncTransport;

/// Whether a task has a shape that its caller did not ask for. `None`: only for a caller
/// who does. The one place to change if it should be otherwise.
pub const BY_DEFAULT: Option<Shape> = None;

/// The token a page is filled up with past its own last ciphertext: the filler token of the
/// text models' files. It changes no label.
pub const FILLER: u32 = 2;

/// What a padding page says, before the filler that fills it up: a made-up form that is
/// done, as a prompt says it. Nobody ever reads the answer. It is a page like any other and
/// not filler alone, so that a padding page is computed as a page is.
pub const PADDING_PAGE: &str = "TASK: Check out on Northwind with my saved address and card.\n\nLOGIN: username\n\nPAGE:\n# Order placed. Thank you!\n\nLAST:\nclick e2\n\nFIELDS:\nDONE?";

/// The seconds between a page's reply and the next page, unless the caller says.
pub const EVERY: u32 = 3;

/// What a task's traffic is, whatever comes back. Chosen before the task's first page and
/// never changed after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    /// The pages of every task.
    pub pages: u32,
    /// The streams of every page.
    pub streams: u32,
    /// The seconds between a page's reply and the next page. A page of the caller's that is
    /// not ready by then loses its slot to padding.
    pub every: u32,
}

impl Default for Shape {
    /// Four pages of four streams, which is room for most forms.
    fn default() -> Shape {
        Shape { pages: 4, streams: 4, every: EVERY }
    }
}

impl Shape {
    /// The default shape with other numbers of pages and streams: `Shape::of(3, 2)` for
    /// sign-ins, `Shape::of(4, 8)` for long forms.
    pub fn of(pages: u32, streams: u32) -> Shape {
        Shape { pages, streams, ..Shape::default() }
    }
}

/// When a page may go: once the pause since the last reply is over, one page at a time.
/// Who waits, and how, is the place's own (a thread's sleep, a browser's timer).
pub trait Pace {
    /// Wait for the next page's moment. `real` is a page of the task's own: where one and a
    /// padding page wait for the same moment the real one has it, and `false` comes back to
    /// the other.
    fn turn(&mut self, real: bool) -> impl std::future::Future<Output = bool>;
    /// The page that had the last turn has its reply, or has failed: the pause begins.
    fn over(&mut self);
}

/// What a class's last task in a shape still owes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Owed {
    /// Which task: its own random name.
    task: String,
    left: u32,
    streams: u32,
}

const OWED: &str = "owed.json";

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// [`Core::step`] for a task that has a shape: the page goes at the pace's next moment,
    /// filled to the shape's size. What an earlier task still owes is paid first.
    ///
    /// The rest of the shape is sent by [`Core::pad`], beside the caller and after it.
    pub async fn step_in_shape(
        &mut self,
        session: &Session,
        task: &mut Task,
        snapshot: &str,
        look: &mut (impl AsyncLook + ?Sized),
        pace: &mut impl Pace,
    ) -> Result<Step, Error> {
        let shape = task.shape().ok_or_else(|| Error::Unusable("this task was given no shape".into()))?;
        if shape.pages == 0 || !(1..=MAX_STREAMS as u32).contains(&shape.streams) {
            return Err(Error::Unusable(format!("a shape has one page or more, of 1 to {MAX_STREAMS} streams")));
        }
        if let Some(stop) = task.stopped() {
            return Ok(Step::Stop(stop.clone()));
        }
        bound(session)?;
        let name = task.name().to_string();
        let first = task.sent() == 0;
        if first {
            if self.padding_owed().await? > 0 {
                // An earlier task's: when its last reply came nobody here knows, so the pause
                // begins now.
                pace.over();
                while self.pad(session, pace).await? {}
            }
        } else if !self.owes(&name).await? {
            // Every slot of the shape is used.
            return Ok(Step::Stop(task.no_more_steps()));
        }
        // (The session that stands for this one after a key change is held to the same: its keys named.)
        self.shaped = true;
        let current = self.current(session).await;
        self.shaped = false;
        current?;
        let loaded = self.loaded.as_ref().expect("just loaded");
        let keys = loaded.tagger()?;
        // Its size is the shape's, so whether the service takes it is known before anything
        // is read or owed.
        let (filled, most) = (keys.words(shape.streams as usize).len() as u64, loaded.kept.limits.page_ciphertexts);
        if filled > most {
            return Err(Error::Unusable(format!("a page of this shape is {filled} ciphertexts long and the backend takes {most}")));
        }
        let seen = match task.read(&keys.model, snapshot)? {
            Next::Send(seen) => seen,
            Next::Stop(stop) => return Ok(Step::Stop(stop)),
        };
        let long = seen.reading.rows(&keys.model)?.len() > shape.streams as usize;
        if first {
            // Before the task's first page: what it will send, whatever becomes of it.
            let owed = Owed { task: name.clone(), left: shape.pages, streams: shape.streams };
            self.note_owed(&owed).await?;
        }
        if long {
            pace.over();
            return Ok(Step::Stop(task.page_too_long()));
        }
        let mut once_more = true;
        loop {
            match self.page_in_shape(session, &seen, shape, &name, task.sent(), pace).await {
                Ok(Some(answer)) => return Ok(task.finish_looking(seen, answer, look).await),
                Ok(None) => return Ok(Step::Stop(task.no_more_steps())),
                // The key was changed under it: once more, in the shape's next slot.
                Err(failed) if once_more && self.changed_meanwhile(&failed, session).await? => once_more = false,
                Err(failed) => return Err(failed),
            }
        }
    }

    /// One page of a task in a shape: filled, sealed, sent at the pace's moment in one of
    /// the task's slots, and its reply opened. `None` where the task has no slot left.
    async fn page_in_shape(
        &mut self,
        session: &Session,
        seen: &Seen,
        shape: Shape,
        task: &str,
        number: usize,
        pace: &mut impl Pace,
    ) -> Result<Option<Option<Answer>>, Error> {
        let loaded = self.loaded.as_ref().expect("loaded by the caller");
        let keys = loaded.tagger()?;
        let mut rows = seen.reading.rows(&keys.model)?;
        fill(&keys.model, &mut rows, shape.streams)?;
        // Sealed before its moment, as a padding page is, so that nothing is left to do
        // between the moment and the request.
        let sealed = keys.seal_rows(rows)?;
        let sent = sealed.ciphertexts;
        pace.turn(true).await;
        // Counted first: a key that is at its end leaves the slot to a padding page.
        let now = self.today();
        let counted = tally::page(&mut self.store, &loaded.counted_as, now).await;
        let counted_as = loaded.counted_as.clone();
        let opening = counted.as_ref().ok().cloned();
        let slot = match counted {
            Ok(_) => self.take_slot(task).await,
            Err(refused) => Err(refused),
        };
        let reply = match slot {
            Ok(true) => self.exchange(session, sealed, &format!("page {number}")).await.map(Some),
            Ok(false) => Ok(None),
            Err(failed) => Err(failed),
        };
        pace.over();
        // No reply to open: nothing failed. (Where even this can't be noted, the request counts as failed
        // once it is old, [`tally::STALE`].)
        let reply = match (reply, opening) {
            (Ok(Some(reply)), Some(opening)) => (reply, opening),
            (other, opening) => {
                if let Some(opening) = opening {
                    let _ = tally::settled(&mut self.store, &counted_as, &opening, 0, None).await;
                }
                return other.map(|_| None);
            }
        };
        let (reply, opening) = reply;
        let loaded = self.loaded.as_ref().expect("loaded by the caller");
        let answer = loaded.tagger()?.open(seen, sent, &reply);
        tally::failures(&mut self.store, &loaded.counted_as, &opening, u32::from(answer.is_none())).await?;
        Ok(Some(answer))
    }

    /// One padding page of what this device owes, at the pace's next moment, and whether
    /// any is left after it. Call it until there is none: beside a caller that is busy in
    /// the browser, after a task's end, and by itself before anything else is sent.
    ///
    /// Its reply is fetched as any page's is and dropped unread. An error is the server's
    /// or the network's; the page has then had its slot.
    pub async fn pad(&mut self, session: &Session, pace: &mut impl Pace) -> Result<bool, Error> {
        let owed = self.owed().await?;
        if owed.left == 0 {
            return Ok(false);
        }
        bound(session)?;
        let (sealed, counted_as, counted_key) = self.padding(owed.streams).await?;
        // (Looked at as a page of the task's own is, and before the moment, as that one is: what the
        // service names the session with is compared here, and nothing is asked of it.)
        let kept = self.kept_release().await?;
        let effective = self.effective(session);
        self.shaped = true;
        let checked = self.session_is_ours(kept.class()?, &counted_key, &effective).await;
        self.shaped = false;
        checked?;
        if !pace.turn(false).await {
            // A page of the task's own had the moment.
            return Ok(true);
        }
        // Nothing between the moment and its end leaves without ending it: a pace whose moment is
        // never over holds every page after it.
        let sent = match self.take_slot(&owed.task).await {
            Ok(true) => match tally::padded(&mut self.store, &counted_as).await {
                Ok(()) => self.exchange(session, sealed, "a padding page").await.map(drop),
                // Nothing went: the slot is owed again. (Where even that can't be written, the error says
                // what failed, and the task's traffic is short by that page.)
                Err(failed) => {
                    let _ = self.give_back_slot(&owed.task).await;
                    Err(failed)
                }
            },
            Ok(false) => Ok(()),
            Err(failed) => Err(failed),
        };
        pace.over();
        sent?;
        Ok(self.owed().await?.left > 0)
    }

    /// The padding pages this device still owes for its last task in a shape.
    pub async fn padding_owed(&self) -> Result<u32, Error> {
        Ok(self.owed().await?.left)
    }

    /// A padding page, sealed under the class's key as any page is, with where its key is
    /// counted. It is counted as sent (a renewal's moment is reckoned from everything a
    /// server saw go) and not as a page of the key's budget: nothing is ever opened that
    /// answers it. A retired key seals these and nothing else.
    async fn padding(&mut self, streams: u32) -> Result<(Sealed, String, String), Error> {
        let kept = self.kept_release().await?;
        let class = kept.class()?;
        self.finish_switch(class).await?;
        let kept = self.kept_release().await?;
        let chain = self.kept_chain(store::PARAMS, &kept.params_sha256).await?;
        let secret = self.secret(class, &chain).await?.ok_or_else(|| {
            Error::NotSetUp("the secret key for the release's chain is not there; run the set-up".into())
        })?;
        let (counted_as, _) = tally::of_key(&mut self.store, class, chain.secret_id(), &id_of(&secret)).await?;
        let sealed = {
            let keys = Keys::on(class, chain, &ModelFile::of(&kept.name, self.kept(&self.kept_as(store::CLIENT_MODEL)).await?)?, &secret)?;
            // (Any token for the start, which is in no row.)
            let mut tokens = vec![FILLER];
            tokens.extend(keys.model.tokenize(PADDING_PAGE)?);
            let mut rows = keys.model.rows(&tokens)?;
            fill(&keys.model, &mut rows, streams)?;
            keys.seal_rows(rows)?
        };
        Ok((sealed, counted_as, id_of(&secret)))
    }

    async fn owed_name(&self) -> Result<String, Error> {
        Ok(store::of_class(self.kept_release().await?.class()?, OWED))
    }

    async fn owed(&self) -> Result<Owed, Error> {
        self.owed_as(&self.owed_name().await?).await
    }

    async fn owed_as(&self, name: &str) -> Result<Owed, Error> {
        let kept = self.store.get(name).await.map_err(Error::Store)?;
        Ok(kept.and_then(|kept| serde_json::from_slice(&kept).ok()).unwrap_or_default())
    }

    async fn owes(&self, task: &str) -> Result<bool, Error> {
        let owed = self.owed().await?;
        Ok(owed.task == task && owed.left > 0)
    }

    async fn note_owed(&mut self, owed: &Owed) -> Result<(), Error> {
        let name = self.owed_name().await?;
        self.store.put(&name, &serde_json::to_vec(owed).expect("plain data")).await.map_err(Error::Store)
    }

    /// One slot of what `task` owes, struck off before its page goes: whoever strikes it off
    /// sends the page. Whether there was one.
    async fn take_slot(&mut self, task: &str) -> Result<bool, Error> {
        let name = self.owed_name().await?;
        let mut had = false;
        let mut take = |kept: Option<&[u8]>| {
            let mut owed: Owed = kept.and_then(|kept| serde_json::from_slice(kept).ok()).unwrap_or_default();
            had = owed.task == task && owed.left > 0;
            owed.left -= u32::from(had);
            serde_json::to_vec(&owed).expect("plain data")
        };
        self.store.update(&name, &mut take).await.map_err(Error::Store)?;
        Ok(had)
    }

    /// Refuses what would show where a task in a shape ended while its padding is owed, under the key of
    /// `class`, or of this device's own model.
    pub(crate) async fn nothing_owed(&self, class: Option<Class>) -> Result<(), Error> {
        // (A device that is not set up owes nothing, and says so itself. What can't be read is the error,
        // and never taken for nothing owed.)
        let owed = match class {
            Some(class) => self.owed_as(&store::of_class(class, OWED)).await,
            None => self.owed().await,
        };
        match owed {
            Ok(owed) if owed.left > 0 => Err(Error::Unusable("this device still owes padding pages for its last task in a shape: send them first (`pad`)".into())),
            Ok(_) | Err(Error::NotSetUp(_)) => Ok(()),
            Err(other) => Err(other),
        }
    }

    /// A slot struck off for a page that never went is owed again.
    async fn give_back_slot(&mut self, task: &str) -> Result<(), Error> {
        let name = self.owed_name().await?;
        let mut back = |kept: Option<&[u8]>| {
            let mut owed: Owed = kept.and_then(|kept| serde_json::from_slice(kept).ok()).unwrap_or_default();
            if owed.task == task {
                owed.left += 1;
            }
            serde_json::to_vec(&owed).expect("plain data")
        };
        self.store.update(&name, &mut back).await.map_err(Error::Store)
    }
}

/// `rows` filled up to `streams` with whole rows of the filler.
fn fill(model: &ClientModel, rows: &mut Vec<Vec<f64>>, streams: u32) -> Result<(), Error> {
    if model.text.as_ref().is_some_and(|layout| layout.both_ways) {
        return Err(Error::Unusable("a page of a model that looks both ways cannot be filled without changing what it says".into()));
    }
    if rows.len() < streams as usize {
        // A row of one token, after a start token that is not in it.
        let filler = model.rows(&[FILLER, FILLER])?.remove(0);
        rows.resize(streams as usize, filler);
    }
    Ok(())
}

/// Why a task in a shape ended before its page was sent, for its caller.
impl Task {
    fn page_too_long(&mut self) -> Stop {
        self.stop(Stop::PageTooLong)
    }

    fn no_more_steps(&mut self) -> Stop {
        match self.stopped() {
            Some(stop) => stop.clone(),
            None => self.stop(Stop::StepLimit),
        }
    }
}

/// A task in a shape goes only to a session that the service names the keys of: where it names none,
/// the device would have to ask which keys the account holds before each page, and when it asked would
/// show which pages are real ([`crate::gone`]).
fn bound(session: &Session) -> Result<(), Error> {
    match session.bundle {
        Some(_) => Ok(()),
        None => Err(unbound()),
    }
}

pub(crate) fn unbound() -> Error {
    Error::Unusable("this service doesn't say which keys a session is with, and a task in a shape needs one that does".into())
}
