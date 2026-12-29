//! A task whose own words say not to send the form: it is filled, no button is pressed, and the run
//! says so. And what the device reads to tell whose part of a page a field is in (headings, legends,
//! labels) is in nothing that leaves it, nor in a log or a reason.

mod support;

use std::collections::HashMap;
use std::sync::Mutex;

use blindapi::page::model::ClientModel;
use blindapi::page::rules::{Group, Refusal};
use blindapi::page::vault::Vault;
use blindapi::task::{AtTheirWord, Next};
use blindapi::{Step, Stop, Task};
use support::bench::model_bytes;

const PAGE: &str = "https://portal.example/check";

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Lines;

impl log::Log for Lines {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        LINES.lock().unwrap().push(record.args().to_string());
    }
    fn flush(&self) {}
}

/// What the look says of a control, with the titles over it.
fn look(role: &str, titles: &serde_json::Value) -> String {
    let (tag, kind) = match role {
        "button" => ("button", "submit"),
        "checkbox" => ("input", "checkbox"),
        _ => ("input", "text"),
    };
    serde_json::json!({"tag": tag, "type": kind, "autocomplete": "", "name": "", "id": "", "readonly": false, "disabled": false, "form": "#0", "action": PAGE, "sends": PAGE, "names": false, "bares": false, "plain": true,
        "origin": "https://portal.example", "visible": true, "why": "", "label": "", "beside": "", "titles": titles, "all_titles": false})
    .to_string()
}

fn task(text: &str) -> Task {
    let vault = Vault::new([("name.given", "Imani"), ("phone", "+14805550118")].map(|(key, value)| (key.to_string(), value.to_string())).to_vec()).unwrap();
    Task::new(text, vault).allow(&[Group::Name, Group::Phone])
}

fn page(value: &str) -> String {
    format!("- Page URL: {PAGE}\n```yaml\n- heading \"Claim\" [level=1] [ref=n1]\n- textbox \"First name\" [ref=n2]{value}\n- button \"Submit claim\" [ref=n4]\n```")
}

fn step(task: &mut Task, page: &str, labels: &[&str]) -> Step {
    match task.read(&ClientModel::from_bytes(&model_bytes()).unwrap(), page).unwrap() {
        Next::Stop(stop) => Step::Stop(stop),
        Next::Send(seen) => {
            let answer = seen.reading.answer_for(labels, seen.vault());
            let mut looks = AtTheirWord(seen.reading.page.controls().map(|control| (control.id.clone(), look(&control.role, &serde_json::json!([])))).collect::<HashMap<_, _>>());
            task.finish(seen, Some(answer), &mut looks)
        }
    }
}

fn presses(step: &Step) -> bool {
    matches!(step, Step::Act(acts) if acts.calls.iter().any(|(action, _)| action.verb == "click"))
}

const HELD: &str = "Fill in my name but do not submit the form.";

#[test]
fn a_form_that_is_not_to_be_sent_is_filled_and_no_button_is_pressed() {
    // The model presses in the same breath.
    let mut held = task(HELD);
    let first = step(&mut held, &page(""), &["name.given", "click", "act"]);
    let Step::Act(acts) = &first else { panic!("{first:?}") };
    assert_eq!((acts.calls.len(), presses(&first)), (1, false));
    assert_eq!(acts.refused.iter().map(|(action, why)| (action.verb.as_str(), *why)).collect::<Vec<_>>(), [("click", Refusal::NotToBeSent)]);
    let stop = step(&mut held, &page(": Imani"), &[]);
    let Step::Stop(Stop::NotSent { refused }) = &stop else { panic!("{stop:?}") };
    assert_eq!(refused.len(), 1);
    assert_eq!(stop.json(), serde_json::json!({"stop": "not_sent", "refused": [{"action": "click e2", "why": "the form is not to be sent"}]}));
    // One page was sent, and the task is over.
    assert_eq!((held.sent(), matches!(held.stopped(), Some(Stop::NotSent { .. }))), (1, true));

    // It presses at the next page, or nothing there, or says it is done.
    for labels in [["skip", "click", "act"], ["skip", "skip", "act"], ["skip", "skip", "done"]] {
        let mut held = task(HELD);
        assert!(matches!(step(&mut held, &page(""), &["name.given", "skip", "act"]), Step::Act(_)));
        let last = step(&mut held, &page(": Imani"), &labels);
        assert!(matches!(last, Step::Stop(Stop::NotSent { .. })), "{labels:?}: {last:?}");
    }
}

/// The program says it, whatever the task does: no button is pressed. That is said with one word, and not
/// read off a sentence.
#[test]
fn a_program_that_says_not_to_send_is_sure_of_it() {
    for text in ["Fill in my name and submit the form.", "Fill in my name.", "Get this ready so that I only have to look it over."] {
        let mut held = task(text).submit(false);
        assert!(held.scope().holds_back());
        let first = step(&mut held, &page(""), &["name.given", "click", "act"]);
        assert!(!presses(&first) && matches!(first, Step::Act(_)), "{text}");
        assert!(matches!(step(&mut held, &page(": Imani"), &["skip", "click", "act"]), Step::Stop(Stop::NotSent { .. })), "{text}");
    }
    // `true` takes back nothing that the task says.
    assert!(task(HELD).submit(true).scope().holds_back());
    assert!(!task("Fill in my name.").submit(true).scope().holds_back());
}

/// The model goes on naming what the form holds already: nothing is left to do, and no page more is sent.
#[test]
fn a_full_form_waits_for_nothing() {
    let page = |name: &str, phone: &str| format!("- Page URL: {PAGE}\n```yaml\n- heading \"Claim\" [level=1] [ref=n1]\n- textbox \"First name\" [ref=n2]{name}\n- textbox \"Phone\" [ref=n3]{phone}\n- button \"Submit claim\" [ref=n4]\n```");
    // As it was typed, as the page writes it, and as the page cut it off.
    for phone in [": \"+14805550118\"", ": (480) 555-0118", ": \"480\""] {
        let mut held = task("Prepare this form with my details; I'll submit it myself.");
        assert!(matches!(step(&mut held, &page("", ""), &["name.given", "phone", "skip", "act"]), Step::Act(_)));
        let last = step(&mut held, &page(": Imani", phone), &["skip", "phone", "skip", "act"]);
        assert!(matches!(last, Step::Stop(Stop::NotSent { .. })), "{phone}: {last:?}");
        assert_eq!(held.sent(), 2);
    }
    // A field that is still empty is filled, and one the browser had trouble with is tried again.
    let mut held = task(HELD);
    assert!(matches!(step(&mut held, &page("", ""), &["name.given", "skip", "skip", "act"]), Step::Act(_)));
    assert!(matches!(step(&mut held, &page(": Imani", ""), &["skip", "phone", "skip", "act"]), Step::Act(_)));
    held.browser_errors(vec!["fill e2 $phone: Timeout".into()]);
    assert!(matches!(step(&mut held, &page(": Imani", ": \"48\""), &["skip", "phone", "skip", "act"]), Step::Act(_)));
    // A task that is to be sent goes on as before.
    let mut other = task("Fill in my name and submit the form.");
    assert!(matches!(step(&mut other, &page("", ""), &["name.given", "phone", "skip", "act"]), Step::Act(_)));
    assert!(matches!(step(&mut other, &page(": Imani", ": \"+14805550118\""), &["name.given", "phone", "skip", "act"]), Step::Act(_)));
}

/// The model presses before it has named every field: the button is held back, and the task goes on until
/// there is nothing left to type.
#[test]
fn a_field_left_for_the_next_page_is_still_filled() {
    let page = |name: &str, phone: &str| format!("- Page URL: {PAGE}\n```yaml\n- group \"Your details\" [ref=g1]:\n  - textbox \"First name\" [ref=n2]{name}\n  - textbox \"Phone\" [ref=n3]{phone}\n- group \"Emergency contact\" [ref=g2]:\n  - textbox \"First name\" [ref=n4]\n  - textbox \"Phone\" [ref=n5]\n- button \"Send\" [ref=n6]\n```");
    let mut held = task("Fill in the form with my contact details, but don't submit it.");
    let first = step(&mut held, &page("", ""), &["name.given", "skip", "name.given", "skip", "click", "act"]);
    assert!(matches!(&first, Step::Act(acts) if acts.calls.len() == 1 && acts.refused.len() == 2), "{first:?}");
    let second = step(&mut held, &page(": Imani", ""), &["skip", "phone", "skip", "phone", "click", "act"]);
    assert!(matches!(&second, Step::Act(acts) if acts.calls.len() == 1 && acts.refused.len() == 2), "{second:?}");
    // Now the person's part is full. The other one stays empty, and is no reason to ask again.
    let last = step(&mut held, &page(": Imani", ": \"+14805550118\""), &[]);
    assert!(matches!(last, Step::Stop(Stop::NotSent { .. })), "{last:?}");
    assert_eq!(held.sent(), 2);
    // Where the model passes the field over again, that is the end too.
    let mut held = task(HELD);
    assert!(matches!(step(&mut held, &page("", ""), &["name.given", "skip", "skip", "skip", "click", "act"]), Step::Act(_)));
    assert!(matches!(step(&mut held, &page(": Imani", ""), &["skip", "skip", "skip", "skip", "click", "act"]), Step::Stop(Stop::NotSent { .. })));
}

#[test]
fn where_nothing_was_filled_it_does_not_say_so() {
    let mut held = task(HELD);
    let stop = step(&mut held, &page(""), &["skip", "click", "act"]);
    assert!(matches!(&stop, Step::Stop(Stop::Stuck { refused }) if refused.len() == 1), "{stop:?}");
}

#[test]
fn any_other_task_is_sent_as_before() {
    let mut other = task("Fill in my name and submit the form.");
    assert!(presses(&step(&mut other, &page(""), &["name.given", "click", "act"])));
    let done = "- Page URL: https://portal.example/done\n```yaml\n- heading \"Thank you\" [level=1] [ref=n1]\n- button \"Back\" [ref=n2]\n```";
    assert_eq!(step(&mut other, done, &["skip", "done"]), Step::Stop(Stop::Done));
}

/// A box that is ticked is not clicked again, which would take the tick out: with nothing else to do, the
/// task is over, and no page more is sent.
#[test]
fn a_ticked_box_is_left_alone() {
    let page = |ticked: &str| format!("- Page URL: {PAGE}\n```yaml\n- textbox \"First name\" [ref=n2]: Imani\n- checkbox \"I agree to the terms\"{ticked} [ref=n3]\n- button \"Send\" [ref=n4]\n```");
    let labels = ["skip", "check", "skip", "act"];
    let mut other = task("Fill in this form.");
    let clicks = |step: &Step| matches!(step, Step::Act(acts) if acts.calls.len() == 1);
    assert!(clicks(&step(&mut other, &page(""), &labels)));
    assert!(matches!(step(&mut other, &page(" [checked]"), &labels), Step::Stop(Stop::Stuck { refused }) if refused.is_empty()));
    assert_eq!(other.sent(), 2);
    // What else the step has to do is done.
    let mut other = task("Fill in this form.");
    assert!(clicks(&step(&mut other, &page(" [checked]"), &["skip", "check", "click", "act"])));
}

/// The headings over a field are read whole on the device, from the page's text and in the browser.
/// The page the model is given is the form cut out of it, as before, and none of the rest is in it.
#[test]
fn what_tells_whose_a_field_is_goes_nowhere() {
    log::set_logger(&Lines).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let far = "- paragraph [ref=p]: Please read this first.\n".repeat(14);
    let page = format!("- Page URL: {PAGE}\n```yaml\n- heading \"Quillfeather emergency contact\" [level=2] [ref=n1]\n{far}- textbox \"First name\" [ref=n2]\n- textbox \"Phone\" [ref=n3]\n- button \"Send\" [ref=n4]\n```");
    let words = ["Quillfeather", "Marrowbone", "Thistlewick", "emergency contact"];
    let titles = serde_json::json!([{"at": 4, "text": "Marrowbone spouse", "rank": 7.2, "holds": null, "open": true, "heading": false, "seen": true, "told": false}]);
    let mut task = task("Fill in this form.");
    let Next::Send(seen) = task.read(&ClientModel::from_bytes(&model_bytes()).unwrap(), &page).unwrap() else { panic!() };
    for word in words {
        assert!(!seen.reading.prompt.text.contains(word), "{word} is in what is sent");
    }
    let answer = seen.reading.answer_for(&["name.given", "phone", "click", "act"], seen.vault());
    let looks = seen.reading.page.controls().map(|control| (control.id.clone(), look(&control.role, &titles).replace(r#""label":"""#, r#""label":"Thistlewick""#))).collect();
    let step = task.finish(seen, Some(answer), &mut AtTheirWord(looks));
    let Step::Stop(Stop::Stuck { refused }) = &step else { panic!("{step:?}") };
    assert_eq!(refused.iter().map(|(_, why)| *why).collect::<Vec<_>>(), [Refusal::SomebodyElses, Refusal::SomebodyElses, Refusal::NothingFilled]);
    let mut ours = vec![format!("{step:?}"), step.json().to_string(), format!("{:?}", task.notes()), format!("{:?}", task.in_the_way())];
    ours.extend(LINES.lock().unwrap().iter().cloned());
    for word in words {
        assert!(ours.iter().all(|line| !line.contains(word)), "{word}: {ours:?}");
    }
}
