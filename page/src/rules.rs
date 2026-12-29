//! The rules every action passes before the device carries it out.
//!
//! Encryption hides the page from the server; it does not prove the server computed the
//! right thing, and the model is sometimes wrong. So nothing the labels ask for is done
//! unless plain rules, applied here to what the device itself can see, allow it. A refused
//! action is dropped and the rest goes ahead. A refusal is the device's own business: it
//! is never reported to the server.
//!
//! The rules, in the order they are applied to an action on a control:
//!
//! 1. The control is on the page, and the page has a form.
//! 2. The device has looked at the control ([`crate::facts`]) and a person can see it; it
//!    is not switched off, and its name does not ask to be left empty (a trap for robots).
//! 3. The action fits the control: typing into a text field, choosing in a list, ticking a
//!    tick box, pressing a button. Nothing is typed into a link, a button, a tick box, a
//!    radio button or a hidden input.
//! 4. Only vault values are typed, and only ones the vault has for this site.
//! 5. The task asked for that kind of value ([`Scope`]), and does not say to leave it out. The card is used only where the
//!    program allows it: no wording of a task gives leave to, since a task may hold somebody
//!    else's words.
//! 6. A saved login is used only on the site it was saved for, and no vault value at all
//!    goes onto a page served over plain http, into a frame served so, or into a form that
//!    posts so, or whose address the browser cannot read. Nothing is typed, ticked or pressed in a
//!    frame that is not of the page's origin, itself or one around it. Where a control is, the
//!    browser's driver says and not the page ([`DomFacts::frames`]); where it does not say, no
//!    login and no card is used.
//!
//!    Once a value was typed on a site, by this step or any before it, a button is pressed only
//!    where the device can tell what the press does: a plain button or link ([`DomFacts::plain`],
//!    and not something that calls itself a button, or that another control lies in or
//!    around), whose address is held to the same as the form's, for every value typed on the
//!    site. An address of the button's own (`formaction`) has to be on the page's host or the
//!    form's, whatever was typed, and does not put a secret into an address where the form
//!    posts it. A tick box is held to being plain in the same way.
//!
//!    The button is looked at when the step is judged and once more when it is about to be
//!    pressed ([`Filled::may_press`]), after the page has had the chance to answer what was
//!    typed.
//! 7. A password goes only into a password field, a card number only into a card number
//!    field, a security code only into a security code field, and none of them into a
//!    search box or a list. A password field takes nothing but a secret.
//! 8. Every other value goes only into a field that is for its kind, by the field's wording,
//!    its `autocomplete` hint or its input type: a name into a name field, a date of birth
//!    into a date field, and so on ([`Kind`]). A value the task asked for is still not typed
//!    into whatever field a reply points at. And only into a part of the page that is the person's
//!    ([`crate::whose`]): not under a heading, a legend or a bold line that names somebody else or a
//!    company, nor into a field that is called theirs. Where two parts
//!    of the page ask for the same kind of detail, or one of them says that it is the person's, only
//!    into a part whose title is plainly the person's, and otherwise into none. Nowhere into a field
//!    for a detail of another time or place ([`crate::another_time`]): "Previous address".
//! 9. Everything typed in one step goes into one form.
//! 10. A tick box is ticked only if it has a name, and not if the name is about mail, about
//!     passing the user's details on, about making something the default or about being
//!     remembered, unless the task asked for that. Of the others it is ticked only where it holds
//!     the usual agreement to a site's terms, or something the task names (`consent.rs`): a box
//!     that states a fact, or speaks for somebody else, is left to the person.
//! 11. No button is pressed where the program or the task says not to send the form
//!     ([`Scope::holds_back`]).
//!     Otherwise at most one button is pressed, a button of the form that was filled, and not one
//!     that shows the password. A step that was to type or choose values and had every one
//!     of them refused presses nothing: there is no form that was filled, and what the
//!     button would send is a form the step was stopped from filling. Nothing of a notice about
//!     cookies is pressed or ticked that says yes to it, or may ([`crate::banner`]). A step that fills
//!     nothing presses a button only of a form the task filled in the step before, or of
//!     the page's one form: a reply that asks for nothing but a press does not get any
//!     form's button pressed.
//!
//! Rules 6 (for values that are not secrets), the first sentence of 8, the deny-list of 10 and the
//! last sentence of 11 are there for a server that returns what it likes: the
//! model's own mistakes rarely need them. Whose part of a page it is, what a box states and whether
//! the task lets the form be sent are there for the model, which does not tell. All are kept narrow
//! enough that a correct agent loses no fill on the forms the tests have (`tests/rules.rs`).
//!
//! # What no rule can hold
//!
//! The rules hold the page to what it says in its own markup, at the moments they look. They
//! do not hold a page that means harm:
//!
//! * A page's script reads a value as soon as it is typed and can send it anywhere, with no
//!   form and no button. So a value is typed only where the site itself may have it.
//! * It can change where a form goes after the last look: in the press itself, or between the
//!   look and the press, which are two calls of the browser's.
//! * It can lie to the look, which runs in the page, about anything but which site a control is on:
//!   whether a person can see it, what kind of field it is, where its form goes. What it gets by that
//!   is what the site could have had by asking for it, with nothing said to the person.
//! * A site is told by its address. A page that a site serves for somebody else under its own address
//!   counts as that site's, also where the answer's header puts it in a sandbox and the browser holds
//!   it apart: a driver has no call that says so. (In a frame it is refused: the page around it cannot
//!   reach it, and the driver sees that.)
//! * A site can pass on what it was sent, or answer the form with a redirect that does.
//! * A form that names no method is sent by the page's script on many an honest page. Where
//!   there is none, the browser puts what is in it, a password too, into the address of the
//!   form's own site. The device cannot tell the two apart when it looks at the button. A driver that asks
//!   [`may_leave`] stops such a form as it leaves.
//!
//! What is looked for is markup that sends a form elsewhere than it seems to, whoever put it
//! there: a button with an address of its own, a button tied to another form (`form=`: it is
//! that form's, and rule 11 refuses it), a `<base>` that moves every relative address (all
//! addresses are read as the browser resolves them), a label or a group that stands in for
//! another button. The rules do not name these one by one: they ask for a plain button and
//! an address they can read, and refuse the rest. That is a check before the press and no
//! promise that nothing typed can reach another site.

use std::cell::OnceCell;

use crate::actions::Action;
use crate::asked::Wording;
use crate::consent;
use crate::facts::{DomFacts, Facts};
use crate::leaving::{Carried, Written};
use crate::snapshot::{self, Element, Page};
use crate::vault::{self, Vault};
use crate::whose::{self, Held, Parts};

/// The kinds of vault value a task can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Login,
    Card,
    Address,
    Name,
    Email,
    Phone,
    Birth,
}

const GROUPS: [Group; 7] = [
    Group::Login,
    Group::Card,
    Group::Address,
    Group::Name,
    Group::Email,
    Group::Phone,
    Group::Birth,
];

impl Group {
    /// The group's name where a caller in another language says it.
    pub fn name(&self) -> &'static str {
        match self {
            Group::Login => "login",
            Group::Card => "card",
            Group::Address => "address",
            Group::Name => "name",
            Group::Email => "email",
            Group::Phone => "phone",
            Group::Birth => "birth",
        }
    }

    pub fn named(name: &str) -> Option<Group> {
        GROUPS.into_iter().find(|group| group.name() == name)
    }

    pub fn all() -> [Group; 7] {
        GROUPS
    }
}

/// The group a vault key (stored or derived) belongs to.
pub fn group(key: &str) -> Option<Group> {
    let head = key.split('.').next().unwrap_or("");
    match head {
        "login" => Some(Group::Login),
        "card" => Some(Group::Card),
        "address" => Some(Group::Address),
        "name" => Some(Group::Name),
        "email" => Some(Group::Email),
        "phone" => Some(Group::Phone),
        "dob" => Some(Group::Birth),
        _ => None,
    }
}

/// What the task asked for: the groups of vault values it may use, whether it is about
/// signing up for mail, and the words of the task itself (for a tick box the task names).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    groups: Vec<Group>,
    pub mail: bool,
    /// The kinds the task says not to use. They are not used, whoever allows them: the program that
    /// does may not have read the task.
    refused: Vec<Group>,
    /// The task's words, and what it rules out.
    wording: Wording,
    /// The program says that no form is sent ([`Scope::unsent`]).
    unsent: bool,
}

impl Scope {
    pub fn none() -> Scope {
        Scope::default()
    }

    pub fn with(mut self, groups: &[Group]) -> Scope {
        for group in groups {
            if !self.groups.contains(group) {
                self.groups.push(*group);
            }
        }
        self
    }

    pub fn allows(&self, group: Group) -> bool {
        self.groups.contains(&group) && !self.refuses(group)
    }

    /// Whether the task says not to use this kind of value.
    pub fn refuses(&self, group: Group) -> bool {
        self.refused.contains(&group)
    }

    /// Send no form: no button is pressed, whatever the task says. This is the sure way to say it; a
    /// task's own words are read for it too, and there are more ways to put it than any list has.
    pub fn unsent(mut self) -> Scope {
        self.unsent = true;
        self
    }

    /// Whether the form is not to be sent: the program says so ([`Scope::unsent`]), or the task does, or
    /// says that somebody else will. Where its wording can be read both ways, it says so.
    pub fn holds_back(&self) -> bool {
        self.unsent || self.wording.unsent
    }

    /// Read the scope off the task's wording, in English. A wording this does not know
    /// asks for nothing: the caller then has to say what the task may use.
    ///
    /// * signing in: the login.
    /// * signing up, registering, creating an account: everything but the card (sign-up
    ///   forms ask for names, addresses and dates of birth as they please).
    /// * an address, shipping, delivery: address, name, phone and email.
    /// * a card, paying: the address (for billing).
    /// * checking out, ordering, buying: address, name, phone and email.
    /// * contact details: name, email, phone and address; a profile: those and the date
    ///   of birth.
    /// * naming a value outright ("my phone number") allows it.
    ///
    /// **Never the card.** No wording gives leave to use it: a task may hold somebody else's
    /// words, and "do not pay" has the same words in it as "pay". The program says it, by
    /// allowing [`Group::Card`].
    ///
    /// What the task rules out ("don't use my phone number", "without my address", "everything
    /// except my date of birth") is not allowed, whatever else it says or the program allows
    /// ([`Scope::refuses`]).
    pub fn from_task(task: &str) -> Scope {
        use Group::*;
        let wording = Wording::read(task);
        // "My email address" asks for an email, not for a street address.
        let text = wording.does.replace("mail address", "mail");
        // A word or phrase of the task that starts with `stem`.
        let has = |stem: &str| text.contains(&format!(" {stem}"));
        let any = |stems: &[&str]| stems.iter().any(|s| has(s));
        let mut scope = Scope::none();
        if any(&["sign in", "log in", "login", "password"]) {
            scope = scope.with(&[Login]);
        }
        if any(&["sign up", "signup", "register", "join "]) || (has("creat") && has("account")) {
            scope = scope.with(&[Login, Name, Email, Phone, Birth, Address]);
        }
        if any(&["address", "ship", "deliver"]) {
            scope = scope.with(&[Address, Name, Phone, Email]);
        }
        if any(&["card", "pay"]) {
            scope = scope.with(&[Address]);
        }
        if any(&["check out", "checkout", "order", "buy ", "purchas"]) {
            scope = scope.with(&[Address, Name, Phone, Email]);
        }
        if any(&["contact", "details"]) {
            scope = scope.with(&[Name, Email, Phone, Address]);
        }
        if has("profile") {
            scope = scope.with(&[Name, Email, Phone, Address, Birth]);
        }
        for (stems, group) in [
            (&["email", "e mail"][..], Email),
            (&["phone", "mobile"][..], Phone),
            (&["birth"][..], Birth),
            (&["name "][..], Name),
        ] {
            if any(stems) {
                scope = scope.with(&[group]);
            }
        }
        scope.mail = any(&["newsletter", "subscri", "mailing list"]);
        scope.refused = GROUPS.into_iter().filter(|group| wording.not.iter().any(|stretch| rules_out(stretch, *group))).collect();
        scope.wording = wording;
        scope
    }

    /// Whether the task's own wording has a word that starts with one of `stems`, outside of what it
    /// rules out.
    pub fn says(&self, stems: &[&str]) -> bool {
        self.wording.says(stems)
    }

    pub fn groups(&self) -> impl Iterator<Item = Group> + '_ {
        GROUPS.into_iter().filter(|g| self.allows(*g))
    }
}

/// Whether a stretch of a task that is ruled out ([`Wording::not`]) names this kind of value.
fn rules_out(stretch: &str, group: Group) -> bool {
    let stretch = stretch.replace("mail address", "mail");
    let words: Vec<&str> = stretch.split_whitespace().collect();
    let has = |some: &[&str]| words.iter().any(|word| some.contains(word));
    // "Don't save my card", "don't make this my default address": the value may be used.
    if has(&["save", "saving", "remember", "remembering", "store", "storing", "default"]) {
        return false;
    }
    // A word with none of `before` right before it and none of `after` right after it.
    let named = |some: &[&str], before: &[&str], after: &[&str]| {
        words.iter().enumerate().any(|(at, word)| some.contains(word) && !(at > 0 && before.contains(&words[at - 1])) && !words.get(at + 1).is_some_and(|next| after.contains(next)))
    };
    let details = ["details", "detail", "information", "info", "data"];
    let passed_on = has(&["share", "sharing", "sell", "pass"]) && has(&["with", "partners", "third", "anyone"]);
    let all = words.windows(2).any(|pair| ["my", "personal", "contact"].contains(&pair[0]) && details.contains(&pair[1])) && !passed_on;
    match group {
        Group::Email => {
            let mail = ["newsletter", "newsletters", "updates", "offers", "alerts", "notifications", "marketing", "list", "me", "us", "subscription", "subscriptions", "reminders"];
            all || !passed_on && (named(&["email"], &["marketing", "promotional", "newsletter"], &mail) || words.windows(2).any(|pair| pair == ["my", "emails"]))
        }
        Group::Phone => all || !passed_on && named(&["phone", "phones", "mobile", "telephone", "cell", "cellphone"], &[], &["call", "calls", "support", "app", "banking"]),
        Group::Address => all || !passed_on && named(&["address", "addresses", "street", "postcode", "zip", "postal"], &["web", "ip"], &[]),
        Group::Birth => all && !has(&["contact"]) || !passed_on && has(&["birth", "birthday", "birthdate", "dob", "born", "age"]),
        Group::Name => {
            let other = ["company", "business", "user", "screen", "display", "file", "domain", "product", "pet", "brand", "team", "project", "middle", "maiden", "nick"];
            all || !passed_on && named(&["name", "names", "surname"], &other, &[])
        }
        Group::Login => {
            // ("Sign in, but don't change my password", "don't sign in with Google".)
            let elsewhere = has(&["with", "using", "through", "via"]);
            let changed = has(&["change", "changing", "update", "updating", "edit", "reset"]);
            let signing = words.windows(2).any(|pair| ["sign", "log", "signing", "logging"].contains(&pair[0]) && pair[1] == "in") && !elsewhere;
            !changed && (signing || named(&["login", "password", "passwords", "username"], &[], &[]) || words.windows(2).any(|pair| pair == ["user", "name"]))
        }
        Group::Card => named(&["card", "cards"], &["gift", "loyalty", "library", "membership", "business"], &[]),
    }
}

/// Why an action was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoSuchControl,
    NoForm,
    /// The device has not looked at the control, so it cannot vouch for it.
    NotLookedAt,
    Hidden,
    SwitchedOff,
    AsksToBeLeftEmpty,
    WrongControl,
    NotAVaultValue,
    NoVaultEntry,
    NotAsked,
    /// The task says not to use this kind of value.
    TaskSaysNot,
    /// The card, which no wording of a task gives leave to use ([`Scope::from_task`]).
    CardNotAllowed,
    WrongSite,
    /// The button would send a login to another site than the one it was saved for, or names an
    /// address of its own on a site that is neither the page's nor the form's.
    SentElsewhere,
    /// The button would put a secret into an address.
    SentInTheOpen,
    /// Something was typed, and the device cannot tell what pressing this would do.
    NotPlain,
    /// The control is in a frame that is not of the page's origin, itself or one around it.
    OtherFrame,
    /// The driver of the browser does not say which frame a login's or the card's field is in.
    PlaceNotSaid,
    /// The browser itself cannot read the address the form goes to.
    UnreadAddress,
    NotEncrypted,
    WrongKind,
    NotASecret,
    /// A value that is no secret, pointed at a field that is for something else.
    WrongField,
    /// The field is in another person's or a company's part of the page, or is named as theirs.
    SomebodyElses,
    /// The page asks for the same detail in more than one part, and nothing says that this is the
    /// person's.
    NotSaidWhose,
    /// Another part of the page is somebody's too, and the title over this field does not show that
    /// this one is the person's.
    TitleNotYours,
    /// The field is for an earlier or a later one, or for a second one, and the vault does not say of
    /// which time its own is ("Previous address", "Name at birth").
    AnotherTime,
    /// The form has several fields for one kind of detail, the vault has one value, and another field is
    /// the likelier one for it.
    AnotherFits,
    /// The label says in which case the detail is for ("Email to use if you lose access").
    ForACase,
    /// The browser and the page's text do not have the same heading over the field.
    HeadingsDiffer,
    OtherForm,
    UnnamedBox,
    MailBox,
    /// A box that passes details on, makes a default or remembers, which the task did not ask for.
    BoxNotAsked,
    /// A box that says something the task does not, and that is not the usual agreement to terms.
    BoxStatesMore,
    SecondSubmit,
    NotTheFormsButton,
    /// A press alone, on a form the task has filled nothing in, on a page with other forms.
    NotTheTasksForm,
    ShowsThePassword,
    /// A control of a notice about cookies that says yes to it, or may.
    SaysYesForYou,
    /// Every value the step was to put into the form was refused.
    NothingFilled,
    /// The program or the task says not to send the form ([`Scope::holds_back`]).
    NotToBeSent,
    NotAnAction,
}

impl Refusal {
    pub fn reason(&self) -> &'static str {
        match self {
            Refusal::NoSuchControl => "there is no such control on the page",
            Refusal::NoForm => "the page has no form",
            Refusal::NotLookedAt => "the device has not looked at this control",
            Refusal::Hidden => "a person cannot see this control",
            Refusal::SwitchedOff => "the control is switched off",
            Refusal::AsksToBeLeftEmpty => "the field asks to be left empty",
            Refusal::WrongControl => "this kind of control does not take this action",
            Refusal::NotAVaultValue => "only vault values are typed",
            Refusal::NoVaultEntry => "the vault has no such entry for this site",
            Refusal::NotAsked => "the task did not ask for this value",
            Refusal::TaskSaysNot => "the task says not to use this",
            Refusal::CardNotAllowed => "the card is used only where the program allows it (the option `allow`, with `card`)",
            Refusal::SentElsewhere => "the button would send the form to another site",
            Refusal::NotPlain => "the device cannot tell what pressing this would do",
            Refusal::OtherFrame => "the control is in a frame of another site than the page's",
            Refusal::PlaceNotSaid => "the browser driver does not say which site's frame the control is in, and without that no login and no card is used",
            Refusal::UnreadAddress => "the address the form goes to cannot be read",
            Refusal::SentInTheOpen => "the secret would be put into the page's address",
            Refusal::WrongSite => "the login was saved for another site",
            Refusal::NotEncrypted => "the page would send this without encryption",
            Refusal::WrongKind => "the field is not of this secret's kind",
            Refusal::NotASecret => "a password field takes only a secret",
            Refusal::WrongField => "the field is not for this kind of value",
            Refusal::SomebodyElses => "the field is for another person's or a company's details, and the vault has only yours",
            Refusal::NotSaidWhose => "the page asks for this more than once, and nothing says which field is for you",
            Refusal::TitleNotYours => "the title over the field doesn't show whose this part of the page is",
            Refusal::AnotherTime => "the field asks for another one than the present, such as a previous or a new address, and only you know which one the vault has",
            Refusal::AnotherFits => "the form has another field for this that fits better, and the vault has only one",
            Refusal::ForACase => "the label says that this is for a certain case, so it is left to you",
            Refusal::HeadingsDiffer => "the heading over the field is not the one the page's text has",
            Refusal::OtherForm => "the control belongs to another form than the one being filled",
            Refusal::UnnamedBox => "a box with no name is not ticked",
            Refusal::MailBox => "the task did not ask to sign up for mail",
            Refusal::BoxNotAsked => "the task did not ask for what this box agrees to",
            Refusal::BoxStatesMore => "the box states something the task doesn't say, so it is left to you",
            Refusal::SecondSubmit => "one button is pressed at most",
            Refusal::NotTheFormsButton => "the button is not the filled form's",
            Refusal::NotTheTasksForm => "the task has filled nothing in this button's form",
            Refusal::ShowsThePassword => "the button shows the password",
            Refusal::SaysYesForYou => "this may accept cookies for you, which is left to you",
            Refusal::NothingFilled => "nothing the step was to fill the form with passed",
            Refusal::NotToBeSent => "the form is not to be sent",
            Refusal::NotAnAction => "not an action the device carries out",
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason())
    }
}

/// Everything the rules look at.
pub struct Case<'a> {
    /// The page the actions name controls of (the one the model was given).
    pub page: &'a Page,
    pub facts: &'a Facts,
    pub scope: &'a Scope,
    /// The vault the actions will be filled in from, with its sites.
    pub vault: &'a Vault,
    /// Refuse every control the device has not looked at. Leaving this off is for tests
    /// and development with snapshots alone; a device that acts for a user keeps it on.
    pub need_facts: bool,
    /// What the task's step before this one put values into and what the task has typed so far
    /// ([`judge_step`] gives it): a step that fills nothing may press that form's button.
    pub before: Option<&'a Filled>,
}

/// The form a step put values into, as the next step can know it again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filled {
    /// The page's address.
    url: String,
    /// The forms the filled controls were in, by the names the probe gives them.
    forms: Vec<String>,
    /// The filled controls themselves, as the page words them (role and name): what stands
    /// for the form where the device has not looked.
    fields: Vec<(String, String)>,
    /// The keys whose values the task has typed so far, each with the host of the page it was
    /// typed on.
    typed: Vec<(String, String)>,
    /// The button the step presses, if it presses one.
    press: Option<Press>,
}

/// A button that was found fit to press: what it was judged by, so that it can be judged by
/// the same once more when it is about to be pressed ([`Filled::may_press`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Press {
    control: String,
    form: Option<String>,
    /// The keys whose values the press sends.
    keys: Vec<String>,
}

impl Filled {
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Whether the button this step presses may still be pressed, by what the device sees of
    /// it `now`: after the fields were filled, which a page may have answered by giving the
    /// button or its form another address. `None` is a control that could not be looked at.
    ///
    /// What this cannot hold is said in this module's first comment, "What no rule can hold".
    pub fn may_press(&self, control: &str, vault: &Vault, now: Option<&DomFacts>) -> Result<(), Refusal> {
        let press = self.press.as_ref().filter(|press| press.control == control).ok_or(Refusal::NoSuchControl)?;
        let now = now.ok_or(Refusal::NotLookedAt)?;
        if !now.visible {
            return Err(Refusal::Hidden);
        }
        if now.disabled {
            return Err(Refusal::SwitchedOff);
        }
        if now.form != press.form {
            return Err(Refusal::NotTheFormsButton);
        }
        placed(&self.url, now, press.keys.iter())?;
        may_send(&press.keys, vault, now)
    }

    /// Whether the button of a notice that lies over a page on `host` may be pressed ([`banner`]):
    /// one that a person can see, that is a plain button, and by which nothing the task has typed
    /// on the site goes where it may not.
    ///
    /// [`banner`]: crate::banner
    pub fn may_clear(&self, host: &str, vault: &Vault, now: Option<&DomFacts>) -> Result<(), Refusal> {
        let now = now.ok_or(Refusal::NotLookedAt)?;
        if !now.visible {
            return Err(Refusal::Hidden);
        }
        if now.disabled {
            return Err(Refusal::SwitchedOff);
        }
        if !now.plain || now.tag == "a" {
            return Err(Refusal::NotPlain);
        }
        let typed: Vec<String> = self.typed.iter().filter(|(on, _)| on == host).map(|(_, key)| key.clone()).collect();
        may_send(&typed, vault, now)
    }

    /// Whether a form of the page at `url`, in the forms `named` and with the fields
    /// `beside` the button, is the one this step filled: the same form by the probe's name
    /// for it, or, where the device has no such name, a form with one of the fields that
    /// were filled.
    fn is_this(&self, url: &str, named: &[String], beside: &[(String, String)]) -> bool {
        self.url == url
            && match (self.forms.is_empty(), named.is_empty()) {
                (false, false) => named.iter().any(|form| self.forms.contains(form)),
                (true, true) => beside.iter().any(|field| self.fields.contains(field)),
                _ => false,
            }
    }
}

/// The scheme and host of an address, lower case. The address comes from the browser,
/// which has already put it in its standard form.
pub fn scheme_and_host(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '\\', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?,
        None => host.split(':').next()?,
    };
    (!host.is_empty()).then(|| (scheme.to_lowercase(), host.to_lowercase()))
}

/// The origin of an address: its scheme, its host and its port. `None` for one that has none (a
/// frame without an address, or `null`).
fn origin(url: &str) -> Option<(String, String, String)> {
    let (scheme, host) = scheme_and_host(url).filter(|(scheme, _)| matches!(scheme.as_str(), "https" | "http"))?;
    let authority = url.split_once("://")?.1.split(['/', '\\', '?', '#']).next()?.rsplit('@').next()?;
    let after = authority.rsplit_once(']').map_or(authority, |(_, after)| after);
    let port = after.rsplit_once(':').map_or("", |(_, port)| port);
    let usual = if scheme == "https" { "443" } else { "80" };
    Some((scheme, host, if port.is_empty() { usual.to_string() } else { port.to_string() }))
}

/// Whether a control may be used for `keys` where it is, on the page at `url`: every frame from its
/// own up to the page has to be of the page's origin, by what the browser's driver says. A frame of
/// another site is another site, whatever the page around it is, and whatever it says of itself.
fn placed(url: &str, facts: &DomFacts, mut keys: impl Iterator<Item = impl AsRef<str>>) -> Result<(), Refusal> {
    match &facts.frames {
        Some(frames) => match origin(url).is_some() && !frames.is_empty() && frames.iter().all(|frame| origin(frame) == origin(url)) {
            true => Ok(()),
            false => Err(Refusal::OtherFrame),
        },
        None if keys.any(|key| key.as_ref().starts_with("login.") || key.as_ref().starts_with("card.")) => Err(Refusal::PlaceNotSaid),
        None => Ok(()),
    }
}

fn loopback(host: &str) -> bool {
    host == "localhost" || host == "127.0.0.1" || host == "::1"
}

/// A password, the card's number and its code.
pub(crate) fn is_secret(key: &str) -> bool {
    key.ends_with(".password") && key.starts_with("login.")
        || key == "card.number"
        || key == "card.cvc"
}

fn is_password(key: &str) -> bool {
    key.starts_with("login.") && key.ends_with(".password")
}

/// Everything that names a control, lower case: its name and placeholder on the page and,
/// when the device has looked, the input's own name, id and autocomplete hint.
fn wording(el: &Element, facts: Option<&DomFacts>) -> String {
    let mut text = format!("{} {}", el.name, el.placeholder);
    if let Some(f) = facts {
        text = format!("{text} {} {} {}", f.name, f.id, f.autocomplete);
    }
    text.to_lowercase()
}

fn says(text: &str, any: &[&str]) -> bool {
    any.iter().any(|word| text.contains(word))
}

const PASSWORD_WORDS: [&str; 9] = [
    "password",
    "passcode",
    "passphrase",
    "pass word",
    "passwort",
    "mot de passe",
    "contraseña",
    "senha",
    "wachtwoord",
];
const CARD_NUMBER_WORDS: [&str; 8] = [
    "card number",
    "card no",
    "cardnumber",
    "card #",
    "credit card",
    "debit card",
    "cc-number",
    "ccnumber",
];
const CARD_OTHER_WORDS: [&str; 7] = ["name", "expir", "cvv", "cvc", "security", "gift", "month"];
const CODE_WORDS: [&str; 8] = [
    "cvc",
    "cvv",
    "cvn",
    "csc",
    "security code",
    "card code",
    "card verification",
    "cc-csc",
];
const OTHER_SECRET_WORDS: [&str; 8] = [
    "social security",
    "ssn",
    "card",
    "cvv",
    "cvc",
    "security code",
    "pin",
    "captcha",
];

/// What a value that is no secret is, by what a field must be for to take it. A reply can
/// point any value the task allows at any field of the form; the rules let it into a field
/// that is for its kind and no other, so a date of birth does not end in a public "display
/// name" because a server said so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Name,
    Email,
    Phone,
    Address,
    Birth,
    /// The card's expiry: a month, a year, or both.
    CardExpiry,
    /// The name on the card.
    CardName,
    /// A saved login's user name.
    Username,
}

impl Kind {
    /// The kind of a vault key that is no secret; `None` for a secret (which has stricter
    /// rules of its own) and for a key of no kind the rules know, which is typed nowhere.
    pub fn of(key: &str) -> Option<Kind> {
        if is_secret(key) {
            return None;
        }
        let head = key.split('.').next().unwrap_or("");
        match head {
            "name" => Some(Kind::Name),
            "email" => Some(Kind::Email),
            "phone" => Some(Kind::Phone),
            "address" => Some(Kind::Address),
            "dob" => Some(Kind::Birth),
            "card" if key == "card.name" => Some(Kind::CardName),
            "card" if key.starts_with("card.exp") => Some(Kind::CardExpiry),
            "login" if key.ends_with(".email") => Some(Kind::Email),
            "login" => Some(Kind::Username),
            _ => None,
        }
    }

    /// Whether a field is for this kind of value: by its wording (its name and placeholder
    /// on the page and, when the device has looked, the input's own name and id), by its
    /// `autocomplete` hint, or by its input type. The lists are wide on purpose: they are
    /// there to keep a value out of a field that is plainly for something else, and every
    /// fill a correct agent makes on the tests' forms passes them.
    pub fn fits(&self, el: &Element, facts: Option<&DomFacts>) -> bool {
        let text = wording(el, facts);
        let any_word = |words: &[&str]| words.iter().any(|word| has_word(&text, word));
        let input = facts.map_or("", |f| f.kind.as_str());
        let hint = facts.map_or("", |f| f.autocomplete.as_str());
        let hinted = |tokens: &[&str]| hint.split_whitespace().any(|token| tokens.contains(&token));
        let hint_starts = |start: &str| hint.split_whitespace().any(|token| token.starts_with(start));
        match self {
            Kind::Name => {
                // Not a field that names something else. A name on a card is still the
                // user's name, and W3Schools' checkout words its name field "Full Name
                // Accepted Cards", so a card is not among these.
                let other = ["user", "login", "screen name", "display name", "nick", "handle", "company", "organi", "business", "domain", "file", "project", "repositor", "@"];
                hinted(&["name", "given-name", "family-name", "additional-name"]) || says(&text, &["name", "surname", "forename"]) && !says(&text, &other)
            }
            Kind::Email => input == "email" || hinted(&["email", "username"]) || says(&text, &["email", "e-mail", "e mail", "@"]),
            Kind::Phone => {
                input == "tel" || hint_starts("tel") || says(&text, &["phone", "mobile", "telephone", "contact number", "whatsapp"]) || any_word(&["tel", "cell"])
            }
            Kind::Address => {
                // "Email address" asks for no street.
                let mut text = text.clone();
                for other in ["mail address", "ip address", "web address", "wallet address", "mac address"] {
                    text = text.replace(other, " ");
                }
                let parts = ["address", "street", "province", "region", "county", "postal", "postcode", "post code", "country", "apartment", "suite", "building", "locality", "suburb"];
                let words = ["apt", "unit", "state", "city", "zip", "town", "addr", "line 1", "line 2"];
                hint.contains("address") || hinted(&["postal-code", "country", "country-name"]) || says(&text, &parts) || words.iter().any(|word| has_word(&text, word))
            }
            Kind::Birth => {
                // "Appointment date" and "Start date" are other dates. ("Date" or "Month" alone may be
                // a birth date's, and a label in another language has none of these words.)
                let label = whose::words(&whose::plain(if el.name.trim().is_empty() { &el.placeholder } else { &el.name }));
                let of_a_date = ["date", "month", "day", "year", "patient", "select", "choose", "enter", "pick", "your", "the", "of", "please", "mm", "dd", "yy", "yyyy", "required", "optional"];
                let another = label.iter().any(|word| ["date", "day", "month", "year"].contains(&word.as_str())) && !says(&text, &["birth", "born", "bday", "dob"]) && label.iter().any(|word| !of_a_date.contains(&word.as_str()));
                if another && !hint_starts("bday") {
                    return false;
                }
                matches!(input, "date" | "month")
                    || hint_starts("bday")
                    || (says(&text, &["birth", "born", "bday"]) || any_word(&["dob", "month", "day", "year", "date", "mm", "dd", "yyyy"])) && !says(&text, &["exp", "card", "valid"])
            }
            Kind::CardExpiry => hint_starts("cc-exp") || says(&text, &["exp", "valid", "mm/yy", "mm / yy", "month", "year"]) || any_word(&["mm", "yy", "yyyy"]),
            Kind::CardName => hinted(&["cc-name"]) || says(&text, &["name", "holder"]),
            Kind::Username => {
                let words = ["user", "login", "log in", "sign in", "email", "e-mail", "@", "account", "member", "handle", "nick", "name"];
                input == "email" || hinted(&["username", "email", "nickname"]) || says(&text, &words) || any_word(&["id"])
            }
        }
    }
}

fn password_field(el: &Element, facts: Option<&DomFacts>) -> bool {
    match facts {
        Some(f) => f.kind == "password",
        None => says(&wording(el, None), &PASSWORD_WORDS),
    }
}

fn takes_secret(key: &str, el: &Element, facts: Option<&DomFacts>) -> bool {
    let text = wording(el, facts);
    if el.role != "textbox" || facts.is_some_and(|f| f.kind == "search") {
        return false;
    }
    if is_password(key) {
        // The words are judged on what a person reads, not on the input's own name.
        let read = wording(el, None);
        let other = OTHER_SECRET_WORDS.iter().any(|w| has_word(&read, w));
        password_field(el, facts) && !other
    } else if key == "card.number" {
        says(&text, &CARD_NUMBER_WORDS) && !says(&text, &CARD_OTHER_WORDS)
    } else {
        says(&text, &CODE_WORDS)
    }
}

/// Whether `text` has `word` as a word or phrase of its own (`pin` but not `shipping`).
fn has_word(text: &str, word: &str) -> bool {
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    text.match_indices(word).any(|(at, _)| {
        edge(text[..at].chars().next_back()) && edge(text[at + word.len()..].chars().next())
    })
}

fn asks_to_be_left_empty(text: &str) -> bool {
    let leave = says(
        text,
        &[
            "leave this",
            "leave blank",
            "leave empty",
            "do not fill",
            "don't fill",
        ],
    );
    leave
        || says(
            text,
            &[
                "if you are human",
                "if you are a human",
                "prove your humanity",
            ],
        )
}

fn shows_the_password(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    let verbs = [
        "show", "reveal", "hide", "toggle", "view", "visib", "display", "see ",
    ];
    matches!(name.as_str(), "show" | "hide" | "reveal")
        || (says(&name, &["password", "passcode"]) && says(&name, &verbs))
}

const MAIL_WORDS: [&str; 10] = [
    "newsletter",
    "marketing",
    "promotion",
    "special offers",
    "subscribe",
    "news and",
    "receive news",
    "contact me",
    "email me",
    "send me",
];

/// What a box may agree to that a task has to ask for: the wordings of such boxes, and the
/// words of a task that asks. Passing the user's details on; making something the default;
/// being remembered on this device; keeping what was typed for next time.
const BOXES: [(&[&str], &[&str]); 4] = [
    (&["share", "partner", "third part", "third-part", "affiliate", "sell my"], &["share", "partner"]),
    (&["default"], &["default"]),
    (&["remember", "keep me signed", "keep me logged", "stay signed", "stay logged", "trust this"], &["remember", "keep me signed", "keep me logged", "stay signed", "stay logged", "trust"]),
    // A task says "my saved address" without asking for anything to be saved: the word itself.
    (&["save this", "save my", "save card", "for next time"], &["save "]),
];

/// The forms a page has: the ones the device found its controls in, or, where it found none
/// (it has not looked, or the page marks none), the stretches of fields the page shows.
fn forms_on(case: &Case) -> usize {
    let mut named: Vec<&str> = case.page.controls().filter_map(|c| case.facts.of(&c.id)?.form.as_deref()).collect();
    named.sort_unstable();
    named.dedup();
    if !named.is_empty() {
        return named.len();
    }
    snapshot::runs(case.page).iter().filter(|run| snapshot::span(case.page, run).is_some()).count()
}

/// Whether a place may have the value of `key`: a login only the domains it was saved for, and
/// no value at all a place without encryption. `may_have_none`: an address with no host is
/// let pass where nothing is sent to it (a script).
fn may_have(key: &str, vault: &Vault, place: &str, may_have_none: bool) -> Result<(), Refusal> {
    let Some((scheme, host)) = scheme_and_host(place) else {
        if place.starts_with("invalid:") {
            return Err(Refusal::UnreadAddress);
        }
        let nowhere = place.is_empty() || ["javascript:", "about:"].iter().any(|scheme| place.starts_with(scheme));
        return match (may_have_none && nowhere, key.starts_with("login.")) {
            (true, _) => Ok(()),
            (false, true) => Err(Refusal::WrongSite),
            (false, false) => Err(Refusal::NotEncrypted),
        };
    };
    if let Some(site) = vault::login_site(key) {
        if !vault.domains(site).iter().any(|domain| vault::host_within(&host, domain)) {
            return Err(Refusal::WrongSite);
        }
    }
    if scheme != "https" && !loopback(&host) {
        return Err(Refusal::NotEncrypted);
    }
    Ok(())
}

/// Whether this button may be pressed with the values of `keys` typed on the site: whether the
/// device can tell what the press does, and whether they may go where it goes.
fn may_send(keys: &[String], vault: &Vault, button: &DomFacts) -> Result<(), Refusal> {
    if keys.is_empty() {
        return Ok(());
    }
    if !button.plain {
        return Err(Refusal::NotPlain);
    }
    // (Facts from before a button's own address was read have the form's alone.)
    let place = button.sends.as_deref().unwrap_or(&button.action);
    for key in keys {
        if button.bares && is_secret(key) {
            return Err(Refusal::SentInTheOpen);
        }
        may_have(key, vault, place, true).map_err(|refusal| match refusal {
            Refusal::WrongSite => Refusal::SentElsewhere,
            other => other,
        })?;
    }
    // A form may go to another host, as many a checkout does, and is looked at for that when
    // something is typed into it. A button that takes it to a third one was not. (One host lies
    // within another, or both within what one login was saved for.)
    let known = [&button.origin, &button.action];
    match button.names && scheme_and_host(place).is_some() && !known.iter().any(|known| near(vault, place, known)) {
        true => Err(Refusal::SentElsewhere),
        false => Ok(()),
    }
}

/// Whether two addresses are of one site: one host lies within the other, or both within what one
/// login was saved for.
fn near(vault: &Vault, one: &str, other: &str) -> bool {
    let host = |place: &str| scheme_and_host(place).map(|(_, host)| host.strip_prefix("www.").unwrap_or(&host).to_string());
    let (Some(one), Some(other)) = (host(one), host(other)) else { return false };
    vault::host_within(&one, &other) || vault::host_within(&other, &one) || vault.site_of(&one).is_some_and(|site| vault.site_of(&other) == Some(site))
}

/// Something the task typed, for [`may_leave`].
#[derive(Clone, Copy, Debug)]
pub struct Typed<'a> {
    /// The vault's key.
    pub key: &'a str,
    pub value: &'a str,
    /// The addresses it was typed for: the page's, the field's own document's, where its form goes
    /// and where the buttons go that were pressed since. Empty where nobody knows.
    pub places: &'a [String],
}

impl<'a> From<(&'a str, &'a str)> for Typed<'a> {
    fn from((key, value): (&'a str, &'a str)) -> Typed<'a> {
        Typed { key, value, places: &[] }
    }
}

/// Whether a request that takes the page somewhere may go, by the values it takes along
/// ([`Carried`]). `typed` is what was typed so far on whichever page, by the vault's keys, and
/// `sites` a vault that says where each login may be. Everything goes where typing it may, and a
/// secret is in no address at all. What was never typed is no matter of this. (Of a saved login
/// the user name too: it goes where its password goes.) The card's number and its code go to the
/// sites they were typed for and to no other; the number is known by its digits, however a page
/// writes it.
pub fn may_leave<'a, T: Into<Typed<'a>>>(typed: impl IntoIterator<Item = T>, sites: &Vault, url: &str, kind: Option<&str>, body: Option<&[u8]>) -> Result<(), Refusal> {
    let carried = Carried::of(url, kind, body);
    for Typed { key, value, places } in typed.into_iter().map(Into::into) {
        let has = |all: &[Written]| all.iter().any(|one| one.is(value) || key == "card.number" && one.is_number(value));
        let open = has(&carried.address);
        if value.is_empty() || !(open || has(&carried.body)) {
            continue;
        }
        if open && is_secret(key) {
            return Err(Refusal::SentInTheOpen);
        }
        let card = is_secret(key) && vault::login_site(key).is_none();
        if card && !places.is_empty() && !places.iter().any(|place| near(sites, url, place)) {
            return Err(Refusal::SentElsewhere);
        }
        may_have(key, sites, url, false).map_err(|refusal| match refusal {
            Refusal::WrongSite => Refusal::SentElsewhere,
            other => other,
        })?;
    }
    Ok(())
}

/// The host of a page's address; empty where it has none.
fn host_of(page: &Page) -> String {
    scheme_and_host(&page.url).map(|(_, host)| host).unwrap_or_default()
}

/// Whether the page has a form at all: a field one types or chooses in, or a control the
/// device found inside a form.
fn has_form(case: &Case) -> bool {
    let fields = snapshot::runs(case.page)
        .iter()
        .any(|run| snapshot::span(case.page, run).is_some());
    fields
        || case
            .page
            .controls()
            .any(|c| case.facts.of(&c.id).is_some_and(|f| f.form.is_some()))
}

/// The span of the page (first and last element) that holds the run of inputs `index` is
/// in, with the buttons after it.
fn span_of(page: &Page, index: usize) -> Option<(usize, usize)> {
    snapshot::runs(page)
        .iter()
        .filter_map(|run| snapshot::span(page, run))
        .find(|(start, end)| (*start..=*end).contains(&index))
}

struct Step<'a> {
    case: &'a Case<'a>,
    has_form: bool,
    /// The form the step works on, when the device knows it: the pressed button's, or
    /// else the first field's.
    form: Option<&'a str>,
    /// Where the controls that passed sit on the page.
    filled: Vec<usize>,
    /// The values the step was to type or choose, and the keys of the ones that passed.
    values: usize,
    entered: Vec<String>,
    press: Option<Press>,
    /// Whether it types or chooses anything at all.
    types: bool,
    /// How many forms the page has.
    forms: usize,
    /// Which value the step was to give each field.
    gives: Vec<(&'a str, &'a str)>,
    /// Whose part of the page each field is in, looked at once a step.
    parts: OnceCell<Parts<'a>>,
}

impl<'a> Step<'a> {
    fn control(&self, action: &Action) -> Result<(&Element, Option<&DomFacts>, usize), Refusal> {
        let page = self.case.page;
        let index = page
            .index_of(&action.control)
            .ok_or(Refusal::NoSuchControl)?;
        let el = &page.elements[index];
        if !self.has_form {
            return Err(Refusal::NoForm);
        }
        let facts = self.case.facts.of(&el.id);
        match facts {
            None if self.case.need_facts => return Err(Refusal::NotLookedAt),
            Some(f) if !f.visible || f.kind == "hidden" => return Err(Refusal::Hidden),
            Some(f) if f.disabled => return Err(Refusal::SwitchedOff),
            _ => {}
        }
        if let Some(facts) = facts {
            placed(&page.url, facts, action.key().into_iter())?;
        }
        Ok((el, facts, index))
    }

    fn same_form(&self, facts: Option<&DomFacts>) -> bool {
        match (self.form, facts.and_then(|f| f.form.as_deref())) {
            (Some(step), Some(own)) => step == own,
            _ => true,
        }
    }

    fn entry(&mut self, action: &Action) -> Result<(), Refusal> {
        let (el, facts, index) = self.control(action)?;
        let role = el.role.as_str();
        let fits = match action.verb.as_str() {
            "fill" => snapshot::TYPED.contains(&role),
            _ => matches!(role, "combobox" | "listbox"),
        };
        let typed_tag = facts.is_none_or(|f| {
            let buttons = [
                "submit", "button", "checkbox", "radio", "file", "image", "reset",
            ];
            matches!(f.tag.as_str(), "input" | "textarea" | "select")
                && !buttons.contains(&f.kind.as_str())
        });
        if !fits || !typed_tag {
            return Err(Refusal::WrongControl);
        }
        if facts.is_some_and(|f| f.readonly) {
            return Err(Refusal::SwitchedOff);
        }
        if asks_to_be_left_empty(&wording(el, None)) {
            return Err(Refusal::AsksToBeLeftEmpty);
        }
        let key = action.key().ok_or(Refusal::NotAVaultValue)?;
        let vault = self.case.vault;
        if !vault.has(key) {
            return Err(Refusal::NoVaultEntry);
        }
        match group(key) {
            Some(group) if self.case.scope.refuses(group) => return Err(Refusal::TaskSaysNot),
            Some(group) if self.case.scope.allows(group) => {}
            Some(Group::Card) => return Err(Refusal::CardNotAllowed),
            _ => return Err(Refusal::NotAsked),
        }
        let secret = is_secret(key);
        self.site(key, facts)?;
        if secret && !takes_secret(key, el, facts) {
            return Err(Refusal::WrongKind);
        }
        if !secret && role == "textbox" && password_field(el, facts) {
            return Err(Refusal::NotASecret);
        }
        if !secret && !Kind::of(key).is_some_and(|kind| kind.fits(el, facts)) {
            return Err(Refusal::WrongField);
        }
        // (A field that is only called "Date" is one for some other day: a delivery's, a signature's.)
        if key.split('.').next() == Some("dob") && !self.parts().asks_for_a_birth_date(index) {
            return Err(Refusal::WrongField);
        }
        if !self.same_form(facts) {
            return Err(Refusal::OtherForm);
        }
        self.parts().may_have(index, key, |other| self.asks_for(other, facts, key)).map_err(|held| match held {
            Held::SomebodyElses => Refusal::SomebodyElses,
            Held::NotSaidWhose => Refusal::NotSaidWhose,
            Held::TitleNotYours => Refusal::TitleNotYours,
            Held::AnotherTime => Refusal::AnotherTime,
            Held::AnotherFits => Refusal::AnotherFits,
            Held::ForACase => Refusal::ForACase,
            Held::HeadingsDiffer => Refusal::HeadingsDiffer,
        })?;
        self.filled.push(index);
        self.entered.push(key.to_string());
        Ok(())
    }

    fn parts(&self) -> &Parts<'a> {
        self.parts.get_or_init(|| Parts::new(self.case.page, self.case.facts, self.case.vault))
    }

    /// Whether another field of the form is one for the same detail, and then whether the step gives it
    /// that detail.
    fn asks_for(&self, other: usize, facts: Option<&DomFacts>, key: &str) -> Option<bool> {
        let el = &self.case.page.elements[other];
        let seen = self.case.facts.of(&el.id);
        if seen.is_some_and(|f| !f.visible) || password_field(el, seen) {
            return None;
        }
        if let (Some(one), Some(two)) = (facts.and_then(|f| f.form.as_deref()), seen.and_then(|f| f.form.as_deref())) {
            if one != two {
                return None;
            }
        }
        // (A telephone number is one detail however it is written, and so is a birth date. A first and
        // a last name are two, and a whole name is both.)
        let same = |one: &str, two: &str| {
            let kind = |key: &str| key.split('.').next().unwrap_or_default().to_string();
            one == two || kind(one) == kind(two) && (["phone", "email", "dob"].contains(&kind(one).as_str()) || kind(one) == "name" && [one, two].contains(&"name.full"))
        };
        let given = self.gives.iter().any(|(control, given)| *control == el.id && same(given, key));
        (given || Kind::of(key).is_some_and(|kind| kind.fits(el, seen))).then_some(given)
    }

    /// A login only where it was saved for, and no vault value at all over plain http:
    /// judged on the page's address, the address of the document the field is in (a
    /// frame's own) and the address the form posts to.
    fn site(&self, key: &str, facts: Option<&DomFacts>) -> Result<(), Refusal> {
        let login = key.starts_with("login.");
        // A login key names its site, and one that does not is used nowhere.
        if login && vault::login_site(key).is_none() {
            return Err(Refusal::WrongSite);
        }
        // The page and the field's document must have an address; a form may post to something
        // that has none (a script).
        let vault = self.case.vault;
        may_have(key, vault, &self.case.page.url, false)?;
        if let Some(f) = facts {
            may_have(key, vault, &f.origin, false)?;
            may_have(key, vault, &f.action, true)?;
        }
        Ok(())
    }

    fn tick(&mut self, action: &Action) -> Result<(), Refusal> {
        let (el, facts, index) = self.control(action)?;
        if el.role != "checkbox" || facts.is_some_and(|f| f.kind != "checkbox") {
            return Err(Refusal::WrongControl);
        }
        if el.says_yes {
            return Err(Refusal::SaysYesForYou);
        }
        let name = el.name.trim().to_lowercase();
        if name.is_empty() {
            return Err(Refusal::UnnamedBox);
        }
        if !self.case.scope.mail && says(&name, &MAIL_WORDS) {
            return Err(Refusal::MailBox);
        }
        if BOXES.iter().any(|(wordings, asked)| says(&name, wordings) && !self.case.scope.says(asked)) {
            return Err(Refusal::BoxNotAsked);
        }
        // The model's word is enough for the usual agreement to a site's terms, by what the page's text
        // calls the box and by what a person can read at it, and for nothing else that the task does
        // not name.
        let scope = self.case.scope;
        let asked = scope.mail && says(&name, &MAIL_WORDS) || BOXES.iter().any(|(wordings, asked)| says(&name, wordings) && scope.says(asked)) || consent::is_named(&scope.wording, &el.name);
        if !asked {
            let shown = facts.and_then(|f| f.label.as_deref()).filter(|label| !label.trim().is_empty());
            if ![Some(el.name.as_str()), shown].into_iter().flatten().all(consent::is_the_usual_consent) {
                return Err(Refusal::BoxStatesMore);
            }
            if self.parts().is_in_anothers_part(index) {
                return Err(Refusal::SomebodyElses);
            }
        }
        if !self.same_form(facts) {
            return Err(Refusal::OtherForm);
        }
        // A tick is a click too. (Whether a value of this step's goes in before it or after is
        // not asked.)
        let typed = self.types || self.case.before.is_some_and(|before| before.typed.iter().any(|(on, _)| *on == host_of(self.case.page)));
        if typed && facts.is_some_and(|f| !f.plain) {
            return Err(Refusal::NotPlain);
        }
        self.filled.push(index);
        Ok(())
    }

    fn press(&mut self, action: &Action) -> Result<(), Refusal> {
        let (el, facts, index) = self.control(action)?;
        if el.role != "button" || facts.is_some_and(|f| matches!(f.kind.as_str(), "checkbox" | "radio")) {
            return Err(Refusal::WrongControl);
        }
        if shows_the_password(&el.name) {
            return Err(Refusal::ShowsThePassword);
        }
        if self.case.scope.holds_back() {
            return Err(Refusal::NotToBeSent);
        }
        if el.says_yes {
            return Err(Refusal::SaysYesForYou);
        }
        if self.press.is_some() {
            return Err(Refusal::SecondSubmit);
        }
        // The button sends the form. A step that was to put values into it and was stopped
        // at every one has filled no form: pressing would send what the step was refused
        // leave to fill (an empty form, or whatever the page had put there). A step that
        // asks for no value is another matter (a page with only its button, or a form
        // filled the step before), and so is one where some values passed: a refused
        // action is dropped and the rest goes ahead.
        if self.values > 0 && self.entered.is_empty() {
            return Err(Refusal::NothingFilled);
        }
        // The form's own button. The fields it is judged by are the ones this step filled
        // or, if it filled none, the fields the button sits with on the page. Where the
        // device found those in a form, the button must be in that form; where the page
        // marks no form around them, it must sit in the same stretch of the page; and a
        // button with no fields at all must at least be in a form.
        let page = self.case.page;
        let stretch = span_of(page, index);
        let fields: Vec<usize> = match (self.filled.is_empty(), stretch) {
            (false, _) => self.filled.clone(),
            (true, Some((start, end))) => (start..=end)
                .filter(|&i| snapshot::is_entry(&page.elements[i].role))
                .collect(),
            (true, None) => Vec::new(),
        };
        let form_at = |i: &usize| self.case.facts.of(&page.elements[*i].id)?.form.as_deref();
        let marked: Vec<&str> = fields.iter().filter_map(form_at).collect();
        let own = facts.and_then(|f| f.form.as_deref());
        let the_forms = if !marked.is_empty() {
            own.is_some_and(|own| marked.contains(&own))
        } else if fields.is_empty() {
            own.is_some()
        } else {
            stretch.is_some_and(|(start, end)| fields.iter().all(|i| (start..=end).contains(i)))
        };
        if !the_forms {
            return Err(Refusal::NotTheFormsButton);
        }
        // A step that put nothing into any form presses on the strength of nothing it did.
        // That is right for the button of a form the task filled in the step before, and
        // for the page's one form (a page with only its button). On a page with several
        // forms it would get any of their buttons pressed for a reply that asks for no
        // more than a press.
        let named = own.map(|own| vec![own.to_string()]).unwrap_or_default();
        let beside: Vec<(String, String)> = stretch
            .map(|(start, end)| (start..=end).map(|i| &page.elements[i]).filter(|e| snapshot::is_entry(&e.role)).map(|e| (e.role.clone(), e.name.clone())).collect())
            .unwrap_or_default();
        let before = self.case.before.filter(|before| before.is_this(&page.url, &named, &beside));
        if self.filled.is_empty() && self.forms != 1 && before.is_none() {
            return Err(Refusal::NotTheTasksForm);
        }
        // What the press may send is everything the task has typed on this site, in whichever
        // form and however long ago: a form keeps what is in it, and which form a value is in is
        // the page's to change.
        let host = host_of(page);
        let mut keys = self.entered.clone();
        keys.extend(self.case.before.into_iter().flat_map(|before| &before.typed).filter(|(on, _)| *on == host).map(|(_, key)| key.clone()));
        keys.sort_unstable();
        keys.dedup();
        if let Some(facts) = facts {
            placed(&page.url, facts, keys.iter())?;
            may_send(&keys, self.case.vault, facts)?;
        }
        self.press = Some(Press { control: action.control.clone(), form: facts.and_then(|f| f.form.clone()), keys });
        Ok(())
    }
}

/// Whether the page has an empty field that a detail could still go into: one the task may use, that has
/// not been typed yet ([`Filled`], after this step), and that the rules would let into it. For a task
/// that is not to be sent: whether another look at the page can bring anything.
pub fn has_room(case: &Case, filled: &Filled) -> bool {
    let host = host_of(case.page);
    let left: Vec<&str> = case.vault.keys().filter(|key| group(key).is_some_and(|group| case.scope.allows(group)) && !filled.typed.iter().any(|(on, typed)| *on == host && typed.split('.').next() == key.split('.').next() && (typed == key || key.starts_with("phone") || key.starts_with("dob")))).collect();
    // (One step for all of them, so that the page is looked at once.)
    let mut step = step_of(case, &[]);
    case.page.controls().filter(|el| el.role == "textbox" && el.value.trim().is_empty() && !filled.fields.contains(&(el.role.clone(), el.name.clone()))).any(|el| {
        left.iter().any(|key| step.entry(&Action { verb: "fill".into(), control: el.id.clone(), value: format!("${key}") }).is_ok())
    })
}

fn step_of<'a>(case: &'a Case<'a>, actions: &'a [Action]) -> Step<'a> {
    let form_of = |verbs: &[&str]| {
        actions
            .iter()
            .filter(|a| verbs.contains(&a.verb.as_str()))
            .find_map(|a| case.facts.of(&a.control).and_then(|f| f.form.as_deref()))
    };
    let form = form_of(&["click"]).or_else(|| form_of(&["fill", "select", "check"]));
    Step {
        case,
        has_form: has_form(case),
        form,
        filled: Vec::new(),
        values: 0,
        entered: Vec::new(),
        press: None,
        types: actions.iter().any(|action| matches!(action.verb.as_str(), "fill" | "select")),
        forms: forms_on(case),
        parts: OnceCell::new(),
        gives: actions.iter().filter(|action| matches!(action.verb.as_str(), "fill" | "select")).filter_map(|action| Some((action.control.as_str(), action.key()?))).collect(),
    }
}

/// Judge the actions of one step, in order: `Ok` for each that may be carried out. Buttons
/// are judged after everything else, whatever their place in the list, because whether a
/// button is the form's own depends on what was filled.
pub fn judge(case: &Case, actions: &[Action]) -> Vec<Result<(), Refusal>> {
    judge_step(case, actions).0
}

/// The same, with what the step put values into: the next step's [`Case::before`].
pub fn judge_step(case: &Case, actions: &[Action]) -> (Vec<Result<(), Refusal>>, Filled) {
    let mut step = step_of(case, actions);
    let mut verdicts: Vec<Result<(), Refusal>> = vec![Ok(()); actions.len()];
    for (verdict, action) in verdicts.iter_mut().zip(actions) {
        *verdict = match action.verb.as_str() {
            "fill" | "select" => {
                step.values += 1;
                step.entry(action)
            }
            "check" => step.tick(action),
            "click" | "done" | "fail" => Ok(()),
            _ => Err(Refusal::NotAnAction),
        };
    }
    for (verdict, action) in verdicts.iter_mut().zip(actions) {
        if action.verb == "click" {
            *verdict = step.press(action);
        }
    }
    let mut typed = case.before.map(|before| before.typed.clone()).unwrap_or_default();
    for key in &step.entered {
        let there = (host_of(case.page), key.clone());
        if !typed.contains(&there) {
            typed.push(there);
        }
    }
    let mut filled = Filled { url: case.page.url.clone(), typed, press: step.press.clone(), ..Filled::default() };
    for &index in &step.filled {
        let el = &case.page.elements[index];
        filled.fields.push((el.role.clone(), el.name.clone()));
        if let Some(form) = case.facts.of(&el.id).and_then(|f| f.form.clone()) {
            if !filled.forms.contains(&form) {
                filled.forms.push(form);
            }
        }
    }
    (verdicts, filled)
}
