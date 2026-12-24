//! The classes of model a secret key is for. A class is what leaves the device when a reply is opened: what a
//! form agent does in a browser, where in a text something was found, numbers computed from
//! a decryption. Whatever a class lets out is a way for something about its decryptions to
//! reach the server, and how much differs by class, so each class has a secret key of its
//! own and a leak through one opens nothing in another.
//!
//! The table here is the one a device goes by. A server says a class of its own with a release
//! and with a bundle; nothing is taken from it, and a release that says another than the table
//! is refused. A model that is not in the table has no class and gets no key.

use std::fmt;

use crate::error::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Scribe: what it does in a browser, which the site sees.
    Actions,
    /// Tacet, Heron and Cascade: where in a text something was found, or a text's label.
    /// (Cascade had a class of its own, `vectors`, until 0.1.0a5: [`crate::former`]. A label
    /// says less than the places the key lets out already, so that key guarded little for a
    /// second upload.)
    Spans,
    /// Amber: a text's vector that is handed to the caller, noised and rounded by the
    /// device's rule ([`crate::embed`]). What leaves is 384 numbers a text, far more than a
    /// label, and against a server that returns wrong answers no noise bounds what they
    /// say; so these keys are no other model's, and a leak through them opens only texts
    /// that were sent to be embedded.
    Embeddings,
}

/// What the library does with a model's replies. Not the same as its class: models that do
/// different work may share a key, and each is still handed only to the calls for its own
/// ([`crate::Core::text`] for [`Work::Text`], [`crate::Core::classify`] for [`Work::Label`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// A page of a form: its controls' labels become actions.
    Page,
    /// A text: its words' tags become places in it.
    Text,
    /// A text: its vector becomes a label, here on the device.
    Label,
    /// A text: its vector is what the caller gets, noised and rounded.
    Vector,
}

impl Work {
    /// Of a model named with or without its number, as [`Class::of`].
    pub fn of(model: &str) -> Option<Work> {
        row(model).map(|(_, _, work)| *work)
    }

    /// Whether it is an encoder's, whose client model file is another kind than a tagger's.
    pub(crate) fn by_encoder(self) -> bool {
        matches!(self, Work::Label | Work::Vector)
    }
}

/// Every model this library knows, without its number, its class and its work. This table is
/// the one place that says what a model's name means. (Which files a release may have is
/// [`crate::model_files`]'s.)
///
/// Finding things in a text and giving it a label are offered as two models each, the accurate
/// one and a fast one beside it. The fast one is a model of its own name in the same class, so it is served by the same secret key and
/// the same bundle, and a device set up for one is set up for the other by fetching its two
/// files.
pub const MODELS: [(&str, Class, Work); 8] = [
    ("scribe", Class::Actions, Work::Page),
    ("tacet", Class::Spans, Work::Text),
    ("tacet-fast", Class::Spans, Work::Text),
    ("heron", Class::Spans, Work::Text),
    ("heron-fast", Class::Spans, Work::Text),
    ("cascade", Class::Spans, Work::Label),
    ("cascade-fast", Class::Spans, Work::Label),
    ("amber", Class::Embeddings, Work::Vector),
];

/// A model's row, by its name with or without its number.
fn row(model: &str) -> Option<&'static (&'static str, Class, Work)> {
    let name = match model.rsplit_once('-') {
        Some((name, number)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => model,
    };
    MODELS.iter().find(|(known, ..)| *known == name)
}

impl Class {
    pub const ALL: [Class; 3] = [Class::Actions, Class::Spans, Class::Embeddings];

    /// The class of a model named with or without its number (`tacet`, `tacet-1`), or
    /// `None` for a model this library does not know.
    pub fn of(model: &str) -> Option<Class> {
        row(model).map(|(_, class, _)| *class)
    }

    /// The same, or the error a device gives for a model it has no class for.
    pub fn for_model(model: &str) -> Result<Class, Error> {
        Class::of(model).ok_or_else(|| {
            Error::Unusable(format!(
                "this version of the library knows no model called {model}, so it has no secret key for it"
            ))
        })
    }

    /// As calls and the names of a device's things have it: `actions`, `spans`,
    /// `embeddings`.
    pub fn name(self) -> &'static str {
        match self {
            Class::Actions => "actions",
            Class::Spans => "spans",
            Class::Embeddings => "embeddings",
        }
    }

    /// What a way of using a reply says when it is handed another class's keys.
    pub(crate) fn only(self, held: Class, what: &str) -> Result<(), Error> {
        match self == held {
            true => Ok(()),
            false => Err(Error::Unusable(format!(
                "{what} is sealed and opened under the secret key of the class `{}`, and these are the keys of `{}`: a key is used for its own class of model and no other",
                self.name(),
                held.name()
            ))),
        }
    }
}

impl fmt::Display for Class {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_has_one_class_and_an_unknown_model_none() {
        assert_eq!(Class::of("scribe"), Some(Class::Actions));
        assert_eq!(Class::of("scribe-12"), Some(Class::Actions));
        assert_eq!((Class::of("tacet"), Class::of("heron-1")), (Some(Class::Spans), Some(Class::Spans)));
        // Amber's vectors leave the device and Cascade's do not: Cascade's labels are let out
        // under the key of Tacet and Heron, and Amber has a key of its own.
        assert_eq!((Class::of("cascade"), Class::of("amber")), (Some(Class::Spans), Some(Class::Embeddings)));
        // Sharing a key is not doing the same work.
        assert_eq!(["scribe-1", "tacet", "heron-fast-2", "cascade-fast", "amber"].map(Work::of), [Work::Page, Work::Text, Work::Text, Work::Label, Work::Vector].map(Some));
        assert_eq!(Work::of("vectors"), None);
        // The fast one of a job is a model of its own name, in the class of the accurate one.
        for (fast, accurate) in [("tacet-fast", "tacet"), ("heron-fast-1", "heron-1"), ("cascade-fast-12", "cascade")] {
            assert!(Class::of(fast).is_some() && Class::of(fast) == Class::of(accurate), "{fast}");
        }
        assert_eq!((Class::of("scribe-fast"), Class::of("tacet-1-fast"), Class::of("fast")), (None, None, None));
        // Nothing is a class by resemblance: not a name beside a known one, not a class's own name.
        for unknown in ["", "scribe2", "scribe-", "scribe-1-1x", "Scribe", "actions", "spans", "vectors", "tacet-heron"] {
            assert_eq!(Class::of(unknown), None, "{unknown}");
        }
        assert!(Class::for_model("skim").is_err());
        // Each model is in the table once, and the names are the protocol's.
        let mut names: Vec<&str> = MODELS.iter().map(|(name, ..)| *name).collect();
        names.dedup();
        assert_eq!(names.len(), MODELS.len());
        assert_eq!(Class::ALL.map(Class::name), ["actions", "spans", "embeddings"]);
        assert!(Class::Spans.only(Class::Spans, "a text").is_ok());
        assert!(Class::Actions.only(Class::Spans, "a page").unwrap_err().to_string().contains("`actions`"));
    }
}
