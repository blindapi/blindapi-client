//! BlindAPI client, page half: from a page to the numbers that get encrypted, and from the
//! model's answer to browser actions that have passed the rules. No encryption happens
//! here; the crate beside this one does that.
//!
//! One step on a page, in the order the device takes it:
//!
//! 1. [`read`] a browser snapshot: the page text ([`snapshot`]), the prompt ([`prompt`]),
//!    its tokens and the places the labels are read at ([`model`]).
//! 2. [`Reading::rows`]: the rows of numbers to encrypt and send.
//! 3. [`Reading::answer`]: the decrypted reply as a label for every control
//!    ([`model::ClientModel::open`]) and the actions the labels stand for ([`actions`]).
//! 4. [`carry_out`]: each action checked against the [`rules`], with what the device read
//!    from the page itself ([`facts`]); what passes becomes browser calls with vault
//!    values filled in ([`vault`]).
//!
//! `tests/reference.rs` holds steps 1 to 3 to recorded answers.

pub mod actions;
mod another_time;
mod asked;
pub mod banner;
mod consent;
pub mod dates;
// The tests' shared support files name this crate as the crates beside it do.
#[cfg(test)]
extern crate self as blindapi_page;

pub mod encoder;
pub mod facts;
pub mod head;
pub mod leaving;
pub mod model;
pub mod prompt;
pub mod py;
pub mod rules;
pub mod snapshot;
mod spotted;
pub mod vault;
mod whose;
mod whose_words;

use actions::{Action, BrowserCall};
use model::{ClientModel, Error, Input};
use prompt::Prompt;
use rules::{Case, Filled, Refusal};
use snapshot::Page;
use vault::Vault;
use zeroize::Zeroize;

/// One page, read for the model.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// The page the model is given; its controls' short ids are the ones actions name.
    pub page: Page,
    /// The page it was cut out of, or the same page. For the rules alone ([`facts::Facts::beside`]):
    /// nothing of it is in the prompt.
    pub whole: Page,
    pub prompt: Prompt,
    pub input: Input,
}

/// Read a snapshot for the model. `vault` is the site's ([`Vault::for_site`]), `last` the
/// result of the step before ([`Answer::last`]) or empty. `cut` gives the model only the
/// form ([`snapshot::form_region`]), which a real site's page needs; the generated test
/// forms are read whole.
pub fn read(
    model: &ClientModel,
    snapshot_text: &str,
    task: &str,
    vault: &Vault,
    last: &str,
    cut: bool,
) -> Result<Reading, Error> {
    // Before anything is made of it.
    let mut whole = vault.hidden(snapshot::parse(snapshot_text));
    banner::mark(&mut whole);
    let page = if cut {
        snapshot::form_region(&whole)
    } else {
        whole.clone()
    };
    let prompt = Prompt::build(task, vault, &page, last);
    let input = model.encode(&prompt.text, &page)?;
    Ok(Reading {
        page,
        whole,
        prompt,
        input,
    })
}

/// What the model said about a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// One label a control, then the page's own.
    pub labels: Vec<String>,
    /// The labels as actions, in the action language.
    pub reply: String,
    pub actions: Vec<Action>,
    pub errors: Vec<String>,
}

impl Reading {
    /// The contents of the page's ciphertexts ([`ClientModel::rows`]).
    pub fn rows(&self, model: &ClientModel) -> Result<Vec<Vec<f64>>, Error> {
        model.rows(&self.input.tokens)
    }

    /// The decrypted reply as labels and actions. An [`Error::Garbled`] reply is dropped
    /// by the caller: no retry on its own, and no word of it to the server.
    pub fn answer(
        &self,
        model: &ClientModel,
        vault: &Vault,
        scores: &[Vec<f64>],
        squares: &[Vec<f64>],
    ) -> Result<Answer, Error> {
        let scores = model.open(scores, squares, &self.input.positions)?;
        let labels = model.labels(&scores);
        Ok(self.answer_for(&labels, vault))
    }

    /// The actions for labels already known.
    pub fn answer_for(&self, labels: &[&str], vault: &Vault) -> Answer {
        let reply = actions::reply(&self.page, labels, vault);
        let (actions, errors) = actions::parse(&reply);
        Answer {
            labels: labels.iter().map(|l| l.to_string()).collect(),
            reply,
            actions,
            errors,
        }
    }
}

impl Answer {
    /// What the next step's prompt says of this one: the actions the labels asked for and
    /// the browser's errors. A refusal by the rules is not
    /// in it: the next prompt is the same whether or not the rules stepped in.
    pub fn last(&self, browser_errors: &[String]) -> String {
        let mut errors: Vec<&str> = self.errors.iter().map(String::as_str).collect();
        errors.extend(browser_errors.iter().map(String::as_str));
        if self.actions.is_empty() {
            errors.push("No actions in the reply.");
        }
        let mut text = actions::format(&self.actions);
        for error in errors {
            text.push_str("\nerror: ");
            text.push_str(error);
        }
        text
    }
}

/// What the device does with a step's actions.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// The calls to make, in order.
    pub calls: Vec<(Action, BrowserCall)>,
    /// What the rules dropped, and why. For the device's own eyes and its user's.
    pub refused: Vec<(Action, Refusal)>,
    /// The model says the task is complete.
    pub done: bool,
    /// The task says not to send the form ([`rules::Scope::holds_back`]), and the step was to press a
    /// button.
    pub held_back: bool,
    /// What the step put values into: the next step's [`Case::before`], by which a step
    /// that fills nothing may press that form's button.
    pub filled: Filled,
}

/// The text in the form the control's own kind of date field takes ([`dates`]), where it is one and the
/// text is not in that form already.
fn in_its_form(case: &Case, action: &Action, text: &str) -> Option<String> {
    let facts = case.facts.of(&action.control)?;
    let kind = facts.kind.as_str();
    (facts.tag == "input" && dates::KINDS.contains(&kind)).then(|| dates::for_field(kind, text, action.key() == Some("dob.us")))?
}

/// Whether the box an action ticks is ticked already.
fn is_ticked(page: &Page, action: &Action) -> bool {
    page.control(&action.control).is_some_and(|control| control.attrs.iter().any(|(name, value)| name == "checked" && value != "mixed" && value != "false"))
}

/// Check a step's actions against the rules and turn those that pass into browser calls.
pub fn carry_out(case: &Case, actions: &[Action]) -> Outcome {
    let (verdicts, filled) = rules::judge_step(case, actions);
    let mut outcome = Outcome {
        filled,
        ..Outcome::default()
    };
    for (action, verdict) in actions.iter().zip(verdicts) {
        if matches!(action.verb.as_str(), "done" | "fail") {
            outcome.done = action.verb == "done";
            break;
        }
        match verdict.and_then(|()| {
            BrowserCall::of(action, case.page, case.vault).ok_or(Refusal::NoVaultEntry)
        }) {
            // A tick in a box that has one would take it out again.
            Ok(_) if action.verb == "check" && is_ticked(case.page, action) => {}
            Ok(mut call) => {
                // A date goes into a browser's own date field in the one form that field takes.
                if let BrowserCall::Type { text, .. } = &mut call {
                    if let Some(mut made) = in_its_form(case, action, text) {
                        std::mem::swap(text, &mut made);
                        made.zeroize();
                    }
                }
                outcome.calls.push((action.clone(), call))
            }
            Err(refusal) => {
                outcome.held_back |= refusal == Refusal::NotToBeSent;
                outcome.refused.push((action.clone(), refusal))
            }
        }
    }
    outcome
}
