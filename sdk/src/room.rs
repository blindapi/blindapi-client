//! Whether there is room for what a device is about to keep, asked before a model's files are
//! fetched or keys are made: a disk that is full is found out at the start, and not after minutes.
//!
//! What takes room is a model's two files, some tens of megabytes, which lie there twice while
//! they are put in their place; a secret key and the notes around it are far under a megabyte,
//! the old and the next one of a renewal together. **The keys that are sent are never on the
//! disk:** they are made and sent a part at a time.
//!
//! The store says how much it can still hold, where it can ([`Store::room`]): a folder asks the
//! system what this user may still write, with no special rights and no file written to find out.
//! Where nobody can say, the device goes on as if there were room, and a disk that fills up on
//! the way is an error like any other of the store's, with nothing half written left behind.
//!
//! [`Store::room`]: crate::store::Store::room

use crate::device::Core;
use crate::error::Error;
use crate::store::AsyncStore;
use crate::transport::AsyncTransport;

/// What is asked for beside the files: a key and its notes, a renewal's too, and what a day's
/// work adds to them.
pub const MARGIN: u64 = 16_000_000;

fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

impl<T: AsyncTransport, S: AsyncStore> Core<T, S> {
    /// An error where the store says that it cannot hold `files` more bytes of a release's files
    /// at the time they lie there twice, with [`MARGIN`]. Nothing was begun then.
    pub(crate) async fn enough_room(&self, files: u64) -> Result<(), Error> {
        let needed = files.saturating_mul(2).saturating_add(MARGIN);
        match self.store.room().await {
            Some(room) if room.free < needed => {
                let elsewhere = room.setting.map(|sentence| format!(" {sentence}")).unwrap_or_default();
                Err(Error::Store(format!(
                    "there is not enough free space in {}. This needs about {} MB and {} MB is free. Nothing was started. Make some space, and try again.{elsewhere}",
                    room.place,
                    megabytes(needed),
                    room.free / 1_000_000,
                )))
            }
            _ => Ok(()),
        }
    }
}
