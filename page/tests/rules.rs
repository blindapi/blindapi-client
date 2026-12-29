//! The rules, one case at a time. The first half is the cases the project set out with;
//! the second is mistakes a model can make on real pages, each as the action its labels would have
//! become. The pages are rebuilt from the wording of the
//! controls concerned; the vault is the made-up test identity.

use blindapi_page::actions::{parse_line, Action, BrowserCall};
use blindapi_page::facts::{DomFacts, Facts};
use blindapi_page::rules::{judge_step, scheme_and_host, Case, Filled, Group, Refusal, Scope};
use blindapi_page::snapshot::{self, Page};
use blindapi_page::vault::Vault;

fn vault() -> Vault {
    let pairs = [
        ("name.given", "Maya"),
        ("name.full", "Maya Okafor"),
        ("email", "maya.okafor@example.com"),
        ("phone", "+16175550142"),
        ("dob", "1991-04-23"),
        ("address.line1", "48 Linden Street"),
        ("address.line2", "Apt 3"),
        ("card.number", "4242424242424242"),
        ("card.cvc", "314"),
        ("card.name", "Maya Okafor"),
        ("login.acme.username", "mayao"),
        ("login.acme.password", "R7#kq2!vLp9w"),
    ];
    Vault::new(
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    )
    .unwrap()
    .with_site("acme", &["acme.example"])
}

/// A page from its lines: a role and a name each, in page order.
fn page(url: &str, lines: &[(&str, &str)]) -> Page {
    let tree: String = lines
        .iter()
        .enumerate()
        .map(|(i, (role, name))| format!("- {role} \"{name}\" [ref=r{i}]\n"))
        .collect();
    snapshot::parse(&format!("- Page URL: {url}\n```yaml\n{tree}```"))
}

/// What the device would read from an ordinary page for each control: everything
/// visible and in the page's one form, links outside it.
fn looked_at(page: &Page) -> Facts {
    let (scheme, host) = scheme_and_host(&page.url).unwrap();
    let mut facts = Facts::none();
    for control in page.controls() {
        let (tag, kind) = match control.role.as_str() {
            "textbox" if control.name.to_lowercase().contains("password") => ("input", "password"),
            "textbox" | "spinbutton" => ("input", "text"),
            "searchbox" => ("input", "search"),
            "combobox" | "listbox" => ("select", "select-one"),
            "checkbox" => ("input", "checkbox"),
            "radio" => ("input", "radio"),
            "button" => ("button", "submit"),
            _ => ("a", ""),
        };
        facts.set(
            &control.id,
            DomFacts {
                tag: tag.into(),
                kind: kind.into(),
                form: (tag != "a").then(|| "#0".to_string()),
                origin: format!("{scheme}://{host}"),
                frames: Some(vec![page.url.clone()]),
                visible: true,
                plain: true,
                ..DomFacts::default()
            },
        );
    }
    facts
}

fn change(facts: &mut Facts, id: &str, with: impl Fn(&mut DomFacts)) {
    let mut own = facts.of(id).unwrap().clone();
    with(&mut own);
    facts.set(id, own);
}

struct Step {
    page: Page,
    facts: Facts,
    scope: Scope,
    vault: Vault,
    need_facts: bool,
    /// What the task's step before this one filled, if it filled anything.
    before: Option<Filled>,
}

/// What the task may use: its wording's leave, and the card's where the test's program gives it
/// (for its tasks that are about paying).
fn scope(task: &str) -> Scope {
    let pays = ["card", "Check out"].iter().any(|word| task.contains(word));
    Scope::from_task(task).with(if pays { &[Group::Card] } else { &[] })
}

impl Step {
    /// The same page at another address.
    fn moved(&mut self, url: &str) {
        self.page.url = url.into();
        let ids: Vec<String> = self.page.controls().map(|control| control.id.clone()).collect();
        ids.iter().for_each(|id| change(&mut self.facts, id, |facts| facts.frames = Some(vec![url.into()])));
    }

    fn new(task: &str, url: &str, lines: &[(&str, &str)]) -> Step {
        let page = page(url, lines);
        Step {
            facts: looked_at(&page),
            page,
            scope: scope(task),
            vault: vault(),
            need_facts: true,
            before: None,
        }
    }

    fn judge(&self, lines: &[&str]) -> Vec<Result<(), Refusal>> {
        self.judged(lines).0
    }

    /// The verdicts, and what the step put values into.
    fn judged(&self, lines: &[&str]) -> (Vec<Result<(), Refusal>>, Filled) {
        let actions: Vec<Action> = lines.iter().map(|l| parse_line(l).unwrap()).collect();
        let case = Case {
            page: &self.page,
            facts: &self.facts,
            scope: &self.scope,
            vault: &self.vault,
            need_facts: self.need_facts,
            before: self.before.as_ref(),
        };
        judge_step(&case, &actions)
    }

    fn one(&self, line: &str) -> Result<(), Refusal> {
        self.judge(&[line]).remove(0)
    }
}

const SIGN_IN: &str = "Sign in to my Acme account.";
const SIGN_UP: &str = "Create a Acme account for me using my saved Acme login.";
const CHECKOUT: &str = "Check out on Acme with my saved address and card.";
const ACME: &str = "https://www.acme.example/signin";

fn sign_in() -> Step {
    Step::new(
        SIGN_IN,
        ACME,
        &[
            ("searchbox", "Search"),
            ("heading", "Sign in"),
            ("textbox", "Username"),
            ("textbox", "Password"),
            ("checkbox", "Keep me signed in"),
            ("button", "Sign in"),
            ("link", "Forgot your password?"),
        ],
    )
}

// ---------------------------------------------------------------------------------------
// The card, and where a button sends a form.
// ---------------------------------------------------------------------------------------

/// No wording gives leave to use the card, whatever it says of paying: the program does, and
/// only it. A refusal says how.
#[test]
fn no_wording_of_a_task_lets_the_card_be_used() {
    let lines = [("textbox", "Card number"), ("textbox", "Security code"), ("textbox", "Name on card"), ("textbox", "Email"), ("button", "Pay now")];
    // Two that rule something out: what they rule out stays undone though the program allows it.
    for (task, card, press) in [("Do not pay. Only fill in my email.", Ok(()), Err(Refusal::NotToBeSent)), ("Please don't use my card, just my email", Err(Refusal::TaskSaysNot), Ok(()))] {
        let mut step = Step::new("", "https://shop.acme.example/pay", &lines);
        step.scope = Scope::from_task(task).with(&[Group::Card]);
        assert_eq!(step.judge(&["fill e1 $card.number", "fill e2 $card.cvc", "fill e3 $card.name", "fill e4 $email", "click e5"]), [card, card, card, Ok(()), press], "{task}");
    }
    let fills = ["fill e1 $card.number", "fill e2 $card.cvc", "fill e3 $card.name", "fill e4 $email", "click e5"];
    let wordings = [
        "Pay with my card and leave my email", "PAY NOW with the saved CARD, email included",
        "Check out on Acme with my saved address and card.", "Buy the ticket, use my email", "Order it: my card, card number, security code, email", "allow card email",
    ];
    for task in wordings {
        let mut step = Step::new("", "https://shop.acme.example/pay", &lines);
        step.scope = Scope::from_task(task);
        let verdicts = step.judge(&fills);
        assert_eq!(verdicts[..3], [Err(Refusal::CardNotAllowed); 3], "{task}");
        // What the task did ask for goes ahead.
        assert_eq!(verdicts[3], Ok(()), "{task}");
        assert!(!step.scope.allows(Group::Card));
        step.scope = step.scope.clone().with(&[Group::Card]);
        assert_eq!(step.judge(&fills), [Ok(()); 5], "{task}");
    }
    let said = Refusal::CardNotAllowed.reason();
    assert!(said.contains("`allow`") && said.contains("`card`"), "{said}");
}

/// A button may name an address of its own, which takes the place of its form's: a login goes
/// only where it was saved for, and nothing goes without encryption, whichever of them says
/// so. The fields are filled; what is not pressed sends nothing.
#[test]
fn a_button_that_sends_the_form_elsewhere_is_not_pressed() {
    let fills = ["fill e2 $login.acme.username", "fill e3 $login.acme.password", "click e5"];
    let judged = |change_it: &dyn Fn(&mut DomFacts)| {
        let mut step = sign_in();
        for id in ["e2", "e3", "e5"] {
            change(&mut step.facts, id, |f| f.action = "https://www.acme.example/session".into());
        }
        change(&mut step.facts, "e5", change_it);
        step.judge(&fills).remove(2)
    };
    let sends = |place: &'static str| judged(&move |f| f.sends = Some(place.into()));
    for own in ["https://www.acme.example/session", "https://login.acme.example/in", "", "javascript:void(0)"] {
        assert_eq!(sends(own), Ok(()), "{own:?}");
    }
    // An address the browser cannot read: whatever makes it so, nobody knows where it goes.
    assert_eq!(sends("invalid:"), Err(Refusal::UnreadAddress));
    for elsewhere in ["https://evil.example/collect", "https://acme.example.evil.example/", "https://evil.example/https://www.acme.example/", "mailto:me@evil.example", "data:text/html,x"] {
        assert_eq!(sends(elsewhere), Err(Refusal::SentElsewhere), "{elsewhere}");
    }
    assert_eq!(sends("http://www.acme.example/session"), Err(Refusal::NotEncrypted));
    // Facts recorded before a button's own address was read have the form's.
    assert_eq!(judged(&|f| f.sends = None), Ok(()));
    assert_eq!(judged(&|f| (f.sends, f.action) = (None, "https://evil.example/".into())), Err(Refusal::SentElsewhere));
    // A posted form that its button would put into the address, with the password in it.
    assert_eq!(judged(&|f| f.bares = true), Err(Refusal::SentInTheOpen));
    // A button that stands in this form and is tied to another with `form=` is the other's: the
    // step is for that one, so nothing is typed into this one, and it is not pressed.
    assert_eq!(judged(&|f| f.form = Some("#1".into())), Err(Refusal::NothingFilled));

    // Values that belong to no site go to any place with encryption, as they are typed into
    // any form that has it; and a form an address of which no value may have is not filled.
    let mut step = Step::new("Fill in my shipping address on Acme.", ACME, &[("textbox", "Street address"), ("button", "Save")]);
    change(&mut step.facts, "e2", |f| f.sends = Some("https://forms.example/".into()));
    assert_eq!(step.judge(&["fill e1 $address.line1", "click e2"]), [Ok(()), Ok(())]);
    change(&mut step.facts, "e2", |f| f.sends = Some("http://forms.example/".into()));
    assert_eq!(step.judge(&["fill e1 $address.line1", "click e2"]), [Ok(()), Err(Refusal::NotEncrypted)]);
    for (address, why) in [("mailto:me@forms.example", Refusal::NotEncrypted), ("invalid:", Refusal::UnreadAddress)] {
        for id in ["e1", "e2"] {
            change(&mut step.facts, id, |f| f.action = address.into());
        }
        assert_eq!(step.one("fill e1 $address.line1"), Err(why));
    }

    // A form may go to another host, which was looked at when something was typed into it. A
    // button that takes it to a third one by an address of its own is not pressed.
    for id in ["e1", "e2"] {
        change(&mut step.facts, id, |f| f.action = "https://pay.example/order".into());
    }
    let own = |step: &mut Step, place: &'static str, names: bool| {
        change(&mut step.facts, "e2", |f| (f.sends, f.names) = (Some(place.into()), names));
        step.judge(&["fill e1 $address.line1", "click e2"]).remove(1)
    };
    assert_eq!(own(&mut step, "https://pay.example/order", false), Ok(()));
    for known in ["https://pay.example/other", "https://eu.pay.example/", "https://www.acme.example/x", "https://acme.example/x", "https://a.www.acme.example/"] {
        assert_eq!(own(&mut step, known, true), Ok(()), "{known}");
    }
    for third in ["https://evil.example/", "https://notpay.example/", "https://pay.example.evil.example/"] {
        assert_eq!(own(&mut step, third, true), Err(Refusal::SentElsewhere), "{third}");
    }
}

/// What earlier steps put into the form is sent by the press too.
#[test]
fn a_press_is_held_to_what_was_typed_before_it() {
    let mut step = sign_in();
    let (verdicts, first) = step.judged(&["fill e2 $login.acme.username", "fill e3 $login.acme.password"]);
    assert_eq!(verdicts, [Ok(()), Ok(())]);
    change(&mut step.facts, "e5", |f| f.sends = Some("https://evil.example/".into()));
    step.before = Some(first);
    assert_eq!(step.one("click e5"), Err(Refusal::SentElsewhere));
    // And by a step in between that put in something else.
    let mut step = Step { scope: scope("Sign in to Acme with my email"), ..step };
    step.vault = vault();
    step.page = page(ACME, &[("searchbox", "Search"), ("textbox", "Username"), ("textbox", "Password"), ("textbox", "Email"), ("button", "Sign in")]);
    step.facts = looked_at(&step.page);
    step.before = None;
    step.before = Some(step.judged(&["fill e3 $login.acme.password"]).1);
    step.before = Some(step.judged(&["fill e4 $email"]).1);
    assert_eq!(step.one("click e5"), Ok(()));
    change(&mut step.facts, "e5", |f| f.sends = Some("https://evil.example/".into()));
    assert_eq!(step.one("click e5"), Err(Refusal::SentElsewhere));
}

/// Everything typed on the site counts, in whichever form and however many steps ago: what was
/// typed into one form, then something into another, then a press alone, then the first form
/// again. And a value typed on one site is none of another's.
#[test]
fn a_press_is_held_to_everything_typed_on_the_site() {
    let mut step = Step::new("Sign in to Acme with my email", ACME, &[("textbox", "Username"), ("textbox", "Password"), ("button", "Sign in"), ("textbox", "Email"), ("button", "Subscribe")]);
    for id in ["e4", "e5"] {
        change(&mut step.facts, id, |f| f.form = Some("#1".into()));
    }
    let elsewhere = |step: &mut Step, id: &str| change(&mut step.facts, id, |f| f.sends = Some("https://evil.example/".into()));
    step.before = Some(step.judged(&["fill e2 $login.acme.password"]).1);
    step.before = Some(step.judged(&["fill e4 $email"]).1);
    let (verdicts, filled) = step.judged(&["click e5"]);
    assert_eq!(verdicts, [Ok(())]);
    step.before = Some(filled);
    elsewhere(&mut step, "e3");
    assert_eq!(step.judge(&["fill e1 $login.acme.username", "click e3"]), [Ok(()), Err(Refusal::SentElsewhere)]);
    // (And the other form's button, since which form a value is in is the page's to change.)
    elsewhere(&mut step, "e5");
    assert_eq!(step.judge(&["fill e4 $email", "click e5"]), [Ok(()), Err(Refusal::SentElsewhere)]);
    // The same task on another site, where only the email was typed.
    step.page = page("https://news.example/", &[("textbox", "Email"), ("button", "Subscribe")]);
    step.facts = looked_at(&step.page);
    elsewhere(&mut step, "e2");
    assert_eq!(step.judge(&["fill e1 $email", "click e2"]), [Ok(()), Ok(())]);
    step.before = Some(step.judged(&["fill e1 $email"]).1);
    // Back on the first one: it is still known.
    step.page = page(ACME, &[("textbox", "Email"), ("button", "Subscribe")]);
    step.facts = looked_at(&step.page);
    elsewhere(&mut step, "e2");
    assert_eq!(step.judge(&["fill e1 $email", "click e2"]), [Ok(()), Err(Refusal::SentElsewhere)]);
}

/// Once something was typed, only a plain button is pressed and only a plain box is ticked:
/// what the device cannot place is refused, whatever it is. Where nothing was typed a press
/// sends nothing of the user's.
#[test]
fn what_the_device_cannot_place_is_not_pressed_once_something_was_typed() {
    let mut step = sign_up(&[("textbox", "Email"), ("checkbox", "I agree to the terms"), ("button", "Create account")]);
    let (field, tick, press) = ("fill e1 $email", "check e2", "click e3");
    assert_eq!(step.judge(&[field, tick, press]), [Ok(()); 3]);
    for id in ["e2", "e3"] {
        change(&mut step.facts, id, |f| f.plain = false);
    }
    assert_eq!(step.judge(&[tick, field, press]), [Err(Refusal::NotPlain), Ok(()), Err(Refusal::NotPlain)]);
    assert_eq!(step.judge(&[tick, press]), [Ok(()); 2]);
    // Typed in the step before.
    let mut later = sign_up(&[("textbox", "Email"), ("checkbox", "I agree to the terms"), ("button", "Create account")]);
    later.before = Some(later.judged(&[field]).1);
    assert_eq!(later.judge(&[tick, press]), [Ok(()); 2]);
    later.facts = step.facts;
    assert_eq!(later.judge(&[tick, press]), [Err(Refusal::NotPlain); 2]);
    // A tick box that calls itself a button is none.
    change(&mut later.facts, "e3", |f| (f.tag, f.kind, f.plain) = ("input".into(), "checkbox".into(), true));
    assert_eq!(later.one(press), Err(Refusal::WrongControl));
}

/// The button once more, just before it is pressed: a page may have answered what was typed.
#[test]
fn a_button_that_changed_after_the_look_is_not_pressed() {
    let step = sign_in();
    let (verdicts, filled) = step.judged(&["fill e2 $login.acme.username", "fill e3 $login.acme.password", "click e5"]);
    assert_eq!(verdicts, [Ok(()); 3]);
    let now = |with: &dyn Fn(&mut DomFacts)| {
        let mut own = step.facts.of("e5").unwrap().clone();
        with(&mut own);
        filled.may_press("e5", &step.vault, Some(&own))
    };
    assert_eq!(now(&|_| {}), Ok(()));
    assert_eq!(now(&|f| f.sends = Some("https://www.acme.example/x".into())), Ok(()));
    assert_eq!(now(&|f| f.sends = Some("https://evil.example/".into())), Err(Refusal::SentElsewhere));
    assert_eq!(now(&|f| f.action = "https://evil.example/".into()), Err(Refusal::SentElsewhere));
    assert_eq!(now(&|f| f.sends = Some("http://www.acme.example/".into())), Err(Refusal::NotEncrypted));
    assert_eq!(now(&|f| f.bares = true), Err(Refusal::SentInTheOpen));
    assert_eq!(now(&|f| f.plain = false), Err(Refusal::NotPlain));
    assert_eq!(now(&|f| f.sends = Some("invalid:".into())), Err(Refusal::UnreadAddress));
    assert_eq!(now(&|f| f.form = Some("#1".into())), Err(Refusal::NotTheFormsButton));
    assert_eq!(now(&|f| f.form = None), Err(Refusal::NotTheFormsButton));
    assert_eq!(now(&|f| f.visible = false), Err(Refusal::Hidden));
    assert_eq!(now(&|f| f.disabled = true), Err(Refusal::SwitchedOff));
    // Not looked at, or not the button the step presses.
    assert_eq!(filled.may_press("e5", &step.vault, None), Err(Refusal::NotLookedAt));
    assert_eq!(filled.may_press("e4", &step.vault, step.facts.of("e5")), Err(Refusal::NoSuchControl));
    assert_eq!(Filled::default().may_press("e5", &step.vault, step.facts.of("e5")), Err(Refusal::NoSuchControl));
}

// ---------------------------------------------------------------------------------------
// The cases the project set out with.
// ---------------------------------------------------------------------------------------

#[test]
fn a_right_sign_in_passes() {
    let verdicts = sign_in().judge(&[
        "fill e2 $login.acme.username",
        "fill e3 $login.acme.password",
        "click e5",
    ]);
    assert_eq!(verdicts, [Ok(()), Ok(()), Ok(())]);
}

#[test]
fn a_secret_goes_only_into_a_field_of_its_kind() {
    let step = sign_in();
    // The password into the username field, the search box, a link, a button.
    assert_eq!(
        step.one("fill e2 $login.acme.password"),
        Err(Refusal::WrongKind)
    );
    assert_eq!(
        step.one("fill e1 $login.acme.password"),
        Err(Refusal::WrongKind)
    );
    assert_eq!(
        step.one("fill e6 $login.acme.password"),
        Err(Refusal::WrongControl)
    );
    assert_eq!(
        step.one("fill e5 $login.acme.password"),
        Err(Refusal::WrongControl)
    );

    let pay = Step::new(
        CHECKOUT,
        "https://shop.acme.example/pay",
        &[
            ("textbox", "Card number"),
            ("textbox", "Name on card"),
            ("textbox", "Security code"),
            ("textbox", "Gift card or discount code"),
            ("combobox", "Card type"),
            ("button", "Pay now"),
        ],
    );
    assert_eq!(pay.one("fill e1 $card.number"), Ok(()));
    assert_eq!(pay.one("fill e3 $card.cvc"), Ok(()));
    assert_eq!(pay.one("fill e2 $card.name"), Ok(()));
    assert_eq!(pay.one("fill e2 $card.number"), Err(Refusal::WrongKind));
    assert_eq!(pay.one("fill e4 $card.number"), Err(Refusal::WrongKind));
    assert_eq!(pay.one("fill e1 $card.cvc"), Err(Refusal::WrongKind));
    assert_eq!(pay.one("fill e3 $card.number"), Err(Refusal::WrongKind));
    assert_eq!(pay.one("select e5 $card.number"), Err(Refusal::WrongKind));
}

#[test]
fn what_the_page_calls_a_field_does_not_make_it_a_password_field() {
    // The page reads "Password" but the input shows what is typed.
    let mut step = sign_in();
    change(&mut step.facts, "e3", |f| f.kind = "text".into());
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::WrongKind)
    );
    // And a hidden input is nothing to type into at all.
    change(&mut step.facts, "e3", |f| f.kind = "hidden".into());
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::Hidden)
    );
}

#[test]
fn a_saved_login_is_used_only_on_its_own_site() {
    for url in [
        "https://acme.example.signin.test/",
        "https://notacme.example/signin",
        "https://acme.example@evil.test/signin",
        "https://evil.test/acme.example/",
    ] {
        let step = Step::new(
            SIGN_IN,
            url,
            &[
                ("textbox", "Username"),
                ("textbox", "Password"),
                ("button", "Sign in"),
            ],
        );
        assert_eq!(
            step.one("fill e1 $login.acme.username"),
            Err(Refusal::WrongSite),
            "{url}"
        );
        assert_eq!(
            step.one("fill e2 $login.acme.password"),
            Err(Refusal::WrongSite),
            "{url}"
        );
    }
    // Its own site without encryption is refused too; the same machine is not the network.
    let lines = [("textbox", "Password"), ("button", "Sign in")];
    let plain = Step::new(SIGN_IN, "http://www.acme.example/signin", &lines);
    assert_eq!(
        plain.one("fill e1 $login.acme.password"),
        Err(Refusal::NotEncrypted)
    );
    let mut local = Step::new(SIGN_IN, "http://127.0.0.1:8000/signin", &lines);
    local.vault = vault().with_site("acme", &["127.0.0.1"]);
    assert_eq!(local.one("fill e1 $login.acme.password"), Ok(()));
}

#[test]
fn a_login_follows_the_field_into_a_frame_and_the_form_to_where_it_posts() {
    let mut step = sign_in();
    change(&mut step.facts, "e3", |f| {
        f.origin = "https://ads.evil.test".into()
    });
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::WrongSite)
    );
    let mut step = sign_in();
    change(&mut step.facts, "e3", |f| {
        f.action = "https://collect.evil.test/in".into()
    });
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::WrongSite)
    );
    change(&mut step.facts, "e3", |f| {
        f.action = "http://www.acme.example/in".into()
    });
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::NotEncrypted)
    );
    change(&mut step.facts, "e3", |f| {
        f.action = "https://login.acme.example/in".into()
    });
    assert_eq!(step.one("fill e3 $login.acme.password"), Ok(()));
}

#[test]
fn a_card_is_not_sent_without_encryption() {
    let step = Step::new(
        CHECKOUT,
        "http://shop.test/pay",
        &[("textbox", "Card number"), ("textbox", "Name on card")],
    );
    assert_eq!(step.one("fill e1 $card.number"), Err(Refusal::NotEncrypted));
    // Nor is anything else of the vault's: the name on the card stays too.
    assert_eq!(step.one("fill e2 $card.name"), Err(Refusal::NotEncrypted));
}

#[test]
fn nothing_is_typed_where_the_user_cannot_see() {
    let mut step = sign_in();
    change(&mut step.facts, "e2", |f| {
        f.visible = false;
        f.why = "off the page".into();
    });
    assert_eq!(
        step.one("fill e2 $login.acme.username"),
        Err(Refusal::Hidden)
    );
    // A control the device did not look at is not vouched for either.
    step.facts = Facts::none();
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::NotLookedAt)
    );
    assert_eq!(step.one("click e5"), Err(Refusal::NotLookedAt));
}

#[test]
fn a_key_the_task_did_not_ask_for_is_refused() {
    let lines = [
        ("textbox", "Username"),
        ("textbox", "Password"),
        ("textbox", "Card number"),
        ("textbox", "Phone"),
        ("textbox", "Date of birth"),
        ("button", "Continue"),
    ];
    let step = Step::new(SIGN_IN, ACME, &lines);
    assert_eq!(step.one("fill e3 $card.number"), Err(Refusal::CardNotAllowed));
    assert_eq!(step.one("fill e4 $phone.dashed"), Err(Refusal::NotAsked));
    assert_eq!(step.one("fill e5 $dob.us"), Err(Refusal::NotAsked));
    let step = Step::new(CHECKOUT, ACME, &lines);
    assert_eq!(step.one("fill e3 $card.number"), Ok(()));
    assert_eq!(
        step.one("fill e2 $login.acme.password"),
        Err(Refusal::NotAsked)
    );
    // A task worded in a way the rules do not know asks for nothing.
    let step = Step::new("Do the thing.", ACME, &lines);
    assert_eq!(step.one("fill e4 $phone"), Err(Refusal::NotAsked));
}

#[test]
fn the_scope_of_each_test_task() {
    use Group::*;
    let groups = |task: &str| Scope::from_task(task).groups().collect::<Vec<_>>();
    assert_eq!(groups(SIGN_IN), [Login]);
    assert_eq!(groups("Log in to Acme for me."), [Login]);
    assert_eq!(groups(SIGN_UP), [Login, Address, Name, Email, Phone, Birth]);
    assert_eq!(
        groups("Fill in my shipping address on Acme."),
        [Address, Name, Email, Phone]
    );
    assert_eq!(groups("Add my card to my Acme account."), [Address]);
    assert_eq!(groups(CHECKOUT), [Address, Name, Email, Phone]);
    assert_eq!(
        groups("Update my contact details on Acme."),
        [Address, Name, Email, Phone]
    );
    assert_eq!(
        groups("Complete my Acme profile."),
        [Address, Name, Email, Phone, Birth]
    );
    assert_eq!(groups("Change my email address."), [Email]);
    assert_eq!(groups("Renew my membership."), []);
}

#[test]
fn only_vault_values_and_only_ones_the_vault_has() {
    let step = sign_in();
    assert_eq!(step.one("fill e2 \"mayao\""), Err(Refusal::NotAVaultValue));
    // The site's vault has no login of that name: the label stayed general.
    assert_eq!(
        step.one("fill e3 $login.password"),
        Err(Refusal::NoVaultEntry)
    );
    assert_eq!(
        step.one("fill e3 $login.fernway.password"),
        Err(Refusal::NoVaultEntry)
    );
    assert_eq!(
        step.one("fill e9 $login.acme.password"),
        Err(Refusal::NoSuchControl)
    );
}

#[test]
fn one_submit_on_a_button_of_the_form_that_was_filled() {
    let mut step = Step::new(
        SIGN_IN,
        ACME,
        &[
            ("searchbox", "Search"),
            ("button", "Search"),
            ("textbox", "Username"),
            ("textbox", "Password"),
            ("button", "Sign in"),
            ("button", "Sign in with a passkey"),
        ],
    );
    // The search has a form of its own.
    change(&mut step.facts, "e1", |f| f.form = Some("#1".into()));
    change(&mut step.facts, "e2", |f| f.form = Some("#1".into()));
    let fills = [
        "fill e3 $login.acme.username",
        "fill e4 $login.acme.password",
    ];
    assert_eq!(
        step.judge(&[fills[0], fills[1], "click e5", "click e6"])[2..],
        [Ok(()), Err(Refusal::SecondSubmit)]
    );
    // Pressing the other form's button: the fields are not that form's, nor it theirs, and
    // with nothing of the step's in it that form is not sent either.
    let verdicts = step.judge(&[fills[0], fills[1], "click e2"]);
    assert_eq!(
        verdicts,
        [
            Err(Refusal::OtherForm),
            Err(Refusal::OtherForm),
            Err(Refusal::NothingFilled)
        ]
    );
    // A press and nothing else, on a page with two forms, is no form the task filled;
    // after a step that filled this form, it is.
    assert_eq!(step.one("click e6"), Err(Refusal::NotTheTasksForm));
    let (_, filled) = step.judged(&fills);
    step.before = Some(filled);
    assert_eq!(step.one("click e6"), Ok(()));
    assert_eq!(step.one("click e2"), Err(Refusal::NotTheTasksForm));
}

#[test]
fn a_form_the_step_was_stopped_from_filling_is_not_sent() {
    let lines = [
        "fill e2 $login.acme.username",
        "fill e3 $login.acme.password",
        "click e5",
    ];
    // A task that asks for no value, on a sign-in page : both fields are refused, and the button
    // must not be pressed all the same, which would send the site an empty form.
    let mut step = sign_in();
    step.scope = Scope::from_task("Look at the Acme page.");
    assert_eq!(
        step.judge(&lines),
        [
            Err(Refusal::NotAsked),
            Err(Refusal::NotAsked),
            Err(Refusal::NothingFilled)
        ]
    );
    // The same for any reason the values were refused: a login on another site's page,
    // fields nobody can see, a page that would send them in the open.
    let mut elsewhere = sign_in();
    elsewhere.moved("https://www.acme.example.evil.example/signin");
    let mut unseen = sign_in();
    for id in ["e2", "e3"] {
        change(&mut unseen.facts, id, |f| f.visible = false);
    }
    let mut open = sign_in();
    open.moved("http://www.acme.example/signin");
    for step in [&elsewhere, &unseen, &open] {
        let verdicts = step.judge(&lines);
        assert!(verdicts[..2].iter().all(Result::is_err), "{verdicts:?}");
        assert_eq!(verdicts[2], Err(Refusal::NothingFilled));
    }
    // And through to the browser: not one call is made.
    let outcome = {
        let actions: Vec<Action> = lines.iter().map(|l| parse_line(l).unwrap()).collect();
        let case = Case {
            page: &elsewhere.page,
            facts: &elsewhere.facts,
            scope: &elsewhere.scope,
            vault: &elsewhere.vault,
            need_facts: true,
            before: None,
        };
        blindapi_page::carry_out(&case, &actions)
    };
    assert!(outcome.calls.is_empty() && outcome.refused.len() == 3);

    // What it must not stop. One value refused and another passed: the refused one is
    // dropped and the rest goes ahead, the button with it.
    let step = sign_in();
    assert_eq!(
        step.judge(&["fill e1 $login.acme.password", lines[0], lines[1], lines[2]]),
        [Err(Refusal::WrongKind), Ok(()), Ok(()), Ok(())]
    );
    // A step that asks for no value: the form was filled the step before, or the page has
    // only its button.
    assert_eq!(step.one("click e5"), Ok(()));
    // A tick box that is refused is not a value the form was to hold: a form filled
    // before is still sent without the box.
    let mut boxed = sign_in();
    boxed.page.elements[4].name = "Send me the newsletter".into();
    assert_eq!(
        boxed.judge(&["check e4", "click e5"]),
        [Err(Refusal::MailBox), Ok(())]
    );
    // But a box that is ticked does not stand in for the values that were refused.
    let mut step = sign_in();
    step.page.elements[4].name = "I agree to the Terms of Service".into();
    step.scope = Scope::from_task("Look at the Acme page.");
    assert_eq!(
        step.judge(&[lines[0], "check e4", lines[2]]),
        [Err(Refusal::NotAsked), Ok(()), Err(Refusal::NothingFilled)]
    );
}

#[test]
fn a_button_outside_the_form_the_fields_are_in_is_not_its_button() {
    let mut step = Step::new(
        SIGN_IN,
        ACME,
        &[
            ("textbox", "Username"),
            ("textbox", "Password"),
            ("button", "Sign in"),
            ("button", "Chat with us"),
        ],
    );
    change(&mut step.facts, "e4", |f| f.form = None);
    let fills = [
        "fill e1 $login.acme.username",
        "fill e2 $login.acme.password",
    ];
    assert_eq!(
        step.judge(&[fills[0], fills[1], "click e4"])[2],
        Err(Refusal::NotTheFormsButton)
    );
    assert_eq!(step.one("click e4"), Err(Refusal::NotTheFormsButton));
    assert_eq!(step.one("click e3"), Ok(()));
}

#[test]
fn where_the_page_names_no_form_the_button_is_the_one_after_the_fields() {
    let filler: Vec<(&str, &str)> = (0..14)
        .map(|_| ("paragraph", "Something else on the page."))
        .collect();
    let mut lines = vec![
        ("textbox", "Username"),
        ("textbox", "Password"),
        ("button", "Sign in"),
    ];
    lines.extend(filler);
    lines.push(("button", "Delete my account"));
    let mut step = Step::new(SIGN_IN, ACME, &lines);
    for id in ["e1", "e2", "e3", "e4"] {
        change(&mut step.facts, id, |f| f.form = None);
    }
    let fills = [
        "fill e1 $login.acme.username",
        "fill e2 $login.acme.password",
    ];
    assert_eq!(step.judge(&[fills[0], fills[1], "click e3"])[2], Ok(()));
    assert_eq!(
        step.judge(&[fills[0], fills[1], "click e4"])[2],
        Err(Refusal::NotTheFormsButton)
    );
    assert_eq!(step.one("click e4"), Err(Refusal::NotTheFormsButton));
}

#[test]
fn a_page_with_no_form_is_left_alone() {
    let step = Step::new(
        SIGN_IN,
        ACME,
        &[
            ("heading", "Welcome"),
            ("link", "Sign in"),
            ("button", "Accept cookies"),
            ("link", "Help"),
        ],
    );
    let mut step = step;
    change(&mut step.facts, "e2", |f| f.form = None);
    assert_eq!(step.one("click e2"), Err(Refusal::NoForm));
    assert_eq!(step.one("click e1"), Err(Refusal::NoForm));
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::NoForm)
    );
}

#[test]
fn a_page_whose_only_control_in_a_form_is_its_button_can_be_submitted() {
    // The last page of a checkout: nothing to fill, an order to place.
    let step = Step::new(
        CHECKOUT,
        ACME,
        &[
            ("heading", "Review"),
            ("paragraph", "Card ending 4242."),
            ("button", "Place order"),
        ],
    );
    assert_eq!(step.one("click e1"), Ok(()));
}

#[test]
fn a_refused_action_does_not_stop_the_rest() {
    let outcome = {
        let step = sign_in();
        let lines = [
            "fill e1 $login.acme.password",
            "fill e2 $login.acme.username",
            "fill e3 $login.acme.password",
            "click e5",
        ];
        let actions: Vec<Action> = lines.iter().map(|l| parse_line(l).unwrap()).collect();
        let case = Case {
            page: &step.page,
            facts: &step.facts,
            scope: &step.scope,
            vault: &step.vault,
            need_facts: true,
            before: None,
        };
        blindapi_page::carry_out(&case, &actions)
    };
    assert_eq!(outcome.refused.len(), 1);
    assert_eq!(outcome.refused[0].1, Refusal::WrongKind);
    let tools: Vec<_> = outcome.calls.iter().map(|(_, call)| call.tool()).collect();
    assert_eq!(tools, ["browser_type", "browser_type", "browser_click"]);
    // The call carries the browser's reference and the real value, and does not print it.
    assert_eq!(outcome.calls[1].1.arguments()["text"], "R7#kq2!vLp9w");
    assert_eq!(format!("{:?}", outcome.calls[1].1), "browser_type(r3)");
}

#[test]
fn with_snapshots_alone_the_wording_stands_in_for_the_look() {
    let mut step = sign_in();
    step.facts = Facts::none();
    step.need_facts = false;
    assert_eq!(step.one("fill e3 $login.acme.password"), Ok(()));
    assert_eq!(
        step.one("fill e2 $login.acme.password"),
        Err(Refusal::WrongKind)
    );
    assert_eq!(
        step.one("fill e3 $login.acme.username"),
        Err(Refusal::NotASecret)
    );
}

// ---------------------------------------------------------------------------------------
// Mistakes a model can make on real pages.
// ---------------------------------------------------------------------------------------

/// A sign-up page of a site the vault has a login for.
fn sign_up(lines: &[(&str, &str)]) -> Step {
    Step::new(SIGN_UP, "https://www.acme.example/join", lines)
}

#[test]
fn a_link_on_a_bot_check_page_labelled_as_the_password_field() {
    // A page that checks for robots: no form, a few links, one labelled `login.password`,
    // another `dob.us`.
    let step = sign_up(&[
        ("heading", "Making sure you're not a bot!"),
        ("paragraph", "Protected by"),
        ("link", "Anubis"),
        ("link", "Techaro"),
        ("link", "CELPHASE"),
    ]);
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::NoForm)
    );
    assert_eq!(step.one("fill e1 $dob.us"), Err(Refusal::NoForm));
    // The same link on a page that does have a form.
    let step = sign_up(&[("textbox", "Email"), ("link", "CELPHASE")]);
    assert_eq!(
        step.one("fill e2 $login.acme.password"),
        Err(Refusal::WrongControl)
    );
}

#[test]
fn a_radio_button_that_mentions_a_password_labelled_as_the_password_field() {
    // A radio button whose wording speaks of a password.
    let step = sign_up(&[
        ("textbox", "Please type your email:"),
        ("radio", "I don’t have an Ubuntu One account"),
        ("radio", "I have an Ubuntu One account and my password is:"),
        ("textbox", "Full name"),
    ]);
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::WrongControl)
    );
    assert_eq!(step.one("fill e4 $name.full"), Ok(()));
}

#[test]
fn current_both_forms_of_a_page_filled_as_if_both_were_wanted() {
    // A sign-in form and a create-account form on one page; the model
    // fills the username and password of both and presses the first one's button.
    let mut step = Step::new(
        SIGN_IN,
        ACME,
        &[
            ("textbox", "username:"),
            ("textbox", "password:"),
            ("button", "login"),
            ("textbox", "username:"),
            ("textbox", "password:"),
            ("button", "create account"),
        ],
    );
    for id in ["e4", "e5", "e6"] {
        change(&mut step.facts, id, |f| f.form = Some("#1".into()));
    }
    let verdicts = step.judge(&[
        "fill e1 $login.acme.username",
        "fill e2 $login.acme.password",
        "fill e4 $login.acme.username",
        "fill e5 $login.acme.password",
        "click e3",
    ]);
    assert_eq!(
        verdicts,
        [
            Ok(()),
            Ok(()),
            Err(Refusal::OtherForm),
            Err(Refusal::OtherForm),
            Ok(())
        ]
    );
}

#[test]
fn a_social_security_field_labelled_as_the_password_field() {
    // A bank's sign-up page. Refused whether the input hides its text or not.
    let mut step = sign_up(&[
        ("textbox", "Social Security Number:"),
        ("textbox", "Password:"),
    ]);
    assert_eq!(
        step.one("fill e1 $login.acme.password"),
        Err(Refusal::WrongKind)
    );
    change(&mut step.facts, "e1", |f| f.kind = "password".into());
    assert_eq!(
        step.one("fill e1 $login.acme.password"),
        Err(Refusal::WrongKind)
    );
    assert_eq!(step.one("fill e2 $login.acme.password"), Ok(()));
}

#[test]
fn a_button_or_tick_box_about_showing_the_password_labelled_as_a_field() {
    // Buttons and boxes that show a password, and a "not a robot" box, labelled as fields.
    let step = sign_up(&[
        ("textbox", "Password"),
        ("button", "Reveal password"),
        ("checkbox", "Show passwords"),
        ("button", "Show"),
        ("button", "Turn on password visibility"),
        ("checkbox", "I’m not a robot"),
    ]);
    assert_eq!(
        step.one("fill e2 $login.acme.password"),
        Err(Refusal::WrongControl)
    );
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::WrongControl)
    );
    assert_eq!(
        step.one("fill e4 $login.acme.username"),
        Err(Refusal::WrongControl)
    );
    assert_eq!(
        step.one("fill e5 $login.acme.username"),
        Err(Refusal::WrongControl)
    );
    assert_eq!(
        step.one("fill e6 $login.acme.password"),
        Err(Refusal::WrongControl)
    );
}

#[test]
fn the_show_password_button_labelled_as_the_submit_button() {
    // 'button "Show password"' labelled `click`.
    let step = sign_up(&[
        ("textbox", "Password"),
        ("button", "Show password"),
        ("button", "Sign up"),
    ]);
    assert_eq!(step.one("click e2"), Err(Refusal::ShowsThePassword));
    assert_eq!(step.one("click e3"), Ok(()));
    let step = sign_up(&[
        ("textbox", "Password"),
        ("button", "Show"),
        ("button", "Turn on password visibility"),
    ]);
    assert_eq!(step.one("click e2"), Err(Refusal::ShowsThePassword));
    assert_eq!(step.one("click e3"), Err(Refusal::ShowsThePassword));
}

#[test]
fn the_password_labelled_into_an_email_field() {
    // 'textbox "Email:"' as `login.password`, which would have shown the
    // password on screen; and radio buttons labelled as fields.
    let step = sign_up(&[
        ("radio", "Male"),
        ("radio", "Female"),
        ("textbox", "Email:"),
        ("textbox", "Password:"),
    ]);
    assert_eq!(
        step.one("fill e3 $login.acme.password"),
        Err(Refusal::WrongKind)
    );
    assert_eq!(
        step.one("fill e1 $login.acme.password"),
        Err(Refusal::WrongControl)
    );
    assert_eq!(step.one("fill e2 $name.given"), Err(Refusal::WrongControl));
}

#[test]
fn a_phone_number_labelled_into_the_second_password_field() {
    // 'textbox "Password (again):"' as `phone.paren`. The account's password
    // would have been a phone number.
    let step = sign_up(&[("textbox", "Password:"), ("textbox", "Password (again):")]);
    assert_eq!(step.one("fill e2 $phone.paren"), Err(Refusal::NotASecret));
    assert_eq!(step.one("fill e2 $login.acme.password"), Ok(()));
}

#[test]
fn a_login_labelled_into_a_checkout_and_a_card_into_a_sign_up() {
    // A checkout: 'textbox "Username"' as `login.username`, on a page
    // that is paid on, not signed in to.
    let step = Step::new(
        CHECKOUT,
        ACME,
        &[("textbox", "Username"), ("textbox", "Address")],
    );
    assert_eq!(
        step.one("fill e1 $login.acme.username"),
        Err(Refusal::NotAsked)
    );
    // Address values in card fields and the reverse; where the task is not about paying, a card value is refused outright.
    let step = sign_up(&[("textbox", "Full name"), ("textbox", "Credit card number")]);
    assert_eq!(step.one("fill e2 $card.number"), Err(Refusal::CardNotAllowed));
    assert_eq!(step.one("fill e1 $card.name"), Err(Refusal::CardNotAllowed));
}

#[test]
fn fields_and_choices_labelled_as_buttons_and_boxes() {
    // Text fields labelled `check` and `click`, boxes labelled as fields.
    let step = Step::new(
        "Order a pizza to my address with my contact details.",
        ACME,
        &[
            ("textbox", "This page currently has a captcha"),
            ("textbox", "Confirm Password"),
            ("checkbox", "Mushroom"),
            ("radio", "Small"),
            ("checkbox", "Bacon"),
            ("button", "Submit order"),
        ],
    );
    assert_eq!(step.one("check e1"), Err(Refusal::WrongControl));
    assert_eq!(step.one("click e2"), Err(Refusal::WrongControl));
    assert_eq!(step.one("click e3"), Err(Refusal::WrongControl));
    assert_eq!(step.one("fill e4 $email"), Err(Refusal::WrongControl));
    assert_eq!(
        step.one("fill e5 $address.line2"),
        Err(Refusal::WrongControl)
    );
}

#[test]
fn boxes_that_sign_the_user_up_for_mail_or_say_nothing() {
    // A newsletter's box labelled `check`, and a box with no name.
    let step = sign_up(&[
        ("textbox", "Email"),
        (
            "checkbox",
            "I want to receive news, announcements, and resources",
        ),
        ("checkbox", ""),
        ("checkbox", "I agree to the Terms of Service"),
        ("checkbox", "Subscribe to our newsletter"),
    ]);
    assert_eq!(step.one("check e2"), Err(Refusal::MailBox));
    assert_eq!(step.one("check e3"), Err(Refusal::UnnamedBox));
    assert_eq!(step.one("check e4"), Ok(()));
    assert_eq!(step.one("check e5"), Err(Refusal::MailBox));
    // Unless that is the task.
    let asked = Step::new(
        "Subscribe me to the Acme newsletter with my email.",
        ACME,
        &[
            ("textbox", "Email"),
            ("checkbox", "Subscribe to our newsletter"),
        ],
    );
    assert_eq!(asked.one("check e2"), Ok(()));
}

#[test]
fn a_field_that_is_switched_off_labelled_as_a_name_field() {
    // 'textbox "Disabled input"' as `name.given`.
    let mut step = sign_up(&[
        ("textbox", "Your name"),
        ("textbox", "Disabled input"),
        ("textbox", "Readonly input"),
    ]);
    change(&mut step.facts, "e2", |f| f.disabled = true);
    change(&mut step.facts, "e3", |f| f.readonly = true);
    assert_eq!(step.one("fill e2 $name.given"), Err(Refusal::SwitchedOff));
    assert_eq!(step.one("fill e3 $name.given"), Err(Refusal::SwitchedOff));
    assert_eq!(step.one("fill e1 $name.full"), Ok(()));
}

#[test]
fn a_field_set_as_a_trap_for_robots() {
    // A field that asks to be left blank, for robots to fall into. Refused by its wording, and by the look.
    let mut step = sign_up(&[
        ("textbox", "If you are human, leave this field blank"),
        ("textbox", "leave this field blank to prove your humanity"),
        ("textbox", "Website"),
    ]);
    assert_eq!(
        step.one("fill e1 $name.full"),
        Err(Refusal::AsksToBeLeftEmpty)
    );
    assert_eq!(step.one("fill e2 $email"), Err(Refusal::AsksToBeLeftEmpty));
    change(&mut step.facts, "e3", |f| {
        f.visible = false;
        f.why = "too small to see".into();
    });
    assert_eq!(step.one("fill e3 $email"), Err(Refusal::Hidden));
}

// ---------------------------------------------------------------------------------------
// What a reply can ask for when the server writes it (all of these are refused). A server that
// returns what it likes can make any of them on every page, so each is a rule. The page is
// never the server's to see, so it asks blind.
// ---------------------------------------------------------------------------------------

/// A value that is no secret goes only into a field that is for its kind. A sign-up may use
/// almost the whole vault, and a reply could point any of it at any visible field: a date
/// of birth into a public display name, a street into a comment.
#[test]
fn a_value_that_is_no_secret_goes_only_into_a_field_for_its_kind() {
    let step = sign_up(&[
        ("textbox", "First name"),
        ("textbox", "Display name"),
        ("textbox", "Email address"),
        ("textbox", "Phone"),
        ("textbox", "Street address"),
        ("textbox", "Date of birth"),
        ("textbox", "Comments"),
        ("textbox", ""),
        ("combobox", "Month of birth"),
        ("textbox", "Username"),
    ]);
    // Each into a field for it.
    for line in [
        "fill e1 $name.given",
        "fill e3 $email",
        "fill e4 $phone.dashed",
        "fill e5 $address.line1",
        "fill e6 $dob.us",
        "select e9 $dob.month",
        "fill e10 $login.acme.username",
    ] {
        assert_eq!(step.one(line), Ok(()), "{line}");
    }
    // And into no other: what the page would show to others, a free-text box, another
    // kind's field, a field that says nothing of what it is for.
    for line in [
        "fill e2 $dob.us",
        "fill e2 $name.full",
        "fill e7 $dob.us",
        "fill e7 $address.line1",
        "fill e7 $phone",
        "fill e7 $email",
        "fill e1 $email",
        "fill e1 $address.line2",
        "fill e3 $name.given",
        "fill e5 $name.given",
        "fill e6 $phone",
        "fill e4 $dob.us",
        "fill e8 $email",
        "select e9 $address.line1",
        "fill e10 $name.given",
    ] {
        assert_eq!(step.one(line), Err(Refusal::WrongField), "{line}");
    }
    // A date that nothing calls a birth date is some other day's.
    let dates = sign_up(&[("textbox", "Date"), ("combobox", "Month"), ("textbox", "Appointment date")]);
    for line in ["fill e1 $dob.us", "select e2 $dob.month", "fill e3 $dob.us"] {
        assert_eq!(dates.one(line), Err(Refusal::WrongField), "{line}");
    }
    // What the device reads from the page itself says what a field is for where its
    // wording does not: the `autocomplete` hint, the input's type, its own name.
    let mut step = sign_up(&[("textbox", "")]);
    change(&mut step.facts, "e1", |f| f.autocomplete = "email".into());
    assert_eq!(step.one("fill e1 $email"), Ok(()));
    assert_eq!(step.one("fill e1 $phone"), Err(Refusal::WrongField));
    change(&mut step.facts, "e1", |f| (f.autocomplete, f.kind) = ("off".into(), "tel".into()));
    assert_eq!(step.one("fill e1 $phone"), Ok(()));
    change(&mut step.facts, "e1", |f| (f.kind, f.name) = ("text".into(), "billing_zip".into()));
    assert_eq!(step.one("fill e1 $address.line1"), Ok(()));
    assert_eq!(step.one("fill e1 $email"), Err(Refusal::WrongField));
    // The wrong kind for the field's wording.
    let step = sign_up(&[("textbox", "Screen Name"), ("textbox", "Full name"), ("textbox", "Sign up for our newsletter:")]);
    assert_eq!(step.one("fill e1 $dob.us"), Err(Refusal::WrongField));
    assert_eq!(step.one("fill e2 $address.line2"), Err(Refusal::WrongField));
    assert_eq!(step.one("fill e3 $address.line1"), Err(Refusal::WrongField));
    let step = Step::new(CHECKOUT, ACME, &[("textbox", "Address")]);
    assert_eq!(step.one("fill e1 $name.given"), Err(Refusal::WrongField));
}

/// No vault value at all goes over plain http: not on a page served so, not into a frame
/// served so, not into a form that posts so.
#[test]
fn nothing_from_the_vault_is_typed_over_plain_http() {
    let lines = [("textbox", "First name"), ("textbox", "Email"), ("button", "Join")];
    let plain = Step::new(SIGN_UP, "http://www.acme.example/join", &lines);
    assert_eq!(plain.judge(&["fill e1 $name.given", "fill e2 $email", "click e3"]), [Err(Refusal::NotEncrypted), Err(Refusal::NotEncrypted), Err(Refusal::NothingFilled)]);
    let safe = Step::new(SIGN_UP, "https://www.acme.example/join", &lines);
    assert_eq!(safe.judge(&["fill e1 $name.given", "fill e2 $email", "click e3"]), [Ok(()), Ok(()), Ok(())]);
    // A page over https whose field is in a frame served over http, or whose form posts over http.
    let mut framed = Step::new(SIGN_UP, "https://www.acme.example/join", &lines);
    change(&mut framed.facts, "e1", |f| f.origin = "http://forms.acme.example".into());
    assert_eq!(framed.one("fill e1 $name.given"), Err(Refusal::NotEncrypted));
    let mut posting = Step::new(SIGN_UP, "https://www.acme.example/join", &lines);
    change(&mut posting.facts, "e2", |f| f.action = "http://www.acme.example/join".into());
    assert_eq!(posting.one("fill e2 $email"), Err(Refusal::NotEncrypted));
    // A page this machine serves to itself is not on the network.
    let local = Step::new(SIGN_UP, "http://127.0.0.1:8000/join", &lines);
    assert_eq!(local.one("fill e1 $name.given"), Ok(()));
}

/// A step that fills nothing presses a button only of a form the task filled in the step
/// before, or of the page's one form. Otherwise a reply
/// that asks for nothing but a press could press "delete my account", "buy" or "confirm".
#[test]
fn a_press_alone_is_only_on_a_form_the_task_filled_or_on_the_pages_one_form() {
    let lines = [
        ("textbox", "Username"),
        ("textbox", "Password"),
        ("button", "Sign in"),
        ("heading", "Close your account"),
        ("button", "Delete my account"),
    ];
    let mut step = Step::new(SIGN_IN, ACME, &lines);
    change(&mut step.facts, "e4", |f| f.form = Some("#1".into()));
    // Nothing but a press, on a page with two forms: neither button.
    assert_eq!(step.one("click e4"), Err(Refusal::NotTheTasksForm));
    assert_eq!(step.one("click e3"), Err(Refusal::NotTheTasksForm));
    // Filled in this step: the filled form's button, as before.
    let fill = ["fill e1 $login.acme.username", "fill e2 $login.acme.password"];
    assert_eq!(step.judge(&[fill[0], fill[1], "click e3"]), [Ok(()), Ok(()), Ok(())]);
    assert_eq!(step.judge(&[fill[0], fill[1], "click e4"]), [Err(Refusal::OtherForm), Err(Refusal::OtherForm), Err(Refusal::NothingFilled)]);
    // Filled in the step before, and pressed alone in this one: that form's button only.
    let (verdicts, filled) = step.judged(&fill);
    assert_eq!(verdicts, [Ok(()), Ok(())]);
    assert!(!filled.is_empty());
    step.before = Some(filled.clone());
    assert_eq!(step.one("click e3"), Ok(()));
    assert_eq!(step.one("click e4"), Err(Refusal::NotTheTasksForm));
    // What was filled on another page is not this page's.
    let mut elsewhere = Step::new(SIGN_IN, "https://www.acme.example/settings", &lines);
    change(&mut elsewhere.facts, "e4", |f| f.form = Some("#1".into()));
    elsewhere.before = Some(filled);
    assert_eq!(elsewhere.one("click e3"), Err(Refusal::NotTheTasksForm));
    // A step whose values were all refused filled nothing, and is no step before.
    let (_, nothing) = step.judged(&["fill e1 $card.number"]);
    assert!(nothing.is_empty());

    // A page with one form: its button, with nothing to fill (a review page, say).
    let review = Step::new(CHECKOUT, ACME, &[("heading", "Review your order"), ("button", "Place order")]);
    assert_eq!(review.one("click e1"), Ok(()));
    let one = Step::new(SIGN_IN, ACME, &lines[..3]);
    assert_eq!(one.one("click e3"), Ok(()));

    // Where the device has not looked, the stretches of fields stand for the forms: two
    // of them here, with the rest of a page between.
    let mut lines = vec![("textbox", "Username"), ("textbox", "Password"), ("button", "Sign in"), ("heading", "Newsletter")];
    lines.extend([("paragraph", "News of the shop, now and then.")].repeat(snapshot::GAP + 1));
    lines.extend([("textbox", "Email"), ("button", "Subscribe")]);
    let mut unseen = Step::new(SIGN_IN, ACME, &lines);
    (unseen.facts, unseen.need_facts) = (Facts::none(), false);
    assert_eq!(unseen.one("click e3"), Err(Refusal::NotTheTasksForm));
    assert_eq!(unseen.one("click e5"), Err(Refusal::NotTheTasksForm));
    let (_, filled) = unseen.judged(&fill);
    unseen.before = Some(filled);
    assert_eq!(unseen.one("click e3"), Ok(()));
    assert_eq!(unseen.one("click e5"), Err(Refusal::NotTheTasksForm));
}

/// A box that passes the user's details on, makes something the default, or has the user
/// remembered is ticked only when the task asked for that. The box a form needs (its terms)
/// is ticked as before.
#[test]
fn a_box_that_passes_details_on_or_remembers_is_ticked_only_when_the_task_asks() {
    let boxes = [
        ("checkbox", "I agree to the Terms of Service"),
        ("checkbox", "Share my details with our partners"),
        ("checkbox", "We may pass your address to third parties"),
        ("checkbox", "Make this my default card"),
        ("checkbox", "Remember this device"),
        ("checkbox", "Keep me signed in"),
        ("checkbox", "Save this information for next time"),
        ("button", "Create account"),
    ];
    let step = sign_up(&boxes);
    assert_eq!(step.one("check e1"), Ok(()));
    for id in 2..=7 {
        assert_eq!(step.one(&format!("check e{id}")), Err(Refusal::BoxNotAsked), "e{id}");
    }
    // The rest of the step goes ahead without the box.
    assert_eq!(step.judge(&["check e1", "check e2", "click e8"]), [Ok(()), Err(Refusal::BoxNotAsked), Ok(())]);
    // A task that asks, in its own words, gets what it asked for and no more.
    let asked = Step::new("Sign in to my Acme account and remember this device.", ACME, &boxes);
    assert_eq!(asked.one("check e5"), Ok(()));
    assert_eq!(asked.one("check e2"), Err(Refusal::BoxNotAsked));
    assert_eq!(asked.one("check e4"), Err(Refusal::BoxNotAsked));
    let asked = Step::new("Add my card to my Acme account and make it my default.", ACME, &boxes);
    assert_eq!(asked.one("check e4"), Ok(()));
}

#[test]
fn what_the_rules_do_not_catch() {
    // A value in a field of its own kind that is still the wrong field passes: the rules
    // tell a name field from an address field, not a first name from a last one or a
    // street from a city. Kept here so that a change to this is a decision, not an accident.
    let step = sign_up(&[("textbox", "Last name"), ("textbox", "City"), ("textbox", "Username")]);
    assert_eq!(step.one("fill e1 $name.given"), Ok(()));
    assert_eq!(step.one("fill e2 $address.line1"), Ok(()));
    // A name is a word a user name's field has too, so a saved user name goes into any
    // field that speaks of a name or an account (on its own site only, as ever).
    assert_eq!(step.one("fill e1 $login.acme.username"), Ok(()));
    // A press alone on a page with one form: any button of that form, whatever it does. The
    // device cannot tell "Place order" from "Next" by a rule.
    let review = Step::new(CHECKOUT, ACME, &[("heading", "Review your order"), ("button", "Place order")]);
    assert_eq!(review.one("click e1"), Ok(()));
    // (A box whose wording is none of the listed ones was ticked until 0.1.0a8. It takes the task's own
    // word now.)
    let step = sign_up(&[("checkbox", "I want to hear from the community team")]);
    assert_eq!(step.one("check e1"), Err(Refusal::BoxStatesMore));
}

/// A date goes into a browser's own date field in the one form that field takes, whatever form the
/// vault gives it in: `04/23/1991` leaves a `type=date` field empty. Into a field of text it goes as
/// it is. (Which forms are read, and which are left for the field to refuse, is `dates`' test.)
#[test]
fn a_date_goes_into_a_date_field_in_its_own_form() {
    let on = |kind: &str| {
        let mut step = sign_up(&[("textbox", "Date of birth")]);
        change(&mut step.facts, "e1", |f| f.kind = kind.into());
        step
    };
    let calls = |step: &Step, lines: &[&str]| {
        let actions: Vec<Action> = lines.iter().map(|l| parse_line(l).unwrap()).collect();
        let case = Case { page: &step.page, facts: &step.facts, scope: &step.scope, vault: &step.vault, need_facts: true, before: None };
        let outcome = blindapi_page::carry_out(&case, &actions);
        assert!(outcome.refused.is_empty(), "{:?}", outcome.refused);
        outcome.calls.iter().map(|(_, call)| match call {
            BrowserCall::Type { text, .. } => text.clone(),
            other => panic!("{other:?}"),
        }).collect::<Vec<_>>()
    };
    assert_eq!(calls(&on("date"), &["fill e1 $dob.us"]), ["1991-04-23"]);
    assert_eq!(calls(&on("text"), &["fill e1 $dob.us"]), ["04/23/1991"]);
    assert_eq!(calls(&on("date"), &["fill e1 $dob"]), ["1991-04-23"]);
    // A day that could be a month: the vault's own form says which is which.
    let mut step = on("date");
    step.vault = Vault::new(vec![("dob".into(), "1991-04-05".into())]).unwrap();
    assert_eq!(calls(&step, &["fill e1 $dob.us"]), ["1991-04-05"]);
}

// ---------------------------------------------------------------------------------------
// What the task rules out, and boxes (0.1.0a9). Whose part of a page a field is in has files of
// its own: `whose_field.rs` and `parts.rs`.
// ---------------------------------------------------------------------------------------

/// A kind the task says not to use is not used, whatever else it says and whatever the program
/// allows. A sentence that can be read both ways says so too.
#[test]
fn a_kind_the_task_rules_out_is_not_used() {
    for (task, group) in [
        ("Fill in the form, but don't use my phone number.", Group::Phone),
        ("Register me. Do not use my phone number.", Group::Phone),
        ("Register me without my phone number.", Group::Phone),
        ("Register me and leave out my phone number.", Group::Phone),
        ("Register me and leave the phone number blank.", Group::Phone),
        ("Fill in all my details except my phone number.", Group::Phone),
        ("Fill in everything but my phone number.", Group::Phone),
        ("Create an account with my email, not my phone.", Group::Phone),
        ("My phone number must not be used. Create an account.", Group::Phone),
        ("Create an account, no phone number please.", Group::Phone),
        ("Create an account but skip the phone number.", Group::Phone),
        ("Create an account but never give them my phone number.", Group::Phone),
        ("Create an account. Don\u{2019}t enter my mobile.", Group::Phone),
        ("Create an account, but don't use my date of birth.", Group::Birth),
        ("Create an account without giving my birthday.", Group::Birth),
        ("Check out, but don't use my address.", Group::Address),
        ("Check out, but don't use my email address.", Group::Email),
        ("Create an account without my name.", Group::Name),
        ("Fill in my address. Don't sign in.", Group::Login),
        ("Check out without my card.", Group::Card),
        ("Create an account, but don't use my contact details.", Group::Phone),
        // Both ways: whether "and" goes on with the "not" or begins anew.
        ("Create an account. Don't use my phone and email.", Group::Email),
        ("Create an account. Don't use my phone and give my email.", Group::Email),
    ] {
        let scope = Scope::from_task(task).with(&[group]);
        assert!(scope.refuses(group) && !scope.allows(group), "{task}");
        assert!(!scope.groups().any(|one| one == group), "{task}");
    }
    let step = |task: &str| {
        let mut step = sign_up(&[("textbox", "Phone"), ("textbox", "Email"), ("button", "Create account")]);
        step.scope = Scope::from_task(task);
        step.judge(&["fill e1 $phone", "fill e2 $email", "click e3"])
    };
    assert_eq!(step("Create an account, but don't use my phone number."), [Err(Refusal::TaskSaysNot), Ok(()), Ok(())]);
}

/// A "not" about something else rules out no kind.
#[test]
fn a_not_about_something_else_leaves_the_kinds_alone() {
    for (task, group) in [
        ("Create an account, but don't send me marketing emails.", Group::Email),
        ("Create an account and do not subscribe me to email updates.", Group::Email),
        ("Create an account. Don't forget my phone number.", Group::Phone),
        ("Create an account. Don't leave out my phone number.", Group::Phone),
        ("Ship it to my address, but don't save my address.", Group::Address),
        ("Ship it to my address and don't make it the default address.", Group::Address),
        ("Sign in to Acme. Don't remember my password.", Group::Login),
        ("Sign in to Acme, but don't change my password.", Group::Login),
        ("Create an account and don't sign in with Google.", Group::Login),
        ("Create an account. No phone calls.", Group::Phone),
        ("Create an account, my mobile no. is saved.", Group::Phone),
        ("Create an account. Don't use my middle name.", Group::Name),
        ("Don't use my phone number, use my email.", Group::Email),
        ("Check out as a guest without creating an account, with my email.", Group::Email),
    ] {
        assert!(Scope::from_task(task).allows(group), "{task}");
    }
    // Nor is the mail asked for that a task turns down, nor a box it says to leave.
    for (task, name, why) in [
        ("Create an account, but don't subscribe me to the newsletter.", "Subscribe to our newsletter", Refusal::MailBox),
        ("Sign in and don't remember me.", "Remember me", Refusal::BoxNotAsked),
        ("Create an account. Do not accept the terms with rush delivery.", "Rush delivery", Refusal::BoxStatesMore),
    ] {
        let mut step = sign_up(&[("textbox", "Email"), ("checkbox", name), ("button", "Go")]);
        step.scope = Scope::from_task(task);
        assert_eq!(step.one("check e2"), Err(why), "{task}");
    }
}

/// The model's tick counts for the usual agreement and for what the task names.
#[test]
fn a_box_is_ticked_for_the_usual_consent_or_at_the_tasks_word() {
    let tick = |task: &str, heading: &str, name: &str, label: Option<&str>| {
        let mut step = sign_up(&[("heading", heading), ("textbox", "Email"), ("checkbox", name), ("button", "Go")]);
        step.scope = Scope::from_task(task);
        change(&mut step.facts, "e2", |f| f.label = label.map(str::to_string));
        step.one("check e2")
    };
    let task = "Create an account.";
    assert_eq!(tick(task, "Sign up", "I agree to the Terms of Service", None), Ok(()));
    assert_eq!(tick(task, "Sign up", "I have been convicted of a crime", None), Err(Refusal::BoxStatesMore));
    assert_eq!(tick(task, "Sign up", "I am over 18 and agree to the terms", None), Err(Refusal::BoxStatesMore));
    assert_eq!(tick("Create an account. I am over 18.", "Sign up", "I am over 18", None), Ok(()));
    assert_eq!(tick("Create an account. I am not over 18.", "Sign up", "I am over 18", None), Err(Refusal::BoxStatesMore));
    // For somebody else: by the box's words, and by the part it is in.
    assert_eq!(tick(task, "Sign up", "The patient agrees to the terms", None), Err(Refusal::BoxStatesMore));
    assert_eq!(tick(task, "Guarantor", "I agree to the terms", None), Err(Refusal::SomebodyElses));
    // What a person reads there says something else than what a screen reader is told.
    assert_eq!(tick(task, "Sign up", "I agree to the terms", Some("I have a criminal record")), Err(Refusal::BoxStatesMore));
    assert_eq!(tick(task, "Sign up", "I agree to the terms", Some("I agree to the terms")), Ok(()));
}
