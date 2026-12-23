//! The user's vault as the device holds it: flat keys (`name.given`, `login.acme.password`)
//! in a fixed order, the formats the device derives from them (`phone.dashed`, `card.exp`),
//! and the sites each saved login belongs to.
//!
//! The vault never leaves the device. It has no `Debug` output of its values.

use std::sync::OnceLock;

use regex::Regex;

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
}

#[derive(Debug, PartialEq)]
pub enum VaultError {
    /// A key or value the prompt's line-per-entry form cannot carry.
    Unusable(String),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::Unusable(key) => write!(f, "vault entry {key} cannot be used"),
        }
    }
}

impl std::error::Error for VaultError {}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Vault({} entries)", self.values.len())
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
        Ok(Vault {
            values,
            sites: Vec::new(),
        })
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

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.values.iter().map(|(k, _)| k.as_str())
    }

    pub fn entries(&self) -> &[(String, String)] {
        &self.values
    }

    fn stored(&self, key: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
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
    /// login only, as a password manager matches logins to the site.
    pub fn for_site(&self, site: &str) -> Vault {
        let own = format!("login.{site}.");
        Vault {
            values: self
                .values
                .iter()
                .filter(|(k, _)| !k.starts_with("login.") || k.starts_with(&own))
                .cloned()
                .collect(),
            sites: self.sites.clone(),
        }
    }

    /// One of the [`FORMATS`], where the stored values make it.
    pub fn derived(&self, key: &str) -> Option<String> {
        derive(key, &|key| self.stored(key))
    }

    /// `text` with the key's name in the place of every value of the vault, in any of its
    /// forms: for words that come from elsewhere and may repeat what was typed (a browser's
    /// error). A value of less than four characters is replaced where it stands by itself, and
    /// not inside a word that happens to have it.
    pub fn without_values(&self, text: &str) -> String {
        let stored = self.values.iter().map(|(key, value)| (value.clone(), general(key)));
        let derived = FORMATS.iter().filter_map(|key| Some((self.derived(key)?, key.to_string())));
        let mut values: Vec<(String, String)> = stored.chain(derived).filter(|(value, _)| !value.is_empty()).collect();
        // The longest first: one may hold another.
        values.sort_by_key(|(value, _)| std::cmp::Reverse(value.chars().count()));
        let mut text = text.to_string();
        for (value, key) in &values {
            let short = value.chars().count() < 4;
            let mut out = String::with_capacity(text.len());
            let mut rest = text.as_str();
            while let Some(at) = rest.find(value.as_str()) {
                let (before, after) = (&rest[..at], &rest[at + value.len()..]);
                let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
                let inside = short && (word(before.chars().next_back().or(out.chars().next_back())) || word(after.chars().next()));
                out.push_str(before);
                match inside {
                    true => out.push_str(value),
                    false => {
                        out.push('$');
                        out.push_str(key);
                    }
                }
                rest = after;
            }
            out.push_str(rest);
            text = out;
        }
        text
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
        // Words that repeat a value, in any of its forms, have the key's name instead.
        assert_eq!(
            v.without_values("fill e3 \"R7#kq2!vLp9w\": timeout; \"(617) 555-0142\", 07/29 for mayao, page 107 of 07"),
            "fill e3 \"$login.password\": timeout; \"$phone.paren\", $card.exp for $login.username, page 107 of $card.exp_month"
        );
        assert_eq!(v.without_values("no value here"), "no value here");
        assert_eq!(Vault::default().without_values("x"), "x");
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
