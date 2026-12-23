//! A task (one thing the user asked for) and how the device looks at a page's controls, as
//! Python hands them over.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blindapi::page::rules::Group;
use blindapi::page::snapshot::Element;
use blindapi::page::vault::Vault;
use blindapi::Look;
use pyo3::exceptions::PyValueError;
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

/// One thing the user asked for, as the library's own `Task`: it decides on the device
/// when a page is sent and when the task is over.
#[pyclass(frozen, module = "blindapi._native")]
pub struct Task {
    pub inner: Arc<Mutex<blindapi::Task>>,
}

impl Task {
    fn locked(&self) -> std::sync::MutexGuard<'_, blindapi::Task> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[pymethods]
impl Task {
    /// `values` are the vault's entries in its own order and `sites` the domains each saved
    /// login belongs to. `allow` names kinds of value the task may use beyond what its
    /// wording asks for.
    #[new]
    #[pyo3(signature = (text, values, sites, allow, whole_page, max_steps=None))]
    fn new(
        text: &str,
        values: Vec<(String, String)>,
        sites: HashMap<String, Vec<String>>,
        allow: Vec<String>,
        whole_page: bool,
        max_steps: Option<usize>,
    ) -> PyResult<Task> {
        let mut groups = Vec::new();
        for name in &allow {
            groups.push(Group::named(name).ok_or_else(|| {
                let names: Vec<&str> = Group::all().iter().map(Group::name).collect();
                PyValueError::new_err(format!("{name:?} is not one of {}", names.join(", ")))
            })?);
        }
        let mut task = blindapi::Task::new(text, vault(values, sites)?).allow(&groups);
        if whole_page {
            task = task.whole_page();
        }
        if let Some(steps) = max_steps {
            task = task.max_steps(steps);
        }
        Ok(Task {
            inner: Arc::new(Mutex::new(task)),
        })
    }

    /// The kinds of vault value the task may use.
    fn allowed(&self) -> Vec<&'static str> {
        let task = self.locked();
        task.scope().groups().map(|group| group.name()).collect()
    }

    /// Before a press that sends a form is made: why it must not be, from what the probe says
    /// of its control now (`None` where it could not be looked at), or `None` if it may be.
    fn press_refused(&self, action: &str, looked: Option<&str>) -> Option<String> {
        self.locked().may_press(action, looked).err().map(|refusal| refusal.reason().to_string())
    }

    /// What the browser said went wrong with the calls of the step just made.
    fn browser_errors(&self, errors: Vec<String>) {
        self.locked().browser_errors(errors);
    }

    /// What the model said at the last step that opened, as `(labels, actions)`. It stays
    /// on the device.
    fn said(&self) -> Option<(Vec<String>, Vec<String>)> {
        let task = self.locked();
        let said = task.said()?;
        let actions = said.actions.iter().map(|action| action.line()).collect();
        Some((said.labels.clone(), actions))
    }

    /// Why the task has stopped, as JSON (the library's own `Stop::json`), or `None`
    /// while it runs.
    fn stopped(&self) -> Option<String> {
        self.locked().stopped().map(|stop| stop.json().to_string())
    }

    /// Pages sent for this task so far.
    fn sent(&self) -> usize {
        self.locked().sent()
    }
}

/// Looking at a control through a Python callable, which runs the probe in whatever
/// browser the caller drives. A callable that raises has looked at nothing: the control is
/// refused, and the exception is the caller's once the step is over.
pub struct PyLook {
    pub look: Py<PyAny>,
    pub stopped: Stopped,
}

impl Look for PyLook {
    fn at(&mut self, control: &Element) -> Option<String> {
        if self.stopped.is_set() {
            return None;
        }
        Python::attach(|py| {
            let said = self
                .look
                .call1(py, (&control.target, &control.id))
                .and_then(|said| said.extract::<Option<String>>(py).map_err(PyErr::from));
            self.stopped.unless(said).flatten()
        })
    }
}
