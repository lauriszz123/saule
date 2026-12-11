//! `TcpStream` and `TcpListener`.
//!
//! A stream keeps what it has read but not yet handed out — the rest of a
//! chunk past the line `readLine` returned, what `readAll` has gathered so
//! far — so a call that parks and is made again carries on where it was.
//! A write that parks part-way leaves how much it has sent in its wait.

use std::io::{self, Read, Write};
use std::net::SocketAddr;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mio::net::{TcpListener, TcpStream};

use super::{
    bytes_value, closed, data_arg, io_fail, io_op, lookup, max_arg, object, poller, port_arg,
    seconds_arg, str_value, string_arg, timed_out, with,
};
use crate::park::{self, Interest, Wait};
use crate::value::{ForeignClass, Value};

const STREAM: &str = "TcpStream";
const LISTENER: &str = "TcpListener";

/// How much one read asks the socket for.
const CHUNK: usize = 64 * 1024;

pub(super) struct Stream {
    /// `None` once closed.
    sock: Option<TcpStream>,
    token: usize,
    peer: SocketAddr,
    local: SocketAddr,
    timeout: Option<Duration>,
    /// Read from the socket, not yet handed out.
    buffer: Vec<u8>,
    /// The other side has finished sending.
    eof: bool,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.close();
    }
}

impl Stream {
    fn new(sock: TcpStream, token: usize) -> io::Result<Stream> {
        Ok(Stream {
            peer: sock.peer_addr()?,
            local: sock.local_addr()?,
            sock: Some(sock),
            token,
            timeout: None,
            buffer: Vec::new(),
            eof: false,
        })
    }

    fn close(&mut self) {
        if let Some(mut sock) = self.sock.take() {
            poller::deregister(&mut sock, self.token);
        }
    }

    /// Read one chunk onto the end of the buffer; 0 at the end of the stream.
    fn fill(&mut self, what: &str, resumed: &mut park::Resumed) -> Result<usize, String> {
        let token = self.token;
        let timeout = self.timeout;
        let Some(sock) = self.sock.as_mut() else {
            return Err(closed(what));
        };
        let mut chunk = vec![0u8; CHUNK];
        let n = io_op(what, token, Interest::Read, timeout, resumed, || {
            sock.read(&mut chunk)
        })?;
        if n == 0 {
            self.eof = true;
        }
        self.buffer.extend_from_slice(&chunk[..n]);
        Ok(n)
    }
}

fn stream_class() -> Rc<ForeignClass> {
    thread_local! {
        static CLASS: Rc<ForeignClass> = super::class(STREAM, &[
            ("read", read),
            ("readLine", read_line),
            ("readAll", read_all),
            ("write", write),
            ("setTimeout", set_timeout),
            ("close", close),
            ("peer", peer),
            ("port", port),
        ]);
    }
    CLASS.with(Rc::clone)
}

fn listener_class() -> Rc<ForeignClass> {
    thread_local! {
        static CLASS: Rc<ForeignClass> = super::class(LISTENER, &[
            ("accept", accept),
            ("close", close_listener),
            ("port", listener_port),
        ]);
    }
    CLASS.with(Rc::clone)
}

/// A new stream's object, registered under `token`.
fn stream_value(what: &str, sock: TcpStream, token: usize) -> Result<Value, String> {
    let _ = sock.set_nodelay(true);
    match Stream::new(sock, token) {
        Ok(stream) => Ok(object(stream_class(), stream)),
        Err(e) => Err(io_fail(what, &e)),
    }
}

// ── Net.connect ─────────────────────────────────────────────────────────────

/// A connection being made, across the parks it takes.
struct Connecting {
    addrs: Vec<SocketAddr>,
    /// The address to try after the one in `sock`.
    next: usize,
    sock: Option<(TcpStream, usize)>,
    deadline: Option<Instant>,
    last: Option<io::Error>,
}

impl Connecting {
    fn drop_sock(&mut self) {
        if let Some((mut sock, token)) = self.sock.take() {
            poller::deregister(&mut sock, token);
        }
    }
}

/// `Net.connect(host, port, timeout?)`: each of the host's addresses in turn,
/// until one takes the connection.
pub(super) fn connect(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "Net.connect";
    let mut resumed = park::take_resumed();
    let mut late = resumed.timed_out;
    let mut c = match resumed.state::<Connecting>() {
        Some(c) => c,
        None => {
            let host = string_arg(WHAT, args, 0)?;
            let port = port_arg(WHAT, args, 1)?;
            let timeout = seconds_arg(WHAT, args, 2)?;
            Connecting {
                addrs: lookup(WHAT, &host, port)?,
                next: 0,
                sock: None,
                deadline: timeout.map(|t| Instant::now() + t),
                last: None,
            }
        }
    };
    let what = |c: &Connecting| {
        let at = c.next.saturating_sub(1).min(c.addrs.len() - 1);
        format!("connecting to {}", c.addrs[at])
    };
    loop {
        if c.sock.is_none() {
            let Some(addr) = c.addrs.get(c.next).copied() else {
                let e = c
                    .last
                    .take()
                    .unwrap_or_else(|| io::ErrorKind::ConnectionRefused.into());
                return Err(io_fail(&what(&c), &e));
            };
            c.next += 1;
            match TcpStream::connect(addr) {
                Ok(mut sock) => match poller::register(&mut sock) {
                    Ok(token) => {
                        // Not ready until the poller says so: nothing below
                        // can be asked before that (see `still_connecting`).
                        poller::clear(token, Interest::Write);
                        c.sock = Some((sock, token));
                    }
                    Err(e) => c.last = Some(e),
                },
                Err(e) => c.last = Some(e),
            }
            continue;
        }
        let (sock, token) = c.sock.as_ref().expect("checked above");
        let token = *token;
        // Made or refused, once the socket is writable; until then, on its
        // way.
        if poller::is_ready(token, Interest::Write) {
            match sock.take_error() {
                Ok(None) => {}
                Ok(Some(e)) | Err(e) => {
                    c.drop_sock();
                    c.last = Some(e);
                    continue;
                }
            }
            match sock.peer_addr() {
                Ok(_) => {
                    let (sock, token) = c.sock.take().expect("checked above");
                    return Ok(vec![stream_value(WHAT, sock, token)?]);
                }
                Err(e) if still_connecting(&e) => {}
                Err(e) => {
                    c.drop_sock();
                    c.last = Some(e);
                    continue;
                }
            }
        }
        if late {
            let message = timed_out(&what(&c));
            c.drop_sock();
            return Err(message);
        }
        poller::clear(token, Interest::Write);
        let mut wait = Wait {
            io: Some((token, Interest::Write)),
            deadline: c.deadline,
            state: None,
        };
        if park::can_park() {
            wait.state = Some(Box::new(c));
            return Err(park::request(wait));
        }
        late = !poller::wait(&wait);
    }
}

/// Whether `peer_addr` failing with `e` means the connection is still being
/// made.
///
/// Asked only once the poller has seen the socket writable, after
/// `take_error`. Before that, Windows answers `peer_addr` for a connection
/// that is about to be refused, which made `Net.connect` succeed to a port
/// nothing listened on.
fn still_connecting(e: &io::Error) -> bool {
    if e.kind() == io::ErrorKind::NotConnected {
        return true;
    }
    #[cfg(unix)]
    if e.raw_os_error() == Some(libc::EINPROGRESS) {
        return true;
    }
    false
}

// ── Net.listen and accept ───────────────────────────────────────────────────

pub(super) struct Listener {
    sock: Option<TcpListener>,
    token: usize,
    local: SocketAddr,
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(mut sock) = self.sock.take() {
            poller::deregister(&mut sock, self.token);
        }
    }
}

/// `Net.listen(host, port)`: a listener on the host's first address. Port 0
/// takes one that is free; `port()` says which.
pub(super) fn listen(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "Net.listen";
    let host = string_arg(WHAT, args, 0)?;
    let port = port_arg(WHAT, args, 1)?;
    let addr = lookup(WHAT, &host, port)?[0];
    let what = format!("listening on {addr}");
    let mut sock = TcpListener::bind(addr).map_err(|e| io_fail(&what, &e))?;
    let token = poller::register(&mut sock).map_err(|e| io_fail(&what, &e))?;
    let local = sock.local_addr().map_err(|e| io_fail(&what, &e))?;
    Ok(vec![object(
        listener_class(),
        Listener {
            sock: Some(sock),
            token,
            local,
        },
    )])
}

/// `listener.accept()`: the next connection.
fn accept(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "TcpListener.accept";
    let mut resumed = park::take_resumed();
    let (sock, _) = with(args, LISTENER, WHAT, |l: &mut Listener| {
        let token = l.token;
        let Some(sock) = l.sock.as_ref() else {
            return Err(closed(WHAT));
        };
        io_op(WHAT, token, Interest::Read, None, &mut resumed, || {
            sock.accept()
        })
    })?;
    let mut sock = sock;
    let token = poller::register(&mut sock).map_err(|e| io_fail(WHAT, &e))?;
    Ok(vec![stream_value(WHAT, sock, token)?])
}

fn close_listener(args: &[Value]) -> Result<Vec<Value>, String> {
    with(args, LISTENER, "TcpListener.close", |l: &mut Listener| {
        if let Some(mut sock) = l.sock.take() {
            poller::deregister(&mut sock, l.token);
        }
        Ok(Vec::new())
    })
}

fn listener_port(args: &[Value]) -> Result<Vec<Value>, String> {
    with(args, LISTENER, "TcpListener.port", |l: &mut Listener| {
        Ok(vec![Value::Int(i64::from(l.local.port()))])
    })
}

// ── Reading ─────────────────────────────────────────────────────────────────

/// `stream.read(max?)`: what has arrived, up to `max` bytes, waiting for
/// something if nothing has; `nil` at the end of the stream.
fn read(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "TcpStream.read";
    let mut resumed = park::take_resumed();
    let max = max_arg(WHAT, args, 1)?;
    with(args, STREAM, WHAT, |s: &mut Stream| {
        if s.buffer.is_empty() && !s.eof {
            s.fill(WHAT, &mut resumed)?;
        }
        if s.buffer.is_empty() {
            return Ok(vec![Value::Nil]);
        }
        let n = max.min(s.buffer.len());
        let out: Vec<u8> = s.buffer.drain(..n).collect();
        Ok(vec![bytes_value(out)])
    })
}

/// `stream.readLine()`: the next line, without its `\n` or `\r\n`; at the
/// end of the stream what is left, and then `nil`.
fn read_line(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "TcpStream.readLine";
    let mut resumed = park::take_resumed();
    with(args, STREAM, WHAT, |s: &mut Stream| {
        let mut searched = 0;
        loop {
            if let Some(at) = s.buffer[searched..].iter().position(|&b| b == b'\n') {
                let end = searched + at;
                let mut line: Vec<u8> = s.buffer.drain(..=end).collect();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(vec![str_value(String::from_utf8_lossy(&line))]);
            }
            if s.eof {
                if s.buffer.is_empty() {
                    return Ok(vec![Value::Nil]);
                }
                let rest = std::mem::take(&mut s.buffer);
                return Ok(vec![str_value(String::from_utf8_lossy(&rest))]);
            }
            searched = s.buffer.len();
            s.fill(WHAT, &mut resumed)?;
        }
    })
}

/// `stream.readAll()`: everything up to the end of the stream.
fn read_all(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "TcpStream.readAll";
    let mut resumed = park::take_resumed();
    with(args, STREAM, WHAT, |s: &mut Stream| {
        while !s.eof {
            s.fill(WHAT, &mut resumed)?;
        }
        Ok(vec![bytes_value(std::mem::take(&mut s.buffer))])
    })
}

// ── Writing ─────────────────────────────────────────────────────────────────

/// `stream.write(data)`: all of it, waiting while the other side is slow.
fn write(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "TcpStream.write";
    let mut resumed = park::take_resumed();
    let data = data_arg(WHAT, args, 1)?;
    with(args, STREAM, WHAT, |s: &mut Stream| {
        let (mut sent, deadline) = resumed
            .state::<(usize, Option<Instant>)>()
            .unwrap_or_else(|| (0, s.timeout.map(|t| Instant::now() + t)));
        let mut late = resumed.timed_out;
        let token = s.token;
        let Some(sock) = s.sock.as_mut() else {
            return Err(closed(WHAT));
        };
        while sent < data.len() {
            match sock.write(&data[sent..]) {
                Ok(0) => return Err(io_fail(WHAT, &io::ErrorKind::WriteZero.into())),
                Ok(n) => sent += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    poller::clear(token, Interest::Write);
                    if late {
                        return Err(timed_out(WHAT));
                    }
                    let mut wait = Wait {
                        io: Some((token, Interest::Write)),
                        deadline,
                        state: None,
                    };
                    if park::can_park() {
                        wait.state = Some(Box::new((sent, deadline)));
                        return Err(park::request(wait));
                    }
                    late = !poller::wait(&wait);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(io_fail(WHAT, &e)),
            }
        }
        Ok(Vec::new())
    })
}

// ── The rest ────────────────────────────────────────────────────────────────

/// `stream.setTimeout(seconds?)`: how long one read or write may wait for
/// the other side before failing with a `NetError` of kind `"timeout"`.
/// `nil` waits for as long as it takes.
fn set_timeout(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "TcpStream.setTimeout";
    let timeout = seconds_arg(WHAT, args, 1)?;
    with(args, STREAM, WHAT, |s: &mut Stream| {
        s.timeout = timeout;
        Ok(Vec::new())
    })
}

fn close(args: &[Value]) -> Result<Vec<Value>, String> {
    with(args, STREAM, "TcpStream.close", |s: &mut Stream| {
        s.close();
        Ok(Vec::new())
    })
}

/// `stream.peer()`: the other side's address, as `"127.0.0.1:8080"`.
fn peer(args: &[Value]) -> Result<Vec<Value>, String> {
    with(args, STREAM, "TcpStream.peer", |s: &mut Stream| {
        Ok(vec![str_value(s.peer.to_string())])
    })
}

/// `stream.port()`: this side's port.
fn port(args: &[Value]) -> Result<Vec<Value>, String> {
    with(args, STREAM, "TcpStream.port", |s: &mut Stream| {
        Ok(vec![Value::Int(i64::from(s.local.port()))])
    })
}
