//! Two programs on one store, over the service in memory: the store they share, and a way to
//! have the second do something while a request of the first is on its way.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use blindapi::store::Memory;
use blindapi::transport::{Request, Response, Transport};
use blindapi::{Device, Error, Renewed, Store};

use super::fake::{self, Fake};

/// A store two programs share, which can be told to stop working after so many writes, as
/// a program does that is killed.
#[derive(Clone, Default)]
pub struct Shared {
    memory: Rc<RefCell<Memory>>,
    pub writes_left: Rc<Cell<Option<usize>>>,
}

impl Shared {
    fn write<R>(&self, work: impl FnOnce(&mut Memory) -> Result<R, String>) -> Result<R, String> {
        match self.writes_left.get() {
            Some(0) => return Err("the program was stopped here".into()),
            Some(left) => self.writes_left.set(Some(left - 1)),
            None => {}
        }
        work(&mut self.memory.borrow_mut())
    }

    pub fn names(&self) -> Vec<String> {
        self.memory.borrow().names().iter().map(|name| name.to_string()).collect()
    }
}

impl Store for Shared {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.memory.borrow().get(name)
    }
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.write(|memory| memory.put(name, bytes))
    }
    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.write(|memory| memory.put_new(name, bytes))
    }
    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.write(|memory| memory.append(name, bytes))
    }
    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        self.memory.borrow().read_at(name, offset, length)
    }
    fn size(&self, name: &str) -> Result<Option<u64>, String> {
        self.memory.borrow().size(name)
    }
    fn remove(&mut self, name: &str) -> Result<(), String> {
        self.write(|memory| memory.remove(name))
    }
    fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        self.write(|memory| memory.update(name, change))
    }
}

/// The writes that a renewal begins with, before its note: that keys are about to go
/// (`sdk/src/gone.rs`), and the next key's count.
pub const GOING: usize = 2;

/// The writes from a renewal's note up to the one that says the service is about to be asked for the
/// switch, both too: the note, its bundle, each part as it goes (the service in memory has three) and its
/// bytes, and that it is about to be asked; where the bundle stands by, also the hashes of its parts before
/// it is completed.
pub const fn asking(standby: bool) -> usize {
    9 + standby as usize
}

/// A program's own handle on the shared store, with something that happens just before one
/// of its steps on a thing whose name begins so.
type Then<'a> = Box<dyn FnMut() + 'a>;
pub struct Hooked<'a> {
    inner: Shared,
    at: RefCell<Option<(String, Then<'a>)>>,
}

impl<'a> Hooked<'a> {
    pub fn on(inner: &Shared, at: &str, then: impl FnMut() + 'a) -> Hooked<'a> {
        Hooked { inner: inner.clone(), at: RefCell::new(Some((at.into(), Box::new(then)))) }
    }

    fn before(&self, name: &str) {
        let due = self.at.borrow().as_ref().is_some_and(|(at, _)| name.starts_with(at.as_str()));
        if due {
            let (_, mut then) = self.at.borrow_mut().take().unwrap();
            then();
        }
    }
}

impl Store for Hooked<'_> {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.inner.get(name)
    }
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.before(name);
        self.inner.put(name, bytes)
    }
    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.before(name);
        self.inner.put_new(name, bytes)
    }
    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.inner.append(name, bytes)
    }
    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        self.inner.read_at(name, offset, length)
    }
    fn size(&self, name: &str) -> Result<Option<u64>, String> {
        self.inner.size(name)
    }
    fn remove(&mut self, name: &str) -> Result<(), String> {
        self.inner.remove(name)
    }
    fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        self.before(name);
        self.inner.update(name, change)
    }
}

type Meanwhile<'a> = Box<dyn FnMut() + 'a>;

/// The service in memory, reached by a program that something happens beside: `meanwhile`
/// runs just before the requests whose address contains `at`, as many times as it is set
/// for. What it does, another program does.
pub struct Between<'a> {
    pub fake: &'a Fake,
    pub at: &'static str,
    pub times: Cell<u32>,
    pub meanwhile: RefCell<Meanwhile<'a>>,
}

impl<'a> Between<'a> {
    pub fn new(fake: &'a Fake, at: &'static str, meanwhile: impl FnMut() + 'a) -> Between<'a> {
        Between { fake, at, times: Cell::new(0), meanwhile: RefCell::new(Box::new(meanwhile)) }
    }
}

impl Transport for &Between<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        if self.times.get() > 0 && request.url.contains(self.at) {
            self.times.set(self.times.get() - 1);
            (self.meanwhile.borrow_mut())();
        }
        self.fake.send(request)
    }
}

/// The service, reached by a program beside which another does its work just before the
/// request with this number, counted from 0.
pub struct Before<'a> {
    fake: &'a Fake,
    left: Cell<usize>,
    meanwhile: RefCell<Option<Box<dyn FnOnce() + 'a>>>,
}

impl<'a> Before<'a> {
    pub fn new(fake: &'a Fake) -> Before<'a> {
        Before { fake, left: Cell::new(usize::MAX), meanwhile: RefCell::new(None) }
    }

    /// `work` is done before the request `number`, counted from 0 from here on.
    pub fn request(&self, number: usize, work: impl FnOnce() + 'a) {
        *self.meanwhile.borrow_mut() = Some(Box::new(work));
        self.left.set(number);
    }

    /// Whether there was no such request.
    pub fn never_got_there(&self) -> bool {
        self.meanwhile.borrow().is_some()
    }
}

impl Transport for &Before<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        match self.left.get() {
            0 => {
                let meanwhile = self.meanwhile.borrow_mut().take();
                if let Some(work) = meanwhile {
                    work();
                }
            }
            left => self.left.set(left - 1),
        }
        self.fake.send(request)
    }
}

/// Another program's device on `store`, for the model named or the one it is set up for.
pub fn program<'a>(fake: &'a Fake, store: &Shared, model: Option<&str>) -> Device<&'a Fake, Shared> {
    let mut device = Device::new(fake::BASE, fake, store.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    match model {
        Some(model) => device.for_model(model),
        None => device,
    }
}

/// The key renewed by another program, whatever its count: `count` is where it is kept.
pub fn renewed_by_another(fake: &Fake, store: &Shared, model: Option<&str>, count: &str) -> Result<Renewed, Error> {
    let kept = store.get(count).unwrap();
    let mut tally = blindapi::Tally::read(kept.as_deref());
    tally.pages = tally.pages.max(blindapi::PAGE_BUDGET / 4 * 3);
    store.clone().put(count, &tally.to_bytes()).unwrap();
    program(fake, store, model).renew(true, |_| {})
}

/// A service that two threads can reach and that knows pages alone: it takes each as a real
/// one does and answers it with bytes that are no reply.
#[derive(Clone, Default)]
pub struct Threaded(std::sync::Arc<std::sync::Mutex<Vec<bool>>>);

impl Threaded {
    /// The pages registered so far.
    pub fn pages(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

impl Transport for Threaded {
    fn send(&self, request: Request) -> Result<Response, String> {
        use serde_json::json;
        let mut pages = self.0.lock().unwrap();
        let path = request.url.strip_prefix(fake::BASE).unwrap().split('?').next().unwrap().to_string();
        let answer = |body: serde_json::Value| Response { status: 200, headers: Vec::new(), body: body.to_string().into_bytes() };
        let page = |id: usize, state: &str| {
            json!({
                "id": format!("page{id}"), "ciphertexts": 4, "size": 1, "state": state, "reply_ciphertexts": 8,
                "compute_seconds": 0.5, "failure": "", "failure_detail": "", "created_at": "2026-01-01T00:00:00Z", "finished_at": null,
                "upload": fake::link("PUT", &format!("page/page{id}/in")), "download": fake::link("GET", &format!("page/page{id}/out")),
            })
        };
        let id = |path: &str| path.split("page").nth(2).map_or(0, |rest| rest.split('/').next().unwrap().parse().unwrap());
        Ok(match (request.method.name(), path.as_str()) {
            ("POST", path) if path.ends_with("/pages/") => {
                assert!(pages.iter().all(|done| *done), "two pages on their way at once");
                pages.push(false);
                answer(page(pages.len() - 1, "uploading"))
            }
            ("PUT", _) => Response { status: 200, headers: vec![("ETag".into(), "\"x\"".into())], body: Vec::new() },
            ("POST", path) if path.ends_with("/submit/") => answer(json!({"message": "The page is queued."})),
            ("GET", path) if path.contains("/blobs/") => {
                *pages.last_mut().unwrap() = true;
                Response { status: 200, headers: Vec::new(), body: vec![0; 64] }
            }
            ("GET", path) => answer(page(id(path), "done")),
            other => panic!("no such call here: {other:?}"),
        })
    }
}

/// A session as the service says one is, ready.
pub fn ready_session() -> blindapi::Session {
    serde_json::from_value(serde_json::json!({
        "id": "session1", "state": "ready", "revision": 5, "progress": null, "estimate": null,
        "created_at": "2026-01-01T00:00:00Z", "ready_at": null, "idle_ends_at": null, "ended_at": null,
    }))
    .unwrap()
}
