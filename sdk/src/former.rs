//! The class of key there is no more: `vectors`, Cascade's own until the library's 0.1.0a5.
//! Cascade's labels are let out under the key of `spans` since, so a device that has one of the
//! old keys puts it away.
//!
//! Nothing is taken from it. Cascade is served by the key of `spans` if the device has one,
//! and by a new one if not: a key is never carried over to another class, whatever would be
//! saved by it. What was taught to Cascade is kept by its model and not by a key, as it is
//! when a key is renewed, and goes on being used.
//!
//! The order is the one that leaves nothing in use half way. The count first, which says from
//! then on that the key is used for nothing: a program of an earlier version that still holds
//! it ready asks the count before it seals anything. Then the key and everything as secret.
//! Then its bundles on the service, and the note that names each one only after the service has
//! answered. Where it does not answer, the note stays, and the next program that uses the class
//! asks again.

use zeroize::Zeroizing;

use crate::class::Class;
use crate::device::Core;
use crate::error::Error;
use crate::gone::NOTE;
use crate::logs;
use crate::onward::REACHED;
use crate::rotation::{next_bundle, next_count, only_the_bundle, STAGE};
use crate::store::{self, AsyncStore};
use crate::tally;
use crate::transport::AsyncTransport;
use crate::upload::Upload;

const FORMER: &str = "vectors";

/// The name the old class had for what `spans` calls `name`.
fn former(name: String) -> String {
    name.replacen(Class::Spans.name(), FORMER, 1)
}

fn own(name: &str) -> String {
    former(store::of_class(Class::Spans, name))
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// Put away what this device still has of the old class on these parameters, for a device
    /// of the class that took its models. Costs three looks at the store where there is nothing.
    pub(crate) async fn put_away_former(&mut self, class: Class, parameters: &str) -> Result<(), Error> {
        if class != Class::Spans {
            return Ok(());
        }
        let secret = former(store::secret_name(class, parameters));
        let key = self.store.get(&secret).await.map_err(Error::Store)?.map(Zeroizing::new);
        let note = self.store.get(&own(store::UPLOAD)).await.map_err(Error::Store)?;
        let any = key.is_some() || note.is_some();
        if let Some(key) = key {
            for count in [store::count_name(class, parameters, &tally::key_id(&key)), store::tally_name(class, parameters)] {
                tally::replaced(&mut self.store, &former(count)).await?;
            }
            self.store.remove(&secret).await.map_err(Error::Store)?;
            log::debug!(target: logs::SETUP, "Cascade uses the key of Tacet and Heron now; the one it had is put away");
        }
        // The roots before the bundles: with the key they make a bundle again, and are as secret.
        if any {
            for name in [store::ROOT, store::REST_ROOT, store::REST, store::REST_PUT_OFF, REACHED, NOTE] {
                self.store.remove(&own(name)).await.map_err(Error::Store)?;
            }
        }
        // A next key that was being made, and the bundle that was to serve it: the key and its root go
        // at once, and what names the bundle once the service has answered.
        if let Some(note) = self.store.get(&own(STAGE)).await.map_err(Error::Store)?.map(Zeroizing::new) {
            let bundle = next_bundle(&note);
            if let Some(bundle) = &bundle {
                let left = only_the_bundle(bundle);
                if left != **note {
                    self.store.put(&own(STAGE), &left).await.map_err(Error::Store)?;
                }
            }
            // Its count, once the key is out of the note and nobody can put it in place.
            if let Some(count) = next_count(class, &note) {
                tally::unbegin(&mut self.store, &former(count)).await?;
            }
            let gone = match &bundle {
                Some(bundle) => self.is_gone(bundle).await,
                None => true,
            };
            if gone {
                self.store.remove(&own(STAGE)).await.map_err(Error::Store)?;
            }
        }
        let Some(note) = note else {
            return Ok(());
        };
        let bundle = serde_json::from_slice::<Upload>(&note).ok().map(|upload| upload.bundle);
        let gone = match &bundle {
            Some(bundle) => self.is_gone(bundle).await,
            None => true,
        };
        if gone {
            self.store.remove(&own(store::UPLOAD)).await.map_err(Error::Store)?;
        }
        Ok(())
    }

    /// The service has this bundle no more: it was removed now, or was not there.
    async fn is_gone(&self, bundle: &str) -> bool {
        matches!(self.api.delete_bundle(bundle).ask(&self.transport).await, Ok(()) | Err(Error::NotFound))
    }
}
