//! Whose part of a page a field is in, on pages as a real browser gives them (`fixtures/parts.py` made
//! them and says which fields are to be filled): judged as the device judges a step, by the page's text
//! whole and by the look at each field.

use blindapi_page::actions::parse_line;
use blindapi_page::carry_out;
use blindapi_page::facts::Facts;
use blindapi_page::rules::{Case, Group, Refusal, Scope};
use blindapi_page::snapshot;
use blindapi_page::vault::Vault;
use serde_json::Value;

const ME: [(&str, &str); 8] = [("name.given", "Imani"), ("name.family", "Asante"), ("address.line1", "544 Harbor Road"), ("name.full", "Imani Asante"), ("phone", "+14805550118"), ("dob", "1980-06-28"), ("address.city", "Burlington"), ("email", "imani@example.com")];

/// What is typed on a page, by the fields' names, what is held back and why, and what was to be typed.
type Did = (Vec<String>, Vec<(String, Refusal)>, Vec<String>);

fn fill(page: &Value, with_looks: bool) -> Did {
    let vault = Vault::new(ME.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect()).unwrap();
    let whole = snapshot::parse(&format!("- Page URL: https://portal.example/check\n- Page Title: {}\n```yaml\n{}\n```", page["title"].as_str().unwrap(), page["text"].as_str().unwrap()));
    let cut = snapshot::form_region(&whole);
    let mut facts = Facts::none();
    let (mut names, mut actions) = (Vec::new(), Vec::new());
    for control in cut.controls() {
        let look = page["looks"][&control.target].as_str().unwrap();
        let name = serde_json::from_str::<Value>(look).unwrap()["name"].as_str().unwrap().to_string();
        if with_looks {
            facts.read(&control.id, look);
            facts.placed(&control.id, vec![whole.url.clone()]);
        }
        let key = name.trim_start_matches('+').split('/').next().unwrap().replace("when", "dob");
        if ME.iter().any(|(known, _)| *known == key) || key.starts_with("dob.") {
            actions.push(parse_line(&format!("fill {} ${key}", control.id)).unwrap());
        }
        names.push((control.id.clone(), name));
    }
    facts.beside(whole.clone());
    let scope = Scope::from_task("Fill in this form.").with(&[Group::Name, Group::Phone, Group::Birth, Group::Email, Group::Address]);
    let done = carry_out(&Case { page: &cut, facts: &facts, scope: &scope, vault: &vault, need_facts: with_looks, before: None }, &actions);
    let named = |id: &str| names.iter().find(|(control, _)| control == id).unwrap().1.clone();
    let typed = done.calls.iter().map(|(action, _)| named(&action.control)).collect();
    let held = done.refused.iter().map(|(action, why)| (named(&action.control), *why)).collect();
    (typed, held, names.iter().map(|(_, name)| name.clone()).filter(|name| name.starts_with('+')).collect())
}

fn pages() -> Vec<Value> {
    serde_json::from_str(include_str!("fixtures/parts.json")).unwrap()
}

#[test]
fn a_detail_goes_only_into_the_persons_own_part() {
    let mut wrong = Vec::new();
    for page in &pages() {
        let (typed, held, wanted) = fill(page, true);
        if typed != wanted {
            wrong.push(format!("{}: typed {typed:?}, held back {held:?}", page["page"].as_str().unwrap()));
        }
        let ours = [Refusal::SomebodyElses, Refusal::NotSaidWhose, Refusal::TitleNotYours, Refusal::AnotherTime, Refusal::AnotherFits, Refusal::ForACase, Refusal::HeadingsDiffer, Refusal::WrongField];
        assert!(held.iter().all(|(_, why)| ours.contains(why)), "{held:?}");
    }
    assert!(wrong.is_empty(), "\n  {}", wrong.join("\n  "));
}

/// A field left empty because the heading changed says so, and one under nobody's heading says that.
#[test]
fn a_field_that_stays_empty_says_why() {
    let why = |name: &str| fill(pages().iter().find(|page| page["page"] == name).unwrap(), true).1[0].1;
    assert_eq!(why("a heading that changed after the page was read"), Refusal::HeadingsDiffer);
    assert_eq!(why("a heading that came after the page was read"), Refusal::HeadingsDiffer);
    assert_eq!(why("headings"), Refusal::SomebodyElses);
    assert_eq!(why("twice, and nobody says whose"), Refusal::TitleNotYours);
    assert_eq!(why("asked for once, of the person's gardener"), Refusal::TitleNotYours);
    assert_eq!(why("an earlier address alone"), Refusal::AnotherTime);
    assert_eq!(why("a name before"), Refusal::AnotherTime);
    assert_eq!(why("a telephone at home and one at work"), Refusal::AnotherFits);
    assert_eq!(why("a team"), Refusal::AnotherFits);
    assert_eq!(why("a case in the label"), Refusal::ForACase);
    assert_eq!(why("patient and member"), Refusal::NotSaidWhose);
}

/// By the page's text alone (a driver that does not look) every part a heading, a legend, bold text or
/// a region marks is told as well.
#[test]
fn the_pages_text_alone_tells_its_own_marks() {
    for name in ["headings", "legends", "bold lines", "named regions", "the person's part second", "a smaller title in somebody's part", "a heading far above", "twice, and nobody says whose", "sign up", "a checkout", "named in the label"] {
        let page = pages().into_iter().find(|page| page["page"] == name).unwrap();
        let (typed, held, wanted) = fill(&page, false);
        assert_eq!(typed, wanted, "{name}: {held:?}");
    }
}

/// What was read for this is the page's own words, and is in no reason and in nothing a log could have.
#[test]
fn the_titles_are_in_no_text_of_ours() {
    let page = r#"{"tag":"input","type":"text","autocomplete":"","name":"","id":"","readonly":false,"disabled":false,"form":"","action":"","origin":"https://portal.example","visible":true,"why":"",
        "titles":[{"at":3,"text":"Quillfeather","rank":2,"holds":null,"open":true,"heading":true,"seen":true,"told":true}],"all_titles":true}"#;
    let mut facts = Facts::none();
    facts.read("e1", page);
    assert_eq!(facts.of("e1").unwrap().titles.as_ref().unwrap()[0].text, "Quillfeather");
    assert!(!format!("{facts:?}").contains("Quillfeather"));
}
