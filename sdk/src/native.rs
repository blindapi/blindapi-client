//! The library's surroundings on a computer: requests over HTTP ([`Http`]) and a folder
//! to keep things in ([`Folder`]).

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ureq::http;
use zeroize::Zeroizing;

use crate::error::Error;
use crate::logs;
use crate::store::{Room, Store};
use crate::transport::{Request, Response, Transport, ANSWER_BYTES};


/// How long a connection may have been idle and still be used for the next request. Servers
/// close an idle one without a word, and a request on its way into a closed connection is lost.
const IDLE: Duration = Duration::from_secs(3);

/// Requests over HTTP and HTTPS. It follows no redirect and keeps no cookie: every
/// request is exactly the one the library made.
pub struct Http {
    agent: ureq::Agent,
}

impl Http {
    pub fn new() -> Http {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent(concat!("blindapi-client/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Http { agent }
    }
}

impl Default for Http {
    fn default() -> Http {
        Http::new()
    }
}

impl Http {
    /// The request sent and its answer begun, on a kept-open connection or, `anew`, on one
    /// of its own.
    fn once(&self, request: &Request, anew: bool) -> Result<http::Response<ureq::Body>, ureq::Error> {
        let mut builder = http::Request::builder()
            .method(request.method.name())
            .uri(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        let timeout = Some(Duration::from_secs(request.timeout_seconds.into()));
        let idle = if anew { Duration::ZERO } else { IDLE };
        match &request.body {
            Some(body) => {
                let built = builder.body(&body[..])?;
                self.agent.run(self.agent.configure_request(built).timeout_global(timeout).max_idle_age(idle).build())
            }
            None => {
                let built = builder.body(())?;
                self.agent.run(self.agent.configure_request(built).timeout_global(timeout).max_idle_age(idle).build())
            }
        }
    }
}

/// Whether a request failed because the other side had closed the connection.
fn closed(failure: &ureq::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
    matches!(failure, ureq::Error::Io(e) if matches!(e.kind(), BrokenPipe | ConnectionAborted | ConnectionReset | UnexpectedEof))
}

impl Transport for Http {
    fn send(&self, request: Request) -> Result<Response, String> {
        // The address is not in the words: a link's address is its whole permission.
        let wording = |e: &dyn std::fmt::Display| format!("{} request: {e}", request.method.name());
        let answer = match self.once(&request, false) {
            Err(failure) if request.again && closed(&failure) => {
                log::debug!(target: logs::HTTP, "{} request: its connection was closed before an answer, and it is sent once more", request.method.name());
                self.once(&request, true)
            }
            other => other,
        };
        let mut answer = answer.map_err(|e| wording(&e))?;
        let headers = answer
            .headers()
            .iter()
            .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_string())))
            .collect();
        let body = answer
            .body_mut()
            .with_config()
            .limit(ANSWER_BYTES)
            .read_to_vec()
            .map_err(|e| wording(&e))?;
        Ok(Response {
            status: answer.status().as_u16(),
            headers,
            body,
        })
    }
}

/// A folder as a device's store. The folder is the owner's alone (mode 0700) and so is
/// every file in it (0600); the secret key is written once and never written over.
pub struct Folder {
    path: PathBuf,
}

fn told(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| match e.kind() {
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded | std::io::ErrorKind::FileTooLarge => {
            format!("there is no space left for {}. What was half written is gone; make some space, and try again", path.display())
        }
        _ => format!("{}: {e}", path.display()),
    }
}

/// How many more bytes this user can write where `path` is, where the system says.
fn free_at(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let path = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str())).ok()?;
        let mut said = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // Fills in what it is given, all of it or nothing.
        if unsafe { libc::statvfs(path.as_ptr(), said.as_mut_ptr()) } != 0 {
            return None;
        }
        let said = unsafe { said.assume_init() };
        // (What is free for anybody, and not what the system keeps back for itself.)
        #[allow(clippy::unnecessary_cast)]
        return (said.f_bavail as u64).checked_mul(said.f_frsize as u64);
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// A file only its owner reads and writes, opened as `options` say.
fn private(options: &mut OpenOptions, path: &Path) -> std::io::Result<File> {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options.open(path)
}

impl Folder {
    /// The folder at `path`, made if it is not there, and closed to everyone but its
    /// owner either way.
    pub fn at(path: impl AsRef<Path>) -> Result<Folder, Error> {
        let path = path.as_ref().to_path_buf();
        let made = fs::create_dir_all(&path);
        #[cfg(unix)]
        let made = made.and_then(|()| {
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o700))
        });
        made.map_err(told(&path)).map_err(Error::Store)?;
        Ok(Folder { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn file(&self, name: &str) -> Result<PathBuf, String> {
        let plain = !name.is_empty()
            && !name.starts_with('.')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
        match plain {
            true => Ok(self.path.join(name)),
            false => Err(format!(
                "{name:?} is not a name this folder keeps things under"
            )),
        }
    }
}

impl Store for Folder {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let path = self.file(name)?;
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(told(&path)(e)),
        }
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.file(name)?;
        // Whole or not at all: written beside it, then moved into its place.
        let beside = self.path.join(format!(".{name}.new"));
        let written = private(
            OpenOptions::new().write(true).create(true).truncate(true),
            &beside,
        )
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&beside, &path))
        .inspect_err(|_| drop(fs::remove_file(&beside)));
        // The name's change as well, so that a count that was kept is there after the power
        // was cut. (Windows has no such call on a folder.)
        #[cfg(unix)]
        let written = written.and_then(|()| File::open(&self.path)?.sync_all());
        written.map_err(told(&path))
    }

    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.file(name)?;
        // (Only one that this call made is taken away again.)
        private(OpenOptions::new().write(true).create_new(true), &path)
            .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()).inspect_err(|_| drop(fs::remove_file(&path))))
            .map_err(told(&path))
    }

    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.file(name)?;
        // Whole or not at all here too: what was added in part goes again.
        private(OpenOptions::new().append(true).create(true), &path)
            .and_then(|mut file| {
                let before = file.metadata()?.len();
                file.write_all(bytes).inspect_err(|_| drop(file.set_len(before)))
            })
            .map_err(told(&path))
    }

    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        let path = self.file(name)?;
        let mut bytes = vec![0u8; length];
        File::open(&path)
            .and_then(|mut file| {
                file.seek(SeekFrom::Start(offset))?;
                file.read_exact(&mut bytes)
            })
            .map_err(told(&path))?;
        Ok(bytes)
    }

    fn size(&self, name: &str) -> Result<Option<u64>, String> {
        let path = self.file(name)?;
        match fs::metadata(&path) {
            Ok(found) => Ok(Some(found.len())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(told(&path)(e)),
        }
    }

    fn remove(&mut self, name: &str) -> Result<(), String> {
        let path = self.file(name)?;
        match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(told(&path)(e)),
            _ => Ok(()),
        }
    }
    /// A folder is used by several programs at once (two processes under one key; a command
    /// beside the process that sends the rest of the keys), so a change is made under the
    /// operating system's lock on a file beside the thing: whoever else changes it waits,
    /// in this program or another, and a program that dies lets go of the lock with it.
    ///
    /// That holds for programs on one machine. The lock is the operating system's advisory
    /// lock on a file (`flock` on Unix, `LockFileEx` on Windows), and on a folder that
    /// several machines mount over a network it excludes the other machines only where the
    /// file system carries such locks between them: NFS with its lock service (version 4,
    /// or version 3 with the lock daemon; not a mount made with `nolock` or `local_lock`),
    /// and the file stores built on it that say they do. Many mounts do not, some refuse
    /// the lock outright (which is an error here, and nothing is counted or sent), and
    /// this code cannot tell a lock that is honoured everywhere from one that is local. So
    /// a key folder is for one machine, unless its storage is known to honour file locks
    /// across every machine that mounts it; otherwise each machine counts short of what
    /// all of them send.
    ///
    /// A Node program cannot take that lock, and takes a lock file instead ([`NodeLock`]).
    /// So this takes both, the operating system's first: programs on this library wait for
    /// one another as they did, and one of them at a time waits for Node's.
    fn update(&mut self, name: &str, change: &mut dyn FnMut(Option<&[u8]>) -> Vec<u8>) -> Result<(), String> {
        self.file(name)?;
        let beside = self.path.join(format!(".{name}.lock"));
        let lock = private(OpenOptions::new().write(true).create(true).truncate(false), &beside);
        let held = lock.and_then(|file| file.lock().map(|()| file)).map_err(told(&beside))?;
        let changed = loop {
            let shared = NodeLock::take(self.path.join(format!(".{name}.node-lock")))?;
            let kept = self.get(name)?.map(Zeroizing::new);
            let next = Zeroizing::new(change(kept.as_ref().map(|kept| &kept[..])));
            // Held so long that somebody took this for dead (a computer that slept in the
            // middle of it): what was read may be old by now, so it is read again.
            if shared.is_held() {
                break self.put(name, &next);
            }
        };
        drop(held);
        changed
    }

    fn room(&self) -> Option<Room> {
        Some(Room { free: free_at(&self.path)?, place: self.path.display().to_string(), setting: Some("Or set $BLINDAPI_HOME (`--home` for the command, `home=` in Python) to a folder on a disk with more room.".into()) })
    }
}

/// The lock file the package for Node takes around the same step (`typescript/src/node.ts`),
/// under one rule in both: a file beside the thing (`.NAME.node-lock`), made only where
/// there is none, that says who holds it (`PID TOKEN`), and removed by its holder.
///
/// A program that was killed leaves its file behind. It is taken for that when the file is
/// older than [`NodeLock::GONE`] and no process of that number runs, or, whoever made it,
/// when it is older than [`NodeLock::FORGOTTEN`]; the step itself takes milliseconds. (That
/// no such process runs is not enough by itself: a holder in another container on the same
/// folder has a number that means nothing here.) Such a file is moved aside under a name of
/// its own, which one program alone can do, and looked at once more there.
struct NodeLock {
    path: PathBuf,
    mine: String,
}

impl NodeLock {
    const GONE: Duration = Duration::from_secs(2);
    const FORGOTTEN: Duration = Duration::from_secs(30);
    /// The longest a program waits for others.
    const WAIT: Duration = Duration::from_secs(60);

    fn token() -> String {
        let drawn = blindapi_crypto::Seeds::System.draw("the token of a lock file");
        crate::parts::hex(&drawn[..8])
    }

    fn holder(path: &Path) -> Result<Option<String>, String> {
        match fs::read_to_string(path) {
            Ok(held) => Ok(Some(held)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(told(path)(e)),
        }
    }

    fn left_behind(path: &Path, held: &str) -> bool {
        let made = fs::metadata(path).and_then(|found| found.modified());
        let age = made.ok().and_then(|made| made.elapsed().ok()).unwrap_or_default();
        let process = held.split(' ').next().and_then(|process| process.parse::<u32>().ok());
        age > NodeLock::FORGOTTEN || (age > NodeLock::GONE && process.is_some_and(|process| !runs(process)))
    }

    fn take(path: PathBuf) -> Result<NodeLock, String> {
        let mine = format!("{} {}", std::process::id(), NodeLock::token());
        let since = std::time::Instant::now();
        loop {
            match private(OpenOptions::new().write(true).create_new(true), &path).and_then(|mut file| file.write_all(mine.as_bytes())) {
                Ok(()) => return Ok(NodeLock { path, mine }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(told(&path)(e)),
            }
            if let Some(held) = NodeLock::holder(&path)?.filter(|held| NodeLock::left_behind(&path, held)) {
                let aside = path.with_file_name(format!("{}.{}", path.file_name().unwrap_or_default().to_string_lossy(), NodeLock::token()));
                if fs::rename(&path, &aside).is_ok() {
                    // Not the one that was looked at after all: it goes back, unless there is
                    // another by now.
                    if NodeLock::holder(&aside)?.as_ref() != Some(&held) {
                        let _ = fs::hard_link(&aside, &path);
                    }
                    let _ = fs::remove_file(&aside);
                }
                continue;
            }
            if since.elapsed() > NodeLock::WAIT {
                return Err(format!("{} stayed locked by another program for a minute", path.display()));
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    fn is_held(&self) -> bool {
        matches!(NodeLock::holder(&self.path), Ok(Some(held)) if held == self.mine)
    }
}

impl Drop for NodeLock {
    fn drop(&mut self) {
        // Only what is still this holder's: one that was taken for dead is another's now.
        if self.is_held() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Whether a process with this number runs here, as `kill -0` says, which sends it nothing.
/// Where there is no such command nothing says that it does not.
pub(crate) fn runs(process: u32) -> bool {
    let asked = std::process::Command::new("kill")
        .args(["-0", &process.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    asked.map_or(true, |status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lock file as a Node program makes it is waited for while its holder lives, and
    /// taken over when it is left behind, never sooner.
    #[test]
    fn a_change_waits_for_a_node_programs_lock_and_takes_one_that_was_left_behind() {
        use std::time::Instant;
        let root = std::env::temp_dir().join(format!("blindapi-node-lock-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut folder = Folder::at(&root).unwrap();
        folder.put("count", b"1").unwrap();
        let lock = root.join(".count.node-lock");
        let old = |seconds: u64| {
            let file = OpenOptions::new().write(true).open(&lock).unwrap();
            file.set_modified(std::time::SystemTime::now() - Duration::from_secs(seconds)).unwrap();
        };
        let add = |kept: Option<&[u8]>| -> Vec<u8> {
            let kept: u32 = std::str::from_utf8(kept.unwrap()).unwrap().parse().unwrap();
            (kept + 1).to_string().into_bytes()
        };
        // A process that has ended: this test's own child.
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let ended = child.id();
        child.wait().unwrap();
        assert!(runs(std::process::id()) && !runs(ended));

        // Held by a process that runs, which counts and then lets go: its count is seen.
        // The same for one whose number means nothing here, while its file is new.
        for holder in [std::process::id(), ended] {
            folder.put("count", b"10").unwrap();
            fs::write(&lock, format!("{holder} 0011223344556677")).unwrap();
            let began = Instant::now();
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    std::thread::sleep(Duration::from_millis(400));
                    Folder::at(&root).unwrap().put("count", b"20").unwrap();
                    fs::remove_file(&lock).unwrap();
                });
                folder.update("count", &mut |kept| add(kept)).unwrap();
            });
            assert!(began.elapsed() >= Duration::from_millis(400));
            assert_eq!(folder.get("count").unwrap().unwrap(), b"21");
        }
        // Left behind by one that has ended, or by nobody known for half a minute.
        for (holder, age) in [(ended.to_string(), 3), (std::process::id().to_string(), 31), (String::new(), 31)] {
            fs::write(&lock, format!("{holder} 0011223344556677")).unwrap();
            old(age);
            let began = Instant::now();
            folder.update("count", &mut |kept| add(kept)).unwrap();
            assert!(began.elapsed() < Duration::from_secs(2), "{holder} {age}");
        }
        assert_eq!(folder.get("count").unwrap().unwrap(), b"24");
        // Taken for dead in the middle of a change, by a program that then counted: what it
        // read is old, and it reads again.
        let mut taken = false;
        folder
            .update("count", &mut |kept| {
                if !std::mem::replace(&mut taken, true) {
                    fs::write(&lock, "1 8899aabbccddeeff").unwrap();
                    Folder::at(&root).unwrap().put("count", b"100").unwrap();
                    let next = add(kept);
                    old(31);
                    return next;
                }
                add(kept)
            })
            .unwrap();
        assert_eq!(folder.get("count").unwrap().unwrap(), b"101");
        let left: Vec<String> = fs::read_dir(&root).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert!(!left.iter().any(|name| name.contains("node-lock")), "{left:?}");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_folder_keeps_things_for_its_owner_only_and_never_writes_over_a_secret() {
        let root =
            std::env::temp_dir().join(format!("blindapi-folder-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut folder = Folder::at(root.join("home")).unwrap();
        folder.put_new("secret-8.bin", &[1, 0, 255]).unwrap();
        assert!(folder.put_new("secret-8.bin", &[0, 0, 0]).is_err());
        assert_eq!(folder.get("secret-8.bin").unwrap().unwrap(), [1, 0, 255]);
        folder.put("upload.json", b"{}").unwrap();
        folder.put("upload.json", b"{\"done\": true}").unwrap();
        folder.append("bundle.bin", b"abc").unwrap();
        folder.append("bundle.bin", b"defg").unwrap();
        assert_eq!(folder.size("bundle.bin").unwrap(), Some(7));
        assert_eq!(folder.read_at("bundle.bin", 2, 3).unwrap(), b"cde");
        assert!(folder.read_at("bundle.bin", 5, 3).is_err());
        assert_eq!(folder.get("nothing").unwrap(), None);
        assert!(folder.get("../outside").is_err() && folder.put(".hidden", b"").is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(folder.path()), 0o700);
            for name in ["secret-8.bin", "upload.json", "bundle.bin"] {
                assert_eq!(mode(&folder.path().join(name)), 0o600, "{name}");
            }
        }
        folder.remove("bundle.bin").unwrap();
        folder.remove("bundle.bin").unwrap();
        assert_eq!(folder.size("bundle.bin").unwrap(), None);
        fs::remove_dir_all(&root).unwrap();
    }

    /// Several programs on one folder, each counting its own pages under one key: every
    /// page is counted. (Without the lock around the read and the write, two that read
    /// the same count both write it plus one, and a page is lost.)
    #[test]
    fn what_several_programs_count_in_one_folder_is_never_counted_short() {
        use crate::tally::{self, Tally};
        let root = std::env::temp_dir().join(format!("blindapi-folder-count-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (programs, pages) = (8, 60);
        let name = "count-spans-0123.json";
        crate::blocking::finished(tally::begin(&mut Folder::at(&root).unwrap(), name, 0)).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..programs {
                scope.spawn(|| {
                    // A program's own handle on the folder, as another process has.
                    let mut folder = Folder::at(&root).unwrap();
                    for _ in 0..pages {
                        // (Three at once at most: the others wait, as a program is told to.)
                        let opening = loop {
                            match crate::blocking::finished(tally::page(&mut folder, name, None)) {
                                Ok(opening) => break opening,
                                Err(crate::Error::Server(_)) => std::thread::yield_now(),
                                Err(other) => panic!("{other}"),
                            }
                        };
                        crate::blocking::finished(tally::failures(&mut folder, name, &opening, 0)).unwrap();
                    }
                });
            }
        });
        let folder = Folder::at(&root).unwrap();
        let counted = Tally::read(folder.get(name).unwrap().as_deref());
        assert_eq!((counted.pages, counted.retired, counted.opening.len()), ((programs * pages) as u64, None, 0));
        // A failed reply from each of three programs at once is three, and retires the key.
        let openings: Vec<String> = (0..3).map(|_| crate::blocking::finished(tally::page(&mut Folder::at(&root).unwrap(), name, None)).unwrap()).collect();
        std::thread::scope(|scope| {
            for opening in &openings {
                let root = &root;
                scope.spawn(move || crate::blocking::finished(tally::failures(&mut Folder::at(root).unwrap(), name, opening, 1)).unwrap());
            }
        });
        let counted = Tally::read(folder.get(name).unwrap().as_deref());
        assert_eq!((counted.failed, counted.retired), (3, Some(crate::Retired::FailedReplies)));
        // What the lock is kept in is the owner's alone, and no thing of the store's.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let lock = fs::metadata(root.join(format!(".{name}.lock"))).unwrap();
            assert_eq!(lock.permissions().mode() & 0o077, 0);
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
