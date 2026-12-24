//! A session that is long on its way, by a clock of the test's: the log is never silent for longer
//! than half a minute, says the newest time there is, and has no line twice in a row.

mod support;

use std::cell::Cell;
use std::sync::Mutex;

use blindapi::store::Memory;
use blindapi::transport::{Request, Response, Transport};
use blindapi::{Device, Error};
use serde_json::json;
use support::bench::Bench;
use support::fake::{self, Fake};

thread_local! {
    static NOW: Cell<f64> = const { Cell::new(0.0) };
}

fn now() -> f64 {
    NOW.get()
}

/// What the log said, and when.
static SAID: Mutex<Vec<(f64, String)>> = Mutex::new(Vec::new());

struct Lines;

impl log::Log for Lines {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target() == blindapi::logs::SESSION
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            SAID.lock().unwrap().push((now(), record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

/// The service, which answers for a session when the wait is over that was asked for.
struct Waiting<'a>(&'a Fake);

impl Transport for Waiting<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        if let Some(wait) = request.url.split_once("wait=").filter(|_| request.url.contains("/sessions/")) {
            let wait: f64 = wait.1.split('&').next().unwrap().parse().unwrap();
            assert!((1.0..=25.0).contains(&wait), "{}", request.url);
            NOW.set(NOW.get() + wait);
        }
        self.0.send(request)
    }
}

/// A session whose news stays the same until `ready` seconds are over, with this estimate at each
/// moment. What was said, and how often the caller was told.
fn followed(kind: &'static str, ready: f64, estimate: impl Fn(f64) -> Option<f64> + 'static) -> (Vec<(f64, String)>, usize, Result<(), Error>) {
    NOW.set(1000.0);
    SAID.lock().unwrap().clear();
    let bench = Bench::new();
    *bench.fake.state.borrow_mut().rewrite.borrow_mut() = Some(Box::new(move |body| {
        if body.get("estimate").is_some() && body.get("revision").is_some() {
            let after = now() - 1000.0;
            let news = match after < ready {
                true => json!({"state": if kind.is_empty() { "starting" } else { "queued" }, "reason_kind": kind, "reason": "", "revision": 1, "estimate": estimate(after)}),
                false => json!({"state": "ready", "reason_kind": "", "reason": "", "revision": 2, "estimate": null}),
            };
            body.as_object_mut().unwrap().extend(news.as_object().unwrap().clone());
        }
    }));
    let mut memory = Memory::new();
    let mut device = Device::new(fake::BASE, Waiting(&bench.fake), &mut memory).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    device.set_up(|_| {}).unwrap();
    let mut told = 0;
    let ended = device.with_clock(now).session(|_| told += 1).map(|_| ());
    let said = SAID.lock().unwrap().iter().map(|(at, line)| (at - 1000.0, line.clone())).collect();
    (said, told, ended)
}

#[test]
fn the_log_is_never_silent_for_long_and_says_no_line_twice() {
    log::set_logger(&Lines).unwrap();
    log::set_max_level(log::LevelFilter::Info);
    let never_silent = |said: &[(f64, String)], ready: f64| {
        assert_eq!(said[0].0, 0.0);
        for two in said.windows(2) {
            assert!(two[1].0 - two[0].0 <= 30.0, "{said:?}");
            assert_ne!(two[0].1, two[1].1, "{said:?}");
        }
        assert!(said.last().unwrap().0 - ready <= 25.0 && said.last().unwrap().1 == "ready", "{said:?}");
    };
    // An estimate that was too short, and the same news all along. The
    // answers bring the time that is left now, and once that is over, a longer one.
    let (said, told, ended) = followed("", 230.0, |after| Some(if after < 100.0 { 105.0 - after } else { 40.0 }));
    assert_eq!(ended, Ok(()));
    never_silent(&said, 230.0);
    let lines: Vec<&str> = said.iter().map(|(_, line)| line.as_str()).collect();
    assert!(lines[0].starts_with("Starting a machine for this session."), "{lines:?}");
    assert_eq!(lines[1..7], [
        "starting a machine (once per session), about 105 s to go",
        "starting a machine (once per session), about 80 s to go",
        "starting a machine (once per session), about 55 s to go",
        "starting a machine (once per session), about 30 s to go",
        "starting a machine (once per session), slower than usual",
        "still starting a machine, 2m 10s so far",
    ]);
    // A caller hears what is news, and a time that is another; not that it goes on.
    assert_eq!(told, 6, "{lines:?}");

    // No time at all, and a shortage that is said once.
    let (said, _, ended) = followed("capacity", 300.0, |_| None);
    assert_eq!(ended, Ok(()));
    never_silent(&said, 300.0);
    assert_eq!(said.iter().filter(|(_, line)| line.starts_with("We're short of machines")).count(), 1);
    assert_eq!(said[1].1, "still waiting for a machine, 30s so far");

    // And the clock ends a wait that has no end of its own, whatever the number of answers.
    let (said, _, ended) = followed("", f64::INFINITY, |_| None);
    assert!(matches!(&ended, Err(Error::Server(why)) if why.starts_with("The session took too long")), "{ended:?}");
    assert!((3550.0..3630.0).contains(&said.last().unwrap().0), "{:?}", said.last());
}
