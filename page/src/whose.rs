//! Whose part of a page a field is in.
//!
//! The vault has one person's details. A form often asks for more than one person's: an emergency
//! contact's phone, an employer's address, a second applicant's name. The model names the person's
//! own details in every one of them. So before a detail is typed, the device looks at what the field
//! is under: the headings, the legends of groups of fields and the bold lines above it, and what it is
//! called itself.
//!
//! Two sources say what is there. The page's own text ([`Page`]) has headings, named groups and bold
//! text. The look at the field in the browser ([`crate::facts::DomFacts::titles`]) also has the lines
//! that are a title only by how they are drawn, and what a person can read as the field's label. If
//! either says that a part is somebody else's, it is, and if they do not agree on the heading over a
//! field, nothing is typed there.
//!
//! Lists of who else there is never end. So they are the second check, and the first one asks the other
//! way round ([`Parts::is_open_to`]): where two parts of a page ask for the same kind of detail, or one of them says
//! that it is the person's, a part gets a detail only if its title says plainly that it is the
//! person's, with no word in it that is not on a short list of such words ([`is_plain`]).
//!
//! None of it leaves the device, and no reason or log has a word of it.
//!
//! The words are English. What no list of words can tell: a heading that is only somebody's name (most
//! of them), one in another language, and parts that are set apart by nothing but where they stand.

use std::cell::OnceCell;

use crate::another_time::{self, Times};
use crate::facts::{DomFacts, Facts, Title};
use crate::rules::Kind;
use crate::snapshot::{is_control, is_entry, Element, Page};
use crate::vault::Vault;
use crate::whose_words::{ANOTHER, BODIES, COMPANY, FIRST_NAMES, GLUE, GLUE_OF_BODIES, LIKELY, MAIN, NEUTRAL, OTHERS, OTHERS_IN_TITLES, ROLES, THINGS, TITLES, WEAK, YOU};

/// What a title says about the part under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Says {
    /// Another person's, or a company's.
    Theirs,
    /// The person's own, in so many words: "Your details".
    Yours,
    /// The part of the person the page is for, by what that person is there: "Patient", "Applicant".
    Role,
    /// The person's own, by what such a part is for: "Shipping address", "Sign in".
    Likely,
    /// The same, unless somebody else's part came just before: "Contact", "Home address".
    Weak,
    Nothing,
}

/// Whose a field is, by everything over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whose {
    Theirs,
    /// The person's own, by the title with this number, and by what it says.
    Own(usize, Says),
    NotSaid,
}

/// A field's place: whose it is, and the title it stands right under.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    whose: Whose,
    /// Every title that is over it, the nearest first.
    under: Vec<Under>,
}

/// A title over a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Under {
    at: usize,
    says: Says,
    /// Every word of it is on the short lists: it is plainly the person's, or says nothing of anybody.
    plain: bool,
    /// The same with the things a person has on a form: "Your order".
    of_a_thing: bool,
    /// It says "your", and then something that is on no list: "Your plumber".
    of_yours: bool,
    /// It has a word for somebody in it.
    of_somebody: bool,
    /// Which details it asks for as they were or will be: "Previous address".
    times: Times,
}

impl Place {
    fn part(&self) -> Option<usize> {
        self.under.first().map(|title| title.at)
    }

    fn is_under(&self, at: usize) -> bool {
        self.under.iter().any(|title| title.at == at)
    }
}

/// Why a detail is not typed into a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    SomebodyElses,
    NotSaidWhose,
    /// The part's own title does not show that it is the person's.
    TitleNotYours,
    /// The detail is asked for as it was or will be, or for a second one.
    AnotherTime,
    /// Another field of the form is likelier to be for the one the vault has.
    AnotherFits,
    /// The label says when the detail is for.
    ForACase,
    HeadingsDiffer,
}

/// A text's words, lower case and mostly in the singular.
pub(crate) fn words(text: &str) -> Vec<String> {
    let text = text.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'").replace("'s", " ").replace("s'", "s ");
    // (`emergencyContactName` and `emergency_contact_name` are taken apart before they get here.)
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| {
            let plural = word.len() > 3 && word.ends_with('s') && !["ss", "us", "is"].iter().any(|end| word.ends_with(end));
            let word = if plural { &word[..word.len() - 1] } else { word };
            match word {
                "spouses" => "spouse",
                "children" => "child",
                "organisation" => "organization",
                "dependant" => "dependent",
                "references" => "reference",
                "beneficiarie" => "beneficiary",
                "pharmacie" => "pharmacy",
                "companie" => "company",
                "traveller" => "traveler",
                "payor" => "payer",
                "addresse" => "address",
                "citie" => "city",
                "countrie" => "country",
                other => other,
            }
            .to_string()
        })
        .collect()
}

/// A text without what stands in brackets: "Policy holder (if not the patient)" is not the patient.
pub(crate) fn plain(text: &str) -> String {
    let mut depth = 0;
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' if depth > 0 => {
                depth -= 1;
                out.push(' ');
            }
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    if out.trim().is_empty() { text.to_string() } else { out }
}

fn names_another(words: &[String]) -> bool {
    let has = |word: &str| words.iter().any(|w| w == word);
    let pair = |one: &str, two: &str| words.windows(2).any(|pair| pair[0] == one && pair[1] == two);
    // ("Mother's Day" is nobody's part.)
    let day = has("day");
    if words.iter().any(|word| OTHERS.contains(&word.as_str()) && !(day && ["mother", "father", "parent"].contains(&word.as_str()))) || ["their", "his", "her", "them", "him"].iter().any(|word| has(word)) {
        return true;
    }
    // ("Emergency repairs" and an "emergency department" are none.)
    if has("emergency") && !["room", "department", "service", "repair", "care", "loan", "response", "support"].iter().any(|word| has(word)) {
        return true;
    }
    if pair("co", "applicant") || pair("co", "borrower") || pair("co", "signer") || pair("co", "buyer") || pair("co", "owner") || pair("co", "tenant") || pair("co", "insured") || pair("office", "use") || pair("family", "member") || pair("household", "member") || pair("care", "for") || pair("person", "you") || pair("people", "you") || pair("someone", "else") || has("behalf") || pair("authorized", "person") || pair("authorised", "person") || pair("account", "payable") || pair("contact", "in") && has("case") {
        return true;
    }
    if has("holder") && ["policy", "plan", "insurance"].iter().any(|word| has(word)) {
        return true;
    }
    // "Who should we call?" (A page asks a person how to reach that person with "how".)
    if ["who", "whom", "someone", "somebody"].iter().any(|word| has(word)) && ["contact", "call", "reach", "notify"].iter().any(|word| has(word)) {
        return true;
    }
    if ["billing", "technical", "administrative", "admin", "account", "legal"].iter().any(|kind| pair(kind, "contact")) && !has("your") {
        return true;
    }
    let another = words.iter().enumerate().any(|(at, word)| ANOTHER.contains(&word.as_str()) && words[at + 1..].iter().take(3).any(|word| ROLES.contains(&word.as_str()) || BODIES.contains(&word.as_str()) || word == "party"));
    // "Applicant 2", "Guest #3", "2nd driver".
    let numbered = words.windows(2).any(|pair| {
        let number = |word: &str| word.parse::<u32>().is_ok_and(|n| (2..100).contains(&n)) || matches!(word, "two" | "three" | "ii");
        ROLES.contains(&pair[0].as_str()) && number(&pair[1]) || ["2nd", "3rd", "4th"].contains(&pair[0].as_str()) && ROLES.contains(&pair[1].as_str())
    });
    another || numbered
}

/// Whether a title names a body by what the person has to do with it: "Pharmacy you are leaving", "The
/// school your child attends", "Your trusted dentist", "Where you work". It has "you" in it, and is
/// the body's. ("Your job application" is not.)
fn names_a_body_of_yours(words: &[String]) -> bool {
    let body = |word: &String| BODIES.contains(&word.as_str());
    let of_yours = words.iter().enumerate().any(|(at, word)| {
        let (before, after) = (&words[..at], &words[at + 1..]);
        match word.as_str() {
            "you" => before.iter().any(body) && !before.last().is_some_and(|word| ["about", "for", "with", "to"].contains(&word.as_str())),
            // "Your landlord before this one", but not "Your doctor appointment".
            "your" | "my" => {
                let goes_on = after.windows(2).any(|pair| body(&pair[0]) && ["before", "at", "who", "that", "which", "in", "near", "during", "when", "where", "if", "since", "until", "and", "or", "from", "on"].contains(&pair[1].as_str()));
                before.iter().any(body) && after.iter().any(body) || goes_on
            }
            _ => false,
        }
    });
    let has = |some: &[&str]| words.iter().any(|word| some.contains(&word.as_str()));
    let whose = |word: &String| YOU.contains(&word.as_str()) || MAIN.contains(&word.as_str());
    of_yours || has(&["where", "who", "whom"]) && has(&["you"]) && has(&["work", "study", "bank"]) || words.first().is_some_and(whose) && words.last().is_some_and(body)
}

/// Whether a title is about the other one of something ("The other vehicle", "Another address"), and
/// not only about more of the same ("Other information").
fn names_the_other(words: &[String]) -> bool {
    let more = [
        "than", "information", "info", "detail", "data", "question", "comment", "note", "option", "requirement", "service", "request", "preference", "reason", "document", "language", "skill", "condition", "allergy", "medication", "remark", "instruction", "matter", "way",
        "income", "expense", "asset", "offer", "product", "item", "topic", "setting",
    ];
    words.windows(2).any(|pair| ["other", "another"].contains(&pair[0].as_str()) && !more.contains(&pair[1].as_str()))
}

/// "If we cannot reach you", "When you are not available": somebody else is asked for then.
fn is_for_when_you_are_away(words: &[String]) -> bool {
    let has = |some: &[&str]| words.iter().any(|word| some.contains(&word.as_str()));
    let away = has(&["reach", "contact", "find", "available", "answer", "home", "around"]) && has(&["cannot", "not", "unable", "t", "couldn", "never"]) || has(&["unavailable", "unreachable", "absent", "away"]);
    has(&YOU) && away
}

/// What the page is called, by its title and its address: a heading that says just that is no company's
/// part of the page.
fn is_the_pages_own(page: &Page, title: &str) -> bool {
    let known = format!("{} {}", page.title, page.url).to_lowercase();
    let mut telling = words(title).into_iter().filter(|word| !COMPANY.contains(&word.as_str()) && word.len() > 2).peekable();
    telling.peek().is_some() && telling.all(|word| known.contains(&word))
}

fn is_number(word: &str) -> bool {
    word.parse::<u32>().is_ok()
}

fn of_the_person(word: &str) -> bool {
    [&YOU[..], &MAIN, &LIKELY, &WEAK, &NEUTRAL].iter().any(|list| list.contains(&word)) || is_number(word)
}

/// Whether every word of a title is on the short lists of words for the person, for what is asked of
/// a person, and of small words. One that is on none of them can be anybody.
fn is_plain(words: &[String]) -> bool {
    !words.is_empty() && words.iter().all(|word| of_the_person(word))
}

/// A title over a field, for [`place`].
fn under(at: usize, says: Says, title: &str) -> Under {
    let words = words(&plain(title));
    let known = |word: &String| of_the_person(word) || THINGS.contains(&word.as_str());
    let your = words.iter().position(|word| ["your", "my"].contains(&word.as_str()));
    let somebody = ["who", "whom", "whose", "somebody", "someone", "anybody", "anyone", "person", "child", "partner", "reference", "insured", "manager", "representative", "pet", "team"];
    Under {
        at,
        says,
        // (The person's own name says it too.)
        times: another_time::read(&self::words(title)),
        plain: is_plain(&words) || says == Says::Yours && your.is_none() && !words.iter().any(|word| YOU.contains(&word.as_str())),
        of_a_thing: words.iter().all(known),
        of_yours: your.is_some_and(|at| !words[at..].iter().all(known)) || words.iter().any(|word| word == "you") && !words.iter().all(known),
        of_somebody: names_another(&words) || words.iter().any(|word| somebody.contains(&word.as_str()) || OTHERS_IN_TITLES.contains(&word.as_str())),
    }
}

fn title_says(page: &Page, title: &str, vault: &Vault) -> Says {
    let title = &plain(title);
    let words = words(title);
    let has = |some: &[&str]| words.iter().any(|word| some.contains(&word.as_str()));
    if words.is_empty() {
        return Says::Nothing;
    }
    let small = |word: &str| [&BODIES[..], &GLUE, &GLUE_OF_BODIES, &MAIN].iter().any(|list| list.contains(&word)) || word.parse::<u32>().is_ok();
    if (names_another(&words) || has(&OTHERS_IN_TITLES)) && !has(&["portal"]) || has(&BODIES) && words.iter().all(|word| small(word)) {
        return Says::Theirs;
    }
    if names_a_body_of_yours(&words) || names_the_other(&words) || is_for_when_you_are_away(&words) {
        return Says::Theirs;
    }
    // A pupil's page that asks for a parent is mostly filled in by the parent, and the vault does not
    // say whose it is.
    if has(&["student", "pupil"]) && page.elements.iter().any(|element| element.role != "text" && self::words(&element.name).iter().any(|word| ["parent", "guardian", "mother", "father"].contains(&word.as_str()))) {
        return Says::Theirs;
    }
    // A name by itself: the person's own, somebody's, or a company's.
    let written: Vec<&str> = title.split_whitespace().map(|word| word.trim_matches(|c: char| !c.is_alphanumeric())).filter(|word| !word.is_empty()).collect();
    let capitals = written.iter().all(|word| word.chars().next().is_some_and(char::is_uppercase));
    let first = written.first().map(|word| word.to_lowercase()).unwrap_or_default();
    let last = written.last().map(|word| word.to_lowercase()).unwrap_or_default();
    let my_name: Vec<String> = vault.entries().iter().filter(|(key, _)| key.starts_with("name.")).flat_map(|(_, value)| value.split_whitespace()).map(str::to_lowercase).collect();
    if (2..=4).contains(&written.len()) && written.iter().all(|word| my_name.contains(&word.to_lowercase())) {
        return Says::Yours;
    }
    if (2..=4).contains(&written.len()) && capitals && (TITLES.contains(&first.as_str()) || written.len() < 4 && FIRST_NAMES.contains(&first.as_str())) {
        let mine = vault.entries().iter().filter(|(key, _)| key.starts_with("name.")).any(|(_, value)| value.split_whitespace().any(|part| written.iter().any(|word| word.eq_ignore_ascii_case(part) && word.len() > 1)));
        return if mine { Says::Yours } else if is_the_pages_own(page, title) { Says::Nothing } else { Says::Theirs };
    }
    if (2..=6).contains(&written.len()) && capitals && COMPANY.contains(&last.as_str()) && !is_the_pages_own(page, title) {
        return Says::Theirs;
    }
    let pair = |one: &str, two: &str| words.windows(2).any(|pair| pair[0] == one && pair[1] == two);
    // ("If you are employed" does not say that what follows is the person's.)
    // (Nor does "Your plumber": a word that is on no list can be anybody.)
    let known = words.iter().all(|word| of_the_person(word) || THINGS.contains(&word.as_str()));
    if has(&YOU) && known && words[0] != "if" {
        Says::Yours
    } else if has(&MAIN) && known {
        Says::Role
    } else if has(&LIKELY) || pair("log", "in") || pair("sign", "in") || pair("sign", "up") || pair("check", "out") {
        Says::Likely
    } else if has(&WEAK) {
        Says::Weak
    } else {
        Says::Nothing
    }
}

/// Whether a label says that the detail is of something that is on no list.
fn is_somebodys(label: &str) -> bool {
    let known = |word: &str| words(word).iter().all(|word| of_the_person(word) || THINGS.contains(&word.as_str()));
    let label = label.replace(['\u{2019}', '\u{2018}'], "'");
    let said: Vec<&str> = label.split_whitespace().collect();
    said.iter().enumerate().any(|(at, word)| {
        let whose = word.strip_suffix("'s").is_some_and(|word| !known(word) && !["that", "there", "here", "who"].contains(&word));
        let of = at > 0 && *word == "of" && said[at + 1..].iter().find(|word| !["the", "a", "an", "your", "my", "this"].contains(word)).is_some_and(|word| !known(word));
        whose || of
    })
}

/// Whether a field's own words say that it is another person's or a company's: "Emergency contact
/// name", "Employer phone". `kind` is the first word of the value's key.
fn label_is_anothers(label: &str, kind: &str) -> bool {
    // "Name as it is on your insurance card" is the person's.
    let label = plain(label).to_lowercase();
    let words = words(label.split(" as ").next().unwrap_or_default());
    let has = |some: &[&str]| words.iter().any(|word| some.contains(&word.as_str()));
    let bodies = [
        "employer", "insurance", "insurer", "payer", "doctor", "physician", "provider", "dentist", "therapist", "pharmacy", "clinic", "hospital", "practice", "landlord", "agent", "broker", "vendor", "supplier", "manager", "representative", "reference", "referee",
        "subscriber", "insured", "child", "partner", "school",
    ];
    if names_another(&words) || has(&bodies) || has(&["fax"]) && kind == "phone" {
        return true;
    }
    // (A work email is the person's; a company's name, address or telephone is not.)
    if has(&["company", "organization"]) && kind != "email" || has(&["business", "office"]) && kind == "address" {
        return true;
    }
    // "The plumber's phone", "Phone of the garage".
    is_somebodys(&label) || asks_who(&words) || kind != "address" && is_one_of_a_series(&words)
}

/// Whether a label or a hint asks who somebody is: "Who is the card for?", "The person to collect it".
/// ("Who are you?" asks the person.)
fn asks_who(words: &[String]) -> bool {
    let has = |some: &[&str]| words.iter().any(|word| some.contains(&word.as_str()));
    let pair = |one: &str, two: &str| words.windows(2).any(|pair| pair[0] == one && pair[1] == two);
    let the_person = pair("are", "you") || pair("you", "are") || pair("am", "i") || has(&["filling", "completing", "applying", "booking", "ordering", "writing", "speaking"]) && has(&["is"]) && !has(&["for"]);
    has(&["who", "whom", "whose", "somebody", "someone", "person"]) && !the_person && !pair("contact", "person")
}

/// Whether a label is one of a series past the first: "Name 2", "3. Name", "Email 2 of 3". (Not "Phone, 10
/// digits".)
fn is_one_of_a_series(words: &[String]) -> bool {
    let kind = |word: &String| ["name", "surname", "phone", "telephone", "mobile", "number", "email", "mail"].contains(&word.as_str());
    let past_the_first = |word: &String| word.parse::<u32>().is_ok_and(|n| (2..=30).contains(&n)) || ["two", "three", "four", "five", "ii", "iii", "iv", "2nd", "3rd", "4th", "5th", "b", "c", "d"].contains(&word.as_str());
    words.iter().enumerate().any(|(at, word)| past_the_first(word) && (at > 0 && kind(&words[at - 1]) && words.get(at + 1).is_none_or(|after| after == "of") || at == 0 && words.get(1).is_some_and(kind)))
}

/// A field's name or id in the page's markup, as words, where it says plainly whose it is.
fn markup_is_anothers(name: &str) -> bool {
    let words = markup_words(name);
    words.iter().any(|word| ["emergency", "spouse", "guarantor", "guardian", "beneficiary", "employer", "coapplicant", "referring", "physician", "policyholder"].contains(&word.as_str())) || words.windows(2).any(|pair| pair[0] == "co" && ["applicant", "borrower", "signer"].contains(&pair[1].as_str()))
}

/// `previousAddressCity` and `previous_address_city` as words.
fn markup_words(name: &str) -> Vec<String> {
    let mut apart = String::new();
    for c in name.chars() {
        if c.is_uppercase() {
            apart.push(' ');
        }
        apart.push(c);
    }
    words(&apart)
}

/// Roles that hold what is in them together, so that a title in one is no title of what is outside.
const HOLDS: [&str; 7] = ["group", "region", "form", "article", "dialog", "alertdialog", "tabpanel"];

/// A title in the page's text, with its number among the page's elements.
struct Over {
    at: usize,
    text: String,
    /// Lower is higher up: a heading's level, and 7 for a line that is only bold.
    rank: f64,
    /// For a group's name: whether the field is in that group.
    holds: Option<bool>,
    /// It is over the field, or it was, in a part that is closed again.
    open: bool,
    heading: bool,
}

/// The titles before the element at `index`, the nearest first.
fn titles(page: &Page, index: usize) -> Vec<Over> {
    let elements = &page.elements;
    let mut out = Vec::new();
    let mut depth = elements.get(index).map_or(0, |element| element.depth);
    // Whether an element holds the one at `index`: nothing between them is as far out as it is.
    let mut around = vec![false; index];
    for at in (0..index).rev() {
        around[at] = elements[at].depth < depth;
        depth = depth.min(elements[at].depth);
    }
    for at in (0..index).rev() {
        let element = &elements[at];
        let name = element.name.trim();
        if name.is_empty() {
            continue;
        }
        let holds = matches!(element.role.as_str(), "group" | "region" | "form" | "article" | "dialog" | "alertdialog" | "tabpanel").then_some(around[at]);
        let heading = element.role == "heading";
        let line = element.role == "strong" && is_a_line(elements, at) || element.role == "button" && is_open(element);
        if holds.is_none() && !heading && !line {
            continue;
        }
        let level = element.attrs.iter().find(|(key, _)| key == "level").and_then(|(_, level)| level.parse::<f64>().ok());
        let rank = if heading { level.unwrap_or(2.0) } else if holds.is_some() { 6.5 } else { 7.0 };
        out.push(Over { at, text: name.to_string(), rank, holds, open: holds.unwrap_or(true) && !closed(elements, &around, at), heading });
    }
    out
}

/// Whether a button says that the part of the page it opens is open.
fn is_open(button: &Element) -> bool {
    button.attrs.iter().any(|(name, _)| name.starts_with("expan"))
}

/// Whether the element is in a part of the page that ends before the field.
fn closed(elements: &[Element], around: &[bool], at: usize) -> bool {
    let mut depth = elements[at].depth;
    for i in (0..at).rev() {
        if elements[i].depth < depth {
            depth = elements[i].depth;
            if HOLDS.contains(&elements[i].role.as_str()) {
                return !around[i];
            }
        }
    }
    false
}

/// Whether bold text is a line of its own, and no word in a sentence and no field's label.
fn is_a_line(elements: &[Element], at: usize) -> bool {
    let of = |i: usize| elements.get(i).filter(|element| element.depth == elements[at].depth && element.role == "text");
    let in_a_sentence = at > 0 && of(at - 1).is_some() || of(at + 1).is_some();
    let labels = elements.get(at + 1).is_some_and(|next| is_control(&next.role) && next.name == elements[at].name) && !elements.get(at + 2).is_some_and(|after| is_entry(&after.role));
    !in_a_sentence && !labels
}

/// A title as [`place`] looks at it: its number, what it says, its rank, for a group's name whether it
/// holds the field, and whether it is still open there.
type Line = (Under, f64, Option<bool>, bool);

/// Whose the field is under these titles, the nearest first.
fn place(over: &[Line]) -> Place {
    let mut level = f64::INFINITY;
    let mut under = Vec::new();
    let mut own: Option<(usize, Says)> = None;
    let mut weak: Option<usize> = None;
    // What the last part before this one that said anything said.
    let mut beside: Option<Says> = None;
    let mut whose: Option<Whose> = None;
    for &(title, rank, holds, open) in over {
        let Under { at, says, .. } = title;
        let governs = open && (holds == Some(true) || holds.is_none() && rank < level);
        if governs {
            level = level.min(rank);
            under.push(title);
            if whose.is_some() {
                continue;
            }
            match says {
                // (A page that is called "Referral form" has a part for the patient too.)
                Says::Theirs if rank <= 1.0 && own.is_some_and(|(_, says)| says == Says::Role) => {}
                Says::Theirs => whose = Some(Whose::Theirs),
                _ if beside == Some(Says::Theirs) => {}
                Says::Yours if own.is_none() => whose = Some(Whose::Own(at, says)),
                Says::Role | Says::Likely => own = own.or(Some((at, says))),
                Says::Weak => weak = weak.or(Some(at)),
                _ => {}
            }
        } else if !under.is_empty() && own.is_none() && beside.is_none() && (rank == level || holds.is_some() || !open) && !matches!(says, Says::Weak | Says::Nothing) {
            beside = Some(says);
        }
    }
    let whose = whose.unwrap_or(match (own, beside, weak) {
        (Some((at, says)), ..) => Whose::Own(at, says),
        (None, Some(Says::Theirs), _) => Whose::Theirs,
        (None, _, Some(at)) => Whose::Own(at, Says::Weak),
        _ => Whose::NotSaid,
    });
    Place { whose, under }
}

fn place_in_text(page: &Page, index: usize, vault: &Vault) -> Place {
    place(&titles(page, index).iter().map(|over| (under(over.at, title_says(page, &over.text, vault), &over.text), over.rank, over.holds, over.open)).collect::<Vec<_>>())
}

fn place_in_look(page: &Page, titles: &[Title], vault: &Vault) -> Place {
    // (What a person cannot see says something still where it says that the part is another's.)
    let said = titles.iter().filter_map(|title| {
        let says = title_says(page, &title.text, vault);
        (title.seen || says == Says::Theirs).then_some((under(title.at, says, &title.text), title.rank, title.holds, title.open))
    });
    place(&said.collect::<Vec<_>>())
}

/// Whether the browser and the page's text have the same heading right over the field.
fn headings_agree(page: &Page, index: usize, facts: &DomFacts) -> bool {
    let (Some(seen), true) = (&facts.titles, facts.all_titles) else { return true };
    let in_text = titles(page, index).into_iter().find(|over| over.heading).map(|over| words(&over.text));
    let in_look = seen.iter().find(|title| title.heading && title.told).map(|title| words(&title.text));
    match (in_text, in_look) {
        (None, None) => true,
        // (The one has a hidden word, or an icon's, that the other leaves out.)
        (Some(one), Some(other)) => one.iter().all(|word| other.contains(word)) || other.iter().all(|word| one.contains(word)),
        _ => false,
    }
}

fn is_under_another_time(place: &Place, kind: &str) -> bool {
    for title in &place.under {
        if title.times.holds(kind) {
            return true;
        }
        if title.plain && matches!(title.says, Says::Yours | Says::Role | Says::Likely) {
            return false;
        }
    }
    false
}

/// Everything a field is called: on the page, and where a person can read it.
fn labels<'a>(element: &'a Element, facts: Option<&'a DomFacts>) -> impl Iterator<Item = &'a str> {
    let own = [Some(element.name.as_str()), Some(element.placeholder.as_str())];
    own.into_iter().chain([facts.and_then(|facts| facts.label.as_deref()), facts.map(|facts| facts.beside.as_str())]).flatten()
}

/// The kinds of detail that say whose a part is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asks {
    Name,
    Email,
    Phone,
    Address,
    Birth,
}

impl Asks {
    /// The first word of the keys of such values.
    fn kind(&self) -> &'static str {
        match self {
            Asks::Name => "name",
            Asks::Email => "email",
            Asks::Phone => "phone",
            Asks::Address => "address",
            Asks::Birth => "dob",
        }
    }
}

/// Words of a label that say nothing of which one is asked for.
const FILL: [&str; 34] = [
    "your", "my", "the", "a", "an", "of", "and", "or", "enter", "please", "contact", "optional", "required", "full", "legal", "complete", "patient", "applicant", "customer", "client", "current", "what", "is", "s", "as", "it", "on", "in", "for", "to", "we", "you", "call", "should",
];

impl Asks {
    /// The words for the kind itself.
    fn own_words(&self) -> &'static [&'static str] {
        match self {
            Asks::Name => &["name", "first", "last", "given", "family", "surname", "forename", "middle", "initial"],
            Asks::Email => &["email", "mail", "e", "address"],
            Asks::Phone => &["phone", "telephone", "tel", "number", "no"],
            Asks::Address => &["address", "street", "road", "line", "1", "2", "city", "town", "state", "province", "region", "county", "country", "zip", "postal", "postcode", "code", "apartment", "apt", "suite", "unit", "floor", "house", "number"],
            Asks::Birth => &["date", "birth", "birthday", "born", "dob", "day", "month", "year", "mm", "dd", "yy", "yyyy", "when", "were"],
        }
    }

    /// Which of a kind's details a label asks for: a first name is none with a last one. `None` where it
    /// does not say.
    fn which(&self, label: &[String]) -> Option<&'static str> {
        let has = |some: &[&str]| label.iter().any(|word| some.contains(&word.as_str()));
        match self {
            Asks::Email | Asks::Phone => Some("one"),
            // ("Name on the card" is asked for beside the name, and is the same.)
            Asks::Name if has(&["card"]) && has(&["on", "holder"]) || has(&["cardholder"]) => Some("card"),
            Asks::Name if has(&["first", "last"]) && !(has(&["first"]) && has(&["last"])) => Some(if has(&["first"]) { "first" } else { "last" }),
            Asks::Name if has(&["given", "forename"]) => Some("first"),
            Asks::Name if has(&["family", "surname"]) => Some("last"),
            Asks::Name if has(&["middle", "initial"]) => Some("middle"),
            Asks::Name => Some("whole"),
            Asks::Address if has(&["apartment", "apt", "suite", "unit", "floor"]) || has(&["2"]) && has(&["address", "line"]) => Some("second line"),
            Asks::Address if has(&["city", "town"]) => Some("city"),
            Asks::Address if has(&["zip", "postal", "postcode"]) => Some("code"),
            // ("Country/region" is a country.)
            Asks::Address if has(&["country"]) => Some("country"),
            Asks::Address if has(&["state", "province", "region", "county"]) => Some("state"),
            Asks::Address if has(&["address", "street", "road"]) => Some("street"),
            Asks::Address => None,
            Asks::Birth => match (has(&["day"]), has(&["month"]), has(&["year"])) {
                (true, false, false) => Some("day"),
                (false, true, false) => Some("month"),
                (false, false, true) => Some("year"),
                _ => Some("date"),
            },
        }
    }

    /// How likely a field is the one for the vault's value, by what its label says beside the kind
    /// itself; less is likelier.
    fn likely(&self, label: &[String]) -> (u8, Vec<String>) {
        let more: Vec<String> = label.iter().filter(|word| !self.own_words().contains(&word.as_str()) && !FILL.contains(&word.as_str())).cloned().collect();
        let has = |some: &[&str]| more.iter().any(|word| some.contains(&word.as_str()));
        let rank = match () {
            _ if more.is_empty() => 0,
            _ if has(&["work", "office", "business", "company", "job"]) => 4,
            _ if has(&["mobile", "cell", "cellphone", "personal", "private", "main", "primary", "preferred"]) => 1,
            _ if has(&["home", "landline", "house"]) => 2,
            _ => 3,
        };
        (rank, more)
    }
}

/// Whether a label is a sentence with a condition in it, outside of its brackets: "Phone in case we have
/// questions". ("When were you born?" has none, nor "Middle name, if any" nor "What should we call you?")
fn has_a_condition(label: &str) -> bool {
    let words = words(&plain(label));
    let word = |at: usize| words.get(at).map_or("", String::as_str);
    words.iter().enumerate().any(|(at, said)| match said.as_str() {
        "if" => !["any", "applicable", "available", "known"].contains(&word(at + 1)) && !(word(at + 1) == "you" && word(at + 2) == "have" && matches!(word(at + 3), "one" | "it" | "any" | "")),
        "case" => at > 0 && ["in", "just"].contains(&word(at - 1)),
        "when" => !words.iter().any(|word| word == "born" || word == "birth"),
        "should" => at == 0 || ["you", "anything", "something", "the", "this", "that"].contains(&word(at + 1)),
        "unless" | "whenever" | "otherwise" | "instead" => true,
        _ => false,
    })
}

/// A field of the page, for [`Parts::is_open_to`].
struct Field {
    /// Where it is among the elements of the model's page, or `None` for one that is not on it.
    index: Option<usize>,
    /// Its number among all fields, in the page's order.
    order: usize,
    form: Option<String>,
    /// The title it stands under, by the page's text and by the look.
    part: (Option<usize>, Option<Option<usize>>),
    place: Place,
    asks: Vec<Asks>,
    theirs: bool,
}

/// The page with what the device has read of its fields.
pub(crate) struct Parts<'a> {
    /// The page the actions name controls of.
    page: &'a Page,
    facts: &'a Facts,
    vault: &'a Vault,
    /// Each control's place, by the page's text and by the look.
    places: Vec<Option<(Place, Option<Place>)>>,
    fields: Vec<Field>,
    second_person: OnceCell<bool>,
}

/// How a birth date is called, in the languages forms are most often in.
const BORN: [&str; 12] = ["birth", "bday", "d.o.b", "geburt", "naissance", "nacimiento", "nascita", "nascimento", "geboorte", "födelse", "fødsel", "urodzenia"];

/// What of a person's details a field asks for.
fn asks(element: &Element, facts: Option<&DomFacts>) -> Vec<Asks> {
    if !is_entry(&element.role) || facts.is_some_and(|facts| !facts.visible || facts.kind == "password") {
        return Vec::new();
    }
    let text = format!("{} {} {}", element.name, element.placeholder, facts.map_or("", |facts| facts.autocomplete.as_str())).to_lowercase();
    // (Any date may be a birth date's by its kind alone.)
    let born = BORN.iter().chain(&["born", "dob"]).any(|word| text.contains(word));
    let kinds = [(Asks::Name, Kind::Name), (Asks::Email, Kind::Email), (Asks::Phone, Kind::Phone), (Asks::Address, Kind::Address), (Asks::Birth, Kind::Birth)];
    kinds.into_iter().filter(|(asks, kind)| kind.fits(element, facts) && (*asks != Asks::Birth || born)).map(|(asks, _)| asks).collect()
}

/// Whether a field asks for what another one before it asks for already: "Confirm your email".
fn asks_again(element: &Element) -> bool {
    words(&format!("{} {}", element.name, element.placeholder)).iter().any(|word| ["confirm", "confirmation", "repeat", "again", "retype", "reenter", "verify", "re"].contains(&word.as_str()))
}

impl<'a> Parts<'a> {
    pub fn new(page: &'a Page, facts: &'a Facts, vault: &'a Vault) -> Parts<'a> {
        let mut parts = Parts { page, facts, vault, places: Vec::new(), fields: Vec::new(), second_person: OnceCell::new() };
        parts.places = page.elements.iter().enumerate().map(|(index, element)| (element.is_live_control() && element.role != "button" && element.role != "link").then(|| parts.look(index))).collect();
        let whole = facts.whole().unwrap_or(page);
        for (order, element) in whole.elements.iter().enumerate().filter(|(_, element)| element.is_live_control() && is_entry(&element.role) && !asks_again(element)) {
            let index = page.elements.iter().position(|own| own.is_live_control() && own.target == element.target);
            let seen = index.and_then(|index| parts.of(index));
            let mut asks = asks(element, seen);
            // (A field for an email far from the form is mostly a newsletter's.)
            asks.retain(|asks| index.is_some() || *asks != Asks::Email);
            if asks.is_empty() {
                continue;
            }
            let (text, look) = index.map_or_else(|| (place_in_text(whole, order, vault), None), |index| parts.places(index));
            let theirs = text.whose == Whose::Theirs || look.as_ref().is_some_and(|look| look.whose == Whose::Theirs);
            // (A part for an earlier address is known not to be the present one's.)
            let elsewhen = |asks: &Asks| {
                let kind = asks.kind();
                is_under_another_time(&text, kind) || look.as_ref().is_some_and(|look| is_under_another_time(look, kind))
            };
            let theirs = theirs || asks.iter().all(elsewhen);
            let part = (text.part(), look.as_ref().map(Place::part));
            parts.fields.push(Field { index, order, form: seen.and_then(|facts| facts.form.clone()), part, place: look.unwrap_or(text), asks, theirs });
        }
        parts
    }

    /// Whether the part a field is in may have a detail of the person's, by what the page's other parts
    /// ask for.
    ///
    /// Two parts that ask for the same kind of detail are about two people or places, and so are two of
    /// which one says that it is the person's. Then the other has to say so as plainly. Where no part
    /// asks for what another does, only a title of "your" something that is on no list holds a detail
    /// back. A page's own title says nothing plainly ("Register for camp"). A part right under it is
    /// the person's where every other part is known to be somebody else's, and the title has no word
    /// for somebody.
    fn is_open_to(&self, index: usize) -> bool {
        let Some(mine) = self.fields.iter().find(|field| field.index == Some(index)) else { return true };
        let same_form = |other: &&Field| mine.form.is_none() || other.form.is_none() || mine.form == other.form;
        let all: Vec<&Field> = self.fields.iter().filter(same_form).collect();
        let others: Vec<&Field> = all.iter().copied().filter(|field| field.part != mine.part).collect();
        let twice = |some: &[&Field]| some.iter().enumerate().any(|(at, one)| some[at + 1..].iter().any(|two| one.part != two.part && one.asks.iter().any(|asks| two.asks.contains(asks))));
        // A title over every part tells none from the others.
        let over_all = |at: usize| all.iter().all(|field| field.place.is_under(at));
        let nearest = mine.place.under.first();
        if others.is_empty() {
            // One part, under whatever title: but for "Your plumber" itself.
            return !nearest.is_some_and(|title| title.of_yours && !title.of_a_thing && title.says == Says::Nothing && self.begins_with_your(index));
        }
        let plainly = |field: &Field| {
            let mut under = field.place.under.iter().enumerate().filter(|(at, title)| *at == 0 || !over_all(title.at)).map(|(_, title)| title).peekable();
            if under.peek().is_none() {
                return false;
            }
            for title in under {
                if !title.plain {
                    return false;
                }
                if matches!(title.says, Says::Yours | Says::Role | Says::Likely) {
                    return true;
                }
            }
            true
        };
        // One that says it outright, or that is plainly the person's and asks for a name.
        let says_so = |field: &&Field| !field.theirs && plainly(field) && (field.asks.contains(&Asks::Name) || field.place.under.first().is_some_and(|title| matches!(title.says, Says::Yours | Says::Role)));
        if twice(&all) {
            let known: Vec<&Field> = all.iter().copied().filter(|field| !field.theirs).collect();
            let the_pages_own = nearest.is_none_or(|title| over_all(title.at) && !title.of_somebody && !title.of_yours);
            return plainly(mine) || the_pages_own && !twice(&known) && others.iter().all(|other| other.theirs && other.order > mine.order);
        }
        if others.iter().any(says_so) {
            // ("Your order" beside "Your details" is no second person's.)
            return plainly(mine) || nearest.is_some_and(|title| title.of_a_thing) || nearest.is_none();
        }
        !nearest.is_some_and(|title| title.of_yours && !title.of_a_thing)
    }

    /// Whether the title right over the field begins with "your": "Your plumber", and not "Reserve your
    /// place by the lake".
    fn begins_with_your(&self, index: usize) -> bool {
        let title = |place: &Place| place.part();
        let (text, look) = self.places(index);
        let (page, at) = self.whole(index);
        let by_text = title(&text).and_then(|_| titles(page, at).into_iter().find(|over| Some(over.at) == title(&text)).map(|over| over.text));
        let by_look = look.as_ref().and_then(title).and_then(|at| self.of(index)?.titles.as_ref()?.iter().find(|title| title.at == at).map(|title| title.text.clone()));
        [by_text, by_look].into_iter().flatten().any(|text| words(&plain(&text)).first().is_some_and(|word| ["your", "my"].contains(&word.as_str())))
    }

    /// The whole page, and where the control at `index` of the model's page is in it.
    fn whole(&self, index: usize) -> (&Page, usize) {
        let target = &self.page.elements[index].target;
        self.facts
            .whole()
            .and_then(|whole| whole.elements.iter().position(|element| element.is_live_control() && element.target == *target).map(|at| (whole, at)))
            .unwrap_or((self.page, index))
    }

    fn of(&self, index: usize) -> Option<&DomFacts> {
        self.facts.of(&self.page.elements[index].id)
    }

    /// The field's place by the page's text and by the look.
    fn places(&self, index: usize) -> (Place, Option<Place>) {
        self.places.get(index).cloned().flatten().unwrap_or_else(|| self.look(index))
    }

    fn look(&self, index: usize) -> (Place, Option<Place>) {
        let (page, at) = self.whole(index);
        let look = self.of(index).and_then(|facts| facts.titles.as_ref()).map(|titles| place_in_look(page, titles, self.vault));
        (place_in_text(page, at, self.vault), look)
    }

    /// Whether the control asks for the detail as it was or will be: by a title over it, up to one that
    /// says plainly that the part is the person's, or by what it is called.
    fn is_of_another_time(&self, index: usize, kind: &str) -> bool {
        let (text, look) = self.places(index);
        let facts = self.of(index);
        is_under_another_time(&text, kind)
            || look.is_some_and(|look| is_under_another_time(&look, kind))
            || labels(&self.page.elements[index], None).take(1).chain(facts.and_then(|facts| facts.label.as_deref())).chain(facts.map(|facts| facts.beside.as_str())).any(|label| another_time::read(&words(label)).holds(kind))
            || facts.is_some_and(|facts| [&facts.name, &facts.id].iter().any(|name| markup_words(name).iter().any(|word| ["previous", "prev", "former", "prior", "maiden"].contains(&word.as_str()))))
    }

    /// Whether the control is another person's or a company's, by anything that says so.
    pub fn is_anothers(&self, index: usize, kind: &str) -> bool {
        let (element, facts) = (&self.page.elements[index], self.of(index));
        self.is_in_anothers_part(index)
            || labels(element, facts).any(|label| label_is_anothers(label, kind))
            || facts.is_some_and(|facts| markup_is_anothers(&facts.name) || markup_is_anothers(&facts.id))
    }

    /// Whether the control is in another person's or a company's part of the page.
    pub fn is_in_anothers_part(&self, index: usize) -> bool {
        let (text, look) = self.places(index);
        text.whose == Whose::Theirs || look.is_some_and(|look| look.whose == Whose::Theirs)
    }

    /// The field's place, by the look where there is one: a title a person cannot see gives no leave.
    fn place(&self, index: usize) -> Place {
        let (text, look) = self.places(index);
        look.unwrap_or(text)
    }

    fn same_part(&self, one: usize, other: usize) -> bool {
        let ((one, one_look), (other, other_look)) = (self.places(one), self.places(other));
        let part = |place: Place| place.part();
        part(one) == part(other) && one_look.map(part) == other_look.map(part)
    }

    /// Whether the page says anywhere that it is about more than one person.
    fn has_a_second_person(&self) -> bool {
        *self.second_person.get_or_init(|| self.is_about_two())
    }

    fn is_about_two(&self) -> bool {
        let page = self.facts.whole().unwrap_or(self.page);
        let named = |element: &Element| (element.role == "heading" || element.role == "strong" || HOLDS.contains(&element.role.as_str())) && !element.name.is_empty();
        let titles: Vec<&str> = page.elements.iter().filter(|element| named(element)).map(|element| element.name.as_str()).collect();
        let looked = self.page.controls().filter_map(|control| self.facts.of(&control.id)?.titles.as_ref()).flatten().map(|title| title.text.as_str());
        let mut all: Vec<&str> = titles.into_iter().chain(looked).collect();
        all.sort_unstable();
        all.dedup();
        // "Party A" and "Party B", "Person 1" and "Person 2".
        let numbered = |title: &str| {
            let words = words(title);
            let (last, rest) = words.split_last()?;
            (!rest.is_empty() && (last.len() == 1 || last.parse::<u32>().is_ok())).then(|| rest.join(" "))
        };
        let mut series: Vec<String> = all.iter().filter_map(|title| numbered(title)).collect();
        let several = series.len();
        series.sort_unstable();
        series.dedup();
        series.len() < several
            || all.iter().any(|title| title_says(page, title, self.vault) == Says::Theirs)
            || page.controls().any(|control| is_entry(&control.role) && label_is_anothers(&control.name, "name"))
    }

    /// Whether anything says that a date is a birth date: what the field is called, by the page, in its
    /// markup or where a person reads it, or the title right over it. A day, a month and a year that stand
    /// side by side are called by what stands before the first of them.
    pub fn asks_for_a_birth_date(&self, index: usize) -> bool {
        let (element, facts) = (&self.page.elements[index], self.of(index));
        let born = |text: &str| {
            let text = text.to_lowercase();
            BORN.iter().any(|word| text.contains(word)) || words(&text).iter().any(|word| ["dob", "born"].contains(&word.as_str()))
        };
        if labels(element, facts).any(born) || facts.is_some_and(|facts| [&facts.name, &facts.id, &facts.autocomplete].iter().any(|text| born(text) || markup_words(text).iter().any(|word| word == "dob"))) {
            return true;
        }
        let (page, at) = self.whole(index);
        let (text, look) = self.places(index);
        let title = |number: Option<usize>| titles(page, at).into_iter().find(|over| Some(over.at) == number).is_some_and(|over| born(&over.text));
        let in_look = |number: Option<usize>| facts.and_then(|facts| facts.titles.as_ref()).is_some_and(|titles| titles.iter().any(|title| Some(title.at) == number && born(&title.text)));
        if title(text.part()) || look.is_some_and(|look| in_look(look.part())) {
            return true;
        }
        let a_part = |text: &str| words(text).iter().all(|word| ["day", "month", "year", "date", "mm", "dd", "yyyy", "select", "choose"].contains(&word.as_str()));
        if !a_part(&element.name) {
            return false;
        }
        page.elements[..at].iter().rev().take(12).find(|before| !before.name.trim().is_empty() && !a_part(&before.name)).is_some_and(|before| !is_control(&before.role) && born(&before.name))
    }

    /// Whether another field is the likelier one for the one value the vault has of this kind: the plain
    /// "Phone" before "Mobile", that before "Home phone", and any before "Work phone"; the plain "Name"
    /// before "Badge name"; of two as likely ("Player 1 name", "Player 2 name"), the first. One that is
    /// asked for alone is taken for the vault's, whatever it is called.
    ///
    /// Names, addresses and birth dates are held against those of the same part, a first name against
    /// first names and a city against cities. Telephone numbers and emails are held against all of the
    /// form's, but for the same question in two parts of the person's own ("Phone" for the order and
    /// "Phone" for the delivery), which has the same answer.
    fn has_a_better_field(&self, index: usize, kind: &str) -> bool {
        let whole = self.facts.whole().unwrap_or(self.page);
        let Some(mine) = self.fields.iter().find(|field| field.index == Some(index)) else { return false };
        let Some(asks) = mine.asks.iter().copied().find(|asks| asks.kind() == kind) else { return false };
        let label = |field: &Field| {
            let element = &whole.elements[field.order];
            words(if element.name.trim().is_empty() { &element.placeholder } else { &element.name })
        };
        let anywhere = matches!(asks, Asks::Phone | Asks::Email);
        let (which, (rank, more)) = (asks.which(&label(mine)), asks.likely(&label(mine)));
        let same_form = |other: &&Field| mine.form.is_none() || other.form.is_none() || mine.form == other.form;
        let is_out = |other: &Field| other.index.is_some_and(|index| self.is_anothers(index, kind) || self.is_of_another_time(index, kind) || self.is_for_a_case(index));
        let others = self.fields.iter().filter(|other| other.order != mine.order && !other.theirs && other.asks.contains(&asks)).filter(same_form);
        others.filter(|other| anywhere || other.part == mine.part && which.is_some() && asks.which(&label(other)) == which).filter(|other| !is_out(other)).any(|other| {
            let (theirs, said) = asks.likely(&label(other));
            let as_good = theirs == rank && other.order < mine.order && (said != more || other.part == mine.part);
            theirs < rank || as_good
        })
    }

    /// Whether the field's label is a sentence with a condition in it: "Email to use if you lose access".
    /// What it asks for is not simply the person's present detail.
    fn is_for_a_case(&self, index: usize) -> bool {
        let shown = self.of(index).and_then(|facts| facts.label.as_deref());
        [Some(self.page.elements[index].name.as_str()), shown].into_iter().flatten().any(has_a_condition)
    }

    /// Whether the detail with this key may go into the field at `index`. `asks` says whether another
    /// field asks for the same detail: by its kind, or because the model gives it the same one.
    pub fn may_have(&self, index: usize, key: &str, asks: impl Fn(usize) -> Option<bool>) -> Result<(), Held> {
        let kind = key.split('.').next().unwrap_or_default();
        if !["name", "email", "phone", "address", "dob"].contains(&kind) {
            return Ok(());
        }
        if self.is_of_another_time(index, kind) {
            return Err(Held::AnotherTime);
        }
        if self.is_anothers(index, kind) {
            return Err(Held::SomebodyElses);
        }
        if self.is_for_a_case(index) {
            return Err(Held::ForACase);
        }
        let (page, at) = self.whole(index);
        if self.of(index).is_some_and(|facts| !headings_agree(page, at, facts)) {
            return Err(Held::HeadingsDiffer);
        }
        if !self.is_open_to(index) {
            return Err(Held::TitleNotYours);
        }
        if self.has_a_better_field(index, kind) {
            return Err(Held::AnotherFits);
        }
        // The same detail, asked for again.
        let label = |index: usize| {
            let element = &self.page.elements[index];
            words(&plain(if element.name.trim().is_empty() { &element.placeholder } else { &element.name }))
        };
        let own_label = label(index);
        let again = |words: &[String]| words.iter().any(|word| ["confirm", "confirmation", "repeat", "again", "retype", "reenter", "verify", "re"].contains(&word.as_str()));
        let mine = self.place(index);
        // What says that a field is the person's own, and does not stand over the other one too.
        let own = |place: &Place, other: &Place| match place.whose {
            Whose::Own(at, says) if !other.is_under(at) && (says != Says::Weak || !self.has_a_second_person()) => Some(says),
            _ => None,
        };
        for (other, element) in self.page.elements.iter().enumerate() {
            if other == index || !element.is_live_control() || !is_entry(&element.role) {
                continue;
            }
            let Some(same_key) = asks(other) else { continue };
            let theirs = label(other);
            let same_label = theirs == own_label && !own_label.is_empty();
            let same_part = self.same_part(index, other);
            if again(&own_label) || again(&theirs) || !(same_label || same_key && !same_part) || self.is_anothers(other, kind) || self.is_of_another_time(other, kind) {
                continue;
            }
            let place = self.place(other);
            let allowed = match (own(&mine, &place), own(&place, &mine)) {
                // ("Patient" and "Member", or "Patient" and "Your details": two people, and nobody
                // says which of them the vault is of.)
                (Some(Says::Role), Some(Says::Role | Says::Yours)) | (Some(Says::Yours), Some(Says::Role)) => false,
                (Some(_), _) => true,
                (None, Some(_)) => false,
                (None, None) => index < other && (same_part && matches!(mine.whose, Whose::Own(..)) || !self.has_a_second_person()),
            };
            if !allowed {
                return Err(Held::NotSaidWhose);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn says(title: &str) -> Says {
        let page = Page { url: "https://portal.example/x".into(), title: "Harbor Supplies: form".into(), elements: vec![] };
        let vault = Vault::new(vec![("name.full".into(), "Maria Asante".into())]).unwrap();
        title_says(&page, title, &vault)
    }

    #[test]
    fn titles_of_somebody_elses_part() {
        for title in [
            "Person to notify", "In case of an emergency, who should we call?", "Secondary contact", "Contact at your company", "Supervisor details",
            "Previous landlord", "Business details", "Your business", "School information", "Primary care physician", "PCP", "GP", "Your GP",
            "GP details", "Referred by", "Reference 1", "Billing company", "Accounts payable", "Buyer's agent", "Power of attorney", "Next-of-kin",
            "Person 2", "Adult 2", "Child 1", "Second parent", "Other parent", "Send to a friend", "Gift recipient", "Deliver to someone else",
            "Applicant's employer", "Employment history", "Work history", "Household members", "Family member", "Additional driver", "Landlord/Agent",
            "Registered agent", "Defendant", "Victim", "Other driver", "Other party", "Third party", "Traveller 2", "Deceased",
            "The person you care for", "Your child", "Your pet", "About your employer", "Who referred you?", "Sponsor", "Coach", "Veterinarian",
            "Health insurance", "Insurance provider", "Policy information", "Subscriber information", "Insured's information", "Carrier",
            "Alternate contact", "Backup contact", "Trusted person", "Authorized person", "Pickup person", "Additional contact", "Contact 2",
            "Family doctor", "Attending physician", "Your doctor", "Midwife", "Dependents", "Dependant details", "Children", "Parent",
            "Legal representative", "Proxy", "Care team", "Current employer", "Most recent employer", "Company", "Organisation",
            "Company information", "Billing contact", "Technical contact", "Seller", "Vendor details", "Roommate 1", "Co-Applicant Information",
            "Joint applicant", "Partner", "Partner's details", "Husband", "Person responsible for payment", "Responsible party",
            "Financially responsible person", "Policy holder", "Policyholder details", "Primary insurance", "Secondary insurance", "Ex-spouse",
            "Neighbour", "Neighbor", "Relative not living with you", "Personal reference", "Professional references", "Hiring manager", "Recruiter",
            "Donor in memory of", "In honor of", "Attendee 2", "Guest 2", "Emergency Contact #1", "Notify", "Someone we can call", "Doctor's office",
            "Clinic details", "Hospital", "Pharmacy information",
            "About the person you are booking for", "On behalf of", "Pharmacy you are leaving", "The doctor you see", "Company you work for", "School you attended", "Where you work", "Where do you work?", "Who do you work for?", "The practice you're registered with",
            "The school your child attends", "Your trusted dentist", "Your last employer", "Patient's previous dentist", "The other vehicle", "Another household", "Other vehicles involved", "If we cannot reach you", "If we can't contact you", "When you are not available", "While you're away",
            "Your previous landlord", "Your landlord before this one", "The therapist treating you", "The insurer that covers you", "Your old school", "Vendor you bought it from",
            "Tidewater Ltd", "Meridian Holdings LLC", "Dr. Greta Lindahl", "Laura Reyes",
        ] {
            assert_eq!(says(title), Says::Theirs, "{title}");
        }
    }

    #[test]
    fn titles_that_are_no_such_thing() {
        for title in [
            "Personal information", "Patient information", "Applicant", "Primary applicant", "Applicant 1", "Your details", "About you",
            "Contact information", "Contact details", "Contact us", "Mailing address", "Home address", "Shipping address", "Billing address",
            "Billing details", "Payment", "Account", "Sign in", "Create account", "Register", "Demographics", "Identification", "General information",
            "Basic information", "Step 1: You", "Main contact", "Primary contact", "Guest details", "Passenger 1", "Lead traveler", "Driver",
            "Member", "Tenant", "Customer details", "Delivery details", "Who are you?", "Get in touch", "Book a table", "Reservation details",
            "Appointment details", "Medical history", "Consent", "Signature", "Additional information", "Other information", "Other details",
            "Preferences", "Newsletter", "Request a quote", "Get a car insurance quote", "Apply for a job", "Job application",
            "Employment application", "Doctor appointment", "Book a doctor", "Find a pharmacy", "Contact our sales team", "Company registration",
            "Create a business account", "Hospital registration form", "Welcome to Springfield Clinic", "Schedule a visit", "Request a callback",
            "Event registration", "School enrolment", "Volunteer sign-up", "Donate", "Checkout", "Order summary", "Shipping", "Delivery",
            "Your order", "Emergency room check-in", "Insurance eligibility", "Visit details", "Mother's Day special", "Father's Day offers",
            "How can we contact you?", "Tell us who you are", "Business class booking", "Imani Asante", "Customer support", "Work with us",
            "Join our team", "Partner with us", "Parent portal", "School of Medicine", "Agent login", "Provider login",
            "Your job application", "Book with your doctor online", "Other questions", "Any other comments", "If you are employed", "How do we reach you?", "Your business account", "Your address", "Your doctor appointment", "Your insurance quote", "Your home", "Your occupation", "Where do you live?", "Harbor Supplies Ltd", "Maria Asante", "Dr. Asante", "Größe & Straße", "Datos personales",
        ] {
            assert_ne!(says(title), Says::Theirs, "{title}");
        }
        assert_eq!([says("Your details"), says("Patient"), says("Shipping address"), says("Contact"), says("Details")], [Says::Yours, Says::Role, Says::Likely, Says::Weak, Says::Nothing]);
    }

    #[test]
    fn what_a_field_is_called() {
        for (label, kind) in [
            ("Emergency contact name", "name"), ("Doctor's name", "name"), ("Employer phone", "phone"), ("Company address", "address"), ("Company phone", "phone"), ("Fax number", "phone"), ("The plumber's phone", "phone"), ("Phone of the garage", "phone"), ("Name of the venue", "name"),
            ("Who is the card for?", "name"), ("The person who collects it", "name"), ("Whose name goes on the badge", "name"), ("Name 2", "name"), ("3. Name", "name"), ("Name #4", "name"), ("Email 2 of 3", "email"), ("2nd name", "name"), ("Name B", "name"), 
            ("Their phone number", "phone"), ("Guest 2 first name", "name"), ("Parent or guardian name", "name"), ("Policy holder's date of birth", "dob"), ("Second contact's phone", "phone"), ("Mother's maiden name", "name"),
        ] {
            assert!(label_is_anothers(label, kind), "{label}");
        }
        for (label, kind) in [
            ("First name", "name"), ("Email address", "email"), ("Work email", "email"), ("Company email", "email"), ("Address line 2", "address"), ("Second line of the address", "address"), ("Apartment, suite, unit or other", "address"),
            ("Name as it is on your insurance card", "name"), ("Name (as your employer has it)", "name"), ("Mobile phone", "phone"), ("Guest 1 first name", "name"), ("Your phone", "phone"), ("Telefon", "phone"), ("Full name", "name"), ("What's your name?", "name"), ("Who are you?", "name"), ("Who is filling this in?", "name"), ("Contact person", "name"), ("Name 1", "name"), ("Phone, 10 digits", "phone"), ("Name on the card", "name"), ("Address 2", "address"), ("Date of birth", "dob"), ("Country of residence", "address"), ("Patient's first name", "name"),
        ] {
            assert!(!label_is_anothers(label, kind), "{label}");
        }
        for label in ["Email to use if you lose access", "Phone in case we have questions", "Phone, when you are abroad", "Should you be late: phone", "Address, unless you pick it up", "Name to use instead"] {
            assert!(has_a_condition(label), "{label}");
        }
        for label in ["Email", "When were you born?", "Middle name, if any", "Second line (if you have one)", "Address line 2, if you have one", "What should we call you?", "Phone (we call only if there is a question)", "Where should we send it?", "In which city do you live?"] {
            assert!(!has_a_condition(label), "{label}");
        }
        assert!(markup_is_anothers("emergencyContactName") && markup_is_anothers("spouse_phone") && !markup_is_anothers("firstName") && !markup_is_anothers("form-parent-email"));
    }
}
