//! What a task's wording asks for, and what it says not to do.
//!
//! A task is read for its words, in English, and not for its meaning. So that a refusal in it is not
//! taken for a wish ("don't use my phone number" has the word "phone" in it), its text is split in
//! two here: the stretches a "not", a "without" or an "except" rules, and the rest. Where a sentence
//! can be read both ways, a stretch counts as ruled out: a field that stays empty can be filled by
//! hand, and a form that was sent cannot be called back.

/// A task's words, split.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Wording {
    /// The words of what it asks for, lower case, a space around each. A `|` stands where a stretch
    /// was taken out, so that no phrase is read across it.
    pub does: String,
    /// The stretches it rules out, in the same form.
    pub not: Vec<String>,
    /// All of its words, in the same form.
    pub all: String,
    /// It says not to send the form, or that somebody else will.
    pub unsent: bool,
}

#[derive(Clone, Debug)]
struct Word {
    text: String,
    /// What stands between it and the word before: nothing, a comma or its like, or a sentence's end.
    after: Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd)]
enum Gap {
    None,
    Pause,
    End,
}

/// The words of a sentence that begin something new after a comma.
const COMMANDS: [&str; 40] = [
    "use", "fill", "enter", "type", "give", "put", "add", "include", "submit", "send", "press", "click", "continue", "sign", "log", "register", "create", "check", "tick", "choose", "select", "just", "only", "please", "go",
    "finish", "complete", "make", "order", "pay", "buy", "book", "take", "write", "set", "keep", "save", "update", "ship", "deliver",
];

/// The same, of filling and not of sending.
const FILLING: [&str; 17] = ["use", "fill", "enter", "type", "give", "put", "add", "include", "sign", "log", "register", "create", "choose", "select", "take", "write", "set"];

fn words(task: &str) -> Vec<Word> {
    let text = task.to_lowercase().replace(['\u{2019}', '\u{2018}', '`'], "'");
    let text = text.replace("can't", "can not").replace("won't", "will not").replace("shan't", "shall not").replace("n't", " not").replace("'ll", " will").replace("'m ", " am ").replace("e-mail", "email");
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Word> = Vec::new();
    let (mut word, mut gap) = (String::new(), Gap::None);
    for (at, &c) in chars.iter().enumerate() {
        if c.is_alphanumeric() {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            push(&mut out, std::mem::take(&mut word), gap);
            gap = Gap::None;
        }
        let ends = |c: char| matches!(c, '!' | '?' | ';' | '\n');
        // (A point within `acme.example` ends no sentence, and a list goes on after its colon.)
        let stop = ends(c) || c == '.' && chars.get(at + 1).is_none_or(|next| !next.is_alphanumeric());
        let listed = c == '\n' && chars[..at].iter().rev().find(|c| **c != ' ').is_some_and(|c| matches!(c, ':' | ','));
        let here = match c {
            _ if listed => Gap::None,
            _ if stop => Gap::End,
            ',' | '(' | ')' | '\u{2013}' | '\u{2014}' => Gap::Pause,
            '-' if chars.get(at + 1).is_none_or(|next| next.is_whitespace()) => Gap::Pause,
            _ => Gap::None,
        };
        if here > gap {
            gap = here;
        }
    }
    if !word.is_empty() {
        push(&mut out, word, gap);
    }
    out
}

fn push(out: &mut Vec<Word>, word: String, after: Gap) {
    let word = match word.as_str() {
        "dont" => ["do", "not"].as_slice(),
        "doesnt" => &["does", "not"],
        "shouldnt" => &["should", "not"],
        "mustnt" => &["must", "not"],
        "isnt" => &["is", "not"],
        "cannot" | "cant" => &["can", "not"],
        "ill" => &["i", "will"],
        _ => {
            // "E mail" is one word, and "log-in" two as it is.
            if word == "mail" && after == Gap::None && out.last().is_some_and(|before| before.text == "e") {
                out.last_mut().expect("just looked at").text = "email".into();
                return;
            }
            out.push(Word { text: word, after });
            return;
        }
    };
    for (at, part) in word.iter().enumerate() {
        out.push(Word { text: part.to_string(), after: if at == 0 { after } else { Gap::None } });
    }
}

/// The texts of `words`, for a look at the words after a place.
fn next<'a>(words: &'a [Word], at: usize) -> &'a str {
    words.get(at).map_or("", |word| word.text.as_str())
}

/// Where the stretch ends that a "not" at `from` rules: at the sentence's end, at a "but", or where a
/// comma is followed by something else to do.
fn end_of(words: &[Word], from: usize, without: bool) -> usize {
    let mut at = from + 1;
    while at < words.len() {
        let word = words[at].text.as_str();
        let then = next(words, at + 1);
        let new = words[at].after == Gap::End
            || excepts(words, at)
            || at > from + 1 && matches!(word, "but" | "however" | "instead" | "though" | "although" | "then")
            || words[at].after == Gap::Pause && (COMMANDS.contains(&word) || word == "and" && FILLING.contains(&then) || matches!(word, "i" | "with" | "using"))
            // "Without my number and send it": a "without" rules no command.
            || without && word == "and" && COMMANDS.contains(&then);
        if new {
            break;
        }
        at += 1;
    }
    at
}

/// Whether an exception begins at `at`: what follows "nothing but" or "don't use anything except" is
/// asked for.
fn excepts(words: &[Word], at: usize) -> bool {
    let (word, then) = (next(words, at), next(words, at + 1));
    matches!(word, "except" | "besides") || word == "other" && then == "than" || word == "apart" && then == "from" || word == "but" && at > 0 && matches!(next(words, at - 1), "nothing" | "anything" | "none")
}

/// Where the clause begins that the word at `at` is in: for "my phone number must not be used".
fn start_of(words: &[Word], at: usize) -> usize {
    let mut from = at;
    while from > 0 && words[from].after == Gap::None && !matches!(words[from].text.as_str(), "but" | "then") {
        from -= 1;
    }
    let from = if matches!(words[from].text.as_str(), "but" | "then") { from + 1 } else { from };
    // "Use my email and my phone must not be used": what was asked for before it stays asked for.
    let asked = (from..at).find(|i| COMMANDS.contains(&words[*i].text.as_str()));
    match asked {
        Some(asked) => (asked..at).find(|i| words[*i].text == "and").map_or(asked, |and| and + 1),
        None => from,
    }
}

const LEFT: [&str; 7] = ["out", "blank", "empty", "alone", "off", "unfilled", "untouched"];

/// The stretches of the task that are ruled out, as places among its words.
fn ruled_out(words: &[Word]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while at < words.len() {
        let (word, then, before) = (next(words, at), next(words, at + 1), if at > 0 { next(words, at - 1) } else { "" });
        let forward = |without: bool| (at, end_of(words, at, without));
        let stretch = match word {
            // "Don't forget my phone number", "not only".
            "not" | "never" if matches!(then, "forget" | "skip" | "omit" | "miss" | "hesitate" | "fail" | "only" | "just" | "leave") => {
                let twice = matches!(then, "only" | "just" | "forget" | "hesitate" | "fail" | "miss" | "skip" | "omit");
                // ("Don't leave my phone out" asks for it; "don't leave the page" is a plain "not".)
                let left = then == "leave" && (at + 2..end_of(words, at, false)).any(|i| LEFT.contains(&next(words, i)));
                if twice || left {
                    at += 2;
                    continue;
                }
                Some(forward(false))
            }
            "not" | "never" => {
                let passive = matches!(before, "should" | "must" | "is" | "are" | "shall" | "may" | "can" | "will" | "does" | "need" | "needs" | "to") || matches!(then, "needed" | "required" | "necessary" | "used" | "shared");
                let told = at > 1 && matches!(next(words, at - 2), "you" | "i" | "we" | "it") || before == "to" && at < 2;
                let from = if passive && !told { start_of(words, at) } else { at };
                Some((from, end_of(words, at, false)))
            }
            "avoid" | "neither" | "nor" | "refrain" => Some(forward(false)),
            "nothing" | "none" => Some(forward(true)),
            "but" if matches!(before, "everything" | "all") => Some(forward(true)),
            "untick" | "uncheck" | "unselect" | "deselect" => Some(forward(false)),
            "without" | "except" | "excluding" | "exclude" | "omit" | "omitting" | "skip" | "skipping" | "ignore" | "ignoring" | "minus" => Some(forward(true)),
            "excluded" | "omitted" | "skipped" => Some((start_of(words, at), end_of(words, at, true))),
            // ("My mobile no and email": a number, and no "no".)
            "no" if words[at].after != Gap::None || !matches!(before, "phone" | "mobile" | "telephone" | "card" | "account" | "policy" | "member" | "house" | "contact" | "tel") => Some(forward(true)),
            "other" | "rather" if then == "than" => Some(forward(true)),
            "instead" if then == "of" => Some(forward(true)),
            "apart" | "aside" if then == "from" => Some(forward(true)),
            "leave" | "leaving" | "left" | "keep" => {
                let end = end_of(words, at, true);
                match (at + 1..end).find(|i| LEFT.contains(&next(words, *i))) {
                    Some(particle) if word == "left" && particle == at + 1 => Some((start_of(words, at), end)),
                    Some(particle) if particle == at + 1 => Some((at, end)),
                    Some(particle) => Some((at, particle + 1)),
                    None => None,
                }
            }
            _ => None,
        };
        match stretch {
            Some((from, to)) => {
                out.push((from, to));
                // (An exception to a "not" is no second "not".)
                at = if excepts(words, to) && matches!(word, "not" | "never" | "nothing" | "none" | "no") { to + 1 } else { to.max(at + 1) };
            }
            None => at += 1,
        }
    }
    out
}

fn text(words: &[Word]) -> String {
    let mut text = String::from(" ");
    for word in words {
        text.push_str(&word.text);
        text.push(' ');
    }
    text
}

impl Wording {
    pub fn read(task: &str) -> Wording {
        let words = words(task);
        let ruled = ruled_out(&words);
        let mut does = String::from(" ");
        let mut not = Vec::new();
        for (at, word) in words.iter().enumerate() {
            match ruled.iter().any(|(from, to)| (*from..*to).contains(&at)) {
                true if does.ends_with("| ") => {}
                true => does.push_str("| "),
                false => {
                    does.push_str(&word.text);
                    does.push(' ');
                }
            }
        }
        for (from, to) in &ruled {
            not.push(text(&words[*from..*to]));
        }
        let unsent = unsent(&words, &does, &not);
        Wording { does, not, all: text(&words), unsent }
    }

    /// Whether what it asks for has a word that starts with one of `stems`.
    pub fn says(&self, stems: &[&str]) -> bool {
        stems.iter().any(|stem| self.does.contains(&format!(" {stem}")))
    }
}

/// The words for sending a form, whatever comes after them.
const SENDING: [&str; 33] = [
    "submit", "submits", "submitting", "submitted", "submission", "send", "sends", "sending", "sent", "press", "pressing", "pressed", "click", "clicking", "clicked", "clicks", "continue", "continuing", "proceed", "proceeding", "confirm", "confirming",
    "finalize", "finalise", "finalizing", "finish", "finishing", "push", "tap", "hit", "publish", "checkout", "post",
];

/// Words that say so only where nothing else follows that is bought or done ("don't buy the
/// insurance" is no word about the form).
const BUYING: [&str; 13] = ["pay", "paying", "buy", "buying", "book", "booking", "order", "ordering", "purchase", "purchasing", "complete", "completing", "save"];

/// Mail, which "don't send me" is mostly about.
const MAIL: [&str; 14] = ["me", "us", "newsletter", "newsletters", "marketing", "promotional", "promotions", "offers", "spam", "texts", "notifications", "updates", "emails", "reminders"];

/// The details a task can say not to send with the form.
const DETAILS: [&str; 13] = ["date", "phone", "mobile", "telephone", "birth", "birthday", "dob", "email", "address", "name", "card", "password", "postcode"];

/// Whether a stretch that is ruled out is about sending the form.
fn is_of_sending(not: &str) -> bool {
    let words: Vec<&str> = not.split_whitespace().collect();
    let any = |some: &[&str]| words.iter().any(|word| some.contains(word));
    if any(&["yet"]) {
        return true;
    }
    let boxes = any(&["box", "boxes", "checkbox", "checkboxes", "newsletter", "link", "links", "cookie", "cookies", "ad", "ads"]);
    for (at, word) in words.iter().enumerate() {
        let after = |n: usize| words.get(at + n).copied().unwrap_or("");
        let object = words[at + 1..].iter().find(|word| !["my", "the", "any", "our", "a", "an", "full"].contains(word)).copied().unwrap_or("");
        if SENDING.contains(word) {
            let pressing = ["press", "pressing", "pressed", "click", "clicking", "clicked", "clicks", "tap", "hit", "push"].contains(word);
            let mailing = ["send", "sending", "sent", "sends"].contains(word) && any(&MAIL);
            let detail = !pressing && DETAILS.contains(&object);
            if !(pressing && boxes) && !mailing && !detail {
                return true;
            }
        }
        if BUYING.contains(word) && (after(1).is_empty() || ["now", "it", "this", "that", "anything", "until", "before", "or", "and", "for"].contains(&after(1)) && after(2) != "me" || ["order", "purchase", "booking", "payment", "checkout", "application", "registration", "form", "transaction", "changes"].contains(&object)) {
            return true;
        }
        if *word == "go" && ["ahead", "through", "on", "further"].contains(&after(1)) || *word == "place" && ["order", "orders"].contains(&object) || *word == "check" && after(1) == "out" {
            return true;
        }
    }
    false
}

/// Whether the task says that the form is not to be sent, or that the person sends it.
fn unsent(words: &[Word], does: &str, not: &[String]) -> bool {
    if not.iter().any(|stretch| is_of_sending(stretch)) {
        return true;
    }
    let has = |some: &[&str]| words.iter().any(|word| some.contains(&word.text.as_str()));
    // "Press nothing", "nothing else".
    let nothing = words.iter().enumerate().any(|(at, word)| word.text == "nothing" && (["else", "more", "further"].contains(&next(words, at + 1)) || at > 0 && SENDING.contains(&next(words, at - 1))));
    if nothing || has(&["unsent", "unsubmitted", "draft"]) || does.contains(" dry run ") {
        return true;
    }
    let sends = |from: usize, within: usize| (from..words.len().min(from + within)).take_while(|i| *i == from || words[*i].after != Gap::End).any(|i| SENDING.contains(&words[i].text.as_str()));
    let looks = |from: usize, within: usize| (from..words.len().min(from + within)).take_while(|i| *i == from || words[*i].after != Gap::End).any(|i| ["review", "check", "look", "see", "approve", "read", "verify"].contains(&words[i].text.as_str()));
    let whole = text(words);
    for (at, word) in words.iter().enumerate() {
        let (before, then) = (if at > 0 { next(words, at - 1) } else { "" }, next(words, at + 1));
        let said = match word.text.as_str() {
            "stop" | "stopping" | "halt" | "pause" => !["non", "one", "bus"].contains(&before) && !["receiving", "getting", "sending"].contains(&then),
            "wait" => ["", "until", "till", "before"].contains(&then) || then == "for" && ["me", "my"].contains(&next(words, at + 2)) || words.get(at + 1).is_some_and(|word| word.after != Gap::None),
            "hold" => ["off", "on", "it", "back"].contains(&then),
            "until" | "till" => then == "i",
            // "I will send it myself", "let me press it", "so I can check it", "before I submit".
            "will" | "can" | "could" | "shall" if before == "i" => sends(at + 1, 4) || looks(at + 1, 4) || ["do", "take"].contains(&then) && has(&["myself"]),
            "let" if then == "me" => sends(at + 2, 4) || looks(at + 2, 4),
            "me" if before == "for" && then == "to" => sends(at + 2, 3) || looks(at + 2, 3),
            "before" if then == "i" => sends(at + 2, 3),
            "before" => sends(at + 1, 5) && has(&["review", "show", "ask", "let", "me", "i", "approve", "approval"]),
            "myself" => has(&SENDING) || has(&["rest"]),
            "to" if then == "me" => ["leave", "leaving"].iter().any(|leave| whole.contains(&format!(" {leave} "))) && (has(&SENDING) || has(&["button", "rest"])),
            "ready" => then == "to" && sends(at + 2, 1) || then == "for" && (sends(at + 2, 1) || looks(at + 2, 1) || next(words, at + 2) == "me"),
            "review" => before == "my" || then == "it" && has(&["i"]),
            "only" => {
                let of_some = (at + 1..words.len().min(at + 6)).any(|i| ["required", "mandatory", "necessary", "needed"].contains(&next(words, i)));
                let filling = ["fill", "enter", "type", "complete", "populate"].contains(&then) || before == "fill" || before == "in" && at > 1 && next(words, at - 2) == "fill";
                filling && !of_some && !SENDING.iter().any(|word| does.contains(&format!(" {word} ")))
            }
            _ => false,
        };
        if said {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_that_holds_the_form_back() {
        for task in [
            "Fill in my name but do not submit the form.",
            "Fill this in, don't send it.",
            "Fill in the form without submitting it.",
            "Fill in this form but do not submit it.",
            "Fill in the form and stop. I will send it myself.",
            "Only fill in the form, don't press anything.",
            "Fill in the form. Do not press Continue.",
            "Fill in my details, never click Next.",
            "Fill it in and press nothing.",
            "Fill in my details and nothing else.",
            "Stop before submitting.",
            "Fill in the form and stop before you send it",
            "Fill it in. I\u{2019}ll submit it.",
            "Fill it in and let me check it first.",
            "Fill in the application, but don\u{2019}t submit yet",
            "Please dont submit",
            "Fill in the form; it must not be sent.",
            "The form should not be submitted. Fill in my address.",
            "Leave it unsent.",
            "Fill in the form and leave the submit button to me.",
            "Fill in my address. Don't place the order.",
            "Fill in the checkout but do not pay.",
            "Fill in my shipping address, don't check out.",
            "Wait for me before you press anything.",
            "Fill it in so I can review it.",
            "Save it as a draft.",
            "Don't press, click or send anything.",
            "Fill in my email and don't go ahead.",
            "Show me the form before submitting it.",
            "Fill in the form, but avoid submitting it.",
            "Do not continue to the next page.",
            "Only fill in my email.",
        ] {
            assert!(Wording::read(task).unsent, "{task}");
        }
    }

    #[test]
    fn a_task_that_does_not() {
        for task in [
            "Fill in this form and submit it.",
            "Send this form. Do not add a second person.",
            "Fill in the form and don't forget to submit it.",
            "Sign up, but do not subscribe me to the newsletter.",
            "Sign in to my Acme account.",
            "Log in to Acme for me.",
            "Create a Acme account for me using my saved Acme login.",
            "Fill in my shipping address on Acme.",
            "Add my card to my Acme account.",
            "Check out on Acme with my saved address and card.",
            "Update my contact details on Acme.",
            "Complete my Acme profile.",
            "Register, but don't send me marketing emails.",
            "Create an account and don't tick the newsletter box.",
            "Create an account. Don't click the marketing checkbox.",
            "Sign up without my phone number and submit it.",
            "Book the table, but don't use my phone number.",
            "Buy the ticket but don't buy the insurance.",
            "Fill in the form without my date of birth, then send it.",
            "Don't use my mobile number, submit the form with my email.",
            "Don't remember me on this device. Sign in to Acme.",
            "Fill in only the required fields and submit.",
            "Order the one-stop travel guide.",
            "Sign up but don't send my date of birth.",
        ] {
            assert!(!Wording::read(task).unsent, "{task}");
        }
    }

    #[test]
    fn what_is_ruled_out_is_not_asked_for() {
        for (task, out, asked) in [
            ("Fill in the form, but don't use my phone number.", "phone", "form"),
            ("Don't use my phone number, use my email.", "phone", "email"),
            ("Register with my email, not my phone.", "phone", "email"),
            ("Fill in everything except my date of birth.", "birth", "everything"),
            ("Leave my phone number out. Sign up with my email.", "phone", "email"),
            ("Leave out my phone number.", "phone", "|"),
            ("Leave the phone number blank and register me", "phone", "register"),
            ("My phone number must not be used. Register me.", "phone", "register"),
            ("The phone number is not needed, give my email.", "phone", "email"),
            ("Use my email and my phone should not be shared.", "phone", "email"),
            ("Fill in everything but my phone", "phone", "everything"),
            ("Everything but not my phone", "phone", "everything"),
            ("Use my email instead of my phone number.", "phone", "email"),
        ] {
            let read = Wording::read(task);
            assert!(!read.does.contains(out) && read.not.iter().any(|not| not.contains(out)), "{task}: {read:?}");
            assert!(read.does.contains(asked), "{task}: {read:?}");
        }
        for task in ["Don't forget my phone number.", "Do not leave my phone number out.", "Not only my email but my phone number too.", "Give my phone no. and email", "Pay with my card and leave my phone", "Use nothing but my phone", "Don't use anything except my phone."] {
            let read = Wording::read(task);
            assert!(read.does.contains("phone") && read.not.iter().all(|not| !not.contains("phone")), "{task}: {read:?}");
        }
    }
}
