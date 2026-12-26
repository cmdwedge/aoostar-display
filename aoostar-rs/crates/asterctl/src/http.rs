// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 cmdwedge

//! Minimal HTTP/1.1 server for the embedded WebUI.
//!
//! The server runs in the same process as the display controller: a misbehaving client must neither
//! be able to block it nor to exhaust its resources. Therefore, the size and duration of a request
//! and the number of connections are limited. Every connection handles exactly one request.

use log::{debug, error, warn};
use std::collections::HashMap;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MAX_HEADERS: usize = 64;
const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_BODY_BYTES: usize = 64 * 1024;

/// Maximum time and data for discarding the remaining data of a rejected request.
const LINGER_TIMEOUT: Duration = Duration::from_secs(2);
const LINGER_MAX_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Limits {
    /// Maximum time to receive a complete request.
    pub request_timeout: Duration,
    /// Maximum time to send a complete response.
    pub response_timeout: Duration,
    pub max_connections: usize,
    /// Lower than `max_connections`, so that a single client can't lock out all others.
    pub max_connections_per_client: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(10),
            response_timeout: Duration::from_secs(30),
            max_connections: 128,
            max_connections_per_client: 32,
        }
    }
}

#[derive(Debug)]
pub struct Request {
    pub method: String,
    /// Path without query string
    pub path: String,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    /// Get the first header value with the given case-insensitive name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.header_values(name).next()
    }

    pub fn header_values<'a, 'n>(
        &'a self,
        name: &'n str,
    ) -> impl Iterator<Item = &'a str> + use<'a, 'n> {
        self.headers
            .iter()
            .filter(move |(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Debug)]
pub struct Response {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type", content_type.to_string())],
            body: body.into(),
        }
    }

    pub fn text(status: u16, message: impl Into<String>) -> Self {
        Self::new(status, "text/plain; charset=utf-8", message.into())
    }

    /// Add a header. The value must not contain external data.
    pub fn with_header(mut self, name: &'static str, value: &str) -> Self {
        self.headers.push((name, value.to_string()));
        self
    }
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

/// Limits the total duration of all read or write operations. A socket timeout alone isn't sufficient:
/// it starts again with every received byte.
struct DeadlineStream<'a> {
    stream: &'a TcpStream,
    deadline: Instant,
}

impl<'a> DeadlineStream<'a> {
    fn new(stream: &'a TcpStream, timeout: Duration) -> Self {
        Self {
            stream,
            deadline: Instant::now() + timeout,
        }
    }

    fn remaining(&self) -> io::Result<Duration> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        Ok(remaining)
    }
}

/// An expired socket timeout is reported as `WouldBlock` on Linux.
fn map_timeout(e: io::Error) -> io::Error {
    match e.kind() {
        ErrorKind::WouldBlock => ErrorKind::TimedOut.into(),
        _ => e,
    }
}

impl Read for DeadlineStream<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.remaining()?))?;
        self.stream.read(buf).map_err(map_timeout)
    }
}

impl Write for DeadlineStream<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.remaining()?))?;
        self.stream.write(buf).map_err(map_timeout)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

enum RequestError {
    /// The connection is closed or broken, no response is possible.
    Disconnected,
    Rejected(Response),
}

impl From<io::Error> for RequestError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            ErrorKind::TimedOut => Self::Rejected(Response::text(408, "Request timeout")),
            _ => Self::Disconnected,
        }
    }
}

fn reject<T>(status: u16, message: &str) -> Result<T, RequestError> {
    Err(RequestError::Rejected(Response::text(status, message)))
}

/// Returns the request without body and the header length, or `None` if the header is not complete.
fn parse_header(data: &[u8]) -> Result<Option<(Request, usize)>, RequestError> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut parsed = httparse::Request::new(&mut headers);
    let header_len = match parsed.parse(data) {
        Ok(httparse::Status::Complete(len)) => len,
        Ok(httparse::Status::Partial) => return Ok(None),
        Err(httparse::Error::TooManyHeaders) => return reject(431, "Too many headers"),
        Err(e) => return reject(400, &format!("Invalid request: {e}")),
    };

    let target = parsed.path.unwrap_or_default();
    let request = Request {
        method: parsed.method.unwrap_or_default().to_string(),
        path: target.split('?').next().unwrap_or_default().to_string(),
        headers: parsed
            .headers
            .iter()
            .map(|h| {
                let value = String::from_utf8_lossy(h.value).trim().to_string();
                (h.name.to_string(), value)
            })
            .collect(),
        body: Vec::new(),
    };
    Ok(Some((request, header_len)))
}

/// Verify and return the announced length of the request body.
fn body_length(request: &Request) -> Result<usize, RequestError> {
    if request.header("Transfer-Encoding").is_some() {
        return reject(501, "Transfer-Encoding is not supported");
    }
    let mut lengths = request.header_values("Content-Length");
    let Some(length) = lengths.next() else {
        return Ok(0);
    };
    if lengths.next().is_some() || length.is_empty() || !length.bytes().all(|b| b.is_ascii_digit())
    {
        return reject(400, "Invalid Content-Length");
    }
    // a parse error is an overflow
    match length.parse::<usize>() {
        Ok(length) if length <= MAX_BODY_BYTES => Ok(length),
        _ => reject(413, "Request body exceeds 64 KB limit"),
    }
}

fn read_request(stream: &TcpStream, timeout: Duration) -> Result<Request, RequestError> {
    let mut reader = DeadlineStream::new(stream, timeout);
    let mut data = Vec::with_capacity(1024);
    let mut chunk = [0; 4096];

    let (mut request, header_len) = loop {
        let len = reader.read(&mut chunk)?;
        if len == 0 {
            return Err(RequestError::Disconnected);
        }
        data.extend_from_slice(&chunk[..len]);
        if let Some(result) = parse_header(&data)? {
            break result;
        }
        if data.len() >= MAX_HEADER_BYTES {
            return reject(431, "Request header is too large");
        }
    };

    let body_len = body_length(&request)?;
    let mut body = data.split_off(header_len);
    body.truncate(body_len);
    if body.len() < body_len {
        if request
            .header("Expect")
            .is_some_and(|v| v.eq_ignore_ascii_case("100-continue"))
        {
            DeadlineStream::new(stream, timeout).write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
        }
        let received = body.len();
        body.resize(body_len, 0);
        reader.read_exact(&mut body[received..])?;
    }
    request.body = body;

    Ok(request)
}

fn write_response(
    stream: &TcpStream,
    timeout: Duration,
    response: &Response,
    send_body: bool,
) -> io::Result<()> {
    let mut data = format!(
        "HTTP/1.1 {} {}\r\nConnection: close\r\nContent-Length: {}\r\n",
        response.status,
        reason_phrase(response.status),
        response.body.len()
    );
    for (name, value) in &response.headers {
        data.push_str(&format!("{name}: {value}\r\n"));
    }
    data.push_str("\r\n");

    let mut data = data.into_bytes();
    if send_body {
        data.extend_from_slice(&response.body);
    }
    DeadlineStream::new(stream, timeout).write_all(&data)
}

/// Closing a connection with unread data resets it, and the client might not receive the response.
fn discard_remaining_data(stream: &TcpStream) {
    if stream.shutdown(Shutdown::Write).is_err() {
        return;
    }
    let mut reader = DeadlineStream::new(stream, LINGER_TIMEOUT);
    let mut chunk = [0; 4096];
    let mut total = 0;
    while total < LINGER_MAX_BYTES {
        match reader.read(&mut chunk) {
            Ok(len) if len > 0 => total += len,
            _ => break,
        }
    }
}

fn handle_connection(stream: &TcpStream, limits: &Limits, handler: &impl Fn(&Request) -> Response) {
    let result = match read_request(stream, limits.request_timeout) {
        Ok(request) => {
            let response = handler(&request);
            let send_body = request.method != "HEAD";
            write_response(stream, limits.response_timeout, &response, send_body)
        }
        Err(RequestError::Rejected(response)) => {
            let result = write_response(stream, limits.response_timeout, &response, true);
            discard_remaining_data(stream);
            result
        }
        Err(RequestError::Disconnected) => Ok(()),
    };
    if let Err(e) = result {
        debug!("Failed to send HTTP response: {e}");
    }
}

/// Number of open connections of every client.
#[derive(Default)]
struct Connections(Mutex<HashMap<IpAddr, usize>>);

/// Unregisters the connection when dropped, even if the handler panics.
struct ConnectionGuard {
    connections: Arc<Connections>,
    client: IpAddr,
}

impl Connections {
    /// Returns `None` if there are too many connections.
    fn register(self: &Arc<Self>, client: IpAddr, limits: &Limits) -> Option<ConnectionGuard> {
        let mut clients = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let total: usize = clients.values().sum();
        let count = clients.get(&client).copied().unwrap_or_default();
        if total >= limits.max_connections || count >= limits.max_connections_per_client {
            return None;
        }
        clients.insert(client, count + 1);
        Some(ConnectionGuard {
            connections: self.clone(),
            client,
        })
    }
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        let mut clients = self.connections.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = clients.get_mut(&self.client) {
            *count -= 1;
            if *count == 0 {
                clients.remove(&self.client);
            }
        }
    }
}

/// Accept and handle connections. Every connection is handled in its own thread.
///
/// Never returns.
pub fn serve(
    listener: TcpListener,
    limits: Limits,
    handler: impl Fn(&Request) -> Response + Send + Sync + 'static,
) {
    let limits = Arc::new(limits);
    let handler = Arc::new(handler);
    let connections = Arc::new(Connections::default());

    loop {
        let (stream, addr) = match listener.accept() {
            Ok(connection) => connection,
            Err(e) => {
                // e.g. too many open files, or an already closed connection
                warn!("Failed to accept HTTP connection: {e}");
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        };

        let Some(guard) = connections.register(addr.ip(), &limits) else {
            debug!("Too many HTTP connections, rejecting {addr}");
            // Doesn't block: the send buffer of a new connection is empty. The response is best effort,
            // the client might only see a reset: waiting for its data would block other clients.
            let response = Response::text(503, "Too many connections");
            let _ = write_response(&stream, Duration::from_millis(100), &response, true);
            continue;
        };

        let (limits, handler) = (limits.clone(), handler.clone());
        let task = move || {
            let _guard = guard;
            handle_connection(&stream, &limits, handler.as_ref());
        };
        if let Err(e) = thread::Builder::new().name("http".into()).spawn(task) {
            error!("Failed to start HTTP connection thread: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    /// Echoes method, path and body.
    fn start(limits: Limits) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            serve(listener, limits, |request| {
                if request.path == "/panic" {
                    panic!("test");
                }
                if request.path == "/large" {
                    return Response::new(200, "text/plain", vec![b'x'; 32 * 1024 * 1024]);
                }
                let body = String::from_utf8_lossy(&request.body);
                Response::text(200, format!("{} {} {body}", request.method, request.path))
            })
        });
        addr
    }

    fn short_limits() -> Limits {
        Limits {
            request_timeout: Duration::from_millis(300),
            response_timeout: Duration::from_millis(300),
            max_connections: 8,
            max_connections_per_client: 4,
        }
    }

    fn connect(addr: SocketAddr, data: &[u8]) -> TcpStream {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(data).unwrap();
        stream
    }

    fn response(mut stream: TcpStream) -> String {
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        String::from_utf8(response).unwrap()
    }

    fn send(addr: SocketAddr, data: &str) -> String {
        response(connect(addr, data.as_bytes()))
    }

    #[test]
    fn test_requests() {
        let addr = start(Limits::default());
        let get = send(addr, "GET /foo?bar=1 HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(get.starts_with("HTTP/1.1 200 OK\r\n"), "{get}");
        assert!(get.ends_with("\r\n\r\nGET /foo "), "{get}");

        // data after the announced length is ignored
        let post = send(addr, "POST / HTTP/1.1\r\ncontent-length: 3\r\n\r\nabcdef");
        assert!(post.ends_with("\r\n\r\nPOST / abc"), "{post}");

        let head = send(addr, "HEAD / HTTP/1.1\r\n\r\n");
        assert!(head.ends_with("\r\n\r\n"), "{head}");

        // split into multiple packets
        let mut stream = connect(addr, b"POST / HT");
        for part in ["TP/1.1\r\nContent-Le", "ngth: 4\r\n\r", "\na", "bcd"] {
            thread::sleep(Duration::from_millis(20));
            stream.write_all(part.as_bytes()).unwrap();
        }
        assert!(response(stream).ends_with("\r\n\r\nPOST / abcd"));
    }

    #[test]
    fn test_expect_continue() {
        let addr = start(Limits::default());
        let mut stream = connect(
            addr,
            b"POST / HTTP/1.1\r\nContent-Length: 2\r\nExpect: 100-continue\r\n\r\n",
        );
        let mut buf = [0; 25];
        stream.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"HTTP/1.1 100 Continue\r\n\r\n");
        stream.write_all(b"ok").unwrap();
        assert!(response(stream).ends_with("POST / ok"));
    }

    #[test]
    fn test_invalid_requests() {
        let addr = start(Limits::default());
        for (status, request) in [
            (400, "foobar\r\n\r\n".to_string()),
            // must neither allocate the announced size nor wait for the data
            (
                413,
                "POST / HTTP/1.1\r\nContent-Length: 200000000000000\r\n\r\n".into(),
            ),
            (
                413,
                format!("POST / HTTP/1.1\r\nContent-Length: {}9\r\n\r\n", u64::MAX),
            ),
            (400, "POST / HTTP/1.1\r\nContent-Length: -1\r\n\r\n".into()),
            (
                400,
                "POST / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab".into(),
            ),
            (
                501,
                "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n".into(),
            ),
            (
                431,
                format!(
                    "GET / HTTP/1.1\r\nA: {}\r\n\r\n",
                    "a".repeat(MAX_HEADER_BYTES)
                ),
            ),
            (
                431,
                format!(
                    "GET / HTTP/1.1\r\n{}\r\n",
                    "A: b\r\n".repeat(MAX_HEADERS + 1)
                ),
            ),
        ] {
            let stream = connect(addr, request.as_bytes());
            stream.shutdown(Shutdown::Write).unwrap();
            let response = response(stream);
            assert!(
                response.starts_with(&format!("HTTP/1.1 {status} ")),
                "{response}"
            );
        }
    }

    #[test]
    fn test_handler_panic_releases_connection() {
        let addr = start(short_limits());
        for _ in 0..10 {
            assert_eq!(send(addr, "GET /panic HTTP/1.1\r\n\r\n"), "");
        }
        assert!(send(addr, "GET / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200"));
    }

    #[test]
    fn test_stalled_requests_are_closed() {
        let addr = start(short_limits());
        for request in [
            "",
            "GET / HT",
            "GET / HTTP/1.1\r\nHost: x\r\n",
            "POST / HTTP/1.1\r\nContent-Length: 5000\r\n\r\n{",
        ] {
            let started = Instant::now();
            let response = response(connect(addr, request.as_bytes()));
            assert!(response.starts_with("HTTP/1.1 408 "), "{response}");
            assert!(started.elapsed() < Duration::from_secs(2));
        }
    }

    #[test]
    fn test_slowly_sent_request_is_closed() {
        let addr = start(short_limits());
        let mut stream = connect(addr, b"POST / HTTP/1.1\r\nContent-Length: 5000\r\n\r\n");
        let mut reader = stream.try_clone().unwrap();
        // every single read is successful
        let sender = thread::spawn(move || {
            for _ in 0..100 {
                if stream.write_all(b"a").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        let started = Instant::now();
        let mut buf = [0; 13];
        reader.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"HTTP/1.1 408 ");
        assert!(started.elapsed() < Duration::from_secs(1));
        sender.join().unwrap();
    }

    #[test]
    fn test_client_not_reading_response_is_closed() {
        let addr = start(Limits {
            max_connections_per_client: 1,
            ..short_limits()
        });
        let _stalled = connect(addr, b"GET /large HTTP/1.1\r\n\r\n");
        thread::sleep(Duration::from_millis(50));
        let mut rejected = String::new();
        let _ = connect(addr, b"GET / HTTP/1.1\r\n\r\n").read_to_string(&mut rejected);
        assert!(!rejected.starts_with("HTTP/1.1 200"), "{rejected}");
        thread::sleep(Duration::from_millis(600));
        assert!(send(addr, "GET / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200"));
    }

    #[test]
    fn test_connection_limits() {
        let connections = Arc::new(Connections::default());
        let limits = short_limits();
        let ip = |nr: u8| IpAddr::from([192, 168, 1, nr]);

        // one client can only use its share
        let mut guards: Vec<_> = (0..4)
            .map(|_| connections.register(ip(1), &limits).unwrap())
            .collect();
        assert!(connections.register(ip(1), &limits).is_none());
        guards.extend((0..4).map(|_| connections.register(ip(2), &limits).unwrap()));
        assert!(connections.register(ip(3), &limits).is_none());

        guards.pop();
        assert!(connections.register(ip(3), &limits).is_some());
        guards.clear();
        assert!(connections.0.lock().unwrap().is_empty());
    }
}
