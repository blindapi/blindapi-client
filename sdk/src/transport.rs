//! The one thing the library asks of its surroundings to reach the network: send this
//! request, give back the answer. Everything else in the core works on bytes, so the same
//! code runs where requests are made another way (a browser's own, in a WebAssembly build).

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Delete,
}

impl Method {
    pub fn name(&self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
        }
    }
}

/// One request. Its address and headers can carry what signs it (an account's token, a
/// link's own), so its `Debug` output has neither.
#[derive(Clone, PartialEq)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// How long the answer may take: a call that waits for news says so here.
    pub timeout_seconds: u32,
    /// Whether the request may be sent once more when its connection turned out to be closed
    /// before an answer had begun: a server closes a kept-open connection when it likes, and
    /// a request can be on its way into it just then. False unless [`crate::api`] says
    /// otherwise, which it does for what asks and changes nothing and for ending a session;
    /// never for what registers, sends or collects something.
    ///
    /// An answer has begun once its status line and headers are complete. Before that, such a
    /// request may be repeated once, on a new connection; after that, never, whatever became
    /// of the body, and never after a timeout. So nothing the device has read or decided can
    /// lead to a repeat. The repeating is the transport's to do. One that ignores this field
    /// is correct too, only less patient.
    pub again: bool,
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size = self.body.as_ref().map_or(0, Vec::len);
        write!(f, "Request({}, {size} bytes)", self.method.name())
    }
}

/// The most an answer may weigh, in bytes: above any page's reply and any model file. A
/// transport stops reading there, and the request got no answer.
pub const ANSWER_BYTES: u64 = 1 << 30;

#[derive(Clone, PartialEq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Response({}, {} bytes)", self.status, self.body.len())
    }
}

impl Response {
    /// A header by name, whatever its case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Sends a request and returns the answer, whatever its status. `Err` is for a request
/// that got no answer at all (no connection, a timeout), with words for the user.
///
/// An implementation follows no redirects, adds no account or cookie of its own, and sends
/// `Content-Length` with a body: a storage link accepts exactly the request it was made
/// for.
pub trait Transport {
    fn send(&self, request: Request) -> Result<Response, String>;
}

impl<T: Transport + ?Sized> Transport for &T {
    fn send(&self, request: Request) -> Result<Response, String> {
        (**self).send(request)
    }
}

impl<T: Transport + ?Sized> Transport for Box<T> {
    fn send(&self, request: Request) -> Result<Response, String> {
        (**self).send(request)
    }
}

/// The same for surroundings that cannot wait where they stand (a browser: its requests are
/// promises): the answer is a future. The library's own calls are written once, over this
/// ([`crate::Core`]); a [`Transport`] is one of these whose answer is there at once, which
/// is what lets the blocking [`crate::Device`] run the same calls to their end.
pub trait AsyncTransport {
    fn send(&self, request: Request) -> impl std::future::Future<Output = Result<Response, String>>;
}

impl<T: Transport + ?Sized> AsyncTransport for T {
    async fn send(&self, request: Request) -> Result<Response, String> {
        Transport::send(self, request)
    }
}
