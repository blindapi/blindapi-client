//! The action language, and the actions a page's labels stand for.
//!
//! ```text
//! fill e12 $email             type a vault value (the device substitutes it)
//! select e20 $address.state   choose the option for a vault value
//! check e22                   tick a checkbox
//! click e30                   press a button
//! done                        the task is complete
//! ```

use std::sync::OnceLock;

use regex::Regex;
use zeroize::Zeroize;

use crate::py;
use crate::snapshot::Page;
use crate::vault::{self, Vault};

const VERBS: [&str; 6] = ["fill", "select", "check", "click", "done", "fail"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub verb: String,
    /// The control's short id, as the model sees it.
    pub control: String,
    /// `$key`, or literal text.
    pub value: String,
}

impl Action {
    pub fn new(verb: &str, control: &str, value: &str) -> Action {
        Action {
            verb: verb.into(),
            control: control.into(),
            value: value.into(),
        }
    }

    /// The vault key the action names, if it names one.
    pub fn key(&self) -> Option<&str> {
        self.value.strip_prefix('$')
    }

    pub fn line(&self) -> String {
        let mut parts = vec![self.verb.clone()];
        if !self.control.is_empty() {
            parts.push(self.control.clone());
        }
        if self.value.starts_with('$') {
            parts.push(self.value.clone());
        } else if !self.value.is_empty() {
            parts.push(py::json_string(&self.value));
        }
        parts.join(" ")
    }
}

fn line_pattern() -> &'static Regex {
    static LINE: OnceLock<Regex> = OnceLock::new();
    LINE.get_or_init(|| {
        let s = py::SPACE;
        Regex::new(&format!(
            r#"^(?P<verb>[a-z]+)(?:{s}+(?P<ref>(?:f\d+)?e\d+))?(?:{s}+(?P<value>\$[\w.]+|"(?:[^"\\]|\\.)*"))?{s}*$"#
        ))
        .expect("a fixed pattern")
    })
}

pub fn parse_line(line: &str) -> Result<Action, String> {
    let not_an_action = || format!("not an action: {line:?}");
    let m = line_pattern()
        .captures(py::strip(line))
        .ok_or_else(not_an_action)?;
    let verb = &m["verb"];
    if !VERBS.contains(&verb) {
        return Err(not_an_action());
    }
    let control = m.name("ref").map_or("", |x| x.as_str());
    let mut value = m.name("value").map_or("", |x| x.as_str()).to_string();
    if value.starts_with('"') {
        value = serde_json::from_str::<String>(&value).map_err(|_| not_an_action())?;
    }
    if matches!(verb, "fill" | "select") && (control.is_empty() || value.is_empty()) {
        return Err(format!("{verb} needs a ref and a value: {line:?}"));
    }
    if matches!(verb, "check" | "click") && control.is_empty() {
        return Err(format!("{verb} needs a ref: {line:?}"));
    }
    Ok(Action::new(verb, control, &value))
}

/// Parse a reply into actions, collecting lines that are not actions. Nothing after a
/// click, `done` or `fail` is read: a click changes the page.
pub fn parse(text: &str) -> (Vec<Action>, Vec<String>) {
    let (mut actions, mut errors) = (Vec::new(), Vec::new());
    for line in py::splitlines(py::strip(text)) {
        if py::strip(line).is_empty() {
            continue;
        }
        match parse_line(line) {
            Ok(action) => actions.push(action),
            Err(error) => errors.push(error),
        }
        if actions
            .last()
            .is_some_and(|a| matches!(a.verb.as_str(), "click" | "done" | "fail"))
        {
            break;
        }
    }
    (actions, errors)
}

pub fn format(actions: &[Action]) -> String {
    actions
        .iter()
        .map(Action::line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The actions for a page's labels, in the action language: one label a control in page
/// order, then the page's own (`act` or `done`). A key label becomes a fill (a select in a
/// dropdown) with the site's own key where the label is the general one
/// (`login.password` becomes `$login.acme.password`); at most one click, the first, comes
/// last.
pub fn reply(page: &Page, labels: &[&str], vault: &Vault) -> String {
    if labels.last() == Some(&"done") {
        return "done".to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut click: Option<String> = None;
    for (control, label) in page.controls().zip(labels) {
        match *label {
            "click" => {
                click.get_or_insert_with(|| format!("click {}", control.id));
            }
            "check" => lines.push(format!("check {}", control.id)),
            "skip" | "act" | "done" => {}
            label => {
                let key = vault
                    .keys()
                    .find(|k| vault::general(k) == label)
                    .unwrap_or(label);
                let verb = if matches!(control.role.as_str(), "combobox" | "listbox") {
                    "select"
                } else {
                    "fill"
                };
                lines.push(format!("{verb} {} ${key}", control.id));
            }
        }
    }
    lines.extend(click);
    lines.join("\n")
}

/// The function that carries out a [`BrowserCall::Type`]: the browser runs it on the control that was
/// looked at, by the handle that the look has, with the text as its second argument. It puts the text
/// into that control and nowhere else, in place of what is there, and answers `written`. Any other
/// answer means that the text is not in, and goes through the client's `browser::trouble` as an error
/// of the driver's does.
///
/// **A driver types nothing by the keyboard** (Playwright's `fill` does, and Playwright MCP's
/// `browser_type`): that goes to wherever the focus is by then, and a frame of another site can take
/// the focus by itself. A driver with a way of its own binds the text to the element like this one;
/// one that cannot does not type.
pub const WRITE: &str = include_str!("write.js");

/// One call to the browser (in the words of Playwright MCP's tools), with the browser's own reference
/// and the real value in it. It is made on the device and goes nowhere else; its `Debug`
/// output leaves the value out. The control is the one that was looked at, by a handle on it.
#[derive(Clone, PartialEq, Eq)]
pub enum BrowserCall {
    /// Putting a text into a field: with [`WRITE`].
    Type { target: String, text: String },
    Select { target: String, value: String },
    Click { target: String },
    /// Typing a secret that a person is asked for: the vault has none, and the text is handed in
    /// just before it is typed ([`Vault::hand_in`]).
    Ask { target: String, key: String },
}

impl Drop for BrowserCall {
    fn drop(&mut self) {
        match self {
            BrowserCall::Type { text: value, .. } | BrowserCall::Select { value, .. } => value.zeroize(),
            BrowserCall::Click { .. } | BrowserCall::Ask { .. } => {}
        }
    }
}

impl BrowserCall {
    pub fn tool(&self) -> &'static str {
        match self {
            BrowserCall::Type { .. } | BrowserCall::Ask { .. } => "browser_type",
            BrowserCall::Select { .. } => "browser_select_option",
            BrowserCall::Click { .. } => "browser_click",
        }
    }

    pub fn arguments(&self) -> serde_json::Value {
        match self {
            BrowserCall::Type { target, text } => {
                serde_json::json!({"target": target, "text": text})
            }
            BrowserCall::Select { target, value } => {
                serde_json::json!({"target": target, "values": [value]})
            }
            // (The text that is still to come is not in it.)
            BrowserCall::Click { target } | BrowserCall::Ask { target, .. } => serde_json::json!({"target": target}),
        }
    }

    /// The call that carries out `action` on `page`, with vault values filled in. `None`
    /// for an action that names no control of the page or no entry of the vault, and for
    /// `done` and `fail`, which are not calls.
    pub fn of(action: &Action, page: &Page, vault: &Vault) -> Option<BrowserCall> {
        let target = page.target(&action.control)?.to_string();
        match action.verb.as_str() {
            // (Asked for again on each page, whatever is held of the page before.)
            "fill" if action.key().is_some_and(|key| vault.asked().iter().any(|asked| asked == key)) => Some(BrowserCall::Ask { target, key: action.key()?.to_string() }),
            "fill" => Some(BrowserCall::Type {
                target,
                text: vault.resolve(&action.value)?,
            }),
            "select" => Some(BrowserCall::Select {
                target,
                value: vault.resolve(&action.value)?,
            }),
            "check" | "click" => Some(BrowserCall::Click { target }),
            _ => None,
        }
    }
}

impl std::fmt::Debug for BrowserCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let target = match self {
            BrowserCall::Type { target, .. }
            | BrowserCall::Select { target, .. }
            | BrowserCall::Click { target }
            | BrowserCall::Ask { target, .. } => target,
        };
        write!(f, "{}({target})", self.tool())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The cases of the reference's own test.
    #[test]
    fn parses_as_the_reference_does() {
        let (parsed, errors) = parse(
            "fill e9 $login.acme.username\nfill f1e11 \"a \\\"b\\\"\"\nselect e13 \"2005\"\ncheck e15\nclick e17\nfill e1 $x",
        );
        assert!(errors.is_empty());
        let verbs: Vec<_> = parsed.iter().map(|a| a.verb.as_str()).collect();
        assert_eq!(verbs, ["fill", "fill", "select", "check", "click"]); // stops at the click
        assert_eq!(
            (parsed[1].control.as_str(), parsed[1].value.as_str()),
            ("f1e11", "a \"b\"")
        );
        assert_eq!(parsed[1].line(), "fill f1e11 \"a \\\"b\\\"\"");
        assert_eq!(parse("hello").1.len(), 1);
        assert!(parse_line("fill e1").is_err() && parse_line("click").is_err());
    }

    #[test]
    fn labels_become_actions() {
        let page = crate::snapshot::parse(
            "```yaml\n- textbox \"Username\" [ref=e9]\n- combobox \"State\" [ref=e10]\n\
             - checkbox \"Terms\" [ref=e11]\n- button \"Show\" [ref=e12]\n- button \"Go\" [ref=e13]\n\
             - button \"Other\" [ref=e14]\n```",
        );
        let vault = Vault::new(vec![
            ("address.state".into(), "MA".into()),
            ("login.acme.username".into(), "mayao".into()),
        ])
        .unwrap();
        let labels = [
            "login.username",
            "address.state",
            "check",
            "skip",
            "click",
            "click",
            "act",
        ];
        let text = reply(&page, &labels, &vault);
        assert_eq!(
            text,
            "fill e1 $login.acme.username\nselect e2 $address.state\ncheck e3\nclick e5"
        );
        let (actions, _) = parse(&text);
        let calls: Vec<_> = actions
            .iter()
            .map(|a| BrowserCall::of(a, &page, &vault).unwrap())
            .collect();
        assert_eq!(
            calls[0],
            BrowserCall::Type {
                target: "e9".into(),
                text: "mayao".into()
            }
        );
        assert_eq!(
            calls[1].arguments(),
            serde_json::json!({"target": "e10", "values": ["MA"]})
        );
        assert_eq!(format!("{:?}", calls[0]), "browser_type(e9)");
        let done = ["skip", "skip", "skip", "skip", "skip", "skip", "done"];
        assert_eq!(reply(&page, &done, &vault), "done");
        // A label for a key the vault has no entry for stays as it is, and is no call.
        let (lost, _) = parse(&reply(&page, &["login.password", "act"], &vault));
        assert_eq!(lost[0].value, "$login.password");
        assert!(BrowserCall::of(&lost[0], &page, &vault).is_none());
    }
}
