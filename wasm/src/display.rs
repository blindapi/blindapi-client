//! What a person at a terminal sees while the library works ([`blindapi::shown`]), for a
//! program in Node: the frames are the library's, and the program has the clock and the
//! terminal. A page in a browser has no use for it.

use blindapi::shown::{self, Shown};
use js_sys::Function;
use wasm_bindgen::prelude::*;

/// Reads the program's environment through a function of its own.
fn variable(read: &Function) -> impl Fn(&str) -> Option<String> + '_ {
    move |name| read.call1(&JsValue::NULL, &name.into()).ok().and_then(|value| value.as_string())
}

/// Whether a display shows by itself: `terminal` is whether standard error is one, and
/// `environment` a function that gives a variable by its name.
#[wasm_bindgen(js_name = showsByItself)]
pub fn shows_by_itself(terminal: bool, environment: &Function) -> bool {
    shown::by_itself(terminal, variable(environment))
}

/// One terminal's display. The devices whose work it shows are given it (`Device.showOn`).
#[wasm_bindgen]
pub struct Display(Shown);

impl Display {
    pub(crate) fn shown(&self) -> &Shown {
        &self.0
    }
}

#[wasm_bindgen]
impl Display {
    /// `environment` as for [`shows_by_itself`]: it says whether to use colours.
    #[wasm_bindgen(constructor)]
    pub fn new(environment: &Function) -> Display {
        Display(Shown::new(shown::in_color(variable(environment))))
    }

    /// The next frame: what to write to a terminal of `columns` at `now`, in seconds from any
    /// fixed moment. Empty where nothing changes.
    pub fn draw(&self, now: f64, columns: usize) -> String {
        self.0.draw(now, columns)
    }

    /// The last frame of a call, which takes what is running off the screen.
    pub fn leave(&self, now: f64, columns: usize) -> String {
        self.0.leave(now, columns)
    }

    /// The call is over.
    pub fn over(&self) {
        self.0.over();
    }

    /// The program has nothing more to do than to wait for the last of its keys.
    pub fn staying(&self) {
        self.0.staying();
    }
}
