//! The library's own sentences for what a person waits for, so that every program and
//! package that shows progress says the same thing where the wait happens.
//!
//! The first run of a device for a kind of model is slow once: its keys are made on the
//! device and uploaded, some minutes for hundreds of megabytes. Every request after it
//! takes seconds. Someone watching a first run cannot know that unless the lines they are
//! watching say so; [`SetUpLines`] says it in the first line of an upload, keeps it in
//! sight while the megabytes go up, and says when it is over and when keys are sent again. (The wait for a machine at the start of a session has its own sentence:
//! [`crate::wire::Session::cold_start`].)

use crate::device::Progress;

/// What a program says at its end while keys are still going up (the rest of a set-up's, or a
/// renewal's), once it has ended its session: it stays for them, and may be stopped.
pub fn still_sending() -> &'static str {
    "The session has ended. This device's keys are still uploading, and the program ends when they're done. Ctrl-C ends it now, and the next run carries on from there."
}

/// The same for a program that ends at once and cannot stay for them.
pub fn cut_short() -> &'static str {
    "This device's keys were still uploading when the program ended. What has arrived stays, and the next run carries on from there."
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// The lines of a set-up and of the rest of the keys, one for each piece of progress worth
/// a line: give every [`Progress`] to [`SetUpLines::line`] and print what comes back.
#[derive(Default)]
pub struct SetUpLines {
    /// The tenth of an upload the last line was for.
    tenth: u64,
    /// Keys were sent in this run: the set-up had something to do.
    sent: bool,
}

impl SetUpLines {
    pub fn new() -> SetUpLines {
        SetUpLines::default()
    }

    /// The line for a piece of progress, or `None` where it needs none (an upload gets a
    /// line every tenth of the way, not one a part).
    pub fn line(&mut self, progress: &Progress) -> Option<String> {
        let every_tenth = |lines: &mut SetUpLines, sent: u64, of: u64| {
            let tenth = (sent * 10).checked_div(of).unwrap_or(10);
            let due = tenth != lines.tenth;
            lines.tenth = tenth;
            due
        };
        Some(match progress {
            Progress::Release(name) => format!("release {name}"),
            Progress::Fetching(what, bytes) => format!("fetching {what} ({})", megabytes(*bytes)),
            Progress::SecretMade => "made a secret key; it stays on this device".to_string(),
            Progress::Replaces(bundle) => format!(
                "this account already has keys on the service ({bundle}), from another device or an earlier release. These replace them, and another device then has to send its own again"
            ),
            Progress::MakingKeys { made, of } if made == of => format!("made {of} keys"),
            Progress::MakingKeys { made: 0, of } => format!("making {of} keys on this device"),
            Progress::MakingKeys { .. } => return None,
            // Where the wait begins, with its size: what it is, and that it is not what a
            // request costs.
            Progress::Uploading { sent: 0, of } => {
                (self.tenth, self.sent) = (0, true);
                format!(
                    "One-time set-up for this device and this kind of model: its keys are made here and uploaded once ({}). This takes several minutes; after that, requests take seconds.",
                    megabytes(*of)
                )
            }
            Progress::Uploading { sent, of } => {
                self.sent = true;
                if !every_tenth(self, *sent, *of) {
                    return None;
                }
                format!("one-time set-up: sent {} of {}", megabytes(*sent), megabytes(*of))
            }
            Progress::Ready if self.sent => "Set-up finished: this device is ready. If it isn't used for a long time, the service deletes its keys, and the next request sends new ones by itself.".to_string(),
            Progress::Ready => "this device is ready (it was set up earlier)".to_string(),
            Progress::AtOnce(why) => format!("sending every key in one upload: {why}"),
            Progress::Rest { sent: 0, of } => {
                self.tenth = 0;
                format!(
                    "Sending the rest of this device's keys ({}), the last part of the one-time set-up. You can send requests meanwhile.",
                    megabytes(*of)
                )
            }
            Progress::Rest { sent, of } => {
                if !every_tenth(self, *sent, *of) {
                    return None;
                }
                format!("one-time set-up, the rest: sent {} of {}", megabytes(*sent), megabytes(*of))
            }
            Progress::Whole => "One-time set-up complete: the service holds every key of this device.".to_string(),
            Progress::KeyRetired(why) => why.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A first run as a person watches it: the first line of the wait says it happens once
    /// and what requests cost afterwards, every line of the upload says it is the one-time
    /// set-up, and the last says when it will next be needed.
    #[test]
    fn a_first_run_says_that_its_wait_happens_once() {
        let mb = 1_000_000;
        let run = [
            Progress::Release("tacet-1".into()),
            Progress::SecretMade,
            Progress::MakingKeys { made: 0, of: 19 },
            Progress::Uploading { sent: 0, of: 900 * mb },
            Progress::Uploading { sent: 64 * mb, of: 900 * mb },
            Progress::MakingKeys { made: 3, of: 19 },
            Progress::Uploading { sent: 128 * mb, of: 900 * mb },
            Progress::Uploading { sent: 192 * mb, of: 900 * mb },
            Progress::Uploading { sent: 900 * mb, of: 900 * mb },
            Progress::MakingKeys { made: 19, of: 19 },
            Progress::Ready,
            Progress::Rest { sent: 0, of: 1560 * mb },
            Progress::Rest { sent: 64 * mb, of: 1560 * mb },
            Progress::Rest { sent: 1560 * mb, of: 1560 * mb },
            Progress::Whole,
        ];
        let mut lines = SetUpLines::new();
        let said: Vec<String> = run.iter().filter_map(|progress| lines.line(progress)).collect();
        let first = said.iter().find(|line| line.contains("900.0 MB")).unwrap();
        for words in ["One-time set-up", "this kind of model", "uploaded once", "several minutes", "after that, requests take seconds"] {
            assert!(first.contains(words), "{first}");
        }
        // The megabytes on their way: a line every tenth, each saying what it is part of.
        let upload: Vec<&String> = said.iter().filter(|line| line.contains(" of 900.0 MB")).collect();
        assert_eq!(upload.len(), 3, "{said:?}");
        assert!(upload.iter().all(|line| line.starts_with("one-time set-up: sent")));
        let ready = said.iter().find(|line| line.contains("this device is ready")).unwrap();
        assert!(ready.starts_with("Set-up finished") && ready.contains("the next request sends new ones by itself"), "{ready}");
        let rest = said.iter().find(|line| line.contains("1560.0 MB)")).unwrap();
        assert!(rest.contains("the last part of the one-time set-up") && rest.contains("You can send requests meanwhile"), "{rest}");
        assert!(said.last().unwrap().starts_with("One-time set-up complete"));
        // A later start, with nothing to send, makes no claim that anything was just done.
        let mut later = SetUpLines::new();
        assert_eq!(later.line(&Progress::Release("tacet-1".into())).as_deref(), Some("release tacet-1"));
        let ready = later.line(&Progress::Ready).unwrap();
        assert!(ready.contains("this device is ready") && ready.contains("set up earlier") && !ready.contains("finished"), "{ready}");
    }
}
