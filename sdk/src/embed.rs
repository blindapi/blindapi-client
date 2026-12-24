//! A text's vector, handed to the caller (Amber): the one result of this library that is
//! made of decrypted numbers and leaves the device. [`Core::embed`] is the whole of it.
//!
//! What leaves is never the vector the device decrypted. It is that vector under the
//! release rule (`blindapi_page::encoder`, [`Vector::released`], which has the reasoning
//! and the two constants): fresh noise on every coordinate, rounded to a grid, 384 signed
//! bytes and the grid's step. The rule is the library's; a model's file can make it coarser
//! and cannot make it finer, and a file that does not state how its error was measured gets
//! nothing released. Beside the rule:
//!
//! * **A key of its own.** These texts are sealed and opened under the secret key of the
//!   class `embeddings`, which serves no other model ([`crate::Class`]).
//! * **A smaller budget.** A key of that class is used for [`crate::RELEASE_BUDGET`] pages
//!   and then renewed ([`crate::tally`] says why it is smaller).
//! * **One release a text.** Fresh noise on the same text twice can be averaged away, so a
//!   text the device has embedded under its key is given the same bytes again, from the
//!   device's own table, and nothing is sent ([`crate::store::released_name`]). The table
//!   is found by a keyed hash of the text's tokens, never by the text.
//! * **One asking a text.** A text whose reply could not be used is not sent again under that
//!   key either, however often it is asked for: the answer stays "no vector"
//!   ([`crate::unanswered`]). It goes again by itself under the next key, or once at a
//!   person's word ([`Core::embed_again_by_hand`]).
//!
//! What this protects, for a caller to read: against a service that runs the protocol and
//! only watches what is released, the noise and the limit on a key's releases keep small what
//! the vectors say of the key (by the authors' own analysis). Against a service that returns wrong answers it protects nothing
//! by itself: such a service chooses what the vector is. That case is why the key is no
//! other model's. And a released vector says about as much as its text: whoever is given
//! the vectors is given, near enough, the texts.
//!
//! [`Vector::released`]: blindapi_page::encoder::Vector::released

use blindapi_crypto::Seeds;
use sha2::{Digest, Sha256};

use crate::api::Session;
use crate::class::Class;
use crate::device::{id_of, Asking, Core};
use crate::error::Error;
use crate::logs;
use crate::parts::hex;
use crate::shown::Doing;
use crate::store::{self, AsyncStore};
use crate::tally;
use crate::transport::AsyncTransport;
use crate::unanswered::{sent_by_hand, Asked, What};
use crate::vectors::VectorTask;

/// A text's vector as it left the device: `values[i] * step` is its i-th number.
#[derive(Clone, Debug, PartialEq)]
pub struct Embedding {
    /// A signed byte a coordinate, in steps of `step`.
    pub values: Vec<i8>,
    pub step: f64,
    /// The text was longer than the model reads: this is the vector of its beginning.
    pub cut_short: bool,
    /// Which encoder made it: 12 hex digits, the same for every vector of one encoder and
    /// others for another's. Vectors that differ here are in different spaces, and comparing
    /// them says nothing. Keep it with the vector.
    pub encoder: String,
}

/// An encoder's short name for a caller: the first of its own name's SHA-256, since that name
/// is the workshop's.
fn short(encoder: &str) -> String {
    hex(&Sha256::digest(encoder)[..6])
}

impl Embedding {
    /// The same as plain data, for a caller in another language.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"values": self.values, "step": self.step, "cut_short": self.cut_short, "encoder": self.encoder})
    }
}

/// What the device knows of a text before anything is sent for it ([`Core::known`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Known {
    /// Its vector, as it was released before under this device's key.
    Vector(Embedding),
    /// It was sent before under this device's key and has no vector: its reply could not be
    /// used. It is not sent again under this key.
    NoVector,
    /// It has to go.
    New,
}

/// The table's first bytes: what its hashes are keyed with, drawn once from the system.
const SALT: usize = 32;
/// A record: a text's keyed hash, whether it was cut short, and its released bytes.
const HASH: usize = 32;

/// A record of the table as the release it is.
fn as_released(record: &[u8], step: f64, encoder: &str) -> Embedding {
    Embedding {
        encoder: short(encoder),
        values: record[HASH + 1..].iter().map(|byte| *byte as i8).collect(),
        step,
        cut_short: record[HASH] == 1,
    }
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// A text's vector, as it may leave the device (the module's first comment). The
    /// device's model must be one whose vectors do (Amber).
    ///
    /// `None` is a text whose reply could not be used: no vector, now or when it is asked for
    /// again under this device's key, for which nothing is sent (`unanswered.md`). It goes
    /// again by itself once the key has been changed. A text embedded before under this
    /// device's key comes back as it was released then, and nothing is sent. A text longer
    /// than the model reads gives the vector of its beginning ([`Embedding::cut_short`]).
    pub async fn embed(&mut self, session: &Session, text: &str) -> Result<Option<Embedding>, Error> {
        match self.known(text).await? {
            Known::Vector(before) => Ok(Some(before)),
            Known::NoVector => Ok(None),
            Known::New => self.embed_now(session, text, false).await,
        }
    }

    /// For a person who decides that one text is worth it, and never for a loop or a job that
    /// runs by itself: the service learns from this call that the reply it gave to this text
    /// before could not be used, which is what an attack on this device's key is made of.
    ///
    /// Sends one text again that has no vector because its reply could not be used
    /// ([`Known::NoVector`]). Any other text is refused: [`Core::embed`] is the call for it.
    /// It counts as every text does, and if this reply cannot be used either, that is one of
    /// the three failures after which the key is changed. The log has a line for every use.
    ///
    /// The alternative is to wait: under the device's next key the text goes again by itself.
    pub async fn embed_again_by_hand(&mut self, session: &Session, text: &str) -> Result<Option<Embedding>, Error> {
        self.check_embed_again(text).await?;
        sent_by_hand();
        self.embed_now(session, text, true).await
    }

    /// Whether [`Core::embed_again_by_hand`] would take this text. Nothing is sent, and the log
    /// says nothing.
    pub async fn check_embed_again(&mut self, text: &str) -> Result<(), Error> {
        match self.look_for(text).await? {
            Known::NoVector => Ok(()),
            _ => Err(Error::Unusable("this text is not one that was sent under this device's key and got no vector, so there is nothing to send again: `embed` is the call for it".into())),
        }
    }

    async fn embed_now(&mut self, session: &Session, text: &str, by_hand: bool) -> Result<Option<Embedding>, Error> {
        self.current(session).await?;
        match self.embed_under_this_key(session, text, by_hand).await {
            // The key was changed while the text was on its way: the whole of it once more,
            // under the new key, which has released nothing.
            Err(failed) if self.changed_meanwhile(&failed, session).await? => self.embed_under_this_key(session, text, by_hand).await,
            ended => ended,
        }
    }

    /// What this device knows of a text without sending anything. A caller with no session
    /// open asks this first, and opens one (which may start a machine) only for a text that
    /// has to go: a session in which nothing is sent would say that something was held back.
    /// What [`Core::check_embed`] refuses is refused here.
    pub async fn known(&mut self, text: &str) -> Result<Known, Error> {
        let known = self.look_for(text).await?;
        if known != Known::New {
            // The same line whether or not there is a vector: how a decryption came out is in
            // no line ([`crate::logs`]).
            log::info!(target: logs::REQUEST, "a text this device sent before under its key: answered from the device, nothing is sent");
        }
        Ok(known)
    }

    async fn look_for(&mut self, text: &str) -> Result<Known, Error> {
        self.check_embed(text).await?;
        let kept = self.kept_release().await?;
        let (class, chain) = (kept.class()?, self.kept_chain(store::PARAMS, &kept.params_sha256).await?);
        let Some(secret) = self.secret(class, &chain).await? else {
            return Ok(Known::New);
        };
        let (parameters, key) = (chain.secret_id(), id_of(&secret));
        let table = self.store.get(&store::released_name(parameters, &key)).await.map_err(Error::Store)?;
        let count = tally::kept(&self.store, &store::count_name(class, parameters, &key)).await?;
        let line = kept.model_name();
        self.with_encoder(|model, _| {
            let task = VectorTask::new(model, &[text])?;
            let release = Asked { model: &model.name, what: What::Tokens(task.tokens().collect()) };
            let size = HASH + 1 + model.width;
            if let Some(table) = table.filter(|table| table.len() >= SALT && (table.len() - SALT) % size == 0) {
                let hash = release.keyed(&table[..SALT]);
                let step = model.release_rule()?.step;
                if let Some(record) = table[SALT..].chunks_exact(size).find(|record| record[..HASH] == hash) {
                    return Ok(Known::Vector(as_released(record, step, &model.name)));
                }
            }
            // (A key that is retired is changed by the next request, which is this text's if
            // nothing else is asked for.)
            // The table is a release's, whose vectors are its own; what gave none is the model's.
            let asked = Asked { model: &line, what: What::Tokens(task.tokens().collect()) };
            Ok(match count.retired.is_none() && count.unanswered.has(&asked) {
                true => Known::NoVector,
                false => Known::New,
            })
        })
        .await
    }

    async fn embed_under_this_key(&mut self, session: &Session, text: &str, by_hand: bool) -> Result<Option<Embedding>, Error> {
        let loaded = self.loaded.as_ref().expect("just loaded");
        let keys = loaded.encoder()?;
        // Before anything is read or sent: the key is the class's whose vectors may leave,
        // and the model's file states a rule to release by.
        Class::Embeddings.only(keys.class(), "a text's vector that leaves the device")?;
        let rule = keys.model.release_rule()?.clone();
        let width = keys.model.width;
        let encoder = keys.model.name.clone();
        let mut task = VectorTask::new(&keys.model, &[text])?;
        let cut_short = task.cut_short().first().copied().unwrap_or(false);
        let table = store::released_name(keys.chain().secret_id(), &loaded.key);

        // Met before under this key: the same bytes, and nothing goes anywhere.
        // (The table is made, if it is not there or is not one, in one step of the store:
        // of two programs that find none, one's salt is the table's and the other reads it.)
        let size = HASH + 1 + width;
        let is_one = move |kept: &[u8]| kept.len() >= SALT && (kept.len() - SALT) % size == 0;
        let mut made = |kept: Option<&[u8]>| match kept.filter(|kept| is_one(kept)) {
            Some(kept) => kept.to_vec(),
            None => Seeds::System.draw("the salt of a table of released vectors").to_vec(),
        };
        self.store.update(&table, &mut made).await.map_err(Error::Store)?;
        let kept = self.store.get(&table).await.map_err(Error::Store)?.unwrap_or_default();
        if !is_one(&kept) {
            return Err(Error::Store("the table of released vectors could not be kept".into()));
        }
        let read = task.clone_tokens();
        let tokens = || What::Tokens(read.iter().map(Vec::as_slice).collect());
        let hash = Asked { model: &keys.model.name, what: tokens() }.keyed(&kept[..SALT]);
        let line = loaded.kept.model_name();
        let asked = Asked { model: &line, what: tokens() };
        if let Some(record) = kept[SALT..].chunks_exact(size).find(|record| record[..HASH] == hash) {
            return Ok(Some(as_released(record, rule.step, &encoder)));
        }
        // Another program may have sent it since this one looked.
        if !by_hand && tally::kept(&self.store, &loaded.counted_as).await?.unanswered.has(&asked) {
            return Ok(None);
        }

        // Sent as any encoder's text is, a window a page of the key's budget, which for
        // this class is the smaller one.
        let rows = usize::try_from(loaded.kept.limits.page_ciphertexts).unwrap_or(usize::MAX);
        while let Some((sealed, texts)) = task.next(keys, rows)? {
            let now = self.today();
            let opening = tally::pages_of(&mut self.store, &loaded.counted_as, texts, Class::Embeddings, now).await?;
            let (done, out) = task.out();
            let reply = match self.asks(session, sealed, Asking { what: &task.on_its_way("part"), doing: Doing::Vector, done, out, of: task.parts() }).await {
                Ok(reply) => reply,
                Err(failed) => {
                    // No reply to open: nothing failed. (Where even this can't be noted, the request counts as
                    // failed once it is old, [`tally::STALE`].)
                    let _ = tally::settled(&mut self.store, &loaded.counted_as, &opening, 0, None).await;
                    return Err(failed);
                }
            };
            let before = task.unopened();
            task.take(keys, &reply);
            let failed = (task.unopened() - before) as u32;
            tally::settled(&mut self.store, &loaded.counted_as, &opening, failed, Some(&asked)).await?;
        }
        let Some(vector) = task.finish().into_iter().next().flatten() else {
            return Ok(None);
        };
        // The rule, with the system's randomness, fresh. The vector itself goes no further.
        let released = vector.released(&rule, &mut |bytes: &mut [u8]| {
            for chunk in bytes.chunks_mut(32) {
                let drawn = Seeds::System.draw("the noise of a released vector");
                chunk.copy_from_slice(&drawn[..chunk.len()]);
            }
        });
        let mut record = hash.to_vec();
        record.push(u8::from(cut_short));
        record.extend(released.values.iter().map(|value| *value as u8));
        // Kept in one step of the store, and looked for once more inside it: if another
        // program released this text while this one was sending it, that release is the
        // text's, and this one's is dropped here and goes nowhere. One release a text.
        let mut earlier = None;
        let mut there = false;
        let salt = kept[..SALT].to_vec();
        // (A store may call this more than once, each time with what it holds then.)
        let mut keep = |now: Option<&[u8]>| {
            earlier = None;
            let mut table = now.map(<[u8]>::to_vec).unwrap_or_default();
            there = is_one(&table) && table[..SALT] == salt[..];
            if there {
                match table[SALT..].chunks_exact(size).find(|kept| kept[..HASH] == hash) {
                    Some(kept) => earlier = Some(kept.to_vec()),
                    None => table.extend_from_slice(&record),
                }
            }
            table
        };
        self.store.update(&table, &mut keep).await.map_err(Error::Store)?;
        // The table went with its key while this text was on its way: nothing says any more
        // what was released under that key, so this is not, and the text is released once
        // under the next one.
        if !there {
            self.store.remove(&table).await.map_err(Error::Store)?;
            return Err(tally::renewed_meanwhile());
        }
        Ok(Some(match earlier {
            Some(kept) => as_released(&kept, rule.step, &encoder),
            None => Embedding { values: released.values, step: released.step, cut_short, encoder: short(&encoder) },
        }))
    }
}
