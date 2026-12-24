//! The library's display at a terminal (`blindapi::live`), as Python holds it: what is drawn
//! while a call of the caller's runs, and nothing between calls.

use std::sync::{Mutex, PoisonError};

use blindapi::live::{Live, Terminal};
use blindapi::shown::Shown;
use pyo3::prelude::*;

/// One client's display. Without a terminal to draw at, every call of it does nothing.
#[pyclass(frozen, module = "blindapi._native")]
pub struct Display {
    pub terminal: Option<Terminal>,
    /// The caller's calls that are running. Which of them ends does not matter, only the last.
    running: Mutex<Vec<Live>>,
}

impl Display {
    pub fn shown(&self) -> Option<Shown> {
        self.terminal.as_ref().map(|terminal| terminal.shown().clone())
    }

    fn running(&self) -> std::sync::MutexGuard<'_, Vec<Live>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[pymethods]
impl Display {
    /// `wanted` is what the caller said of it; with nothing said, there is one where the
    /// environment asks for it at a terminal (`blindapi::shown::by_itself`).
    #[new]
    #[pyo3(signature = (wanted=None))]
    fn new(wanted: Option<bool>) -> Display {
        let terminal = match wanted {
            Some(true) => Some(Terminal::new()),
            Some(false) => None,
            None => Terminal::by_itself(),
        };
        Display { terminal, running: Mutex::default() }
    }

    /// Whether there is anything to draw at.
    #[getter]
    fn there(&self) -> bool {
        self.terminal.is_some()
    }

    /// A call of the caller's begins: it is drawn until as many `end` as began.
    fn begin(&self) {
        if let Some(terminal) = &self.terminal {
            let live = terminal.begin();
            self.running().push(live);
        }
    }

    fn end(&self, py: Python<'_>) {
        let live = self.running().pop();
        // (The last one waits for the thread that draws.)
        py.detach(move || drop(live));
    }

    /// What is running is taken off the screen, for a caller's own code to write something.
    fn settle(&self, py: Python<'_>) {
        if let Some(terminal) = &self.terminal {
            py.detach(|| terminal.settle());
        }
    }

    /// The program waits for the last of its keys and for nothing else.
    fn staying(&self) {
        if let Some(terminal) = &self.terminal {
            terminal.shown().staying();
        }
    }
}
