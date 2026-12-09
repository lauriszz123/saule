//! Ctrl-C at the REPL: stop the line that is running, keep the session.
//!
//! While a line runs, Ctrl-C sets the session's interrupt flag
//! ([`ReplSession::interrupt_flag`](saule_vm::repl::ReplSession::interrupt_flag)),
//! and the program stops at its next jump back or call with an
//! `interrupted` error, as after any failed line. At the prompt the line
//! editor reads Ctrl-C as a key, and this handler never sees it.
//!
//! What Ctrl-C did before is still one keypress away. A second Ctrl-C while
//! the first has not been acted on ends the REPL as it always did: the
//! program is somewhere the flag is not looked at — a native waiting on the
//! operating system, `Os.sleep` or a read from standard input — and the
//! person pressing it wants out. So does Ctrl-C at a REPL reading a pipe
//! between lines.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

/// The session's interrupt flag, for the handler to set.
static STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();

/// Whether a line is running now.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Take Ctrl-C over for the session whose turns `flag` stops. Once per
/// process; a later call changes nothing, which is right for `:reset`, whose
/// new session keeps the flag.
pub(crate) fn install(flag: Arc<AtomicBool>) {
    if STOP.set(flag).is_ok() {
        sys::install();
    }
}

/// Ctrl-C stops the program until this is dropped.
pub(crate) struct Running(());

/// Mark a line as running, for as long as the guard lives.
pub(crate) fn running() -> Running {
    RUNNING.store(true, Ordering::SeqCst);
    Running(())
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// What a Ctrl-C does: `true` when it was taken as a stop, `false` when it
/// should do what it does by default, end the process.
///
/// Async-signal-safe: atomics and a `OnceLock` read, nothing that allocates
/// or locks.
fn on_ctrl_c() -> bool {
    if !RUNNING.load(Ordering::SeqCst) {
        return false;
    }
    let Some(stop) = STOP.get() else {
        return false;
    };
    // Already set: the first press has not reached the program.
    !stop.swap(true, Ordering::SeqCst)
}

#[cfg(unix)]
mod sys {
    extern "C" fn handler(_: libc::c_int) {
        if !super::on_ctrl_c() {
            // The default, as if there were no handler: the process ends by
            // the signal, which a shell running the REPL sees as such.
            // SAFETY: both are async-signal-safe.
            unsafe {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::raise(libc::SIGINT);
            }
        }
    }

    pub(super) fn install() {
        // SAFETY: a zeroed `sigaction` is a valid one to fill in, and the
        // handler is async-signal-safe (`on_ctrl_c`).
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
            // A read the signal lands in carries on, rather than failing
            // with `EINTR` in some native that does not expect it.
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(libc::SIGINT, &action, std::ptr::null_mut());
        }
    }
}

#[cfg(windows)]
mod sys {
    use windows_sys::Win32::System::Console::{CTRL_C_EVENT, SetConsoleCtrlHandler};
    use windows_sys::core::BOOL;

    /// Runs on a thread of its own, which the console starts for it.
    unsafe extern "system" fn handler(kind: u32) -> BOOL {
        // `FALSE` hands it on to the next handler, the default, which ends
        // the process.
        (kind == CTRL_C_EVENT && super::on_ctrl_c()) as BOOL
    }

    pub(super) fn install() {
        // SAFETY: the handler lives as long as the process.
        unsafe {
            SetConsoleCtrlHandler(Some(handler), 1);
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod sys {
    pub(super) fn install() {}
}
