//! Room on the disk (`sdk/src/room.rs`): asked for before a model's files are fetched or keys are
//! made, with made-up amounts of it; and a disk that fills up on the way.

mod support;

use std::cell::Cell;
use std::rc::Rc;

use blindapi::room::MARGIN;
use blindapi::rotation::renew_from;
use blindapi::store::Room;
use blindapi::{Class, Device, Error, Renewed, Store, Tally};
use support::bench::Bench;
use support::fake::{self, Fake};
use support::shared::Shared;
use support::{count_name, secret_name};

/// A store that says how much more it holds, as a test wants it.
#[derive(Clone)]
struct Little {
    kept: Shared,
    free: Rc<Cell<Option<u64>>>,
}

impl Store for Little {
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.kept.get(name)
    }
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.kept.put(name, bytes)
    }
    fn put_new(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.kept.put_new(name, bytes)
    }
    fn append(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.kept.append(name, bytes)
    }
    fn read_at(&self, name: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        self.kept.read_at(name, offset, length)
    }
    fn size(&self, name: &str) -> Result<Option<u64>, String> {
        self.kept.size(name)
    }
    fn remove(&mut self, name: &str) -> Result<(), String> {
        self.kept.remove(name)
    }
    fn room(&self) -> Option<Room> {
        Some(Room { free: self.free.get()?, place: "a made-up folder".into(), setting: Some("Or keep them elsewhere.".into()) })
    }
}

fn device<'a>(fake: &'a Fake, store: &Little) -> Device<&'a Fake, Little> {
    let mut device = Device::new(fake::BASE, fake, store.clone()).unwrap();
    device.sign(blindapi::Token::new(fake::TOKEN));
    device
}

fn store(free: Option<u64>) -> Little {
    Little { kept: Shared::default(), free: Rc::new(Cell::new(free)) }
}

/// What a first set-up needs: the release's two files twice, and the margin.
fn needed(bench: &Bench) -> u64 {
    let state = bench.fake.state.borrow();
    2 * (state.params.len() + state.model.len()) as u64 + MARGIN
}

#[test]
fn a_set_up_without_room_begins_nothing_and_says_how_much_it_needs() {
    let bench = Bench::new();
    let needed = needed(&bench);
    let store = store(Some(needed - 1));
    let mark = bench.fake.log().len();
    let refused = device(&bench.fake, &store).set_up(|_| {}).unwrap_err();
    let Error::Store(words) = &refused else { panic!("{refused:?}") };
    assert_eq!(*words, format!(
        "there is not enough free space in a made-up folder. This needs about {} MB and {} MB is free. Nothing was started. Make some space, and try again. Or keep them elsewhere.",
        needed.div_ceil(1_000_000),
        (needed - 1) / 1_000_000,
    ));
    // Nothing fetched, nothing kept, and no keys announced.
    assert_eq!(bench.fake.since(mark), ["GET /api/blindapi/release/"]);
    assert_eq!(store.kept.names(), [] as [&str; 0]);
    // With just enough it goes through, and a set-up with nothing to do asks for none.
    store.free.set(Some(needed));
    device(&bench.fake, &store).set_up(|_| {}).unwrap();
    store.free.set(Some(0));
    device(&bench.fake, &store).set_up(|_| {}).unwrap();
}

/// The files are there and the key is not: only what is still to be kept is asked for.
#[test]
fn a_key_is_not_made_where_it_could_not_be_kept() {
    let bench = Bench::new();
    let store = store(Some(u64::MAX));
    device(&bench.fake, &store).set_up(|_| {}).unwrap();
    let key = secret_name(&bench.params);
    store.clone().remove(&key).unwrap();
    store.free.set(Some(MARGIN - 1));
    let mark = bench.fake.log().len();
    assert!(matches!(device(&bench.fake, &store).set_up(|_| {}), Err(Error::Store(words)) if words.contains("needs about 16 MB")));
    assert!(store.kept.get(&key).unwrap().is_none() && !bench.fake.since(mark).iter().any(|call| call.contains("bundles")));
}

/// A store that cannot say goes on as before.
#[test]
fn where_nobody_can_say_it_goes_on() {
    let bench = Bench::new();
    device(&bench.fake, &store(None)).set_up(|_| {}).unwrap();
}

/// A renewal that has no room does not begin, and the key in use goes on working.
#[test]
fn a_renewal_without_room_does_not_begin() {
    let bench = Bench::new();
    let store = store(None);
    device(&bench.fake, &store).set_up(|_| {}).unwrap();
    let count = Tally { pages: renew_from(Class::Actions), ..Tally::default() };
    store.kept.clone().put(&count_name(&store.kept, &bench.params), &count.to_bytes()).unwrap();
    let key = store.kept.get(&secret_name(&bench.params)).unwrap();
    store.free.set(Some(MARGIN - 1));
    let mark = bench.fake.log().len();
    assert!(matches!(device(&bench.fake, &store).renew(true, |_| {}), Err(Error::Store(words)) if words.contains("not enough free space")));
    assert!(!bench.fake.since(mark).iter().any(|call| call.contains("bundles")));
    assert_eq!(store.kept.get(&secret_name(&bench.params)).unwrap(), key);
    device(&bench.fake, &store).session(|_| {}).unwrap();
    store.free.set(Some(MARGIN));
    assert_eq!(device(&bench.fake, &store).renew(true, |_| {}), Ok(Renewed::Done));
}

/// A folder asks the system, with nothing written to find out; and one on a disk that is full
/// keeps nothing half written. (The system is told that this program may write no file larger
/// than a little, which a full disk looks like to it.)
#[cfg(unix)]
#[test]
fn a_folder_on_a_full_disk_has_nothing_half_written() {
    use blindapi::native::Folder;
    const LEFT: usize = 100_000;
    let path = std::env::temp_dir().join(format!("blindapi-room-{}", std::process::id()));
    let mut folder = Folder::at(&path).unwrap();
    let room = folder.room().expect("this system says");
    assert!(room.free > 0 && room.place == path.display().to_string());
    assert_eq!(std::fs::read_dir(&path).unwrap().count(), 0, "nothing is written to find out");
    folder.put("kept.bin", &[1; 10]).unwrap();
    folder.append("table.bin", &[2; LEFT - 10]).unwrap();
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        let little = libc::rlimit { rlim_cur: LEFT as libc::rlim_t, rlim_max: libc::RLIM_INFINITY };
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &little), 0);
    }
    let large = vec![3; 2 * LEFT];
    let full = [folder.put("kept.bin", &large), folder.put("new.bin", &large), folder.put_new("secret.bin", &large), folder.append("table.bin", &large)];
    // As much as there was before is there again.
    unsafe {
        let all = libc::rlimit { rlim_cur: libc::RLIM_INFINITY, rlim_max: libc::RLIM_INFINITY };
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &all), 0);
    }
    for said in full {
        let said = said.unwrap_err();
        assert!(said.starts_with("there is no space left for ") && said.contains(&path.display().to_string()), "{said}");
    }
    let mut names: Vec<String> = std::fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["kept.bin", "table.bin"]);
    assert_eq!((folder.get("kept.bin").unwrap(), folder.size("table.bin").unwrap()), (Some(vec![1; 10]), Some(LEFT as u64 - 10)));
    // And a later run starts clean.
    folder.put_new("secret.bin", &large).unwrap();
    std::fs::remove_dir_all(&path).unwrap();
}

/// A file of the right size that is another one is fetched again, and there has to be room for it:
/// it is known by its hash, and not by its size.
#[test]
fn a_file_of_the_same_size_is_not_taken_for_the_one_that_is_needed() {
    let bench = Bench::new();
    let mut state = store(Some(needed(&bench)));
    device(&bench.fake, &state).set_up(|_| {}).unwrap();
    let long = bench.fake.state.borrow().model.len() as u64;
    let name = state.kept.names().into_iter().find(|name| state.kept.size(name).unwrap() == Some(long)).unwrap();
    let mut bytes = state.kept.get(&name).unwrap().unwrap();
    bytes[0] ^= 1;
    state.kept.put(&name, &bytes).unwrap();
    state.free.set(Some(0));
    let mark = bench.fake.log().len();
    let refused = device(&bench.fake, &state).set_up(|_| {});
    assert!(matches!(&refused, Err(Error::Store(_))), "{refused:?}");
    assert!(!bench.fake.since(mark).iter().any(|call| call.contains("blobs/GET")), "{:?}", bench.fake.since(mark));
}
