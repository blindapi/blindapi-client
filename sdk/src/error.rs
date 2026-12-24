//! What can go wrong in a way the caller hears about. A reply that does not open is not
//! among them: that ends a task quietly ([`crate::Stop::Dropped`]) and is no error anyone
//! reports.

use std::fmt;

use crate::wire::Refusal;

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// A request got no answer: no connection, or it took too long. Nothing was changed;
    /// the call may be made again.
    Unreachable(String),
    /// The service does not take the account's token, or no account is signed in. Sign
    /// in, and call again.
    NotSignedIn,
    /// The service does not take the API key the calls were signed with: it was revoked, its
    /// time is up, or it is no key of the service's. Signing in again does not help; a new
    /// key does.
    ApiKey(KeyRefused),
    /// The service has no such thing for this account: no model of that name in service,
    /// no open session, no keys yet.
    NotFound,
    /// The service refused the request. Its code says why (the session is not ready, a
    /// page is too large, another session is open) and its words say it for a person.
    Refused(Refusal),
    /// The service or a storage link answered something this library does not know how
    /// to read. Usually a newer service than the library: update the library.
    Backend(String),
    /// Something on the service's side ended a session or a request (a machine stopped,
    /// a request took too long). Nothing the device did: asking again is allowed.
    Server(String),
    /// The service had no machine for the session, and stopped looking for one: a shortage on
    /// its side. What was uploaded is still there. Worth asking again after a while, not at
    /// once.
    Capacity(String),
    /// What the service offered for a model is not something this device will make keys
    /// for, so nothing was fetched, made or sent. One of: a file that is not the one its
    /// checksum names; encryption parameters this version of the library does not
    /// carry; an answer for another model than the one asked for; or keys said to be of
    /// another kind than this library has the model down as. Update the library if the
    /// model is new; otherwise the service is not to be trusted with this request.
    Release(String),
    /// The place this device keeps its things (a folder, a browser's storage) could not
    /// be read or written.
    Store(String),
    /// The device has not been set up for this model, or what it kept does not fit
    /// together. Run the set-up.
    NotSetUp(String),
    /// Something given to the library cannot be used as it is: a model this version of
    /// the library does not know (it has no keys for one), a model asked to do another
    /// model's work (a text given to the form model, a form to a text model), a text too
    /// long for one call, a page too large, a vault it cannot hold. The words say which.
    /// Nothing was sent.
    Unusable(String),
    /// This device has stopped using its secret key for this kind of model: three
    /// replies under it did not pass the device's checks, or it has sent as many
    /// requests under it as one key is used for. Nothing was sent. The next request
    /// renews the key before it goes: a new one is made and its keys sent, which takes as
    /// long as a first run. When it is that renewal which failed, the words say why, and
    /// the next request carries it on.
    KeyRetired(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unreachable(why) => write!(f, "the backend could not be reached: {why}"),
            Error::NotSignedIn => write!(f, "not signed in, or this device's sign-in was ended or has run out: sign in again"),
            Error::ApiKey(why) => f.write_str(match why {
                KeyRefused::Revoked => "this API key was revoked: make a new one at https://app.blindapi.ai",
                KeyRefused::Expired => "this API key has run out: make a new one at https://app.blindapi.ai",
                KeyRefused::Unknown => "the service does not know this API key: check that it was copied whole, or make a new one at https://app.blindapi.ai",
            }),
            Error::NotFound => write!(f, "the backend has no such thing for this account"),
            Error::Refused(why) => {
                write!(f, "the backend refused: {} ({})", why.detail, why.code)
            }
            Error::Backend(why) => write!(f, "an answer the protocol does not describe: {why}"),
            Error::Server(why) | Error::Capacity(why) => f.write_str(why),
            Error::Release(why) => f.write_str(why),
            Error::Store(why) => write!(f, "the device's own storage: {why}"),
            Error::NotSetUp(why) => write!(f, "this device is not set up: {why}"),
            Error::Unusable(why) => f.write_str(why),
            Error::KeyRetired(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

/// Why the service does not take an API key ([`Error::ApiKey`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRefused {
    Revoked,
    Expired,
    /// Never one of the service's, copied wrongly, or of an account that is gone: it does not
    /// say which.
    Unknown,
}

impl KeyRefused {
    /// From the answer's body: `signed_out` with its `reason`, or anything else.
    pub(crate) fn said(body: &[u8]) -> KeyRefused {
        let body: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
        match (body["code"].as_str(), body["reason"].as_str()) {
            (Some("signed_out"), Some("revoked")) => KeyRefused::Revoked,
            (Some("signed_out"), Some("expired")) => KeyRefused::Expired,
            _ => KeyRefused::Unknown,
        }
    }
}

impl From<blindapi_page::model::Error> for Error {
    fn from(error: blindapi_page::model::Error) -> Error {
        Error::Unusable(error.to_string())
    }
}
