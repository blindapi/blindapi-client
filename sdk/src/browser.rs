//! What went wrong in the browser, as one of a few fixed sentences ([`trouble`]).
//!
//! A browser's driver puts into its errors what it was given and what it saw: the value it was to
//! type, the field with what is in it, the page around it. So nothing of its words goes on: not into
//! a result, an exception, a log, or the next page's prompt. A package that drives a browser hands
//! the raw words in here where it catches them, once, and goes on with the sentence that comes back.
//! That holds for every call of the driver's: a step's, a snapshot, a look, the hold on requests.

/// The sentences there are. The first is as the model reads it.
const TIMED_OUT: &str = "Timeout exceeded.";
const NOT_FOUND: &str = "The control was not found.";
pub(crate) const COVERED: &str = "Something covers the control.";
const DETACHED: &str = "The control is no longer on the page.";
const NOT_EDITABLE: &str = "The control cannot be changed.";
/// What [`blindapi_page::actions::WRITE`] says of a field that is empty afterwards, or as it was.
const NOT_TAKEN: &str = "The control did not take the value.";
const STOPPED: &str = "The navigation was stopped.";
const CLOSED: &str = "The page is closed.";
const OTHER: &str = "The browser reported an error.";

pub const KINDS: [&str; 9] = [TIMED_OUT, NOT_FOUND, COVERED, DETACHED, NOT_EDITABLE, NOT_TAKEN, STOPPED, CLOSED, OTHER];

/// What Playwright, and others that name things alike, say of each, in lower case: the first that is
/// found decides. (A timeout tells in its log what it waited for, which is the better reason.)
const SAID: [(&str, &[&str]); 7] = [
    (CLOSED, &["has been closed", "target closed", "targetclosederror", "browser closed", "page crashed", "target crashed", "browser has disconnected", "connection closed"]),
    (COVERED, &["intercepts pointer events"]),
    (DETACHED, &["not attached to the dom", "element was detached", "frame was detached", "is detached from", "stale element"]),
    (NOT_EDITABLE, &["element is not editable", "element is not enabled", "element is readonly", "element is not an <input>", "element is not a <select>", "input of type"]),
    (STOPPED, &["err_aborted", "err_blocked_by_client", "err_failed", "ns_binding_aborted", "ns_error", "interrupted by another navigation", "navigation failed"]),
    (NOT_FOUND, &["no element matches", "resolved to 0 elements", "no node found", "no such element", "not found in the current page snapshot"]),
    (TIMED_OUT, &["timeout", "timed out"]),
];

/// The kind of trouble that a driver's raw words tell of: `raw` is the error's name and its text,
/// whole. A sentence of [`KINDS`] comes back as it is, and what is not known is the last of them.
pub fn trouble(raw: &str) -> &'static str {
    if let Some(ours) = KINDS.iter().find(|ours| raw.trim() == **ours) {
        return ours;
    }
    let raw = raw.to_lowercase();
    SAID.iter().find(|(_, words)| words.iter().any(|words| raw.contains(words))).map_or(OTHER, |(kind, _)| kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As Playwright 1.66 says them, with a made-up password where it has the value.
    #[test]
    fn a_drivers_words_become_one_of_ours() {
        for (raw, kind) in [
            ("TimeoutError: Locator.fill: Timeout 5000ms exceeded.\nCall log:\n  - waiting for locator(\"#p\")\n  -   locator resolved to <input value=\"R7#kq2!\" id=\"p\"/>\n  - fill(\"R7#kq2!\")\n  - attempting fill action\n  -   waiting for element to be visible, enabled and editable", TIMED_OUT),
            ("Locator.click: Timeout 5000ms exceeded.\nCall log:\n  - <div class=\"cover\"></div> intercepts pointer events", COVERED),
            ("Locator.fill: Timeout 30000ms exceeded.\n  -   element is not enabled", NOT_EDITABLE),
            ("Error: Locator.fill: Error: Element is not an <input>, <textarea>, <select> or [contenteditable]", NOT_EDITABLE),
            ("Element is not attached to the DOM", DETACHED),
            ("Page.goto: net::ERR_ABORTED at https://www.acme.example/?p=R7%23kq2!", STOPPED),
            ("Page.goto: NS_BINDING_ABORTED", STOPPED),
            ("TargetClosedError: Target page, context or browser has been closed", CLOSED),
            ("Error: Ref e5 not found in the current page snapshot. Try capturing new snapshot.", NOT_FOUND),
            ("TimeoutError: ", TIMED_OUT),
            ("ValueError: R7#kq2!", OTHER),
            ("", OTHER),
        ] {
            assert_eq!(trouble(raw), kind, "{raw}");
        }
        for ours in KINDS {
            assert_eq!(trouble(ours), ours);
            assert_eq!(trouble(&format!(" {ours}\n")), ours);
            assert!(!ours.contains("R7"));
        }
        // A sentence of ours with something more is a driver's.
        assert_eq!(trouble("The page is closed. R7#kq2!"), OTHER);
    }
    /// What the script that writes into a field answers is one of the sentences, word for word: a
    /// package hands it to [`trouble`], and another wording would be the last of them.
    #[test]
    fn what_the_writing_script_answers_is_one_of_ours() {
        let script = blindapi_page::actions::WRITE;
        let said: Vec<&str> = script.split('\'').filter(|words| words.starts_with("The ")).collect();
        assert_eq!(said, [NOT_EDITABLE, DETACHED, NOT_TAKEN]);
        assert!(script.contains("'written'") && !KINDS.contains(&"written"));
        assert_eq!(trouble("written"), OTHER);
    }
}
