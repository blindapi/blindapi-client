//! What a person at a terminal sees while the library works: the steps that are done, a line
//! each with its time, and under them the one that is running, with a bar. It is for somebody
//! who watches; a program that wants lines has the log ([`crate::logs`]).
//!
//! ```text
//!   ✓ Signed in                                                               7s
//!   ✓ Keys uploaded, once for this device                                 3m 12s
//!
//!   Starting a machine                                                    1m 48s
//!   ████████████████████████████████████████░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░
//!   about 2 min left
//!
//!   Once per session. Enterprise keeps one ready: https://blindapi.ai
//! ```
//!
//! It is written once, here, for the command and for every package. This module has no
//! terminal and no clock: [`Shown::draw`] is given the time and the width and gives back the
//! text to write, all of it at once, so that Rust, Python and Node write the same frames
//! (`native::Live` does it for the first two, on a thread). Who calls the library
//! decides when it is drawn: only while a call of theirs is running, and [`Shown::leave`] before
//! that call returns, so that nothing is ever drawn over a prompt. What goes on after a call
//! (the last of a device's keys going up) is shown in the next one.
//!
//! What it says never tells how a decryption came out: a request is over when its answer has
//! arrived, before anybody has looked at it. Nothing of a text, a page or a result is in it.
//! What comes from the service and is shown (the sign-in's address and code) is shown without
//! any control character, so that no answer writes to the terminal.
//!
//! The bars. Where the library knows how far a step is, the bar and its percentage go by that.
//! Where nobody can know, they go by an estimate, the service's or how long the last request
//! took: the bar then slows towards its end and does not reach it, no percentage is shown, and
//! once the time is up it changes to one that only moves. No bar goes backwards, and the time
//! left never goes up: where it would, that is said in words.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::device::Progress;
use crate::wire::{Session, SessionState, ENTERPRISE};

/// Something that happened, for whoever is watching.
#[derive(Clone, Debug)]
pub(crate) enum News {
    /// The person has to open the address and look for the code there.
    SignIn { address: String, code: String },
    SignedIn,
    /// Of a set-up, or of the rest of the keys.
    SetUp(Progress),
    /// A renewal of the key began, or its keys go up.
    Renewal(Option<Progress>),
    Renewed,
    Session(Box<Session>),
    /// A request of the model's is about to go: `done` of the call's `of` parts have been
    /// answered so far.
    Asks { doing: Doing, done: usize, of: usize },
    Answered { doing: Doing, done: usize, of: usize },
    /// A request that got no answer.
    Lost { doing: Doing },
    /// Of what goes on beside the caller's calls: how far an upload is, or that it is over.
    Beside(Option<f64>),
    /// The program has nothing more to do than to wait for the last of the keys.
    Staying,
    /// A line for the person, above the step that is running.
    Say(String),
}

/// What a request is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Doing {
    Page,
    Text,
    Teaching,
    Label,
    Vector,
}

impl Doing {
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Doing::Page => ("Reading the page", "Page read"),
            Doing::Text => ("Reading the text", "Text read"),
            Doing::Teaching => ("Learning the labels", "Labels learned"),
            Doing::Label => ("Sorting the text", "Text sorted"),
            Doing::Vector => ("Embedding the text", "Text embedded"),
        }
    }
}

/// How long a request is taken to last before one has been seen.
const REQUEST_SECONDS: f64 = 10.0;
/// A step shorter than this leaves no line.
const WORTH_A_LINE: f64 = 1.0;
/// How wide it is at most, and below which width it says things shorter.
const WIDEST: usize = 80;
const NARROW: usize = 70;
/// Below this nothing is drawn.
const TOO_NARROW: usize = 24;
const ONCE_FOR_THE_DEVICE: &str = "Once for this device. After this, requests take seconds.";
const SEALED_PAGE: &str = "Encrypted on this device. The service never sees the page.";
const SEALED_TEXT: &str = "Encrypted on this device. The service never sees the text.";
const ALL_KEYS: &str = "All keys uploaded, once for this device";
const CARRIES_ON: &str = "Ctrl-C ends this now, and the next run carries on.";
const LAST_KEYS: &str = "The session has ended. Ctrl-C ends this now, and the next run carries on.";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    SignIn,
    SetUp,
    Machine,
    Load,
    Asks(Doing),
    LastKeys,
}

/// How far a step is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pace {
    Unknown,
    /// Over at about `ends`, by an estimate there has been since `from` (both seconds after
    /// the step began).
    About { from: f64, ends: f64 },
    /// So much of it was done at `at` (seconds after the step began), and the next news comes
    /// at `next` or before; what is between is filled in at the pace so far.
    Known { share: f64, at: f64, next: f64, left: Option<f64> },
}

#[derive(Clone, Debug)]
struct Step {
    kind: Kind,
    name: &'static str,
    /// The line it leaves; none where it is empty.
    past: &'static str,
    notes: Vec<String>,
    /// The sign-in's address and code.
    open: Option<(String, String)>,
    began: f64,
    pace: Pace,
    /// An estimate that was passed stays passed.
    over: bool,
    /// What the bar shows, which goes after what is known and never back.
    shown: f64,
    left: Left,
    /// Requests of the same kind on their way at once (from several threads).
    pending: usize,
}

/// The time left as it is said: it never goes up.
#[derive(Clone, Copy, Debug, Default)]
struct Left {
    said: Option<f64>,
    slower: bool,
}

impl Left {
    /// `known` seconds are left, `passed` after the last time this was asked.
    fn now(&mut self, known: f64, passed: f64) -> String {
        let expected = (self.said.unwrap_or(known) - passed).max(0.0);
        // Slower by enough to be worth saying, and until it has caught up.
        self.slower = known > expected * 1.35 + if self.slower { 3.0 } else { 8.0 };
        let nearer = expected + (known - expected) * (passed / 4.0).min(1.0);
        self.said = Some(if self.slower { expected } else { nearer.min(self.said.unwrap_or(known)).max(0.0) });
        match self.slower {
            true => "slower than usual".to_string(),
            false => about(self.said.unwrap_or_default()),
        }
    }
}

fn about(seconds: f64) -> String {
    match seconds {
        s if s >= 90.0 => format!("about {:.0} min left", s / 60.0),
        s if s > 55.0 => "about 1 min left".to_string(),
        s => format!("about {:.0}s left", ((s / 5.0).ceil() * 5.0).max(5.0)),
    }
}

/// How long something has taken: `48s`, `4m 51s`, `1h 02m`.
pub(crate) fn took(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s:02}s"),
        (h, m, _) => format!("{h}h {m:02}m"),
    }
}

impl Step {
    fn new(kind: Kind, name: &'static str, past: &'static str, now: f64) -> Step {
        Step {
            kind,
            name,
            past,
            notes: Vec::new(),
            open: None,
            began: now,
            pace: Pace::Unknown,
            over: false,
            shown: 0.0,
            left: Left::default(),
            pending: 0,
        }
    }

    /// The bar, and what is said under it, `passed` seconds after the last time. `None` for a
    /// bar that only moves.
    fn go(&mut self, now: f64, passed: f64) -> (Option<f64>, String) {
        let t = now - self.began;
        let (target, said) = match self.pace {
            Pace::Unknown => return (None, String::new()),
            Pace::About { from, ends } => {
                self.over |= t >= ends;
                if self.over {
                    return (None, "longer than usual".into());
                }
                // Slower and slower, and short of the end when the time is up.
                (0.94 * (1.0 - (1.0 - (t - from) / (ends - from)).powf(1.5)), self.left.now(ends - t, passed))
            }
            Pace::Known { share, at, next, left } => {
                let pace = if at > 0.0 { share / at } else { 0.0 };
                let target = (share + pace * (t - at)).min(share + (next - share) * 0.95).min(0.995);
                (target, left.map(|left| self.left.now((left - (t - at)).max(0.0), passed)).unwrap_or_default())
            }
        };
        let nearer = self.shown + (target - self.shown) * (1.0 - (-passed / 0.4).exp());
        self.shown = nearer.max(self.shown);
        let said = match self.pace {
            Pace::Known { .. } => format!("{:>2}%  {said}", (self.shown * 100.0) as u32).trim_end().to_string(),
            _ => said,
        };
        (Some(self.shown), said)
    }
}

/// How a stretch of text looks.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    Plain,
    Bold,
    Dim,
    Tick,
    Code,
    Bar,
}

/// A line: stretches of text with their looks. Its width is its characters', all of which are
/// one cell wide.
#[derive(Clone, Debug, Default)]
struct Line(Vec<(Look, String)>);

impl Line {
    fn of(look: Look, text: impl Into<String>) -> Line {
        Line(vec![(look, text.into())])
    }

    fn and(mut self, look: Look, text: impl Into<String>) -> Line {
        self.0.push((look, text.into()));
        self
    }

    fn width(&self) -> usize {
        self.0.iter().map(|(_, text)| text.chars().count()).sum()
    }

    /// With `right` at the right edge of `width`.
    fn ending(self, right: String, width: usize) -> Line {
        let room = width.saturating_sub(self.width() + right.chars().count()).max(1);
        self.and(Look::Plain, " ".repeat(room)).and(Look::Dim, right)
    }

    fn text(&self, color: bool) -> String {
        let looks = |look: &Look| match look {
            Look::Plain => "",
            Look::Bold => "1",
            Look::Dim => "2",
            Look::Tick => "32",
            Look::Code => "1;36",
            // The bar's empty part is its background, so that a cell can be filled in part.
            Look::Bar => "36;100",
        };
        self.0
            .iter()
            .map(|(look, text)| match (color, looks(look)) {
                (false, _) | (_, "") => text.clone(),
                (true, code) => format!("\x1b[{code}m{text}\x1b[0m"),
            })
            .collect()
    }
}

/// A bar of `width` cells: filled up to `share`, or, with none, a stretch that moves.
fn bar(width: usize, share: Option<f64>, tick: u64, color: bool) -> Line {
    let empty = if color { ' ' } else { '░' };
    let cells: String = match share {
        None => {
            let size = (width / 6).max(3);
            let at = (tick as usize % (width + size)) as isize - size as isize;
            (0..width as isize).map(|cell| if (at..at + size as isize).contains(&cell) { '█' } else { empty }).collect()
        }
        Some(share) => {
            let eighths = (share.clamp(0.0, 1.0) * width as f64 * 8.0) as usize;
            // (Without colours there is no background to fill a cell against.)
            let part = if color { [None, Some('▏'), Some('▎'), Some('▍'), Some('▌'), Some('▋'), Some('▊'), Some('▉')][eighths % 8] } else { None };
            let filled = std::iter::repeat_n('█', eighths / 8).chain(part);
            filled.chain(std::iter::repeat(empty)).take(width).collect()
        }
    };
    Line::of(Look::Bar, cells)
}

/// Text cut between words into lines of at most `width`.
fn wrapped(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let last = lines.last_mut().expect("never empty");
        if !last.is_empty() && last.chars().count() + 1 + word.chars().count() > width {
            lines.push(word.to_string());
        } else {
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(word);
        }
    }
    lines
}

/// Without anything that would move the cursor or change the terminal.
fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

struct Inner {
    color: bool,
    /// What was heard since the last frame. It has no time of its own (this module has no
    /// clock): it happened when the next frame is drawn.
    heard: VecDeque<News>,
    now: Option<Step>,
    /// Lines that stay and are not on the screen yet: steps that are over, with their time,
    /// and what somebody had to say.
    over: Vec<(String, Option<f64>)>,
    /// Whether this call has left a line, and whether a request has been answered since the
    /// last session began: an ordinary request leaves none.
    left_any: bool,
    asked: bool,
    /// How far the last of the keys are, while they go up beside everything else.
    behind: Option<f64>,
    uploaded: bool,
    renewing: bool,
    /// How long requests of each kind took, the last time.
    typical: Vec<(Doing, f64)>,
    /// The widths of the lines on the screen that the next frame is drawn over.
    drawn: Vec<usize>,
    last: Option<f64>,
    written: String,
}

/// What a terminal shows of one device's work, or of several devices' of one program: clones
/// are the same display. Silent until somebody draws it.
#[derive(Clone)]
pub struct Shown {
    inner: Arc<Mutex<Inner>>,
    beside: bool,
}

/// What is heard and not drawn is kept up to this: a display nobody draws does not grow.
const HEARD: usize = 256;

impl Shown {
    /// `color` is whether to use colours and other looks.
    pub fn new(color: bool) -> Shown {
        let inner = Inner {
            color,
            heard: VecDeque::new(),
            now: None,
            over: Vec::new(),
            left_any: false,
            asked: false,
            behind: None,
            uploaded: false,
            renewing: false,
            typical: Vec::new(),
            drawn: Vec::new(),
            last: None,
            written: String::new(),
        };
        Shown { inner: Arc::new(Mutex::new(inner)), beside: false }
    }

    /// The same display for a device that works beside the caller's calls (the last of the
    /// keys going up, a renewal, on a thread of their own): it takes no step's place and is a
    /// line under the one that is running.
    pub fn beside(&self) -> Shown {
        Shown { beside: true, ..self.clone() }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        // (A thread that panicked while it drew left nothing half done that matters here.)
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn hear(&self, news: News) {
        let share = |sent: u64, of: u64| Some(sent as f64 / of.max(1) as f64);
        let news = match news {
            news if !self.beside => news,
            News::SetUp(Progress::Rest { sent, of } | Progress::Uploading { sent, of }) => News::Beside(share(sent, of)),
            News::Renewal(Some(Progress::Uploading { sent, of })) => News::Beside(share(sent, of)),
            News::SetUp(Progress::Whole) | News::Renewed => News::Beside(None),
            _ => return,
        };
        let mut inner = self.inner();
        if inner.heard.len() >= HEARD {
            inner.heard.pop_front();
        }
        inner.heard.push_back(news);
    }

    /// The program waits for the last of its keys and for nothing else
    /// ([`crate::words::still_sending`] is what a log says then).
    pub fn staying(&self) {
        self.hear(News::Staying);
    }

    /// A line for the person who watches, above what is running, where a program would have
    /// written it to standard error itself. It stays.
    pub fn say(&self, line: &str) {
        self.hear(News::Say(line.to_string()));
    }

    /// The next frame: what to write to the terminal, whose width is `columns`, at `now`
    /// (seconds from any fixed moment, never going back). Empty where nothing changes. About
    /// ten times a second makes the bars smooth.
    pub fn draw(&self, now: f64, columns: usize) -> String {
        self.inner().draw(now, columns, false)
    }

    /// The last frame of a call: what is running is taken off the screen, the lines of what is
    /// done stay, and the cursor is where the program's own output goes on.
    ///
    /// A step that has not ended is there again at the next frame, if there is one before
    /// [`Shown::over`].
    pub fn leave(&self, now: f64, columns: usize) -> String {
        self.inner().draw(now, columns, true)
    }

    /// The call is over: whatever step it left without an end (it failed) is no step of the
    /// next one's.
    pub fn over(&self) {
        let mut inner = self.inner();
        inner.now = None;
        inner.renewing = false;
        inner.uploaded = false;
    }
}

impl Inner {
    fn draw(&mut self, now: f64, columns: usize, leaves: bool) -> String {
        while let Some(news) = self.heard.pop_front() {
            self.take(news, now);
        }
        let passed = now - self.last.replace(now).unwrap_or(now);
        if columns < TOO_NARROW {
            return String::new();
        }
        let width = columns.min(WIDEST) - 2;
        let mut first = Vec::new();
        for (name, seconds) in std::mem::take(&mut self.over) {
            if !std::mem::replace(&mut self.left_any, true) {
                first.push(Line::default());
            }
            let Some(seconds) = seconds else {
                first.extend(wrapped(&name, width - 2).into_iter().map(|line| Line::of(Look::Plain, format!("  {line}"))));
                continue;
            };
            // At a narrow terminal, what comes after the comma goes.
            let name = if columns < NARROW { name.split(',').next().unwrap_or(&name) } else { &name };
            first.push(Line::of(Look::Plain, "  ").and(Look::Tick, "✓").and(Look::Plain, format!(" {name}")).ending(took(seconds), width));
        }
        let live = match leaves {
            true => {
                let any = std::mem::replace(&mut self.left_any, false);
                if any { vec![Line::default()] } else { Vec::new() }
            }
            false => self.live(now, passed, columns),
        };
        // A line as wide as the terminal or wider (only an address may be) cannot be cleared
        // behind, so what was there is cleared before it.
        let wide = first.iter().chain(&live).any(|line| line.width() >= columns);
        let mut body = if wide { "\r\x1b[J".to_string() } else { String::new() };
        for line in first.iter().chain(&live) {
            body += &format!("\r{}{}\n", line.text(self.color), if line.width() < columns { "\x1b[K" } else { "" });
        }
        // Rows on the screen: a line wider than it is now takes several, whatever it took when
        // it was drawn.
        let rows = |widths: &[usize]| widths.iter().map(|width| width.div_ceil(columns).max(1)).sum::<usize>();
        let up = rows(&self.drawn);
        let widths: Vec<usize> = live.iter().map(Line::width).collect();
        let had: Vec<usize> = first.iter().map(Line::width).chain(widths.iter().copied()).collect();
        if up > rows(&had) {
            body.push_str("\x1b[J");
        }
        if first.is_empty() && !leaves && up == rows(&widths) && body == self.written {
            return String::new();
        }
        if first.is_empty() && self.drawn.is_empty() && live.is_empty() {
            return String::new();
        }
        self.drawn = if leaves { Vec::new() } else { widths };
        self.written = if leaves || !first.is_empty() { String::new() } else { body.clone() };
        let up = if up > 0 { format!("\x1b[{up}A") } else { String::new() };
        // One write, held back by the terminal until it is whole where it knows how, and with
        // the cursor out of sight only while it is written: a program that is stopped at any
        // moment leaves the cursor on.
        format!("\x1b[?2026h\x1b[?25l{up}{body}\x1b[?25h\x1b[?2026l")
    }

    /// The step that is running.
    fn live(&mut self, now: f64, passed: f64, columns: usize) -> Vec<Line> {
        let (color, tick) = (self.color, (now * 12.0) as u64);
        let width = columns.min(WIDEST) - 2;
        let behind = self.behind.map(|share| {
            let share = (share * 100.0) as u32;
            match columns < NARROW {
                true => format!("The last keys upload meanwhile: {share}%"),
                false => format!("The last keys are uploading in the background: {share}%"),
            }
        });
        let Some(step) = self.now.as_mut() else { return Vec::new() };
        let (share, said) = step.go(now, passed);
        let elapsed = took(now - step.began);
        let mut lines = vec![Line::default()];
        let dim = |text: &str| wrapped(text, width - 4).into_iter().map(|line| Line::of(Look::Plain, "  ").and(Look::Dim, line)).collect::<Vec<_>>();
        let mut bar = Line::of(Look::Plain, "  ");
        bar.0.extend(self::bar(width - 2, share, tick, color).0);
        if let Some((address, code)) = &step.open {
            lines.push(Line::of(Look::Plain, "  ").and(Look::Bold, step.name));
            lines.push(Line::default());
            // The address stands so that it can be clicked and copied: never cut by this, and
            // on a line of its own where it would not fit beside its word.
            if address.chars().count() + 8 <= columns {
                lines.push(Line::of(Look::Dim, "  Open  ").and(Look::Bold, address.clone()));
            } else {
                lines.push(Line::of(Look::Dim, "  Open"));
                lines.push(Line::of(Look::Bold, address.clone()));
            }
            lines.push(Line::of(Look::Dim, "  Code  ").and(Look::Code, code.clone()));
            lines.push(Line::default());
            step.notes.iter().for_each(|note| lines.extend(dim(note)));
            lines.push(Line::default());
            lines.push(bar);
            lines.push(Line::of(Look::Dim, "  waiting for you").ending(elapsed, width));
            lines.push(Line::default());
            return lines;
        }
        lines.push(Line::of(Look::Plain, "  ").and(Look::Bold, step.name).ending(elapsed, width));
        lines.push(bar);
        lines.push(Line::of(Look::Plain, format!("  {said}")));
        lines.push(Line::default());
        step.notes.iter().for_each(|note| lines.extend(dim(note)));
        if let Some(behind) = behind {
            lines.push(Line::of(Look::Plain, "  ").and(Look::Dim, behind));
        }
        lines.push(Line::default());
        lines
    }

    /// The step of this kind that is running, or a new one in the place of whatever was.
    fn step(&mut self, kind: Kind, name: &'static str, past: &'static str, now: f64) -> &mut Step {
        if self.now.as_ref().is_none_or(|step| step.kind != kind) {
            self.now = Some(Step::new(kind, name, past, now));
        }
        let step = self.now.as_mut().expect("just put there");
        (step.name, step.past) = (name, past);
        step
    }

    fn finish(&mut self, kind: Kind, now: f64) {
        if self.now.as_ref().is_some_and(|step| step.kind == kind) {
            let step = self.now.take().expect("just seen");
            if !step.past.is_empty() && now - step.began >= WORTH_A_LINE {
                self.over.push((step.past.to_string(), Some(now - step.began)));
            }
        }
    }

    fn take(&mut self, news: News, now: f64) {
        match news {
            News::SignIn { address, code } => {
                let step = self.step(Kind::SignIn, "Sign in to BlindAPI", "Signed in", now);
                step.open = Some((printable(&address), printable(&code)));
                step.notes = vec!["Allow the sign-in only if the page shows this code.".into()];
            }
            News::SignedIn => self.finish(Kind::SignIn, now),
            News::SetUp(progress) => self.set_up(progress, now),
            News::Renewal(progress) => {
                self.renewing = true;
                match progress {
                    Some(progress) => self.set_up(progress, now),
                    None => {
                        self.step(Kind::SetUp, "Renewing your key", "Key renewed", now).pace = Pace::Unknown;
                    }
                }
            }
            News::Renewed => {
                self.finish(Kind::SetUp, now);
                (self.renewing, self.uploaded) = (false, false);
            }
            News::Session(session) => self.session(&session, now),
            News::Asks { doing, done, of } => {
                let typical = self.typical.iter().find(|(kind, _)| *kind == doing).map_or(REQUEST_SECONDS, |(_, seconds)| *seconds);
                let (name, past) = doing.words();
                // The first request of a session is a step like the ones before it; one after
                // that is what a person came for, and leaves nothing.
                let past = if self.asked && !self.left_any { "" } else { past };
                let step = self.step(Kind::Asks(doing), name, past, now);
                step.pending += usize::from(done == 0);
                step.notes = vec![if doing == Doing::Page { SEALED_PAGE } else { SEALED_TEXT }.to_string()];
                let at = now - step.began;
                step.pace = match of {
                    0 | 1 => Pace::About { from: at, ends: at + typical },
                    _ => {
                        let left = if done > 0 { at / done as f64 } else { typical } * (of - done) as f64;
                        Pace::Known { share: done as f64 / of as f64, at, next: (done + 1) as f64 / of as f64, left: Some(left) }
                    }
                };
            }
            News::Answered { doing, done, of } => {
                let Some(step) = self.now.as_mut().filter(|step| step.kind == Kind::Asks(doing) && done >= of) else { return };
                step.pending = step.pending.saturating_sub(1);
                if step.pending == 0 {
                    let each = (now - step.began) / of.max(1) as f64;
                    self.typical.retain(|(kind, _)| *kind != doing);
                    self.typical.push((doing, each.max(1.0)));
                    self.finish(Kind::Asks(doing), now);
                    self.asked = true;
                }
            }
            News::Lost { doing } => {
                let Some(step) = self.now.as_mut().filter(|step| step.kind == Kind::Asks(doing)) else { return };
                step.pending = step.pending.saturating_sub(1);
                if step.pending == 0 {
                    self.now = None;
                }
            }
            News::Beside(share) => match (self.now.as_mut().filter(|step| step.kind == Kind::LastKeys), share) {
                (Some(step), Some(share)) => known(step, share, now),
                (Some(_), None) => self.finish(Kind::LastKeys, now),
                (None, share) => self.behind = share,
            },
            News::Say(text) => self.over.push((printable(&text), None)),
            News::Staying => {
                let share = self.behind.take();
                let step = self.step(Kind::LastKeys, "Uploading the last keys", ALL_KEYS, now);
                step.notes = vec![LAST_KEYS.into()];
                if let Some(share) = share {
                    step.shown = share;
                    step.pace = Pace::Known { share, at: 0.0, next: share, left: None };
                }
            }
        }
    }

    fn set_up(&mut self, progress: Progress, now: f64) {
        let (name, past) = match (self.renewing, self.uploaded) {
            (true, _) => ("Renewing your key", "Key renewed"),
            (false, true) => ("Uploading your keys", "Keys uploaded, once for this device"),
            (false, false) => ("Setting up this device", "Set up on this device"),
        };
        match progress {
            Progress::Uploading { sent, of } | Progress::Rest { sent, of } if of == 0 || sent > of => {}
            Progress::Uploading { sent, of } => {
                let fresh = !std::mem::replace(&mut self.uploaded, true);
                let renewing = self.renewing;
                let step = match renewing {
                    true => self.step(Kind::SetUp, name, past, now),
                    false => self.step(Kind::SetUp, "Uploading your keys", "Keys uploaded, once for this device", now),
                };
                let note = if renewing { "This key takes the place of the one in use." } else { ONCE_FOR_THE_DEVICE };
                if fresh || step.notes.is_empty() {
                    step.notes.insert(0, note.into());
                }
                known(step, sent as f64 / of as f64, now);
            }
            Progress::Rest { sent, of } => {
                let step = self.step(Kind::LastKeys, "Uploading the last keys", ALL_KEYS, now);
                step.notes = vec![CARRIES_ON.into()];
                known(step, sent as f64 / of as f64, now);
            }
            Progress::Whole => self.finish(Kind::LastKeys, now),
            Progress::Ready => {
                self.finish(Kind::SetUp, now);
                self.uploaded = false;
                self.renewing = false;
            }
            Progress::Replaces(_) => {
                let step = self.step(Kind::SetUp, name, past, now);
                step.notes.push("They replace the keys this account had from another device.".into());
            }
            Progress::KeyRetired(why) => {
                self.renewing = true;
                // Keys the service no longer has: why, for as long as the new ones are on their
                // way. (A key that came to its end is renewed as a matter of course.)
                let why = why.strip_suffix(crate::tally::NEW_ONES).map(|why| why.trim().to_string());
                self.step(Kind::SetUp, "Renewing your key", "Key renewed", now).notes.extend(why);
            }
            Progress::Release(_) | Progress::Fetching(..) | Progress::SecretMade | Progress::MakingKeys { .. } | Progress::AtOnce(_) => {
                self.step(Kind::SetUp, name, past, now);
            }
        }
    }

    fn session(&mut self, session: &Session, now: f64) {
        match session.state {
            SessionState::Queued | SessionState::Starting => {
                let short = session.why();
                let (kind, name, past) = match short {
                    Some(_) => (Kind::Machine, "Waiting for a machine", "Machine started, once per session"),
                    None if session.switching => (Kind::Load, "Switching to your new key", "Switched to the new key"),
                    None if session.is_under_way() => (Kind::Load, "Getting your session ready", "Session ready"),
                    None => (Kind::Machine, "Starting a machine", "Machine started, once per session"),
                };
                if kind == Kind::Load {
                    self.finish(Kind::Machine, now);
                }
                let step = self.step(kind, name, past, now);
                step.notes = match short {
                    Some(why) => vec![why.to_string()],
                    None if kind == Kind::Machine && !session.on_enterprise() => vec![format!("Once per session. Enterprise keeps one ready: {ENTERPRISE}")],
                    None => vec!["Once per session.".to_string()],
                };
                // Nobody knows how far it is, only about how long it takes. A later estimate
                // moves the end and not the beginning.
                step.pace = session.estimate.map_or(Pace::Unknown, |seconds| {
                    let at = now - step.began;
                    let from = if let Pace::About { from, .. } = step.pace { from } else { at };
                    Pace::About { from, ends: at + seconds.max(1.0) }
                });
                if short.is_some() {
                    step.over = false;
                }
            }
            SessionState::Ready => {
                self.finish(Kind::Machine, now);
                self.finish(Kind::Load, now);
                self.asked = false;
            }
            SessionState::Ended | SessionState::Failed => {
                if self.now.as_ref().is_some_and(|step| matches!(step.kind, Kind::Machine | Kind::Load)) {
                    self.now = None;
                }
            }
        }
    }
}

/// So much of the step is done, by a count of it.
fn known(step: &mut Step, share: f64, now: f64) {
    let at = now - step.began;
    let (from, since) = match step.pace {
        Pace::Known { share, at, .. } => (share, at),
        _ => (0.0, at),
    };
    // (Told the same twice, the clock of the last piece goes on.)
    let (at, grew) = if share > from { (at, share - from) } else { (since, 0.0) };
    let left = (share > 0.0 && at > 0.0).then(|| at * (1.0 - share) / share);
    step.pace = Pace::Known { share, at, next: (share + grew).min(1.0), left };
}

/// Whether a display shows without the program asking for it: only where the environment asks,
/// with `$BLINDAPI_PROGRESS` set to `1`, `true`, `on` or `yes`, and only at a terminal. With nothing asked for, the
/// library writes nothing by itself. A package that was told to show it or not goes by that
/// and does not ask. `variable` reads the environment.
pub fn by_itself(terminal: bool, variable: impl Fn(&str) -> Option<String>) -> bool {
    let on = |value: String| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes");
    terminal && variable("BLINDAPI_PROGRESS").is_some_and(on)
}

/// Whether the `blindapi` program shows its display: a person who runs it at a terminal sees
/// how far it is, as the output of the tool they ran. Not where output is kept by a machine,
/// and not with `$BLINDAPI_PROGRESS` set to `0`.
pub fn for_the_program(terminal: bool, variable: impl Fn(&str) -> Option<String>) -> bool {
    let set = |name: &str| variable(name).filter(|value| !value.is_empty());
    let off = |value: String| matches!(value.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no");
    terminal
        && !set("BLINDAPI_PROGRESS").is_some_and(off)
        && set("CI").is_none_or(off)
        && set("TERM").is_none_or(|term| term != "dumb")
}

/// Whether to use colours: not where `$NO_COLOR` is set to anything.
pub fn in_color(variable: impl Fn(&str) -> Option<String>) -> bool {
    variable("NO_COLOR").is_none_or(|value| value.is_empty())
}

#[cfg(test)]
#[path = "shown_tests.rs"]
mod tests;
