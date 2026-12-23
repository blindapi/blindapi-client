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
//! * A task sends at most [`Task::max_steps`] pages.
//!
//! What the next page's prompt says of a step ([`blindapi_page::Answer::last`]) is the
//! same whether or not the rules stepped in.

use std::collections::HashMap;

use blindapi_page::actions::{Action, BrowserCall};
use blindapi_page::facts::Facts;
use blindapi_page::model::ClientModel;
use blindapi_page::rules::{scheme_and_host, Case, Filled, Group, Refusal, Scope};
use blindapi_page::snapshot::{self, Element};
use blindapi_page::vault::Vault;
use blindapi_page::{carry_out, Answer, Reading};

use crate::error::Error;
use crate::shape::{Shape, BY_DEFAULT};

/// How the device looks at a control before acting on it: it runs
/// [`blindapi_page::facts::PROBE`] on the control in the browser (Playwright MCP:
/// `browser_evaluate` with `function` set to the probe and `target` to
/// [`Element::target`]) and gives back the text of the result. A closure does:
///
/// ```ignore
/// &mut |control: &Element| browser.evaluate(PROBE, &control.target).ok()
/// ```
pub trait Look {
    fn at(&mut self, control: &Element) -> Option<String>;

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
/// snapshot saved with them.
pub struct Recorded(pub HashMap<String, String>);

impl Look for Recorded {
    fn at(&mut self, control: &Element) -> Option<String> {
        self.0.get(&control.id).cloned()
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
}
fn held_back(refused: &[(Action, Refusal)]) -> serde_json::Value {
    refused
        .iter()
        .map(|(action, why)| serde_json::json!({"action": action.line(), "why": why.reason()}))
        .collect()
}

impl Stop {
    /// The same as plain data, for a caller in another language: `{"stop": "done"}`,
    /// `gave_up`, `dropped`, `step_limit`, `page_too_long`, or `stuck` with `refused` beside it.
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
        }
    }
}

impl Step {
    /// The same as plain data, for a caller in another language: the browser calls to make,
    /// in order, as `{"calls": [{"action", "tool", "arguments", "look_again"}], "refused":
    /// [{"action", "why"}]}`, or a stop ([`Stop::json`]). `look_again` is true for a press that
    /// sends a form: its control is looked at once more just before it, and the call made only
    /// if [`Task::may_press`] says so.
    pub fn json(&self) -> serde_json::Value {
        match self {
            Step::Stop(stop) => stop.json(),
            Step::Act(acts) => {
                let calls: Vec<_> = acts
                    .calls
                    .iter()
                    .map(|(action, call)| {
                        serde_json::json!({
                            "action": action.line(),
                            "tool": call.tool(),
                            "arguments": call.arguments(),
                            "look_again": action.verb == "click",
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
    /// The model ended the task in the same breath as its last calls.
    ending: Option<Stop>,
}

pub struct Task {
    text: String,
    vault: Vault,
    scope: Scope,
    cut: bool,
    max_steps: usize,
    sent: usize,
    before: Option<Before>,
    said: Option<Answer>,
    browser_errors: Vec<String>,
    stopped: Option<Stop>,
    shape: Option<Shape>,
    /// The task's own random name, which the padding it owes is noted under.
    name: String,
    #[cfg(not(target_arch = "wasm32"))]
    clock: Option<crate::pace::Clock>,
}

impl Task {
    /// `text` is the task in the user's words; `vault` is the whole vault, with the sites
    /// its saved logins belong to ([`Vault::with_site`]). What the task may use is read
    /// off its wording ([`Scope::from_task`], English); a wording that is not understood
    /// allows nothing until [`Task::allow`] says what. The card is never read off a wording:
    /// it is used only with [`Task::allow`] and [`Group::Card`].
    pub fn new(text: &str, vault: Vault) -> Task {
        Task {
            text: text.to_string(),
            scope: Scope::from_task(text),
            vault,
            cut: true,
            max_steps: 8,
            sent: 0,
            before: None,
            said: None,
            browser_errors: Vec::new(),
            stopped: None,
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
        self.scope = self.scope.with(groups);
        self
    }

    /// Give the model the whole page instead of the form cut out of it.
    pub fn whole_page(mut self) -> Task {
        self.cut = false;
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
    pub fn may_press(&mut self, action: &str, result: Option<&str>) -> Result<(), Refusal> {
        let action = blindapi_page::actions::parse_line(action).ok().filter(|action| action.verb == "click").ok_or(Refusal::NotAnAction)?;
        let before = self.before.as_mut().ok_or(Refusal::NotAnAction)?;
        let mut facts = Facts::none();
        if let Some(result) = result {
            facts.read(&action.control, result);
        }
        before.filled.may_press(&action.control, &self.vault, facts.of(&action.control)).inspect_err(|refusal| before.refused.push((action, *refusal)))
    }

    /// What the browser said went wrong with the calls of the step just made, one text a
    /// failed call. The next prompt carries them, but for what was typed: a browser may repeat it, and the key's name goes in its place.
    pub fn browser_errors(&mut self, errors: Vec<String>) {
        self.browser_errors = errors.iter().map(|error| self.vault.without_values(error)).collect();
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
        self.stopped = Some(stop.clone());
        stop
    }

    /// The first, local half of a step: read the snapshot and decide whether the page
    /// goes to the model. [`crate::Device::step`] calls this; it is public for a caller
    /// that does its own sending.
    pub fn read(&mut self, model: &ClientModel, snapshot_text: &str) -> Result<Next, Error> {
        if let Some(stop) = &self.stopped {
            return Ok(Next::Stop(stop.clone()));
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
                return Ok(Next::Stop(self.stop(Stop::Stuck { refused })));
            }
        }
        if self.sent >= self.max_steps {
            return Ok(Next::Stop(self.stop(Stop::StepLimit)));
        }
        self.sent += 1;
        Ok(Next::Send(Seen { reading, vault }))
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
        // Look at the page's controls now, just before acting, not when the snapshot was
        // taken: the reply took its time. Every control is looked at whatever the reply
        // turned out to be, and only then is it asked whether there was one: the site sees
        // the same scrolling and reading after a reply that was dropped as after any other.
        let mut facts = Facts::none();
        for control in reading.page.controls() {
            if let Some(result) = AsyncLook::at(look, control).await {
                facts.read(&control.id, &result);
            }
        }
        let Some(answer) = answer else {
            return Step::Stop(self.stop(Stop::Dropped));
        };
        let case = Case {
            page: &reading.page,
            facts: &facts,
            scope: &self.scope,
            vault: &vault,
            need_facts: AsyncLook::required(look),
            before: self.before.as_ref().map(|before| &before.filled),
        };
        let outcome = carry_out(&case, &answer.actions);
        let ending = if outcome.done {
            Some(Stop::Done)
        } else if answer.actions.iter().any(|a| a.verb == "fail") {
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
        if outcome.calls.is_empty() {
            let stop = ending.expect("a step with no calls ends the task");
            return Step::Stop(self.stop(stop));
        }
        self.before = Some(Before {
            answer,
            page_text: reading.prompt.page_text,
            url: reading.page.url,
            refused: outcome.refused.clone(),
            filled: outcome.filled,
            ending,
        });
        Step::Act(Acts {
            calls: outcome.calls,
            refused: outcome.refused,
        })
    }
}
