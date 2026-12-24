//! The user's vault as the device holds it: flat keys (`name.given`, `login.acme.password`)
//! in a fixed order, the formats the device derives from them (`phone.dashed`, `card.exp`),
//! and the sites each saved login belongs to.
//!
//! It has no `Debug` output of its values, and overwrites them in memory when it is gone.
//!
//! A secret can also be left out and asked for when it is needed ([`Vault::asking`]): the vault
//! then knows that there is one, and has it to type from when it is handed in until the next page
//! ([`Vault::ask_again`]). To know it again, on that page and on every later one, it is held until
//! it is wiped.
//!
//! A password, a card's number and its code are taken out of a page before the model reads it
//! ([`Vault::hidden`]): the ones of every site, and the ones that were asked for as well.

use std::sync::OnceLock;

use regex::Regex;
use zeroize::{Zeroize, Zeroizing};

use crate::rules::is_secret;
use crate::snapshot::{is_control, Page};
use crate::spotted::{self, Place};

/// The keys the device derives, in their order.
pub const FORMATS: [&str; 8] = [
    "phone.dashed",
    "phone.paren",
    "phone.digits",
    "dob.us",
    "dob.year",
    "dob.month",
    "dob.day",
    "card.exp",
];

#[derive(Clone, Default, PartialEq)]
pub struct Vault {
    values: Vec<(String, String)>,
    /// Site name (the middle of `login.<site>.password`) and the domains it was saved for.
    sites: Vec<(String, Vec<String>)>,
    /// Secrets that a person is asked for, by their keys.
    asked: Vec<String>,
    /// The ones that were handed in for the page at hand: to type.
    given: Vec<(String, Zeroizing<String>)>,
    /// Secrets to know again and never to type: every one that was handed in, and in one site's
    /// vault every secret of the whole ([`Vault::for_site`]).
    known: Vec<(String, Zeroizing<String>)>,
}

impl Drop for Vault {
    fn drop(&mut self) {
        self.values.iter_mut().for_each(|(_, value)| value.zeroize());
    }
}

#[derive(Debug, PartialEq)]
pub enum VaultError {
    /// A key or value the prompt's line-per-entry form cannot carry.
    Unusable(String),
    /// Only a secret is asked for: a login's password, the card's number and its code.
    NotASecret(String),
    /// Nobody is asked for a secret in this version ([`Vault::asking`]).
    NobodyIsAsked(String),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::Unusable(key) => write!(f, "vault entry {key} cannot be used"),
            VaultError::NobodyIsAsked(key) => write!(f, "vault entry {key} has no value"),
            VaultError::NotASecret(key) => write!(f, "vault entry {key} has no value: only a password (`login.SITE.password`), `card.number` and `card.cvc` can be left to be asked for"),
        }
    }
}

impl std::error::Error for VaultError {}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Vault({} entries)", self.values.len() + self.asked.len())
    }
}

/// A saved login's key begins `login.SITE.`, the site's name in lower-case letters, digits
/// and hyphens. (It was letters only: a site named with a digit or a hyphen never matched,
/// so its login was never filled, and had it been, the check of the frame's and the form's
/// domain would have been passed over.)
fn site_login() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^login\.[a-z0-9-]+\.").expect("a fixed pattern"))
}

/// A vault key without the site name, so one label covers every site's login.
pub fn general(key: &str) -> String {
    site_login().replace(key, "login.").into_owned()
}

/// The site a login key belongs to (`acme` for `login.acme.password`).
pub fn login_site(key: &str) -> Option<&str> {
    let end = site_login().find(key)?.end();
    Some(&key["login.".len()..end - 1])
}

/// One of the [`FORMATS`] from the stored values it is made of.
pub fn derive<'a>(key: &str, stored: &dyn Fn(&str) -> Option<&'a str>) -> Option<String> {
    let phone = || {
        let phone: Vec<char> = stored("phone")?.chars().collect();
        let digits = &phone[phone.len().saturating_sub(10)..];
        let part = |from: usize, to: usize| -> String {
            digits[from.min(digits.len())..to.min(digits.len())]
                .iter()
                .collect()
        };
        Some((part(0, 3), part(3, 6), part(6, usize::MAX)))
    };
    let dob = |index: usize| stored("dob")?.split('-').nth(index).map(str::to_string);
    match key {
        "phone.dashed" => phone().map(|(a, b, c)| format!("{a}-{b}-{c}")),
        "phone.paren" => phone().map(|(a, b, c)| format!("({a}) {b}-{c}")),
        "phone.digits" => phone().map(|(a, b, c)| format!("{a}{b}{c}")),
        "dob.us" => {
            // A date needs at least its three parts.
            let (year, month, day) = (dob(0)?, dob(1)?, dob(2)?);
            Some(format!("{month}/{day}/{year}"))
        }
        "dob.year" => dob(0),
        "dob.month" => dob(1),
        "dob.day" => dob(2),
        "card.exp" => {
            let month = stored("card.exp_month")?;
            let year: String = stored("card.exp_year")?.chars().skip(2).collect();
            Some(format!("{month}/{year}"))
        }
        _ => None,
    }
}

impl Vault {
    /// Entries in the order given, which is the order the prompt lists them in. A key or
    /// value with a line break, or a key with `=`, is refused: the prompt has one entry a
    /// line. So is a login's key that does not name its site (`login.SITE.WHAT`): the rules
    /// tie a login to its site by that name, and a login that named none would be tied to
    /// nothing.
    pub fn new(values: Vec<(String, String)>) -> Result<Vault, VaultError> {
        for (i, (key, value)) in values.iter().enumerate() {
            let broken = |s: &str| crate::py::splitlines(s).len() > 1 || s.ends_with('\n');
            let repeated = values[..i].iter().any(|(k, _)| k == key);
            let siteless = key.starts_with("login.") && site_login().find(key).is_none_or(|site| site.end() == key.len());
            if key.is_empty() || key.contains('=') || broken(key) || broken(value) || repeated || siteless {
                return Err(VaultError::Unusable(key.clone()));
            }
        }
        let mut vault = Vault::default();
        vault.values = values;
        Ok(vault)
    }

    /// Secrets that have no value here and that a person is asked for when a field is to be
    /// filled with one.
    ///
    /// **Not in use yet**: in a build for users a key without a value is an error, and only the
    /// library's own tests have this.
    pub fn asking(mut self, keys: &[&str]) -> Result<Vault, VaultError> {
        if let (false, Some(key)) = (cfg!(feature = "test-only"), keys.first()) {
            return Err(VaultError::NobodyIsAsked(key.to_string()));
        }
        for key in keys {
            let password = login_site(key).is_some_and(|site| *key == format!("login.{site}.password"));
            if !password && !["card.number", "card.cvc"].contains(key) {
                return Err(VaultError::NotASecret(key.to_string()));
            }
            if self.keys().any(|known| known == *key) {
                return Err(VaultError::Unusable(key.to_string()));
            }
            self.asked.push(key.to_string());
        }
        Ok(self)
    }

    /// The secrets a person is asked for.
    pub fn asked(&self) -> &[String] {
        &self.asked
    }

    /// Whether the vault has this entry, or a person is asked for it.
    pub fn has(&self, key: &str) -> bool {
        self.asked.iter().any(|asked| asked == key) || self.get(key).is_some()
    }

    /// A secret somebody was asked for. It is there from now on as any value is, until
    /// [`Vault::ask_again`], and is known again until [`Vault::wipe`].
    pub fn hand_in(&mut self, key: &str, value: Zeroizing<String>) -> Result<(), VaultError> {
        if !self.asked.iter().any(|asked| asked == key) || value.is_empty() || value.chars().any(char::is_control) {
            return Err(VaultError::Unusable(key.to_string()));
        }
        self.given.retain(|(given, _)| given != key);
        if !self.known.iter().any(|(known, there)| known == key && *there == value) {
            self.known.push((key.to_string(), value.clone()));
        }
        self.given.push((key.to_string(), value));
        Ok(())
    }

    /// What was handed in for this key, if it was for the page at hand.
    pub fn given(&self, key: &str) -> Option<&str> {
        self.given.iter().find(|(given, _)| given == key).map(|(_, value)| value.as_str())
    }

    /// What was handed in is typed nowhere any more: the next field for it is asked for anew. It is
    /// still known again where a page shows it.
    pub fn ask_again(&mut self) {
        self.given.clear();
    }

    /// Whatever was handed in is overwritten and gone.
    pub fn wipe(&mut self) {
        self.given.clear();
        self.known.clear();
    }

    /// Whether anything that was handed in is still held.
    pub fn holds(&self) -> bool {
        !self.given.is_empty() || !self.known.is_empty()
    }

    /// Every secret there is to know again, by its key.
    fn secrets(&self) -> impl Iterator<Item = (&str, &str)> {
        let stored = self.values.iter().filter(|(key, _)| is_secret(key)).map(|(key, value)| (key.as_str(), value.as_str()));
        stored.chain(self.known.iter().map(|(key, value)| (key.as_str(), value.as_str())))
    }

    /// Say which domains a saved login belongs to: `acme` and `acme.example` let
    /// `login.acme.*` be used on `acme.example` and on hosts under it.
    pub fn with_site(mut self, site: &str, domains: &[&str]) -> Vault {
        self.sites.retain(|(name, _)| name != site);
        self.sites.push((
            site.to_string(),
            domains.iter().map(|d| d.to_lowercase()).collect(),
        ));
        self
    }

    /// The same sites and none of the values: enough to say where a login may be.
    pub fn sites_alone(&self) -> Vault {
        let mut vault = Vault::default();
        vault.sites = self.sites.clone();
        vault
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.values.iter().map(|(k, _)| k.as_str()).chain(self.asked.iter().map(String::as_str))
    }

    pub fn entries(&self) -> &[(String, String)] {
        &self.values
    }

    fn stored(&self, key: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .or_else(|| self.given(key))
    }

    /// A stored value or a derived format. `None` for a key that is not there,
    /// or where a value is too malformed to derive the format from.
    pub fn get(&self, key: &str) -> Option<String> {
        match self.stored(key) {
            Some(value) => Some(value.to_string()),
            None => derive(key, &|k| self.stored(k)),
        }
    }

    /// Turn an action's value into the text to type: `$key` becomes the vault value.
    pub fn resolve(&self, value: &str) -> Option<String> {
        match value.strip_prefix('$') {
            Some(key) => self.get(key),
            None => Some(value.to_string()),
        }
    }

    /// The entries a page on `site` may need: the identity, the card, and that site's
    /// login only, as a password manager matches logins to the site. (Nothing that was handed
    /// in to type: that is in one place alone.) Every secret is still known again, the other
    /// sites' too: a password that somebody typed on the wrong page is one.
    pub fn for_site(&self, site: &str) -> Vault {
        let own = format!("login.{site}.");
        let fits = |key: &str| !key.starts_with("login.") || key.starts_with(&own);
        Vault {
            values: self
                .values
                .iter()
                .filter(|(k, _)| fits(k))
                .cloned()
                .collect(),
            sites: self.sites.clone(),
            asked: self.asked.iter().filter(|key| fits(key)).cloned().collect(),
            given: Vec::new(),
            known: self.secrets().map(|(key, value)| (key.to_string(), Zeroizing::new(value.to_string()))).collect(),
        }
    }

    /// One of the [`FORMATS`], where the stored values make it.
    pub fn derived(&self, key: &str) -> Option<String> {
        derive(key, &|key| self.stored(key))
    }

    /// The secrets, the longest first (one may hold another), as `(key, name, value)`.
    fn longest_first<'a>(mut values: Vec<(&'a str, String, &'a str)>) -> Vec<(&'a str, String, &'a str)> {
        values.retain(|(_, _, value)| !value.is_empty());
        values.sort_by_key(|(_, _, value)| std::cmp::Reverse(value.chars().count()));
        values
    }

    /// The page as the model reads it: with the secrets taken out where a text of the page has them,
    /// and the key's name in the place of each ([`crate::spotted`] says how they are found, and what
    /// is done about one that is an ordinary word or a short number).
    ///
    /// Any other value stays as the page shows it, but where a field holds just it
    /// ([`crate::prompt::compact`]).
    pub fn hidden(&self, mut page: Page) -> Page {
        let secrets = Vault::longest_first(self.secrets().map(|(key, value)| (key, general(key), value)).collect());
        for (key, name, value) in &secrets {
            for element in &mut page.elements {
                let named = if is_control(&element.role) || element.role == "option" { Place::Label } else { Place::Text };
                let once = |text: &mut String, place| {
                    let without = spotted::without_secret(text, place, key, name, value);
                    if without != *text {
                        *text = without;
                    }
                };
                once(&mut element.name, named);
                once(&mut element.value, Place::Text);
                once(&mut element.placeholder, Place::Label);
                once(&mut element.selected, Place::Label);
                element.options.iter_mut().for_each(|option| once(option, Place::Label));
            }
        }
        page
    }

    /// The same for a text of the user's own, the task.
    pub fn without_secrets(&self, text: &str) -> String {
        let secrets = Vault::longest_first(self.secrets().map(|(key, value)| (key, general(key), value)).collect());
        secrets.iter().fold(text.to_string(), |text, (key, name, value)| spotted::without_secret(&text, Place::Text, key, name, value))
    }

    /// The domains a saved login's site was saved for.
    pub fn domains(&self, site: &str) -> &[String] {
        self.sites
            .iter()
            .find(|(name, _)| name == site)
            .map_or(&[], |(_, d)| d.as_slice())
    }

    /// The saved login whose site `host` belongs to, if any.
    pub fn site_of(&self, host: &str) -> Option<&str> {
        self.sites
            .iter()
            .find(|(_, domains)| domains.iter().any(|d| host_within(host, d)))
            .map(|(name, _)| name.as_str())
    }
}

/// Whether `host` is `domain` or a host under it.
pub fn host_within(host: &str, domain: &str) -> bool {
    let (host, domain) = (host.to_lowercase(), domain.to_lowercase());
    !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> Vault {
        let pairs = [
            ("phone", "+16175550142"),
            ("dob", "1991-04-23"),
            ("card.exp_month", "07"),
            ("card.exp_year", "2029"),
            ("login.acme.username", "mayao"),
            ("login.acme.password", "R7#kq2!vLp9w"),
            ("login.fernway.password", "F3rn#way!Okf"),
        ];
        Vault::new(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
        .unwrap()
        .with_site("acme", &["acme.example"])
    }

    #[test]
    fn formats() {
        let v = vault();
        assert_eq!(v.resolve("$phone.dashed").unwrap(), "617-555-0142");
        assert_eq!(v.resolve("$phone.paren").unwrap(), "(617) 555-0142");
        assert_eq!(v.resolve("$phone.digits").unwrap(), "6175550142");
        assert_eq!(v.resolve("$dob.us").unwrap(), "04/23/1991");
        assert_eq!(v.resolve("$card.exp").unwrap(), "07/29");
        assert_eq!(v.resolve("$nothing"), None);
        assert_eq!(v.resolve("as it is").unwrap(), "as it is");
    }

    #[test]
    fn only_the_sites_own_login() {
        let site = vault().for_site("acme");
        assert!(site.get("login.acme.password").is_some());
        assert!(site.get("login.fernway.password").is_none());
        assert!(site.get("phone").is_some());
    }

    #[test]
    fn keys_and_sites() {
        assert_eq!(general("login.acme.password"), "login.password");
        assert_eq!(general("card.number"), "card.number");
        assert_eq!(login_site("login.acme.password"), Some("acme"));
        assert_eq!(login_site("login.password"), None);
        let v = vault();
        assert_eq!(v.site_of("www.acme.example"), Some("acme"));
        assert_eq!(v.site_of("notacme.example"), None);
        assert_eq!(v.site_of("acme.example.evil.test"), None);
    }

    /// A site's name may have digits and hyphens, and a login key that names no site
    /// is no vault entry at all.
    #[test]
    fn a_login_key_names_its_site() {
        for (key, site) in [("login.acme.password", "acme"), ("login.shop24.password", "shop24"), ("login.my-bank.username", "my-bank"), ("login.4chan.email", "4chan")] {
            assert_eq!(login_site(key), Some(site), "{key}");
            assert_eq!(general(key), format!("login.{}", key.rsplit('.').next().unwrap()), "{key}");
            assert!(Vault::new(vec![(key.to_string(), "x".to_string())]).is_ok(), "{key}");
        }
        // A site whose login was saved for it is found again by its host.
        let v = Vault::new(vec![("login.shop24.password".to_string(), "x".to_string())]).unwrap().with_site("shop24", &["shop24.example"]);
        assert_eq!(v.site_of("www.shop24.example"), Some("shop24"));
        assert!(v.for_site("shop24").get("login.shop24.password").is_some());
        // Keys that name no site the rules could tie them to.
        for key in ["login.password", "login.Acme.password", "login.my_bank.password", "login..password", "login.acme.", "login.acme"] {
            assert_eq!(login_site(key).filter(|_| !key.ends_with('.')), None, "{key}");
            assert_eq!(Vault::new(vec![(key.to_string(), "x".to_string())]), Err(VaultError::Unusable(key.to_string())), "{key}");
        }
        // Other keys are as they were.
        assert!(Vault::new(vec![("loginname".to_string(), "x".to_string())]).is_ok());
    }

    #[test]
    fn entries_the_prompt_cannot_carry_are_refused() {
        let bad = vec![("email".to_string(), "a\nlogin.x.password=b".to_string())];
        assert!(Vault::new(bad).is_err());
        assert!(Vault::new(vec![("a=b".to_string(), "c".to_string())]).is_err());
    }
}
