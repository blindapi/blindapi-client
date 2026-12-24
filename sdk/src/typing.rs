//! A secret typed at a terminal that shows nothing by itself and turns no key into a signal (raw
//! mode): what each byte does to it, and what is shown for it. There is no terminal in here, so
//! that every package asks alike: [`crate::ask`] has one of its own for programs whose calls run
//! in Rust, and a package that has the terminal in its own hands gives this its bytes.
//!
//! **Not in use yet**: no build for users asks anybody (`Vault::asking` of the page's crate).
//!
//! The secret is in one buffer of a fixed size, which is never moved and is overwritten when it is
//! let go. It goes from here to [`crate::Task::hand_in`], and is in no error and in no `Debug`.

use zeroize::Zeroizing;

/// The longest secret that can be typed, in bytes.
pub const ROOM: usize = 1024;

/// Why nothing was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotGiven {
    /// There is no terminal, or nobody at it.
    Nobody,
    /// Ctrl-C: the person ends the program.
    Interrupted,
    /// Ctrl-D, or nothing but Enter: the person does not give this.
    Declined,
    /// The caller's `stop` said so.
    Stopped,
}

impl std::fmt::Display for NotGiven {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NotGiven::Nobody => "there is no terminal to ask at",
            NotGiven::Interrupted => "interrupted",
            NotGiven::Declined => "nothing was given",
            NotGiven::Stopped => "the asking was stopped",
        })
    }
}

impl std::error::Error for NotGiven {}

/// What is typed, a byte of the terminal's at a time.
pub struct Typing {
    bytes: Zeroizing<Vec<u8>>,
    /// Inside a sequence that a key like an arrow sends, which is no text.
    escape: Escape,
}

#[derive(Clone, Copy, PartialEq)]
enum Escape {
    None,
    Begun,
    Inside,
}

/// What a byte did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// The typing goes on, and this is to be shown for it: a dot for a character, nothing for a
    /// byte that is only part of one or no text at all, a bell where there is no more room.
    More(&'static str),
    /// So many characters were taken back.
    Erased(usize),
    /// The typing is over: there is a secret ([`Typing::text`]), or why there is none.
    End(Result<(), NotGiven>),
}

impl Key {
    /// What to write to the terminal for it, at its own end of the line.
    pub fn shows(&self) -> String {
        match self {
            Key::More(shows) => shows.to_string(),
            Key::Erased(characters) => "\x08 \x08".repeat(*characters),
            Key::End(_) => "\r\n".to_string(),
        }
    }
}

impl std::fmt::Debug for Typing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Typing")
    }
}

impl Default for Typing {
    fn default() -> Typing {
        Typing::new()
    }
}

impl Typing {
    pub fn new() -> Typing {
        // (At its whole size from the start: a buffer that grows leaves copies behind.)
        Typing { bytes: Zeroizing::new(Vec::with_capacity(ROOM)), escape: Escape::None }
    }

    /// The last character taken back, however many bytes it has. Whether there was one.
    fn back(&mut self) -> bool {
        while let Some(byte) = self.bytes.pop() {
            if byte & 0xc0 != 0x80 {
                return true;
            }
        }
        false
    }

    /// Where it is held, for a program that can ask its system to keep it out of swap: the first
    /// of [`ROOM`] bytes, however much is typed.
    pub fn place(&self) -> &[u8] {
        &self.bytes
    }

    /// What was typed, or nothing where it is no text. Nothing is left here.
    pub fn text(self) -> Option<Zeroizing<String>> {
        let text = std::str::from_utf8(&self.bytes).ok()?;
        let mut whole = Zeroizing::new(String::with_capacity(ROOM));
        whole.push_str(text);
        Some(whole)
    }

    /// The next byte from the terminal.
    pub fn key(&mut self, byte: u8) -> Key {
        // A key's sequence has none of these in it: one that never came to its end is over, and the
        // way out of the question is never swallowed by it.
        if byte < 0x20 && byte != 0x1b {
            self.escape = Escape::None;
        }
        match (self.escape, byte) {
            (Escape::Begun, b'[' | b'O') => {
                self.escape = Escape::Inside;
                return Key::More("");
            }
            (Escape::Inside, 0x40..=0x7e) | (Escape::Begun, _) => {
                self.escape = Escape::None;
                return Key::More("");
            }
            (Escape::Inside, _) => return Key::More(""),
            (Escape::None, _) => {}
        }
        match byte {
            b'\r' | b'\n' if self.bytes.is_empty() => Key::End(Err(NotGiven::Declined)),
            b'\r' | b'\n' => Key::End(Ok(())),
            0x03 => Key::End(Err(NotGiven::Interrupted)),
            0x04 if self.bytes.is_empty() => Key::End(Err(NotGiven::Declined)),
            0x7f | 0x08 => Key::Erased(usize::from(self.back())),
            // Ctrl-U: all of it.
            0x15 => Key::Erased(std::iter::from_fn(|| self.back().then_some(())).count()),
            0x1b => {
                self.escape = Escape::Begun;
                Key::More("")
            }
            0x00..=0x1f => Key::More(""),
            _ if self.bytes.len() == ROOM => Key::More("\x07"),
            byte => {
                self.bytes.push(byte);
                Key::More(if byte & 0xc0 != 0x80 { "•" } else { "" })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is on the line after these keys, as dots, and what was typed.
    fn typed(keys: &[u8]) -> (String, Result<String, NotGiven>) {
        let (mut typing, mut dots) = (Typing::new(), 0);
        for key in keys {
            match typing.key(*key) {
                Key::More(shows) => dots += shows.matches('•').count(),
                Key::Erased(characters) => dots -= characters,
                Key::End(ended) => return ("•".repeat(dots), ended.map(|()| typing.text().unwrap().to_string())),
            }
        }
        panic!("no end")
    }

    #[test]
    fn each_key_does_what_it_does_at_a_password() {
        assert_eq!(typed(b"R7#kq2!\r"), ("•••••••".into(), Ok("R7#kq2!".into())));
        // Characters of several bytes are one dot, and go with one backspace.
        assert_eq!(typed("aü€😀\x7f\x7fb\n".as_bytes()), ("•••".into(), Ok("aüb".into())));
        assert_eq!(typed(b"wrong\x15right\x08\x08\x08\x08\x08\x08\x7fok\r"), ("••".into(), Ok("ok".into())));
        // Arrows and function keys are no text.
        assert_eq!(typed(b"a\x1b[Db\x1bOPc\x1b[1;5Cd\t\r"), ("••••".into(), Ok("abcd".into())));
        assert_eq!(typed(b"abc\x03"), ("•••".into(), Err(NotGiven::Interrupted)));
        // Nor does one that never ends keep anybody from leaving, or from going on.
        for begun in ["\x1b", "\x1b[", "\x1b[1;", "\x1bO", "\x1b\x1b"] {
            assert_eq!(typed(format!("ab{begun}\x03").as_bytes()).1, Err(NotGiven::Interrupted), "{begun:?}");
            assert_eq!(typed(format!("ab{begun}\r").as_bytes()).1, Ok("ab".into()), "{begun:?}");
            assert_eq!(typed(format!("{begun}\x04").as_bytes()).1, Err(NotGiven::Declined), "{begun:?}");
        }
        // Ctrl-D ends it where nothing is typed, and is nothing after that.
        assert_eq!((typed(b"\x04").1, typed(b"\r").1, typed(b"a\x04\r").1), (Err(NotGiven::Declined), Err(NotGiven::Declined), Ok("a".into())));
    }

    /// The buffer never moves, so there is no copy of it that nobody wipes.
    #[test]
    fn a_long_secret_stays_in_one_place() {
        let mut typing = Typing::new();
        let place = typing.bytes.as_ptr();
        for _ in 0..ROOM {
            assert!(matches!(typing.key(b'x'), Key::More("•")));
        }
        // More than there is room for is told and not taken.
        assert!(matches!(typing.key(b'x'), Key::More("\x07")));
        assert!(typing.bytes.as_ptr() == place && typing.bytes.len() == ROOM && typing.bytes.capacity() == ROOM);
        assert_eq!(typing.text().unwrap().capacity(), ROOM);
    }
}
