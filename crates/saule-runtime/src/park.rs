//! Parking: a built-in call that would wait, made by a task, suspends the
//! task instead of the program.
//!
//! A *task* is a coroutine `Net.spawn` made and `Net.run` resumes. When the
//! task's own code calls a built-in that has nothing to answer yet — a read
//! on a socket nothing has arrived on, `Net.sleep` — the built-in does not
//! wait. It says what it is waiting for ([`request`]) and fails; the VM,
//! finding the request, leaves the task's dispatch loop the way a `yield`
//! does, with the pc left *on* the call, and hands the wait to the scheduler
//! ([`take_parked`]). Once that is ready the scheduler resumes the task, the
//! call runs again from the start, and this time it has an answer.
//!
//! A call made the second time knows nothing of the first, so the first
//! passes on what the second needs. [`Resumed`] is what the call made again
//! is handed ([`take_resumed`]): whether it was woken by its deadline rather
//! than its socket — a read with a timeout then fails with "timed out", and
//! `Net.sleep` returns, where either would otherwise wait again — and the
//! state the first call left in its [`Wait`]: the deadline it set, or a
//! connection half made.
//!
//! Only a built-in called straight from a task's own code may park
//! ([`can_park`]). Under a callback — a sort comparator, an operator
//! overload — or in a coroutine the task resumed, there is a Rust frame
//! between the call and the task that cannot be put aside, so the built-in
//! waits where it is, as it would outside every task.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::time::Instant;

/// What a parked call waits for: a socket to become ready, a deadline, or
/// whichever comes first.
pub struct Wait {
    /// The socket, by the token it is registered under, and for what.
    pub io: Option<(usize, Interest)>,
    /// When to give up waiting on `io`, or, with no `io`, when to wake.
    pub deadline: Option<Instant>,
    /// What the call leaves for itself, made again: see [`Resumed::state`].
    pub state: Option<Box<dyn Any>>,
}

impl std::fmt::Debug for Wait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wait")
            .field("io", &self.io)
            .field("deadline", &self.deadline)
            .finish_non_exhaustive()
    }
}

/// What a socket is waited on for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interest {
    Read,
    Write,
}

/// What a call made again after a park is handed.
#[derive(Default)]
pub struct Resumed {
    /// It was woken because its deadline passed, not because its socket
    /// became ready.
    pub timed_out: bool,
    /// What it left in its [`Wait`] as it parked.
    pub state: Option<Box<dyn Any>>,
}

impl Resumed {
    /// The state, if it is a `T`.
    pub fn state<T: 'static>(&mut self) -> Option<T> {
        let state = self.state.take()?;
        state.downcast::<T>().ok().map(|b| *b)
    }
}

thread_local! {
    /// The call depth inside the task running now, or 0 outside every task.
    static TASK_DEPTH: Cell<u32> = const { Cell::new(0) };
    /// What the built-in that just failed is waiting for, until the VM
    /// collects it.
    static REQUEST: RefCell<Option<Wait>> = const { RefCell::new(None) };
    /// What the task that just suspended is waiting for, until the
    /// scheduler collects it.
    static PARKED: RefCell<Option<Wait>> = const { RefCell::new(None) };
    /// For the call being made again, until it collects it.
    static RESUMED: RefCell<Option<Resumed>> = const { RefCell::new(None) };
}

/// The message a built-in fails with as it parks. Never shown: the VM
/// collects the request before the failure goes anywhere.
pub const PARKING: &str = "internal: a built-in parked outside a task";

/// Whether a built-in called now may park: it was called straight from the
/// code of the task running, with nothing between.
pub fn can_park() -> bool {
    let depth = TASK_DEPTH.with(Cell::get);
    depth != 0 && crate::call::call_depth() == depth
}

/// Park the calling task until `wait` is ready. The built-in returns what
/// this returns, as its failure.
pub fn request(wait: Wait) -> String {
    REQUEST.with(|r| *r.borrow_mut() = Some(wait));
    PARKING.to_string()
}

/// The wait a built-in asked for as it failed, if it did. Taking it clears
/// it. Asked by the VM of every failure a built-in returns.
pub fn take_request() -> Option<Wait> {
    REQUEST.with(|r| r.borrow_mut().take())
}

/// Record that the task running has suspended to wait for `wait`. Called by
/// the VM as the task leaves its dispatch loop.
pub fn parked(wait: Wait) {
    PARKED.with(|p| *p.borrow_mut() = Some(wait));
}

/// What the task just resumed is waiting for, if it parked. Taking it
/// clears it.
pub fn take_parked() -> Option<Wait> {
    PARKED.with(|p| p.borrow_mut().take())
}

/// What the call asking is handed, if it is a call made again after a
/// park; nothing otherwise. Every built-in that may park asks first thing,
/// so that it is the one that gets it.
pub fn take_resumed() -> Resumed {
    RESUMED.with(|r| r.borrow_mut().take()).unwrap_or_default()
}

/// Run `resume` as the task it resumes: built-ins its code calls may park.
/// `resumed` is for the call made again, if the task parked.
pub fn run_task<R>(resumed: Option<Resumed>, resume: impl FnOnce() -> R) -> R {
    // `resume` enters one level before the task's code runs.
    let depth = crate::call::call_depth() + 1;
    let outer = TASK_DEPTH.with(|d| d.replace(depth));
    RESUMED.with(|r| *r.borrow_mut() = resumed);
    let out = resume();
    RESUMED.with(|r| *r.borrow_mut() = None);
    TASK_DEPTH.with(|d| d.set(outer));
    out
}

/// Wait where the call is for `wait`, for a built-in that asked to park
/// where the VM cannot suspend; the call is then made again, and handed
/// what [`take_resumed`] answers as the scheduler would.
pub fn block_on(wait: Wait) {
    #[cfg(any(unix, windows))]
    let ready = crate::stdlib::net::poller::wait(&wait);
    #[cfg(not(any(unix, windows)))]
    let ready = {
        if let Some(deadline) = wait.deadline {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        }
        wait.io.is_none()
    };
    RESUMED.with(|r| {
        *r.borrow_mut() = Some(Resumed {
            // With no socket, the deadline is what was waited for.
            timed_out: wait.io.is_none() || !ready,
            state: wait.state,
        })
    });
}
