//! The classes of model a secret key is for. A class is what leaves the device when a reply is opened: what a
//! form agent does in a browser, where in a text something was found, numbers computed from
//! a decryption. Whatever a class lets out is a way for something about its decryptions to
//! reach the server, and how much differs by class, so each class has a secret key of its
//! own and a leak through one opens nothing in another.
//!
//! The table here is the one a device goes by. Nothing a server sends names or changes a
//! class: not a release, not a bundle, not a model file. A model that is not in the table
//! has no class and gets no key.

use std::fmt;

use crate::error::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Scribe: what it does in a browser, which the site sees.
    Actions,
    /// Tacet and Heron: where in a text something was found.
    Spans,
    /// Cascade: a text's vector, computed from a decryption, which stays on the device;
    /// what leaves is the label it decides.
    Vectors,
    /// Amber: a text's vector that is handed to the caller, noised and rounded by the
    /// device's rule ([`crate::embed`]). What leaves is 384 numbers a text, far more than a
    /// label, and against a server that returns wrong answers no noise bounds what they
    /// say; so these keys are no other model's, and a leak through them opens only texts
    /// that were sent to be embedded.
    Embeddings,
}

/// Every model this library knows, without its number, and its class. This table is the
/// one place a model's name is written.
///
/// A job is offered as two models, the accurate one and a fast one beside it. The fast one
/// is a model of its own name in the same class, so it is served by the same secret key and
/// the same bundle, and a device set up for one is set up for the other by fetching its two
/// files.
pub const MODELS: [(&str, Class); 8] = [
    ("scribe", Class::Actions),
    ("tacet", Class::Spans),
    ("tacet-fast", Class::Spans),
    ("heron", Class::Spans),
    ("heron-fast", Class::Spans),
    ("cascade", Class::Vectors),
    ("cascade-fast", Class::Vectors),
    ("amber", Class::Embeddings),
];

impl Class {
    pub const ALL: [Class; 4] = [Class::Actions, Class::Spans, Class::Vectors, Class::Embeddings];

    /// The class of a model named with or without its number (`tacet`, `tacet-1`), or
    /// `None` for a model this library does not know.
    pub fn of(model: &str) -> Option<Class> {
        let name = match model.rsplit_once('-') {
            Some((name, number)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => name,
            _ => model,
        };
        MODELS.iter().find(|(known, _)| *known == name).map(|(_, class)| *class)
    }

    /// The same, or the error a device gives for a model it has no class for.
    pub fn for_model(model: &str) -> Result<Class, Error> {
        Class::of(model).ok_or_else(|| {
            Error::Unusable(format!(
                "this version of the library knows no model called {model}, so it has no secret key for it"
            ))
        })
    }

    /// As calls and the names of a device's things have it: `actions`, `spans`, `vectors`,
    /// `embeddings`.
    pub fn name(self) -> &'static str {
        match self {
            Class::Actions => "actions",
            Class::Spans => "spans",
            Class::Vectors => "vectors",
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
        // Amber's vectors leave the device and Cascade's do not: a class each.
        assert_eq!((Class::of("cascade"), Class::of("amber")), (Some(Class::Vectors), Some(Class::Embeddings)));
        // The fast one of a job is a model of its own name, in the class of the accurate one.
        for (fast, accurate) in [("tacet-fast", "tacet"), ("heron-fast-1", "heron-1"), ("cascade-fast-12", "cascade")] {
            assert!(Class::of(fast).is_some() && Class::of(fast) == Class::of(accurate), "{fast}");
        }
        assert_eq!((Class::of("scribe-fast"), Class::of("tacet-1-fast"), Class::of("fast")), (None, None, None));
        // Nothing is a class by resemblance: not a name beside a known one, not a class's own name.
        for unknown in ["", "scribe2", "scribe-", "scribe-1-1x", "Scribe", "actions", "spans", "tacet-heron"] {
            assert_eq!(Class::of(unknown), None, "{unknown}");
        }
        assert!(Class::for_model("skim").is_err());
        // Each model is in the table once, and the names are the protocol's.
        let mut names: Vec<&str> = MODELS.iter().map(|(name, _)| *name).collect();
        names.dedup();
        assert_eq!(names.len(), MODELS.len());
        assert_eq!(Class::ALL.map(Class::name), ["actions", "spans", "vectors", "embeddings"]);
        assert!(Class::Spans.only(Class::Spans, "a text").is_ok());
        assert!(Class::Actions.only(Class::Spans, "a page").unwrap_err().to_string().contains("`actions`"));
    }
}
