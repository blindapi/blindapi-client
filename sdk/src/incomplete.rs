//! A text read by a model that marks what it finds in it (Tacet, Heron): the calls that send
//! it, and what becomes of a result that is not whole. The half with no network in it is
//! [`crate::text`].
//!
//! A reply that cannot be used leaves its stretch of the text unchecked, and the result says
//! so. The text is not sent again under the same key because of it, whoever asks
//! ([`crate::unanswered`], and `unanswered.md` for the reasons): asked again, the device gives
//! the result it had, unchecked stretches and all. It keeps that one for this alone, for the
//! at most three texts a key can have it for, under a keyed hash of the text: places and
//! kinds, and no word of the text. What it never gives is a result that reads as "nothing
//! found": where the program was stopped before the result was kept, the whole text is
//! unchecked.
//!
//! No line of the log says that a text was answered so. Only a text that came back
//! incomplete is, so the line would tell how a decryption came out ([`crate::logs`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::class::Class;
use crate::api::Session;
use crate::device::{Asking, Core};
use crate::error::Error;
use crate::shown::Doing;
use crate::store::{self, AsyncStore};
use crate::tally;
use crate::text::{Found, Span, TextProgress, TextTask};
use crate::transport::AsyncTransport;
use crate::unanswered::{sent_by_hand, Asked, What};

/// A result as it is kept: places in the text's bytes, and kinds.
#[derive(Serialize, Deserialize)]
struct Kept {
    spans: Vec<(usize, usize, String)>,
    unchecked: Vec<(usize, usize)>,
    parts: usize,
    dropped: usize,
}

impl From<&Found> for Kept {
    fn from(found: &Found) -> Kept {
        Kept {
            spans: found.spans.iter().map(|span| (span.start, span.end, span.label.clone())).collect(),
            unchecked: found.unchecked.clone(),
            parts: found.parts,
            dropped: found.dropped,
        }
    }
}

impl From<Kept> for Found {
    fn from(kept: Kept) -> Found {
        Found {
            spans: kept.spans.into_iter().map(|(start, end, label)| Span { start, end, label }).collect(),
            unchecked: kept.unchecked,
            parts: kept.parts,
            dropped: kept.dropped,
        }
    }
}

type Results = BTreeMap<String, Kept>;

fn read(kept: Option<&[u8]>) -> Results {
    kept.and_then(|kept| serde_json::from_slice(kept).ok()).unwrap_or_default()
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// Check a text for personal information, or for entities: every window of it sealed,
    /// sent as a page of one ciphertext and opened, in order, and the spans their scores
    /// give. `tell` hears how far it has got. The release this device is set up for must be a
    /// model that reads text.
    ///
    /// Every window is sent whatever came back for the ones before. A reply that cannot be
    /// used leaves its stretch of the text unchecked ([`Found::unchecked`]), which is not
    /// "nothing found". Asked for the same text again under this device's key, this gives
    /// the same result and sends nothing; under the next key the text goes again by itself.
    /// An error here is the service's or the server's own, known to them already, and the
    /// text may be sent again after it.
    pub async fn text(&mut self, session: &Session, text: &str, tell: impl FnMut(TextProgress)) -> Result<Found, Error> {
        if let Some(found) = self.known_text(text).await? {
            return Ok(found);
        }
        self.current(session).await?;
        let model = &self.loaded.as_ref().expect("just loaded").tagger()?.model;
        let mut task = TextTask::new(model, text)?;
        self.text_task(session, &mut task, tell).await
    }

    /// The result a text had before under this device's key, if that came back incomplete:
    /// [`Core::text`] gives it again and sends nothing. `None` for a text that has to go. A
    /// caller with no session open asks this first, and opens one only for a text that has
    /// to go: a session in which nothing is sent would say that something was held back. What
    /// [`Core::check_text`] refuses is refused here.
    pub async fn known_text(&mut self, text: &str) -> Result<Option<Found>, Error> {
        self.check_text(text).await?;
        match self.load().await {
            Ok(()) => self.first_result(text).await,
            // A key that is retired is changed by the next request, which is this text's if
            // nothing else is asked for.
            Err(Error::KeyRetired(_)) => Ok(None),
            Err(other) => Err(other),
        }
    }

    /// For a person who decides that one text is worth it, and never for a loop or a job that
    /// runs by itself: the service learns from this call that a reply it gave to this text
    /// before could not be used, which is what an attack on this device's key is made of.
    ///
    /// Sends one text again, the whole of it, whose result is incomplete
    /// ([`Core::known_text`]). Any other text is refused: [`Core::text`] is the call for it.
    /// It counts as every text does, and a reply that cannot be used is one of the three
    /// failures after which the key is changed. The log has a line for every use.
    pub async fn text_again_by_hand(&mut self, session: &Session, text: &str, tell: impl FnMut(TextProgress)) -> Result<Found, Error> {
        self.check_text_again(text).await?;
        sent_by_hand();
        self.current(session).await?;
        let model = &self.loaded.as_ref().expect("just loaded").tagger()?.model;
        let mut task = TextTask::new(model, text)?;
        self.send_text(session, &mut task, tell, true).await
    }

    /// Whether [`Core::text_again_by_hand`] would take this text. Nothing is sent.
    pub async fn check_text_again(&mut self, text: &str) -> Result<(), Error> {
        match self.known_text(text).await? {
            Some(_) => Ok(()),
            None => Err(Error::Unusable("this text is not one that came back incomplete under this device's key, so there is nothing to send again: `text` is the call for it".into())),
        }
    }

    /// [`Core::text`] for a task the caller made, with its own limit or threshold. (A text that
    /// came back incomplete keeps the result it had then, at the threshold it had then.)
    pub async fn text_task(&mut self, session: &Session, task: &mut TextTask, tell: impl FnMut(TextProgress)) -> Result<Found, Error> {
        self.send_text(session, task, tell, false).await
    }

    async fn send_text(&mut self, session: &Session, task: &mut TextTask, mut tell: impl FnMut(TextProgress), by_hand: bool) -> Result<Found, Error> {
        self.current(session).await?;
        let text = Zeroizing::new(task.text().to_string());
        if !by_hand {
            if let Some(found) = self.first_result(&text).await? {
                return Ok(found);
            }
        }
        tell(task.progress());
        let mut once_more = true;
        loop {
            let loaded = self.loaded.as_ref().expect("just loaded");
            let keys = loaded.tagger()?;
            let line = loaded.kept.model_name();
            let asked = Asked { model: &line, what: What::Text(&text) };
            let Some(sealed) = task.next(keys)? else {
                let found = task.found(keys);
                let table = store::incomplete_name(keys.class(), keys.chain().secret_id(), &loaded.key);
                if by_hand && found.dropped == 0 {
                    tally::answered(&mut self.store, &loaded.counted_as, &asked).await?;
                }
                // Kept where the count says that this text is one of those it holds, and only
                // what is one of those stays.
                let noted = tally::kept(&self.store, &loaded.counted_as).await?.unanswered;
                let name = noted.name_of(&asked);
                if name.is_some() || by_hand {
                    let mut keep = |kept: Option<&[u8]>| {
                        let mut results = read(kept);
                        results.retain(|name, _| noted.holds(name));
                        if let Some(name) = &name {
                            results.insert(name.clone(), Kept::from(&found));
                        }
                        serde_json::to_vec(&results).expect("plain data")
                    };
                    self.store.update(&table, &mut keep).await.map_err(Error::Store)?;
                }
                return Ok(found);
            };
            // Each page of the text is counted under the key before it goes, and each
            // window that did not open after it came back ([`crate::tally`]). A key retired
            // on the way sends no further window: the text is then not checked, and the
            // caller hears why.
            let now = self.today();
            // (A page of a text may carry two of its windows, each of which may fail.)
            let counted = tally::replies_of(&mut self.store, &loaded.counted_as, 1, 2, Class::Actions, now).await;
            // (The request as it is noted with its pages, to be taken off with its failures.)
            let opening = counted.as_ref().ok().cloned();
            let sent = match counted {
                Ok(_) => {
                    let (done, out) = task.out();
                    self.asks(session, sealed, Asking { what: &task.on_its_way(), doing: Doing::Text, done, out, of: task.parts() }).await
                }
                Err(refused) => Err(refused),
            };
            // No reply to open: nothing failed. (Where even this can't be noted, the request counts as
            // failed once it is old, [`tally::STALE`].)
            if let (Err(_), Some(opening)) = (&sent, &opening) {
                let _ = tally::settled(&mut self.store, &loaded.counted_as, opening, 0, None).await;
            }
            let reply = match sent {
                Ok(reply) => reply,
                Err(failed) if once_more && self.changed_meanwhile(&failed, session).await? => {
                    // The same windows, sealed again under the key in use now.
                    task.hand_out_again();
                    once_more = false;
                    continue;
                }
                Err(failed) => return Err(failed),
            };
            once_more = true;
            let before = task.unopened();
            task.take(keys, &reply);
            let failed = (task.unopened() - before) as u32;
            let opening = opening.expect("counted, since a reply came");
            tally::settled(&mut self.store, &loaded.counted_as, &opening, failed, Some(&asked)).await?;
            tell(task.progress());
        }
    }

    /// What this text came back as under the key held ready, if that was incomplete.
    async fn first_result(&self, text: &str) -> Result<Option<Found>, Error> {
        let loaded = self.loaded.as_ref().expect("loaded by the caller");
        let keys = loaded.tagger()?;
        let count = tally::kept(&self.store, &loaded.counted_as).await?;
        let line = loaded.kept.model_name();
        let asked = Asked { model: &line, what: What::Text(text) };
        let Some(name) = count.unanswered.name_of(&asked).filter(|_| count.retired.is_none()) else {
            return Ok(None);
        };
        let table = store::incomplete_name(keys.class(), keys.chain().secret_id(), &loaded.key);
        let mut results = read(self.store.get(&table).await.map_err(Error::Store)?.as_deref());
        // Places that are not this text's are nobody's: a file that was changed by hand.
        let whole = |kept: &Kept| {
            let there = |from: usize, to: usize| from <= to && text.is_char_boundary(from) && text.is_char_boundary(to);
            kept.spans.iter().all(|span| there(span.0, span.1)) && kept.unchecked.iter().all(|gap| there(gap.0, gap.1)) && !kept.unchecked.is_empty()
        };
        Ok(Some(match results.remove(&name).filter(whole) {
            Some(kept) => kept.into(),
            // The program was stopped before it was kept. Nothing is known of the text.
            None => {
                let parts = TextTask::new(&keys.model, text)?.parts();
                Found { spans: Vec::new(), unchecked: vec![(0, text.len())], parts, dropped: parts }
            }
        }))
    }
}
