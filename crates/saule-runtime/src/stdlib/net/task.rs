//! Tasks: `Net.spawn`, `Net.run` and `Net.sleep`.
//!
//! A task is a coroutine. `Net.run` resumes each one that can go on, in the
//! order they were spawned; a task runs until it finishes or parks on a call
//! that has to wait ([`crate::park`]). When none can go on, the poller waits
//! for the first of their sockets to be ready or the nearest of their
//! deadlines, and the round starts again. `run` returns once every task has
//! finished, including those spawned along the way.
//!
//! A task that fails is reported on stderr, with what failed, and the
//! others carry on: one connection's bad request must not stop a server.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::poller;
use crate::output::{self, Stream};
use crate::park::{self, Resumed, Wait};
use crate::value::{CoroutineRef, Value};

struct Task {
    co: Rc<CoroutineRef>,
    /// What it is parked on; `None` when it can go on.
    wait: Option<Wait>,
}

thread_local! {
    static TASKS: RefCell<Vec<Task>> = const { RefCell::new(Vec::new()) };
    static RUNNING: Cell<bool> = const { Cell::new(false) };
}

/// `Net.spawn(body)`: a task that runs `body` when `Net.run` gets to it.
pub(super) fn spawn(args: &[Value]) -> Result<Vec<Value>, String> {
    let co = match args {
        [Value::VmFunction(f)] => f
            .coroutine(f)
            .ok_or_else(|| "`Net.spawn`: this function cannot be run as a task".to_string())?,
        [Value::Native(_) | Value::NativeClosure(_)] => {
            return Err(
                "`Net.spawn` takes a Saule function: a built-in one cannot be suspended, so it cannot be a task"
                    .into(),
            );
        }
        [other] => return Err(super::super::wrong_arg("Net.spawn", 0, "a function", other)),
        _ => {
            return Err(format!("`Net.spawn` takes 1 argument, got {}", args.len()));
        }
    };
    TASKS.with(|t| t.borrow_mut().push(Task { co, wait: None }));
    Ok(Vec::new())
}

/// Resets [`RUNNING`] however `run` leaves.
struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.with(|r| r.set(false));
    }
}

/// `Net.run()`: run the tasks until every one has finished.
pub(super) fn run(args: &[Value]) -> Result<Vec<Value>, String> {
    super::super::expect_arity("Net.run", args, 0)?;
    if RUNNING.with(|r| r.replace(true)) {
        return Err(
            "`Net.run` is already running: spawn more tasks with `Net.spawn` instead".into(),
        );
    }
    let _running = Running;
    loop {
        let mut ran = false;
        let mut i = 0;
        // Tasks spawned during the round join its end, and run in it.
        while let Some(resumed) = TASKS.with(|t| t.borrow_mut().get_mut(i).map(wake)) {
            let Some(resumed) = resumed else {
                i += 1;
                continue;
            };
            ran = true;
            let co = TASKS.with(|t| Rc::clone(&t.borrow()[i].co));
            let handle = Value::Coroutine(Rc::clone(&co));
            let outcome = park::run_task(resumed, || {
                crate::call::call_method(&handle, "resume", &[], 0..0)
            });
            if let Err(e) = outcome {
                // Interrupted, or the program is gone: nothing runs on.
                TASKS.with(|t| t.borrow_mut().clear());
                return Err(e.to_string());
            }
            let wait = park::take_parked();
            if is_done(&handle) {
                if let Some(message) = failure(&handle) {
                    output::write(Stream::Stderr, &format!("a task failed: {message}\n"));
                }
                TASKS.with(|t| t.borrow_mut().remove(i));
                continue;
            }
            TASKS.with(|t| t.borrow_mut()[i].wait = wait);
            i += 1;
        }
        if TASKS.with(|t| t.borrow().is_empty()) {
            return Ok(Vec::new());
        }
        if !ran {
            poller::poll_once(nearest_deadline()).map_err(|e| format!("`Net.run`: {e}"))?;
        }
    }
}

/// Whether `task` can go on, and if so what its parked call is handed.
/// `Some(None)` for a task that never parked.
fn wake(task: &mut Task) -> Option<Option<Resumed>> {
    let Some(wait) = &task.wait else {
        return Some(None);
    };
    let passed = wait.deadline.is_some_and(|d| Instant::now() >= d);
    let timed_out = match wait.io {
        Some(_) if poller::ready_now(wait) => false,
        Some(_) if passed => true,
        None if passed || wait.deadline.is_none() => true,
        _ => return None,
    };
    let wait = task.wait.take().expect("checked above");
    Some(Some(Resumed {
        timed_out,
        state: wait.state,
    }))
}

/// How long the poller may wait before a parked task's deadline passes.
fn nearest_deadline() -> Option<Duration> {
    let now = Instant::now();
    TASKS.with(|t| {
        t.borrow()
            .iter()
            .filter_map(|task| task.wait.as_ref()?.deadline)
            .min()
            .map(|d| d.saturating_duration_since(now))
    })
}

fn is_done(co: &Value) -> bool {
    matches!(
        crate::call::call_method(co, "isDone", &[], 0..0).as_deref(),
        Ok([Value::Bool(true)])
    )
}

fn failure(co: &Value) -> Option<String> {
    match crate::call::call_method(co, "error", &[], 0..0).as_deref() {
        Ok([Value::Str(s)]) => Some(s.as_str().to_string()),
        _ => None,
    }
}

/// `Net.sleep(seconds)`: in a task, let the others run for that long;
/// elsewhere, wait.
pub(super) fn sleep(args: &[Value]) -> Result<Vec<Value>, String> {
    let resumed = park::take_resumed();
    let Some(time) = super::seconds_arg("Net.sleep", args, 0)? else {
        return Err(super::super::missing_arg("Net.sleep", 0));
    };
    if resumed.timed_out {
        return Ok(Vec::new());
    }
    if park::can_park() {
        return Err(park::request(Wait {
            io: None,
            deadline: Some(Instant::now() + time),
            state: None,
        }));
    }
    std::thread::sleep(time);
    Ok(Vec::new())
}
