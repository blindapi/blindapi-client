//! The `blindapi` command signed with an API key from the environment: the key goes only to the
//! service it is told, and signing out leaves the folder's own sign-in as it is.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

const KEY: &str = "blindapi_key_madeUp0123456789madeUp0123456789madeUp0123456789x";
const USAGE: &str = r#"{"totals": {"pages": 0, "ciphertexts": 0, "compute_seconds": 0.0}, "pages": []}"#;

/// A service on this machine that notes each request's first line and credential.
fn service() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let heard = Arc::new(Mutex::new(Vec::new()));
    let noted = heard.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut first, mut line, mut signed) = (String::new(), String::new(), String::new());
            reader.read_line(&mut first).unwrap();
            while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                if let Some(value) = line.strip_prefix("authorization: ").or_else(|| line.strip_prefix("Authorization: ")) {
                    signed = value.trim().to_string();
                }
                line.clear();
            }
            noted.lock().unwrap().push(format!("{} {signed}", first.trim()));
            let mut stream = stream;
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{USAGE}", USAGE.len());
        }
    });
    (address, heard)
}

#[test]
fn a_key_goes_only_where_it_is_told_and_sign_out_leaves_the_folder_alone() {
    let (saved, saved_heard) = service();
    let (named, named_heard) = service();
    let home = std::env::temp_dir().join(format!("blindapi-command-key-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let account = format!(r#"{{"backend": "{saved}", "token": "blindapi_aSavedDeviceToken0123456789"}}"#);
    std::fs::write(home.join("account.json"), &account).unwrap();
    let home_text = home.to_string_lossy().into_owned();
    let run = |words: &[&str]| blindapi::program::run([&["--home", home_text.as_str()][..], words].concat().iter().map(|word| word.to_string()).collect(), Vec::new());
    std::env::remove_var("BLINDAPI_BASE_URL");
    std::env::set_var("BLINDAPI_API_KEY", KEY);
    // Named: the key goes there and nowhere else.
    assert_eq!(run(&["usage", "--backend", &named]), 0);
    assert!(named_heard.lock().unwrap().iter().all(|line| line.ends_with(&format!("Bearer {KEY}"))));
    assert!(!named_heard.lock().unwrap().is_empty() && saved_heard.lock().unwrap().is_empty());
    // Not named: refused, and still nothing went to the folder's service.
    assert_eq!(run(&["usage"]), 1);
    assert!(saved_heard.lock().unwrap().is_empty());
    // Signing out asks nothing and leaves the folder's own sign-in, byte for byte.
    let asked = named_heard.lock().unwrap().len();
    assert_eq!(run(&["sign-out", "--backend", &named]), 0);
    assert_eq!(std::fs::read_to_string(home.join("account.json")).unwrap(), account);
    assert_eq!((named_heard.lock().unwrap().len(), saved_heard.lock().unwrap().len()), (asked, 0));
    // A key that isn't one, or a variable set and empty, is refused before anything is asked.
    for wrong in ["not-a-key", "blindapi_key_x", " "] {
        std::env::set_var("BLINDAPI_API_KEY", wrong);
        assert_eq!(run(&["usage", "--backend", &named]), 1, "{wrong:?}");
        assert_eq!(run(&["usage"]), 1, "{wrong:?}");
    }
    assert_eq!((named_heard.lock().unwrap().len(), saved_heard.lock().unwrap().len()), (asked, 0));
    let _ = std::fs::remove_dir_all(&home);
}
