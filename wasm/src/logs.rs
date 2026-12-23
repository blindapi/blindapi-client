//! The library's log records handed to the page: what [`blindapi::logs`] says under
//! `blindapi::setup`, `blindapi::session` and `blindapi::http` goes to one function the
//! page gives ([`set_logger`]), and to nowhere while it has given none. No other crate's
//! records are passed on, and the library's own hold nothing private at any level (its
//! `logs` module says what no line holds).

use std::cell::RefCell;

use js_sys::Function;
use wasm_bindgen::prelude::*;

thread_local! {
    static SINK: RefCell<Option<Function>> = const { RefCell::new(None) };
}

struct ToThePage;

impl log::Log for ToThePage {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target().starts_with("blindapi") && SINK.with(|sink| sink.borrow().is_some())
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let level = match record.level() {
            log::Level::Error => "error",
            log::Level::Warn => "warn",
            log::Level::Info => "info",
            log::Level::Debug | log::Level::Trace => "debug",
        };
        let sink = SINK.with(|sink| sink.borrow().clone());
        if let Some(sink) = sink {
            // What the page's logger throws is the page's own; a line is never worth a call.
            let _ = sink.call3(&JsValue::NULL, &level.into(), &record.target().replace("::", ".").into(), &record.args().to_string().into());
        }
    }

    fn flush(&self) {}
}

/// Where the library's lines go from now on: `sink(level, name, message)`, with `level` one
/// of `debug`, `info`, `warn`, `error` and `name` one of `blindapi.setup`,
/// `blindapi.session`, `blindapi.http`. `least` is the least level passed on (`debug`,
/// `info`, `warn`, `error`). With no `sink` nothing is said. One for the module: a program
/// has one place its lines go.
#[wasm_bindgen(js_name = setLogger)]
pub fn set_logger(sink: Option<Function>, least: &str) -> Result<(), JsValue> {
    let least = match least {
        "debug" => log::LevelFilter::Debug,
        "info" => log::LevelFilter::Info,
        "warn" => log::LevelFilter::Warn,
        "error" => log::LevelFilter::Error,
        _ => return Err(JsValue::from_str("the least level is one of debug, info, warn, error")),
    };
    static LOGGER: ToThePage = ToThePage;
    // Set once; a second call finds it set, which is what was wanted.
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(if sink.is_some() { least } else { log::LevelFilter::Off });
    SINK.with(|kept| *kept.borrow_mut() = sink);
    Ok(())
}
