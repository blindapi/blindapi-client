//! Asking a person at the terminal for a secret the vault leaves out ([`Ask`]): for the command
//! and for a package whose calls run in Rust. (What each key does is [`crate::typing`]'s, for a
//! package too that has the terminal in its own hands.)
//!
//! **Not in use yet**: no build for users asks anybody (`Vault::asking` of the page's crate).
//!
//! The question goes to the terminal itself and not to standard error, and what is typed is read
//! from there, whatever the program's own input and output are. A dot stands for each character.
//! The terminal shows nothing itself meanwhile and turns no key into a signal: Ctrl-C ends the
//! asking like any other end of it, with the terminal's settings put back first. (Only a program
//! that is killed outright leaves them, which `stty sane` mends.)
//!
//! One question stands at a terminal at a time, whoever asks: another client of this program, or
//! another program that uses this library ([`Turn`]). The next one waits. Each puts back the settings
//! that it found, and with two at once the first to end would have the terminal show what is typed
//! for the second.
//!
//! What is typed is in one buffer of a fixed size, which is never moved, is kept out of swap where
//! the system allows it, and is overwritten when it is let go: here, in the vault once it was
//! handed in ([`Task::hand_in`]), and wherever [`Task::typed`] gives it out. It is written
//! nowhere: not to the display or a log, not to the folder, and no error says it.
//!
//! What this cannot do: the text goes to whatever types it into the browser. A program in Python
//! or Node has a copy in a string of its language, the browser's driver has some, and so has the
//! browser. None of them can be wiped from here.
//!
//! [`Task::hand_in`]: crate::Task::hand_in
//! [`Task::typed`]: crate::Task::typed

use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use zeroize::Zeroizing;

use crate::live::Terminal;
use crate::task::Ask;
use crate::typing::{Key, NotGiven, Typing, ROOM};
use self::system::{keep_in_memory, Tty};

/// Whether there is somebody to ask: a terminal, with this program's standard input at it. (A
/// program that is fed by another has nobody who expects a question.)
pub fn somebody() -> bool {
    std::io::IsTerminal::is_terminal(&std::io::stdin()) && Tty::open().is_some()
}

/// One question's turn at the terminal: in this program, and among the programs that were started at
/// the same one. Another program's is known where the system can lock a terminal; there is no turn
/// to take at one that cannot.
struct Turn {
    _here: MutexGuard<'static, ()>,
    _elsewhere: Option<system::Lock>,
}

impl Turn {
    /// Waits for it. `None` where `stop` said to give up before.
    fn wait(mut stop: impl FnMut() -> bool) -> Option<Turn> {
        static HERE: Mutex<()> = Mutex::new(());
        loop {
            if stop() {
                return None;
            }
            let here = match HERE.try_lock() {
                Ok(here) => Some(here),
                // (Whoever fell over in the middle of a question put the settings back.)
                Err(TryLockError::Poisoned(here)) => Some(here.into_inner()),
                Err(TryLockError::WouldBlock) => None,
            };
            if let Some(_here) = here {
                match system::Lock::take() {
                    Ok(_elsewhere) => return Some(Turn { _here, _elsewhere }),
                    Err(system::Taken) => {}
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Ask for the secret and read it, masked. `stop` is asked every tenth of a second whether to
/// give up (a package's own check for a signal, or for a task that was called off), also while
/// another question stands at the terminal and this one waits for it.
/// `terminal` is the display to take off the screen while the question stands, where there is one.
pub fn at_the_terminal(ask: &Ask, terminal: Option<&Terminal>, mut stop: impl FnMut() -> bool) -> Result<Zeroizing<String>, NotGiven> {
    let mut tty = Tty::open().ok_or(NotGiven::Nobody)?;
    // (Let go of last, once the settings are back.)
    let _turn = Turn::wait(&mut stop).ok_or(NotGiven::Stopped)?;
    let _still = terminal.map(Terminal::pause);
    let masked = tty.masked().ok_or(NotGiven::Nobody)?;
    // (The key's name and the site's are the caller's own, and the host is the page's.)
    let words: String = ask.words().chars().filter(|c| !c.is_control()).collect();
    masked.write(&format!("  {words}\r\n  "));
    let mut typing = Typing::new();
    keep_in_memory(typing.place(), ROOM);
    let ended = loop {
        if stop() {
            masked.write("\r\n");
            break Err(NotGiven::Stopped);
        }
        let Some(byte) = masked.read() else { continue };
        let byte = match byte {
            Ok(byte) => byte,
            // The terminal is gone.
            Err(()) => break Err(NotGiven::Interrupted),
        };
        let key = typing.key(byte);
        masked.write(&key.shows());
        if let Key::End(ended) = key {
            break ended;
        }
    };
    ended.and_then(|()| typing.text().ok_or(NotGiven::Declined)).inspect(|text| keep_in_memory(text.as_bytes(), ROOM))
}

#[cfg(unix)]
mod system {
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;

    /// How long one look for a key lasts, in microseconds.
    const LOOK: libc::suseconds_t = 100_000;

    /// The terminal this program was started at.
    pub struct Tty(File);

    /// Another program has it.
    pub struct Taken;

    /// The terminal locked for a question, until this is dropped or the program is gone.
    pub struct Lock(#[allow(dead_code)] File);

    impl Lock {
        /// `None` where this terminal cannot be locked. (By its own name: `/dev/tty` is one and the
        /// same for the programs of every terminal.)
        pub fn take() -> Result<Option<Lock>, Taken> {
            let mut name = [0 as libc::c_char; 1024];
            if unsafe { libc::ttyname_r(0, name.as_mut_ptr(), name.len()) } != 0 {
                return Ok(None);
            }
            let name = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) };
            let path = std::path::Path::new(std::ffi::OsStr::from_bytes(name.to_bytes()));
            let Ok(file) = File::options().read(true).custom_flags(libc::O_NOCTTY).open(path) else {
                return Ok(None);
            };
            match unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } {
                0 => Ok(Some(Lock(file))),
                _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock => Err(Taken),
                _ => Ok(None),
            }
        }
    }

    /// The same, showing nothing by itself and turning no key into a signal, until this is dropped.
    pub struct Masked<'a> {
        tty: &'a File,
        before: libc::termios,
    }

    impl Tty {
        pub fn open() -> Option<Tty> {
            File::options().read(true).write(true).open("/dev/tty").ok().map(Tty)
        }

        pub fn masked(&mut self) -> Option<Masked<'_>> {
            let mut before = std::mem::MaybeUninit::<libc::termios>::uninit();
            // Fills in the settings, all of them or none.
            if unsafe { libc::tcgetattr(self.0.as_raw_fd(), before.as_mut_ptr()) } != 0 {
                return None;
            }
            let before = unsafe { before.assume_init() };
            let mut masked = before;
            masked.c_lflag &= !(libc::ECHO | libc::ECHONL | libc::ICANON | libc::ISIG | libc::IEXTEN);
            (masked.c_cc[libc::VMIN], masked.c_cc[libc::VTIME]) = (0, 0);
            // (What was typed before the question is no answer to it.)
            let set = unsafe { libc::tcsetattr(self.0.as_raw_fd(), libc::TCSAFLUSH, &masked) } == 0;
            set.then(|| Masked { tty: &self.0, before })
        }
    }

    impl Masked<'_> {
        pub fn write(&self, words: &str) {
            let mut tty = self.tty;
            // A terminal that has gone away is found at the next read.
            let _ = tty.write_all(words.as_bytes()).and_then(|()| tty.flush());
        }

        /// The next byte, `None` where there is none for a tenth of a second, and an error where
        /// there will be none.
        pub fn read(&self) -> Option<Result<u8, ()>> {
            // (By `select`: `poll` knows nothing of `/dev/tty` on macOS.)
            let terminal = self.tty.as_raw_fd();
            if terminal as usize >= libc::FD_SETSIZE {
                return Some(Err(()));
            }
            let mut wait = libc::timeval { tv_sec: 0, tv_usec: LOOK };
            let there = unsafe {
                let mut look = std::mem::zeroed::<libc::fd_set>();
                libc::FD_SET(terminal, &mut look);
                libc::select(terminal + 1, &mut look, std::ptr::null_mut(), std::ptr::null_mut(), &mut wait)
            };
            // (Interrupted by a signal is as good as nothing yet.)
            if there <= 0 {
                return None;
            }
            let mut byte = [0];
            let mut tty = self.tty;
            match tty.read(&mut byte) {
                Ok(1) => Some(Ok(std::mem::take(&mut byte[0]))),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => None,
                // There was something to read, and it is the end.
                _ => Some(Err(())),
            }
        }
    }

    impl Drop for Masked<'_> {
        fn drop(&mut self) {
            unsafe { libc::tcsetattr(self.tty.as_raw_fd(), libc::TCSAFLUSH, &self.before) };
        }
    }

    /// Asks the system not to write this memory to a disk. Where it does not, the memory is
    /// wiped all the same.
    pub fn keep_in_memory(bytes: &[u8], room: usize) {
        unsafe { libc::mlock(bytes.as_ptr().cast(), room) };
    }
}

/// Elsewhere there is no asking yet: a package asks in its own way and hands in what it got.
#[cfg(not(unix))]
mod system {
    pub struct Tty;
    pub struct Masked;
    pub struct Taken;
    pub struct Lock;

    impl Lock {
        pub fn take() -> Result<Option<Lock>, Taken> {
            Ok(None)
        }
    }

    impl Tty {
        pub fn open() -> Option<Tty> {
            None
        }

        pub fn masked(&mut self) -> Option<Masked> {
            None
        }
    }

    impl Masked {
        pub fn write(&self, _: &str) {}

        pub fn read(&self) -> Option<Result<u8, ()>> {
            Some(Err(()))
        }
    }

    pub fn keep_in_memory(_: &[u8], _: usize) {}
}
