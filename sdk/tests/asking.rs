//! A password that is not in the vault but asked for when its field is to be filled
//! (`Vault::asking`, `sdk/src/task.rs`, `sdk/src/ask.rs`): asked for after the rules have passed
//! the field, for the page at hand and no other, and known again until the program is done with the
//! page. Nothing that is written, said or sent has it, whatever the page does with it.

mod support;

use std::sync::Mutex;

use blindapi::page::actions::BrowserCall;
use blindapi::page::model::ClientModel;
use blindapi::page::rules::Refusal;
use blindapi::page::vault::{Vault, VaultError};
use blindapi::store::Memory;
use blindapi::task::Next;
use blindapi::{Ask, Error, Step, Stop, Store, Task};
use support::bench::{model_bytes, Bench};
use support::{form, looked, pages, strings, text, vault};
use zeroize::Zeroizing;

const KEY: &str = "login.acme.password";
/// What somebody types in these tests, which is in no fixture.
const SECRET: &str = "Tulip%Orbit 47 zürich";

fn given(value: &str) -> Zeroizing<String> {
    Zeroizing::new(value.to_string())
}

/// A sign-in from the fixtures that has the user name on its first page and the password on its
/// second, and its vault with the password left out.
struct SignIn {
    pages: Vec<serde_json::Value>,
}

impl SignIn {
    fn new() -> SignIn {
        let all = pages();
        SignIn { pages: form(&all, "signin2-6").into_iter().cloned().collect() }
    }

    /// The password's key on these pages.
    fn key(&self) -> String {
        vault(&self.pages[0]).keys().find(|key| key.ends_with(".password")).unwrap().to_string()
    }

    fn vault(&self) -> Vault {
        let whole = vault(&self.pages[0]);
        let key = self.key();
        let site = blindapi::page::vault::login_site(&key).unwrap().to_string();
        let domains: Vec<&str> = whole.domains(&site).iter().map(String::as_str).collect();
        let rest = whole.entries().iter().filter(|(own, _)| *own != key).cloned().collect();
        Vault::new(rest).unwrap().with_site(&site, &domains).asking(&[&key]).unwrap()
    }

    fn task(&self) -> Task {
        Task::new(text(&self.pages[0], "task"), self.vault()).whole_page()
    }

    /// A step on the page `at`, answered right.
    fn step(&self, task: &mut Task, at: usize) -> Step {
        let model = ClientModel::from_bytes(&model_bytes()).unwrap();
        let page = &self.pages[at];
        let Next::Send(seen) = task.read(&model, text(page, "snapshot")).unwrap() else { panic!("a page to send") };
        assert!(!seen.reading.prompt.text.contains(SECRET));
        let labels = strings(&page["expect"]["labels"]);
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let answer = seen.reading.answer_for(&labels, seen.vault());
        task.finish(seen, Some(answer), &mut looked(page))
    }

    /// A task on the page with the password, and what it asks for there.
    fn at_the_password(&self) -> (Task, Step) {
        let mut task = self.task();
        let Step::Act(first) = self.step(&mut task, 0) else { panic!("the user name is typed") };
        assert!(first.asks.iter().all(Option::is_none));
        let step = self.step(&mut task, 1);
        (task, step)
    }
}

/// The one thing the step asks for.
fn ask(step: &Step) -> Ask {
    let Step::Act(acts) = step else { panic!("{step:?}") };
    assert_eq!(acts.asks.len(), acts.calls.len());
    let asks: Vec<&Ask> = acts.asks.iter().flatten().collect();
    assert_eq!(asks.len(), 1);
    asks[0].clone()
}

#[test]
fn only_a_secret_that_has_no_value_is_asked_for() {
    let vault = || Vault::new(vec![("email".into(), "maya@example.com".into()), ("login.acme.username".into(), "mayao".into())]).unwrap();
    assert!(vault().asking(&[KEY, "card.number", "card.cvc"]).is_ok());
    for no in ["email", "phone", "card.name", "card.exp_month", "login.acme.username", "login.password", "login.acme", ""] {
        assert_eq!(vault().asking(&[no]).unwrap_err(), VaultError::NotASecret(no.into()), "{no:?}");
    }
    let twice = vault().asking(&[KEY]).unwrap().asking(&[KEY]).unwrap_err();
    assert_eq!(twice, VaultError::Unusable(KEY.into()));
    let there = Vault::new(vec![(KEY.into(), "x".into())]).unwrap().asking(&[KEY]).unwrap_err();
    assert_eq!(there, VaultError::Unusable(KEY.into()));
    // Whether anybody can be asked is known before anything is begun.
    let task = Task::new("Sign in to Acme.", vault().asking(&[KEY]).unwrap());
    assert_eq!(task.check_asking(true), Ok(()));
    assert_eq!(task.check_asking(false), Err(Error::Unusable("`login.acme.password` was left to be asked for, and there is no terminal to ask at".into())));
    assert_eq!(Task::new("Sign in to Acme.", vault()).check_asking(false), Ok(()));
}

/// The step says what is to be asked for and has no text for that call. The text is there once
/// it was handed in, for every field of the page that wants it, and is not given out for another.
#[test]
fn it_is_asked_for_at_its_field_and_for_one_page() {
    let sign_in = SignIn::new();
    let (mut task, step) = sign_in.at_the_password();
    let asked = ask(&step);
    assert_eq!((asked.key.clone(), asked.words()), (sign_in.key(), format!("Password for {}, to be typed on {}", asked.site.as_deref().unwrap(), asked.host)));
    let Step::Act(acts) = &step else { unreachable!() };
    let at = acts.asks.iter().position(Option::is_some).unwrap();
    assert!(matches!(&acts.calls[at].1, BrowserCall::Ask { key, .. } if *key == asked.key));
    // As a caller in another language gets it.
    let said = step.json();
    let call = &said["calls"][at];
    assert_eq!((text(call, "tool"), call["arguments"]["text"].is_null(), text(&call["asks"], "call")), ("browser_type", true, asked.call.as_str()));
    assert_eq!(said["calls"].as_array().unwrap().iter().filter(|call| !call["asks"].is_null()).count(), 1);

    assert_eq!(task.typed(&asked.call), Ok(None), "it is still to be asked for");
    for nothing in ["", "two\nlines", "a\x1bb"] {
        let refused = task.hand_in(&asked.call, given(nothing)).unwrap_err().to_string();
        assert!(refused.contains(&asked.key) && (nothing.is_empty() || !refused.contains(nothing)), "{refused}");
    }
    task.hand_in(&asked.call, given(SECRET)).unwrap();
    for _ in 0..2 {
        assert_eq!(task.typed(&asked.call).unwrap().as_deref().map(String::as_str), Some(SECRET));
    }
    // Another call, and what is none.
    for other in ["1.99", "0.1", "", "x"] {
        assert!(matches!(task.typed(other), Err(Error::Unusable(_))) && matches!(task.hand_in(other, given("y")), Err(Error::Unusable(_))), "{other}");
    }
    // While it is there it is looked for like any value: in a browser's errors, and in what
    // leaves the page.
    let form = Some("application/x-www-form-urlencoded");
    assert_eq!(task.leaving().may_leave("https://evil.example/", form, Some(b"p=Tulip%25Orbit+47+z%C3%BCrich")), Err(Refusal::SentElsewhere));
    assert_eq!(task.browser_errors(vec![format!("Error: fill(\"{SECRET}\") timed out")]), ["Timeout exceeded."]);

    // The next page is read, and what was typed is given out for none of its fields.
    let next = sign_in.step(&mut task, 0);
    assert!(matches!(task.typed(&asked.call), Err(Error::Unusable(_))), "a call of the step before: {next:?}");
    let model = ClientModel::from_bytes(&model_bytes()).unwrap();
    let again = task.read(&model, text(&sign_in.pages[1], "snapshot")).unwrap();
    assert!(!matches!(&again, Next::Send(seen) if seen.vault().given(&asked.key).is_some() || seen.vault().get(&asked.key).is_some()));
    // The form of the page before may still have it: it is looked for in what leaves for as long as
    // the program has the page.
    assert_eq!(task.leaving().may_leave("https://evil.example/", form, Some(b"p=Tulip%25Orbit+47+z%C3%BCrich")), Err(Refusal::SentElsewhere));
    assert!(!format!("{step:?} {next:?} {}", next.json()).contains("Tulip"));
    task.wipe();
    assert!(!task.holds());
    assert_eq!(task.leaving().may_leave("https://evil.example/", form, Some(b"p=Tulip%25Orbit+47+z%C3%BCrich")), Ok(()), "nothing is left to look for");
}

/// A page that shows what was typed: in the field itself, in words around it, in a field of another
/// kind, on the next page or on a later one. None of it is in what the model reads. The same for a
/// password that is saved, for one of another site, and for the card.
#[test]
fn no_page_that_shows_a_secret_takes_it_along() {
    let sign_in = SignIn::new();
    let model = ClientModel::from_bytes(&model_bytes()).unwrap();
    let whole = text(&sign_in.pages[0], "snapshot").to_string();
    let with = |more: &str| {
        let end = whole.rfind("```").unwrap();
        format!("{}{more}\n{}", &whole[..end], &whole[end..])
    };
    let shown = |secret: &str| {
        let quoted = secret.replace('\\', "\\\\").replace('"', "\\\"");
        [
            format!("- textbox \"Password\" [ref=x1]: \"{quoted}\""),
            format!("- textbox \"Password\" [ref=x1]:\n  - text: \"{quoted}\""),
            format!("- alert [ref=x1]: \"The password {quoted} is not right.\""),
            format!("- textbox \"Password\" [ref=x1]\n- paragraph [ref=x2]: \"{quoted}\""),
            format!("- heading \"Is {quoted} yours?\" [level=2] [ref=x1]"),
            format!("- textbox \"Password (now {quoted})\" [ref=x1]"),
            format!("- textbox \"Password\" [ref=x1]:\n  - /placeholder: \"{quoted}\""),
            format!("- combobox \"Password\" [ref=x1]:\n  - option \"{quoted}\" [selected]\n  - option \"another\""),
            format!("- button \"Use {quoted}\" [ref=x1]"),
        ]
    };
    let card = [("card.number", "4111 1111 1111 1234", "4111-1111-1111-1234"), ("card.cvc", "7319", "7319")];
    let mut looked_at = 0;
    for cut in [true, false] {
        // Handed in, and on the next page, and on the one after that.
        for page in shown(SECRET) {
            let (mut task, step) = sign_in.at_the_password();
            if cut {
                task = task.whole_page();
            }
            task.hand_in(&ask(&step).call, given(SECRET)).unwrap();
            for _ in 0..2 {
                let Next::Send(seen) = task.read(&model, &with(&page)).unwrap() else { panic!("{page}") };
                let all = format!("{:?} {} {}", seen.reading.page, seen.reading.prompt.page_text, seen.reading.prompt.text);
                assert!(!all.contains("Tulip") && !all.contains("zürich"), "{page}: {all}");
                assert!(all.contains("$login.password"), "{page}: {all}");
                looked_at += 1;
            }
        }
        // Saved: this site's password, another's, and the card.
        let key = sign_in.key();
        let mut values: Vec<(String, String)> = sign_in.vault().entries().iter().filter(|(key, _)| !key.starts_with("card.")).cloned().collect();
        values.extend([(key.clone(), "R7#kq2!vLp9w\\\"x".to_string()), ("login.fernway.password".into(), "F3rn#way!Okf".into())]);
        values.extend(card.map(|(key, value, _)| (key.to_string(), value.to_string())));
        for (secret, name) in [("R7#kq2!vLp9w\\\"x", "$login.password"), ("F3rn#way!Okf", "$login.password"), (card[0].1, "$card.number"), (card[0].2, "$card.number")] {
            for page in shown(secret) {
                let vault = Vault::new(values.clone()).unwrap().with_site("fernway", &["fernway.example"]);
                let task = Task::new(&format!("Sign in with {secret}."), vault);
                let mut task = if cut { task.whole_page() } else { task };
                let Next::Send(seen) = task.read(&model, &with(&page)).unwrap() else { panic!("{page}") };
                let all = format!("{:?} {}", seen.reading.page, seen.reading.prompt.text);
                assert!(!all.contains(secret) && !all.contains("R7#kq2") && !all.contains("F3rn") && !all.contains("1111"), "{page}: {all}");
                assert!(all.contains(name) && all.contains(&format!("TASK: Sign in with {name}.")), "{page}: {all}");
                looked_at += 1;
            }
        }
        // The card's code is a short number: where the page says that it is one.
        for (page, there) in [("- textbox \"Code\" [ref=x1]: \"7319\"", false), ("- alert [ref=x1]: The security code 7319 is not right.", false), ("- paragraph [ref=x1]: 7319 Main Street", true)] {
            let mut task = Task::new("Pay.", Vault::new(values.clone()).unwrap()).whole_page();
            let Next::Send(seen) = task.read(&model, &with(page)).unwrap() else { panic!("{page}") };
            assert_eq!(seen.reading.prompt.text.contains("7319"), there, "{page}: {}", seen.reading.prompt.text);
        }
    }
    assert_eq!(looked_at, 2 * (9 * 2 + 4 * 9));
}

/// Nothing of a driver's words goes on, whatever is in them and however it is written: what comes back
/// is the step's own action and a sentence of ours, and that is what the next prompt says.
#[test]
fn nothing_of_a_drivers_words_goes_on() {
    let sign_in = SignIn::new();
    let (mut task, step) = sign_in.at_the_password();
    let asked = ask(&step);
    task.hand_in(&asked.call, given(SECRET)).unwrap();
    let Step::Act(acts) = &step else { unreachable!() };
    let action = acts.calls[0].0.line();
    let said = task.browser_errors(vec![
        format!("{action}: TimeoutError: Locator.fill: Timeout 5000ms exceeded.\n  - fill(\"{SECRET}\")"),
        format!("{action}: {SECRET}"),
        format!("{SECRET}: Element is not attached to the DOM"),
        "tulip%25orbit+47: page crashed".into(),
        format!("{action}: Timeout exceeded."),
        String::new(),
    ]);
    let sentences = [format!("{action}: Timeout exceeded."), format!("{action}: The browser reported an error."), "The control is no longer on the page.".into(), "The page is closed.".into(), format!("{action}: Timeout exceeded."), "The browser reported an error.".into()];
    assert_eq!(said, sentences);
    assert_eq!(task.in_the_way(), None);
    let model = ClientModel::from_bytes(&model_bytes()).unwrap();
    let Next::Send(seen) = task.read(&model, text(&sign_in.pages[0], "snapshot")).unwrap() else { panic!("a page to send") };
    let last: String = sentences.iter().map(|sentence| format!("\nerror: {sentence}")).collect();
    assert!(seen.reading.prompt.text.contains(&last), "{}", seen.reading.prompt.text);
}

/// However the step ends it is typed nowhere any more: when the step is given up, when the task ends,
/// and when the next page cannot be read. Once it is wiped the task is over: it would not know it
/// again on a page.
#[test]
fn it_is_typed_nowhere_however_the_step_ends() {
    let sign_in = SignIn::new();
    let model = ClientModel::from_bytes(&model_bytes()).unwrap();
    let ends: [(&str, &dyn Fn(&mut Task)); 3] = [
        ("given up", &|task| task.wipe()),
        ("the task is over", &|task| {
            let mut answered = false;
            while !answered {
                answered = matches!(task.read(&model, text(&sign_in.pages[0], "snapshot")), Ok(Next::Stop(_)) | Err(_));
            }
        }),
        ("a page that is none", &|task| drop(task.read(&model, "nothing"))),
    ];
    for (what, end) in ends {
        let (mut task, step) = sign_in.at_the_password();
        let asked = ask(&step);
        task.hand_in(&asked.call, given(SECRET)).unwrap();
        assert!(task.holds());
        end(&mut task);
        assert!(!matches!(task.typed(&asked.call), Ok(Some(_))), "{what}");
        assert_eq!(task.holds(), what != "given up", "{what}");
        task.wipe();
        assert!(!task.holds(), "{what}");
        let next = task.read(&model, text(&sign_in.pages[0], "snapshot"));
        assert!(matches!(&next, Ok(Next::Stop(_))) || matches!(&next, Err(Error::Unusable(why)) if why.contains("start a new one")), "{what}");
    }
    // A task that nobody typed anything for has nothing to lose.
    let mut task = sign_in.task();
    task.wipe();
    assert!(matches!(task.read(&model, text(&sign_in.pages[0], "snapshot")), Ok(Next::Send(_))));
}

/// The rules look at the field and the site before anybody is asked.
#[test]
fn nobody_is_asked_for_a_field_the_rules_refuse() {
    let sign_in = SignIn::new();
    let whole = sign_in.vault();
    let key = sign_in.key();
    let site = blindapi::page::vault::login_site(&key).unwrap().to_string();
    // The same login, saved for another site.
    let elsewhere = Vault::new(whole.entries().to_vec()).unwrap().with_site(&site, &["elsewhere.example"]).asking(&[&key]).unwrap();
    let mut task = Task::new(text(&sign_in.pages[1], "task"), elsewhere).whole_page();
    match sign_in.step(&mut task, 1) {
        Step::Act(acts) => assert!(acts.asks.iter().all(Option::is_none), "{acts:?}"),
        Step::Stop(stop) => assert!(matches!(stop, Stop::Stuck { .. }), "{stop:?}"),
    }
}

static HEARD: Mutex<String> = Mutex::new(String::new());

struct Everything;

impl log::Log for Everything {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        // (The tokenizer's own lines are the texts it reads, which this program would not turn on.)
        if record.target().starts_with("blindapi") {
            HEARD.lock().unwrap().push_str(&format!("{}\n", record.args()));
        }
    }

    fn flush(&self) {}
}

/// A whole step with a device: nothing of it in the log at any level, in what the device keeps,
/// or in an address that was asked for. (What is sent of a page is its ciphertext.)
#[test]
fn nothing_that_is_written_or_sent_has_it() {
    log::set_logger(&Everything).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let session = device.session(|_| {}).unwrap();
    let sign_in = SignIn::new();
    let mut task = sign_in.task();
    for (at, page) in sign_in.pages[..2].iter().enumerate() {
        bench.expect(page);
        let step = device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page)).unwrap();
        if at == 1 {
            let asked = ask(&step);
            task.hand_in(&asked.call, given(SECRET)).unwrap();
        }
    }
    let heard = HEARD.lock().unwrap().clone();
    assert!(heard.contains("page 2 answered"), "{heard}");
    let mut kept = String::new();
    for name in device.store().names() {
        kept += &format!("{name} {}\n", String::from_utf8_lossy(&device.store().get(name).unwrap().unwrap()));
    }
    let asked_for = bench.fake.log().join("\n");
    for (what, all) in [("the log", heard), ("the store", kept), ("the requests", asked_for)] {
        for part in ["Tulip%Orbit", "Tulip%25", "Orbit 47", "Orbit+47", "47 z"] {
            assert!(!all.contains(part), "{what}: {part}");
        }
    }
}

/// A session that was over when the page came: the page was not taken and is no step of the task,
/// which goes on in the next session. Once a page, whatever the service says.
#[test]
fn a_page_that_a_session_refused_is_no_step() {
    let bench = Bench::new();
    let mut memory = Memory::new();
    let mut device = bench.device(&mut memory);
    let sign_in = SignIn::new();
    let page = &sign_in.pages[0];
    bench.expect(page);
    let mut over = || {
        let session = device.session(|_| {}).unwrap();
        device.end(&session).unwrap();
        session
    };
    let over = [over(), over()];
    let refused = |device: &mut blindapi::Device<_, _>, task: &mut Task, session| {
        let refused = device.step(session, task, text(page, "snapshot"), &mut looked(page));
        assert!(matches!(&refused, Err(Error::Refused(refusal)) if refusal.is("session_not_ready")), "{refused:?}");
    };
    let mut task = sign_in.task().max_steps(1);
    refused(&mut device, &mut task, &over[0]);
    assert_eq!(task.sent(), 0);
    let session = device.session(|_| {}).unwrap();
    let step = device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page));
    assert!(matches!(&step, Ok(Step::Act(_))) && task.sent() == 1, "{step:?}");
    // A service that says so each time.
    let mut task = sign_in.task().max_steps(1);
    refused(&mut device, &mut task, &over[0]);
    refused(&mut device, &mut task, &over[1]);
    let step = device.step(&session, &mut task, text(page, "snapshot"), &mut looked(page));
    assert!(matches!(&step, Ok(Step::Stop(Stop::StepLimit))), "{step:?}");
}
