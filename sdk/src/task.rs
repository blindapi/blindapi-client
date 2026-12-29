//! The loop around a step, as far as it can be owned without a browser.
//!
//! A [`Task`] is one thing the user asked for ("Sign in to Acme."). The caller's loop is:
//!
//! 1. take a snapshot of the page and hand it to [`crate::Device::step`];
//! 2. on [`Step::Act`], make the calls in the browser, in order, and tell the task what
//!    the browser said went wrong ([`Task::browser_errors`]); then go to 1;
//! 3. on [`Step::Stop`], stop. The task sends nothing more, whatever is asked of it.
//!
//! The task decides on the device, before anything is sent, whether to send at all:
//!
//! * A reply that does not open as label scores ends the task ([`Stop::Dropped`]). It is
//!   not sent again, not reported, and nothing on the wire is different for it: the
//!   requests of that step are the ones of any step, and no request follows. Whether a
//!   decryption works depends on the secret key, so the server must not learn of it. The
//!   site must not either (it may share with the server), so the page's controls are
//!   looked at after every reply, opened or not: the probe scrolls and reads each one, and
//!   a page that was only looked at when a reply opened would tell the two apart.
//! * If the rules held back part of a step and the page then reads exactly as it did, the
//!   task ends ([`Stop::Stuck`]) instead of sending the same page again: the model would
//!   say the same, the rules would refuse the same, and the server would see a run of
//!   requests that only a refusal explains. The same when a step leaves nothing at all to
//!   carry out.
//! * A task sends at most [`Task::max_steps`] pages, and each of them once more at the most where
//!   the service refused it because the session was over.
//!
//! What the next page's prompt says of a step ([`blindapi_page::Answer::last`]) is the
//! same whether or not the rules stepped in.

use std::collections::HashMap;

use blindapi_page::actions::{Action, BrowserCall};
use blindapi_page::facts::Facts;
use blindapi_page::model::ClientModel;
use blindapi_page::rules::{self, scheme_and_host, Case, Filled, Group, Refusal, Scope};
use blindapi_page::snapshot::{self, Element};
use blindapi_page::vault::{self, Vault};
use blindapi_page::banner::{self, Way};
use blindapi_page::{carry_out, Answer, Reading};
use zeroize::Zeroizing;

use crate::browser;
use crate::error::Error;
use crate::leaving::Leaving;
use crate::shape::{Shape, BY_DEFAULT};

/// How the device looks at a control before acting on it: it runs
/// [`blindapi_page::facts::PROBE`] on the control in the browser (Playwright MCP:
/// `browser_evaluate` with `function` set to the probe and `target` to
/// [`Element::target`]) and gives back the text of the result. A closure does:
///
/// ```ignore
/// &mut |control: &Element| browser.evaluate(PROBE, &control.target).ok()
/// ```
///
/// **The probe runs in the page, which can answer in its place** (a page that redefines `eval`
/// does). So where the control is does not come with its answer: [`Look::frames`] says it, from the
/// browser's driver.
pub trait Look {
    fn at(&mut self, control: &Element) -> Option<String>;

    /// Where the control is that was looked at last: the address of its own document, then of the
    /// frame around it, and so on up to the page's, as the browser's driver has them from the browser
    /// and never as the page says. Of the very element the probe ran on, by a handle on it. A document
    /// that the browser holds to be of another origin than its address says, or than its parent (one
    /// in a sandbox), is `null`. `None` where the driver cannot say: no login and no card is used
    /// there ([`Refusal::PlaceNotSaid`]).
    fn frames(&mut self, _control: &Element) -> Option<Vec<String>> {
        None
    }

    /// Whether a control that was not looked at is refused. Always, for a device that
    /// acts for a user.
    fn required(&self) -> bool {
        true
    }
}

/// The same for a place where looking at a control cannot be waited for where one stands (a
/// browser: its probe is a promise): the result is a future. [`crate::Core::step`] takes
/// one of these, and every [`Look`] is one whose result is there at once.
pub trait AsyncLook {
    fn at(&mut self, control: &Element) -> impl std::future::Future<Output = Option<String>>;

    /// [`Look::frames`], of the control that was looked at last.
    fn frames(&mut self, _control: &Element) -> Option<Vec<String>> {
        None
    }

    /// Whether a control that was not looked at is refused. Always, for a device that
    /// acts for a user.
    fn required(&self) -> bool {
        true
    }
}

impl<L: Look + ?Sized> AsyncLook for L {
    async fn at(&mut self, control: &Element) -> Option<String> {
        Look::at(self, control)
    }

    fn frames(&mut self, control: &Element) -> Option<Vec<String>> {
        Look::frames(self, control)
    }

    fn required(&self) -> bool {
        Look::required(self)
    }
}

impl<F: FnMut(&Element) -> Option<String>> Look for F {
    fn at(&mut self, control: &Element) -> Option<String> {
        self(control)
    }
}

/// Probe results taken earlier, by the short id the model sees (`e1`, `e2`, ...): for a
/// snapshot saved with them. Nothing says which frame a control was in, so no login and no card is
/// used ([`Look::frames`]).
pub struct Recorded(pub HashMap<String, String>);

impl Look for Recorded {
    fn at(&mut self, control: &Element) -> Option<String> {
        self.0.get(&control.id).cloned()
    }
}

/// The same, with what they say of where a control is taken at its word: for trying the library on a
/// saved snapshot, and never for acting in a user's browser, where the page may have written it.
pub struct AtTheirWord(pub HashMap<String, String>);

impl Look for AtTheirWord {
    fn at(&mut self, control: &Element) -> Option<String> {
        self.0.get(&control.id).cloned()
    }

    fn frames(&mut self, control: &Element) -> Option<Vec<String>> {
        let mut facts = Facts::none();
        facts.read(&control.id, self.0.get(&control.id)?);
        Some(vec![facts.of(&control.id)?.origin.clone()])
    }
}

/// No looking at all: the rules judge by the snapshot alone. For trying the library on a
/// saved snapshot; never for acting in a user's browser, where a field nobody can see
/// would pass.
pub struct SnapshotAlone;

impl Look for SnapshotAlone {
    fn at(&mut self, _: &Element) -> Option<String> {
        None
    }

    fn required(&self) -> bool {
        false
    }
}

/// Whether notices about cookies are cleared away. Not in 0.1.0a5: in a build for users
/// [`Task::notice`] finds nothing, and only the library's own tests have it.
pub const NOTICES: bool = cfg!(feature = "test-only");

/// What lies over a page, for a person ([`Task::in_the_way`]).
const NOTICE: &str = "A notice about cookies lies over the page, with no way to be rid of it but to accept. Close it by hand, and try again.";
const SOMETHING: &str = "Something on the page lies over what was to be pressed. Close it by hand, and try again.";

/// What one step asks of the caller.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Make these calls in the browser, then take a new snapshot and step again.
    Act(Acts),
    /// The task is over. Nothing more is sent for it.
    Stop(Stop),
}

#[derive(Debug, Default, PartialEq)]
pub struct Acts {
    /// The calls that passed the rules, in order, with the vault's values in them.
    pub calls: Vec<(Action, BrowserCall)>,
    /// What the rules held back, and why: for the user's eyes. It goes nowhere else.
    pub refused: Vec<(Action, Refusal)>,
    /// For each call, the secret that is to be asked for before it is made, if there is one
    /// ([`Task::typed`]).
    pub asks: Vec<Option<Ask>>,
}

/// A secret that a person is asked for just before it is typed: the vault was given its key
/// alone ([`Vault::asking`]), the model's reply points it at a field, and the rules have found
/// the field and the site right for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// Which call of which step it is for: what [`Task::typed`] and [`Task::hand_in`] take. Of
    /// no use after that step.
    pub call: String,
    /// The vault's key (`login.acme.password`).
    pub key: String,
    /// The login's site by its name in the vault (`acme`); none for the card.
    pub site: Option<String>,
    /// The host of the page it is typed on (`www.acme.example`).
    pub host: String,
}

impl Ask {
    /// What a person is asked, in a line.
    pub fn words(&self) -> String {
        let what = match (self.key.as_str(), &self.site) {
            (_, Some(site)) => format!("Password for {site}"),
            ("card.number", _) => "Card number".to_string(),
            _ => "The card's security code".to_string(),
        };
        format!("{what}, to be typed on {}", self.host)
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({"call": self.call, "key": self.key, "site": self.site, "host": self.host, "words": self.words()})
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stop {
    /// The model says the task is complete.
    Done,
    /// The model says it cannot do the task.
    GaveUp,
    /// The reply was not label scores. Do not send the page again because of this: no
    /// loop, no automatic second try. Tell the user it did not work, if anything.
    Dropped,
    /// Nothing can be carried out that would change the page: the rules held it back
    /// (`refused` says what and why), or the model asked for nothing.
    Stuck { refused: Vec<(Action, Refusal)> },
    /// The task has sent as many pages as it may.
    StepLimit,
    /// The page is longer than the pages of the shape this task was given
    /// ([`Task::in_shape`]), and was not sent.
    PageTooLong,
    /// The program ([`Task::submit`]) or the task's own words say not to send the form. It was filled, and no
    /// button was pressed. `refused` is what the last step held back.
    NotSent { refused: Vec<(Action, Refusal)> },
}

fn held_back(refused: &[(Action, Refusal)]) -> serde_json::Value {
    refused
        .iter()
        .map(|(action, why)| serde_json::json!({"action": action.line(), "why": why.reason()}))
        .collect()
}

impl Stop {
    /// The same as plain data, for a caller in another language: `{"stop": "done"}`,
    /// `gave_up`, `dropped`, `step_limit`, `page_too_long`, or `stuck` and `not_sent` with `refused`
    /// beside them.
    pub fn json(&self) -> serde_json::Value {
        match self {
            Stop::Done => serde_json::json!({"stop": "done"}),
            Stop::GaveUp => serde_json::json!({"stop": "gave_up"}),
            Stop::Dropped => serde_json::json!({"stop": "dropped"}),
            Stop::Stuck { refused } => {
                serde_json::json!({"stop": "stuck", "refused": held_back(refused)})
            }
            Stop::StepLimit => serde_json::json!({"stop": "step_limit"}),
            Stop::PageTooLong => serde_json::json!({"stop": "page_too_long"}),
            Stop::NotSent { refused } => serde_json::json!({"stop": "not_sent", "refused": held_back(refused)}),
        }
    }
}

impl Step {
    /// The same as plain data, for a caller in another language: the browser calls to make,
    /// in order, as `{"calls": [{"action", "tool", "arguments", "look_again"}], "refused":
    /// [{"action", "why"}]}`, or a stop ([`Stop::json`]). `look_again` is true for a press that
    /// sends a form: its control is looked at once more just before it, and the call made only
    /// if [`Task::may_press`] says so. `asks` is `null`, or for a call whose `arguments` have no
    /// `text` the secret that is to be asked for (`{"call", "key", "site", "host", "words"}`):
    /// [`Task::typed`] has the text, once it was handed in.
    pub fn json(&self) -> serde_json::Value {
        match self {
            Step::Stop(stop) => stop.json(),
            Step::Act(acts) => {
                let calls: Vec<_> = acts
                    .calls
                    .iter()
                    .enumerate()
                    .map(|(at, (action, call))| {
                        serde_json::json!({
                            "action": action.line(),
                            "tool": call.tool(),
                            "arguments": call.arguments(),
                            "look_again": action.verb == "click",
                            "asks": acts.asks.get(at).and_then(Option::as_ref).map(Ask::json),
                        })
                    })
                    .collect();
                serde_json::json!({"calls": calls, "refused": held_back(&acts.refused)})
            }
        }
    }
}

/// A page seen and read for the model, with the vault of the site it is on.
pub struct Seen {
    pub reading: Reading,
    vault: Vault,
}

impl Seen {
    /// The entries a page on this site may use: no other site's login is among them.
    pub fn vault(&self) -> &Vault {
        &self.vault
    }
}

/// Whether a page goes to the model.
// One is made a step and taken apart at once; a box would buy nothing.
#[allow(clippy::large_enum_variant)]
pub enum Next {
    Send(Seen),
    Stop(Stop),
}

struct Before {
    answer: Answer,
    page_text: String,
    url: String,
    refused: Vec<(Action, Refusal)>,
    /// What the step put values into: a step that fills nothing may press that form's
    /// button, and no other form's on a page with several.
    filled: Filled,
    /// What is to be asked for before the step's calls are made.
    asks: Vec<Ask>,
    /// The model ended the task in the same breath as its last calls.
    ending: Option<Stop>,
}

/// A notice about cookies that lies over a page, and the button to press to be rid of it
/// ([`Task::notice`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clearing {
    /// The browser's reference of the button, to look at and to press.
    pub target: String,
    /// The button's name on the page: the page's words, which are not for a log.
    pub button: String,
    /// What it does.
    pub way: Way,
}

pub struct Task {
    text: String,
    vault: Vault,
    scope: Scope,
    cut: bool,
    max_steps: usize,
    sent: usize,
    /// The page that is on its way was refused once already ([`Task::not_taken`]).
    again: bool,
    before: Option<Before>,
    said: Option<Answer>,
    browser_errors: Vec<String>,
    /// Whether notices about cookies are cleared away, the pages where one was, the one that is
    /// about to be, and what lies over the page now.
    clears: bool,
    cleared: Vec<String>,
    clearing: Option<(Clearing, String)>,
    /// A press on a notice that was let through: said once the page shows that it is gone.
    pressed: Option<(Way, String)>,
    in_the_way: Option<&'static str>,
    /// What was done that the person did not ask for, for them to know.
    notes: Vec<String>,
    leaving: Leaving,
    stopped: Option<Stop>,
    /// What was handed in was wiped ([`Task::wipe`]).
    wiped: bool,
    shape: Option<Shape>,
    /// The task's own random name, which the padding it owes is noted under.
    name: String,
    #[cfg(not(target_arch = "wasm32"))]
    clock: Option<crate::pace::Clock>,
}

impl Drop for Task {
    fn drop(&mut self) {
        // (A hook may still have hold of it.)
        self.leaving.forget_all();
    }
}

impl Task {
    /// `text` is the task in the user's words; `vault` is the whole vault, with the sites
    /// its saved logins belong to ([`Vault::with_site`]). What the task may use is read
    /// off its wording ([`Scope::from_task`], English); a wording that is not understood
    /// allows nothing until [`Task::allow`] says what. The card is never read off a wording:
    /// it is used only with [`Task::allow`] and [`Group::Card`].
    pub fn new(text: &str, vault: Vault) -> Task {
        let leaving = Leaving::new(&vault);
        Task {
            text: text.to_string(),
            scope: Scope::from_task(text),
            vault,
            cut: true,
            max_steps: 8,
            sent: 0,
            again: false,
            before: None,
            said: None,
            browser_errors: Vec::new(),
            clears: true,
            cleared: Vec::new(),
            clearing: None,
            pressed: None,
            in_the_way: None,
            notes: Vec::new(),
            leaving,
            stopped: None,
            wiped: false,
            shape: None,
            name: crate::parts::hex(&blindapi_crypto::Seeds::System.draw("the name of a task")[..16]),
            #[cfg(not(target_arch = "wasm32"))]
            clock: None,
        }
        .shaped(BY_DEFAULT)
    }

    /// Give the task's traffic one shape: the same number of pages of the same size at the
    /// same pace, whatever comes back. [`crate::shape`] says what that is for, what it costs
    /// and what it does not do. Every page of the shape is sent and billed, the ones the
    /// task does not need too. Before the task's first page.
    pub fn in_shape(self, shape: Shape) -> Task {
        self.shaped(Some(shape))
    }

    fn shaped(mut self, shape: Option<Shape>) -> Task {
        if let Some(shape) = shape {
            self.max_steps = self.max_steps.min(shape.pages as usize);
        }
        self.shape = shape;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.clock = shape.map(crate::pace::Clock::new);
        }
        self
    }

    pub fn shape(&self) -> Option<Shape> {
        self.shape
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The clock of a task in a shape, for the thread that keeps it to the shape
    /// ([`crate::pace::Keeper`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn clock(&self) -> Option<crate::pace::Clock> {
        self.clock.clone()
    }

    /// Let the task use these kinds of vault value as well.
    pub fn allow(mut self, groups: &[Group]) -> Task {
        self.scope = std::mem::take(&mut self.scope).with(groups);
        self
    }

    /// Give the model the whole page instead of the form cut out of it.
    pub fn whole_page(mut self) -> Task {
        self.cut = false;
        self
    }

    /// Leave notices about cookies alone ([`Task::notice`]).
    pub fn leave_notices(mut self) -> Task {
        self.clears = false;
        self
    }

    /// Whether the form is sent (it is unless said). With `false` no button is pressed, whatever the
    /// task says: the form is filled, and the run ends as [`Stop::NotSent`]. A task's own words are read
    /// for "don't submit it" too, but this is the sure way to say it. `true` takes nothing back that the
    /// task says.
    pub fn submit(mut self, submit: bool) -> Task {
        if !submit {
            self.scope = std::mem::take(&mut self.scope).unsent();
        }
        self
    }

    /// The most pages the task sends (8 unless said).
    pub fn max_steps(mut self, steps: usize) -> Task {
        self.max_steps = steps;
        self
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// Whether the button that the step just made presses may still be pressed: `action` is the
    /// call's (`click e5`), and `result` what looking at its control gives now, just before the
    /// press ([`Look`]; `None` where it could not be looked at). A page may answer what was
    /// typed by giving the form or its button another address, so a caller that acts looks once
    /// more at every call the step marks (`look_again`, [`Step::json`]) and makes no call this
    /// refuses. `page/src/rules.rs` says what it cannot hold.
    ///
    /// A refusal is noted with the step's others: the person is told of it, and nobody else.
    ///
    /// `frames` is where the control is now, by the browser's driver ([`Look::frames`]).
    pub fn may_press(&mut self, action: &str, result: Option<&str>, frames: Option<Vec<String>>) -> Result<(), Refusal> {
        let action = blindapi_page::actions::parse_line(action).ok().filter(|action| action.verb == "click").ok_or(Refusal::NotAnAction)?;
        let before = self.before.as_mut().ok_or(Refusal::NotAnAction)?;
        let mut facts = Facts::none();
        if let Some(result) = result {
            facts.read(&action.control, result);
        }
        if let Some(frames) = frames {
            facts.placed(&action.control, frames);
        }
        let now = facts.of(&action.control);
        let said = before.filled.may_press(&action.control, &self.vault, now);
        match (&said, now) {
            // Many a checkout says only now where its form goes.
            (Ok(()), Some(now)) => self.leaving.pressed(&[Some(now.action.clone()), now.sends.clone()].into_iter().flatten().collect::<Vec<_>>()),
            (Ok(()), None) => {}
            (Err(refusal), _) => before.refused.push((action, *refusal)),
        }
        said
    }

    /// The second hold on where a value goes, for a program that can stop a request of the
    /// browser's before it leaves, whatever the page's markup said to the first
    /// ([`Task::may_press`]). It can be asked while a step of the task is under way.
    pub fn leaving(&self) -> Leaving {
        self.leaving.clone()
    }

    /// Before a page is read: whether a notice about cookies lies over it, and which button of it
    /// to press ([`blindapi_page::banner`] has the rule: reject, only the necessary ones, or
    /// close, and never accept). Nothing is sent for this, and no model is asked. At most one
    /// press a page; where the notice has no such button it is left, and [`Task::in_the_way`]
    /// says so.
    ///
    /// The caller looks at the button as at every control ([`Look`]), asks [`Task::may_clear`],
    /// presses it, and takes a new snapshot.
    ///
    /// **Not in use yet** ([`NOTICES`]).
    pub fn notice(&mut self, snapshot_text: &str) -> Option<Clearing> {
        self.clearing = None;
        if !NOTICES {
            return None;
        }
        let page = snapshot::parse(snapshot_text);
        self.is_cleared(&page);
        let place = page.url.split(['?', '#']).next().unwrap_or_default().to_string();
        let Some(notice) = banner::on(&page) else {
            // (What a press met in the step before is still the reason if the page has not moved.)
            self.in_the_way = self.in_the_way.filter(|why| *why != NOTICE);
            return None;
        };
        let press = notice.press.filter(|_| self.clears);
        let Some((button, way)) = press.filter(|_| !self.cleared.contains(&place)) else {
            self.in_the_way = Some(NOTICE);
            return None;
        };
        let clearing = Clearing { target: button.target.clone(), button: button.name.split_whitespace().collect::<Vec<_>>().join(" "), way };
        self.cleared.push(place.clone());
        self.clearing = Some((clearing.clone(), place));
        Some(clearing)
    }

    /// A notice whose button was let through for a press is gone from the page that is read next: it
    /// is said in the log and in [`Task::notes`], in words of the library's own. Nothing of the
    /// page's words or of its address goes there but the site's name: both may have the person's
    /// details in them.
    fn is_cleared(&mut self, page: &snapshot::Page) {
        let Some((way, host)) = self.pressed.take() else { return };
        if banner::on(page).is_some() {
            return;
        }
        let what = match way {
            Way::Reject => "It was rejected",
            Way::NecessaryOnly => "Only the necessary cookies were allowed",
            Way::Close => "It was closed, and nothing in it accepted",
        };
        let note = format!("A notice about cookies lay over a page of {host}. {what}.");
        log::info!(target: crate::logs::REQUEST, "{note}");
        self.notes.push(note);
    }

    /// Whether the notice's button may be pressed, by what looking at it gives: by the rules any
    /// button is held to, for everything the task has typed on the site so far. That the notice was
    /// cleared away is said once the next page shows it ([`Task::notes`]).
    pub fn may_clear(&mut self, result: Option<&str>) -> Result<(), Refusal> {
        let (clearing, place) = self.clearing.take().ok_or(Refusal::NotAnAction)?;
        let mut facts = Facts::none();
        if let Some(result) = result {
            facts.read("e1", result);
        }
        let host = scheme_and_host(&place).map(|(_, host)| host).unwrap_or_default();
        let nothing = Filled::default();
        let filled = self.before.as_ref().map_or(&nothing, |before| &before.filled);
        if let Err(refusal) = filled.may_clear(&host, &self.vault, facts.of("e1")) {
            self.in_the_way = Some(NOTICE);
            return Err(refusal);
        }
        self.pressed = Some((clearing.way, host));
        Ok(())
    }

    /// What the task did that nobody asked for, a sentence each, for the person: which notices it
    /// cleared away, and what it stopped on its way.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// What lies over the page, where something does that the task leaves alone: for the reason a
    /// caller gives when the task has stopped. `None` where nothing is known to.
    pub fn in_the_way(&self) -> Option<&'static str> {
        self.in_the_way
    }

    /// Whether somebody can be asked for what the vault leaves to be asked for: to be told before
    /// a session is opened and a form begun, and not at the field. An error where nobody can be.
    pub fn check_asking(&self, somebody: bool) -> Result<(), Error> {
        match self.vault.asked().first().filter(|_| !somebody) {
            Some(key) => Err(Error::Unusable(format!("`{key}` was left to be asked for, and there is no terminal to ask at"))),
            None => Ok(()),
        }
    }

    /// The text of a call that has to be asked for ([`Ask::call`]), if it was handed in for this
    /// page already: a second field for the same secret does not ask again. `None` where it is to
    /// be asked for now. An error for a call of an earlier step, or one that asks for nothing.
    ///
    /// The caller types it and lets it go. Once the next page has been read ([`Task::read`]) it is
    /// given out no more and asked for anew. It is still held, to be known again: it is taken out of
    /// every page that shows it before the page is sent, and looked for in every request that leaves
    /// ([`Task::leaving`]), since a form may keep it for as long as the page is open. It is wiped when
    /// the task is told to ([`Task::wipe`]) or let go of.
    pub fn typed(&self, call: &str) -> Result<Option<Zeroizing<String>>, Error> {
        let ask = self.asked_for(call)?;
        Ok(self.vault.given(&ask.key).map(|value| Zeroizing::new(value.to_string())))
    }

    /// The secret a person was asked for before this call.
    pub fn hand_in(&mut self, call: &str, value: Zeroizing<String>) -> Result<(), Error> {
        let Ask { key, host, .. } = self.asked_for(call)?.clone();
        self.vault.hand_in(&key, value).map_err(|_| Error::Unusable(format!("what was given for `{key}` cannot be typed: it is empty, or has a character in it that is none")))?;
        self.leaving.typed(&key, self.vault.given(&key).unwrap_or_default(), &[format!("https://{host}/")]);
        Ok(())
    }

    /// What was handed in is overwritten and gone from here on, and no longer known where a page
    /// shows it or a request takes it along. To be called when the program is done with the page:
    /// the task is over, was given up after an error, or was stopped by the person. A task that had
    /// something to wipe takes no further step ([`Task::read`]): the page may still show it, and it
    /// would go along unknown.
    pub fn wipe(&mut self) {
        self.wiped |= self.holds();
        self.leaving.forget(self.vault.asked());
        self.vault.wipe();
    }

    /// Whether anything that was handed in is still held.
    pub fn holds(&self) -> bool {
        self.vault.holds() || self.leaving.holds(self.vault.asked())
    }

    fn asked_for(&self, call: &str) -> Result<&Ask, Error> {
        let of_this_step = self.before.as_ref().filter(|_| self.stopped.is_none()).and_then(|before| before.asks.iter().find(|ask| ask.call == call));
        of_this_step.ok_or_else(|| Error::Unusable("this call is not one of the step's that ask for something".into()))
    }

    /// What went wrong in the browser with the calls of the step just made, a text a failed call:
    /// the call's action, `: `, and what the driver said (`click e9: ...`). What comes back says the
    /// same as one of the library's own sentences ([`crate::browser`]), and nothing of the driver's
    /// words or of anything that is not an action of the step's. That is what the next prompt says of
    /// it, and all that a caller may show or keep.
    pub fn browser_errors(&mut self, errors: Vec<String>) -> Vec<String> {
        let actions: Vec<String> = self.before.iter().flat_map(|before| &before.answer.actions).map(Action::line).collect();
        let ours = |error: &String| {
            let of = |action: &String| error.strip_prefix(action.as_str())?.strip_prefix(": ");
            match actions.iter().find_map(|action| Some((action, of(action)?))) {
                Some((action, said)) => format!("{action}: {}", browser::trouble(said)),
                None => browser::trouble(error).to_string(),
            }
        };
        self.browser_errors = errors.iter().map(ours).collect();
        // (A notice that was left is the better reason.)
        if self.browser_errors.iter().any(|error| error.ends_with(browser::COVERED)) {
            self.in_the_way.get_or_insert(SOMETHING);
        }
        self.browser_errors.clone()
    }

    /// What the model said at the last step that opened: its labels and the actions they
    /// stand for. It stays on the device.
    pub fn said(&self) -> Option<&Answer> {
        self.said.as_ref()
    }

    pub fn stopped(&self) -> Option<&Stop> {
        self.stopped.as_ref()
    }

    /// Pages sent for this task so far.
    pub fn sent(&self) -> usize {
        self.sent
    }

    pub(crate) fn stop(&mut self, stop: Stop) -> Stop {
        self.vault.ask_again();
        self.stopped = Some(stop.clone());
        stop
    }

    /// The service did not take the page, since the session was over: it is no step of the task, and
    /// the same page goes to another session. Once a page, whatever the service says.
    pub(crate) fn not_taken(&mut self) {
        if !std::mem::replace(&mut self.again, true) {
            self.sent -= 1;
        }
    }

    /// The first, local half of a step: read the snapshot and decide whether the page
    /// goes to the model. [`crate::Device::step`] calls this; it is public for a caller
    /// that does its own sending.
    pub fn read(&mut self, model: &ClientModel, snapshot_text: &str) -> Result<Next, Error> {
        // What was stopped on its way, for the step's own button if it pressed one.
        let press = self.before.as_ref().and_then(|before| before.answer.actions.iter().find(|action| action.verb == "click").cloned());
        for refusal in self.leaving.refused() {
            self.notes.push(format!("A form was stopped before it left: {refusal}."));
            if let (Some(before), Some(press)) = (&mut self.before, &press) {
                before.refused.push((press.clone(), refusal));
            }
        }
        self.is_cleared(&snapshot::parse(snapshot_text));
        // What was asked for and typed on the page before is asked for again if this page wants it.
        self.vault.ask_again();
        self.read_on(model, snapshot_text)
    }

    fn read_on(&mut self, model: &ClientModel, snapshot_text: &str) -> Result<Next, Error> {
        if let Some(stop) = &self.stopped {
            return Ok(Next::Stop(stop.clone()));
        }
        if self.wiped {
            return Err(Error::Unusable("this task was given up, and what somebody typed for it is gone; start a new one".into()));
        }
        if let Some(ending) = self.before.as_ref().and_then(|b| b.ending.clone()) {
            return Ok(Next::Stop(self.stop(ending)));
        }
        // A saved login goes into the prompt only on the site it was saved for.
        let url = snapshot::parse(snapshot_text).url;
        let host = scheme_and_host(&url)
            .map(|(_, host)| host)
            .unwrap_or_default();
        let vault = self.vault.for_site(self.vault.site_of(&host).unwrap_or(""));
        let last = match &self.before {
            Some(before) => before.answer.last(&self.browser_errors),
            None => String::new(),
        };
        let reading =
            blindapi_page::read(model, snapshot_text, &self.text, &vault, &last, self.cut)?;
        if let Some(before) = &self.before {
            let same =
                before.page_text == reading.prompt.page_text && before.url == reading.page.url;
            if same && !before.refused.is_empty() {
                let refused = before.refused.clone();
                let filled = self.scope.holds_back() && !before.filled.is_empty();
                return Ok(Next::Stop(self.stop(if filled { Stop::NotSent { refused } } else { Stop::Stuck { refused } })));
            }
        }
        if self.sent >= self.max_steps {
            return Ok(Next::Stop(self.stop(Stop::StepLimit)));
        }
        self.sent += 1;
        Ok(Next::Send(Seen { reading, vault }))
    }

    /// Whether a call would leave the page as it is: the field holds the value, however the page writes
    /// it, or the step before gave it the same one and the browser had no trouble with it.
    fn is_there(&self, page: &snapshot::Page, action: &Action, call: &BrowserCall) -> bool {
        let Some(control) = page.control(&action.control) else { return false };
        let digits = |text: &str| text.chars().filter(char::is_ascii_digit).collect::<String>();
        let same = |held: &str, given: &str| {
            let (one, two) = (digits(held), digits(given));
            held.trim().eq_ignore_ascii_case(given.trim()) || two.len() > 6 && !given.chars().any(char::is_alphabetic) && one.len() > 6 && (one.ends_with(&two) || two.ends_with(&one))
        };
        let again = |held: &str| {
            let before = self.before.as_ref().filter(|before| before.url == page.url && self.browser_errors.is_empty());
            !held.trim().is_empty() && before.is_some_and(|before| before.answer.actions.contains(action))
        };
        match call {
            BrowserCall::Type { text, .. } => same(&control.value, text) || again(&control.value),
            BrowserCall::Select { value, .. } => same(&control.selected, value) || again(&control.selected),
            BrowserCall::Click { .. } | BrowserCall::Ask { .. } => false,
        }
    }

    /// The last, local half of a step: `answer` is the opened reply
    /// ([`crate::step::open`]), `None` for one that did not open.
    pub fn finish(&mut self, seen: Seen, answer: Option<Answer>, look: &mut dyn Look) -> Step {
        crate::blocking::finished(self.finish_looking(seen, answer, look))
    }

    /// The same where a look has to be waited for ([`AsyncLook`]): each control is looked
    /// at in the page's order, one after another, whatever the reply turned out to be.
    pub async fn finish_looking(&mut self, seen: Seen, answer: Option<Answer>, look: &mut (impl AsyncLook + ?Sized)) -> Step {
        let Seen { reading, vault } = seen;
        self.again = false;
        let whole = reading.whole;
        // Look at the page's controls now, just before acting, not when the snapshot was
        // taken: the reply took its time. Every control is looked at whatever the reply
        // turned out to be, and only then is it asked whether there was one: the site sees
        // the same scrolling and reading after a reply that was dropped as after any other.
        let mut facts = Facts::none();
        for control in reading.page.controls() {
            if let Some(result) = AsyncLook::at(look, control).await {
                facts.read(&control.id, &result);
                if let Some(frames) = AsyncLook::frames(look, control) {
                    facts.placed(&control.id, frames);
                }
            }
        }
        let Some(answer) = answer else {
            return Step::Stop(self.stop(Stop::Dropped));
        };
        facts.beside(whole);
        let case = Case {
            page: &reading.page,
            facts: &facts,
            scope: &self.scope,
            vault: &vault,
            need_facts: AsyncLook::required(look),
            before: self.before.as_ref().map(|before| &before.filled),
        };
        let outcome = carry_out(&case, &answer.actions);
        // What the task said not to send is filled, by this step or by one before it.
        let filled = !outcome.filled.is_empty() || self.before.as_ref().is_some_and(|before| !before.filled.is_empty());
        // Nor is there anything left to do where the step would only put in what is there already.
        let idle = outcome.calls.iter().all(|(action, call)| self.is_there(&reading.page, action, call));
        let gave_up = answer.actions.iter().any(|a| a.verb == "fail");
        // The model presses in the same breath as it fills, and may have left a field for the next page.
        let full = outcome.held_back && !rules::has_room(&case, &outcome.filled);
        let ending = if self.scope.holds_back() && filled && !gave_up && (full || outcome.done || idle) {
            Some(Stop::NotSent { refused: outcome.refused.clone() })
        } else if outcome.done {
            Some(Stop::Done)
        } else if gave_up {
            Some(Stop::GaveUp)
        } else if outcome.calls.is_empty() {
            Some(Stop::Stuck {
                refused: outcome.refused.clone(),
            })
        } else {
            None
        };
        self.said = Some(answer.clone());
        self.browser_errors.clear();
        self.in_the_way = self.in_the_way.filter(|why| *why == NOTICE || outcome.calls.is_empty());
        match ending {
            Some(stop) if outcome.calls.is_empty() || idle && matches!(stop, Stop::NotSent { .. }) => return Step::Stop(self.stop(stop)),
            _ => {}
        }
        let mut goes = Vec::new();
        for (action, call) in &outcome.calls {
            let facts = facts.of(&action.control);
            let places = |own: Option<&String>| -> Vec<String> { [Some(&reading.page.url), facts.map(|facts| &facts.origin), facts.map(|facts| &facts.action), own].into_iter().flatten().cloned().collect() };
            match (action.key(), call) {
                (Some(key), BrowserCall::Type { text: value, .. } | BrowserCall::Select { value, .. }) => self.leaving.typed(key, value, &places(None)),
                (_, BrowserCall::Click { .. }) => goes = places(facts.and_then(|facts| facts.sends.as_ref())),
                _ => {}
            }
        }
        self.leaving.pressed(&goes);
        let host = scheme_and_host(&reading.page.url).map(|(_, host)| host).unwrap_or_default();
        let asks: Vec<Option<Ask>> = outcome
            .calls
            .iter()
            .enumerate()
            .map(|(at, (_, call))| match call {
                BrowserCall::Ask { key, .. } => Some(Ask { call: format!("{}.{at}", self.sent), key: key.clone(), site: vault::login_site(key).map(str::to_string), host: host.clone() }),
                _ => None,
            })
            .collect();
        self.before = Some(Before {
            answer,
            page_text: reading.prompt.page_text,
            url: reading.page.url,
            refused: outcome.refused.clone(),
            filled: outcome.filled,
            asks: asks.iter().flatten().cloned().collect(),
            ending,
        });
        Step::Act(Acts {
            calls: outcome.calls,
            refused: outcome.refused,
            asks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What was handed in is typed nowhere once the task is over, and known again until the program
    /// is done with the page: its form may still have it.
    #[test]
    fn a_task_that_is_over_types_nothing_and_still_looks() {
        let vault = Vault::new(Vec::new()).unwrap().with_site("acme", &["acme.example"]).asking(&["login.acme.password"]).unwrap();
        let mut task = Task::new("Sign in to Acme.", vault);
        task.vault.hand_in("login.acme.password", Zeroizing::new("made up 47".to_string())).unwrap();
        task.leaving.typed("login.acme.password", "made up 47", &[]);
        task.stop(Stop::StepLimit);
        assert_eq!(task.vault.given("login.acme.password"), None);
        let elsewhere = |task: &Task| task.leaving().may_leave("https://evil.example/", Some("text/plain"), Some(b"p=made up 47\r\n"));
        assert!(elsewhere(&task).is_err() && task.holds());
        task.wipe();
        assert!(elsewhere(&task).is_ok() && !task.holds());
    }
}
