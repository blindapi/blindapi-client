//! A program signed with an API key: where its folder is new and the account has keys, the log
//! warns before its keys take their place, since a machine that starts anew each time would send
//! them all at every start.

mod support;

use std::sync::Mutex;

use blindapi::store::Memory;
use blindapi::{Device, Progress, Token};
use support::bench::Bench;
use support::fake;

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Lines;

impl log::Log for Lines {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record) {
        LINES.lock().unwrap().push(record.args().to_string());
    }
    fn flush(&self) {}
}

fn warned() -> bool {
    LINES.lock().unwrap().drain(..).any(|line| line.contains("$BLINDAPI_HOME"))
}

#[test]
fn a_new_folder_under_an_api_key_is_warned_of_before_it_replaces_the_accounts_keys() {
    log::set_logger(&Lines).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    let bench = Bench::new();
    let set_up = |token: &str, memory: &mut Memory| {
        let mut device = Device::new(fake::BASE, &bench.fake, memory).unwrap();
        device.sign(Token::new(token));
        let mut told = Vec::new();
        device.set_up(|progress| told.push(progress)).unwrap();
        told
    };
    // Keys sent alongside the account's others replace none:
    // a new folder, under a device's sign-in or under a key, is warned of nothing.
    let mut first = Memory::new();
    set_up(fake::TOKEN, &mut first);
    for token in [fake::TOKEN, fake::API_KEY] {
        let other = set_up(token, &mut Memory::new());
        assert!(!other.iter().any(|progress| matches!(progress, Progress::Replaces(_))) && !warned(), "{other:?}");
    }
    // A service from before several devices replaces the account's keys. The account's first keys
    // replace nothing, and a device's sign-in is not warned of.
    bench.fake.state.borrow_mut().knobs.no_alongside = true;
    let other = set_up(fake::TOKEN, &mut Memory::new());
    assert!(other.iter().any(|progress| matches!(progress, Progress::Replaces(_))) && !warned());
    // A key with a new folder is; with the folder kept, it sends nothing again and is not.
    let mut kept = Memory::new();
    let told = set_up(fake::API_KEY, &mut kept);
    assert!(told.iter().any(|progress| matches!(progress, Progress::Replaces(_))) && warned());
    let again = set_up(fake::API_KEY, &mut kept);
    assert!(!again.iter().any(|progress| matches!(progress, Progress::Replaces(_) | Progress::Uploading { .. })) && !warned());
    drop(first);
}
