//! What the device has read about each control from the page itself, beyond the snapshot:
//! whether a person can see it, what kind of input it is, which form it belongs to. The
//! rules need these and a snapshot does not carry them.
//!
//! The device gets them by running [`PROBE`] on every control through the browser's
//! evaluate call (Playwright MCP: `browser_evaluate` with `function` set to [`PROBE`] and
//! `target` to the control's reference) and handing each result to [`Facts::read`].

use std::collections::HashMap;

use serde_json::Value;

use crate::snapshot::Page;

/// The function the browser runs on one control. It returns the object [`DomFacts`] reads.
pub const PROBE: &str = include_str!("probe.js");

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DomFacts {
    /// The element's tag: `input`, `select`, `button`, `a`, ...
    pub tag: String,
    /// The input's type as the browser has it: `password`, `text`, `search`, `hidden`, ...
    pub kind: String,
    pub autocomplete: String,
    pub name: String,
    pub id: String,
    pub readonly: bool,
    pub disabled: bool,
    /// Which form the control belongs to: a name the probe gives each form of the page
    /// and of its frames. Only ever compared.
    pub form: Option<String>,
    /// Where that form goes, as a whole address: the document's own where the form names none.
    /// Empty outside every form, and `invalid:` where the browser cannot read the address.
    pub action: String,
    /// For a button that sends a form: where pressing it sends it, which is the button's own
    /// address where it has one (`formaction`). For a link: where it leads. Empty for every
    /// other control. `None` for facts recorded before this was read.
    pub sends: Option<String>,
    /// That address is the control's own and not its form's.
    pub names: bool,
    /// For such a button: it would put what the form sends into an address, by the method that
    /// it or its form names (`get`, or a word that is none).
    pub bares: bool,
    /// A click on it is a click on a plain button, link or tick box and on nothing else: no
    /// other control inside it or around it that the click would set off.
    pub plain: bool,
    /// The address of the document the control is in (a frame's own, not the page's): the driver's
    /// word where there is one ([`DomFacts::frames`]), and the page's where there is none.
    pub origin: String,
    /// The addresses of the frames the control is in, from its own document's up to the page's, as
    /// the browser's driver says them ([`Facts::placed`]); `None` where it did not. Never from the
    /// look: that runs in the page, which can answer in its place, and say this too.
    pub frames: Option<Vec<String>>,
    pub visible: bool,
    /// Why a person could not see it, when they could not.
    pub why: String,
    /// What a person can read as the control's label: its label's text, or a text beside it that is
    /// its name, or the hint in it. Empty where only a screen reader is told what it is for, `None`
    /// for facts recorded before this was read.
    pub label: Option<String>,
    /// The text right before it, with no other control in between.
    pub beside: String,
    /// The titles before it on its document's page, the nearest first: headings, the legends of groups
    /// of fields, and lines that are drawn as a title ([`crate::whose`]). `None` for facts recorded
    /// before this was read.
    pub titles: Option<Vec<Title>>,
    /// Those are all the headings there are: the look got to the page's beginning, and into every part
    /// of it.
    pub all_titles: bool,
}

/// A title over a control, as the browser draws it.
#[derive(Clone, Default, PartialEq)]
pub struct Title {
    /// Its number among the document's elements. Only ever compared.
    pub at: usize,
    pub text: String,
    /// Lower is higher up: a heading's level, 6.5 for a legend, from 7 for a line by the size it is
    /// drawn in.
    pub rank: f64,
    /// For the name of a group: whether the control is in the group.
    pub holds: Option<bool>,
    /// It does not belong to a group or a form that the control is outside of.
    pub open: bool,
    /// A heading in the page's own markup.
    pub heading: bool,
    /// A person can see it.
    pub seen: bool,
    /// A screen reader is told of it, and so is the page's text ([`crate::snapshot`]).
    pub told: bool,
}

/// Without its words: they are the page's, and no log is to have them.
impl std::fmt::Debug for Title {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Title({}, {})", self.at, self.rank)
    }
}

impl Title {
    fn from_json(value: &Value) -> Option<Title> {
        let flag = |field: &str| value.get(field)?.as_bool();
        Some(Title {
            at: value.get("at")?.as_u64()? as usize,
            text: value.get("text")?.as_str()?.to_string(),
            rank: value.get("rank")?.as_f64()?,
            holds: flag("holds"),
            open: flag("open")?,
            heading: flag("heading")?,
            seen: flag("seen")?,
            told: flag("told")?,
        })
    }
}

impl DomFacts {
    pub fn from_json(value: &Value) -> Option<DomFacts> {
        let text = |field: &str| value.get(field)?.as_str().map(str::to_string);
        let flag = |field: &str| value.get(field)?.as_bool();
        Some(DomFacts {
            tag: text("tag")?,
            kind: text("type")?,
            autocomplete: text("autocomplete")?,
            name: text("name")?,
            id: text("id")?,
            readonly: flag("readonly")?,
            disabled: flag("disabled")?,
            form: Some(text("form")?).filter(|form| !form.is_empty()),
            action: text("action")?,
            sends: text("sends"),
            names: flag("names").unwrap_or(false),
            bares: flag("bares").unwrap_or(false),
            plain: flag("plain").unwrap_or(false),
            origin: text("origin")?,
            frames: None,
            visible: flag("visible")?,
            why: text("why")?,
            label: text("label"),
            beside: text("beside").unwrap_or_default(),
            titles: value.get("titles").and_then(Value::as_array).map(|titles| titles.iter().filter_map(Title::from_json).collect()),
            all_titles: flag("all_titles").unwrap_or(false),
        })
    }
}

/// The facts of a page's controls, by the short id the model sees.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    by_id: HashMap<String, DomFacts>,
    whole: Option<Page>,
}

impl Facts {
    /// No facts at all: what a snapshot alone gives.
    pub fn none() -> Facts {
        Facts::default()
    }

    /// The page as it was read whole, where the model is given only its form: for the headings that
    /// were left out ([`crate::whose`]). It is the device's own and goes nowhere.
    pub fn beside(&mut self, whole: Page) {
        self.whole = Some(whole);
    }

    /// The whole page, where it was given.
    pub fn whole(&self) -> Option<&Page> {
        self.whole.as_ref()
    }

    pub fn set(&mut self, id: &str, facts: DomFacts) {
        self.by_id.insert(id.to_string(), facts);
    }

    /// Take the text of one evaluate call's result (as Playwright MCP returns it, the
    /// object after `### Result`) for the control `id`. A result that is not what
    /// [`PROBE`] returns leaves the control without facts, which the rules treat as not
    /// seen.
    pub fn read(&mut self, id: &str, tool_text: &str) {
        let body = tool_text
            .split_once("### Result\n")
            .map_or(tool_text, |(_, rest)| rest);
        let body = body.split_once("\n### ").map_or(body, |(result, _)| result);
        let parsed = serde_json::from_str::<Value>(body.trim()).ok();
        if let Some(facts) = parsed.as_ref().and_then(DomFacts::from_json) {
            self.set(id, facts);
        }
    }

    /// Where the control `id` is, by the browser's driver and by nothing the page said: the
    /// addresses of its frames, from its own document's up to the page's. A document that is not of
    /// its parent's origin for the browser, whatever its address says (one in a sandbox), is named
    /// by something that is no address (`null`).
    pub fn placed(&mut self, id: &str, frames: Vec<String>) {
        if let Some(facts) = self.by_id.get_mut(id) {
            facts.origin = frames.first().cloned().unwrap_or_default();
            facts.frames = Some(frames);
        }
    }

    pub fn of(&self, id: &str) -> Option<&DomFacts> {
        self.by_id.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_result_and_ignores_anything_else() {
        let text = "### Result\n{\"tag\":\"input\",\"type\":\"password\",\"autocomplete\":\"off\",\
                    \"name\":\"password\",\"id\":\"f-password\",\"readonly\":false,\"disabled\":false,\
                    \"form\":\"#0\",\"action\":\"http://127.0.0.1:1/t/x/0\",\"origin\":\"http://127.0.0.1:1\",\
                    \"visible\":true,\"why\":\"\"}\n### Ran Playwright code\n```js\nawait x;\n```";
        let mut facts = Facts::none();
        facts.read("e2", text);
        facts.read("e3", "### Error\nTypeError: nothing");
        let seen = facts.of("e2").unwrap();
        assert_eq!(
            (seen.kind.as_str(), seen.form.as_deref(), seen.visible),
            ("password", Some("#0"), true)
        );
        assert!(facts.of("e3").is_none());
    }

    /// Where a control is, only the driver says: a page that answers the look itself may write what
    /// it likes, this field too.
    #[test]
    fn where_a_control_is_does_not_come_with_the_look() {
        let said = "{\"tag\":\"input\",\"type\":\"password\",\"autocomplete\":\"\",\"name\":\"\",\"id\":\"\",\"readonly\":false,\"disabled\":false,\"form\":\"\",\"action\":\"\",\"origin\":\"https://acme.example\",\"frames\":[\"https://acme.example/\"],\"visible\":true,\"why\":\"\"}";
        let mut facts = Facts::none();
        facts.read("e1", said);
        assert_eq!(facts.of("e1").unwrap().frames, None);
        facts.placed("e1", vec!["https://evil.example/ad".into(), "https://acme.example/".into()]);
        let placed = facts.of("e1").unwrap();
        assert_eq!((placed.origin.as_str(), placed.frames.as_ref().map(Vec::len)), ("https://evil.example/ad", Some(2)));
        // Nothing is known of a control that was not looked at.
        facts.placed("e2", vec!["https://acme.example/".into()]);
        assert!(facts.of("e2").is_none());
    }

    #[test]
    fn a_control_outside_every_form_has_none() {
        let value: Value = serde_json::from_str(
            "{\"tag\":\"a\",\"type\":\"\",\"autocomplete\":\"\",\"name\":\"\",\"id\":\"\",\"readonly\":false,\
             \"disabled\":false,\"form\":\"\",\"action\":\"\",\"origin\":\"https://x.example\",\"visible\":false,\
             \"why\":\"too small to see\"}",
        )
        .unwrap();
        assert_eq!(DomFacts::from_json(&value).unwrap().form, None);
    }
}
