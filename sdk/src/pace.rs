//! The pace of a task in a shape ([`crate::shape`]) on a computer: a clock that the caller's
//! own steps and a thread beside them share, and that thread.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::api::Session;
use crate::blocking::Device;
use crate::error::Error;
use crate::shape::{Pace, Shape};
use crate::store::Store;
use crate::transport::Transport;

#[derive(Default)]
struct Moment {
    /// When the next page may go; `None` before the first.
    next: Option<Instant>,
    /// A page is on its way.
    busy: bool,
    /// The task's own pages waiting for a turn: they go before padding.
    waiting: u32,
    /// The task has begun: padding follows its first page and never leads.
    begun: bool,
}

/// The clock of one task's pages. Clones are one clock.
#[derive(Clone)]
pub struct Clock {
    every: Duration,
    moment: Arc<(Mutex<Moment>, Condvar)>,
}

impl Clock {
    pub fn new(shape: Shape) -> Clock {
        Clock { every: Duration::from_secs(shape.every.into()), moment: Arc::default() }
    }

    fn moment(&self) -> MutexGuard<'_, Moment> {
        self.moment.0.lock().unwrap_or_else(|broken| broken.into_inner())
    }

    fn wait(&self, real: bool) -> bool {
        let mut moment = self.moment();
        moment.waiting += u32::from(real);
        loop {
            let now = Instant::now();
            let held = moment.busy || (!real && !moment.begun);
            let left = moment.next.map_or(Duration::ZERO, |next| next.saturating_duration_since(now));
            if !held && left.is_zero() {
                if !real && moment.waiting > 0 {
                    return false;
                }
                moment.waiting -= u32::from(real);
                moment.busy = true;
                moment.begun = true;
                return true;
            }
            let changed = &self.moment.1;
            moment = match held {
                true => changed.wait(moment).unwrap_or_else(|broken| broken.into_inner()),
                false => changed.wait_timeout(moment, left).unwrap_or_else(|broken| broken.into_inner()).0,
            };
        }
    }

    /// Padding may go though no page of the task's own has: for paying what an earlier run
    /// left, and once a task has ended.
    fn begin(&self) {
        self.moment().begun = true;
        self.moment.1.notify_all();
    }
}

impl Pace for Clock {
    async fn turn(&mut self, real: bool) -> bool {
        self.wait(real)
    }

    fn over(&mut self) {
        let mut moment = self.moment();
        moment.busy = false;
        moment.begun = true;
        moment.next = Some(Instant::now() + self.every);
        drop(moment);
        self.moment.1.notify_all();
    }
}

impl<T: Transport, S: Store> Device<T, S> {
    /// Send every padding page this device owes, at the pace, and return when none is left.
    /// A task's result does not wait for it: run it beside whatever comes next, or let a
    /// [`Keeper`] do it.
    pub fn pay(&mut self, session: &Session, shape: Shape) -> Result<(), Error> {
        // (A device that is not set up owes nothing, and the call that needs it says so. What can't be read
        // is the error, and never taken for nothing owed.)
        match crate::blocking::finished(self.core().padding_owed()) {
            Ok(0) | Err(Error::NotSetUp(_)) => return Ok(()),
            Ok(_) => {}
            Err(other) => return Err(other),
        }
        let mut clock = Clock::new(shape);
        clock.begin();
        while crate::blocking::finished(self.core().pad(session, &mut clock))? {}
        Ok(())
    }
}

/// A thread that keeps a task to its shape: it sends a padding page whenever the pace's
/// moment comes and the caller has none ready, and after the task's end the ones that are
/// left. It works with a device object of its own over the same store.
///
/// Letting go of it does not stop it. A program that ends before it has finished leaves what
/// is owed in the store, where the next one finds it; [`Keeper::finish`] waits for the end.
pub struct Keeper(std::thread::JoinHandle<Result<(), Error>>);

impl Keeper {
    /// `beside` is a device over the same store as the one the task runs on, signed in and
    /// for the same model; `clock` is the task's ([`crate::Task::clock`]).
    pub fn beside<T, S>(mut beside: Device<T, S>, session: Session, clock: Clock) -> Keeper
    where
        T: Transport + Send + 'static,
        S: Store + Send + 'static,
    {
        Keeper(std::thread::spawn(move || {
            let mut clock = clock;
            // Before the task's first page nothing is owed yet.
            if !clock.first_page() {
                return Ok(());
            }
            let mut failed = None;
            loop {
                match crate::blocking::finished(beside.core().pad(&session, &mut clock)) {
                    Ok(true) => {}
                    Ok(false) => return failed.map_or(Ok(()), Err),
                    // The slot is used; the ones after it still go.
                    Err(error) if failed.as_ref() != Some(&error) => failed = Some(error),
                    Err(error) => return Err(error),
                }
            }
        }))
    }

    /// Wait until the task's whole shape has been sent.
    pub fn finish(self) -> Result<(), Error> {
        self.0.join().unwrap_or_else(|_| Err(Error::Unusable("the thread that keeps a task's shape stopped".into())))
    }
}

impl Clock {
    /// Wait until the task has begun to send. `false` for one that never will: it was let go
    /// of, and this is the last that holds its clock.
    fn first_page(&self) -> bool {
        let mut moment = self.moment();
        while !moment.begun {
            if Arc::strong_count(&self.moment) == 1 {
                return false;
            }
            moment = self.moment.1.wait_timeout(moment, Duration::from_millis(500)).unwrap_or_else(|broken| broken.into_inner()).0;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of the task's own and a padding page that wait for one moment: it is the task's.
    #[test]
    fn padding_leaves_a_moment_to_the_tasks_own_page() {
        let clock = Clock::new(Shape { every: 0, ..Shape::default() });
        clock.begin();
        clock.moment().waiting = 1;
        assert!(!clock.wait(false), "padding stands back");
        assert!(!clock.moment().busy);
        clock.moment().waiting = 0;
        assert!(clock.wait(false), "and goes where nobody waits");
        assert!(clock.moment().busy);
    }
}
