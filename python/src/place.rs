//! Where a Python device keeps its things: a folder, or a store of the program's own
//! (`blindapi::own`), everything in it sealed with the store key.

use std::path::PathBuf;

use blindapi::native::Folder;
use blindapi::own::{Own, Sealed, StoreKey};
use blindapi::store::Room;
use blindapi::{Error, Store};
use pyo3::prelude::*;
use pyo3::types::PyBytes;

/// What a device's place is made from, again for a second device beside it.
pub enum Where {
    Home(PathBuf),
    Own(Py<PyAny>, StoreKey),
}

impl Where {
    /// A store of the program's own has the four methods, `compare_and_set` among them: without
    /// it a key's count could be counted short, so no such store is taken.
    pub fn own(py: Python<'_>, store: Py<PyAny>, key: &str) -> PyResult<Where> {
        for method in ["get", "put", "remove", "compare_and_set"] {
            // (What the store's own lookup raises, and its words, are not passed on.)
            let usable = store.bind(py).getattr(method).is_ok_and(|found| found.is_callable());
            if !usable {
                return Err(pyo3::exceptions::PyTypeError::new_err(format!(
                    "a store has to have get, put, remove and compare_and_set to call; this one has no {method}. compare_and_set keeps a thing only if what is there is what was read, in one step: a key's count depends on it"
                )));
            }
        }
        let key = StoreKey::parse(key).map_err(pyo3::exceptions::PyValueError::new_err)?;
        Ok(Where::Own(store, key))
    }

    pub fn again(&self, py: Python<'_>) -> Where {
        match self {
            Where::Home(home) => Where::Home(home.clone()),
            Where::Own(store, key) => Where::Own(store.clone_ref(py), key.clone()),
        }
    }

    pub fn open(self) -> Result<Place, Error> {
        Ok(match self {
            Where::Home(home) => Place::Folder(Folder::at(&home)?),
            Where::Own(store, key) => Place::Own(Sealed::new(PyOwn(store), &key)),
        })
    }
}

/// The program's store, called with the interpreter's lock held for each call.
pub struct PyOwn(Py<PyAny>);

/// What a store raised, by its kind alone: its words are the store's, and may hold anything.
fn told(error: PyErr) -> String {
    Python::attach(|py| format!("the program's store raised {}", error.get_type(py).name().map(|name| name.to_string()).unwrap_or_else(|_| "an error".into())))
}

impl Own for PyOwn {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        Python::attach(|py| {
            let got = self.0.call_method1(py, "get", (name,)).map_err(told)?;
            let got = got.bind(py);
            if got.is_none() {
                return Ok(None);
            }
            got.extract::<Vec<u8>>().map(Some).map_err(|_| format!("the program's store gave something other than bytes for {name}"))
        })
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        Python::attach(|py| self.0.call_method1(py, "put", (name, PyBytes::new(py, bytes))).map(drop).map_err(told))
    }

    fn remove(&mut self, name: &str) -> Result<(), String> {
        Python::attach(|py| self.0.call_method1(py, "remove", (name,)).map(drop).map_err(told))
    }

    fn compare_and_set(&mut self, name: &str, expected: Option<&[u8]>, new: &[u8]) -> Result<bool, String> {
        Python::attach(|py| {
            let expected = expected.map(|bytes| PyBytes::new(py, bytes));
            let kept = self.0.call_method1(py, "compare_and_set", (name, expected, PyBytes::new(py, new))).map_err(told)?;
            kept.bind(py).extract::<bool>().map_err(|_| "the program's store's compare_and_set gave no True or False".to_string())
        })
    }
}

/// A folder or the program's store, as the one store a device has.
pub enum Place {
    Folder(Folder),
    Own(Sealed<PyOwn>),
}

macro_rules! either {
    ($place:expr, $store:ident => $call:expr) => {
        match $place {
            Place::Folder($store) => $call,
            Place::Own($store) => $call,
        }
    };
}

impl Store for Place {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        either!(self, store => Store::get(store, name))
    }
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        either!(self, store => Store::put(store, name, bytes))
    }
    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        either!(self, store => Store::put_new(store, name, bytes))
    }
    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        either!(self, store => Store::append(store, name, bytes))
    }
    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        either!(self, store => Store::read_at(store, name, offset, length))
    }
    fn size(&self, name: &str) -> Result<Option<u64>, String> {
        either!(self, store => Store::size(store, name))
    }
    fn remove(&mut self, name: &str) -> Result<(), String> {
        either!(self, store => Store::remove(store, name))
    }
    fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        either!(self, store => Store::update(store, name, change))
    }
    fn room(&self) -> Option<Room> {
        either!(self, store => Store::room(store))
    }
}
