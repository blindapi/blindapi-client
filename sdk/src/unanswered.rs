//! What was sent under a key and brought back no usable reply, so that it is not sent under
//! that key again. The reasons and the limits are in `unanswered.md` beside this file.
//!
//! The library never sends anything again because its reply could not be used. A caller's own
//! job does it all the same: one that embeds, every night, whatever has no vector yet sends
//! the texts whose replies failed the night before, and by that tells the service how many
//! failed. So a key's count ([`crate::tally`]) also holds what gave nothing under it, written
//! in the step that counts the failure, and what is asked for again under that key gets the
//! answer it got the first time, from the device.
//!
//! A key is retired at its third failed reply, so there are at most
//! [`crate::FAILED_REPLIES`] of these. They go when the key is replaced, and do not hold for
//! a key that is retired: the next request renews it, and what is sent then goes under a key
//! that has not seen it.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::logs;
use crate::parts::hex;

/// A text sent to a model, for telling it from others by a keyed hash and never by itself.
pub(crate) struct Asked<'a> {
    /// For what is not sent again, the model without its number: a newer release of it is no
    /// reason to send a text again.
    pub(crate) model: &'a str,
    pub(crate) what: What<'a>,
}

pub(crate) enum What<'a> {
    /// What an encoder reads of a text: the tokens of each of its windows.
    Tokens(Vec<&'a [u32]>),
    /// A text whose result names places in it, which are another text's if it differs by a
    /// space.
    Text(&'a str),
}

impl Asked<'_> {
    pub(crate) fn keyed(&self, salt: &[u8]) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(salt);
        hash.update((self.model.len() as u64).to_le_bytes());
        hash.update(self.model.as_bytes());
        match &self.what {
            What::Tokens(windows) => {
                for window in windows {
                    hash.update((window.len() as u64).to_le_bytes());
                    window.iter().for_each(|token| hash.update(token.to_le_bytes()));
                }
            }
            What::Text(text) => hash.update(text.as_bytes()),
        }
        hash.finalize().into()
    }
}

/// What gave no usable reply under one key. Nobody without the salt can tell a text by it, and
/// the salt goes with the rest of it when the key is replaced.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unanswered {
    /// What the hashes are keyed with, drawn with the first of them. Hex digits.
    salt: String,
    asked: Vec<String>,
}

impl Unanswered {
    pub fn is_empty(&self) -> bool {
        self.asked.is_empty()
    }

    /// What `asked` is called here, if it is one of them.
    pub(crate) fn name_of(&self, asked: &Asked<'_>) -> Option<String> {
        let name = (!self.is_empty()).then(|| hex(&asked.keyed(self.salt.as_bytes())))?;
        self.asked.contains(&name).then_some(name)
    }

    pub(crate) fn has(&self, asked: &Asked<'_>) -> bool {
        self.name_of(asked).is_some()
    }

    /// Whether `name` is what one of them is called here.
    pub(crate) fn holds(&self, name: &str) -> bool {
        self.asked.iter().any(|asked| asked == name)
    }

    /// `asked` was sent again by hand and brought back a whole result: it is a text like any
    /// other.
    pub(crate) fn forget(&mut self, asked: &Asked<'_>) {
        if let Some(name) = self.name_of(asked) {
            self.asked.retain(|asked| *asked != name);
        }
    }

    /// `asked` gave nothing. `salt` is fresh, and used if this is the first.
    pub(crate) fn note(&mut self, asked: &Asked<'_>, salt: &[u8; 32]) {
        if self.is_empty() {
            self.salt = hex(salt);
        }
        if !self.has(asked) {
            self.asked.push(hex(&asked.keyed(self.salt.as_bytes())));
        }
    }
}

/// The line every call by hand writes.
pub(crate) fn sent_by_hand() {
    log::warn!(target: logs::REQUEST, "a text is sent again by hand: the service can tell that its earlier reply was of no use");
}
