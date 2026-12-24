//! A notice about cookies that lies over a page: found in the snapshot, and the one button that
//! may be pressed to be rid of it. By fixed rules on the device, with no model and nothing sent.
//!
//! **Of this, only what marks a yes is in use** ([`mark`]): no build for users clears a notice away
//! yet (`Task::notice` of the library).
//!
//! In this order: a button that rejects, one that takes the necessary ones only, one that closes
//! the notice. **Never one that accepts or agrees**, whatever else its words say, and nothing
//! outside the notice. Where there is none of the three, the notice stays and the task says that
//! it lies over the form ([`Notice::press`] is `None`).
//!
//! The same holds for what the model asks for: every control of a notice that is none of the three
//! is marked when the page is read ([`mark`]), and the rules refuse to press or tick it
//! ([`crate::rules::Refusal::SaysYesForYou`]), whether or not notices are cleared away.
//!
//! What counts as such a notice: a part of the page with no field to fill in, that speaks of
//! cookies or of one's consent in words of its own (a link to a cookie policy is none), and has a
//! button that says yes or no to it. A dialog may have a button to close it and no other. So a
//! page's footer, an invitation to accept or decline, a newsletter's window, and a page that is
//! about cookies are none.

use crate::snapshot::{Element, Page, TYPED};

/// A notice about cookies on a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Notice<'a> {
    /// The button to press, if the notice has one that may be, and what it does.
    pub press: Option<(&'a Element, Way)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Way {
    Reject,
    NecessaryOnly,
    Close,
}

/// The most elements a notice that is no dialog has: more than that is a page.
const MOST: usize = 60;

/// What a notice speaks of. (Beside the languages' own words for it, "cookie" is one in most.)
const SUBJECT: [&str; 12] = [
    "cookie", "consent", "gdpr", "my personal information", "my personal data", "your privacy", "tracking technolog", "consentement", "einwilligung", "datenschutzeinstellung", "consentimiento", "consenso",
];
/// The ones that are about cookies and nothing else, and what a dialog may say in their place. ("By
/// continuing you consent to our terms" is on many a page whose button is the one to press.)
const COOKIES: [&str; 5] = ["cookie", "gdpr", "tracking technolog", "my personal information", "my personal data"];
const OF_A_DIALOG: [&str; 4] = ["your privacy", "your personal data", "your personal information", "consent to use"];
/// A document that a form asks one to agree to, and no cookies: "I agree to the Terms and the Cookie
/// Policy" is on many a form too.
const DOCUMENTS: [&str; 10] = ["cookie policy", "cookies policy", "cookie policies", "cookie notice", "cookies notice", "cookie statement", "cookie-richtlinie", "cookie richtlinie", "privacy policy", "privacy notice"];
/// The ones of [`ACCEPTS`] that any form's button may say as well.
const ANY_FORMS: [&str; 7] = ["continue", "yes", "confirm", "save", "submit", "enable", "ok"];
/// How the name of a button begins that says no.
const REJECTS: [&str; 22] = [
    "reject", "decline", "refuse", "deny", "disagree", "do not accept", "don't accept", "don’t accept", "i do not accept", "do not consent", "opt out", "continue without accepting", "no, thanks", "no thanks",
    "ablehnen", "alle ablehnen", "refuser", "tout refuser", "continuer sans accepter", "rechazar", "rifiuta", "alles afwijzen",
];
/// What may follow it, word by word. A name with any other word in it may say yes to something as
/// well ("Reject personalization and accept analytics", "Reject and subscribe"), and is left alone.
const AFTER_REJECTS: [&str; 78] = [
    "all", "any", "every", "everything", "the", "these", "them", "of", "to", "a", "cookie", "cookies", "tracking", "trackers", "technologies", "optional", "additional", "other", "others", "non", "nonessential", "unnecessary", "essential", "necessary", "required",
    "strictly", "and", "close", "continue", "proceed", "sale", "sharing", "my", "personal", "data", "information", "targeted", "advertising", "consent",
    "alle", "alles", "und", "nicht", "optionale", "optionalen", "notwendige", "notwendigen", "cookies", "schließen", "weiter", "tout", "tous", "toutes", "les", "et", "non", "essentiels", "nécessaires", "fermer", "continuer",
    "todas", "todo", "las", "los", "opcionales", "y", "cerrar", "continuar", "tutti", "tutto", "i", "e", "chiudi", "continua", "niet", "noodzakelijke", "en", "sluiten",
];
/// A button for the necessary ones has one of the first and one of the second, and beside them only
/// words of the third: any other may name some that are not necessary.
const NECESSARY: [&str; 14] = ["necessary", "essential", "required", "essentials", "notwendige", "notwendigen", "erforderliche", "erforderlichen", "nécessaires", "essentiels", "necesarias", "esenciales", "necessari", "noodzakelijke"];
const ONLY: [&str; 9] = ["only", "just", "nur", "uniquement", "seulement", "solo", "sólo", "soltanto", "alleen"];
const BESIDE_NECESSARY: [&str; 48] = [
    "accept", "allow", "use", "enable", "keep", "save", "confirm", "agree", "to", "i", "with", "the", "cookie", "cookies", "strictly", "technically", "and", "close", "continue", "proceed", "unbedingt",
    "technisch", "akzeptieren", "zulassen", "erlauben", "verwenden", "und", "schließen", "accepter", "autoriser", "utiliser", "les", "et", "continuer", "aceptar", "permitir", "usar", "las", "y", "continuar", "accetta", "usa", "e", "accepteren", "toestaan", "gebruiken", "en", "doorgaan",
];
/// The whole name of a button that closes something, or how one begins, and what may follow.
const CLOSES: [&str; 12] = ["close", "dismiss", "hide this", "×", "✕", "✖", "x", "schließen", "fermer", "cerrar", "chiudi", "sluiten"];
const AFTER_CLOSES: [&str; 26] = [
    "this", "the", "cookie", "cookies", "consent", "privacy", "notice", "banner", "bar", "dialog", "window", "message", "popup", "pop", "up", "modal", "overlay", "button", "preference", "preferences", "center", "centre", "settings", "alert", "panel", "policy",
];
/// A name with one of these says yes to a notice, or may.
const ACCEPTS: [&str; 24] = [
    "accept", "agree", "allow", "consent", "enable", "continue", "ok", "okay", "got it", "understand", "yes", "confirm", "save", "submit", "akzeptieren", "zustimmen", "erlauben", "einverstanden", "accepter", "autoriser", "aceptar",
    "permitir", "accetta", "akkoord",
];

fn worded(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Whether a text has these words, each from a word's beginning.
fn has(text: &str, words: &str) -> bool {
    text.match_indices(words).any(|(at, _)| !text[..at].chars().next_back().is_some_and(char::is_alphanumeric))
}

/// What follows these words, whole, where a text begins with them.
fn after<'a>(text: &'a str, words: &str) -> Option<&'a str> {
    text.strip_prefix(words).filter(|rest| !rest.chars().next().is_some_and(char::is_alphanumeric))
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty())
}

/// What pressing a button of this name does about the notice; `None` for one that is left alone:
/// that says yes to anything, or has a word in it that is not known to say nothing of the kind.
fn way(name: &str) -> Option<Way> {
    let name = worded(name);
    let follows = |begins: &[&str], may: &[&str]| begins.iter().filter_map(|begins| after(&name, begins)).any(|rest| words(rest).all(|word| may.contains(&word)));
    if follows(&REJECTS, &AFTER_REJECTS) {
        return Some(Way::Reject);
    }
    let any = |of: &[&str]| words(&name).any(|word| of.contains(&word));
    if any(&NECESSARY) && any(&ONLY) && words(&name).all(|word| NECESSARY.contains(&word) || ONLY.contains(&word) || BESIDE_NECESSARY.contains(&word)) {
        return Some(Way::NecessaryOnly);
    }
    follows(&CLOSES, &AFTER_CLOSES).then_some(Way::Close)
}

fn accepts(name: &str) -> bool {
    ACCEPTS.iter().any(|words| has(name, words))
}

fn is_button(element: &Element) -> bool {
    element.role == "button" && !element.target.is_empty() && !element.has_attr("disabled")
}

/// Whether an element speaks of one of these in words of its own.
fn speaks(element: &Element, of: &[&str]) -> bool {
    let own = !matches!(element.role.as_str(), "link" | "button" | "/url");
    own && of.iter().any(|words| has(&worded(&element.name), words) || has(&worded(&element.value), words))
}

/// Where the part of the page under the element `at` is, if it is a notice about cookies.
fn notice_at(all: &[Element], at: usize) -> Option<std::ops::Range<usize>> {
    let top = &all[at];
    let end = all[at + 1..].iter().position(|element| element.depth <= top.depth).map_or(all.len(), |after| at + 1 + after);
    let inside = &all[at + 1..end];
    let dialog = matches!(top.role.as_str(), "dialog" | "alertdialog");
    if inside.is_empty() || (!dialog && inside.len() > MOST) || matches!(top.role.as_str(), "contentinfo" | "navigation" | "main") {
        return None;
    }
    if inside.iter().any(|element| TYPED.contains(&element.role.as_str()) || matches!(element.role.as_str(), "combobox" | "listbox")) {
        return None;
    }
    if !std::iter::once(top).chain(inside).any(|element| speaks(element, &SUBJECT)) {
        return None;
    }
    let mut buttons = inside.iter().filter(|element| is_button(element));
    let answers = buttons.clone().any(|button| matches!(way(&button.name), Some(Way::Reject | Way::NecessaryOnly)) || accepts(&worded(&button.name)));
    (answers || dialog && buttons.any(|button| way(&button.name).is_some())).then_some(at + 1..end)
}

/// A text without the names of documents in it.
fn no_document(text: &str) -> String {
    DOCUMENTS.iter().fold(worded(text), |text, document| text.replace(document, " "))
}

/// The notices on a page, whose every yes is marked: each smallest part of it that is one, and the
/// one that is cleared away. It has to speak of cookies themselves, in words that are no box's to
/// tick, and to have a button that answers it: more than is asked of a notice that is only looked
/// for, since a form's own last button must not be taken for one.
fn notices(page: &Page) -> Vec<std::ops::Range<usize>> {
    let all: Vec<_> = (0..page.elements.len()).filter_map(|at| notice_at(&page.elements, at)).collect();
    let smallest = |notice: &std::ops::Range<usize>| !all.iter().any(|other| other != notice && other.start >= notice.start && other.end <= notice.end);
    let mut notices: Vec<_> = all.iter().filter(|notice| smallest(notice)).cloned().collect();
    notices.extend(best(page).map(|(range, _)| range));
    notices.retain(|notice| {
        // (With the element that it is all under, whose own name may say it.)
        let whole = &page.elements[notice.start - 1..notice.end];
        let dialog = whole[0].role.ends_with("dialog");
        let of_cookies = whole.iter().filter(|element| !matches!(element.role.as_str(), "link" | "button" | "/url" | "checkbox" | "radio" | "switch")).any(|element| {
            let said = [no_document(&element.name), no_document(&element.value)];
            let says = |of: &[&str]| of.iter().any(|words| said.iter().any(|said| has(said, words)));
            says(&COOKIES) || dialog && says(&OF_A_DIALOG)
        });
        let answers = whole.iter().filter(|element| is_button(element)).any(|button| {
            let name = worded(&button.name);
            matches!(way(&name), Some(Way::Reject | Way::NecessaryOnly)) || ACCEPTS.iter().filter(|words| !ANY_FORMS.contains(words)).any(|words| has(&name, words)) || dialog && ["ok", "yes"].contains(&name.as_str())
        });
        of_cookies && answers
    });
    notices
}

/// The notice that lies over the page, if there is one.
pub fn on(page: &Page) -> Option<Notice<'_>> {
    best(page).map(|(_, notice)| notice)
}

fn best(page: &Page) -> Option<(std::ops::Range<usize>, Notice<'_>)> {
    let all = &page.elements;
    let mut found: Option<(std::ops::Range<usize>, Notice)> = None;
    for range in (0..all.len()).filter_map(|at| notice_at(all, at)) {
        let buttons = all[range.clone()].iter().filter(|element| is_button(element));
        // (The first of the best: a notice has its buttons in the order it wants them seen.)
        let press = buttons.filter_map(|button| Some((button, way(&button.name)?))).min_by_key(|(_, way)| *way);
        // The smallest part of the page that is one: what is around it is not the notice's. But a
        // part of it that has only the yes, or only some of the buttons, is not the whole.
        let better = found.as_ref().is_none_or(|(before, notice)| match (notice.press, press) {
            (None, Some(_)) => true,
            (Some((_, before)), Some((_, now))) if now != before => now < before,
            (Some(_), None) => false,
            _ => range.len() < before.len(),
        });
        if better {
            found = Some((range, Notice { press }));
        }
    }
    found
}

/// Mark what says yes to a notice about cookies, or may ([`Element::says_yes`]): in each notice every
/// button and box but the ones that reject, take the necessary ones only or close it, and anywhere a
/// button that accepts cookies by its own name. What agrees to a site's documents is a form's own.
pub fn mark(page: &mut Page) {
    let notices = notices(page);
    for (at, element) in page.elements.iter_mut().enumerate() {
        let name = no_document(&element.name);
        let inside = notices.iter().any(|notice| notice.contains(&at));
        let by_itself = element.role == "button" && accepts(&name) && (has(&name, "cookie") || has(&name, "tracking"));
        let answers = matches!(element.role.as_str(), "button" | "checkbox" | "radio" | "switch") && way(&element.name).is_none();
        element.says_yes = answers && (inside || by_itself);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::parse;

    fn page(tree: &str) -> Page {
        parse(&format!("- Page URL: https://shop.example/signup\n```yaml\n{tree}\n```"))
    }

    const FORM: &str = "- main [ref=m1]:\n  - heading \"Sign up\" [level=1] [ref=m2]\n  - textbox \"Email\" [ref=m3]\n  - button \"Create account\" [ref=m4]\n- contentinfo [ref=m5]:\n  - link \"Cookie policy\" [ref=m6]\n  - button \"Cookie settings\" [ref=m7]\n  - button \"Do not sell my personal information\" [ref=m8]";

    /// The button that is pressed on a form's page with this over it, by its name.
    fn pressed(notice: &str) -> Option<Option<(String, Way)>> {
        let page = page(&format!("{FORM}\n{notice}"));
        on(&page).map(|notice| notice.press.map(|(button, way)| (button.name.clone(), way)))
    }

    fn some(name: &str, way: Way) -> Option<Option<(String, Way)>> {
        Some(Some((name.to_string(), way)))
    }

    /// Notices in shapes that real pages have, with words made up.
    #[test]
    fn the_notices_of_real_pages() {
        // An alert's dialog with all four, the one to close it first.
        let four = "- alertdialog \"Notice\" [ref=n1]:\n  - generic [ref=n2]:\n    - button \"Close this notice\" [ref=n3]: ×\n    - document [ref=n4]:\n      - generic [ref=n5]:\n        - text: With your consent, we use cookies. By clicking Accept, you agree.\n        - link \"COOKIE POLICY\" [ref=n6]\n    - generic [ref=n7]:\n      - button \"Manage preferences\" [ref=n8]\n      - generic [ref=n9]:\n        - button \"Reject\" [ref=n10]\n        - button \"Accept\" [ref=n11]";
        assert_eq!(pressed(four), some("Reject", Way::Reject));
        // A dialog of switches that has to be confirmed or closed.
        let switches = "- dialog \"Shop - Do Not Process My Personal Information\" [active] [ref=n1]:\n  - button \"Close\" [ref=n2]\n  - generic [ref=n3]:\n    - paragraph [ref=n4]: I want to opt-out of the sale of my personal data.\n    - switch \"I want to opt-out\" [ref=n5]\n    - button \"CONFIRM\" [ref=n6]";
        assert_eq!(pressed(switches), some("Close", Way::Close));
        // One that is no dialog, at the foot of the page.
        let foot = "- generic [ref=n1]:\n  - paragraph [ref=n2]: We use cookies to make this site work.\n  - generic [ref=n3]:\n    - button \"Use necessary cookies only\" [ref=n4]\n    - button \"Allow all cookies\" [ref=n5]\n    - button \"Close\" [ref=n6]";
        assert_eq!(pressed(foot), some("Use necessary cookies only", Way::NecessaryOnly));
        // One that takes a yes and nothing else is left alone, and known.
        for only in ["Accept", "OK", "Got it!", "I agree", "Allow all", "Accept and close", "Reject and subscribe", "Akzeptieren"] {
            assert_eq!(pressed(&format!("- region \"Cookies\" [ref=n1]:\n  - paragraph [ref=n2]: We use cookies.\n  - button \"{only}\" [ref=n3]\n  - button \"Accept all\" [ref=n4]\n  - button \"Settings\" [ref=n5]")), Some(None), "{only}");
        }
    }

    #[test]
    fn what_a_button_does_by_its_name() {
        for (name, does) in [
            ("Reject all", Some(Way::Reject)), ("DECLINE  ALL", Some(Way::Reject)), ("Reject additional cookies", Some(Way::Reject)), ("I do not accept", Some(Way::Reject)), ("Continue without accepting", Some(Way::Reject)), ("Alle ablehnen", Some(Way::Reject)), ("Tout refuser", Some(Way::Reject)),
            ("Accept only essential cookies", Some(Way::NecessaryOnly)), ("Nur notwendige Cookies", Some(Way::NecessaryOnly)), ("Only necessary", Some(Way::NecessaryOnly)),
            ("×", Some(Way::Close)), ("Close", Some(Way::Close)), ("Dismiss banner", Some(Way::Close)), ("Close consent notice", Some(Way::Close)),
            ("Reject all and continue", Some(Way::Reject)), ("Reject all non-essential cookies", Some(Way::Reject)), ("Opt out of the sale of my personal information", Some(Way::Reject)), ("Decline & close", Some(Way::Reject)), ("Accept strictly necessary cookies only", Some(Way::NecessaryOnly)),
            // One name that says both.
            ("Reject personalization and accept analytics", None), ("Reject some, allow the rest", None), ("Decline ads, keep analytics", None), ("Reject all but marketing", None), ("Reject all except advertising cookies", None), ("Reject all but tracking cookies", None), ("Reject only necessary cookies", None), ("Only essential and analytics", None), ("Accept only essential and marketing cookies", None), ("Not only necessary", None), ("Close, I agree", None), ("Close and save my choices", None),
            ("Accept", None), ("Accept essential and marketing cookies", None), ("Agree and close", None), ("Close and accept all", None), ("Necessary cookies", None), ("Manage preferences", None), ("Closest store", None), ("Rejected orders", None), ("Reject & subscribe", None), ("OK", None), ("", None), ("Disallow", None),
        ] {
            assert_eq!(way(name), does, "{name:?}");
        }
    }

    /// What is no notice about cookies is left alone, whatever its buttons are called.
    #[test]
    fn what_is_no_notice() {
        assert_eq!(pressed(""), None, "a form's page with the usual links in its footer");
        for (what, tree) in [
            ("an invitation", "- dialog \"Invitation\" [ref=n1]:\n  - paragraph [ref=n2]: Dana invites you to a team.\n  - button \"Accept\" [ref=n3]\n  - button \"Decline\" [ref=n4]"),
            ("a newsletter's window", "- dialog \"Newsletter\" [ref=n1]:\n  - paragraph [ref=n2]: By signing up you consent to our mails.\n  - textbox \"Email\" [ref=n3]\n  - button \"Close\" [ref=n4]"),
            ("a link to the policy beside a choice", "- generic [ref=n1]:\n  - link \"Cookie policy\" [ref=n2]\n  - button \"Decline\" [ref=n3]\n  - button \"Accept\" [ref=n4]"),
            ("a part of the page with a way to close it", "- generic [ref=n1]:\n  - paragraph [ref=n2]: Our cookies are baked daily.\n  - button \"Close\" [ref=n3]"),
            ("a button that is switched off", "- region \"Cookies\" [ref=n1]:\n  - paragraph [ref=n2]: We use cookies.\n  - button \"Reject\" [disabled] [ref=n3]"),
        ] {
            assert_eq!(pressed(tree), None, "{what}");
        }
        // A whole page about them, as a site's own settings are.
        let long: String = (0..70).map(|at| format!("\n  - paragraph [ref=p{at}]: Cookies are small files.")).collect();
        assert_eq!(pressed(&format!("- generic [ref=n1]:{long}\n  - button \"Reject all\" [ref=n2]\n  - button \"Accept all\" [ref=n3]")), None);
    }

    /// Nothing outside the notice: a button of the page around it that would do as well is not
    /// taken, though the page speaks of cookies through the notice.
    #[test]
    fn only_the_notices_own_buttons() {
        let tree = "- generic [ref=n0]:\n  - generic [ref=n1]:\n    - paragraph [ref=n2]: We use cookies.\n    - button \"Accept\" [ref=n3]\n    - button \"Close\" [ref=n4]\n  - generic [ref=n5]:\n    - button \"Close menu\" [ref=n6]";
        assert_eq!(pressed(tree), some("Close", Way::Close));
    }
    /// What the model may not press or tick, by name: of the page's own buttons none, unless its name
    /// accepts cookies.
    #[test]
    fn what_says_yes_is_marked() {
        let marked = |notice: &str| {
            let mut page = page(&format!("{FORM}\n{notice}"));
            mark(&mut page);
            page.elements.iter().filter(|element| element.says_yes).map(|element| element.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(marked(""), [] as [&str; 0]);
        let notice = "- region \"Cookies\" [ref=n1]:\n  - paragraph [ref=n2]: We use cookies.\n  - checkbox \"Analytics\" [ref=n5]\n  - button \"Reject all\" [ref=n3]\n  - button \"Accept all\" [ref=n4]\n  - button \"Settings\" [ref=n6]\n  - button \"Close\" [ref=n7]";
        assert_eq!(marked(notice), ["Analytics", "Accept all", "Settings"]);
        // Two of them, and one whose words are not beside its button.
        let second = "- dialog \"Your privacy\" [ref=k1]:\n  - button \"Got it\" [ref=k2]";
        assert_eq!(marked(&format!("{notice}\n{second}")), ["Analytics", "Accept all", "Settings", "Got it"]);
        assert_eq!(marked("- generic [ref=n1]:\n  - button \"Accept all cookies\" [ref=n2]\n  - button \"Continue\" [ref=n3]"), ["Accept all cookies"]);
        // The page's own button beside a notice.
        let beside = "- generic [ref=k0]:\n  - generic [ref=n1]:\n    - paragraph [ref=n2]: We use cookies.\n    - button \"Accept\" [ref=n3]\n  - generic [ref=n4]:\n    - button \"Continue\" [ref=n5]";
        assert_eq!(marked(beside), ["Accept"]);
        // The last page of a form, whose button is the one to press, and whose box is the one to tick.
        for (words, button) in [
            ("paragraph [ref=n2]: By continuing you consent to our terms.", "Continue"),
            ("paragraph [ref=n2]: By continuing you agree to our Terms, our Privacy Policy and our Cookie Policy.", "Agree and continue"),
            ("paragraph [ref=n2]: By signing in you agree to our terms and to our use of cookies.", "Continue"),
            ("checkbox \"I agree to the Terms and the Cookie Policy\" [ref=n2]", "Accept"),
            ("checkbox \"I accept the terms and cookies\" [ref=n2]", "Agree and create account"),
        ] {
            for part in ["generic", "dialog \"Create your account\""] {
                assert_eq!(marked(&format!("- {part} [ref=n1]:\n  - {words}\n  - button \"{button}\" [ref=n3]")), [] as [&str; 0], "{words}");
            }
        }
        // Dialogs that ask for the same in other words.
        for words in ["shop.example asks for your consent to use your personal data to show ads.", "We value your privacy.", "We and our partners store cookies."] {
            assert_eq!(marked(&format!("- dialog [ref=n1]:\n  - paragraph [ref=n2]: {words}\n  - button \"Consent\" [ref=n3]\n  - button \"Manage options\" [ref=n4]")), ["Consent", "Manage options"], "{words}");
        }
    }
}
