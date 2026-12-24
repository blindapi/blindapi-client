//! The display, frame by frame: what each state looks like as text, at 80 columns and at 40,
//! and what its bars and times may never do.

use super::*;
use screen::Screen;
use crate::wire::Session;

#[path = "../tests/support/screen.rs"]
mod screen;

/// A display and the terminal it is drawn on, drawn ten times a second.
struct Seen {
    shown: Shown,
    screen: Screen,
    now: f64,
    /// Everything that was written, for looking at how often and what.
    frames: Vec<String>,
}

impl Seen {
    fn at(columns: usize) -> Seen {
        Seen { shown: Shown::new(false), screen: Screen::new(columns), now: 1000.0, frames: Vec::new() }
    }

    fn hear(&mut self, news: News) -> &mut Seen {
        self.shown.hear(news);
        self.wait(0.0)
    }

    fn wait(&mut self, seconds: f64) -> &mut Seen {
        let until = self.now + seconds;
        loop {
            let frame = self.shown.draw(self.now, self.screen.columns);
            self.screen.write(&frame);
            self.frames.push(frame);
            assert!(!self.screen.cursor_hidden);
            if self.now >= until {
                return self;
            }
            self.now = (self.now + 0.1).min(until);
        }
    }

    fn leave(&mut self) -> String {
        let frame = self.shown.leave(self.now, self.screen.columns);
        self.screen.write(&frame);
        self.shown.over();
        self.screen.shows()
    }

    fn shows(&self) -> String {
        self.screen.shows()
    }

    /// The share of the bar that is full, and the line under it.
    fn bar(&self) -> (f64, String) {
        let shows = self.shows();
        let lines: Vec<&str> = shows.lines().collect();
        let at = lines.iter().position(|line| line.contains('█') || line.contains('░')).unwrap_or_else(|| panic!("no bar:\n{shows}"));
        let cells = lines[at].trim();
        (cells.chars().filter(|c| *c == '█').count() as f64 / cells.chars().count() as f64, lines[at + 1].trim().to_string())
    }
}

/// A session in this state as the service's answer says it, with what is left by its estimate.
fn session(state: &str, reason: &str, seconds: Option<f64>) -> News {
    News::Session(Box::new(as_sent(state, reason, seconds)))
}

fn as_sent(state: &str, reason: &str, seconds: Option<f64>) -> Session {
    serde_json::from_value(serde_json::json!({"id": "s", "state": state, "revision": 1, "reason_kind": reason, "estimate": seconds, "created_at": ""})).unwrap()
}

const MB: u64 = 1_000_000;

fn sent(sent: u64) -> News {
    News::SetUp(Progress::Uploading { sent: sent * MB, of: 900 * MB })
}

/// A whole first run at 80 columns, looked at where each step is under way.
#[test]
fn a_first_run_frame_by_frame() {
    let mut seen = Seen::at(80);
    seen.hear(News::SignIn { address: "https://api.example/device/?code=WDJB-MJHT".into(), code: "WDJB-MJHT".into() }).wait(3.0);
    assert_eq!(seen.shows(), "
  Sign in to BlindAPI

  Open  https://api.example/device/?code=WDJB-MJHT
  Code  WDJB-MJHT

  Allow the sign-in only if the page shows this code.

  ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░████████████░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░
  waiting for you                                                           3s
".replace("░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░████████████░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░", &moving(&seen)));
    seen.wait(4.0).hear(News::SignedIn);
    seen.hear(News::SetUp(Progress::Release("tacet-1".into()))).wait(2.0);
    seen.hear(News::SetUp(Progress::SecretMade)).hear(sent(0)).wait(48.0).hear(sent(225)).wait(1.0);
    assert_eq!(seen.shows(), "
  ✓ Signed in                                                               7s

  Uploading your keys                                                      51s
  █████████████████░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░
  23%  about 2 min left

  Once for this device. After this, requests take seconds.
");
    seen.wait(47.0).hear(sent(450)).wait(96.0).hear(sent(900)).hear(News::SetUp(Progress::Ready));
    seen.hear(session("queued", "", None)).wait(1.0).hear(session("starting", "", Some(226.0)));
    seen.hear(News::Beside(Some(0.0))).wait(90.0).hear(News::Beside(Some(0.51)));
    assert_eq!(seen.shows(), "
  ✓ Signed in                                                               7s
  ✓ Keys uploaded, once for this device                                 3m 14s

  Starting a machine                                                    1m 31s
  █████████████████████████████████████░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░
  about 2 min left

  Once per session. Enterprise keeps one ready: https://blindapi.ai
  The last keys are uploading in the background: 51%
");
    seen.wait(200.0);
    let (_, said) = seen.bar();
    assert_eq!(said, "longer than usual");
    // On from there, by the service's estimate alone: nobody says how far it is.
    seen.hear(News::Beside(None)).hear(session("a_step_of_its_own", "", Some(68.0))).wait(20.0).hear(session("another", "", Some(40.0))).wait(1.0);
    let shows = seen.shows();
    assert!(shows.contains("  ✓ Machine started, once per session ") && shows.contains(" 4m 51s\n\n  Getting your session ready "), "{shows}");
    let (_, said) = seen.bar();
    assert!(["about 50s left", "about 45s left"].contains(&said.as_str()), "{said}");
    seen.wait(29.0).hear(session("ready", "", None));
    seen.hear(News::Asks { doing: Doing::Text, done: 0, of: 1 }).wait(5.0);
    let shows = seen.shows();
    assert!(shows.contains("Reading the text                                                          5s") && shows.contains("about 5s left") && shows.contains("The service never sees the text."), "{shows}");
    seen.wait(4.0).hear(News::Answered { doing: Doing::Text, done: 1, of: 1 });
    assert_eq!(seen.leave(), "
  ✓ Signed in                                                               7s
  ✓ Keys uploaded, once for this device                                 3m 14s
  ✓ Machine started, once per session                                   4m 51s
  ✓ Session ready                                                          50s
  ✓ Text read                                                               9s
");
    // What the program prints next goes under it, after an empty line.
    seen.screen.write("Hi, I'm [first_name].\r\n");
    assert!(seen.shows().ends_with("9s\n\nHi, I'm [first_name].\n"));
    // Requests after that show the bar while they last, and leave nothing.
    let before = seen.shows();
    seen.hear(News::Asks { doing: Doing::Text, done: 0, of: 1 }).wait(3.0);
    assert!(seen.shows().contains("Reading the text"));
    seen.hear(News::Answered { doing: Doing::Text, done: 1, of: 1 });
    assert_eq!(seen.leave(), before);
}

/// The bar line of a frame whose bar only moves.
fn moving(seen: &Seen) -> String {
    let shows = seen.shows();
    let line = shows.lines().find(|line| line.contains('█')).unwrap().trim().to_string();
    let inner = line.trim_matches('░');
    assert!(line.chars().count() == 76 && inner.chars().all(|c| c == '█') && inner.chars().count() <= 12, "{line}");
    line
}

#[test]
fn at_forty_columns_every_line_fits() {
    let mut seen = Seen::at(40);
    seen.hear(News::SignIn { address: "https://api.example/device/?code=WDJB-MJHT".into(), code: "WDJB-MJHT".into() }).wait(2.0);
    // (The address alone goes on in the next row: cutting it would break it.)
    assert!(seen.shows().contains("  Open\nhttps://api.example/device/?code=WDJB-MJ\nHT\n  Code  WDJB-MJHT\n"), "{}", seen.shows());
    seen.hear(News::SignedIn).hear(sent(0)).wait(50.0).hear(sent(450)).wait(1.0);
    assert_eq!(seen.shows(), "
  ✓ Signed in                       2s

  Uploading your keys              51s
  ████████████████░░░░░░░░░░░░░░░░░░░░
  46%  about 50s left

  Once for this device. After this,
  requests take seconds.
");
    seen.wait(50.0).hear(News::SetUp(Progress::Ready)).hear(session("queued", "capacity", None)).wait(5.0);
    let shows = seen.shows();
    assert!(shows.contains("  ✓ Keys uploaded               1m 41s\n") && shows.contains("  Waiting for a machine             5s\n"), "{shows}");
    assert!(shows.lines().all(|line| line.chars().count() <= 40), "{shows}");
}

/// Whatever the service says of the time, what is shown of it only goes down, and where it
/// grows that is said in words; and no bar goes back.
#[test]
fn neither_the_time_left_nor_a_bar_goes_the_wrong_way() {
    let mut seen = Seen::at(80);
    // Estimates that go down and up again, seconds apart: 68, 74, 54, 47, 42 ... to go.
    let news = [(0, 68.0), (6, 74.0), (5, 54.0), (6, 147.0), (5, 142.0), (7, 40.0), (5, 38.0), (5, 36.0), (5, 33.0)];
    let (mut share, mut left, mut slower) = (0.0, f64::MAX, 0);
    for (after, seconds) in news {
        for _ in 0..after * 10 {
            seen.wait(0.1);
            let (now, said) = seen.bar();
            assert!(now >= share, "{said}: {now} after {share}");
            share = now;
            assert!(!said.contains('%'), "an estimate is no measure: {said}");
            if said == "slower than usual" {
                slower += 1;
                continue;
            }
            let number: f64 = said.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap();
            let now = if said.contains("min") { number * 60.0 } else { number };
            assert!(now <= left, "{said}, after {left}");
            left = now;
        }
        seen.hear(session("a_step_of_its_own", "", Some(seconds)));
    }
    assert!(slower > 50, "147 s after 47 is said in words: {slower}");
}

/// An estimate is one: the bar never gets to the end by it, and says when it was wrong.
#[test]
fn a_bar_by_an_estimate_never_fills() {
    let mut seen = Seen::at(80);
    seen.hear(News::Asks { doing: Doing::Text, done: 0, of: 1 });
    let mut before = 0.0;
    for _ in 0..98 {
        seen.wait(0.1);
        let (share, said) = seen.bar();
        assert!(share >= before && share < 0.95 && said.starts_with("about ") && !said.contains('%'), "{share} {said}");
        before = share;
    }
    assert!(before > 0.8, "{before}");
    seen.wait(5.0);
    assert_eq!(seen.bar().1, "longer than usual");
    // The next one goes by how long this one took.
    seen.hear(News::Answered { doing: Doing::Text, done: 1, of: 1 }).hear(News::Asks { doing: Doing::Text, done: 0, of: 1 }).wait(12.0);
    assert!(seen.bar().1.starts_with("about "), "{}", seen.bar().1);
}

/// A step that was given an estimate late begins its bar there and not in the middle.
#[test]
fn waiting_for_a_machine_is_said_as_that_and_the_bar_begins_with_the_machine() {
    let mut seen = Seen::at(80);
    seen.hear(session("queued", "capacity", None)).wait(300.0);
    let shows = seen.shows();
    assert!(shows.contains("Waiting for a machine") && shows.contains("We're short of machines right now."), "{shows}");
    seen.hear(session("starting", "", Some(200.0))).wait(5.0);
    assert!(seen.shows().contains("Starting a machine") && seen.bar().0 < 0.1, "{}", seen.shows());
    // The person has waited since the beginning, and that is the time that is shown.
    seen.wait(100.0).hear(session("ready", "", None));
    let left = seen.leave();
    assert!(left.contains("✓ Machine started, once per session ") && left.ends_with(" 6m 45s\n"), "{left}");
}

/// A session or a request that failed takes its step off the screen; its error is the caller's
/// to show.
#[test]
fn what_failed_leaves_no_line() {
    let mut seen = Seen::at(80);
    seen.hear(session("starting", "", Some(200.0))).wait(20.0);
    seen.hear(session("failed", "service", None));
    assert_eq!(seen.leave(), "\n");
    seen.hear(News::Asks { doing: Doing::Page, done: 0, of: 1 }).wait(5.0);
    assert_eq!(seen.leave(), "\n");
    // And nothing of it is there at the next call.
    seen.wait(3.0);
    assert_eq!(seen.shows(), "\n");
}

/// A terminal made narrower while a step runs: lines wrap, and the next frame still finds the
/// first of them.
#[test]
fn a_change_of_width_leaves_no_rubbish() {
    let mut seen = Seen::at(80);
    seen.screen.write("$ python quickstart.py\r\n");
    seen.hear(sent(0)).wait(40.0).hear(sent(450)).wait(1.0);
    // The terminal lays its rows out again.
    let rows: Vec<String> = seen.screen.rows.iter().map(|row| row.iter().collect()).collect();
    let mut narrow = Screen::new(40);
    rows[..seen.screen.at.0].iter().for_each(|row| narrow.write(&format!("{row}\r\n")));
    seen.screen = narrow;
    seen.wait(1.0);
    let shows = seen.shows();
    assert_eq!(shows.matches("Uploading your keys").count(), 1, "{shows}");
    assert!(shows.starts_with("$ python quickstart.py\n\n  Uploading your keys"), "{shows}");
    seen.shown.hear(News::SetUp(Progress::Ready));
    assert_eq!(seen.leave(), "$ python quickstart.py\n\n  ✓ Keys uploaded                  42s\n");
}

/// Nothing a service sends writes to the terminal.
#[test]
fn an_address_cannot_move_the_cursor() {
    let mut seen = Seen::at(80);
    seen.hear(News::SignIn { address: "https://api.example/\x1b[2J\x1b]0;x\x07\r\n".into(), code: "AB\x1b[31m\u{9b}5A".into() }).wait(1.0);
    seen.shown.say("a line\x1b[2J of somebody's");
    seen.wait(0.1);
    let shows = seen.shows();
    assert!(shows.contains("https://api.example/[2J]0;x\n") && shows.contains("  AB[31m5A\n") && shows.contains("  a line[2J of somebody's\n"), "{shows}");
}

/// Several pieces of one call go by their number; several calls at once are one step, over
/// with the last of them.
#[test]
fn parts_and_threads() {
    let mut seen = Seen::at(80);
    let asks = |done| News::Asks { doing: Doing::Teaching, done, of: 4 };
    let answered = |done| News::Answered { doing: Doing::Teaching, done, of: 4 };
    seen.hear(asks(0)).wait(10.0).hear(answered(1)).hear(asks(1)).wait(1.0);
    assert!(["24%", "25%", "26%"].iter().any(|share| seen.bar().1.starts_with(&format!("{share}  about 30s left"))), "{}", seen.bar().1);
    seen.wait(9.0).hear(answered(2)).hear(asks(2)).wait(10.0).hear(answered(3)).hear(asks(3)).wait(10.0).hear(answered(4));
    assert!(seen.leave().contains("✓ Labels learned                                                         40s"), "{}", seen.shows());
    let (asks, answered) = (News::Asks { doing: Doing::Label, done: 0, of: 1 }, News::Answered { doing: Doing::Label, done: 1, of: 1 });
    seen.hear(asks.clone()).wait(1.0).hear(asks).wait(5.0).hear(answered.clone()).wait(1.0);
    assert!(seen.shows().contains("Sorting the text"));
    seen.hear(answered).wait(0.1);
    assert!(!seen.shows().contains("Sorting the text"));
}

/// What goes up beside the caller's calls takes no step's place. A program that has nothing
/// else to wait for shows it as a step, from where it is.
#[test]
fn the_last_keys_have_a_step_of_their_own_at_the_end() {
    let mut seen = Seen::at(80);
    let beside = seen.shown.beside();
    let rest = |sent| News::SetUp(Progress::Rest { sent, of: 1000 });
    beside.hear(rest(500));
    seen.wait(1.0);
    assert_eq!(seen.shows(), "\n", "beside nothing else it is not shown");
    seen.hear(News::Asks { doing: Doing::Text, done: 0, of: 1 });
    // (Another device's session and its set-up are not this call's.)
    beside.hear(session("ready", "", None));
    beside.hear(News::SetUp(Progress::Ready));
    beside.hear(News::Renewal(Some(Progress::Uploading { sent: 550, of: 1000 })));
    let shows = seen.wait(1.0).shows();
    assert!(shows.contains("Reading the text") && shows.contains("The last keys are uploading in the background: 55%"), "{shows}");
    seen.hear(News::Answered { doing: Doing::Text, done: 1, of: 1 }).leave();
    seen.shown.staying();
    seen.wait(1.0);
    beside.hear(rest(600));
    let shows = seen.wait(3.0).shows();
    assert!(shows.contains("Uploading the last keys") && shows.contains("The session has ended. Ctrl-C ends this now, and the next run carries on.") && seen.bar().0 > 0.55, "{shows}");
    beside.hear(News::SetUp(Progress::Whole));
    assert!(seen.wait(0.1).leave().contains("✓ All keys uploaded, once for this device"));
    // Asked for in a call of its own it is that call's step.
    seen.hear(rest(0)).wait(10.0).hear(rest(250)).wait(1.0);
    assert!(seen.shows().contains("Uploading the last keys") && !seen.shows().contains("session has ended"), "{}", seen.shows());
}

/// Nothing is written where nothing changes, and a bar fills a cell in eight parts where there
/// are colours.
#[test]
fn a_frame_like_the_last_is_not_written() {
    let shown = Shown::new(true);
    assert_eq!(shown.draw(0.0, 80), "");
    shown.hear(sent(0));
    shown.hear(sent(90));
    assert!(shown.draw(1.0, 80).contains("\x1b[36;100m"));
    assert_eq!(shown.draw(1.0, 80), "");
    let line = bar(10, Some(0.25), 0, true).text(true);
    assert_eq!(line, "\x1b[36;100m██▌       \x1b[0m");
    assert_eq!(bar(10, Some(0.25), 0, false).text(false), "██░░░░░░░░");
    assert_eq!(Shown::new(true).leave(1.0, 80), "");
    // Too narrow for anything: nothing, and nothing goes wrong.
    assert_eq!(shown.draw(2.0, 10), "");
}

#[test]
fn it_shows_by_itself_only_where_the_environment_asks_at_a_terminal() {
    let with = |set: &'static [(&'static str, &'static str)]| move |name: &str| set.iter().find(|(known, _)| *known == name).map(|(_, value)| value.to_string());
    for on in ["1", "true", "ON", "yes"] {
        let set: &'static [(&str, &str)] = Box::leak(Box::new([("BLINDAPI_PROGRESS", on)]));
        assert!(by_itself(true, with(set)) && !by_itself(false, with(set)), "{on}");
    }
    for off in [&[][..], &[("TERM", "xterm-256color")], &[("BLINDAPI_PROGRESS", "0")], &[("BLINDAPI_PROGRESS", "")], &[("BLINDAPI_PROGRESS", "off")]] {
        assert!(!by_itself(true, move |name| off.iter().find(|(known, _)| *known == name).map(|(_, value)| value.to_string())), "{off:?}");
    }
    // The program shows it to a person at a terminal without being asked.
    assert!(for_the_program(true, with(&[("TERM", "xterm-256color")])) && for_the_program(true, with(&[])));
    assert!(!for_the_program(false, with(&[("TERM", "xterm-256color")])));
    for off in [&[("CI", "true")][..], &[("CI", "1")], &[("TERM", "dumb")], &[("BLINDAPI_PROGRESS", "0")], &[("BLINDAPI_PROGRESS", "off")]] {
        assert!(!for_the_program(true, move |name| off.iter().find(|(known, _)| *known == name).map(|(_, value)| value.to_string())), "{off:?}");
    }
    assert!(for_the_program(true, with(&[("CI", "false"), ("BLINDAPI_PROGRESS", "1")])) && for_the_program(true, with(&[("CI", "")])));
    assert!(in_color(with(&[])) && in_color(with(&[("NO_COLOR", "")])) && !in_color(with(&[("NO_COLOR", "1")])));
}

/// Keys the service no longer has: why, for as long as the new ones are on their way. And the
/// wait for a key that has just changed is said as that.
#[test]
fn new_keys_say_why() {
    let mut seen = Seen::at(80);
    seen.hear(News::SetUp(Progress::Release("tacet-1".into()))).hear(News::SetUp(Progress::KeyRetired(crate::Retired::KeysDeleted.words())));
    seen.hear(News::SetUp(Progress::SecretMade)).hear(sent(0)).wait(30.0).hear(sent(450)).wait(1.0);
    let shows = seen.shows();
    assert!(shows.contains("Renewing your key") && shows.contains("\n  You deleted the keys the service held for this device.\n") && !shows.contains("are made and sent now"), "{shows}");
    seen.hear(News::SetUp(Progress::Ready));
    let mut switching = as_sent("queued", "", Some(60.0));
    switching.switching = true;
    seen.hear(News::Session(Box::new(switching))).wait(5.0);
    assert!(seen.shows().contains("Switching to your new key"), "{}", seen.shows());
    assert!(seen.hear(session("ready", "", None)).leave().contains("✓ Switched to the new key"));
}
