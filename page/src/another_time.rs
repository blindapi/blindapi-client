//! Whether a title or a label asks for a detail of another time or another place than the person's
//! present one: "Previous address", "Name at birth", "Where did you live in 2019?", "New address".
//!
//! The vault has one address and one name, and does not say since when. So a field for an earlier one, a
//! later one or a second one stays empty: nobody but the person knows which of them the vault's is. These
//! words count wherever they stand over a field, whether or not the page asks for anything twice.
//!
//! The words are given in lower case and mostly in the singular ([`crate::whose`]).

/// Words of one that is kept beside the usual one, wherever they stand: "Backup phone", "Email for
/// recovery". Where it is asked for alone, too.
const SPARE: [&str; 7] = ["backup", "spare", "recovery", "fallback", "standby", "extra", "substitute"];

/// Words of another place than the person's own, before an address: "Property address".
const ELSEWHERE: [&str; 13] = ["property", "site", "venue", "event", "service", "installation", "rental", "work", "workplace", "job", "project", "collection", "pickup"];

/// Which details a text is not asking for as they are now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Times {
    /// All of them.
    all: bool,
    /// An address.
    address: bool,
    /// A name.
    name: bool,
    phone: bool,
    email: bool,
}

impl Times {
    /// `kind` is the first word of the value's key.
    pub fn holds(&self, kind: &str) -> bool {
        self.all || self.address && kind == "address" || self.name && kind == "name" || self.phone && kind == "phone" || self.email && kind == "email"
    }
}

/// Words of a time that is over, or not there yet.
const NOT_NOW: [&str; 13] = ["previous", "previously", "former", "formerly", "prior", "earlier", "past", "maiden", "ago", "forwarding", "until", "future", "ex"];

/// Words that say so of what they stand before: "New address", "Temporary home".
const OF_WHAT_FOLLOWS: [&str; 24] = [
    "new", "next", "second", "secondary", "third", "additional", "alternate", "alternative", "another", "other", "temporary", "holiday", "vacation", "weekend", "seasonal", "winter", "summer", "upcoming", "original", "intended", "changed", "different", "foreign", "overseas",
];

const PLACES: [&str; 21] = [
    "address", "home", "house", "flat", "apartment", "place", "residence", "location", "street", "road", "city", "town", "village", "postcode", "zip", "state", "province", "county", "country", "neighbourhood", "neighborhood",
];

const DETAILS: [&str; 10] = ["name", "surname", "phone", "telephone", "mobile", "number", "email", "mail", "employer", "job"];

pub(crate) fn read(words: &[String]) -> Times {
    let word = |at: usize| words.get(at).map_or("", String::as_str);
    let has = |some: &[&str]| words.iter().any(|word| some.contains(&word.as_str()));
    let a_place = has(&PLACES) || has(&["live", "reside", "stay"]);
    // ("Address line 2" and "Second line of the address" are the same address.)
    let a_line = has(&["line"]);
    let mut times = Times { all: has(&SPARE) && has(&[&PLACES[..], &DETAILS, &["contact"]].concat()), ..Times::default() };
    for (at, said) in words.iter().enumerate() {
        let (before, after) = (if at > 0 { word(at - 1) } else { "" }, word(at + 1));
        let follows = |lists: &[&[&str]]| (at + 1..at + 3).any(|i| lists.iter().any(|list| list.contains(&word(i))));
        times.all |= match said.as_str() {
            said if NOT_NOW.contains(&said) => true,
            // "How old are you?"
            "old" => before != "how" && before != "year",
            // "Last name", "The last step".
            "last" => !after.is_empty() && !["name", "step", "page", "question", "section", "part", "thing", "but", "chance", "minute", "call", "day", "and", "or", "update"].contains(&after),
            // "Address before that", "Address before the wedding", and not "Before you begin" nor "How to
            // reach you before the visit".
            "before" => {
                let of_the_detail = words[..at].iter().any(|word| PLACES.contains(&word.as_str()) || DETAILS.contains(&word.as_str())) && !has(&["reach", "contact", "call", "how", "check", "confirm", "know", "need", "tell"]);
                let to_do = ["you", "we", "us", "your", "our", "submitting", "sending", "starting", "continuing"].contains(&after);
                at > 0 && (after.is_empty() || ["that", "this", "then", "now"].contains(&after) || of_the_detail && !to_do)
            }
            "lived" | "resided" => true,
            "used" => ["you", "i", "have", "ever"].contains(&before),
            "did" => has(&["live", "stay", "reside", "work"]),
            said if OF_WHAT_FOLLOWS.contains(&said) && !a_line => follows(&[&PLACES, &DETAILS]) || ["new", "old", "next"].contains(&said) && (after == "contact" || after == "one" || after.is_empty() && (PLACES.contains(&before) || DETAILS.contains(&before))),
            _ => false,
        };
        // "Change of address" is about the address, and "Change your name" about the name.
        if ["change", "changing"].contains(&said.as_str()) {
            let of = |some: &[&str]| (at + 1..at + 4).any(|i| some.contains(&word(i)));
            times.address |= of(&PLACES);
            times.name |= of(&["name", "surname"]);
            times.phone |= of(&["phone", "telephone", "mobile", "number"]);
            times.email |= of(&["email", "mail"]);
        }
        // "Where are you moving to?" (A removal firm asks for a name all the same.)
        times.address |= ["move", "moving", "moved", "relocate", "relocating", "relocation", "abroad"].contains(&said.as_str());
        times.name |= said == "known" && (after == "as" || before == "also") || said == "alias";
        times.address |= ELSEWHERE.contains(&said.as_str()) && (PLACES.contains(&after) || at >= 2 && a_place && words[..at].iter().any(|word| word == "of"));
        // "Address in 2019". (A year alone may be the year of an event.)
        times.address |= a_place && said.len() == 4 && said.parse::<u32>().is_ok_and(|year| (1900..2100).contains(&year));
    }
    // "Place of birth", "Name at birth": but a birth date is one for good.
    let date = |at: usize| ["date", "day"].contains(&word(at + 1)) || at >= 2 && word(at - 1) == "of" && ["date", "day", "month", "year"].contains(&word(at - 2));
    let born = words.iter().enumerate().any(|(at, word)| word == "born" || word == "birthplace" || word == "birth" && !date(at));
    times.address |= born;
    times.name |= born;
    times
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::whose::words;

    #[test]
    fn details_of_another_time() {
        for (title, kinds) in [
            ("Former address", &["address", "name", "phone"][..]),
            ("Old address", &["address"]),
            ("Your last address", &["address"]),
            ("Last known residence", &["address"]),
            ("Prior residence", &["address"]),
            ("Addresses in the past five years", &["address"]),
            ("Where did you live until now?", &["address"]),
            ("Where you lived before", &["address"]),
            ("The place you lived in before this one", &["address"]),
            ("Address five years ago", &["address"]),
            ("Address in 2019", &["address"]),
            ("Address before the wedding", &["address", "name"]),
            ("New address", &["address"]),
            ("Your new home", &["address"]),
            ("New phone number", &["phone"]),
            ("New contact details", &["phone", "email"]),
            ("The new one", &["address"]),
            ("Where are you moving to?", &["address"]),
            ("Change of address", &["address"]),
            ("Change your name", &["name"]),
            ("Forwarding address", &["address"]),
            ("Temporary address", &["address"]),
            ("Holiday home", &["address"]),
            ("Second home", &["address"]),
            ("Alternative address", &["address"]),
            ("Address abroad", &["address"]),
            ("Previous name", &["name"]),
            ("Maiden name", &["name"]),
            ("Name at birth", &["name"]),
            ("Birth name", &["name"]),
            ("Also known as", &["name"]),
            ("Any other names you have used", &["name"]),
            ("Place of birth", &["address"]),
            ("Where were you born?", &["address"]),
            ("Birthplace", &["address"]),
            ("City of birth", &["address"]),
            ("Old and new address", &["address"]),
            ("Backup phone", &["phone"]),
            ("Email for recovery", &["email"]),
            ("Spare number", &["phone"]),
            ("Extra contact number", &["phone"]),
            ("Change your phone number", &["phone"]),
            ("Address (new)", &["address"]),
            ("Previous home address", &["address"]),
            ("Your previous address", &["address"]),
            ("Address before that", &["address"]),
            ("Secondary address", &["address"]),
            ("Alternate email", &["email"]),
            ("Second phone", &["phone"]),
            ("Property address", &["address"]),
            ("Address of the property", &["address"]),
            ("Site address", &["address"]),
            ("Former name", &["name"]),
        ] {
            for kind in kinds {
                assert!(read(&words(title)).holds(kind), "{title}: {kind}");
            }
        }
    }

    #[test]
    fn details_as_they_are() {
        for title in [
            "Address", "Home address", "Current address", "Present address", "Where you live", "Where do you live?", "First and last name", "Last name", "First name, last name", "Name and date of birth", "Birth date", "Date of birth", "New patient", "New customer?",
            "Create a new account", "New booking", "How old are you?", "Before you begin", "Additional information", "Other details", "Address line 2", "Second line of the address", "Next step", "Your details", "Contact", "Shipping address", "Spring gala 2027", "Order summary",
            "How can we reach you?", "Your visit", "Mobile number", "What's new", "Last step: your details", "Used car quote", "Book a service", "Work email", "Event registration",
        ] {
            for kind in ["name", "email", "phone", "address", "dob"] {
                assert!(!read(&words(title)).holds(kind), "{title}: {kind}");
            }
        }
        for title in ["How to reach you before the visit", "Your phone, so that we can call you before the delivery", "Confirm your address before the delivery", "Extra legroom", "Backup and restore"] {
            assert!(!["name", "email", "phone", "address"].iter().any(|kind| read(&words(title)).holds(kind)), "{title}");
        }
        // One that changes is no word about the others.
        assert_eq!(["name", "email", "phone", "address"].map(|kind| read(&words("Change of address")).holds(kind)), [false, false, false, true]);
        assert_eq!(["name", "email", "phone", "address"].map(|kind| read(&words("Change your name")).holds(kind)), [true, false, false, false]);
        // What a person moves with is asked for all the same, and a birth date is one for good.
        assert!(!read(&words("Where are you moving to?")).holds("name"));
        assert!(!read(&words("Place and date of birth")).holds("dob"));
    }
}
