//! `UdpSocket`: datagrams, each sent and received whole.

use std::net::SocketAddr;
use std::rc::Rc;
use std::time::Duration;

use mio::net::UdpSocket;

use super::{
    bytes_value, closed, data_arg, fail, io_fail, io_op, lookup, max_arg, object, poller, port_arg,
    seconds_arg, str_value, string_arg, with,
};
use crate::park::{self, Interest};
use crate::value::{ForeignClass, Value};

const SOCKET: &str = "UdpSocket";

/// The largest datagram UDP can carry.
const DATAGRAM_MAX: usize = 64 * 1024;

pub(super) struct Socket {
    /// `None` once closed.
    sock: Option<UdpSocket>,
    token: usize,
    local: SocketAddr,
    timeout: Option<Duration>,
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.close();
    }
}

impl Socket {
    fn close(&mut self) {
        if let Some(mut sock) = self.sock.take() {
            poller::deregister(&mut sock, self.token);
        }
    }
}

fn socket_class() -> Rc<ForeignClass> {
    thread_local! {
        static CLASS: Rc<ForeignClass> = super::class(SOCKET, &[
            ("sendTo", send_to),
            ("receive", receive),
            ("setTimeout", set_timeout),
            ("close", close),
            ("port", port),
        ]);
    }
    CLASS.with(Rc::clone)
}

/// `Net.udp(host?, port?)`: a socket bound to `host` and `port`, or, with
/// neither, to any free port on every IPv4 address.
pub(super) fn bind(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "Net.udp";
    let (host, port) = if args.is_empty() {
        ("0.0.0.0".to_string(), 0)
    } else {
        (string_arg(WHAT, args, 0)?, port_arg(WHAT, args, 1)?)
    };
    let addr = lookup(WHAT, &host, port)?[0];
    let what = format!("binding to {addr}");
    let mut sock = UdpSocket::bind(addr).map_err(|e| io_fail(&what, &e))?;
    let token = poller::register(&mut sock).map_err(|e| io_fail(&what, &e))?;
    let local = sock.local_addr().map_err(|e| io_fail(&what, &e))?;
    Ok(vec![object(
        socket_class(),
        Socket {
            sock: Some(sock),
            token,
            local,
            timeout: None,
        },
    )])
}

/// `socket.sendTo(data, host, port)`: one datagram.
fn send_to(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "UdpSocket.sendTo";
    let mut resumed = park::take_resumed();
    let data = data_arg(WHAT, args, 1)?;
    let host = string_arg(WHAT, args, 2)?;
    let port = port_arg(WHAT, args, 3)?;
    with(args, SOCKET, WHAT, |s: &mut Socket| {
        // An address the socket can reach: one of its own family.
        let addrs = lookup(WHAT, &host, port)?;
        let Some(to) = addrs
            .iter()
            .find(|a| a.is_ipv4() == s.local.is_ipv4())
            .copied()
        else {
            let family = if s.local.is_ipv4() { "IPv4" } else { "IPv6" };
            return Err(fail(
                "notFound",
                format!("{WHAT}: `{host}` has no {family} address, which this socket sends from"),
            ));
        };
        let (token, timeout) = (s.token, s.timeout);
        let Some(sock) = s.sock.as_ref() else {
            return Err(closed(WHAT));
        };
        let what = format!("sending to {to}");
        let sent = io_op(&what, token, Interest::Write, timeout, &mut resumed, || {
            sock.send_to(&data, to)
        })?;
        if sent < data.len() {
            return Err(fail(
                "other",
                format!("{what}: only {sent} of {} bytes went out", data.len()),
            ));
        }
        Ok(Vec::new())
    })
}

/// `socket.receive(max?)`: the next datagram, up to `max` bytes of it, and
/// the address and port it came from.
fn receive(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "UdpSocket.receive";
    let mut resumed = park::take_resumed();
    let max = max_arg(WHAT, args, 1)?;
    with(args, SOCKET, WHAT, |s: &mut Socket| {
        let (token, timeout) = (s.token, s.timeout);
        let Some(sock) = s.sock.as_ref() else {
            return Err(closed(WHAT));
        };
        // Room for any datagram, then cut to `max`. Unix truncates a
        // datagram that does not fit, but Windows fails the receive
        // (WSAEMSGSIZE) and says nothing of who sent it.
        let mut buf = vec![0u8; DATAGRAM_MAX];
        let (n, from) = io_op(WHAT, token, Interest::Read, timeout, &mut resumed, || {
            sock.recv_from(&mut buf)
        })?;
        buf.truncate(n.min(max));
        Ok(vec![
            bytes_value(buf),
            str_value(from.ip().to_string()),
            Value::Int(i64::from(from.port())),
        ])
    })
}

/// `socket.setTimeout(seconds?)`: how long one `receive` or `sendTo` may
/// wait; `nil` for as long as it takes.
fn set_timeout(args: &[Value]) -> Result<Vec<Value>, String> {
    const WHAT: &str = "UdpSocket.setTimeout";
    let timeout = seconds_arg(WHAT, args, 1)?;
    with(args, SOCKET, WHAT, |s: &mut Socket| {
        s.timeout = timeout;
        Ok(Vec::new())
    })
}

fn close(args: &[Value]) -> Result<Vec<Value>, String> {
    with(args, SOCKET, "UdpSocket.close", |s: &mut Socket| {
        s.close();
        Ok(Vec::new())
    })
}

fn port(args: &[Value]) -> Result<Vec<Value>, String> {
    with(args, SOCKET, "UdpSocket.port", |s: &mut Socket| {
        Ok(vec![Value::Int(i64::from(s.local.port()))])
    })
}
