//! The display ([`crate::shown`]) on standard error, ten times a second, while a call of the
//! library's is running: for the command and for a package whose calls run in Rust. (A package
//! that cannot, as one in WebAssembly, asks [`Shown::draw`] for the same frames itself.)
//!
//! [`Terminal::begin`] is called before the first thing a caller waits for, and what it gives
//! back is dropped when their call returns; from then on the thread draws nothing and the last frame
//! has taken what was running off the screen. Calls inside calls and calls of several threads
//! are one stretch, from the first that begins to the last that ends.
//!
//! The cursor is on between frames and the terminal is in no mode of its own, so there is
//! nothing to put right when a program is stopped: the last frame stays where it is and the
//! prompt comes after it.

use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::shown::{by_itself, for_the_program, in_color, Shown};

const EVERY: Duration = Duration::from_millis(100);
/// A call that is over sooner shows nothing.
const FIRST: Duration = Duration::from_millis(300);
/// Of a terminal that does not say how wide it is.
const COLUMNS: usize = 80;

/// The terminal at standard error, and what it shows. Clones are the same.
#[derive(Clone)]
pub struct Terminal {
    shown: Shown,
    since: Instant,
    running: Arc<Mutex<Running>>,
    /// How many others are writing at the terminal ([`Terminal::pause`]).
    paused: Arc<AtomicUsize>,
    /// Which thread it is that draws: every one before is over.
    drawing: Arc<AtomicU64>,
}

#[derive(Default)]
struct Running {
    calls: usize,
    /// What tells the thread that draws to stop: that this is dropped.
    drawing: Option<Sender<()>>,
}

/// A call that is running: the display is drawn until this is dropped.
pub struct Live(Terminal);

/// The terminal is somebody else's until this is dropped: nothing is drawn.
pub struct Paused(Terminal);

impl Drop for Paused {
    fn drop(&mut self) {
        self.0.paused.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Terminal {
    /// The display, where one shows by itself ([`by_itself`]).
    pub fn by_itself() -> Option<Terminal> {
        let variable = |name: &str| std::env::var(name).ok();
        by_itself(std::io::stderr().is_terminal(), variable).then(Terminal::new)
    }

    /// The `blindapi` program's display, where it shows one ([`for_the_program`]).
    pub fn for_the_program() -> Option<Terminal> {
        let variable = |name: &str| std::env::var(name).ok();
        for_the_program(std::io::stderr().is_terminal(), variable).then(Terminal::new)
    }

    /// The display whether or not one would show by itself, for a caller who asked for it.
    pub fn new() -> Terminal {
        let color = in_color(|name| std::env::var(name).ok());
        Terminal { shown: Shown::new(color), since: Instant::now(), running: Arc::default(), paused: Arc::default(), drawing: Arc::default() }
    }

    /// What to give the devices whose work it shows ([`crate::Core::show_on`]).
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    pub fn begin(&self) -> Live {
        let mut running = self.running();
        running.calls += 1;
        if running.drawing.is_none() {
            let (stop, stopped) = channel::<()>();
            let terminal = self.clone();
            let own = self.drawing.fetch_add(1, Ordering::SeqCst) + 1;
            let drawing = std::thread::Builder::new().name("blindapi-display".into()).spawn(move || {
                let mut wait = FIRST;
                while stopped.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
                    terminal.write(Some(own));
                    wait = EVERY;
                }
            });
            // (Without a thread there is no display, and the call goes on without one.)
            running.drawing = drawing.ok().map(|_| stop);
        }
        drop(running);
        Live(self.clone())
    }

    fn running(&self) -> std::sync::MutexGuard<'_, Running> {
        self.running.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Take what is running off the screen now, for a program about to write something of its
    /// own while its call goes on. What is still running is drawn again under it.
    pub fn settle(&self) {
        self.write(None);
    }

    /// The same, and nothing is drawn until what this gives back is dropped: for a question that
    /// a person answers at the terminal ([`crate::ask`]).
    pub fn pause(&self) -> Paused {
        // No frame begins from here on, and one that is being written is taken off after it.
        self.paused.fetch_add(1, Ordering::SeqCst);
        self.write(None);
        Paused(self.clone())
    }

    /// The last frame of a stretch of calls, `over` when nothing has begun since.
    fn write_last(&self, over: u64) {
        let mut stderr = std::io::stderr().lock();
        let frame = self.shown.leave(self.since.elapsed().as_secs_f64(), columns());
        if self.drawing.load(Ordering::SeqCst) == over {
            self.shown.over();
        }
        let _ = stderr.write_all(frame.as_bytes()).and_then(|()| stderr.flush());
    }

    /// A frame, by the thread `drawing`; or what is running taken off the screen, by any.
    fn write(&self, drawing: Option<u64>) {
        // Held from before the frame is made, so that frames are written in the order they
        // were made in.
        let mut stderr = std::io::stderr().lock();
        if drawing.is_some_and(|own| own != self.drawing.load(Ordering::SeqCst) || self.paused.load(Ordering::SeqCst) > 0) {
            return;
        }
        let (now, columns) = (self.since.elapsed().as_secs_f64(), columns());
        let frame = match drawing {
            None => self.shown.leave(now, columns),
            Some(_) => self.shown.draw(now, columns),
        };
        if !frame.is_empty() {
            // A terminal that has gone away is no reason for the work to stop.
            let _ = stderr.write_all(frame.as_bytes()).and_then(|()| stderr.flush());
        }
    }
}

impl Default for Terminal {
    fn default() -> Terminal {
        Terminal::new()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let mut running = self.0.running();
        running.calls -= 1;
        if running.calls > 0 {
            return;
        }
        // The thread draws nothing more from here on. It is not waited for: it may itself wait for
        // standard error, which whoever ends the call may have in hand.
        let Some(stop) = running.drawing.take() else { return };
        let over = self.0.drawing.fetch_add(1, Ordering::SeqCst) + 1;
        drop(stop);
        // Nor is anything held while the last frame waits for it: whoever has it in hand may be about
        // to begin a call. What that one shows is then left as it is.
        drop(running);
        self.0.write_last(over);
    }
}

/// How wide the terminal at standard error is now.
#[cfg(unix)]
fn columns() -> usize {
    let mut size = libc::winsize { ws_row: 0, ws_col: 0, ws_xpixel: 0, ws_ypixel: 0 };
    // Fills in the size it is given and touches nothing else.
    let asked = unsafe { libc::ioctl(libc::STDERR_FILENO, libc::TIOCGWINSZ, &mut size) };
    match (asked, size.ws_col) {
        (0, columns) if columns > 0 => columns as usize,
        _ => COLUMNS,
    }
}

#[cfg(not(unix))]
fn columns() -> usize {
    COLUMNS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call that ends while its own thread has standard error in hand, with the display's thread
    /// waiting for it: neither waits for the other. (It used to be waited for, and both stood.)
    #[test]
    fn a_call_ends_with_standard_error_in_hand() {
        let (done, ended) = channel();
        std::thread::spawn(move || {
            let terminal = Terminal::new();
            for _ in 0..2 {
                let in_hand = std::io::stderr().lock();
                let live = terminal.begin();
                std::thread::sleep(FIRST + EVERY * 2);
                drop(live);
                drop(in_hand);
            }
            done.send(()).unwrap();
        });
        assert_eq!(ended.recv_timeout(Duration::from_secs(10)), Ok(()));
    }

    /// The last call of one thread ends while another has standard error in hand and begins one:
    /// that one is not kept waiting for what it holds itself.
    #[test]
    fn a_call_begins_with_standard_error_in_hand_while_another_ends() {
        let (done, ended) = channel();
        std::thread::spawn(move || {
            let terminal = Terminal::new();
            let live = terminal.begin();
            let in_hand = std::io::stderr().lock();
            let other = std::thread::spawn(move || drop(live));
            std::thread::sleep(Duration::from_millis(200));
            let next = terminal.begin();
            drop(in_hand);
            other.join().unwrap();
            assert_eq!(terminal.running().calls, 1);
            assert!(terminal.running().drawing.is_some());
            drop(next);
            assert!(terminal.running().drawing.is_none());
            done.send(()).unwrap();
        });
        assert_eq!(ended.recv_timeout(Duration::from_secs(10)), Ok(()));
    }
}
