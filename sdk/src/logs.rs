//! What the library says while it works, through the [`log`] facade. The library installs
//! no logger: a program that wants the lines installs one (`env_logger`, `simple_logger`,
//! or the command-line program's own), and one that installs none hears nothing and pays
//! next to nothing for it. The Python package hands the same records to Python's `logging`.
//!
//! Four targets, so that a program can turn each up or down by itself:
//!
//! * `blindapi::setup` (INFO): the stages of a first run in the library's own sentences
//!   ([`crate::words::SetUpLines`]: that it happens once, its megabytes every tenth of the
//!   way, that it is finished and when keys are sent again). The rest of the keys, which
//!   goes up while the caller works (on a thread or a process of its own), is two lines at
//!   INFO, when it starts and when the service holds every key, and its megabytes at
//!   DEBUG: it is never a stream of lines over whatever the caller is doing. WARNING for what the library
//!   goes on from by itself (keys sent in one upload instead of two, the account's earlier
//!   keys replaced, a retired key renewed, keys the service no longer has made anew).
//! * `blindapi::session` (INFO): the changes of a session it follows, in
//!   [`crate::wire::Session::describe`]'s words, the wait for a machine said once. A change
//!   that reads as the last did has no line; and where nothing changes for half a minute, a
//!   line says that it goes on, and for how long it has.
//! * `blindapi::request` (INFO): that a page, or a request of texts, is on its way and that
//!   its answer has arrived, by number where there are several (`page 1`, `teaching: texts 1
//!   to 8 of 9`), since an answer takes up to a minute and nothing else is said meanwhile.
//!   Both are said before the answer is opened: they are the same, at the same point,
//!   whether or not it opens. A text whose vector is asked for again has one line, the same
//!   whether it has a vector or gave nothing. One whose label or finds are asked for again
//!   and that is not sent has none: only a reply that could not be used leads there.
//!   WARNING for a text sent again by hand (`crate::unanswered`), which its sender decided
//!   and the service sees.
//! * `blindapi::http` (DEBUG): every request by method and route, its status, its sizes
//!   and how long it took. A storage link is named as one and never by its address, which
//!   signs it; no query, header or body is ever in a line.
//!
//! What no line holds, at any level: the secret key or anything made from it, the
//! account's token or password, the text a caller sends or anything that comes back of
//! it (spans, labels, values), the vault, the page, and anything decrypted. Nor whether a
//! reply opened: how a decryption came out never leaves the library (the crate's first
//! comment). One line comes near it: that a key is renewed names the reason, and the reason can
//! be that three replies under it did not pass the device's checks. The service sees that a key
//! was renewed before its time all the same, and which replies those were is not in the line.
//! Sizes, counts, states, routes, statuses, release names and times are what is
//! said.
//!
//! Two crates under the library log through the same facade under targets of their own, and
//! at TRACE they write what no line of the library's holds. The HTTP client of
//! [`crate::native::Http`] (`ureq`, `ureq_proto`) writes a request's whole address (a storage
//! link's signature included) and the bytes of every request and answer (a password, a token,
//! the client model's vocabulary). The reader of a text's words (`tokenizers`) writes the
//! text, a character a line. A program that turns everything up should leave these three at
//! DEBUG or below. The command-line program and the packages pass on `blindapi` records only.

use crate::device::Progress;
use crate::shown::{News, Shown};
use crate::words::SetUpLines;

pub const SETUP: &str = "blindapi::setup";
pub const SESSION: &str = "blindapi::session";
pub const REQUEST: &str = "blindapi::request";
pub const HTTP: &str = "blindapi::http";

/// Which of `of` things a request holds, for its line: `whole` where there is one, and
/// otherwise the numbers of the ones after `before` up to `to`, each called `one`.
pub(crate) fn which(whole: &str, one: &str, before: usize, to: usize, of: usize) -> String {
    match (of, to - before) {
        (0 | 1, _) => whole.to_string(),
        (_, 0 | 1) => format!("{one} {to} of {of}"),
        _ => format!("{one}s {} to {to} of {of}", before + 1),
    }
}

/// `tell`, with each stage also said to the log in the library's own sentences
/// ([`SetUpLines`], which also keeps an upload to a line every tenth of the way). For the
/// rest of the keys (`rest`), only its first line and [`Progress::Whole`] are at INFO, the
/// rest of its lines at DEBUG.
pub(crate) fn said(mut tell: impl FnMut(Progress), rest: bool, shown: Option<Shown>, quiet: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>) -> impl FnMut(Progress) {
    let mut lines = SetUpLines::new();
    move |progress: Progress| {
        let quiet = quiet.as_ref().is_some_and(|quiet| quiet.load(std::sync::atomic::Ordering::Relaxed));
        // (What a display shows as its note is not said over it a second time.)
        let noted = shown.is_some() && matches!(progress, Progress::Replaces(_) | Progress::KeyRetired(_));
        if let Some(line) = lines.line(&progress).filter(|_| !quiet && !noted) {
            let level = match &progress {
                Progress::Replaces(_) | Progress::AtOnce(_) | Progress::KeyRetired(_) => log::Level::Warn,
                Progress::Rest { sent: 0, .. } | Progress::Whole => log::Level::Info,
                _ if rest => log::Level::Debug,
                _ => log::Level::Info,
            };
            log::log!(target: SETUP, level, "{line}");
        }
        if let Some(shown) = &shown {
            shown.hear(News::SetUp(progress.clone()));
        }
        tell(progress)
    }
}

/// A clock for how long a request took, where there is one: a browser's WebAssembly has no
/// `Instant`, and there the line has no time.
pub(crate) struct Clock(#[cfg(not(target_arch = "wasm32"))] std::time::Instant);

impl Clock {
    pub(crate) fn start() -> Clock {
        Clock(
            #[cfg(not(target_arch = "wasm32"))]
            std::time::Instant::now(),
        )
    }

    /// ` in N ms`, or nothing where there is no clock.
    pub(crate) fn took(&self) -> String {
        #[cfg(not(target_arch = "wasm32"))]
        return format!(" in {} ms", self.0.elapsed().as_millis());
        #[cfg(target_arch = "wasm32")]
        String::new()
    }
}
