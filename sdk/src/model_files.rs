//! The client model files this library reads, by their SHA-256: the one table below.
//!
//! A release's client model file says how a text or a page becomes what is encrypted: its
//! tokens, its rows, how many ciphertexts it goes as. The server hands it out, and the server
//! is the party the text is to be kept from. A file of its own making would tell it things
//! without a single decryption: one whose tokens grow where a text holds a certain word shows
//! in the number of ciphertexts whether it does; one that has no usable row for that word
//! makes the device send nothing for the text at all. So a device reads no file but the ones
//! this library carries by their hash, as it makes keys for no chain but the ones it carries
//! ([`blindapi_crypto::chain::PINS`]).
//!
//! The price is that a new model needs a new version of the library: a release that is not in
//! the table is refused, before anything is fetched or made for it, with a sentence that says
//! so. The table is part of the source, so whoever reads the library can say which files its
//! devices read, and look at them.
//!
//! What is not this table's to settle is said in `lying-server.md` beside this file: every
//! other thing a server says, and what it could learn or bring about by it.
//!
//! To add a release: its name and number, and the hash of the file itself, taken from the file
//! and not from what the service says of it.

use blindapi_page::encoder::EncoderModel;
use blindapi_page::model::ClientModel;

use crate::class::Class;
use crate::device::sha256;
use crate::error::Error;

/// Every client model file a device reads: the release, and the SHA-256 of its file as 64
/// lower-case hex digits.
pub const MODEL_FILES: [(&str, &str); 9] = [
    ("scribe-1", "4db13f0e15b8b04e4ca5f7baee85091b1ab7d0efa51f09ea9137bceb7cbcda22"),
    ("scribe-2", "03a44672d1fd5233abb5d47c3a53f8b4597a190d0972f85d5cdbd7c83d1f591f"),
    ("tacet-1", "2e20399ff85db33fe115b9e330b759f68cfe6cc867159165a18cd867c8b30e38"),
    ("tacet-fast-1", "9d7c7d378542a4771781631eadb54f4c38cf2a8cbf80fa360c55308f629f3dfe"),
    ("heron-1", "938001a6fdfb9314f529253ad8fe99ceadd609ad8a99625b71a78f59cd331b2d"),
    ("heron-fast-1", "9c900a25dc3c828a3e3ba6402859658030d40fcaecd146784c3e5744d94e3cb6"),
    ("cascade-1", "abdf31c267a5439e81c8658ae05c88930822180c47e219901f371e4614d5a3da"),
    ("cascade-fast-1", "0217c9d371581fafac872074e9861e01055fc19bc1c24e081c72d2bb147dd55a"),
    ("amber-1", "865bacd348e470c151195fe567d6540a7028debce1a2f3f3dc699d0df299c71b"),
];

/// A client model file that was found in the table. The library reads a model from nothing
/// else.
pub(crate) struct ModelFile(Vec<u8>);

fn refused(release: &str) -> Error {
    // (What the server calls a release is shown only where it is a name.)
    let named = Class::of(release).is_some();
    let which = if named { format!(" ({release})") } else { String::new() };
    Error::Release(format!("This model needs a newer version of blindapi. Please update.{which}"))
}

/// Whether a device reads the file with this hash as the client model of this release: asked
/// of what a release states, before its file is fetched.
pub(crate) fn accepted(release: &str, hash: &str) -> Result<(), Error> {
    match MODEL_FILES.contains(&(release, hash)) || made_up() {
        true => Ok(()),
        false => Err(refused(release)),
    }
}

impl ModelFile {
    /// The client model file of the release named, by the hash of the bytes themselves.
    pub(crate) fn of(release: &str, bytes: Vec<u8>) -> Result<ModelFile, Error> {
        accepted(release, &sha256(&bytes))?;
        Ok(ModelFile(bytes))
    }

    /// A file somebody hands to the library with no release named: any of the table's.
    pub(crate) fn any(bytes: &[u8]) -> Result<ModelFile, Error> {
        let hash = sha256(bytes);
        match MODEL_FILES.iter().any(|(_, known)| *known == hash) || made_up() {
            true => Ok(ModelFile(bytes.to_vec())),
            false => Err(refused("")),
        }
    }

    pub(crate) fn tagger(&self) -> Result<ClientModel, Error> {
        Ok(ClientModel::from_bytes(&self.0)?)
    }

    pub(crate) fn encoder(&self) -> Result<EncoderModel, Error> {
        Ok(EncoderModel::from_bytes(&self.0)?)
    }
}

/// In a build for tests, whose models are cut down or made up, any file is read unless the
/// test asked for the table ([`hold_to_the_table`]). In every other build this is `false`.
#[cfg(any(test, feature = "test-only"))]
fn made_up() -> bool {
    !HELD.with(std::cell::Cell::get)
}

#[cfg(not(any(test, feature = "test-only")))]
fn made_up() -> bool {
    false
}

#[cfg(any(test, feature = "test-only"))]
thread_local! {
    static HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// In a build for tests only: hold this thread's devices to the table, as every device of a
/// user's is.
#[cfg(any(test, feature = "test-only"))]
pub fn hold_to_the_table(held: bool) {
    HELD.with(|now| now.set(held));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_one_line_a_release_of_a_known_model() {
        for (index, (release, hash)) in MODEL_FILES.iter().enumerate() {
            assert!(Class::of(release).is_some() && release.rsplit_once('-').unwrap().1.parse::<u64>().is_ok(), "{release}");
            assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{release}");
            assert!(!MODEL_FILES[..index].iter().any(|(other, same)| other == release || same == hash), "{release}");
        }
        // Every model has a release here, or it could not be used at all.
        for (model, ..) in crate::class::MODELS {
            assert!(MODEL_FILES.iter().any(|(release, _)| release.rsplit_once('-').unwrap().0 == model), "{model}");
        }
    }

    #[test]
    fn a_file_is_its_releases_own() {
        hold_to_the_table(true);
        let (one, other) = (MODEL_FILES[0], MODEL_FILES[2]);
        assert!(accepted(one.0, one.1).is_ok() && accepted(other.0, other.1).is_ok());
        for (release, hash) in [(one.0, other.1), (other.0, one.1), ("scribe-3", one.1), ("scribe", one.1), (one.0, ""), ("", one.1), (one.0, &one.1.to_uppercase()[..])] {
            let Err(Error::Release(why)) = accepted(release, hash) else { panic!("{release} {hash}") };
            assert!(why.starts_with("This model needs a newer version of blindapi. Please update."), "{why}");
        }
        assert!(ModelFile::of("scribe-1", b"BAPM and something".to_vec()).is_err() && ModelFile::any(b"BAPM").is_err());
        // What is no release's name is not repeated to a person.
        assert!(!accepted("\u{1b}[2J", "").unwrap_err().to_string().contains('['));
    }
}
