//! A program's own handle on the shared store whose steps on a thing can be made to fail, once, or to
//! have something happen just before them: a store whose disk or server fails at a moment of a test's
//! choosing.

use std::cell::{Cell, RefCell};

use blindapi::Store;

use super::shared::Shared;

/// Which step: `get`, `update` (and `put`) or `remove`, on a thing whose name begins so, and after how
/// many such steps on it.
pub struct Fault {
    pub step: &'static str,
    pub at: String,
    pub after: Cell<usize>,
    /// What happens in its place: an error where `None`, or this done and the step made as it is.
    pub then: RefCell<Option<Box<dyn FnMut()>>>,
}

#[derive(Clone)]
pub struct Faulty {
    pub inner: Shared,
    pub fault: std::rc::Rc<RefCell<Option<Fault>>>,
    /// Every name read, in order.
    pub read: std::rc::Rc<RefCell<Vec<String>>>,
}

impl Faulty {
    pub fn new(inner: &Shared) -> Faulty {
        Faulty { inner: inner.clone(), fault: Default::default(), read: Default::default() }
    }

    /// The `after`th next such step fails (0: the next one).
    pub fn fail(&self, step: &'static str, at: &str, after: usize) {
        *self.fault.borrow_mut() = Some(Fault { step, at: at.into(), after: Cell::new(after), then: RefCell::new(None) });
    }

    /// The same, with `then` done before the step and the step made.
    pub fn before(&self, step: &'static str, at: &str, after: usize, then: impl FnMut() + 'static) {
        *self.fault.borrow_mut() = Some(Fault { step, at: at.into(), after: Cell::new(after), then: RefCell::new(Some(Box::new(then))) });
    }

    /// Whether the fault came.
    pub fn came(&self) -> bool {
        self.fault.borrow().is_none()
    }

    fn due(&self, step: &str, name: &str) -> Result<(), String> {
        let mut fault = self.fault.borrow_mut();
        let Some(due) = fault.as_ref().filter(|fault| fault.step == step && name.starts_with(fault.at.as_str())) else {
            return Ok(());
        };
        if due.after.get() > 0 {
            due.after.set(due.after.get() - 1);
            return Ok(());
        }
        let due = fault.take().unwrap();
        drop(fault);
        match due.then.into_inner() {
            Some(mut then) => {
                then();
                Ok(())
            }
            None => Err(format!("the store failed at {name}")),
        }
    }
}

impl Store for Faulty {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.read.borrow_mut().push(name.to_string());
        self.due("get", name)?;
        self.inner.get(name)
    }
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.due("update", name)?;
        self.inner.clone().put(name, bytes)
    }
    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.inner.clone().put_new(name, bytes)
    }
    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.inner.clone().append(name, bytes)
    }
    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        self.inner.read_at(name, offset, length)
    }
    fn size(&self, name: &str) -> Result<Option<u64>, String> {
        self.inner.size(name)
    }
    fn remove(&mut self, name: &str) -> Result<(), String> {
        self.due("remove", name)?;
        self.inner.clone().remove(name)
    }
    fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        self.due("update", name)?;
        self.inner.clone().update(name, change)
    }
}
