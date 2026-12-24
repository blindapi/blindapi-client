//! Giving a text its label (Cascade): the calls a developer makes. A device is taught a set
//! of labels once ([`Core::teach`]), keeps the head they make in its own store, and from
//! then on sorts a text into them ([`Core::classify`]). The halves with no network in
//! them, and what is sent and counted, are in [`crate::vectors`].
//!
//! Only labels come back. The text's vector and its scores against the labels are computed
//! from a decryption and stay on the device; no call here hands them over in any form.

use blindapi_page::head::Head;
use zeroize::Zeroize;

use crate::api::Session;
use crate::class::Class;
use crate::device::{Asking, Core};
use crate::error::Error;
use crate::shown::Doing;
use crate::store::{self, AsyncStore};
use crate::tally;
use crate::text::TextProgress;
use crate::transport::AsyncTransport;
use crate::unanswered::{sent_by_hand, Asked, What};
use crate::vectors::{sort, Label, Sorted, Taught, Teaching, VectorTask};

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// Where the head called `name` is kept.
    pub(crate) fn head_kept_as(&self, name: &str) -> Result<String, Error> {
        let kept = store::head_name(name).ok_or_else(|| {
            Error::Unusable(format!(
                "`{name}` cannot name a set of labels: 1 to 64 of a to z, digits, - and _"
            ))
        })?;
        Ok(self.kept_as(&kept))
    }

    /// The head called `name`, if the device was taught one, for the model it is set up for.
    pub(crate) async fn head(&self, name: &str) -> Result<Option<Head>, Error> {
        let Some(mut bytes) = self.store.get(&self.head_kept_as(name)?).await.map_err(Error::Store)? else {
            return Ok(None);
        };
        let head = Head::from_kept(&bytes);
        bytes.zeroize();
        head.map(Some).map_err(|_| {
            Error::Store(format!("what is kept as the labels `{name}` cannot be read; teach them again"))
        })
    }

    /// Teach this device a set of labels and keep it as `name`: every label's description
    /// and examples go through the model, and what comes back is kept as the head texts are
    /// sorted with. The model must be one that gives a text a vector (Cascade). A set kept
    /// under the name before is replaced, once the new one is whole.
    ///
    /// Every text is sent whatever came back for the ones before. A text whose reply does
    /// not open teaches nothing and is counted in [`Taught::dropped`]: do not teach again
    /// because of that. (A set that is taught again goes whole, whatever came of it before:
    /// one that left out what had failed would be smaller by just that.) Where that leaves a label with no text at all nothing is kept
    /// ([`Taught::kept`]). An error here is the service's or the server's own, known to
    /// them already, and the labels may be taught again after it.
    pub async fn teach(
        &mut self,
        session: &Session,
        name: &str,
        labels: &[Label],
        tell: impl FnMut(TextProgress),
    ) -> Result<Taught, Error> {
        self.check_teach(name, labels).await?;
        self.current(session).await?;
        let kept_as = self.head_kept_as(name)?;
        let model = &self.loaded.as_ref().expect("just loaded").encoder()?.model;
        let mut teaching = Teaching::new(model, labels)?;
        self.vectors(session, &mut teaching.task, "teaching: text", tell, None).await?;
        let model = &self.loaded.as_ref().expect("just loaded").encoder()?.model;
        let (head, taught) = teaching.finish(model)?;
        if let Some(head) = head {
            let mut bytes = head.kept();
            let put = self.store.put(&kept_as, &bytes).await;
            bytes.zeroize();
            put.map_err(Error::Store)?;
        }
        Ok(taught)
    }

    /// Sort a text into the labels this device was taught as `name`: the label it is
    /// nearest, and after it the next ones in order up to `most` labels in all (three at
    /// the most). Labels alone come back.
    ///
    /// `None` is a text whose reply could not be used. It is not an error. Asked for the same
    /// text again under this device's key, whichever labels it is to be sorted into, this
    /// gives `None` again and sends nothing (`unanswered.md`); under the next key the text
    /// goes again by itself. A text longer than the model reads is sorted by its beginning
    /// ([`Sorted::cut_short`]).
    pub async fn classify(
        &mut self,
        session: &Session,
        name: &str,
        text: &str,
        most: usize,
    ) -> Result<Option<Sorted>, Error> {
        self.classify_now(session, name, text, most, false).await
    }

    /// Whether this text was sent before under this device's key and got no label:
    /// [`Core::classify`] gives none again, and sends nothing. A caller with no session open
    /// asks this first, and opens one only for a text that has to go: a session in which
    /// nothing is sent would say that something was held back. What
    /// [`Core::check_classify`] refuses is refused here.
    pub async fn known_to_have_no_label(&mut self, name: &str, text: &str) -> Result<bool, Error> {
        self.check_classify(name, text).await?;
        match self.load().await {
            Ok(()) => {
                let loaded = self.loaded.as_ref().expect("just loaded");
                let model = &loaded.encoder()?.model;
                let task = VectorTask::new(model, &[text])?;
                let count = tally::kept(&self.store, &loaded.counted_as).await?;
                let line = loaded.kept.model_name();
                let asked = Asked { model: &line, what: What::Tokens(task.tokens().collect()) };
                Ok(count.retired.is_none() && count.unanswered.has(&asked))
            }
            // A key that is retired is changed by the next request, which is this text's if
            // nothing else is asked for.
            Err(Error::KeyRetired(_)) => Ok(false),
            Err(other) => Err(other),
        }
    }

    /// For a person who decides that one text is worth it, and never for a loop or a job that
    /// runs by itself: the service learns from this call that the reply it gave to this text
    /// before could not be used, which is what an attack on this device's key is made of.
    ///
    /// Sends one text again that has no label because its reply could not be used
    /// ([`Core::known_to_have_no_label`]). Any other text is refused: [`Core::classify`] is the
    /// call for it. It counts as every text does, and a reply that cannot be used is one of
    /// the three failures after which the key is changed. The log has a line for every use.
    pub async fn classify_again_by_hand(&mut self, session: &Session, name: &str, text: &str, most: usize) -> Result<Option<Sorted>, Error> {
        self.check_classify_again(name, text).await?;
        sent_by_hand();
        self.classify_now(session, name, text, most, true).await
    }

    /// Whether [`Core::classify_again_by_hand`] would take this text. Nothing is sent.
    pub async fn check_classify_again(&mut self, name: &str, text: &str) -> Result<(), Error> {
        match self.known_to_have_no_label(name, text).await? {
            true => Ok(()),
            false => Err(Error::Unusable("this text is not one that was sent under this device's key and got no label, so there is nothing to send again: `classify` is the call for it".into())),
        }
    }

    async fn classify_now(&mut self, session: &Session, name: &str, text: &str, most: usize, by_hand: bool) -> Result<Option<Sorted>, Error> {
        self.check_classify(name, text).await?;
        self.current(session).await?;
        // Asked here and not before: what holds is the key the text would be sent under, and
        // what another program has noted under it by now.
        if !by_hand && self.known_to_have_no_label(name, text).await? {
            return Ok(None);
        }
        // Taken now: the request may have found a newer model in service, whose vectors are not
        // held to labels that were taught with the one before.
        let head = self.head_for(name, text).await?;
        let loaded = self.loaded.as_ref().expect("just loaded");
        let line = loaded.kept.model_name();
        let mut task = VectorTask::new(&loaded.encoder()?.model, &[text])?;
        let read = task.clone_tokens();
        let asked = Asked { model: &line, what: What::Tokens(read.iter().map(Vec::as_slice).collect()) };
        self.vectors(session, &mut task, "part", |_| {}, Some(&asked)).await?;
        if by_hand && task.unopened() == 0 {
            let counted_as = self.loaded.as_ref().expect("just loaded").counted_as.clone();
            tally::answered(&mut self.store, &counted_as, &asked).await?;
        }
        Ok(sort(&head, task, most))
    }

    /// The labels this device was taught as `name`, in the order they were given, or `None`
    /// when it was taught none under that name.
    pub async fn labels(&self, name: &str) -> Result<Option<Vec<String>>, Error> {
        Ok(self.head(name).await?.map(|head| head.labels().to_vec()))
    }

    /// Forget the labels taught as `name`.
    pub async fn forget(&mut self, name: &str) -> Result<(), Error> {
        let kept_as = self.head_kept_as(name)?;
        self.store.remove(&kept_as).await.map_err(Error::Store)
    }

    /// A task's texts through the model: each request counted under the key, sent, and its
    /// reply taken. Every text of a request is a page of the key's budget, counted before
    /// the request goes, and every text whose reply did not open is a failed reply, counted
    /// when it came back ([`crate::tally`]). A key retired on the way sends nothing more,
    /// and the caller hears why.
    async fn vectors(
        &mut self,
        session: &Session,
        task: &mut VectorTask,
        one: &str,
        mut tell: impl FnMut(TextProgress),
        asked: Option<&Asked<'_>>,
    ) -> Result<(), Error> {
        tell(task.progress());
        let mut once_more = true;
        loop {
            let loaded = self.loaded.as_ref().expect("loaded by the caller");
            let keys = loaded.encoder()?;
            // A label is decided under the key of `spans`; a model whose vectors leave the
            // device has another key and another call ([`crate::embed`]).
            Class::Spans.only(keys.class(), "a text's label")?;
            let rows = usize::try_from(loaded.kept.limits.page_ciphertexts).unwrap_or(usize::MAX);
            let Some((sealed, texts)) = task.next(keys, rows)? else {
                return Ok(());
            };
            let now = self.today();
            let counted = tally::pages(&mut self.store, &loaded.counted_as, texts, now).await;
            // (The request as it is noted with its pages, to be taken off with its failures.)
            let opening = counted.as_ref().ok().cloned();
            let sent = match counted {
                Ok(_) => {
                    let (done, out) = task.out();
                    let doing = if asked.is_some() { Doing::Label } else { Doing::Teaching };
                    self.asks(session, sealed, Asking { what: &task.on_its_way(one), doing, done, out, of: task.parts() }).await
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
                    task.hand_out_again();
                    once_more = false;
                    continue;
                }
                Err(failed) => return Err(failed),
            };
            once_more = true;
            // From here on nothing that is sent depends on what the reply turns out to be.
            let before = task.unopened();
            task.take(keys, &reply);
            let failed = (task.unopened() - before) as u32;
            let opening = opening.expect("counted, since a reply came");
            tally::settled(&mut self.store, &loaded.counted_as, &opening, failed, asked).await?;
            tell(task.progress());
        }
    }
}
