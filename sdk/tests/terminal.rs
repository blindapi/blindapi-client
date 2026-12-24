//! The display at a real terminal: a program that uses the library, run in a pseudo-terminal
//! of this test's, and what is on the screen when it is over, or when somebody presses Ctrl-C.
//! And the same program with its standard error in a file, where nothing is drawn.
//!
//! The program is this test's own binary, started again with `$BLINDAPI_TEST_AS` set: it has a
//! service in memory that takes its time.

#![cfg(unix)]

mod support;

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use blindapi::live::Terminal;
use blindapi::store::Memory;
use blindapi::transport::{Request, Response, Transport};
use support::fake::{self, Fake};
use support::screen::Screen;
use support::texts;

const AS: &str = "BLINDAPI_TEST_AS";

/// A service whose sessions are slow to start.
struct Slow<'a>(&'a Fake);

impl Transport for Slow<'_> {
    fn send(&self, request: Request) -> Result<Response, String> {
        if request.url.contains("/sessions/") || request.url.contains("/pages/") {
            std::thread::sleep(Duration::from_millis(600));
        }
        // (Slower still, for somebody who wants to look at it: seconds for each request.)
        if let Some(seconds) = std::env::var("BLINDAPI_TEST_SLOW").ok().and_then(|seconds| seconds.parse().ok()) {
            std::thread::sleep(Duration::from_secs_f64(seconds));
        }
        self.0.send(request)
    }
}

/// The program: one request of a new device, and its result printed.
fn a_program() {
    if std::env::var_os("BLINDAPI_TEST_SLOW").is_some() {
        // (Without the test harness's words, for a look at the display alone.)
        print!("\x1b[H\x1b[2J");
        let _ = std::io::stdout().flush();
    }
    let bench = texts::Bench::new();
    let mut memory = Memory::new();
    let terminal = Terminal::by_itself();
    let live = terminal.as_ref().map(Terminal::begin);
    let mut device = blindapi::Device::new(fake::BASE, Slow(&bench.fake), &mut memory).unwrap().for_model("tacet");
    device.show_on(terminal.as_ref().map(|terminal| terminal.shown().clone()));
    device.sign(blindapi::Token::new(fake::TOKEN));
    device.set_up(|_| {}).unwrap();
    bench.give_answerer(device.store());
    let session = device.session(|_| {}).unwrap();
    let text = support::text(bench.texts.iter().find(|text| text["windows"].as_array().unwrap().len() == 1).unwrap(), "text");
    let found = device.text(&session, text, |_| {}).unwrap();
    drop(live);
    println!("RESULT {} found", found.spans.len());
    let _ = std::io::stdout().flush();
    // (Past the test harness's own words, which are no part of the program.)
    std::process::exit(0);
}

/// This binary again as the program, at a terminal of `columns`. `press` is what a person presses,
/// each once its words are on the screen after the ones before. The screen at the end, and all that
/// was written.
fn at_a_terminal(columns: u16, set: &[(&str, &str)], press: &[(&str, &[u8])]) -> (Screen, String, bool) {
    let (mut master, mut slave) = (0, 0);
    let mut size = libc::winsize { ws_row: 30, ws_col: columns, ws_xpixel: 0, ws_ypixel: 0 };
    // Two descriptors that nobody else has.
    let opened = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) };
    assert_eq!(opened, 0, "{}", std::io::Error::last_os_error());
    let (mut master, slave) = unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) };
    let modes = |file: &File| {
        let mut modes = std::mem::MaybeUninit::<libc::termios>::zeroed();
        assert_eq!(unsafe { libc::tcgetattr(file.as_raw_fd(), modes.as_mut_ptr()) }, 0);
        let modes = unsafe { modes.assume_init() };
        (modes.c_lflag, modes.c_iflag, modes.c_oflag)
    };
    // (Asked on this side: the other one goes with the program on some systems.)
    let before = modes(&master);
    let end = || Stdio::from(slave.try_clone().unwrap());
    let mut program = Command::new(std::env::current_exe().unwrap());
    program.args(["the_program_itself", "--exact", "--nocapture", "--test-threads=1"]).env(AS, "1").env("TERM", "xterm-256color");
    for unset in ["CI", "NO_COLOR"] {
        program.env_remove(unset);
    }
    // (The display is there only where it is asked for: `set` may say otherwise.)
    program.env("BLINDAPI_PROGRESS", "1").envs(set.iter().copied()).stdin(end()).stdout(end()).stderr(end());
    // The terminal is the program's own, so that Ctrl-C reaches it.
    unsafe {
        program.pre_exec(|| {
            // (A program begun in the background takes no notice of it.)
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = program.spawn().unwrap();
    let mut written = Vec::new();
    let (mut press, mut seen) = (press.iter(), 0);
    let mut next = press.next();
    let mut some = [0; 4096];
    let ended = loop {
        // Read what there is, a moment at a time. (Where the system takes the terminal away with
        // the program whose it was, there is nothing to read for good.)
        let mut waits = libc::pollfd { fd: master.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let there = unsafe { libc::poll(&mut waits, 1, 50) } > 0;
        let read = if there && waits.revents & libc::POLLIN != 0 { master.read(&mut some).unwrap_or(0) } else { 0 };
        written.extend_from_slice(&some[..read]);
        if read == 0 {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if there {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        if let Some((at, keys)) = next {
            if let Some(found) = written[seen..].windows(at.len()).position(|there| there == at.as_bytes()) {
                seen += found + at.len();
                master.write_all(keys).unwrap();
                next = press.next();
            }
        }
    };
    assert_eq!(modes(&master), before, "the terminal's modes are as they were");
    let written = String::from_utf8(written).unwrap();
    // What the test harness says first is no part of it.
    let written = written.split_once("running 1 test\r\n").map_or(written.clone(), |(_, rest)| rest.trim_start_matches("test the_program_itself ... ").to_string());
    let mut screen = Screen::new(columns.into());
    screen.write(&written.replace("^C", ""));
    (screen, written, ended.success())
}

/// Another program: it asks for a password while its display is running, and says how that ended.
/// `$BLINDAPI_TEST_STOP` has it give up by itself after a moment, as for a signal of its own.
fn a_program_that_asks() {
    use blindapi::ask::{at_the_terminal, somebody};
    let terminal = Terminal::new();
    let live = terminal.begin();
    terminal.shown().say("before the question");
    let ask = blindapi::Ask { call: "1.0".into(), key: "login.acme.password".into(), site: Some("acme".into()), host: "www.acme.example".into() };
    std::thread::sleep(Duration::from_millis(500));
    let began = std::time::Instant::now();
    let stops = std::env::var_os("BLINDAPI_TEST_STOP").is_some();
    let given = at_the_terminal(&ask, Some(&terminal), || stops && began.elapsed().as_millis() > 400);
    terminal.shown().say("after the question");
    std::thread::sleep(Duration::from_millis(300));
    drop(live);
    let ended = match given {
        Ok(text) => format!("{} bytes that add up to {}", text.len(), text.bytes().map(u32::from).sum::<u32>()),
        Err(why) => format!("{why:?}"),
    };
    println!("RESULT {} {ended}", somebody());
    let _ = std::io::stdout().flush();
    std::process::exit(0);
}

/// A program that asks for two passwords at once, the second a moment after the first: on threads of
/// its own, or with `$BLINDAPI_TEST_OTHER` in another program that it starts. With
/// `$BLINDAPI_TEST_STOP` the question of that number gives up after a moment.
fn a_program_that_asks_twice() {
    use blindapi::ask::at_the_terminal;
    let number = |name: &str| std::env::var(name).ok().and_then(|number| number.parse::<u32>().ok());
    let ask = |one: u32| {
        std::thread::sleep(Duration::from_millis(u64::from(one - 1) * 200));
        let ask = blindapi::Ask { call: "1.0".into(), key: "login.acme.password".into(), site: Some(format!("number {one}")), host: "www.acme.example".into() };
        let began = std::time::Instant::now();
        let given = at_the_terminal(&ask, None, || number("BLINDAPI_TEST_STOP") == Some(one) && began.elapsed().as_millis() > 600);
        if one == 2 && given == Err(blindapi::typing::NotGiven::Stopped) {
            println!("STOPPED");
        }
        format!("{one}: {}", given.map_or_else(|why| format!("{why:?}"), |text| format!("{} bytes", text.len())))
    };
    if let Some(one) = number("BLINDAPI_TEST_OTHER").filter(|one| *one > 0) {
        println!("RESULT {}", ask(one));
    } else if number("BLINDAPI_TEST_OTHER").is_some() {
        let start = |one: &str| Command::new(std::env::current_exe().unwrap()).args(["the_program_itself", "--exact", "--nocapture"]).env("BLINDAPI_TEST_OTHER", one).spawn().unwrap();
        for mut program in [start("1"), start("2")] {
            program.wait().unwrap();
        }
    } else {
        std::thread::scope(|scope| {
            let second = scope.spawn(|| ask(2));
            println!("RESULT {}\r\nRESULT {}", ask(1), second.join().unwrap());
        });
    }
    let _ = std::io::stdout().flush();
    std::process::exit(0);
}

#[test]
fn the_program_itself() {
    match std::env::var(AS).as_deref() {
        Ok("asks") => a_program_that_asks(),
        Ok("asks twice") => a_program_that_asks_twice(),
        Ok(_) => a_program(),
        Err(_) => {}
    }
}

#[test]
fn a_run_at_a_terminal_leaves_its_steps_and_the_result_and_nothing_else() {
    for columns in [80, 40] {
        let (screen, written, ok) = at_a_terminal(columns, &[], &[]);
        assert!(ok && !screen.cursor_hidden, "{written}");
        // It was seen on its way, in colour.
        assert!(written.contains("Starting a machine") && written.contains("\x1b[36;100m"), "{written}");
        let shows = screen.shows();
        let lines: Vec<&str> = shows.lines().map(str::trim_end).filter(|line| !line.is_empty()).collect();
        assert_eq!(lines.len(), 4, "{shows}");
        let long = columns == 80;
        for (line, said) in lines.iter().zip(["✓ Machine started, once per session", "✓ Session ready", "✓ Text read"]) {
            let said = if long { said } else { said.split(',').next().unwrap() };
            assert!(line.trim().starts_with(said) && line.ends_with('s') && line.chars().count() == usize::from(columns) - 2, "{line:?}");
        }
        assert!(lines[3].starts_with("RESULT ") && shows.contains("\n\nRESULT "), "{shows}");
    }
}

/// Nothing is drawn where it wasn't asked for, not even at a terminal, and not into a file where
/// it was.
#[test]
fn it_is_silent_elsewhere() {
    let mut program = Command::new(std::env::current_exe().unwrap());
    program.args(["the_program_itself", "--exact", "--nocapture"]).env(AS, "1").env("TERM", "xterm").env("BLINDAPI_PROGRESS", "1");
    let output = program.stdin(Stdio::null()).output().unwrap();
    assert!(output.status.success() && output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    for set in [("BLINDAPI_PROGRESS", ""), ("BLINDAPI_PROGRESS", "0")] {
        let (screen, written, ok) = at_a_terminal(80, &[set], &[]);
        assert!(ok && !written.contains('\x1b'), "{set:?}: {written}");
        assert!(screen.shows().trim().starts_with("RESULT "), "{set:?}: {}", screen.shows());
    }
}

/// Ctrl-C while it draws: the program is gone, the cursor is on and at the start of a line, and
/// the terminal is in the modes it was in.
#[test]
fn ctrl_c_leaves_the_terminal_in_order() {
    let (screen, written, ok) = at_a_terminal(80, &[], &[("Starting a machine", b"\x03")]);
    assert!(!ok && !written.contains("RESULT"), "{written}");
    assert!(!screen.cursor_hidden);
    assert_eq!(screen.at.1, 0, "{written:?}");
}

/// A password asked for at the terminal: a dot a character, the terminal's settings as they were
/// however it ends, nothing of it on the screen, and the display and the question one after the
/// other.
#[test]
fn a_password_is_asked_for_masked() {
    let asks = (AS, "asks");
    let typed: &[u8] = b"R7#kq2\x7f!9\r";
    let kept = b"R7#kq!9";
    let (screen, written, ok) = at_a_terminal(80, &[asks], &[("Password for acme", typed)]);
    assert!(ok && !screen.cursor_hidden, "{written}");
    let sum: u32 = kept.iter().map(|byte| u32::from(*byte)).sum();
    let shows = screen.shows();
    let lines: Vec<&str> = shows.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    assert_eq!(lines, ["before the question", "Password for acme, to be typed on www.acme.example", "•••••••", "after the question", &format!("RESULT true {} bytes that add up to {sum}", kept.len())], "{written:?}");
    assert!(!written.contains("R7") && !written.contains("kq"), "{written:?}");
    // Ctrl-C and Ctrl-D end the question and not the program, which puts its settings back
    // (`at_a_terminal` looks at them) and then does what it does at an interrupt.
    for (key, how) in [(&b"abc\x03"[..], "Interrupted"), (b"\x04", "Declined"), (b"\r", "Declined")] {
        let (screen, written, ok) = at_a_terminal(80, &[asks], &[("Password for acme", key)]);
        assert!(ok && screen.shows().contains(&format!("RESULT true {how}")), "{written:?}");
    }
    // The program's own reason to give up.
    let (screen, written, ok) = at_a_terminal(80, &[asks, ("BLINDAPI_TEST_STOP", "1")], &[]);
    assert!(ok && screen.shows().contains("RESULT true Stopped"), "{written:?}");
}

/// Two questions at once: one stands at a time, and nothing of what is typed for either is on the
/// screen, whichever gives up. (Two of one program's had the first to end show what was typed for the
/// second.) The terminal's settings are as they were (`at_a_terminal` looks at them).
#[test]
fn two_questions_at_once_take_turns() {
    let twice = (AS, "asks twice");
    let (first, second): (&[u8], &[u8]) = (b"tulip-one\r", b"orbit-second\r");
    for (programs, what, set, press, ends) in [
        (1, "both answered", vec![], vec![("number 1", first), ("number 2", second)], ["1: 9 bytes", "2: 12 bytes"]),
        (2, "both answered", vec![("BLINDAPI_TEST_OTHER", "0")], vec![("number", first), ("number", second)], ["1: ", "2: "]),
        (1, "the first gives up", vec![("BLINDAPI_TEST_STOP", "1")], vec![("number 2", second)], ["1: Stopped", "2: 12 bytes"]),
        (1, "the second gives up while it waits", vec![("BLINDAPI_TEST_STOP", "2")], vec![("number 1", &b"tulip"[..]), ("STOPPED", &b"\r"[..])], ["1: 5 bytes", "2: Stopped"]),
        (1, "Ctrl-C at the first", vec![], vec![("number 1", &b"tulip\x03"[..]), ("number 2", second)], ["1: Interrupted", "2: 12 bytes"]),
    ] {
        let mut set = set;
        set.push(twice);
        let (_, written, ok) = at_a_terminal(80, &set, &press);
        assert!(ok, "{programs} {what}: {written:?}");
        assert!(!written.contains("tulip") && !written.contains("orbit") && !written.contains("second"), "{programs} {what}: {written:?}");
        for end in ends {
            assert!(written.contains(&format!("RESULT {end}")), "{programs} {what}: {written:?}");
        }
        assert_eq!(written.matches("Password for number").count(), if what.starts_with("the second") { 1 } else { 2 }, "{programs} {what}: {written:?}");
    }
}

/// With nobody there it says so, and does not wait.
#[test]
fn nobody_is_asked_without_a_terminal() {
    let mut program = Command::new(std::env::current_exe().unwrap());
    program.args(["the_program_itself", "--exact", "--nocapture"]).env(AS, "asks").stdin(Stdio::null());
    // A program of its own, with no terminal to fall back on.
    unsafe {
        program.pre_exec(|| match libc::setsid() {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    let output = program.output().unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).contains("RESULT false Nobody"), "{output:?}");
}
