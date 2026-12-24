//! A device goes on with the release its session is with.
//!
//! A service puts a newer release of a model in the place of the one a device was set up on
//! (`scribe-2` for `scribe-1`). Where that is on the same encryption parameters the device's
//! keys go on serving, and the next session is with the new release at once. What the device
//! reads a page and opens a reply by is the release's client model file, and with the old one
//! it would misread the new model without a word: two files that do not belong together. So
//! every request begins by holding the release its session names to the one this device's
//! files are of ([`Core::on_release_of`], from [`Core::current`]), before anything is read for
//! it or sealed. A newer one's file is fetched, one line of the log says so, and the request
//! goes on.
//!
//! The service names the release, and it is the party the keys are to be kept from. What it
//! can bring about here is what it could at the set-up, less this:
//!
//! * **The same model's line, and forward only.** The release named has to be this device's
//!   model with a higher number than the device has noted. An earlier one, another model's or
//!   a name that is neither is refused, and nothing is sealed.
//! * **One release, as the release itself has it.** The file is the one that the release in
//!   service hashes, and that release is the one the session named. It has to be one this
//!   library can read before the file in use gives way to it.
//! * **The same parameters.** A release on others is a change of key, which has its own way
//!   ([`crate::onward`]): the request is refused and says to run the set-up. So is one that
//!   takes its keys first in another part than this device's bundle was made for.
//! * **No mixed vectors.** Amber's vectors leave the device, and the caller holds them to each
//!   other. Those of another encoder are in another space, so nothing a device does by itself
//!   takes a release with one: not a session, not a renewal of the key ([`Core::renew`]), not a
//!   set-up a program runs because the service has moved on ([`Core::set_up_by_itself`]). The
//!   caller is told, and takes it by [`Core::set_up`], which says once what that means. Every
//!   vector says which encoder made it ([`crate::Embedding::encoder`]). (Cascade's labels are held to the
//!   encoder they were taught with by [`Core::classify`] itself.)
//! * **Nothing new to ask by.** The counts of the key, and what is not sent again under it
//!   ([`crate::unanswered`]), go by the key and the model's line, and a new release changes
//!   neither.
//!
//! How the file changes: it is kept beside the one in use, then the note of the release names
//! it, in one step and only over the note that was read, and then it takes its place. A
//! program that is stopped in between, or another that comes by, finds a note whose file is
//! beside the old one and puts it there ([`Core::client_model`]): the note says which file
//! belongs to it by its hash, and no other is read with it.


use crate::class::{Class, Work};
use crate::api::Release;
use crate::device::{of_use, sha256, Core, Kept, Progress};
use crate::error::Error;
use crate::logs;
use crate::model_files::ModelFile;
use crate::onward::file_of;
use crate::store::{self, AsyncStore};
use crate::transport::AsyncTransport;

/// The number of a release of `model`: `2` of `scribe-2`.
fn number(model: &str, release: &str) -> Option<u64> {
    let number = release.strip_prefix(model)?.strip_prefix('-')?;
    (!number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit())).then(|| number.parse().ok())?
}

/// Why nothing is sent where the service has only a release with another encoder: `what` as
/// [`Core::another_encoder`] says it.
pub(crate) fn stays_with_its_encoder(what: &str) -> Error {
    Error::Release(format!(
        "{what}, so nothing was sent. Run the set-up to go on with it, then embed all your texts again, and do not search the vectors you have with new ones"
    ))
}

/// What a set-up says that goes over to another encoder.
pub(crate) fn goes_over(what: &str) {
    log::warn!(target: logs::SETUP, "{what}. Embed your whole collection again, and until that is done do not search the vectors you have with new ones");
}

/// Whether this library reads the file, as a model that does this work.
fn readable(class: Class, work: Work, file: &ModelFile) -> Result<(), Error> {
    match work {
        Work::Label | Work::Vector => file.encoder().map(drop)?,
        Work::Page | Work::Text => {
            if file.tagger()?.text.is_some() != (work == Work::Text) {
                return Err(Error::Unusable("it is a file of another kind of model".into()));
            }
        }
    }
    of_use(class, file)
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// The keys held ready are read by the files of the release `served`, which the session is
    /// with; `None` where the service did not say. Fetches them where that is a newer one.
    pub(crate) async fn on_release_of(&mut self, served: Option<&str>) -> Result<(), Error> {
        let Some(served) = served else { return Ok(()) };
        if self.loaded.as_ref().is_some_and(|loaded| loaded.kept.name == served) {
            return Ok(());
        }
        // Another program may have the files here already.
        let kept = self.kept_release().await?;
        if kept.name != served {
            self.go_on_with(&kept, served).await?;
        }
        // (Reading the note's file puts it in its place.)
        self.loaded = None;
        self.load().await
    }

    async fn go_on_with(&mut self, had: &Kept, served: &str) -> Result<(), Error> {
        let model = had.model_name();
        let Some(now) = number(&model, served) else {
            return Err(Error::Release(format!("the session is with `{served}`, which is no release of {model}; nothing was sent")));
        };
        if number(&model, &had.name).is_some_and(|had| now <= had) {
            return Err(Error::Release(format!(
                "the session is with {served}, and this device has gone on to {}; nothing was sent: end the session and open another, and if that one is no later, run the set-up, which goes by the release in service",
                had.name
            )));
        }
        let release = self.api.release_of(&model).ask(&self.transport).await?;
        let class = self.judged(Some(&model), &release).await?;
        if release.params.sha256 != had.params_sha256 {
            return Err(Error::NotSetUp(format!(
                "the service has {} in service, whose encryption parameters are not those of this device's keys; run the set-up, which makes and sends new ones",
                release.name
            )));
        }
        if release.name != served {
            return Err(Error::Server(format!(
                "the session is with {served}, and the service has gone on to {}: end the session and open another",
                release.name
            )));
        }
        let first = release.first.as_ref().map(|first| &first.chain);
        if had.first_params_sha256.is_some() && had.first_params_sha256.as_ref() != first {
            return Err(Error::NotSetUp(format!("{served} takes the first part of a device's keys another way; run the set-up")));
        }
        let mut fetched = 0;
        let file = self.release_file(store::CLIENT_MODEL, "the client model", &release.client_model, &mut |_| fetched = release.client_model.size).await?;
        let file = ModelFile::of(&release.name, file)?;
        // (What is refused stays beside the file in use, so that the next request does not
        // fetch it again.)
        if let Err(why) = readable(class, had.work()?, &file) {
            return Err(Error::Release(format!("the client model of {served} is not one this version of the library can work with ({why}); this device stays on {}", had.name)));
        }
        if let Some(what) = self.fetched_encoder(class, &release).await? {
            return Err(stays_with_its_encoder(&what));
        }
        // The service chose how long the file took: the class may have gone on to later
        // parameters meanwhile.
        self.go_on_to(class, &had.params_sha256, false).await?;
        let now = Kept {
            name: release.name.clone(),
            model: release.model.clone(),
            client_model_sha256: release.client_model.sha256.clone(),
            ciphertext_bytes: release.ciphertext_bytes,
            limits: release.limits.clone(),
            ..had.clone()
        };
        let mut noted = String::new();
        let mut note = |kept: Option<&[u8]>| {
            let there = kept.and_then(|kept| serde_json::from_slice::<Kept>(kept).ok());
            match there {
                Some(there) if (&there.name, &there.client_model_sha256) != (&had.name, &had.client_model_sha256) => {
                    noted = there.name;
                    kept.unwrap_or_default().to_vec()
                }
                _ => {
                    noted = now.name.clone();
                    serde_json::to_vec(&now).expect("plain data")
                }
            }
        };
        self.store.update(&self.kept_as(store::RELEASE), &mut note).await.map_err(Error::Store)?;
        if noted != served {
            return Err(Error::Server(format!("another program on this device has gone on to {noted} meanwhile: end the session and open another")));
        }
        let how = match fetched {
            0 => "its client file is here already".to_string(),
            size => format!("its client file was fetched, {:.1} MB", size as f64 / 1e6),
        };
        log::info!(target: logs::SETUP, "the service has {served} in the place of {}: {how}, and this device goes on with it under the keys it has", had.name);
        Ok(())
    }

    /// Whether `release` holds another encoder than the one this device's vectors were made
    /// with, in words; `None` where it does not, where the class's vectors do not leave the
    /// device, and on a device that has made none yet. Its client file is fetched for that and
    /// kept beside the one in use, so that it is fetched once.
    pub(crate) async fn another_encoder(&mut self, class: Class, release: &Release, tell: &mut impl FnMut(Progress)) -> Result<Option<String>, Error> {
        if class != Class::Embeddings || self.kept_release().await.is_err() {
            return Ok(None);
        }
        self.release_file(store::CLIENT_MODEL, "the client model", &release.client_model, tell).await?;
        self.fetched_encoder(class, release).await
    }

    /// The same from what is here already: `None` also where the file was not fetched.
    pub(crate) async fn fetched_encoder(&self, class: Class, release: &Release) -> Result<Option<String>, Error> {
        if class != Class::Embeddings {
            return Ok(None);
        }
        let next = file_of(self.model.as_deref(), store::CLIENT_MODEL, true);
        let Some(after) = self.store.get(&next).await.map_err(Error::Store)?.filter(|file| sha256(file) == release.client_model.sha256) else {
            return Ok(None);
        };
        let before = self.store.get(&self.kept_as(store::CLIENT_MODEL)).await.map_err(Error::Store)?;
        // (A file in use that cannot be read has made no vector.)
        let had = self.kept_release().await?.name;
        let Some(before) = before.and_then(|file| ModelFile::of(&had, file).ok()?.encoder().ok()) else {
            return Ok(None);
        };
        let after = ModelFile::of(&release.name, after)?.encoder()?;
        Ok((before.name != after.name).then(|| {
            format!("the service has {} in the place of {had}, which is another encoder: its vectors cannot be compared with the ones you have", release.name)
        }))
    }

    /// The client model file that belongs to the release `kept` names. One that was on its way
    /// into its place when a program was stopped is put there.
    pub(crate) async fn client_model(&mut self, kept: &Kept) -> Result<ModelFile, Error> {
        let name = self.kept_as(store::CLIENT_MODEL);
        let there = self.kept(&name).await?;
        if sha256(&there) == kept.client_model_sha256 {
            return ModelFile::of(&kept.name, there);
        }
        let next = file_of(self.model.as_deref(), store::CLIENT_MODEL, true);
        match self.store.get(&next).await.map_err(Error::Store)? {
            Some(file) if sha256(&file) == kept.client_model_sha256 => {
                self.store.put(&name, &file).await.map_err(Error::Store)?;
                self.store.remove(&next).await.map_err(Error::Store)?;
                ModelFile::of(&kept.name, file)
            }
            _ => Err(Error::NotSetUp(format!("the client model kept here is not that of {}; run the set-up", kept.name))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::number;

    #[test]
    fn a_release_is_its_model_and_a_number() {
        assert_eq!((number("scribe", "scribe-2"), number("scribe", "scribe-10")), (Some(2), Some(10)));
        for other in ["scribe", "scribe-", "scribe-+2", "scribe-2b", "scribe-x", "scribe-2-3", "scribe2", "tacet-2", " scribe-2", "scribe-99999999999999999999"] {
            assert_eq!(number("scribe", other), None, "{other}");
        }
    }
}
