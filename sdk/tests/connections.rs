//! A connection that a server closed: when the library sends a request once more
//! (`Request::again`, `native::Http`) and when it never does, against a server that closes
//! at whatever moment it likes and counts what reached it.
#![cfg(not(target_arch = "wasm32"))]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use blindapi::api::{Api, Token};
use blindapi::native::Http;
use blindapi::transport::{Method, Request, Transport};
use blindapi::Error;

/// What the server does with a request it has read.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Answers,
    /// Closes with nothing said.
    Closes,
    /// Closes with part of the answer's head sent.
    ClosesInTheHead,
    /// Closes with the head and part of the body sent.
    ClosesInTheBody,
    /// Answers, and closes the connection at the next request on it.
    AnswersOnce,
    /// Refuses, as a server that is starting does.
    Refuses,
}

struct Server {
    base: String,
    /// The first line of every request, and which connection it came on.
    asked: Arc<Mutex<Vec<(usize, String)>>>,
}

/// One request off a connection, whole: its first line, or `None` when the client closed.
fn read(stream: &mut TcpStream) -> Option<String> {
    let mut got = Vec::new();
    let mut piece = [0; 4096];
    loop {
        let head = got.windows(4).position(|four| four == b"\r\n\r\n");
        if let Some(head) = head {
            let text = String::from_utf8_lossy(&got[..head]).to_lowercase();
            let length = text.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse().ok()).unwrap_or(0);
            if got.len() >= head + 4 + length {
                return Some(String::from_utf8_lossy(&got).lines().next()?.to_string());
            }
        }
        match stream.read(&mut piece) {
            Ok(0) | Err(_) => return None,
            Ok(count) => got.extend_from_slice(&piece[..count]),
        }
    }
}

fn server(way: Way) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    std::thread::spawn(move || {
        for (number, stream) in listener.incoming().enumerate() {
            let (mut stream, log) = (stream.unwrap(), log.clone());
            std::thread::spawn(move || {
                let mut answered = false;
                while let Some(line) = read(&mut stream) {
                    log.lock().unwrap().push((number, line));
                    let said: &[u8] = match way {
                        Way::Answers => b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}",
                        Way::AnswersOnce if !answered => b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}",
                        Way::AnswersOnce | Way::Closes => b"",
                        Way::ClosesInTheHead => b"HTTP/1.1 200 OK\r\n",
                        Way::ClosesInTheBody => b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n{\"half\":",
                        Way::Refuses => b"HTTP/1.1 503 Not now\r\nContent-Length: 2\r\n\r\n{}",
                    };
                    let _ = stream.write_all(said);
                    answered = true;
                    if !matches!((way, said.is_empty()), (Way::Answers | Way::AnswersOnce | Way::Refuses, false)) {
                        return;
                    }
                }
            });
        }
    });
    Server { base, asked }
}

impl Server {
    fn request(&self, method: Method, again: bool) -> Request {
        let body = (method != Method::Get).then(|| b"{}".to_vec());
        Request { method, url: format!("{}/thing/", self.base), headers: vec![], body, timeout_seconds: 5, again }
    }

    fn connections(&self) -> Vec<usize> {
        self.asked.lock().unwrap().iter().map(|(number, _)| *number).collect()
    }
}

#[test]
fn a_request_that_may_goes_once_more_and_no_further() {
    // A server that never answers gets the request and one repeat, each on a connection of
    // its own, and the caller hears that there was no answer.
    for way in [Way::Closes, Way::ClosesInTheHead] {
        let server = server(way);
        assert!(Http::new().send(server.request(Method::Get, true)).is_err());
        assert_eq!(server.connections(), [0, 1]);
    }
    // One whose kept-open connection is closed when the next request comes gets that one
    // again, and answers it: nobody notices.
    let server = server(Way::AnswersOnce);
    let http = Http::new();
    for _ in 0..2 {
        assert_eq!(http.send(server.request(Method::Get, true)).unwrap().status, 200);
    }
    assert_eq!(server.connections(), [0, 0, 1]);
}

#[test]
fn a_request_that_may_not_goes_once() {
    for method in [Method::Post, Method::Put, Method::Get] {
        let server = server(Way::Closes);
        assert!(Http::new().send(server.request(method, false)).is_err());
        assert_eq!(server.connections(), [0]);
    }
}

#[test]
fn an_answer_is_never_asked_for_again() {
    // Not one that says no, and not one that breaks off once its head has come.
    let refusing = server(Way::Refuses);
    assert_eq!(Http::new().send(refusing.request(Method::Get, true)).unwrap().status, 503);
    assert_eq!(refusing.connections(), [0]);
    let breaking = server(Way::ClosesInTheBody);
    assert!(Http::new().send(breaking.request(Method::Get, true)).is_err());
    assert_eq!(breaking.connections(), [0]);
}

#[test]
fn a_connection_idle_for_a_while_is_not_used_again() {
    let server = server(Way::Answers);
    let http = Http::new();
    let send = || http.send(server.request(Method::Post, false)).unwrap();
    send();
    send();
    std::thread::sleep(Duration::from_millis(3300));
    send();
    assert_eq!(server.connections(), [0, 0, 1]);
}

#[test]
fn only_what_asks_and_what_ends_a_session_may_go_again() {
    // Every call of the library's that a server can close on, and how often it then goes.
    let server = server(Way::Closes);
    let mut api = Api::new(&server.base).unwrap();
    api.sign(Token::new("made-up"));
    let http = Http::new();
    let went = |sent: Result<(), Error>| {
        assert!(matches!(sent, Err(Error::Unreachable(_))), "{sent:?}");
        std::mem::take(&mut *server.asked.lock().unwrap()).len()
    };
    let done = |_| ();
    let parts = [(1, "00".to_string())];
    assert_eq!(went(api.release().send(&http).map(done)), 2);
    assert_eq!(went(api.current_session().send(&http).map(|_| ())), 2);
    assert_eq!(went(api.page("page1", 0.0).send(&http).map(|_| ())), 2);
    assert_eq!(went(api.end_session("session1").send(&http)), 2);
    assert_eq!(went(api.open_session().send(&http).map(|_| ())), 1);
    assert_eq!(went(api.new_page("session1", 1, 10).send(&http).map(|_| ())), 1);
    assert_eq!(went(api.submit_page("page1").send(&http)), 1);
    assert_eq!(went(api.register_bundle(10).send(&http).map(|_| ())), 1);
    assert_eq!(went(api.part_links("bundle1", &parts).send(&http).map(|_| ())), 1);
    assert_eq!(went(api.complete_bundle("bundle1").send(&http).map(|_| ())), 1);
    assert_eq!(went(api.poll_sign_in("made-up").send(&http).map(|_| ())), 1);
    // The links a page and a part are sent to, and the one a reply is fetched from.
    let link = |method: &str| serde_json::from_value(serde_json::json!({
        "method": method, "url": format!("{}/link", server.base), "headers": {}, "expires_at": "2030-01-01T00:00:00Z"
    })).unwrap();
    assert_eq!(went(blindapi::api::store(&link("PUT"), vec![1, 2]).unwrap().send(&http)), 1);
    assert_eq!(went(blindapi::api::fetch(&link("GET")).unwrap().send(&http).map(|_| ())), 2);
}
