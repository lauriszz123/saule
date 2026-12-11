//! The one place a thread waits on its sockets.
//!
//! Every socket `Net` makes is registered once, when it is made, on this
//! thread's `mio::Poll`, under a token of its own. Whatever waits — the
//! scheduler for all of its parked tasks, or one call waiting where it is,
//! outside every task — waits here, and every event, for whichever socket,
//! is written down as that socket being ready to read or to write.
//!
//! `mio` reports an *edge*: that a socket became ready, once, not that it
//! still is. So readiness is a flag per socket and direction. An operation
//! that finds nothing to do ([`clear`], on `WouldBlock`) lowers the flag
//! before anyone waits, and the next event raises it. Nothing can be missed
//! in between: one thread does both, and an edge that comes after the
//! `WouldBlock` is still queued in the kernel for the next poll. A flag
//! raised by an older event costs at most one call that finds nothing again.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::time::{Duration, Instant};

use mio::event::Source;
use mio::{Events, Poll, Token};

use crate::park::{Interest, Wait};

/// What has been seen of one socket since its last `WouldBlock`.
#[derive(Default, Clone, Copy)]
struct Ready {
    read: bool,
    write: bool,
}

struct Poller {
    poll: Poll,
    events: Events,
    ready: HashMap<usize, Ready>,
    next: usize,
}

thread_local! {
    static POLLER: RefCell<Option<Poller>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Poller) -> io::Result<R>) -> io::Result<R> {
    POLLER.with(|p| {
        let mut p = p.borrow_mut();
        if p.is_none() {
            *p = Some(Poller {
                poll: Poll::new()?,
                events: Events::with_capacity(256),
                ready: HashMap::new(),
                next: 1,
            });
        }
        f(p.as_mut().expect("made above"))
    })
}

/// Register `source` for both directions, returning its token. A new
/// socket counts as ready both ways: nothing has been tried on it yet.
pub(crate) fn register(source: &mut impl Source) -> io::Result<usize> {
    with(|p| {
        let token = p.next;
        p.next += 1;
        p.poll.registry().register(
            source,
            Token(token),
            mio::Interest::READABLE | mio::Interest::WRITABLE,
        )?;
        p.ready.insert(
            token,
            Ready {
                read: true,
                write: true,
            },
        );
        Ok(token)
    })
}

/// Take `source` off the poll as it is closed.
pub(crate) fn deregister(source: &mut impl Source, token: usize) {
    let _ = with(|p| {
        p.ready.remove(&token);
        p.poll.registry().deregister(source)
    });
}

/// The socket at `token` had nothing to do in direction `interest`: wait
/// for an event before trying again.
pub(crate) fn clear(token: usize, interest: Interest) {
    let _ = with(|p| {
        if let Some(r) = p.ready.get_mut(&token) {
            match interest {
                Interest::Read => r.read = false,
                Interest::Write => r.write = false,
            }
        }
        Ok(())
    });
}

/// Whether the socket at `token` may have something to do in direction
/// `interest`. A socket no longer registered counts as ready: trying it
/// reports that it is closed.
pub(crate) fn is_ready(token: usize, interest: Interest) -> bool {
    with(|p| {
        Ok(p.ready.get(&token).is_none_or(|r| match interest {
            Interest::Read => r.read,
            Interest::Write => r.write,
        }))
    })
    .unwrap_or(true)
}

/// Wait for one round of events, for no longer than `timeout` (for ever
/// with `None`), and write them down.
pub(crate) fn poll_once(timeout: Option<Duration>) -> io::Result<()> {
    with(|p| {
        match p.poll.poll(&mut p.events, timeout) {
            Ok(()) => {}
            // A signal arrived: the round is over, with nothing seen.
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(()),
            Err(e) => return Err(e),
        }
        for event in p.events.iter() {
            let Some(r) = p.ready.get_mut(&event.token().0) else {
                continue;
            };
            // A socket that closed or failed is ready both ways: the next
            // operation on it is what says so.
            let broken = event.is_error() || event.is_read_closed() || event.is_write_closed();
            r.read |= event.is_readable() || broken;
            r.write |= event.is_writable() || broken;
        }
        Ok(())
    })
}

/// Whether `wait` is ready now: its socket is, or, with none, its deadline
/// has passed.
pub(crate) fn ready_now(wait: &Wait) -> bool {
    match wait.io {
        Some((token, interest)) => is_ready(token, interest),
        None => wait.deadline.is_none_or(|d| Instant::now() >= d),
    }
}

/// Wait where the call is for `wait`. `true` once its socket is ready (or,
/// with no socket, its time has come), `false` when its deadline passed
/// first.
pub(crate) fn wait(wait: &Wait) -> bool {
    loop {
        if let Some((token, interest)) = wait.io
            && is_ready(token, interest)
        {
            return true;
        }
        let timeout = match wait.deadline {
            Some(d) => {
                let now = Instant::now();
                if now >= d {
                    return wait.io.is_none();
                }
                Some(d - now)
            }
            None => None,
        };
        if wait.io.is_none() {
            std::thread::sleep(timeout.unwrap_or_default());
            return true;
        }
        if poll_once(timeout).is_err() {
            // The poll itself failed: let the operation run again, and
            // report what the socket says.
            return true;
        }
    }
}
