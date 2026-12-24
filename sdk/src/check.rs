//! What a call can refuse by itself, as a call of its own that sends nothing and needs no
//! session: a text too long, a name that cannot name a set of labels, labels never taught
//! or taught with another model, a set that teaches nothing, a model that does other work.
//! A session may start a machine, so a caller with none open asks these first and opens one
//! only for a call that will go through ([`Core::teach`], [`Core::classify`],
//! [`Core::text`] and [`Core::embed`] each begin with their own check, so that the rule is
//! written once; the calls that send a text again by hand have theirs beside them, such as
//! [`Core::check_text_again`]).
//!
//! They need the device to be set up, and not that its key can still be used: a retired key
//! is renewed by the call itself, and what the caller gave is read without it.

use blindapi_page::encoder::EncoderModel;
use blindapi_page::head::Head;
use blindapi_page::model::ClientModel;

use crate::class::{Class, Work};
use crate::device::{no_encoder, no_tagger, Core};
use crate::error::Error;
use crate::model_files::ModelFile;
use crate::store::{self, AsyncStore};
use crate::text::TextTask;
use crate::transport::AsyncTransport;
use crate::vectors::{Label, Teaching, VectorTask};

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// The client model's file as the set-up kept it, and the class and the work of its model.
    async fn model_file(&self) -> Result<(Class, Work, ModelFile), Error> {
        let kept = self.kept_release().await?;
        Ok((kept.class()?, kept.work()?, ModelFile::of(&kept.name, self.kept(&self.kept_as(store::CLIENT_MODEL)).await?)?))
    }

    /// `work` with this device's encoder: the one held ready, or one read from its file
    /// while the key is retired.
    pub(crate) async fn with_encoder<R>(&mut self, work: impl FnOnce(&EncoderModel, Class) -> Result<R, Error>) -> Result<R, Error> {
        match self.load().await {
            Ok(()) => {
                let keys = self.loaded.as_ref().expect("just loaded").encoder()?;
                work(&keys.model, keys.class())
            }
            Err(Error::KeyRetired(_)) => match self.model_file().await? {
                (class, does, file) if does.by_encoder() => work(&file.encoder()?, class),
                _ => Err(no_encoder()),
            },
            Err(other) => Err(other),
        }
    }

    /// Whether [`Core::text`] would take this text. Nothing is sent.
    pub async fn check_text(&mut self, text: &str) -> Result<(), Error> {
        let check = |model: &ClientModel| TextTask::new(model, text).map(|_| ());
        match self.load().await {
            Ok(()) => check(&self.loaded.as_ref().expect("just loaded").tagger()?.model),
            Err(Error::KeyRetired(_)) => match self.model_file().await? {
                (_, does, _) if does.by_encoder() => Err(no_tagger()),
                (_, _, file) => check(&file.tagger()?),
            },
            Err(other) => Err(other),
        }
    }

    /// Whether [`Core::teach`] would take this name and these labels. Nothing is sent.
    pub async fn check_teach(&mut self, name: &str, labels: &[Label]) -> Result<(), Error> {
        self.head_kept_as(name)?;
        self.with_encoder(|model, class| {
            Class::Spans.only(class, "a text's label")?;
            Teaching::new(model, labels).map(|_| ())
        })
        .await
    }

    /// Whether [`Core::classify`] would take this text and has labels taught as `name`.
    /// Nothing is sent.
    pub async fn check_classify(&mut self, name: &str, text: &str) -> Result<(), Error> {
        self.head_for(name, text).await.map(|_| ())
    }

    /// The head called `name`, for sorting `text` with. The labels must be there, and be
    /// this model's: a vector of one model is not compared with a head of another's.
    pub(crate) async fn head_for(&mut self, name: &str, text: &str) -> Result<Head, Error> {
        let head = self.head(name).await?;
        let untaught = || Error::NotSetUp(format!("no labels were taught as `{name}`; teach them first"));
        let never_taught = head.is_none();
        let found = self.with_encoder(|model, class| {
            Class::Spans.only(class, "a text's label")?;
            let head = head.ok_or_else(untaught)?;
            if head.encoder != model.name {
                return Err(Error::NotSetUp(format!(
                    "the labels `{name}` were taught with another model than the one in service; teach them again"
                )));
            }
            VectorTask::new(model, &[text])?;
            Ok(head)
        })
        .await;
        match found {
            // Not set up either: teaching is what comes first, and it sets the device up.
            Err(Error::NotSetUp(_)) if never_taught => Err(untaught()),
            found => found,
        }
    }

    /// Whether [`Core::embed`] would take this text: the model is one whose vectors may
    /// leave the device, by a rule its file states. Nothing is sent.
    pub async fn check_embed(&mut self, text: &str) -> Result<(), Error> {
        self.with_encoder(|model, class| {
            Class::Embeddings.only(class, "a text's vector that leaves the device")?;
            model.release_rule()?;
            VectorTask::new(model, &[text]).map(|_| ())
        })
        .await
    }
}
