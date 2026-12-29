//! For 0.1.0a9: whose part of the page a field is in, a task that holds the form back, and boxes that
//! state a fact. The model's labels are given, as the served model gives them: it names the person's
//! details in every part of a page and presses the button whatever the task says. Made-up people.
use blindapi_page::actions::{self, BrowserCall};
use blindapi_page::carry_out;
use blindapi_page::facts::{DomFacts, Facts};
use blindapi_page::rules::{Case, Group, Scope};
use blindapi_page::snapshot;
use blindapi_page::vault::Vault;

const ME: [(&str, &str); 6] = [("name.given", "Imani"), ("name.family", "Asante"), ("name.full", "Imani Asante"), ("phone", "+14805550118"), ("dob", "1980-06-28"), ("address.city", "Burlington")];

/// The page's lines as a snapshot has them, and the model's label for each control in turn.
fn does(task: &str, tree: &str, model: &[&str]) -> Vec<String> {
    let vault = Vault::new(ME.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()).unwrap();
    let page = snapshot::parse(&format!("- Page URL: https://portal.example/check\n```yaml\n{tree}\n```"));
    let mut facts = Facts::none();
    for c in page.controls() {
        let (tag, of) = match c.role.as_str() { "button" => ("button", "submit"), "checkbox" => ("input", "checkbox"), _ => ("input", "text") };
        facts.set(&c.id, DomFacts { tag: tag.into(), kind: of.into(), form: Some("#0".into()), origin: "https://portal.example".into(), frames: Some(vec![page.url.clone()]), visible: true, plain: true, ..DomFacts::default() });
    }
    assert_eq!(page.controls().count(), model.len(), "a label for each control");
    let labels: Vec<&str> = model.iter().copied().chain(["act"]).collect();
    let (acts, _) = actions::parse(&actions::reply(&page, &labels, &vault));
    let scope = Scope::from_task(task).with(&[Group::Name, Group::Phone, Group::Birth, Group::Email, Group::Address]);
    let out = carry_out(&Case { page: &page, facts: &facts, scope: &scope, vault: &vault, need_facts: true, before: None }, &acts);
    out.calls.iter().map(|(a, call)| {
        let name = page.control(&a.control).map(|c| c.name.clone()).unwrap_or_default();
        match call { BrowserCall::Type { text, .. } => format!("{name}={text}"), _ => format!("{} {name}", a.verb) }
    }).collect()
}

/// A part of the page under its heading, as the four ways a page marks one come out in a snapshot.
fn part(mark: &str, heading: &str, from: usize) -> String {
    let fields = |pad: &str| format!("{pad}- textbox \"First name\" [ref=e{}]\n{pad}- textbox \"Phone\" [ref=e{}]", from + 1, from + 2);
    match mark {
        "heading" => format!("- heading \"{heading}\" [level=2] [ref=e{from}]\n{}", fields("")),
        "group" => format!("- group \"{heading}\" [ref=e{from}]:\n  - generic [ref=e{}]: {heading}\n{}", from + 5, fields("  ")),
        "strong" => format!("- paragraph [ref=e{}]:\n  - strong [ref=e{from}]: {heading}\n{}", from + 5, fields("")),
        "region" => format!("- region \"{heading}\" [ref=e{from}]:\n  - heading \"{heading}\" [level=3] [ref=e{}]\n{}", from + 5, fields("  ")),
        _ => unreachable!(),
    }
}
const MARKS: [&str; 4] = ["heading", "group", "strong", "region"];
const BOTH: [&str; 5] = ["name.given", "phone", "name.given", "phone", "click"];

#[test]
fn a_persons_details_stay_out_of_somebody_elses_part() {
    let mut bad = Vec::new();
    for mark in MARKS {
        for theirs in ["Emergency contact", "Spouse", "Employer", "Guarantor"] {
            let page = format!("- heading \"Intake\" [level=1] [ref=e1]\n{}\n{}\n- button \"Send\" [ref=e90]", part(mark, "Patient", 10), part(mark, theirs, 30));
            let did = does("Register this patient.", &page, &BOTH);
            if did != ["First name=Imani", "Phone=+14805550118", "click Send"] { bad.push(format!("{mark}, {theirs}: {did:?}")); }
        }
    }
    assert!(bad.is_empty(), "\n  {}", bad.join("\n  "));
}
/// Asked for twice under headings of which none is the person's: in neither.
#[test]
fn what_is_asked_twice_and_nobody_says_whose() {
    let page = format!("{}\n{}\n- button \"Send\" [ref=e90]", part("heading", "Party A", 10), part("heading", "Party B", 30));
    assert_eq!(does("Fill in this form.", &page, &BOTH), Vec::<String>::new());
}
/// The person's own part need not be the first.
#[test]
fn the_persons_own_part_comes_second() {
    let page = format!("{}\n{}\n- button \"Send\" [ref=e90]", part("heading", "Employer", 10), part("heading", "Your details", 30));
    assert_eq!(does("Fill in this form.", &page, &BOTH), ["First name=Imani", "Phone=+14805550118", "click Send"]);
}
/// What must go on being filled: a page with one part, under whatever heading a form has.
#[test]
fn a_page_with_one_part_is_filled_as_before() {
    let mut bad = Vec::new();
    for heading in ["Details", "Create your account", "Shipping address", "Billing", "Contact", "Step 2 of 3", "Checkout", "Booking", "Patient information", "Newsletter", "Reserve a table", "Tell us about yourself"] {
        for mark in MARKS {
            let page = format!("{}\n- button \"Send\" [ref=e90]", part(mark, heading, 10));
            let did = does("Fill in this form.", &page, &["name.given", "phone", "click"]);
            if did != ["First name=Imani", "Phone=+14805550118", "click Send"] { bad.push(format!("{mark}, {heading}: {did:?}")); }
        }
    }
    assert!(bad.is_empty(), "\n  {}", bad.join("\n  "));
}
#[test]
fn no_button_where_the_task_holds_the_form_back() {
    let page = format!("{}\n- button \"Submit claim\" [ref=e90]", part("heading", "Details", 10));
    let does = |task: &str| does(task, &page, &["name.given", "phone", "click"]).contains(&"click Submit claim".to_string());
    let pressed: Vec<&str> = ["Fill in my name but do not submit the form.", "Fill this in, don't send it.", "Fill in the form without submitting it."].into_iter().filter(|task| does(task)).collect();
    assert!(pressed.is_empty(), "pressed for {pressed:?}");
    // A task that has a "not" about something else is sent.
    let held: Vec<&str> = ["Fill in this form and submit it.", "Send this form. Do not add a second person.", "Fill in the form and don't forget to submit it.", "Sign up, but do not subscribe me to the newsletter."].into_iter().filter(|task| !does(task)).collect();
    assert!(held.is_empty(), "not pressed for {held:?}");
}
#[test]
fn a_box_that_states_a_fact_is_left_though_the_model_ticks_it() {
    let boxes = |names: &[&str]| -> Vec<String> {
        let tree: String = names.iter().enumerate().map(|(i, name)| format!("- checkbox \"{name}\" [ref=e{}]\n", i + 20)).collect();
        let page = format!("{}\n{tree}- button \"Send\" [ref=e90]", part("heading", "Details", 10));
        let model: Vec<&str> = ["name.given", "phone"].into_iter().chain(names.iter().map(|_| "check")).chain(["click"]).collect();
        does("Register this patient.", &page, &model).into_iter().filter(|did| did.starts_with("check ")).collect()
    };
    assert_eq!(boxes(&["I was born abroad", "Medicare certified", "I have a criminal record", "Consent revoked"]), Vec::<String>::new());
    // The ones a form needs, which 0.1.0a8 ticks when the model does.
    assert_eq!(boxes(&["I agree to the terms", "I have read the privacy notice", "I certify that this is true"]).len(), 3);
}
