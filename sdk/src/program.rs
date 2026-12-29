//! `blindapi`: the library from a terminal, for trying it. The program is this module's
//! [`run`]; the binary `blindapi` calls it, and so can anything that carries the library (the
//! Python package's `blindapi` command does), so that its words, its files and its refusals
//! are written once. What follows this paragraph is the program's usage
//! (`usage.md`), which `blindapi --help` prints.
//!
#![doc = include_str!("usage.md")]

use std::collections::HashMap;
use std::path::PathBuf;

use crate::live::Terminal;
use crate::native::{Folder, Http};
use crate::page::rules::Group;
use crate::page::vault::Vault;
use crate::text::Units;
use zeroize::Zeroizing;
use crate::{
    AtTheirWord, Device, Error, Known, Label, Mend, RestOutcome, Session, SnapshotAlone, Step,
    Stop, Store, Task, Token, Work,
};
use crate::store::ACCOUNT;
use serde_json::{json, Value};

/// The session `step` left open, so that `end` can end it.
const SESSION: &str = "session.json";
/// The process this program left sending the rest of the keys, while it runs.
const REST_RUNNING: &str = "rest-running.json";
/// What that process says.
const REST_LOG: &str = "rest.log";

/// What the program says of its own (the library's lines are under `blindapi::setup`,
/// `blindapi::session`, `blindapi::request` and `blindapi::http`; [`crate::logs`]).
const PROGRAM: &str = "blindapi::program";

/// Every line this file writes to standard error is a log record of its own target, at
/// INFO, so that `--quiet` and `$BLINDAPI_LOG` govern it: the name shadows the standard
/// macro on purpose, and a line added later is governed too. An error that ends the
/// program is written with `std::eprintln!` and is always said.
macro_rules! eprintln {
    ($($words:tt)*) => { log::info!(target: PROGRAM, $($words)*) };
}

/// What the display says better, or what is nobody's business who looks at the screen (an
/// account, a folder): not said where there is one.
const DETAIL: &str = "blindapi::program::detail";
macro_rules! detail {
    ($($words:tt)*) => { log::info!(target: DETAIL, $($words)*) };
}

/// What the program was asked for, on standard output: under whatever the display has shown.
macro_rules! println {
    ($($words:tt)*) => {{
        if let Some(terminal) = TERMINAL.get().and_then(Option::as_ref) {
            terminal.settle();
        }
        std::println!($($words)*)
    }};
}

/// This run's display, for the two places that write beside it.
static TERMINAL: std::sync::OnceLock<Option<Terminal>> = std::sync::OnceLock::new();

/// The same at WARNING, which `--quiet` still says: what a person should not miss.
macro_rules! warning {
    ($($words:tt)*) => { log::warn!(target: PROGRAM, $($words)*) };
}

type Failure = Box<dyn std::error::Error>;
/// The device this program works with: requests over HTTP, its things in a folder.
type Here = Device<Http, Folder>;

struct Args {
    home: PathBuf,
    command: String,
    words: Vec<String>,
    options: HashMap<String, String>,
    /// The command that starts this program again ([`run`]).
    again: Vec<String>,
    /// What shows how the work goes, at a terminal.
    terminal: Option<Terminal>,
}

/// Send a text once more whose reply could not be used: for a person.
const BY_HAND: &str = "--again-by-hand";

/// What is said of a text that has no answer, the first time and every time after it: nothing
/// tells the one from the other.
const NO_ANSWER: &str = "no answer for this text. Asking again gives the same and sends nothing; it goes again by itself once this device's key has been changed (`--again-by-hand`, for a person and not for a script, sends it once more now)";

const FLAGS: [&str; 9] = [
    "--whole-page",
    "--no-submit",
    "--no-browser",
    "--first-only",
    "--at-once",
    "--again",
    BY_HAND,
    "--json",
    // The program's own, for the process it leaves sending the rest of the keys.
    "--in-background",
];

fn args(given: Vec<String>, again: Vec<String>, terminal: Option<Terminal>) -> Result<Args, Failure> {
    let mut words = Vec::new();
    let mut options = HashMap::new();
    let mut given = given.into_iter();
    while let Some(word) = given.next() {
        if FLAGS.contains(&word.as_str()) {
            options.insert(word, String::new());
        } else if word.starts_with("--") {
            let value = given.next().ok_or(format!("{word} needs a value"))?;
            options.insert(word, value);
        } else {
            words.push(word);
        }
    }
    let home = match (
        options.remove("--home"),
        std::env::var_os("BLINDAPI_HOME"),
        std::env::var_os("HOME"),
    ) {
        (Some(dir), _, _) => PathBuf::from(dir),
        (None, Some(dir), _) => PathBuf::from(dir),
        (None, None, Some(home)) => PathBuf::from(home).join(".blindapi"),
        _ => return Err("say where to keep things with --home DIR".into()),
    };
    if words.is_empty() {
        return Err(usage().into());
    }
    let command = words.remove(0);
    Ok(Args {
        home,
        command,
        words,
        options,
        again,
        terminal,
    })
}

fn usage() -> String {
    // Without the marks that fence the list of commands.
    let lines: Vec<&str> = include_str!("usage.md").lines().filter(|line| !line.starts_with("```")).collect();
    format!("blindapi: BlindAPI from a terminal.\n\n{}", lines.join("\n"))
}

impl Args {
    fn option(&self, name: &str) -> Result<&str, Failure> {
        self.options
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| format!("{} needs {name}", self.command).into())
    }

    fn word(&self, index: usize, what: &str) -> Result<&str, Failure> {
        self.words
            .get(index)
            .map(String::as_str)
            .ok_or_else(|| format!("{} needs {what}", self.command).into())
    }
}

/// What this computer calls itself, for the sign-in page to show the person.
fn this_computer() -> String {
    let named = std::process::Command::new("hostname").output().ok().filter(|output| output.status.success());
    let name = named.map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string()).unwrap_or_default();
    match name.is_empty() {
        true => "a computer that gave no name".to_string(),
        false => name,
    }
}

/// Open an address in this computer's browser, if there is one to open it in: only from a
/// terminal a person sits at (not through `ssh`, where the browser would open on a screen
/// nobody is looking at). Whether it worked is not asked: the address is printed anyway.
fn open_in_a_browser(address: &str) {
    use std::io::IsTerminal;
    let here = std::io::stderr().is_terminal() && std::env::var_os("SSH_CONNECTION").is_none() && std::env::var_os("SSH_TTY").is_none();
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if here && cfg!(unix) {
        let quiet = std::process::Stdio::null;
        let _ = std::process::Command::new(opener).arg(address).stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn();
    }
}

/// A device for this folder: with the account it is signed in to, or for `backend`.
fn device(args: &Args, backend: Option<&str>) -> Result<Device<Http, Folder>, Failure> {
    let mut device = device_of(args, backend)?;
    device.show_on(args.terminal.as_ref().map(|terminal| terminal.shown().clone()));
    Ok(device)
}

fn device_of(args: &Args, backend: Option<&str>) -> Result<Device<Http, Folder>, Failure> {
    let folder = Folder::at(&args.home)?;
    let account: Option<Value> = folder
        .get(ACCOUNT)?
        .and_then(|text| serde_json::from_slice(&text).ok());
    let kept = account
        .as_ref()
        .and_then(|a| Some((a["backend"].as_str()?, a["token"].as_str()?)));
    // An API key in the environment signs a program that runs by itself, in place of the
    // folder's sign-in. It goes only where it was told to: `--backend`, or else
    // `$BLINDAPI_BASE_URL`, and never to the service the folder was signed in to.
    let set = |name: &str| std::env::var(name).ok().filter(|value| !value.trim().is_empty());
    // (Set and empty is a mistake, say a secret that wasn't there: never a reason to sign in
    // as the folder does.)
    if std::env::var("BLINDAPI_API_KEY").is_ok_and(|key| key.trim().is_empty()) {
        return Err("$BLINDAPI_API_KEY is set but empty".into());
    }
    if let Some(key) = set("BLINDAPI_API_KEY") {
        if !crate::api::well_formed_api_key(&key) {
            return Err(format!("$BLINDAPI_API_KEY is not an API key: those are {} and 49 letters and digits", crate::api::API_KEY_PREFIX).into());
        }
        let named = backend.map(str::to_string).or_else(|| args.options.get("--backend").cloned());
        let backend = named.or_else(|| set("BLINDAPI_BASE_URL"));
        let backend = backend.ok_or("an API key needs the service's address: --backend URL or $BLINDAPI_BASE_URL")?;
        let mut device = Device::new(&backend, Http::new(), folder)?;
        device.sign(Token::new(key));
        return Ok(device);
    }
    match (backend, kept) {
        (Some(backend), _) => Ok(Device::new(backend, Http::new(), folder)?),
        (None, Some((backend, token))) => {
            let mut device = Device::new(backend, Http::new(), folder)?;
            device.sign(Token::new(token));
            Ok(device)
        }
        (None, None) => Err("not signed in: blindapi sign-in --backend URL".into()),
    }
}

/// The same for the model named with `--model`, if one is.
fn device_named(args: &Args) -> Result<Device<Http, Folder>, Failure> {
    let device = device(args, None)?;
    Ok(match args.options.get("--model") {
        Some(model) => device.for_model(model),
        None => device,
    })
}

/// Every model this folder is set up for, as a device each: the one named with `--model`
/// alone when one is; otherwise the set-up that named no model, if there is one, and every
/// model of the library's table whose files the folder keeps. For `status` and `rest`,
/// which speak for the folder: a first `find` sets up under its model's name, and a person
/// who then asks after the folder names none.
fn devices_set_up(args: &Args) -> Result<Vec<(String, Here)>, Failure> {
    if let Some(model) = args.options.get("--model") {
        return Ok(vec![(model.clone(), device(args, None)?.for_model(model))]);
    }
    let folder = Folder::at(&args.home)?;
    let mut found = Vec::new();
    if folder.get(crate::store::RELEASE)?.is_some() {
        found.push(("the model this folder was set up for".to_string(), device(args, None)?));
    }
    for (model, ..) in crate::class::MODELS {
        if folder.get(&format!("{model}-{}", crate::store::RELEASE))?.is_some() {
            found.push((model.to_string(), device(args, None)?.for_model(model)));
        }
    }
    Ok(found)
}

/// What `status` says of one model the folder is set up for.
fn status_of(name: &str, device: &mut Device<Http, Folder>) -> Result<(), Failure> {
    match device.release() {
        Ok(release) => println!("{name}: set up for release {release}"),
        Err(Error::KeyRetired(why)) => println!("{name}: set up. {why}"),
        Err(error) => println!("{name}: not set up ({error})"),
    }
    match device.renewal_due() {
        Ok(Some(why)) if !why.contains("was retired") => println!("  {why} (`blindapi rest` does it now)"),
        _ => {}
    }
    // The keys of this device's class of model: `keys_held` asks after those.
    let held = match device.keys_held() {
        Ok(held) => held,
        Err(Error::NotSetUp(_)) => None,
        Err(error) => return Err(error.into()),
    };
    let Some(held) = held else {
        println!("  keys on the backend: none");
        return Ok(());
    };
    println!("  keys on the backend: {}", held.bundle);
    if !held.mine {
        println!("  they are not this device's: `blindapi setup` sends its own");
    }
    match (held.whole, held.rest_state.as_deref()) {
        (true, _) => println!("  every key the release asks for is there"),
        (false, Some("uploading")) => println!(
            "  the first part is there; of the rest, {} of {} (`blindapi rest` sends what is missing)",
            megabytes(held.rest_sent),
            megabytes(held.rest_size)
        ),
        (false, Some("refused")) => println!("  the first part is there; the server could not use the rest"),
        (false, _) => println!("  the first part is there; the rest has not been sent (`blindapi rest` sends it)"),
    }
    Ok(())
}

/// The device a command does its work with, set up here if it is not: for the model named
/// with `--model`, else for `usual`, the command's own.
///
/// A folder set up without naming a model keeps one model's files under their plain names;
/// that device does its own kind of work as before.
fn device_for(args: &Args, usual: &str) -> Result<Device<Http, Folder>, Failure> {
    if !args.options.contains_key("--model") {
        let mut plain = device(args, None)?;
        match plain.release().map(|name| Work::of(name) == Work::of(usual)) {
            Ok(true) => return Ok(plain),
            Err(Error::KeyRetired(_)) if !by_hand(args) => return renewed(plain),
            _ => {}
        }
    }
    let model = args.options.get("--model").map_or(usual, String::as_str);
    let mut device = device(args, None)?.for_model(model);
    match device.load() {
        Ok(()) => Ok(device),
        // (What is sent again by hand was sent from here before, under the key in use: a
        // folder that is not set up, or whose key is over, has nothing to send again.)
        Err(Error::KeyRetired(_)) if by_hand(args) => Ok(device),
        Err(Error::KeyRetired(_)) => renewed(device),
        Err(Error::NotSetUp(_)) if !by_hand(args) => {
            detail!("this folder is not set up for {model} yet: setting it up now, which happens once");
            device.set_up(|_| {})?;
            Ok(device)
        }
        Err(other) => Err(other.into()),
    }
}

/// The device on a new key, where its own was retired: before a session is asked for, so
/// that no machine is started with keys that are not used again. (The library would do the
/// same at the first request.)
fn renewed(mut device: Device<Http, Folder>) -> Result<Device<Http, Folder>, Failure> {
    device.renew(true, |_| {})?;
    Ok(device)
}

/// A session with the device's model, noted in the folder so that `end` can end it. Where the
/// service has moved the model on to a release this device's keys do not serve, or no longer
/// has them, keys are sent first ([`crate::gone`]).
fn session(device: &mut Device<Http, Folder>) -> Result<Session, Failure> {
    // The library says each of the session's lines (`blindapi::session`).
    let session = match device.session(|_| {}) {
        Err(Error::Refused(refusal)) => match device.mend(&refusal.code)? {
            Mend::Not => return Err(Error::Refused(refusal).into()),
            Mend::AskAgain => device.session(|_| {})?,
            // (Why is in the lines of the set-up.)
            Mend::SendKeys => {
                device.set_up_by_itself(|_| {})?;
                device.session(|_| {})?
            }
        },
        session => session?,
    };
    device
        .store_mut()
        .put(SESSION, json!({"id": session.id, "bundle": session.bundle}).to_string().as_bytes())?;
    Ok(session)
}

/// The process this program left sending keys, if it is still at work: its number and what
/// it sends. A note whose process is gone is removed.
fn rest_running(folder: &mut Folder) -> Result<Option<(u32, String)>, Failure> {
    let noted: Option<Value> = folder.get(REST_RUNNING)?.and_then(|text| serde_json::from_slice(&text).ok());
    let Some((process, what)) = noted.as_ref().and_then(|note| Some((note["process"].as_u64()? as u32, note["sends"].as_str().unwrap_or("the rest of the keys").to_string()))) else {
        return Ok(None);
    };
    if !crate::native::runs(process) {
        folder.remove(REST_RUNNING)?;
        return Ok(None);
    }
    Ok(Some((process, what)))
}

/// Leave a process of its own sending what is still to send of this folder's keys, `what`
/// in words: this program started again (by the command [`run`] was given for that) as
/// `rest`, with nothing of this terminal (its lines go to a file in the folder), in a group
/// of its own so that it outlives the command and the terminal's interrupt. One at a time:
/// one that is at work is left to it.
fn rest_in_background(args: &Args, folder: &mut Folder, what: &str) -> Result<(), Failure> {
    if rest_running(folder)?.is_some() {
        return Ok(());
    }
    let log = folder.path().join(REST_LOG);
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let lines = options.open(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    let Some((program, leading)) = args.again.split_first() else {
        warning!("{what} is still to send, and this program was not told how to start itself again to send it in the background: `blindapi rest` sends it");
        return Ok(());
    };
    let mut command = std::process::Command::new(program);
    command
        .args(leading)
        .arg("--home")
        .arg(&args.home)
        .args(["rest", "--in-background"])
        // (The same service as this run, for a run signed with an API key.)
        .args(args.options.get("--backend").map(|backend| ["--backend", backend.as_str()]).into_iter().flatten())
        .stdin(std::process::Stdio::null())
        .stdout(lines.try_clone()?)
        .stderr(lines);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let child = command.spawn()?;
    folder.put(REST_RUNNING, json!({"process": child.id(), "sends": what}).to_string().as_bytes())?;
    eprintln!(
        "{what} is going up in the background. You can send requests meanwhile. `blindapi status` says how far it is, and `blindapi rest` carries on if it is cut off."
    );
    Ok(())
}

/// What every command that used a session says last. Where the rest of the device's keys is
/// still to send, because they were sent just now or because an earlier run of it was stopped,
/// or where its key is due for renewal, that is left to a process of its own: the answer has been printed, and the terminal goes
/// back to its user, who can send the next request while the session is open.
fn afterwards(args: &Args, device: &mut Device<Http, Folder>) -> Result<(), Failure> {
    if device.rest_waiting()? {
        rest_in_background(args, device.store_mut(), "the rest of this device's keys, the last part of the one-time set-up,")?;
    } else if device.renewal_due()?.is_some() {
        rest_in_background(args, device.store_mut(), "this device's next key, which replaces the current one before its requests run out,")?;
    } else {
        // The answer is there: what the service says of its next release is for later.
        match device.moved_on() {
            Ok(None) => {}
            Ok(Some(_)) => rest_in_background(args, device.store_mut(), "this device's next key, for the newer encryption parameters of this kind of model,")?,
            Err(error) => warning!("{error}"),
        }
    }
    eprintln!("the session ends after a few minutes without a request (`blindapi end` ends it now)");
    Ok(())
}

/// The text a command is given: `--file`, else the word at `index`, else standard input.
fn text_given(args: &Args, index: usize) -> Result<String, Failure> {
    if let Some(path) = args.options.get("--file") {
        return Ok(std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?);
    }
    if let Some(text) = args.words.get(index) {
        return Ok(text.clone());
    }
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut text)?;
    Ok(text)
}

/// Keep the account's token, in the folder only its owner reads.
fn keep_account(device: &mut Device<Http, Folder>) -> Result<(), Failure> {
    // (What became of the sign-in before it, where that matters, is in the log's lines.)
    device.keep_sign_in()?;
    detail!(
        "signed in; the token is kept in {}",
        device.store().path().join(ACCOUNT).display()
    );
    Ok(())
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// Send the rest of the keys and say how it came out. The library says the rest's start
/// and end at INFO and its megabytes at DEBUG, since it mostly goes up while its user does
/// something else; where a person waits for it at the terminal (`in_view`), the program
/// says the megabytes at INFO as well, every tenth of the way, unless the library's own
/// DEBUG lines already do.
///
/// Before the rest, the renewal of the device's key if it is due or was cut off: the rest is
/// then the new key's.
fn rest(device: &mut Device<Http, Folder>, again: bool, in_view: bool) -> Result<(), Error> {
    device.renew(false, |_| {})?;
    // In the background only what waits is sent: a renewed key's rest may be put off too.
    if !in_view && !device.rest_waiting()? {
        return Ok(());
    }
    let mut lines = crate::SetUpLines::new();
    // (A display shows them itself, in its bar.)
    let displayed = TERMINAL.get().and_then(Option::as_ref).is_some();
    let shown = in_view && !displayed && !log::log_enabled!(target: crate::logs::SETUP, log::Level::Debug);
    let tell = |progress: crate::Progress| {
        if shown && matches!(progress, crate::Progress::Rest { sent, .. } if sent > 0) {
            if let Some(line) = lines.line(&progress) {
                eprintln!("{line}");
            }
        }
    };
    let outcome = match again {
        true => device.send_rest_again(tell),
        false => device.send_rest(tell),
    }?;
    match outcome {
        RestOutcome::NotNeeded | RestOutcome::Arrived => {}
        RestOutcome::Gone => warning!(
            "this account's keys on the backend are no longer this device's; nothing more was sent. `blindapi setup` sends this device's keys again"
        ),
        RestOutcome::Refused => warning!(
            "the rest of the keys was sent as often as this device does so by itself, and the server has no use of it; the device goes on with the first part. `blindapi rest --again` tries once more"
        ),
        RestOutcome::Taken(chain) => warning!(
            "the keys on the backend already have a rest, for another model's chain ({}); it was left alone",
            &chain[..chain.len().min(12)]
        ),
    }
    Ok(())
}

fn vault(path: &str) -> Result<Vault, Failure> {
    let read = Zeroizing::new(std::fs::read(path).map_err(|e| format!("{path}: {e}"))?);
    let mut file: Value = serde_json::from_slice(&read)?;
    let bad = || format!("{path}: the values are a list of [key, value] pairs");
    let (mut values, mut asked) = (Vec::new(), Vec::new());
    for pair in file["values"].as_array_mut().ok_or_else(bad)? {
        let key = pair[0].as_str().ok_or_else(bad)?.to_string();
        // (Taken out and not copied: what is left of the file here has none of the values.)
        match pair.get_mut(1).map(Value::take) {
            Some(Value::String(value)) => values.push((key, value)),
            // A password that is not in the file, and is asked for when it is to be typed.
            Some(Value::Null) if pair.as_array().is_some_and(|pair| pair.len() == 2) => asked.push(key),
            _ => return Err(bad().into()),
        }
    }
    let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
    let mut vault = Vault::new(values)?.asking(&asked)?;
    for (site, domains) in file["sites"].as_object().into_iter().flatten() {
        let domains: Vec<&str> = domains
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        vault = vault.with_site(site, &domains);
    }
    Ok(vault)
}

fn step(args: &Args) -> Result<(), Failure> {
    let snapshot_path = args.word(0, "a snapshot file")?;
    let snapshot =
        std::fs::read_to_string(snapshot_path).map_err(|e| format!("{snapshot_path}: {e}"))?;
    let mut task = Task::new(args.option("--task")?, vault(args.option("--vault")?)?);
    if args.options.contains_key("--whole-page") {
        task = task.whole_page();
    }
    if args.options.contains_key("--no-submit") {
        task = task.submit(false);
    }
    if let Some(names) = args.options.get("--allow") {
        let known = || Group::all().map(|group| group.name()).join(", ");
        let groups: Result<Vec<Group>, String> = names.split(',').map(|name| Group::named(name.trim()).ok_or_else(|| format!("--allow takes kinds of vault value ({}), and {name:?} is none", known()))).collect();
        task = task.allow(&groups?);
    }
    let mut device = device_for(args, "scribe")?;
    let session = session(&mut device)?;
    let step = match args.options.get("--facts") {
        Some(path) => {
            let facts: HashMap<String, String> =
                serde_json::from_slice(&std::fs::read(path).map_err(|e| format!("{path}: {e}"))?)?;
            device.step(&session, &mut task, &snapshot, &mut AtTheirWord(facts))?
        }
        None => {
            eprintln!(
                "no --facts: the rules judge by the snapshot alone (for trying, not for acting)"
            );
            device.step(&session, &mut task, &snapshot, &mut SnapshotAlone)?
        }
    };
    // Actions name vault entries by key (`$email`); the values are not printed.
    let held_back = |refused: &[(
        crate::page::actions::Action,
        crate::page::rules::Refusal,
    )]| {
        if !refused.is_empty() {
            println!("held back by the rules:");
        }
        for (action, why) in refused {
            println!("  {:<40}  {why}", action.line());
        }
    };
    match step {
        Step::Act(acts) => {
            println!("actions:");
            for (action, call) in &acts.calls {
                let asks = if matches!(call, crate::page::actions::BrowserCall::Ask { .. }) { ", asked for just before it is typed" } else { "" };
                println!("  {:<40}  {call:?}{asks}", action.line());
            }
            held_back(&acts.refused);
        }
        Step::Stop(Stop::Done) => println!("done: the model says the task is complete"),
        Step::Stop(Stop::GaveUp) => println!("the model says it cannot do the task"),
        Step::Stop(Stop::Dropped) => println!("no answer for this page"),
        Step::Stop(Stop::Stuck { refused }) => {
            println!("nothing to carry out");
            held_back(&refused);
        }
        Step::Stop(Stop::NotSent { refused }) => {
            println!("filled, not sent");
            held_back(&refused);
        }
        Step::Stop(Stop::StepLimit) => println!("the task has sent as many pages as it may"),
        Step::Stop(Stop::PageTooLong) => println!("the page is longer than the task's shape allows"),
    }
    afterwards(args, &mut device)
}

/// What a text model finds in a text: the library's `Device::text`, printed.
fn find(args: &Args) -> Result<(), Failure> {
    let text = text_given(args, 0)?;
    let mut device = device_for(args, "tacet")?;
    if by_hand(args) {
        device.check_text_again(&text)?;
    }
    // One that came back incomplete before is answered from this folder, and no machine is
    // started for it.
    if let Some(found) = (!by_hand(args)).then(|| device.known_text(&text)).transpose()?.flatten() {
        found_in(args, &text, &found);
        return Ok(());
    }
    let session = session(&mut device)?;
    // The library says which part is on its way and which has been answered.
    let found = match by_hand(args) {
        true => device.text_again_by_hand(&session, &text, |_| {})?,
        false => device.text(&session, &text, |_| {})?,
    };
    found_in(args, &text, &found);
    afterwards(args, &mut device)
}

fn by_hand(args: &Args) -> bool {
    args.options.contains_key(BY_HAND)
}

/// What was found in a text, printed.
fn found_in(args: &Args, text: &str, found: &crate::text::Found) {
    // Places counted in characters, as a person counts them.
    let shown = found.json(text, Units::Chars);
    let place = |value: &Value| (value["start"].as_u64().unwrap_or(0) as usize, value["end"].as_u64().unwrap_or(0) as usize);
    let (spans, unchecked) = (shown["spans"].as_array(), shown["unchecked"].as_array());
    let (spans, unchecked) = (spans.map_or(&[][..], Vec::as_slice), unchecked.map_or(&[][..], Vec::as_slice));
    if args.options.contains_key("--json") {
        println!("{shown}");
    } else {
        let characters: Vec<char> = text.chars().collect();
        for span in spans {
            let (start, end) = place(span);
            let stretch: String = characters[start..end].iter().collect();
            println!("{}\t{start}..{end}\t{stretch:?}", span["label"].as_str().unwrap_or(""));
        }
        for stretch in unchecked {
            let (start, end) = place(stretch);
            println!("unchecked\t{start}..{end}");
        }
    }
    match unchecked.len() {
        0 => eprintln!("{} found; the whole text was read", spans.len()),
        stretches => warning!(
            "{} found; {stretches} stretches of the text could not be checked: nobody read them, which is not the same as nothing found there. Asking again gives the same and sends nothing; the text goes again by itself once this device's key has been changed (`{BY_HAND}`, for a person and not for a script, sends it once more now)",
            spans.len()
        ),
    }
}

/// Teach a set of labels: the library's `Device::teach`, printed.
fn teach(args: &Args) -> Result<(), Failure> {
    let name = args.word(0, "a name to keep the labels as")?;
    let path = args.word(1, "a JSON file of labels")?;
    let labels = Label::list(&std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?)?;
    let mut device = device_for(args, "cascade")?;
    device.check_teach(name, &labels)?;
    let session = session(&mut device)?;
    let taught = device.teach(&session, name, &labels, |_| {})?;
    for (label, texts) in taught.labels.iter().zip(&taught.taught) {
        println!("{label}\t{texts} texts");
    }
    if taught.dropped > 0 {
        warning!("{} texts got no answer and taught nothing; do not send them again because of that", taught.dropped);
    }
    if taught.cut_short > 0 {
        warning!("{} texts are longer than the model reads and were taught from their beginning", taught.cut_short);
    }
    match taught.kept {
        true => eprintln!("the labels are kept in this folder as `{name}`"),
        false => warning!("a label was left with no text at all, so nothing was kept"),
    }
    afterwards(args, &mut device)
}

/// A text's vector as it may leave the device: the library's `Device::embed`, printed.
fn embed(args: &Args) -> Result<(), Failure> {
    let text = text_given(args, 0)?;
    let mut device = device_for(args, "amber")?;
    if by_hand(args) {
        device.check_embed_again(&text)?;
    }
    // One sent before is answered from this folder, and no machine is started for it.
    match by_hand(args) {
        true => {}
        false => match device.known(&text)? {
            Known::Vector(before) => {
                println!("{}", before.json());
                eprintln!("this text was embedded before on this device: the same vector, and nothing was sent");
                return Ok(());
            }
            Known::NoVector => {
                warning!("{NO_ANSWER}");
                return Ok(());
            }
            Known::New => {}
        },
    }
    let session = session(&mut device)?;
    let answered = match by_hand(args) {
        true => device.embed_again_by_hand(&session, &text)?,
        false => device.embed(&session, &text)?,
    };
    match answered {
        Some(released) => {
            println!("{}", released.json());
            if released.cut_short {
                warning!("the text is longer than the model reads: this is the vector of its beginning");
            }
        }
        None => warning!("{NO_ANSWER}"),
    }
    afterwards(args, &mut device)
}

/// The label of a text: the library's `Device::classify`, printed.
fn classify(args: &Args) -> Result<(), Failure> {
    let name = args.word(0, "the name the labels were taught as")?;
    let text = text_given(args, 1)?;
    let most = match args.options.get("--most") {
        Some(most) => most.parse().map_err(|_| "--most is a number of labels, 1 to 3")?,
        None => 1,
    };
    let mut device = device_for(args, "cascade")?;
    if by_hand(args) {
        device.check_classify_again(name, &text)?;
    }
    // One sent before that got no label gets none now, and no machine is started for it.
    if !by_hand(args) && device.known_to_have_no_label(name, &text)? {
        warning!("{NO_ANSWER}");
        return Ok(());
    }
    let session = session(&mut device)?;
    let answered = match by_hand(args) {
        true => device.classify_again_by_hand(&session, name, &text, most)?,
        false => device.classify(&session, name, &text, most)?,
    };
    match answered {
        Some(sorted) => {
            println!("{}", sorted.label);
            sorted.next.iter().for_each(|label| println!("{label}"));
            if sorted.cut_short {
                warning!("the text is longer than the model reads: it was sorted by its beginning");
            }
        }
        None => warning!("{NO_ANSWER}"),
    }
    afterwards(args, &mut device)
}

fn carried_out(given: Vec<String>, again: Vec<String>, terminal: Option<Terminal>) -> Result<(), Failure> {
    let args = args(given, again, terminal)?;
    let _live = args.terminal.as_ref().map(Terminal::begin);
    match args.command.as_str() {
        "sign-up" => Err("an account is made in a browser, on the service's own pages, and the service switches it on; `blindapi sign-in --backend URL` then signs this device in".into()),
        "sign-in" => {
            let mut device = device(&args, Some(args.option("--backend")?))?;
            let offer = device.begin_sign_in(&this_computer())?;
            let page = offer.address_with_code.as_deref().unwrap_or(&offer.address);
            // What a person must act on, and a code that signs a device in: said always, and
            // never as a log record a logger could keep or pass on.
            // (The display has the address and the code.)
            if args.terminal.is_none() {
            std::eprintln!("To sign this device in, open this page in a browser, on this computer or any other, and sign in there:\n\n    {page}\n");
            std::eprintln!("The page shows a code. Allow the sign-in only if it is this one:\n\n    {}\n", offer.code);
            if offer.address_with_code.is_none() {
                std::eprintln!("(The page asks for the code: enter the one above.)");
            }
            std::eprintln!("No password is typed here. The code works for {} minutes; waiting for the browser...", offer.expires_in.div_ceil(60));
            }
            if !args.options.contains_key("--no-browser") {
                open_in_a_browser(page);
            }
            let signed_in = device.finish_sign_in(&offer, |_| {})?;
            // The service's own word for both: shown, not relied on.
            if !signed_in.account.is_empty() {
                detail!("the service says this device is signed in as {}, until {}", signed_in.account, signed_in.expires_at);
            }
            keep_account(&mut device)
        }
        "sign-out" => {
            let mut device = device(&args, None)?;
            // An API key is revoked in the app, and the folder's own sign-in is left as it is.
            if device.token().is_some_and(Token::is_api_key) {
                eprintln!("this run is signed with the API key in $BLINDAPI_API_KEY, which signing out doesn't end: revoke it in the app. The folder's own sign-in was left as it is");
                return Ok(());
            }
            let told = device.sign_out();
            device.store_mut().remove(ACCOUNT)?;
            eprintln!("signed out here; the secret key and the release's files were left in place");
            Ok(told?)
        }
        "setup" => {
            let mut device = device_named(&args)?;
            if args.options.contains_key("--at-once") {
                device = device.keys_at_once();
            }
            match device.set_up(|_| {}) {
                // A service with several models in service asks which: said as the command's own.
                Err(Error::Refused(refusal)) if refusal.is("model_needed") && !args.options.contains_key("--model") => {
                    let names: Vec<&str> = crate::class::MODELS.iter().map(|(name, ..)| *name).collect();
                    return Err(format!("the service has several models: name one, blindapi setup --model NAME, NAME one of {}", names.join(", ")).into());
                }
                done => done?,
            }
            match args.options.contains_key("--first-only") {
                true => device.put_rest_off()?,
                false => rest(&mut device, false, true)?,
            }
            Ok(())
        }
        "rest" => {
            let mut devices = devices_set_up(&args)?;
            if devices.is_empty() {
                eprintln!("this folder is not set up for any model yet, so there are no keys to send the rest of; the first `find`, `step`, `teach` or `classify` sets it up");
            }
            // The process a first use left sending the rest: this one, or another to leave alone.
            let mut folder = Folder::at(&args.home)?;
            if args.options.contains_key("--in-background") {
                let sent = devices.iter_mut().try_for_each(|(_, device)| rest(device, false, false));
                folder.remove(REST_RUNNING)?;
                return Ok(sent?);
            }
            if let Some((process, what)) = rest_running(&mut folder)? {
                eprintln!("{what} is already going up in the background (process {process}); `blindapi status` says how far it has got");
                return Ok(());
            }
            // Models of one class share their keys: the second of a class finds nothing left to send.
            for (name, device) in &mut devices {
                eprintln!("{name}:");
                rest(device, args.options.contains_key("--again"), true)?;
            }
            Ok(())
        }
        "status" => {
            let mut devices = devices_set_up(&args)?;
            println!("backend: {}", device(&args, None)?.api().base());
            println!("folder: {}", args.home.display());
            if devices.is_empty() {
                println!("not set up for any model yet: the first `find`, `step`, `teach` or `classify` sets it up, or `blindapi setup --model NAME`");
            }
            for (name, device) in &mut devices {
                status_of(name, device)?;
            }
            if let Some((process, what)) = rest_running(&mut Folder::at(&args.home)?)? {
                println!("{what} is going up in the background (process {process}; its lines are in {REST_LOG} in the folder)");
            }
            Ok(())
        }
        "step" => step(&args),
        "find" => find(&args),
        "teach" => teach(&args),
        "classify" => classify(&args),
        "embed" => embed(&args),
        "usage" => {
            let usage = device(&args, None)?.usage()?;
            let seconds = |seconds: Option<f64>| seconds.map_or(String::new(), |s| format!(", {s} compute seconds"));
            println!("{} pages, {} ciphertexts{}", usage.totals.pages, usage.totals.ciphertexts, seconds(usage.totals.compute_seconds));
            for page in usage.pages.iter().take(10) {
                let failed = if page.state == crate::api::PageState::Failed { ", failed" } else { "" };
                println!("  {}  {} ciphertexts{}{failed}", page.created_at, page.ciphertexts, seconds(page.compute_seconds));
            }
            Ok(())
        }
        "end" => {
            let mut device = device(&args, None)?;
            let kept: Option<Value> = device
                .store()
                .get(SESSION)?
                .and_then(|text| serde_json::from_slice(&text).ok());
            let Some(id) = kept.as_ref().and_then(|k| k["id"].as_str()) else {
                eprintln!("no session was left open from here");
                return Ok(());
            };
            match kept.as_ref().and_then(|kept| kept["bundle"].as_str()) {
                // (As a session: what stands for it after a key change is the library's to say.)
                Some(bundle) => {
                    let session = json!({"id": id, "bundle": bundle, "state": "ready", "revision": 0, "created_at": ""});
                    device.end(&serde_json::from_value(session).expect("a session"))?;
                }
                // (A note of an earlier version, of a session of this folder's.)
                None => device.api().end_session(id).send(device.transport())?,
            }
            device.store_mut().remove(SESSION)?;
            eprintln!("the session has ended");
            Ok(())
        }
        _ => Err(usage().into()),
    }
}

/// The program: `arguments` are what follows its name on a command line, and the value is
/// its exit status, 0 when it did what was asked. Everything it says goes to the process's
/// standard output and standard error, as from a binary. It asks for no password.
///
/// `again` is the command that starts this program again, to which arguments are added:
/// the binary's own path, or for a program carried inside another the whole command
/// (`["/usr/bin/python3", "-m", "blindapi"]`). It is used for one thing: after a first
/// answer the rest of the device's keys is left to a process of its own, so that the
/// terminal comes back. With none given the rest is not sent in the background, and the
/// program says how to send it.
pub fn run(arguments: Vec<String>, again: Vec<String>) -> i32 {
    let (level, arguments) = match level(arguments) {
        Ok(found) => found,
        Err(why) => {
            std::eprintln!("{why}");
            return 1;
        }
    };
    Stderr::install(level);
    // The display is for a person who asked for nothing else: not where a level was named, and
    // not where another logger than this program's writes the lines.
    let plain = level == log::LevelFilter::Info && std::env::var_os("BLINDAPI_LOG").is_none();
    let ours = OURS.get() == Some(&true);
    let terminal = if plain && ours { Terminal::for_the_program() } else { None };
    let _ = TERMINAL.set(terminal.clone());
    // A build for tests takes a made-up chain that no service runs on, and says so.
    if crate::crypto::TEST_ONLY {
        std::eprintln!("blindapi: this is a build for the library's own tests (the test-only feature), not one for a user");
    }
    let asks_for_help = |word: &String| word == "--help" || word == "-h";
    if arguments.iter().any(asks_for_help) || arguments.first().is_some_and(|word| word == "help") {
        println!("{}", usage());
        return 0;
    }
    match carried_out(arguments, again, terminal) {
        Ok(()) => 0,
        Err(error) => {
            std::eprintln!("{error}");
            1
        }
    }
}

/// How much the program says, and its arguments without the words that said so: `--quiet`
/// or `-q` (warnings and errors), `--verbose` or `-v` (every request too), `-vv` (and
/// TRACE), else `$BLINDAPI_LOG`, else INFO. A program that carries this one and has a
/// logger of its own (the Python package's `blindapi` command) sets that logger's level
/// from this, since [`run`] then cannot install its own.
pub fn level(arguments: Vec<String>) -> Result<(log::LevelFilter, Vec<String>), String> {
    let mut level = match std::env::var("BLINDAPI_LOG") {
        Err(_) => log::LevelFilter::Info,
        Ok(name) => match name.trim().to_ascii_lowercase().as_str() {
            "" | "info" => log::LevelFilter::Info,
            "off" => log::LevelFilter::Off,
            "error" => log::LevelFilter::Error,
            "warn" | "warning" => log::LevelFilter::Warn,
            "debug" => log::LevelFilter::Debug,
            "trace" => log::LevelFilter::Trace,
            _ => return Err(format!("BLINDAPI_LOG is {name:?}: it is one of off, error, warn, info, debug or trace")),
        },
    };
    let mut rest = Vec::new();
    for word in arguments {
        match word.as_str() {
            "--quiet" | "-q" => level = log::LevelFilter::Warn,
            "--verbose" | "-v" => level = log::LevelFilter::Debug,
            "-vv" => level = log::LevelFilter::Trace,
            _ => rest.push(word),
        }
    }
    Ok((level, rest))
}

/// The program's logger: the library's records and its own, and no other crate's, on
/// standard error. INFO and WARNING are said as they are (a session's lines after
/// `session: `), DEBUG and TRACE after `debug: `.
struct Stderr;

static STDERR: Stderr = Stderr;
/// Whether this process's logger is the program's own: a program that carries this one
/// may have installed another first, and then that one decides what is said.
static OURS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

impl Stderr {
    fn install(level: log::LevelFilter) {
        if *OURS.get_or_init(|| log::set_logger(&STDERR).is_ok()) {
            log::set_max_level(level);
        }
    }
}

impl log::Log for Stderr {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        let target = metadata.target();
        (target == "blindapi" || target.starts_with("blindapi::")) && metadata.level() <= log::max_level()
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let before = match (record.level(), record.target()) {
            (log::Level::Debug | log::Level::Trace, _) => "debug: ",
            (_, crate::logs::SESSION) => "session: ",
            _ => "",
        };
        if let Some(terminal) = TERMINAL.get().and_then(Option::as_ref) {
            let shows_it = [crate::logs::SETUP, crate::logs::SESSION, crate::logs::REQUEST, DETAIL].contains(&record.target());
            if !(shows_it && record.level() == log::Level::Info) {
                terminal.shown().say(&format!("{before}{}", record.args()));
            }
            return;
        }
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr().lock(), "{before}{}", record.args());
    }

    fn flush(&self) {}
}

#[cfg(test)]
mod tests {
    use super::run;

    /// The program as a function: its exit status comes back, and asking for help or for
    /// nothing ends it without the process ending.
    #[test]
    fn the_program_returns_its_status_and_never_ends_the_process() {
        let words = |given: &[&str]| given.iter().map(|word| word.to_string()).collect::<Vec<_>>();
        assert_eq!(run(words(&["--help"]), Vec::new()), 0);
        assert_eq!(run(words(&["status", "-h"]), Vec::new()), 0);
        assert_eq!(run(words(&["help"]), Vec::new()), 0);
        // Nothing asked, a command there is none of, an option with no value.
        let home = std::env::temp_dir().join(format!("blindapi-program-test-{}", std::process::id()));
        let home = home.to_string_lossy().into_owned();
        assert_eq!(run(words(&["--home", &home]), Vec::new()), 1);
        assert_eq!(run(words(&["--home", &home, "no-such-command"]), Vec::new()), 1);
        assert_eq!(run(words(&["status", "--home"]), Vec::new()), 1);
        // A folder nobody signed in from: the command is refused, with its status.
        assert_eq!(run(words(&["--home", &home, "status"]), Vec::new()), 1);
        let _ = std::fs::remove_dir_all(&home);
    }
}
