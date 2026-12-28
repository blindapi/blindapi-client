//! BlindAPI client: the library a developer uses. It joins the encryption half
//! (`blindapi-crypto`), the page half (`blindapi-page`) and the service's API into four
//! things: a first run, a session, a step, and usage.
//!
//! ```no_run
//! use blindapi::{browser::trouble, Device, Look, Step, Task, native::{Folder, Http}};
//! use blindapi::page::{actions::{BrowserCall, WRITE}, facts::PROBE, snapshot::Element};
//!
//! /// How a control is looked at. The probe runs in the page, and a page can answer in its place,
//! /// so where the control is comes from the driver: the addresses of its frames, from its own
//! /// document's up to the page's (Playwright has them from the browser). Without them no login and
//! /// no card is used.
//! impl Look for &Browser {
//!     fn at(&mut self, control: &Element) -> Option<String> {
//!         self.evaluate(PROBE, &control.target).ok()
//!     }
//!     fn frames(&mut self, control: &Element) -> Option<Vec<String>> {
//!         self.frames_of(&control.target).ok()
//!     }
//! }
//! # struct Browser;
//! # impl Browser {
//! #     fn snapshot(&self) -> Result<String, String> { unimplemented!() }
//! #     fn evaluate(&self, _function: &str, _target: &str) -> Result<String, String> { unimplemented!() }
//! #     fn frames_of(&self, _target: &str) -> Result<Vec<String>, String> { unimplemented!() }
//! #     fn evaluate_with(&self, _function: &str, _target: &str, _text: &str) -> Result<String, String> { unimplemented!() }
//! #     fn call(&self, _tool: &str, _arguments: &serde_json::Value) -> Result<(), String> { unimplemented!() }
//! # }
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let (vault, browser) = (blindapi::page::vault::Vault::default(), Browser);
//! // Where this device keeps its secret key and the rest; the key never leaves it.
//! let mut device = Device::new("https://api.example", Http::new(), Folder::at("keys")?)?;
//! // Signing in happens in a browser: show the address and the code, then wait.
//! let offer = device.begin_sign_in("my laptop")?;
//! eprintln!("open {} and check the code {}", offer.address_with_code.as_deref().unwrap_or(&offer.address), offer.code);
//! device.finish_sign_in(&offer, |_| {})?;
//!
//! // First run, and every start after it: fetch and check the release, make the secret
//! // key and the key bundle if they are missing, send the bundle (carrying on if cut short).
//! device.set_up(|progress| eprintln!("{progress:?}"))?;
//!
//! // A session. Minutes the first time.
//! let session = device.session(|s| eprintln!("{}", s.describe()))?;
//!
//! // A task is a loop of steps: snapshot in, checked browser calls out. `browser` is the
//! // caller's own driver: it gives the page as text, runs a function on one element, and makes a
//! // call. All of a control goes by a handle on the element that was looked at.
//! let mut task = Task::new("Sign in to my Acme account.", vault);
//! loop {
//!     let snapshot = browser.snapshot()?;
//!     // Each control is looked at in the live page before anything is typed into it.
//!     match device.step(&session, &mut task, &snapshot, &mut &browser)? {
//!         Step::Act(acts) => {
//!             let mut failed = Vec::new();
//!             for (action, call) in &acts.calls {
//!                 // A button is looked at once more just before it is pressed: the page may
//!                 // have changed where it goes. One that is refused is not pressed.
//!                 if let BrowserCall::Click { target } = call {
//!                     let (now, frames) = (browser.evaluate(PROBE, target).ok(), browser.frames_of(target).ok());
//!                     if let Err(why) = task.may_press(&action.line(), now.as_deref(), frames) {
//!                         eprintln!("not pressed: {} ({why})", action.line());
//!                         continue;
//!                     }
//!                 }
//!                 let done = match call {
//!                     // A text is written into its element. Typed by the keyboard, it would go to
//!                     // wherever the focus is by then, in a frame of another site too.
//!                     BrowserCall::Type { target, text } => match browser.evaluate_with(WRITE, target, text) {
//!                         Ok(answer) if answer == "written" => Ok(()),
//!                         Ok(trouble) | Err(trouble) => Err(trouble),
//!                     },
//!                     _ => browser.call(call.tool(), &call.arguments()),
//!                 };
//!                 // (The driver's own words may have the value in them.)
//!                 if let Err(why) = done {
//!                     failed.push(format!("{}: {}", action.line(), trouble(&why)));
//!                 }
//!             }
//!             for (action, why) in &acts.refused { eprintln!("held back: {} ({why})", action.line()); }
//!             task.browser_errors(failed);
//!         }
//!         Step::Stop(stop) => { eprintln!("{stop:?}"); break }
//!     }
//! }
//! println!("{:?}", device.usage()?.totals);
//! # Ok(()) }
//! ```
//!
//! A model that reads text is the same device, named for that model. One set of keys serves
//! every model of a class ([`Class`]), so a second model of a class sends none again, and
//! the first of another class makes and sends keys of its own.
//!
//! ```no_run
//! use blindapi::{Device, native::{Folder, Http}};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let text = "Hi, I'm Dana Whitfield. Call me at (415) 555-0142.";
//! let mut device = Device::new("https://api.example", Http::new(), Folder::at("keys")?)?
//!     .for_model("tacet");
//! // Signing in happens in a browser: show the address and the code, then wait.
//! let offer = device.begin_sign_in("my laptop")?;
//! eprintln!("open {} and check the code {}", offer.address_with_code.as_deref().unwrap_or(&offer.address), offer.code);
//! device.finish_sign_in(&offer, |_| {})?;
//! device.set_up(|progress| eprintln!("{progress:?}"))?;
//! let session = device.session(|s| eprintln!("{}", s.describe()))?;
//!
//! // The text is encrypted here before it is sent, and the replies are opened here.
//! let found = device.text(&session, text, |progress| {
//!     eprintln!("{}/{}", progress.answered, progress.parts)
//! })?;
//! for span in &found.spans {
//!     println!("{} {}", span.label, &text[span.start..span.end]);
//! }
//!
//! // Check that the whole text was read before trusting what was found in it.
//! if !found.complete() {
//!     for (start, end) in &found.unchecked {
//!         eprintln!("not checked: {start} {end}");
//!     }
//! }
//! // Every finding is replaced by its kind, and anything unread by [unchecked].
//! println!("{}", found.redacted(text));
//! # Ok(()) }
//! ```
//!
//! Heron, the model that finds the named entities in a text, is the same call on a device
//! named for it. Its spans are typed by eight entity types ([`text::kinds`] gives a model's
//! own), and a stretch that could not be read is listed, never passed off as holding none.
//!
//! ```no_run
//! use blindapi::{Device, native::{Folder, Http}};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let text = "Edwin Hubble worked at Mount Wilson Observatory near Pasadena.";
//! # let folder = Folder::at(".blindapi")?;
//! // `folder` is the device's own, as above: the keys it has sent serve Heron too.
//! let mut device = Device::new("https://api.example", Http::new(), folder)?.for_model("heron");
//! // Signing in happens in a browser: show the address and the code, then wait.
//! let offer = device.begin_sign_in("my laptop")?;
//! eprintln!("open {} and check the code {}", offer.address_with_code.as_deref().unwrap_or(&offer.address), offer.code);
//! device.finish_sign_in(&offer, |_| {})?;
//! device.set_up(|progress| eprintln!("{progress:?}"))?;
//! let session = device.session(|s| eprintln!("{}", s.describe()))?;
//!
//! let found = device.text(&session, text, |_| {})?;
//! // Each span is an entity: a person, an organization, a location, ...
//! for entity in &found.spans {
//!     println!("{} {}", entity.label, &text[entity.start..entity.end]);
//! }
//! // A stretch that could not be read may hold entities.
//! for (start, end) in &found.unchecked {
//!     eprintln!("not checked: {start} {end}");
//! }
//! # Ok(()) }
//! ```
//!
//! The core does no input or output of its own. Requests go through a [`Transport`], what
//! is kept goes into a [`Store`], and every call to the service exists as a request and a
//! way to read its answer ([`api`]), so a host that sends requests its own way (a browser)
//! can use the same code. The `native` feature (on by default) adds the one [`Transport`]
//! and [`Store`] for a computer, and the `blindapi` command-line program.
//!
//! Three rules hold everywhere in it:
//!
//! * the secret key, the vault and everything decrypted stay on the device and are in no
//!   request, no error text and no `Debug` output;
//! * a reply that does not open ends the task quietly: no second try, no report, and no
//!   request that would not have been made anyway;
//! * an action the rules refuse is dropped on the device, and what is sent next does not
//!   say so.
//!
//! # Where a program cannot wait
//!
//! [`Device`] returns from each call when it is done, which suits Rust, a terminal and
//! Python. Every call is written once, as a future, in [`Core`]; `Device` is `Core` over a
//! [`Transport`] and a [`Store`] that answer at once. A browser, whose requests and storage
//! are promises, gives `Core` a [`transport::AsyncTransport`] and a [`store::AsyncStore`]
//! of its own and awaits the same calls. Nothing of a call's order is written a second
//! time for it, so what protects a key (the counts, the checks of a release, the class of
//! a key) is there by construction.

pub mod api;
#[cfg(feature = "native")]
pub mod ask;
pub mod class;
mod device;
mod bound;
pub mod blocking;
pub mod browser;
mod check;
pub mod embed;
mod error;
mod former;
pub mod gone;
mod incomplete;
pub mod labels;
pub mod leaving;
#[cfg(feature = "native")]
pub mod live;
pub mod logs;
#[cfg(feature = "native")]
pub mod native;
pub mod model_files;
mod newer;
mod onward;
pub mod own;
pub mod parts;
#[cfg(not(target_arch = "wasm32"))]
pub mod pace;
pub mod room;
pub mod rotation;
pub mod shape;
pub mod shown;
pub mod signin;
#[cfg(feature = "native")]
pub mod program;
pub mod step;
pub mod store;
pub mod tally;
pub mod task;
pub mod text;
pub mod transport;
pub mod typing;
pub mod unanswered;
pub mod upload;
pub mod vectors;
pub mod wire;
pub mod words;

pub use blindapi_crypto as crypto;
pub use blindapi_page as page;

pub use api::{well_formed_api_key, Session, Token, Usage, API_KEY_PREFIX};
pub use class::{Class, Work};
pub use blocking::Device;
pub use device::{Core, Progress};
pub use embed::{Embedding, Known};
pub use error::{Error, KeyRefused};
pub use gone::Mend;
pub use step::Keys;
pub use store::Store;
pub use rotation::{Renewal, Renewed};
pub use leaving::Leaving;
pub use shape::Shape;
pub use signin::{SignInOffer, SignedIn};
pub use tally::{Retired, Tally, FAILED_REPLIES, PAGE_BUDGET, RELEASE_BUDGET};
pub use task::{Acts, Ask, AsyncLook, Look, AtTheirWord, Recorded, SnapshotAlone, Step, Stop, Task};
pub use text::{Found, Span, TextProgress, TextTask, Units};
pub use transport::Transport;
pub use upload::{Held, RestOutcome};
pub use words::SetUpLines;
pub use vectors::{EncoderKeys, Label, Sorted, Taught, VectorTask};
