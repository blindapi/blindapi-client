//! The two halves of a step that happen on the device, with no network in them: a page
//! read for the model becomes ciphertexts ([`Keys::seal`]), and the reply's ciphertexts become
//! labels and actions ([`Keys::open`]). Between the two the bytes travel; [`crate::Device::step`]
//! does that.

use std::sync::Arc;

use blindapi_crypto::ct::carries;
use blindapi_crypto::{Chain, Ciphertext, Sealer, Secret};
use blindapi_page::model::{ClientModel, SLOTS};
use blindapi_page::Answer;
use zeroize::Zeroize;

use crate::class::Class;
use crate::error::Error;
use crate::model_files::ModelFile;
use crate::task::Seen;

/// What a step needs of the device: the release's chain and model, and the secret key
/// made ready for sealing and opening. Made once and kept between steps.
///
/// The secret key is one class of model's ([`Class`]), and these keys seal and open for
/// that class alone: a page with the keys of `actions`, a text's windows with the keys of
/// `spans`. Handed to the other, they seal nothing and open nothing. That is the device's
/// own rule and asks nothing of a server.
pub struct Keys {
    pub model: ClientModel,
    sealer: Sealer<Arc<Chain>>,
    class: Class,
}

/// A reply's rows as they open: the scores, and the sums of squares that finish them.
pub type Opened = (Vec<Vec<f64>>, Vec<Vec<f64>>);

/// A page ready to send: `ciphertexts` of them, one after another in `body`.
pub struct Sealed {
    pub ciphertexts: usize,
    pub body: Vec<u8>,
}

/// What each ciphertext of `rows` rows carries (its word), given what
/// the model file allows: two rows wherever two are left, and a row alone with its first
/// normalisation. Rows that are pages of their own say so when they share a request.
pub fn words_for(rows: usize, allowed: u32, apart: bool) -> Vec<u32> {
    let all = if apart && rows > 1 { carries::APART } else { 0 };
    let mut words = Vec::new();
    let mut at = 0;
    while at < rows {
        let two = allowed & carries::TWO != 0 && at + 1 < rows;
        words.push(all | if two { carries::TWO } else { allowed & carries::NORMED });
        at += if two { 2 } else { 1 };
    }
    words
}

/// The opening of a reply, with one that breaks the opening itself taken for what it is: a
/// reply that did not open. The bytes are the server's, the opening is held against
/// malformed ones by tests, and if a reply should still make it panic, that must not be a
/// failure nobody counts.
pub(crate) fn opened<R>(work: impl FnOnce() -> R) -> Option<R> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok()
}

impl Keys {
    /// From the release's `params.txt`, its client model file and the device's secret key
    /// for that chain and for `class`, the class of the model. The chain is read as a
    /// device reads one: only a `params.txt` this library carries by its hash
    /// ([`Chain::pinned`]), and so is the model file ([`crate::model_files`]).
    pub fn new(class: Class, params: &str, client_model: &[u8], secret: &Secret) -> Result<Keys, Error> {
        Keys::on(class, Chain::pinned(params).map_err(Error::Unusable)?, &ModelFile::any(client_model)?, secret)
    }

    /// The same for a chain already read.
    pub(crate) fn on(class: Class, chain: Chain, client_model: &ModelFile, secret: &Secret) -> Result<Keys, Error> {
        let model = client_model.tagger()?;
        if chain.slots != SLOTS || chain.fresh.is_none() {
            return Err(Error::Unusable(
                "the release's chain does not say how to hold the model's rows".into(),
            ));
        }
        let sealer = Sealer::new(Arc::new(chain), secret).map_err(Error::Unusable)?;
        Ok(Keys { model, sealer, class })
    }

    /// The class of model whose secret key these are.
    pub fn class(&self) -> Class {
        self.class
    }

    pub fn chain(&self) -> &Chain {
        self.sealer.chain()
    }

    /// How a page of so many rows lies in ciphertexts: a word for each.
    pub(crate) fn words(&self, rows: usize) -> Vec<u32> {
        words_for(rows, self.model.carries, false)
    }

    /// The page's rows of numbers, each sealed as the chain says a fresh ciphertext is.
    pub fn seal(&self, seen: &Seen) -> Result<Sealed, Error> {
        self.seal_rows(seen.reading.rows(&self.model)?)
    }

    /// A page's rows of numbers, each sealed as the chain says a fresh ciphertext is. The
    /// rows are what the model reads, in its own numbers, and are wiped once they are sealed.
    pub fn seal_rows(&self, rows: Vec<Vec<f64>>) -> Result<Sealed, Error> {
        self.seal_streams(rows, false)
    }

    /// Rows sealed as the model file lets a ciphertext carry them:
    /// two to a ciphertext, a last odd one alone, and a row alone with its first
    /// normalisation; one row a ciphertext for a file that allows neither. `apart` says the
    /// rows are pages of their own (the windows of a text).
    ///
    /// A page's rows are sealed with the keys of `actions` and a text's windows with the
    /// keys of `spans`; with another class's keys nothing is sealed.
    pub fn seal_streams(&self, rows: Vec<Vec<f64>>, apart: bool) -> Result<Sealed, Error> {
        let class = match apart {
            true => Class::Spans,
            false => Class::Actions,
        };
        self.sealed(class, rows, apart)
    }

    /// One window of a text that is wider than a ciphertext's tokens: its streams, in
    /// order, as one page, two to a ciphertext where the model
    /// file allows it. The streams are one row to the service, so no ciphertext says its rows
    /// are pages of their own. With the keys of `spans`, and no other class's.
    pub fn seal_window(&self, rows: Vec<Vec<f64>>) -> Result<Sealed, Error> {
        self.sealed(Class::Spans, rows, false)
    }

    fn sealed(&self, class: Class, mut rows: Vec<Vec<f64>>, apart: bool) -> Result<Sealed, Error> {
        let what = if class == Class::Spans { "a text" } else { "a page" };
        if let Err(refused) = class.only(self.class, what) {
            rows.iter_mut().for_each(|row| row.zeroize());
            return Err(refused);
        }
        let words = words_for(rows.len(), self.model.carries, apart);
        let mut body = Vec::new();
        let mut sealed = Ok(());
        let mut at = 0;
        for word in &words {
            let ct = if word & carries::TWO != 0 {
                self.sealer.seal_both(&rows[at], &rows[at + 1], *word)
            } else if word & carries::NORMED != 0 {
                // The row and its normalisation, both halved: that is the format.
                let mut half: Vec<f64> = rows[at].iter().map(|v| v / 2.0).collect();
                let mut normed: Vec<f64> = self
                    .model
                    .first_norm_of(&rows[at])
                    .unwrap_or_default()
                    .iter()
                    .map(|v| v / 2.0)
                    .collect();
                let ct = self.sealer.seal_both(&half, &normed, *word);
                half.zeroize();
                normed.zeroize();
                ct
            } else {
                self.sealer.seal_both(&rows[at], &[], *word)
            };
            at += if word & carries::TWO != 0 { 2 } else { 1 };
            sealed = ct.map_err(Error::Unusable).and_then(|ct| {
                ct.write(&mut body)
                    .map_err(|e| Error::Unusable(e.to_string()))
            });
            if sealed.is_err() {
                break;
            }
        }
        rows.iter_mut().for_each(|row| row.zeroize());
        sealed.map(|()| Sealed {
            ciphertexts: words.len(),
            body,
        })
    }

    /// The reply to `sent` ciphertexts, opened: for each row sent its scores and the sums
    /// of squares that finish them, in the order sent (a ciphertext that carried two rows is
    /// answered by two that carry two each). `None` for a reply that is not that many
    /// ciphertexts or has one that cannot be opened. The rows are decrypted values: whoever
    /// takes them wipes them.
    ///
    /// Each ciphertext is opened on the chain's terms, not its own (`Sealer::open_reply`):
    /// the primes, the scale and the degree the chain implies, at the place in the chain
    /// the model's file names for scores and for sums of squares when it names them.
    ///
    /// `class` is the class of what the caller does with the rows: `actions` for a step on
    /// a page, `spans` for a text. With keys of another class nothing is opened, whatever
    /// the reply is.
    pub fn open_rows(&self, class: Class, sent: usize, reply: &[u8]) -> Option<Opened> {
        if class != self.class {
            return None;
        }
        let mut input = reply;
        let (mut scores, mut squares) = (Vec::with_capacity(sent), Vec::with_capacity(sent));
        let mut whole = true;
        // Two back for each one sent: its scores, then the sums of squares that finish them.
        for index in 0..2 * sent {
            let place = self.model.reply.places.map(|(scores, squares)| {
                if index % 2 == 0 {
                    scores
                } else {
                    squares
                }
            });
            // Both halves of a ciphertext that answers two rows; the real halves otherwise.
            // A reply carries two only where this device may have sent two.
            let opened = Ciphertext::read(&mut input)
                .ok()
                .flatten()
                .filter(|ct| ct.carries & !(self.model.carries & carries::TWO) == 0)
                .and_then(|ct| {
                    let (real, mut imaginary) = self.sealer.open_reply(&ct, place).ok()?;
                    if ct.carries & carries::TWO != 0 {
                        Some(vec![real, imaginary])
                    } else {
                        imaginary.zeroize();
                        Some(vec![real])
                    }
                });
            match opened {
                Some(rows) if index % 2 == 0 => scores.extend(rows),
                Some(rows) => squares.extend(rows),
                None => {
                    whole = false;
                    break;
                }
            }
        }
        if whole && input.is_empty() && scores.len() == squares.len() {
            return Some((scores, squares));
        }
        scores
            .iter_mut()
            .chain(&mut squares)
            .for_each(|row| row.zeroize());
        None
    }

    /// The reply to a page of `sent` ciphertexts as labels and actions, or `None` for a
    /// reply that is not one: the wrong number of ciphertexts, one that cannot be opened,
    /// scores that are not scores. Which of these it was is not said, on purpose: nothing
    /// may be done with that knowledge except stopping: a server that
    /// learned of it could work towards the key.
    pub fn open(&self, seen: &Seen, sent: usize, reply: &[u8]) -> Option<Answer> {
        opened(|| self.answer_in(seen, sent, reply)).flatten()
    }

    fn answer_in(&self, seen: &Seen, sent: usize, reply: &[u8]) -> Option<Answer> {
        let (mut scores, mut squares) = self.open_rows(Class::Actions, sent, reply)?;
        let answer = seen
            .reading
            .answer(&self.model, seen.vault(), &scores, &squares)
            .ok();
        scores
            .iter_mut()
            .chain(&mut squares)
            .for_each(|row| row.zeroize());
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::words_for;

    /// A reply that broke the opening would be one that did not open, and nothing worse.
    #[test]
    fn a_reply_that_breaks_the_opening_did_not_open() {
        assert_eq!(super::opened(|| 3), Some(3));
        assert_eq!(super::opened(|| -> u8 { panic!("this test's own") }), None);
    }

    /// How rows are laid out in ciphertexts.
    #[test]
    fn rows_pair_up_as_the_model_file_allows() {
        assert_eq!(words_for(3, 0, false), [0, 0, 0]);
        assert_eq!(words_for(1, 1, false), [0]);
        assert_eq!(words_for(2, 1, false), [1]);
        assert_eq!(words_for(3, 1, false), [1, 0]);
        assert_eq!(words_for(3, 3, false), [1, 2]);
        assert_eq!(words_for(2, 2, false), [2, 2]);
        // The windows of a text: a pair says its rows are pages of their own; a window alone
        // is the page of one ciphertext it always was.
        assert_eq!(words_for(2, 1, true), [5]);
        assert_eq!(words_for(1, 1, true), [0]);
        assert_eq!(words_for(1, 3, true), [2]);
        assert_eq!(words_for(0, 3, true), Vec::<u32>::new());
    }
}
