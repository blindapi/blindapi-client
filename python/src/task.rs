//! A task (one thing the user asked for) and how the device looks at a page's controls, as
//! Python hands them over.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::thread::ThreadId;
use std::time::Duration;

use blindapi::page::rules::Group;
use blindapi::page::snapshot::Element;
use blindapi::page::vault::Vault;
use blindapi::Look;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;

use crate::surroundings::Stopped;

fn vault(values: Vec<(String, String)>, sites: HashMap<String, Vec<String>>) -> PyResult<Vault> {
    // The error names the key that cannot be used and never a value.
    let mut vault = Vault::new(values).map_err(|e| PyValueError::new_err(e.to_string()))?;
    for (site, domains) in &sites {
        let domains: Vec<&str> = domains.iter().map(String::as_str).collect();
        vault = vault.with_site(site, &domains);
    }
    Ok(vault)
}

/// Whether these entries can be a vault: raises `ValueError` naming the key that cannot.
#[pyfunction]
pub fn check_vault(values: Vec<(String, String)>) -> PyResult<()> {
    vault(values, HashMap::new()).map(|_| ())
}

/// Whether a request of the browser's may go (`blindapi::Leaving`): a thing of its own beside
/// the task, since a browser may ask in the middle of a step, which holds the task.
#[pyclass(frozen, module = "blindapi._native")]
pub struct Leaving {
    inner: blindapi::Leaving,
}

#[pymethods]
impl Leaving {
    #[pyo3(signature = (url, kind=None, body=None))]
    fn may_leave(&self, url: &str, kind: Option<&str>, body: Option<&[u8]>) -> bool {
        self.inner.may_leave(url, kind, body).is_ok()
    }
}

/// One thing the user asked for, as the library's own `Task`: it decides on the device
/// when a page is sent and when the task is over.
#[pyclass(frozen, module = "blindapi._native")]
pub struct Task {
    pub inner: Arc<Mutex<blindapi::Task>>,
    /// The thread a step is running on, which holds the task all the while.
    pub stepping: Arc<Mutex<Option<ThreadId>>>,
}

impl Task {
    /// The task, once nobody else has it. The interpreter is let go meanwhile: whoever has it
    /// may need it to come to an end. A look that asks the task it is a look for would wait on
    /// itself, and is refused.
    fn locked(&self, py: Python<'_>) -> PyResult<MutexGuard<'_, blindapi::Task>> {
        loop {
            match self.inner.try_lock() {
                Ok(task) => return Ok(task),
                Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) => {}
            }
            let stepping = *self.stepping.lock().unwrap_or_else(PoisonError::into_inner);
            if stepping == Some(std::thread::current().id()) {
                return Err(PyRuntimeError::new_err("the task was asked from inside a look of its own step"));
            }
            py.detach(|| std::thread::sleep(Duration::from_millis(1)));
        }
    }
}

#[pymethods]
impl Task {
    /// `values` are the vault's entries in its own order and `sites` the domains each saved
    /// login belongs to. `allow` names kinds of value the task may use beyond what its
    /// wording asks for. With `submit` false no button is pressed.
    #[new]
    #[pyo3(signature = (text, values, sites, allow, whole_page, max_steps=None, submit=true))]
    fn new(
        text: &str,
        values: Vec<(String, String)>,
        sites: HashMap<String, Vec<String>>,
        allow: Vec<String>,
        whole_page: bool,
        max_steps: Option<usize>,
        submit: bool,
    ) -> PyResult<Task> {
        let mut groups = Vec::new();
        for name in &allow {
            groups.push(Group::named(name).ok_or_else(|| {
                let names: Vec<&str> = Group::all().iter().map(Group::name).collect();
                PyValueError::new_err(format!("{name:?} is not one of {}", names.join(", ")))
            })?);
        }
        let mut task = blindapi::Task::new(text, vault(values, sites)?).allow(&groups).submit(submit);
        if whole_page {
            task = task.whole_page();
        }
        if let Some(steps) = max_steps {
            task = task.max_steps(steps);
        }
        Ok(Task {
            inner: Arc::new(Mutex::new(task)),
            stepping: Arc::default(),
        })
    }

    /// The kinds of vault value the task may use.
    fn allowed(&self, py: Python<'_>) -> PyResult<Vec<&'static str>> {
        let task = self.locked(py)?;
        Ok(task.scope().groups().map(|group| group.name()).collect())
    }

    /// Before a press that sends a form is made: why it must not be, from what the probe says
    /// of its control now (`None` where it could not be looked at), or `None` if it may be.
    fn press_refused(&self, py: Python<'_>, action: &str, looked: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
        let (looked, frames) = said_of(looked)?;
        Ok(self.locked(py)?.may_press(action, looked.as_deref(), frames).err().map(|refusal| refusal.reason().to_string()))
    }

    /// What the browser asks before a request leaves, at any time.
    fn leaving(&self, py: Python<'_>) -> PyResult<Leaving> {
        Ok(Leaving { inner: self.locked(py)?.leaving() })
    }

    /// What the task stopped on its way, a sentence each.
    fn notes(&self, py: Python<'_>) -> PyResult<Vec<String>> {
        Ok(self.locked(py)?.notes().to_vec())
    }

    /// What lay over what was to be pressed, as a sentence.
    fn in_the_way(&self, py: Python<'_>) -> PyResult<Option<&'static str>> {
        Ok(self.locked(py)?.in_the_way())
    }

    /// What the browser said went wrong with the calls of the step just made, the whole of it;
    /// gives back what is kept of each, with no value of the vault's in it.
    fn browser_errors(&self, py: Python<'_>, errors: Vec<String>) -> PyResult<Vec<String>> {
        Ok(self.locked(py)?.browser_errors(errors))
    }

    /// What the model said at the last step that opened, as `(labels, actions)`. It stays
    /// on the device.
    fn said(&self, py: Python<'_>) -> PyResult<Option<(Vec<String>, Vec<String>)>> {
        let task = self.locked(py)?;
        Ok(task.said().map(|said| (said.labels.clone(), said.actions.iter().map(|action| action.line()).collect())))
    }

    /// Why the task has stopped, as JSON (the library's own `Stop::json`), or `None`
    /// while it runs.
    fn stopped(&self, py: Python<'_>) -> PyResult<Option<String>> {
        Ok(self.locked(py)?.stopped().map(|stop| stop.json().to_string()))
    }

    /// Pages sent for this task so far.
    fn sent(&self, py: Python<'_>) -> PyResult<usize> {
        Ok(self.locked(py)?.sent())
    }
}

/// What was said of a control: the probe's answer, or `None` where it was not looked at, and the
/// frames it is in where the answer is one that has them from the browser's driver
/// (`blindapi.scribe.Looked`).
pub fn said_of(looked: &Bound<'_, PyAny>) -> PyResult<(Option<String>, Option<Vec<String>>)> {
    let said = looked.extract::<Option<String>>()?;
    let frames = looked.getattr("frames").ok().and_then(|frames| frames.extract::<Vec<String>>().ok());
    Ok((said, frames))
}

/// What was said of each control earlier, by its id: for a saved snapshot.
pub struct Earlier(pub HashMap<String, (Option<String>, Option<Vec<String>>)>);

impl Look for Earlier {
    fn at(&mut self, control: &Element) -> Option<String> {
        self.0.get(&control.id)?.0.clone()
    }

    fn frames(&mut self, control: &Element) -> Option<Vec<String>> {
        self.0.get(&control.id)?.1.clone()
    }
}

/// Looking at a control through a Python callable, which runs the probe in whatever
/// browser the caller drives. A callable that raises has looked at nothing: the control is
/// refused, and the exception is the caller's once the step is over.
pub struct PyLook {
    pub look: Py<PyAny>,
    pub stopped: Stopped,
    /// Of the control that was looked at last.
    pub frames: Option<Vec<String>>,
}

impl Look for PyLook {
    fn at(&mut self, control: &Element) -> Option<String> {
        self.frames = None;
        if self.stopped.is_set() {
            return None;
        }
        Python::attach(|py| {
            let said = self.look.call1(py, (&control.target, &control.id)).and_then(|said| said_of(said.bind(py)));
            let (said, frames) = self.stopped.unless(said)?;
            self.frames = frames;
            said
        })
    }

    fn frames(&mut self, _: &Element) -> Option<Vec<String>> {
        self.frames.take()
    }
}
