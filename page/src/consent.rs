//! What a tick in a box says, and whether the model's word is enough for it.
//!
//! A box is a sentence in somebody's name. The model ticks the ones a form needs, and now and then
//! one that states something about the person ("I have been convicted of a crime"). So its tick
//! counts only for the usual agreement to a site's terms, for the usual sentence that what was filled
//! in is true, and for what the task itself names. Every other box is left as it is.

use crate::asked::Wording;

fn words(text: &str) -> Vec<String> {
    let text = text.to_lowercase().replace('\u{2019}', "'").replace("n't", " not").replace("'ve", " have").replace("'m", " am");
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_string).collect()
}

/// Words that turn a sentence around.
const DENIES: [&str; 14] = ["not", "no", "never", "without", "decline", "disagree", "refuse", "withdraw", "revoke", "revoked", "nor", "neither", "out", "unless"];

/// The beginnings of words that speak of what somebody is, has or did, or of somebody else.
const FACTS: [&str; 34] = [
    "convict", "crim", "felon", "arrest", "citizen", "resident", "eligib", "year", "adult", "married", "employ", "medic", "insur", "patient", "child", "guardian", "parent", "behalf", "spouse", "partner",
    "authori", "treatment", "releas", "pay", "charg", "debt", "loan", "disab", "veteran", "pregnan", "certified", "licensed", "qualif", "consented",
];

/// The same as whole words.
const OF_SOMEBODY: [&str; 8] = ["over", "old", "older", "age", "aged", "18", "21", "we"];

/// Whether a box holds nothing but the usual agreement to a site's terms ("I agree to the Terms of
/// Service", "I have read the privacy notice", "I accept"), or the sentence that what stands in the
/// form is true ("I certify that this is true").
pub(crate) fn is_the_usual_consent(name: &str) -> bool {
    let words = words(name);
    let has = |some: &[&str]| words.iter().any(|word| some.contains(&word.as_str()));
    let starts = |some: &[&str]| words.iter().any(|word| some.iter().any(|stem| word.starts_with(stem)));
    // "I am", "I was", "I have a": a fact. "I have read" is none.
    let of_me = words.windows(2).any(|pair| pair[0] == "i" && ["am", "was", "do", "did", "live", "own", "work", "had", "will", "need", "want"].contains(&pair[1].as_str()));
    let i_have = words.windows(3).any(|three| three[0] == "i" && three[1] == "have" && !["read", "reviewed", "understood", "seen"].contains(&three[2].as_str()));
    if words.is_empty() || has(&DENIES) || has(&OF_SOMEBODY) || starts(&FACTS) || of_me || i_have {
        return false;
    }
    let small = ["i", "the", "to", "and", "of", "our", "yes", "all", "this", "these", "general", "site", "website"];
    let agrees = ["agree", "accept", "acknowledge", "consent", "read", "understand", "understood", "agreeing", "accepting"];
    let terms = ["terms", "conditions", "policy", "policies", "privacy", "agreement", "notice", "rules", "guidelines", "tos", "eula"];
    let service = ["service", "use", "sale", "cookie", "cookies", "data", "protection"];
    let truth = has(&["certify", "confirm", "declare", "attest", "affirm"]) && has(&["true", "accurate", "correct", "complete"]) && has(&["this", "information", "above", "details", "answers", "statements", "form", "everything", "all"]);
    let all_of = |lists: &[&[&str]]| words.iter().all(|word| small.contains(&word.as_str()) || lists.iter().any(|list| list.contains(&word.as_str())));
    truth || has(&agrees) && has(&terms) || has(&terms) && all_of(&[&terms, &service]) || has(&agrees) && all_of(&[&agrees])
}

/// Words of a box or a task that say nothing about which box it is.
const SMALL: [&str; 38] = [
    "i", "am", "have", "has", "been", "was", "the", "a", "an", "to", "my", "me", "of", "and", "or", "please", "yes", "this", "that", "is", "are", "for", "in", "on", "with", "at", "by", "be", "do", "it", "your", "you", "our", "us", "would", "like",
    "want", "will",
];

fn stem(word: &str) -> &str {
    ["ing", "ed", "es", "s"].into_iter().find_map(|end| word.strip_suffix(end).filter(|rest| rest.len() > 3)).unwrap_or(word)
}

/// Whether the task asks for just this box: by its whole sentence, or by every word of it that says
/// something, outside of what the task rules out.
pub(crate) fn is_named(task: &Wording, name: &str) -> bool {
    let words = words(name);
    if words.iter().any(|word| DENIES.contains(&word.as_str())) {
        let sentence = format!(" {} ", words.join(" "));
        let Some(at) = task.all.find(&sentence) else { return false };
        let before: Vec<&str> = task.all[..at].split_whitespace().rev().take(6).collect();
        return !before.iter().any(|word| DENIES.contains(word) || ["untick", "uncheck", "leave", "skip", "except"].contains(word));
    }
    let asked: Vec<&str> = task.does.split_whitespace().map(stem).collect();
    let mut telling = words.iter().filter(|word| !SMALL.contains(&word.as_str())).peekable();
    telling.peek().is_some() && telling.all(|word| asked.contains(&stem(word)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_consent_and_nothing_else() {
        for name in [
            "I agree to the Terms of Service",
            "I accept the terms and privacy policy",
            "I agree to the terms",
            "I have read the privacy notice",
            "I've read and accept the Terms & Conditions",
            "I have read and understood the privacy policy",
            "Accept terms and conditions",
            "Terms and conditions",
            "I agree",
            "By ticking this box you agree to our terms of use.",
            "I certify that this is true",
            "I confirm that the information above is accurate and complete",
        ] {
            assert!(is_the_usual_consent(name), "{name}");
        }
        for name in [
            "I have been convicted of a crime",
            "I have a criminal record",
            "I was born abroad",
            "I am over 18",
            "I am 18 or older and agree to the terms",
            "I am a US citizen",
            "Medicare certified",
            "Board certified",
            "Consent revoked",
            "No consent given",
            "I do not agree to the terms",
            "I don't accept the terms",
            "I decline the terms",
            "The patient agrees to the terms",
            "I accept the terms on behalf of my child",
            "I consent to treatment",
            "I authorize the release of my records",
            "Prior authorization on file",
            "I confirm that I have the patient's consent",
            "I certify that I am authorized to sign",
            "I agree to pay under the terms above",
            "Same as shipping address",
            "Smoker",
            "I have a disability",
            "We accept the terms",
            "Rush delivery",
        ] {
            assert!(!is_the_usual_consent(name), "{name}");
        }
    }

    #[test]
    fn a_box_the_task_names() {
        let named = |task: &str, name: &str| is_named(&Wording::read(task), name);
        assert!(named("Order it with rush delivery.", "Rush delivery"));
        assert!(named("Register me. I am a US citizen.", "I am a US citizen"));
        assert!(named("Tick \"I do not want to receive mail\" and sign up.", "I do not want to receive mail"));
        assert!(!named("Register me.", "I am a US citizen"));
        assert!(!named("Register me. I have never been convicted of a crime.", "I have been convicted of a crime"));
        assert!(!named("Order it without rush delivery.", "Rush delivery"));
        assert!(!named("Don't tick \"I do not want to receive mail\".", "I do not want to receive mail"));
        assert!(!named("Register me.", "Yes"));
    }
}
