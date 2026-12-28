//! Signing a device in from a browser. The library never sees or asks for the account's
//! password: it asks the service to begin a sign-in, shows the person an address and a
//! short code, and waits while they sign in on the service's own page, in any browser on
//! any machine, and confirm the code there. Then it is handed a token meant for it alone.
//!
//! 1. [`Core::begin_sign_in`]: the service answers with the address and the code to show
//!    ([`SignInOffer`]) and with a secret this device keeps to itself. The token is given
//!    only to whoever holds that secret, so seeing the address or the code is not enough
//!    to collect it.
//! 2. The caller shows the address and the code.
//! 3. [`Core::finish_sign_in`]: the device asks, no oftener than the service says, whether
//!    the person has confirmed; when they have, the device is signed in.
//!
//! What the device holds the service to, whatever it answers: the address is on the
//! service the device was pointed at and nowhere else (a person is never sent to another
//! host to type a password); the code is short and plain enough to read aloud; the device
//! asks no oftener than every [`POLL_AT_LEAST`] seconds and no longer than [`LONGEST`],
//! however long the service says the code lasts. What it cannot check: which account the
//! token is for. That is decided on the service's page, by the person who signed in there;
//! a service that hands back another account's token is one the device cannot tell from an
//! honest one, and nothing the device keeps secret (its keys, what it encrypts) is that
//! service's to read either way.
//!
//! The calls are the device-authorisation pattern (RFC 8628), under `device/`. The token a device is handed goes in `Authorization` on
//! every call from then on and is ended by [`Core::sign_out`]; a token that was ended or
//! has run out is [`Error::NotSignedIn`], and the library begins no sign-in by itself. A device has one
//! sign-in at a time: [`Core::keep_sign_in`] keeps it, and ends the one that was kept before it.

use std::fmt;

use serde_json::Value;
use zeroize::Zeroizing;

use crate::api::Token;
use crate::device::Core;
use crate::error::Error;
use crate::logs;
use crate::shown::News;
use crate::store::{self, AsyncStore};
use crate::transport::AsyncTransport;
use crate::wire::Refusal;

/// The least seconds between two asks, whatever the service says.
pub const POLL_AT_LEAST: u64 = 2;
/// The most seconds between two asks: a service that asks for more is asked this often.
pub const POLL_AT_MOST: u64 = 30;
/// The longest a sign-in is waited for, in seconds, whatever the service says of its code.
pub const LONGEST: u64 = 900;

/// What to show a person so that they can sign this device in from a browser.
pub struct SignInOffer {
    /// The page to open, on the service itself.
    pub address: String,
    /// The code to enter there, and to compare with the one the page shows.
    pub code: String,
    /// The same page with the code already in it, where the service gives one.
    pub address_with_code: Option<String>,
    /// Seconds the code works for.
    pub expires_in: u64,
    /// Seconds between two asks.
    pub interval: u64,
    /// What this device alone holds, and the token is given for.
    secret: Token,
}

impl fmt::Debug for SignInOffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SignInOffer({}, a code of {} characters, {} s)", self.address, self.code.len(), self.expires_in)
    }
}

/// How a sign-in came out, for showing: the service's own word for both, which a device
/// cannot check ([`crate::signin`], the module's first comment).
#[derive(Clone, Debug, PartialEq)]
pub struct SignedIn {
    /// The account's address, as the service names it.
    pub account: String,
    /// When the token stops working, as the service states it.
    pub expires_at: String,
}

/// `scheme://host[:port]` of an address, in lower case.
fn origin(address: &str) -> Option<String> {
    let (scheme, rest) = address.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| format!("{scheme}://{host}").to_ascii_lowercase())
}

fn ended(code: &str, detail: &str) -> Error {
    Error::Refused(Refusal { code: code.into(), detail: detail.into() })
}

impl SignInOffer {
    /// The service's answer, held to what a device shows a person: an address on `base`
    /// itself, a code that is 4 to 12 letters, digits and hyphens.
    fn read(base: &str, answer: &Value) -> Result<SignInOffer, Error> {
        let not_one = |what: &str| Error::Backend(format!("a sign-in was begun and the answer has {what}"));
        let text = |field: &str| answer[field].as_str().map(str::to_string);
        let address = text("verification_uri").ok_or_else(|| not_one("no address"))?;
        let address_with_code = text("verification_uri_complete");
        let elsewhere = |address: &String| origin(address) != origin(base);
        if elsewhere(&address) || address_with_code.as_ref().is_some_and(elsewhere) {
            return Err(Error::Release(
                "the service asked for the sign-in to happen at another address than its own; nobody was sent there, and no sign-in was begun".into(),
            ));
        }
        let code = text("user_code").ok_or_else(|| not_one("no code"))?;
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
        if !(4..=12).contains(&code.len()) || !code.chars().all(plain) {
            return Err(not_one("a code that is not one to read to a person"));
        }
        let secret = text("device_code").filter(|secret| !secret.is_empty()).ok_or_else(|| not_one("nothing for this device to hold"))?;
        Ok(SignInOffer {
            address,
            code,
            address_with_code,
            expires_in: answer["expires_in"].as_u64().unwrap_or(LONGEST).clamp(1, LONGEST),
            interval: answer["interval"].as_u64().unwrap_or(5).clamp(POLL_AT_LEAST, POLL_AT_MOST),
            secret: Token::new(secret),
        })
    }
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// Begin a sign-in from a browser: what to show the person. Nothing is kept, and the
    /// device is not signed in until [`Core::finish_sign_in`] returns.
    ///
    /// `name` is what this device calls itself (its host name, say; at most 60 characters
    /// are sent): the page shows it to the person, as the device's own words.
    pub async fn begin_sign_in(&self, name: &str) -> Result<SignInOffer, Error> {
        let answer = self.api.begin_sign_in(name).ask(&self.transport).await?;
        let offer = SignInOffer::read(self.api.base(), &answer)?;
        self.news(|| News::SignIn { address: offer.address_with_code.clone().unwrap_or_else(|| offer.address.clone()), code: offer.code.clone() });
        Ok(offer)
    }

    /// Wait for the person to sign in and confirm the code in their browser. On `Ok` the
    /// device is signed in ([`Core::token`] is the token to keep, as carefully as before),
    /// and the value says as which account and until when, for showing.
    ///
    /// `pause` waits the seconds it is given; `tell` hears, before each ask, the seconds
    /// the code still works for. The endings, each a refusal with its own code and
    /// sentence: `sign_in_expired` (nobody confirmed in time; begin again),
    /// `sign_in_refused` (the person, or the service, said no on the page). To give up
    /// earlier, stop waiting: nothing is owed to the service.
    pub async fn finish_sign_in(
        &mut self,
        offer: &SignInOffer,
        mut pause: impl AsyncFnMut(u64),
        mut tell: impl FnMut(u64),
    ) -> Result<SignedIn, Error> {
        let (mut interval, mut waited) = (offer.interval, 0);
        let expired = || {
            ended("sign_in_expired", "nobody confirmed this sign-in in the browser before its code ran out; begin the sign-in again for a new code")
        };
        loop {
            if waited + interval > offer.expires_in {
                return Err(expired());
            }
            tell(offer.expires_in - waited);
            pause(interval).await;
            waited += interval;
            let asked = self.api.poll_sign_in(offer.secret.reveal()).ask(&self.transport).await;
            let refused = match asked {
                Ok(answer) => {
                    let token = answer["token"].as_str().filter(|token| !token.is_empty());
                    let token = token.ok_or_else(|| Error::Backend("a sign-in was confirmed and the answer has no token".into()))?;
                    self.api.sign(Token::new(token));
                    self.news(|| News::SignedIn);
                    let text = |field: &str| answer[field].as_str().unwrap_or("").to_string();
                    return Ok(SignedIn { account: text("account"), expires_at: text("expires_at") });
                }
                Err(Error::Refused(refused)) => refused,
                Err(other) => return Err(other),
            };
            match refused.code.as_str() {
                "authorization_pending" => {}
                // Asked too often for the service's liking: less often from now on.
                "slow_down" | "throttled" => interval = (interval + 5).min(POLL_AT_MOST),
                "expired_token" => return Err(expired()),
                "access_denied" => {
                    return Err(ended("sign_in_refused", "the sign-in was refused on the service's page; this device was not signed in"));
                }
                _ => return Err(Error::Refused(refused)),
            }
        }
    }

    /// Keep this device's sign-in in its store ([`store::ACCOUNT`]), where the next program on it finds the
    /// device signed in; and then end the sign-in that was kept there before, if it is another one for the
    /// same service. The service holds a device's keys to the sign-in that sent them for as long as that is
    /// good, so a device that signs in again goes on with its keys once the one before is over.
    ///
    /// Only the sign-in this store kept is ended: never another device's, nor an API key. The new one counts
    /// whatever becomes of that: where the earlier one could not be ended, the value is a sentence for the
    /// person, which the log has too, with what to do.
    pub async fn keep_sign_in(&mut self) -> Result<Option<String>, Error> {
        let token = self.token().map(|token| Zeroizing::new(token.reveal().to_string())).ok_or(Error::NotSignedIn)?;
        let kept = self.store.get(store::ACCOUNT).await.map_err(Error::Store)?.map(Zeroizing::new);
        let kept = kept.and_then(|text| serde_json::from_slice::<Value>(&text).ok()).unwrap_or_default();
        let base = self.api.base().to_string();
        let account = Zeroizing::new(serde_json::json!({"backend": base, "token": *token}).to_string());
        self.store.put(store::ACCOUNT, account.as_bytes()).await.map_err(Error::Store)?;
        let same_service = kept["backend"].as_str().is_some_and(|kept| kept.trim_end_matches('/') == base.trim_end_matches('/'));
        let earlier = kept["token"].as_str().filter(|kept| same_service && !kept.is_empty() && *kept != *token).map(Token::new).filter(|kept| !kept.is_api_key());
        let Some(earlier) = earlier else { return Ok(None) };
        let why = match self.api.sign_out_of(earlier).ask(&self.transport).await {
            // (Over already.)
            Ok(()) | Err(Error::NotSignedIn | Error::NotFound) => return Ok(None),
            Err(why) => why,
        };
        let said = format!("This device is signed in, but its sign-in from before could not be ended ({why}). Until that one is over, the service keeps this device's keys for it, and new ones would be made and sent. Sign it out in the app, at https://app.blindapi.ai, under Devices.");
        log::warn!(target: logs::SETUP, "{said}");
        Ok(Some(said))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a service may answer when a sign-in is begun, and what a device shows of it.
    #[test]
    fn a_person_is_sent_only_to_the_service_itself_with_a_code_they_can_read() {
        let base = "https://api.example";
        let answer = |change: &dyn Fn(&mut Value)| {
            let mut answer = serde_json::json!({"device_code": "a-made-up-device-secret", "user_code": "WDJB-MJHT",
                "verification_uri": "https://api.example/device", "verification_uri_complete": "https://api.example/device?code=WDJB-MJHT",
                "expires_in": 600, "interval": 5});
            change(&mut answer);
            SignInOffer::read(base, &answer)
        };
        let offer = answer(&|_| {}).unwrap();
        assert_eq!((offer.address.as_str(), offer.code.as_str(), offer.expires_in, offer.interval), ("https://api.example/device", "WDJB-MJHT", 600, 5));
        // What the device holds is in nothing it shows.
        assert!(!format!("{offer:?}").contains("device-secret") && !format!("{offer:?}").contains("WDJB"));
        // Another host, a look-alike, another scheme or port, a name before an @: refused,
        // for the address and for the one with the code in it.
        for elsewhere in ["https://evil.example/device", "https://api.example.evil.example/device", "http://api.example/device", "https://api.example:8443/device", "https://api.example@evil.example/device", "device", ""] {
            assert!(matches!(answer(&|a| a["verification_uri"] = elsewhere.into()), Err(Error::Release(_))), "{elsewhere}");
            assert!(matches!(answer(&|a| a["verification_uri_complete"] = elsewhere.into()), Err(Error::Release(_))), "{elsewhere}");
        }
        assert!(answer(&|a| a["verification_uri"] = "HTTPS://API.example/Device".into()).is_ok());
        assert!(answer(&|a| a["verification_uri_complete"] = Value::Null).unwrap().address_with_code.is_none());
        // A code nobody could read out, no code, nothing for the device to hold.
        for code in ["", "ab", "a code with spaces", "<script>", "ABCDEFGHIJKLM"] {
            assert!(matches!(answer(&|a| a["user_code"] = code.into()), Err(Error::Backend(_))), "{code}");
        }
        assert!(answer(&|a| a["device_code"] = "".into()).is_err() && answer(&|a| a["device_code"] = Value::Null).is_err());
        // The service's pace and patience are held inside the device's own.
        let hasty = answer(&|a| { a["interval"] = 0.into(); a["expires_in"] = 86_400.into(); }).unwrap();
        assert_eq!((hasty.interval, hasty.expires_in), (POLL_AT_LEAST, LONGEST));
        assert_eq!(answer(&|a| a["interval"] = 3600.into()).unwrap().interval, POLL_AT_MOST);
    }
}
