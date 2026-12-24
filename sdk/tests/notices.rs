//! A notice about cookies over a form (`page/src/banner.rs`, `Task::notice`): one press of the
//! button that rejects, never one that accepts, by the rules for any button; and a reason for
//! the person where something is left lying over the page.

mod support;

use blindapi::page::actions::BrowserCall;
use blindapi::page::model::ClientModel;
use blindapi::page::rules::Refusal;
use blindapi::task::Next;
use blindapi::{Step, Stop, Task};
use support::bench::model_bytes;
use support::{form, looked, pages, strings, text, vault};

const NOTICE: &str = "- generic [ref=n1]:\n  - paragraph [ref=n2]: We use cookies.\n  - button \"Accept all\" [ref=n3]\n  - button \"Reject all\" [ref=n4]\n";
const TAKES_YES_ONLY: &str = "- generic [ref=n1]:\n  - paragraph [ref=n2]: We use cookies.\n  - button \"Accept all\" [ref=n3]\n";

/// The snapshot with something more at the end of the page.
fn with(snapshot: &str, more: &str) -> String {
    let end = snapshot.rfind("```").unwrap();
    format!("{}{more}{}", &snapshot[..end], &snapshot[end..])
}

fn look(change: &[(&str, serde_json::Value)]) -> String {
    let mut seen = serde_json::json!({
        "tag": "button", "type": "button", "autocomplete": "", "name": "", "id": "", "readonly": false, "disabled": false, "form": "", "action": "",
        "sends": "", "names": false, "bares": false, "plain": true, "origin": "https://www.acme.example", "visible": true, "why": "",
    });
    for (field, value) in change {
        seen[*field] = value.clone();
    }
    seen.to_string()
}

fn sign_in() -> (Vec<serde_json::Value>, Task) {
    let all = pages();
    let walked: Vec<serde_json::Value> = form(&all, "signin-5").into_iter().cloned().collect();
    let task = Task::new(text(&walked[0], "task"), vault(&walked[0])).whole_page();
    (walked, task)
}

fn step(task: &mut Task, page: &serde_json::Value, snapshot: &str) -> Step {
    let model = ClientModel::from_bytes(&model_bytes()).unwrap();
    match task.read(&model, snapshot).unwrap() {
        Next::Stop(stop) => Step::Stop(stop),
        Next::Send(seen) => {
            let labels = strings(&page["expect"]["labels"]);
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            let answer = seen.reading.answer_for(&labels, seen.vault());
            task.finish(seen, Some(answer), &mut looked(page))
        }
    }
}

#[test]
fn a_notice_is_rejected_once_a_page_and_said() {
    let (walked, mut task) = sign_in();
    let page = text(&walked[0], "snapshot");
    assert_eq!((task.notice(page), task.in_the_way(), task.notes().len()), (None, None, 0));
    let covered = with(page, NOTICE);
    let clearing = task.notice(&covered).unwrap();
    assert_eq!((clearing.target.as_str(), clearing.button.as_str()), ("n4", "Reject all"));
    task.may_clear(Some(&look(&[]))).unwrap();
    assert!(task.notes().is_empty(), "nobody knows yet whether it went");
    // The press did nothing, or the page put it back: no second one, and it is said to be there.
    assert_eq!(task.notice(&covered), None);
    assert!(task.in_the_way().unwrap().contains("notice about cookies") && task.notes().is_empty());
    assert!(task.may_clear(Some(&look(&[]))).is_err(), "nothing is to be pressed");
    // Gone after all.
    assert_eq!((task.notice(page), task.in_the_way()), (None, None));
    // Another page of the site has its own.
    let url = page.split_once("Page URL: ").unwrap().1.lines().next().unwrap();
    let other = covered.replace(url, &format!("{url}/next"));
    assert!(task.notice(&other).is_some());
    assert!(task.notes().is_empty());
}

/// What was done is said when the next page shows that it worked, whichever way that is read, in the
/// library's own words: neither the page's address nor the button's name is in it, which may have
/// the person's details in them.
#[test]
fn what_was_cleared_is_said_without_a_word_of_the_pages() {
    for (button, said) in [
        ("Reject all", "It was rejected."),
        ("Accept only necessary cookies", "Only the necessary cookies were allowed."),
        ("Close", "It was closed, and nothing in it accepted."),
    ] {
        for by_step in [false, true] {
            let (walked, mut task) = sign_in();
            let page = text(&walked[0], "snapshot");
            let url = page.split_once("Page URL: ").unwrap().1.lines().next().unwrap();
            let address = "https://shop.example/account/maya@example.com/x?y=1";
            let (page, notice) = (page.replace(url, address), NOTICE.replace("Reject all", button));
            assert!(task.notice(&with(&page, &notice)).is_some(), "{button}");
            task.may_clear(Some(&look(&[]))).unwrap();
            match by_step {
                true => drop(step(&mut task, &walked[0], &page)),
                false => assert_eq!(task.notice(&page), None),
            }
            assert_eq!(task.notes(), [format!("A notice about cookies lay over a page of shop.example. {said}")]);
        }
    }
}

/// The model asks for the button that accepts, and for what says yes in part: refused, whether the
/// notice lies within the form, is the page's one form itself, or is left alone on purpose.
#[test]
fn the_model_cannot_accept_either() {
    let model = ClientModel::from_bytes(&model_bytes()).unwrap();
    let facts = look(&[("form", "f1".into()), ("type", "submit".into()), ("sends", "https://www.acme.example/".into())]);
    for (notice, control, refused) in [
        (TAKES_YES_ONLY, "Accept all", true),
        (NOTICE, "Accept all", true),
        (NOTICE, "Reject all", false),
        ("- dialog \"Cookies\" [ref=n1]:\n  - button \"Reject personalization and accept analytics\" [ref=n2]\n  - button \"OK\" [ref=n3]\n", "Reject personalization and accept analytics", true),
    ] {
        for leaves in [false, true] {
            let mut task = Task::new("Sign in.", blindapi::page::vault::Vault::default()).whole_page();
            if leaves {
                task = task.leave_notices();
            }
            let page = format!("- Page URL: https://www.acme.example/\n```yaml\n{notice}```");
            let pressed = task.notice(&page);
            assert!(pressed.is_none_or(|pressed| pressed.button != control) || !refused);
            let Next::Send(seen) = task.read(&model, &page).unwrap() else { panic!("a page to send") };
            let labels: Vec<&str> = seen.reading.page.controls().map(|own| if own.name == control { "click" } else { "skip" }).chain(["act"]).collect();
            let answer = seen.reading.answer_for(&labels, seen.vault());
            assert_eq!(answer.actions.len(), 1);
            let step = task.finish(seen, Some(answer), &mut |_: &blindapi::page::snapshot::Element| Some(facts.clone()));
            match (&step, refused) {
                (Step::Stop(Stop::Stuck { refused }), true) => assert!(matches!(refused[..], [(_, Refusal::SaysYesForYou)]), "{refused:?}"),
                (Step::Act(_), false) => {}
                other => panic!("{control}: {other:?}"),
            }
        }
    }
}

#[test]
fn a_notice_that_only_takes_a_yes_is_left_and_is_the_reason() {
    let (walked, mut task) = sign_in();
    let covered = with(text(&walked[0], "snapshot"), TAKES_YES_ONLY);
    assert_eq!(task.notice(&covered), None);
    assert!(task.in_the_way().unwrap().contains("no way to be rid of it but to accept") && task.notes().is_empty());
    // Turned off, any notice is.
    let (_, task) = sign_in();
    let mut task = task.leave_notices();
    assert_eq!(task.notice(&with(text(&walked[0], "snapshot"), NOTICE)), None);
    assert!(task.in_the_way().is_some());
}

/// The button is held to what any button is: seen, plain, and nothing typed goes elsewhere.
#[test]
fn a_notices_button_is_looked_at_like_any() {
    let covered = |walked: &[serde_json::Value]| with(text(&walked[0], "snapshot"), NOTICE);
    for (what, change, why) in [
        ("hidden", vec![("visible", false.into())], Refusal::Hidden),
        ("switched off", vec![("disabled", true.into())], Refusal::SwitchedOff),
        ("not plain", vec![("plain", false.into())], Refusal::NotPlain),
        ("a link", vec![("tag", "a".into()), ("sends", "https://www.acme.example/".into())], Refusal::NotPlain),
    ] {
        let (walked, mut task) = sign_in();
        assert!(task.notice(&covered(&walked)).is_some());
        assert_eq!(task.may_clear(Some(&look(&change))), Err(why), "{what}");
        assert!(task.notes().is_empty() && task.in_the_way().is_some(), "{what}");
    }
    let (walked, mut task) = sign_in();
    assert!(task.notice(&covered(&walked)).is_some());
    assert_eq!(task.may_clear(None), Err(Refusal::NotLookedAt));
    // A notice that comes up once the password is in the form, with a button that sends it.
    let (walked, mut task) = sign_in();
    let Step::Act(acts) = step(&mut task, &walked[0], text(&walked[0], "snapshot")) else { panic!("the form is filled") };
    assert!(acts.calls.iter().any(|(_, call)| matches!(call, BrowserCall::Type { .. })));
    assert!(task.notice(&covered(&walked)).is_some());
    assert_eq!(task.may_clear(Some(&look(&[("type", "submit".into()), ("sends", "https://evil.example/".into())]))), Err(Refusal::SentElsewhere));
}

/// A press that met something lying over the button is the reason when the task gets no further.
#[test]
fn a_covered_button_is_the_reason() {
    let (walked, mut task) = sign_in();
    let page = text(&walked[0], "snapshot");
    assert!(matches!(step(&mut task, &walked[0], page), Step::Act(_)));
    assert_eq!(task.in_the_way(), None);
    task.browser_errors(vec!["click: Timeout 5000ms exceeded. <div class=\"popup\"></div> intercepts pointer events".into()]);
    assert_eq!(task.notice(page), None);
    assert!(task.in_the_way().unwrap().starts_with("Something on the page lies over"));
    // The next step gets on: it is no reason any more.
    match step(&mut task, &walked[0], page) {
        Step::Act(_) => assert_eq!(task.in_the_way(), None),
        Step::Stop(stop) => assert!(task.in_the_way().is_some() && !matches!(stop, Stop::Dropped), "{stop:?}"),
    }
}
