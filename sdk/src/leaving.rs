//! The second hold on where a value goes ([`Leaving`]): asked of the browser's own requests while
//! a task runs, by a hook that is called whenever the browser likes, in the middle of a step too.
//! So it is a thing of its own beside the [`Task`](crate::Task), and never waits for one.

use std::sync::{Arc, Mutex, MutexGuard};

use blindapi_page::rules::{self, Refusal, Typed};
use blindapi_page::vault::Vault;
use zeroize::Zeroizing;

/// Whether a request that takes the page or a frame of it somewhere may go. Clones are the same,
/// and any thread may ask at any time.
///
/// It is asked of every such request from the first call of the first step until the program is
/// done with the page, and one that is refused is stopped before it leaves. It knows what the task
/// typed so far and looks for that alone, as a form carries it ([`blindapi_page::leaving`]). What
/// it stopped is in the task's notes for the person, and nobody else is told.
#[derive(Clone, Default)]
pub struct Leaving(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    /// What was typed, by the vault's keys, and the addresses it was typed for. Overwritten when it
    /// goes.
    typed: Vec<(String, Zeroizing<String>, Vec<String>)>,
    /// Which sites each login was saved for.
    sites: Vault,
    refused: Vec<Refusal>,
}

impl std::fmt::Debug for Leaving {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Leaving")
    }
}

fn add(places: &mut Vec<String>, more: &[String]) {
    for place in more.iter().filter(|place| place.contains("://")) {
        if !places.contains(place) {
            places.push(place.clone());
        }
    }
}

impl Leaving {
    pub(crate) fn new(vault: &Vault) -> Leaving {
        Leaving(Arc::new(Mutex::new(Held { sites: vault.sites_alone(), ..Held::default() })))
    }

    /// `kind` is the request's `Content-Type`, `body` what it sends.
    pub fn may_leave(&self, url: &str, kind: Option<&str>, body: Option<&[u8]>) -> Result<(), Refusal> {
        let mut held = self.held();
        let typed = held.typed.iter().map(|(key, value, places)| Typed { key, value, places });
        let said = rules::may_leave(typed, &held.sites, url, kind, body);
        if let Err(refusal) = said {
            // (A page may try as often as it likes.)
            if !held.refused.contains(&refusal) {
                held.refused.push(refusal);
            }
        }
        said
    }

    /// Something is about to be typed, for these addresses.
    pub(crate) fn typed(&self, key: &str, value: &str, places: &[String]) {
        let mut held = self.held();
        let known = held.typed.iter().position(|(known, there, _)| known == key && there.as_str() == value);
        let at = known.unwrap_or_else(|| {
            held.typed.push((key.to_string(), Zeroizing::new(value.to_string()), Vec::new()));
            held.typed.len() - 1
        });
        add(&mut held.typed[at].2, places);
    }

    /// A button is about to be pressed that goes to these addresses: what was typed so far may go
    /// there, since the rules have judged the press by it.
    pub(crate) fn pressed(&self, places: &[String]) {
        self.held().typed.iter_mut().for_each(|(_, _, known)| add(known, places));
    }

    /// These are gone from here on.
    pub(crate) fn forget(&self, keys: &[String]) {
        self.held().typed.retain(|(key, ..)| !keys.contains(key));
    }

    /// Everything is: the task is.
    pub(crate) fn forget_all(&self) {
        self.held().typed.clear();
    }

    /// What was refused since this was asked last.
    pub(crate) fn refused(&self) -> Vec<Refusal> {
        std::mem::take(&mut self.held().refused)
    }

    pub(crate) fn holds(&self, keys: &[String]) -> bool {
        self.held().typed.iter().any(|(key, ..)| keys.contains(key))
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
