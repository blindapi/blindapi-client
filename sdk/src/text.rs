//! A text checked for personal information: the loop around its windows, as far as it can
//! be owned without a network. [`crate::Device::text`] does the whole of it; a caller with
//! its own way of sending (a browser, another language) drives a [`TextTask`] itself:
//!
//! 1. [`TextTask::new`] reads the text and says how many windows it takes, which is how
//!    many pages will be sent and all the server learns of the text's length;
//! 2. [`TextTask::next`] gives the next page: one window as one ciphertext, or, where the
//!    model file says so, two windows in one or a wider window in several; send it and
//!    hand the reply's bytes to [`TextTask::take`]; again until `next` gives `None`;
//! 3. [`TextTask::found`]: the spans, and what was not checked.
//!
//! What the task decides on the device, before anything is sent:
//!
//! * A text is sent as exactly the windows its length takes, in order, each once. How many
//!   is known before the first is sent, and nothing about a reply changes what is sent
//!   next: a reply that does not open is dropped, its window is not sent again, nothing is
//!   reported, and the windows after it go as they would have. Whether a decryption works
//!   depends on the secret key, so the server must not learn of it.
//! * A text of more than [`TextTask::max_windows`] windows is refused before any of it is
//!   sent; the caller cuts it into parts.
//! * The stretch of the text that only a dropped window would have tagged is reported as
//!   unchecked ([`Found::unchecked`]), never as free of personal information.

use blindapi_crypto::ct::carries;
use blindapi_page::model::ClientModel;
pub use blindapi_text::{kinds, Found, Reading, Scores, Span, Units, Window};
use zeroize::{Zeroize, Zeroizing};

use crate::class::Class;
use crate::error::Error;
use crate::step::{opened, words_for, Keys, Sealed};

/// Windows one text may take unless told otherwise: about 3,000 tokens.
pub const MAX_WINDOWS: usize = 64;

/// One text on its way through the model.
pub struct TextTask {
    text: Zeroizing<String>,
    reading: Reading,
    opened: Vec<Option<Scores>>,
    /// Windows handed out by [`TextTask::next`], and of those the ones answered.
    sent: usize,
    answered: usize,
    threshold: f64,
}

/// How far a text has got: `answered` of its `parts` have come back. Whether they opened is
/// not part of it. A part is one window of the text, sent as one page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextProgress {
    pub answered: usize,
    pub parts: usize,
}

impl TextTask {
    /// Read `text` for `model`, which must be one that reads text. Nothing is sent.
    pub fn new(model: &ClientModel, text: &str) -> Result<TextTask, Error> {
        TextTask::with_limit(model, text, MAX_WINDOWS)
    }

    /// The same with another limit on the windows one text may take.
    pub fn with_limit(
        model: &ClientModel,
        text: &str,
        max_windows: usize,
    ) -> Result<TextTask, Error> {
        let reading = Reading::new(model, text)?;
        if reading.windows.len() > max_windows {
            return Err(Error::Unusable(format!(
                "the text is too long for one call: it takes {} parts and at most {max_windows} are sent; send it as several texts",
                reading.windows.len()
            )));
        }
        Ok(TextTask {
            text: Zeroizing::new(text.to_string()),
            opened: vec![None; reading.windows.len()],
            reading,
            sent: 0,
            answered: 0,
            threshold: 0.0,
        })
    }

    /// Fewer and surer spans (above zero) or more (below): log odds a word must reach to
    /// count as personal information. Zero is what the model was scored with.
    pub fn threshold(mut self, log_odds: f64) -> TextTask {
        self.threshold = log_odds;
        self
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// How many windows the text is cut into. Each is a page of one ciphertext, or two of
    /// them share one where the model file allows it; a window wider than a ciphertext's
    /// tokens is a page of its own, of as many streams as it is wide.
    pub fn parts(&self) -> usize {
        self.reading.windows.len()
    }

    pub fn progress(&self) -> TextProgress {
        TextProgress {
            answered: self.answered,
            parts: self.parts(),
        }
    }

    /// The next page, sealed: one ciphertext holding the next window, or the next two where
    /// the model file lets a ciphertext carry two. `None` when
    /// every window has been handed out. Each window is handed out once.
    pub fn next(&mut self, keys: &Keys) -> Result<Option<Sealed>, Error> {
        if self.sent == self.parts() {
            return Ok(None);
        }
        // A window wider than one ciphertext's tokens is one row of several streams, read
        // together: a page of its own, never sharing a ciphertext with another window.
        if self.reading.streams(&keys.model) > 1 {
            let rows = self.reading.rows(&keys.model, self.sent)?;
            let sealed = keys.seal_window(rows)?;
            self.sent += 1;
            return Ok(Some(sealed));
        }
        let mut rows = vec![self.reading.row(&keys.model, self.sent)?];
        if keys.model.carries & carries::TWO != 0 && self.sent + 1 < self.parts() {
            rows.push(self.reading.row(&keys.model, self.sent + 1)?);
        }
        let count = rows.len();
        let sealed = keys.seal_streams(rows, true)?;
        self.sent += count;
        Ok(Some(sealed))
    }

    /// How many of the text's windows are answered, and how many will be with the page handed
    /// out last.
    pub(crate) fn out(&self) -> (usize, usize) {
        (self.answered, self.sent)
    }

    /// What is on its way, for the log: the windows of the page handed out last, by number.
    pub(crate) fn on_its_way(&self) -> String {
        crate::logs::which("the text", "part", self.answered, self.sent, self.parts())
    }

    /// The page handed out last is to be handed out again: it got no reply, and is sent once
    /// more under another key ([`crate::rotation`]).
    pub(crate) fn hand_out_again(&mut self) {
        self.sent = self.answered;
    }

    /// The reply to the page [`TextTask::next`] gave last. A window whose part of the reply
    /// does not open as tag scores is dropped here and stays unchecked; nothing tells the two
    /// apart for the caller until [`TextTask::found`], and nothing may be sent because of it.
    pub fn take(&mut self, keys: &Keys, reply: &[u8]) {
        // The windows are answered from here on, whatever becomes of the opening: one that
        // breaks leaves them without scores, which is counted as any reply that does not open.
        let answered = std::mem::replace(&mut self.answered, self.sent);
        let _ = opened(|| self.read_reply(answered, keys, reply));
    }

    fn read_reply(&mut self, answered: usize, keys: &Keys, reply: &[u8]) {
        if answered == self.sent {
            return;
        }
        let (first, count) = (answered, self.sent - answered);
        let streams = self.reading.streams(&keys.model);
        if streams > 1 {
            // The reply to a window of several streams: a row of scores and one of sums of
            // squares for each stream, in the ciphertexts the streams went in.
            let sent = words_for(streams, keys.model.carries, false).len();
            if let Some((mut scores, mut squares)) = keys.open_rows(Class::Spans, sent, reply) {
                if scores.len() == streams {
                    self.opened[first] =
                        self.reading
                            .open_streams(&keys.model, first, &scores, &squares);
                }
                scores
                    .iter_mut()
                    .chain(&mut squares)
                    .for_each(|row| row.zeroize());
            }
            return;
        }
        if let Some((mut scores, mut squares)) = keys.open_rows(Class::Spans, 1, reply) {
            // One row of scores for each window of the page, or the reply is not one.
            if scores.len() == count {
                for (at, index) in (first..first + count).enumerate() {
                    self.opened[index] =
                        self.reading
                            .open(&keys.model, index, &scores[at], &squares[at]);
                }
            }
            scores
                .iter_mut()
                .chain(&mut squares)
                .for_each(|row| row.zeroize());
        }
    }

    /// How many of the windows answered so far did not open. For the device's own count of
    /// replies that failed its checks ([`crate::tally`]); nothing else may be done with it.
    pub fn unopened(&self) -> usize {
        let answered = self.opened[..self.answered].iter();
        answered.filter(|scores| scores.is_none()).count()
    }

    /// What was found. A window that was not sent, not answered or did not open leaves its
    /// stretch of the text unchecked.
    pub fn found(&self, keys: &Keys) -> Found {
        self.reading
            .finish(&keys.model, &self.text, &self.opened, self.threshold)
    }
}

impl Drop for TextTask {
    fn drop(&mut self) {
        // The scores are decrypted values, and they say what the text holds.
        for scores in self.opened.iter_mut().flatten() {
            scores.iter_mut().for_each(|row| row.zeroize());
        }
    }
}
