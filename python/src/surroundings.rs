//! How a request is sent when Python is the library's surroundings ([`Wire`]), and the one
//! way Python stops work that is under way ([`Stopped`]).

use std::sync::{Arc, Mutex, PoisonError};

use blindapi::native::Http;
use blindapi::transport::{Request, Response, Transport};
use pyo3::exceptions::PyKeyboardInterrupt;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

/// The exception that stopped the work in hand: one out of a callback or a transport, or
/// Ctrl-C. Once one is here no further request is sent, so the library's call comes back
/// at its next request, and the caller is handed the exception itself.
#[derive(Clone, Default)]
pub struct Stopped {
    error: Arc<Mutex<Option<PyErr>>>,
    /// What says whether the call that runs was called off ([`Stopped::asks`]).
    asked: Arc<Mutex<Option<Py<PyAny>>>>,
}

/// The call that could be called off is over when this is dropped.
pub struct Asked(Arc<Mutex<Option<Py<PyAny>>>>);

impl Drop for Asked {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

impl Stopped {
    /// A callable of the caller's that is asked before every request of the call that runs now
    /// whether to give up.
    pub fn asks(&self, stop: Option<Py<PyAny>>) -> Asked {
        *self.asked.lock().unwrap_or_else(PoisonError::into_inner) = stop;
        Asked(self.asked.clone())
    }

    /// Hear Ctrl-C, and that the call was called off.
    pub fn hear(&self, py: Python<'_>) {
        self.unless(py.check_signals());
        let stop = self.asked.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|stop| stop.clone_ref(py));
        let said = stop.map(|stop| stop.call0(py).and_then(|said| said.is_truthy(py)));
        if said.and_then(|said| self.unless(said)).unwrap_or(false) {
            self.unless::<()>(Err(PyKeyboardInterrupt::new_err(())));
        }
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<PyErr>> {
        self.error.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn take(&self) -> Option<PyErr> {
        self.slot().take()
    }

    pub fn is_set(&self) -> bool {
        self.slot().is_some()
    }

    /// Keep the first exception; `None` when there was one.
    pub fn unless<T>(&self, outcome: PyResult<T>) -> Option<T> {
        match outcome {
            Ok(value) => Some(value),
            Err(error) => {
                self.slot().get_or_insert(error);
                None
            }
        }
    }
}

enum Sender {
    Http(Http),
    Python(Py<PyAny>),
}

/// How requests leave: the library's own HTTP client, or a Python callable.
pub struct Wire {
    sender: Sender,
    stopped: Stopped,
}

impl Wire {
    pub fn http(http: Http, stopped: Stopped) -> Wire {
        Wire {
            sender: Sender::Http(http),
            stopped,
        }
    }

    pub fn python(send: Py<PyAny>, stopped: Stopped) -> Wire {
        Wire {
            sender: Sender::Python(send),
            stopped,
        }
    }
}

type Answer = (u16, Vec<(String, String)>, Py<PyBytes>);

impl Transport for Wire {
    fn send(&self, request: Request) -> Result<Response, String> {
        // The words name the method only: an address can be a link, which is its whole
        // permission, and a header can be the account's token.
        let method = request.method.name();
        let stopped = || format!("{method} request: stopped before it was sent");
        // Ctrl-C is heard here, between requests, since the interpreter is let go of.
        Python::attach(|py| self.stopped.hear(py));
        if self.stopped.is_set() {
            return Err(stopped());
        }
        match &self.sender {
            Sender::Http(http) => http.send(request),
            Sender::Python(send) => Python::attach(|py| {
                let body = request.body.as_ref().map(|bytes| PyBytes::new(py, bytes));
                let arguments = (
                    method,
                    &request.url,
                    request.headers.clone(),
                    body,
                    request.timeout_seconds,
                );
                let answer = send
                    .call1(py, arguments)
                    .and_then(|answer| answer.extract::<Answer>(py).map_err(PyErr::from));
                match self.stopped.unless(answer) {
                    Some((status, headers, body)) => Ok(Response {
                        status,
                        headers,
                        body: body.as_bytes(py).to_vec(),
                    }),
                    None => Err(format!("{method} request: the transport raised")),
                }
            }),
        }
    }
}
