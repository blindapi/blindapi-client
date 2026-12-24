//! What the device has read about each control from the page itself, beyond the snapshot:
//! whether a person can see it, what kind of input it is, which form it belongs to. The
//! rules need these and a snapshot does not carry them.
//!
//! The device gets them by running [`PROBE`] on every control through the browser's
//! evaluate call (Playwright MCP: `browser_evaluate` with `function` set to [`PROBE`] and
//! `target` to the control's reference) and handing each result to [`Facts::read`].

use std::collections::HashMap;

use serde_json::Value;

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
        })
    }
}

/// The facts of a page's controls, by the short id the model sees.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    by_id: HashMap<String, DomFacts>,
}

impl Facts {
    /// No facts at all: what a snapshot alone gives.
    pub fn none() -> Facts {
        Facts::default()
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
