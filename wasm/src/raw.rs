//! The library's pieces one at a time, for the tests of this crate and of the TypeScript
//! package, and in no module a package ships (the crate's first comment): a key bundle
//! made a part at a time, rows of numbers to ciphertexts and back, a step on a page and a
//! text as bytes to send and bytes to read, and the counts kept under a key.
//!
//! Bytes that are secret come out of here because the tests hold the browser's work to the
//! native programs'.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use blindapi::crypto::keys::{Entry, Stream};
use blindapi::crypto::{Chain, Ciphertext, KeyMaker, Secret, Seeds};
use blindapi::page::rules::scheme_and_host;
use blindapi::parts::{self, Parts};
use blindapi::task::{Next, AtTheirWord, Seen};
use blindapi::{Class, Tally};
use js_sys::Uint8Array;
use serde_json::Value;
use wasm_bindgen::prelude::*;
use zeroize::Zeroize;

use crate::{task_with, told, vault};

/// Bytes handed to the page, with this side's copy wiped.
fn handed(mut bytes: Vec<u8>) -> Uint8Array {
    let out = Uint8Array::from(&bytes[..]);
    bytes.zeroize();
    out
}

/// A new secret key for the chain of this `params.txt`, from `crypto.getRandomValues`. The
/// page keeps it under that chain's name ([`secret_name`]), where only this device reads it,
/// and never sends it anywhere.
#[wasm_bindgen(js_name = freshSecret)]
pub fn fresh_secret(params: &str) -> Result<Uint8Array, JsError> {
    let chain = Chain::pinned(params).map_err(told)?;
    Ok(handed(Secret::fresh(chain.n).to_bytes()))
}

/// 32 bytes from `crypto.getRandomValues`: the root one bundle's seeds are grown from when
/// several workers make it between them ([`Bundle::stretch`]). As secret as the key, used for
/// one bundle only, kept nowhere and wiped by the page when the bundle is made.
#[wasm_bindgen(js_name = freshRoot)]
pub fn fresh_root() -> Result<Uint8Array, JsError> {
    let mut root = [0u8; 32];
    getrandom::getrandom(&mut root).map_err(told)?;
    let out = Uint8Array::from(&root[..]);
    root.zeroize();
    Ok(out)
}

/// One part of a key bundle.
#[wasm_bindgen]
pub struct Part {
    number: u32,
    sha256: String,
    bytes: Vec<u8>,
}

#[wasm_bindgen]
impl Part {
    /// Counted from 1.
    #[wasm_bindgen(getter)]
    pub fn number(&self) -> u32 {
        self.number
    }

    /// Of the part's bytes, as 64 hex digits: what the service is told before they are sent.
    #[wasm_bindgen(getter)]
    pub fn sha256(&self) -> String {
        self.sha256.clone()
    }

    /// The bytes as the page's own copy, once: this side lets go of them.
    pub fn take(&mut self) -> Uint8Array {
        Uint8Array::from(&std::mem::take(&mut self.bytes)[..])
    }

    /// The bytes lent to `with` for the length of the call, with no copy made: a view of
    /// this module's own memory, which is gone when the call returns and must not be kept.
    /// For a caller that copies or hashes them there and then (a blob copies what it is made
    /// from at once). Returns what `with` returns.
    pub fn lend(&self, with: &js_sys::Function) -> Result<JsValue, JsValue> {
        // SAFETY: nothing in this module runs, so its memory neither grows nor moves, until
        // `with` returns, unless `with` calls back into it; the view is not used after.
        let view = unsafe { Uint8Array::view(&self.bytes) };
        with.call1(&JsValue::NULL, &view)
    }

    #[wasm_bindgen(getter)]
    pub fn size(&self) -> usize {
        self.bytes.len()
    }
}

/// A key bundle in the making. `next()` makes one part and hands it over; nothing of the
/// bundle is kept, so the memory in use is one part and a few polynomials whatever the
/// bundle's size.
#[wasm_bindgen]
pub struct Bundle {
    // In the order they are dropped: each borrows from the ones below it.
    parts: Parts<Stream<'static, 'static>>,
    entries: Box<[Entry]>,
    maker: Box<KeyMaker<'static>>,
    secret: Box<Secret>,
    chain: Box<Chain>,
    size: u64,
    part_size: u64,
}

impl Bundle {
    /// With `first`, the `params.txt` whose keys a bundle already brought, what is made is
    /// the rest: the keys this file adds to that one, and no other.
    ///
    /// With `root`, every seed grows from it as in a device's own bundle
    /// (`Seeds::for_bundle`: bound to this file and to this secret key, so that a root met
    /// again with another of either grows other seeds). Without one each seed is the
    /// system's.
    fn make(params: &str, first: Option<&str>, secret: &[u8], root: Option<&[u8]>, part_size: f64, stretch: Option<(u32, u32)>) -> Result<Bundle, JsError> {
        if !(part_size >= 1.0 && part_size <= (1u64 << 31) as f64) {
            return Err(JsError::new("a part's size is a whole number of bytes, at most 2 GiB"));
        }
        let part_size = part_size as u64;
        let chain = Box::new(Chain::pinned(params).map_err(told)?);
        if !chain.raw.is_empty() {
            return Err(JsError::new("the chain asks for keys this library doesn't make"));
        }
        let secret = Box::new(Secret::from_bytes(secret, chain.n).map_err(told)?);
        let seeds = match root {
            None => Seeds::System,
            Some(root) => {
                let mut root: [u8; 32] = root.try_into().map_err(|_| JsError::new("a root is 32 bytes"))?;
                let seeds = Seeds::for_bundle(&root, &chain, &secret);
                root.zeroize();
                seeds
            }
        };
        // SAFETY: the two boxes and the two below are owned by the struct, are never moved
        // out of, replaced or handed out, and are dropped after everything that borrows from
        // them (the order of the fields). A box's contents do not move when the box does.
        let (chain_kept, secret_kept): (&'static Chain, &'static Secret) = unsafe { (&*(&*chain as *const Chain), &*(&*secret as *const Secret)) };
        let maker = Box::new(KeyMaker::new(chain_kept, secret_kept, seeds).map_err(told)?);
        let maker_kept: &'static KeyMaker<'static> = unsafe { &*(&*maker as *const KeyMaker<'static>) };
        let entries = match first {
            None => maker.plan(std::path::Path::new("")),
            // Both files are on the library's list, and a pair (`Chain::has_first`).
            Some(first) => maker.rest(&Chain::pinned(first).map_err(told)?),
        };
        let entries = entries.map_err(told)?.into_boxed_slice();
        let entries_kept: &'static [Entry] = unsafe { &*(&*entries as *const [Entry]) };
        let size = KeyMaker::size(&entries);
        let parts = match stretch {
            None => Parts::new(maker_kept.stream(entries_kept), part_size),
            Some((first, last)) => {
                if first == 0 || last < first || (first as u64 - 1) * part_size >= size {
                    return Err(JsError::new("no such parts in this bundle"));
                }
                let (start, end) = ((first as u64 - 1) * part_size, (last as u64 * part_size).min(size));
                Parts::from(maker_kept.range(entries_kept, start, end).map_err(told)?, part_size, first)
            }
        };
        Ok(Bundle { parts, entries, maker, secret, chain, size, part_size })
    }
}

#[wasm_bindgen]
impl Bundle {
    /// The whole bundle for this chain and secret key, every seed from
    /// `crypto.getRandomValues`, in parts of `part_size` bytes (the service says how many
    /// when the bundle is registered by its size: see [`Bundle::size`]).
    #[wasm_bindgen(constructor)]
    pub fn new(params: &str, secret: &[u8], part_size: f64) -> Result<Bundle, JsError> {
        Bundle::make(params, None, secret, None, part_size, None)
    }

    /// Parts `first` to `last` of the bundle whose seeds all grow from `root`
    /// ([`fresh_root`]). Workers that share the secret key and the root make stretches of
    /// one bundle apart from each other, in any order; the same root makes the same bytes.
    pub fn stretch(params: &str, secret: &[u8], root: &[u8], part_size: f64, first: u32, last: u32) -> Result<Bundle, JsError> {
        Bundle::make(params, None, secret, Some(root), part_size, Some((first, last)))
    }

    /// Parts `first` to `last` of the rest of a bundle's keys, for a release that takes
    /// them in two uploads: the keys that
    /// `params`, the release's own file, asks for at full size and `first_params`, whose
    /// keys the bundle brought, does not; made exactly as in a bundle for `params`, from
    /// the same secret key and from `root`, a root of the rest's own ([`fresh_root`]),
    /// never the bundle's. Both files must be on the library's list and be a pair.
    #[wasm_bindgen(js_name = restStretch)]
    pub fn rest_stretch(params: &str, first_params: &str, secret: &[u8], root: &[u8], part_size: f64, first: u32, last: u32) -> Result<Bundle, JsError> {
        Bundle::make(params, Some(first_params), secret, Some(root), part_size, Some((first, last)))
    }

    /// Bytes of the whole bundle: known before a key is made.
    #[wasm_bindgen(getter)]
    pub fn size(&self) -> f64 {
        self.size as f64
    }

    /// Parts the whole bundle has.
    #[wasm_bindgen(getter)]
    pub fn count(&self) -> u32 {
        self.size.div_ceil(self.part_size) as u32
    }

    /// Keys in the bundle, and how many of them are wholly made.
    #[wasm_bindgen(getter)]
    pub fn keys(&self) -> u32 {
        self.entries.len() as u32
    }

    #[wasm_bindgen(getter, js_name = keysMade)]
    pub fn keys_made(&self) -> u32 {
        self.parts.input().keys_made() as u32
    }

    /// The next part, made now; `undefined` when every part has been handed over.
    #[wasm_bindgen(js_name = next)]
    pub fn next_part(&mut self) -> Result<Option<Part>, JsError> {
        // The fields named only to be kept alive are used here so that no one removes them.
        let _ = (&self.maker, &self.secret, &self.chain);
        let part = self.parts.next_part().map_err(told)?;
        Ok(part.map(|part| Part { number: part.number, sha256: part.sha256, bytes: part.bytes }))
    }

    /// What names the contents of the parts handed over so far: for a whole bundle, the
    /// `digest` the service reports for it.
    pub fn digest(&self) -> String {
        parts::digest(self.parts.hashes())
    }
}

/// Rows of numbers to ciphertexts and back with one secret key, as the `blindapi-crypto`
/// program's `seal` and `open` do it.
///
/// Only in the module for tests (the `test-only` feature), which holds this build to the
/// native programs and stands in for a service. `open` hands decrypted numbers to
/// JavaScript, and nothing a package ships does that: the module a package is packed from
/// has no `Sealer` at all, so no path into the package reaches one.
#[wasm_bindgen]
pub struct Sealer(blindapi::crypto::Sealer<Arc<Chain>>);

#[wasm_bindgen]
impl Sealer {
    #[wasm_bindgen(constructor)]
    pub fn new(params: &str, secret: &[u8]) -> Result<Sealer, JsError> {
        let chain = Arc::new(Chain::pinned(params).map_err(told)?);
        let secret = Secret::from_bytes(secret, chain.n).map_err(told)?;
        Ok(Sealer(blindapi::crypto::Sealer::new(chain, &secret).map_err(told)?))
    }

    /// One row (at most as many numbers as the chain has slots) as one ciphertext in its
    /// file form, as the chain says a page's ciphertext is.
    pub fn seal(&self, values: &[f64]) -> Result<Vec<u8>, JsError> {
        let mut body = Vec::new();
        self.0.seal(values).map_err(told)?.write(&mut body).map_err(told)?;
        Ok(body)
    }

    /// The numbers of every ciphertext in `body`, one row after another. They stay on the
    /// device, and so does the fact that something would not open.
    pub fn open(&self, body: &[u8]) -> Result<Vec<f64>, JsError> {
        let (mut input, mut values) = (body, Vec::new());
        while let Some(ct) = Ciphertext::read(&mut input).map_err(told)? {
            values.extend(self.0.open(&ct).map_err(told)?);
        }
        Ok(values)
    }
}

/// What a step needs of the device: the release's chain and client model, and the secret
/// key made ready. Made once and kept between steps and tasks.
#[wasm_bindgen]
pub struct Keys(Rc<blindapi::Keys>);

#[wasm_bindgen]
impl Keys {
    /// `model` is the model these keys are for, named as calls name it (`scribe`). Its class is the library's to say, from its own table, and the keys
    /// seal and open for that class alone: a page with the keys of a model that fills in
    /// forms, a text with the keys of one that reads texts. `secret` is that class's secret
    /// key, kept under [`secret_name`] for the same model.
    #[wasm_bindgen(constructor)]
    pub fn new(model: &str, params: &str, client_model: &[u8], secret: &[u8]) -> Result<Keys, JsError> {
        let class = Class::for_model(model).map_err(told)?;
        // A secret for another ring than the chain's is refused where the two meet.
        let secret = Secret::from_bytes(secret, secret.len()).map_err(told)?;
        Ok(Keys(Rc::new(blindapi::Keys::new(class, params, client_model, &secret).map_err(told)?)))
    }
}

/// One thing the user asked for, as a loop of steps: [`Task::read`] a snapshot into the
/// bytes to send, [`Task::finish`] the reply into browser calls that have passed the rules.
/// The loop's own rules (when it stops, what it never sends twice) are the core's
/// (`sdk/src/task.rs`).
#[wasm_bindgen]
pub struct Task {
    keys: Rc<blindapi::Keys>,
    task: blindapi::Task,
    /// The page that was read and sealed, until its reply comes.
    seen: Option<(Seen, usize)>,
    /// Replies that did not pass the device's checks and have not yet been counted under
    /// the key ([`Task::take_failed`]).
    failed: u32,
}

#[wasm_bindgen]
impl Task {
    /// `vault` is JSON: `{"values": [[key, value], ...], "sites": {site: [domain, ...]}}`.
    /// `whole_page` gives the model the whole page instead of the form alone.
    #[wasm_bindgen(constructor)]
    pub fn new(keys: &Keys, text: &str, vault_json: &str, whole_page: bool) -> Result<Task, JsError> {
        let task = blindapi::Task::new(text, vault(vault_json)?);
        Ok(Task { keys: keys.0.clone(), task: if whole_page { task.whole_page() } else { task }, seen: None, failed: 0 })
    }

    /// The same with more said, as JSON, every entry optional: `{"whole_page": bool, "allow":
    /// ["card", ...], "max_steps": n, "submit": bool}`. `allow` names kinds of vault value the task may use
    /// beyond what its wording asks for; `max_steps` is the most pages it sends; with `submit` false
    /// no button is pressed.
    pub fn with(keys: &Keys, text: &str, vault_json: &str, options_json: &str) -> Result<Task, JsError> {
        Ok(Task { keys: keys.0.clone(), task: task_with(text, vault_json, options_json)?, seen: None, failed: 0 })
    }

    /// The kinds of vault value the task may use.
    pub fn allowed(&self) -> Vec<String> {
        self.task.scope().groups().map(|group| group.name().to_string()).collect()
    }

    /// Pages sent for this task so far.
    #[wasm_bindgen(getter)]
    pub fn sent(&self) -> usize {
        self.task.sent()
    }

    /// The controls of the page last read, as JSON `[{"id", "target"}]`: what the page runs
    /// the probe on, by `target`, once the reply has come, to give [`Task::finish`] its
    /// facts by `id`.
    pub fn controls(&self) -> String {
        let controls: Vec<Value> = self
            .seen
            .iter()
            .flat_map(|(seen, _)| seen.reading.page.controls())
            .map(|control| serde_json::json!({"id": control.id, "target": control.target}))
            .collect();
        Value::from(controls).to_string()
    }

    /// What the model said at the last step that opened, as JSON `{"labels", "actions"}`,
    /// or `undefined`. It stays on the device.
    pub fn said(&self) -> Option<String> {
        let said = self.task.said()?;
        let actions: Vec<String> = said.actions.iter().map(|action| action.line()).collect();
        Some(serde_json::json!({"labels": said.labels, "actions": actions}).to_string())
    }

    /// A snapshot of the page into the bytes to send (its ciphertexts, one after another),
    /// or `undefined` when the task has stopped: see [`Task::stopped`].
    pub fn read(&mut self, snapshot: &str) -> Result<Option<Vec<u8>>, JsError> {
        match self.task.read(&self.keys.model, snapshot).map_err(told)? {
            Next::Stop(_) => Ok(None),
            Next::Send(seen) => {
                let sealed = self.keys.seal(&seen).map_err(told)?;
                self.seen = Some((seen, sealed.ciphertexts));
                Ok(Some(sealed.body))
            }
        }
    }

    /// Ciphertexts in what [`Task::read`] last gave: what the service is told with their size.
    #[wasm_bindgen(getter)]
    pub fn ciphertexts(&self) -> usize {
        self.seen.as_ref().map_or(0, |(_, count)| *count)
    }

    /// The reply's bytes into what to do, as JSON. `facts` is what the probe
    /// (`page/src/probe.js`) said of each control just now, as JSON `{control id: result}`.
    /// A control it says nothing of was not looked at and is refused: there is no way to
    /// call this without the look.
    ///
    /// The JSON is the core's (`Step::json` in `sdk/src/task.rs`): the browser calls to make,
    /// in order, with what the rules held back, or `{"stop": ...}`, which ends the task.
    /// `dropped` is a reply that did not open as an answer: after it the page sends nothing
    /// about it, no retry and no report. Why it did not open is not said, on purpose.
    pub fn finish(&mut self, reply: &[u8], facts: &str) -> Result<String, JsError> {
        // Read before the page is taken: a caller that gave no facts can call again.
        let given: HashMap<String, String> = serde_json::from_str(facts).map_err(told)?;
        let (seen, sent) = self.seen.take().ok_or_else(|| JsError::new("no page has been read"))?;
        let answer = self.keys.open(&seen, sent, reply);
        self.failed += u32::from(answer.is_none());
        Ok(self.task.finish(seen, answer, &mut AtTheirWord(given)).json().to_string())
    }

    /// The replies that did not pass the device's checks since this was last asked: for the
    /// device's own count under the key ([`count_failures`]), which the page keeps before
    /// it does anything else, and for nothing else. Asking sets it to nothing.
    #[wasm_bindgen(js_name = takeFailed)]
    pub fn take_failed(&mut self) -> u32 {
        std::mem::take(&mut self.failed)
    }

    /// What the browser said went wrong with the calls of the step before.
    #[wasm_bindgen(js_name = browserErrors)]
    pub fn browser_errors(&mut self, errors: Vec<String>) {
        self.task.browser_errors(errors);
    }

    /// Why the task has stopped, as [`Task::finish`] words it, or `undefined` while it runs.
    pub fn stopped(&self) -> Option<String> {
        self.task.stopped().map(|ending| ending.json().to_string())
    }
}

#[wasm_bindgen]
impl Task {
    /// [`Task::finish`] with no look at the page at all: the rules judge by the snapshot
    /// alone, so a field nobody can see passes, and so does one in another site's frame.
    /// For trying the library on a saved snapshot, where there is no page to look at.
    /// **Never for acting in a user's browser**, and so only in the module for tests: the
    /// module a package is packed from has no such call.
    #[wasm_bindgen(js_name = finishOnASavedSnapshotWithNoLookAtThePage)]
    pub fn finish_on_a_saved_snapshot(&mut self, reply: &[u8]) -> Result<String, JsError> {
        let (seen, sent) = self.seen.take().ok_or_else(|| JsError::new("no page has been read"))?;
        let answer = self.keys.open(&seen, sent, reply);
        self.failed += u32::from(answer.is_none());
        Ok(self.task.finish(seen, answer, &mut blindapi::task::SnapshotAlone).json().to_string())
    }
}

/// A text checked for personal information, a window at a time: [`TextTask::next`] gives the
/// next window as the bytes to send (a page of one ciphertext) and [`TextTask::take`] takes
/// its reply, until `next` gives `undefined`; then [`TextTask::found`]. The loop's own rules
/// (every window sent once whatever came back, a reply that does not open left as a stretch
/// nobody checked) are the core's (`sdk/src/text.rs`).
#[wasm_bindgen]
pub struct TextTask {
    keys: Rc<blindapi::Keys>,
    task: blindapi::TextTask,
    text: zeroize::Zeroizing<String>,
    /// How many ciphertexts the page [`TextTask::next`] gave last holds.
    ciphertexts: usize,
}

#[wasm_bindgen]
impl TextTask {
    /// Read `text` for the model of `keys`, which must be one that reads text. Nothing is
    /// sent. A text of more windows than one call may send is refused here.
    #[wasm_bindgen(constructor)]
    pub fn new(keys: &Keys, text: &str) -> Result<TextTask, JsValue> {
        let task = blindapi::TextTask::new(&keys.0.model, text).map_err(crate::thrown)?;
        Ok(TextTask { keys: keys.0.clone(), task, text: zeroize::Zeroizing::new(text.to_string()), ciphertexts: 0 })
    }

    /// How many parts the text is sent in: pages to send, each of one ciphertext.
    #[wasm_bindgen(getter)]
    pub fn parts(&self) -> usize {
        self.task.parts()
    }

    /// How many of them have come back. Whether they opened is not part of it.
    /// How many of the windows answered so far did not open: for the device's own count of
    /// replies that failed its checks, and for nothing else.
    #[wasm_bindgen(getter)]
    pub fn unopened(&self) -> usize {
        self.task.unopened()
    }

    #[wasm_bindgen(getter)]
    pub fn answered(&self) -> usize {
        self.task.progress().answered
    }

    /// The next window as the bytes to send, or `undefined` when every window has been
    /// handed out. Each is handed out once.
    pub fn next(&mut self) -> Result<Option<Vec<u8>>, JsValue> {
        let sealed = self.task.next(&self.keys).map_err(crate::thrown)?;
        self.ciphertexts = sealed.as_ref().map_or(0, |sealed| sealed.ciphertexts);
        Ok(sealed.map(|sealed| sealed.body))
    }

    /// How many ciphertexts the page [`TextTask::next`] gave last holds, which is what the
    /// page is registered with: one for a window of one ciphertext's tokens (or two such
    /// windows sharing it), more for a window that is several streams wide.
    #[wasm_bindgen(getter)]
    pub fn ciphertexts(&self) -> usize {
        self.ciphertexts
    }

    /// The reply to the window [`TextTask::next`] gave last. One that does not open is
    /// dropped here; nothing tells the two apart until [`TextTask::found`], and the page
    /// sends nothing because of it.
    pub fn take(&mut self, reply: &[u8]) {
        self.task.take(&self.keys, reply);
    }

    /// What was found, as JSON: the core's `Found::json` with places counted in UTF-16
    /// units, as JavaScript indexes a string, and `redacted`, the text with every span and
    /// every unchecked stretch replaced. A stretch under `unchecked` was read by nobody: it
    /// is never "no personal information".
    pub fn found(&self) -> String {
        let found = self.task.found(&self.keys);
        let mut json = found.json(&self.text, blindapi::Units::Utf16);
        json["redacted"] = found.redacted(&self.text).into();
        json.to_string()
    }
}

/// The host a snapshot's page is on, for a page that keeps its vault by site.
#[wasm_bindgen(js_name = hostOf)]
pub fn host_of(snapshot: &str) -> Option<String> {
    scheme_and_host(&blindapi::page::snapshot::parse(snapshot).url).map(|(_, host)| host)
}

/// The SHA-256 of `bytes` as 64 hex digits: what a release's files are checked against.
#[wasm_bindgen]
pub fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    parts::hex(&sha2::Sha256::digest(bytes))
}

/// The name a device keeps its secret key under for `model`'s class of model and the
/// parameters of this `params.txt` (the hash of the lines the key's security rests on,
/// `Chain::secret_id`): the name the native library's store uses, so that one folder serves
/// both. Models of one class share the key on the same parameters, and files that only ask
/// for other keys on those parameters do too; another class has another key, and so have
/// other parameters. A model the library does not know has no key.
#[wasm_bindgen(js_name = secretName)]
pub fn secret_name(model: &str, params: &str) -> Result<String, JsError> {
    let class = Class::for_model(model).map_err(told)?;
    Ok(blindapi::store::secret_name(class, Chain::pinned(params).map_err(told)?.secret_id()))
}

/// Where a device keeps what it has counted under the secret key of `model`'s class for
/// the parameters of this `params.txt`: pages sent and replies that failed its checks
/// (`sdk/src/tally.rs`, which says why and how many). The native library's name.
#[wasm_bindgen(js_name = countName)]
pub fn count_name(model: &str, params: &str) -> Result<String, JsError> {
    let class = Class::for_model(model).map_err(told)?;
    Ok(blindapi::store::tally_name(class, Chain::pinned(params).map_err(told)?.secret_id()))
}

/// A key's count after one of the things that change it, to be kept in the store before
/// anything else is done: `count` is the bytes to keep, and `retired` says, for a person,
/// why the key is used for nothing more, when that is so.
#[wasm_bindgen]
pub struct Counted {
    count: Vec<u8>,
    retired: Option<String>,
}

#[wasm_bindgen]
impl Counted {
    #[wasm_bindgen(getter)]
    pub fn count(&self) -> Vec<u8> {
        self.count.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn retired(&self) -> Option<String> {
        self.retired.clone()
    }
}

fn counted(tally: &Tally, refused: Option<blindapi::Retired>) -> Counted {
    Counted { count: tally.to_bytes(), retired: refused.map(blindapi::Retired::words) }
}

/// Before a page is sent under a key: `kept` is the key's count as the store has it
/// (`undefined` where nothing is kept yet). The count that comes back is kept first; then,
/// if `retired` is set, the page is not sent, and no page is under that key again.
#[wasm_bindgen(js_name = countPage)]
pub fn count_page(kept: Option<Vec<u8>>) -> Counted {
    let mut tally = Tally::read(kept.as_deref());
    let refused = tally.page().err();
    counted(&tally, refused)
}

/// After `failed` replies under a key did not pass the device's checks. Whether that
/// retired the key is not said here: it is found at the next page ([`count_page`]).
#[wasm_bindgen(js_name = countFailures)]
pub fn count_failures(kept: Option<Vec<u8>>, failed: u32) -> Counted {
    let mut tally = Tally::read(kept.as_deref());
    tally.failures(failed);
    counted(&tally, None)
}

/// Whether the key whose count is `kept` is retired, with why for a person: `count` is the
/// count for the new key drawn in its place, to be kept once that key is.
#[wasm_bindgen(js_name = countOfANewKey)]
pub fn count_of_a_new_key(kept: Option<Vec<u8>>) -> Counted {
    let tally = Tally::read(kept.as_deref());
    counted(&tally.next(), tally.retired)
}

/// Every model this library knows, without its number: the ones that have a class of secret
/// key, and so can have keys at all.
#[wasm_bindgen(js_name = knownModels)]
pub fn known_models() -> Vec<String> {
    blindapi::class::MODELS.iter().map(|(model, ..)| model.to_string()).collect()
}

/// The class of secret key `model` is in (`actions`, `spans`, `vectors`), by the library's
/// own table and nothing a service says. Throws for a model the library does not know.
#[wasm_bindgen(js_name = classOf)]
pub fn class_of(model: &str) -> Result<String, JsError> {
    Ok(Class::for_model(model).map_err(told)?.name().to_string())
}

/// The name a device keeps one of a class's own things under: the note and the root of its
/// bundle's upload (`upload.json`, `upload-root.bin`) and the note of the rest's, with its root
/// (`rest.json`), for the class `model` is in. The native library's names.
#[wasm_bindgen(js_name = ofClass)]
pub fn of_class(model: &str, name: &str) -> Result<String, JsError> {
    Ok(blindapi::store::of_class(Class::for_model(model).map_err(told)?, name))
}

/// Where a device kept its one secret key for the parameters of this `params.txt` before a
/// key belonged to a class (`Device::move_keys_from_before_classes` in the core says what
/// becomes of it).
#[wasm_bindgen(js_name = secretNameBeforeClasses)]
pub fn secret_name_before_classes(params: &str) -> Result<String, JsError> {
    Ok(blindapi::store::secret_name_before_classes(Chain::pinned(params).map_err(told)?.secret_id()))
}

/// For a device set up before a key belonged to its parameters (`sdk/src/device.rs`,
/// `Device::move_earlier_keys`): given the `params.txt` the device still keeps, where its
/// secret key was kept then (one a ring) and where it was kept after that (by that file's
/// parameters, before keys belonged to a class), in that order. The file is the device's own from before the library carried
/// a list of chains, so it is read within the hard bounds and not against the list; nothing
/// is taken from it but these two names.
#[wasm_bindgen(js_name = namesOfAnEarlierSecret)]
pub fn names_of_an_earlier_secret(kept_params: &str) -> Result<Vec<String>, JsError> {
    let chain = Chain::parse(kept_params).map_err(told)?;
    Ok(vec![blindapi::store::secret_name_by_ring(chain.n), blindapi::store::secret_name_before_classes(chain.secret_id())])
}

/// Whether this library carries the chain with this SHA-256, which is what a release names
/// its chain by: a device asks before it fetches the chain's `params.txt` at all.
#[wasm_bindgen(js_name = carriesChain)]
pub fn carries_chain(sha256: &str) -> bool {
    Chain::carries(sha256)
}

/// For a release that offers a first `params.txt`: the SHA-256 of that file, if it is one
/// to make keys for, which is to say on the library's list by the hash taken from the file
/// itself and the release's own file but for a shorter list of keys (`Chain::has_first`).
/// Throws, saying why, otherwise; the device then sends every key in one upload.
#[wasm_bindgen(js_name = firstOf)]
pub fn first_of(params: &str, first_params: &str) -> Result<String, JsError> {
    let (whole, first) = (Chain::pinned(params).map_err(told)?, Chain::pinned(first_params).map_err(told)?);
    whole.has_first(&first).map_err(told)?;
    Ok(first.id().to_string())
}

/// In a build for tests only: take this made-up chain as if the library carried it, for as
/// long as the module is loaded.
#[wasm_bindgen(js_name = allowMadeUpChain)]
pub fn allow_made_up_chain(params: &str) {
    blindapi::crypto::chain::allow_made_up(params)
}

/// One line on where a session is, for a person: the core's own wording
/// (`Session::describe`), for a session as the service's JSON has it.
#[wasm_bindgen(js_name = describeSession)]
pub fn describe_session(session_json: &str) -> Result<String, JsError> {
    let session: blindapi::Session = serde_json::from_str(session_json).map_err(told)?;
    Ok(session.describe())
}
