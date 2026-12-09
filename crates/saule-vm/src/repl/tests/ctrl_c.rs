//! Stopping a turn from outside, as the CLI's Ctrl-C handler does: every
//! kind of code that would run forever stops, no `catch` takes the stop,
//! and the session goes on.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::*;

/// Run `turn` while another thread sets `flag` every 20ms, the way the
/// CLI's Ctrl-C handler would. Set again and again until the turn returns:
/// the turn clears it as it starts, and a stop set before that is not for it.
fn while_stopping<T>(flag: Arc<AtomicBool>, turn: impl FnOnce() -> T) -> T {
    let done = Arc::new(AtomicBool::new(false));
    let stopper = {
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(20));
                flag.store(true, Ordering::Relaxed);
            }
        })
    };
    let out = turn();
    done.store(true, Ordering::Relaxed);
    stopper.join().unwrap();
    out
}

/// Run `src` as a turn that would never end, stopped from another thread,
/// and hand back why it failed.
fn stopped(repl: &mut ReplSession, src: &str) -> String {
    let flag = repl.interrupt_flag();
    let started = Instant::now();
    let out = while_stopping(flag, || repl.eval(src));
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "took {:?} to stop",
        started.elapsed()
    );
    match out {
        Ok(o) => panic!(
            "`{src}` finished instead of being stopped: {:?}",
            o.value.as_ref().map(format_value)
        ),
        Err(e) => e.to_string(),
    }
}

#[test]
fn ctrl_c_stops_every_kind_of_loop() {
    let mut repl = session();
    repl.eval("local kept = 7\nlocal n = 0\nlocal f = 0.5")
        .unwrap();
    for (what, src) in [
        ("an empty while", "while true do\nend"),
        // Arithmetic alone, which runs on plain numbers (`vm::plain`).
        ("an arithmetic while", "while true do\n    n = n + 1\nend"),
        (
            "a while on a local",
            "local i = 0\nwhile i >= 0 do\n    i = i + 1\nend",
        ),
        ("a repeat", "repeat\n    n = n + 1\nuntil n < 0"),
        (
            "a numeric for",
            "for i = 1, 4000000000000000000 do\n    n = n + i\nend",
        ),
        (
            "a numeric for, empty",
            "for i = 1, 4000000000000000000 do\nend",
        ),
        (
            "a float for",
            "for x: float = 0.0, 1.0, 0.0000000000000001 do\n    f = f + x\nend",
        ),
        (
            "a float for, empty",
            "for x: float = 0.0, 1.0, 0.0000000000000001 do\nend",
        ),
        (
            "a table loop",
            "local t: table<integer> = {1, 2, 3}\nlocal i = 1\n\
             while true do\n    i = t[1] + t[2]\nend",
        ),
        (
            "nested loops",
            "for i = 1, 1000000000 do\n    for j = 1, 1000000000 do\n        n = i + j\n    end\nend",
        ),
        (
            "a loop calling",
            "fn step(x: integer) -> integer\n    return x + 1\nend\n\
             while true do\n    n = step(n)\nend",
        ),
        (
            "a loop over a string",
            "local s = \"\"\nwhile true do\n    s = String.sub(s .. \"ab\", 1, 4)\nend",
        ),
    ] {
        let err = stopped(&mut repl, src);
        assert!(err.contains("interrupted"), "{what}: {err}");
        assert_eq!(shown(&mut repl, "kept").as_deref(), Some("7"), "{what}");
        assert_eq!(shown(&mut repl, "1 + 1").as_deref(), Some("2"), "{what}");
    }
}

#[test]
fn ctrl_c_stops_recursion_that_never_loops() {
    let mut repl = session();
    repl.eval(
        "fn fib(n: integer) -> integer\n    if n < 2 then\n        return n\n    end\n    \
         return fib(n - 1) + fib(n - 2)\nend",
    )
    .unwrap();
    let err = stopped(&mut repl, "fib(80)");
    assert!(err.contains("interrupted"), "{err}");

    // A tail call replaces its frame: no depth limit ever ends it.
    repl.eval("fn spin(n: integer) -> integer\n    return spin(n + 1)\nend")
        .unwrap();
    let err = stopped(&mut repl, "spin(0)");
    assert!(err.contains("interrupted"), "{err}");

    // A method, calling itself through `self`.
    repl.eval(
        "class Walker\n    fn walk(n: integer) -> integer\n        if n < 2 then\n            \
         return n\n        end\n        return self.walk(n - 1) + self.walk(n - 2)\n    \
         end\nend",
    )
    .unwrap();
    let err = stopped(&mut repl, "Walker().walk(80)");
    assert!(err.contains("interrupted"), "{err}");
    assert_eq!(shown(&mut repl, "fib(10)").as_deref(), Some("55"));
}

#[test]
fn ctrl_c_is_not_something_a_catch_can_take() {
    let mut repl = session();
    repl.eval("local caught = 0").unwrap();
    // The loop's own `catch` takes the failures it was written for, and
    // must not take the stop.
    let err = stopped(
        &mut repl,
        "while true do\n    try\n        local z: integer? = nil\n        local w = z!\n    \
         catch e: RuntimeError\n        caught = caught + 1\n    end\nend",
    );
    assert!(err.contains("interrupted"), "{err}");
    let before = shown(&mut repl, "caught").unwrap();
    assert_ne!(before, "0", "the loop's own failures were caught");

    // A `catch` around a callback that a native turns into its own
    // failure is not handed the stop either.
    repl.eval("local sorted = false").unwrap();
    let err = stopped(
        &mut repl,
        "try\n    Table.sort({3, 1, 2}, fn(a: integer, b: integer) -> boolean\n        \
         while true do\n        end\n        return a < b\n    end)\n\
         catch e: RuntimeError\n    sorted = true\nend",
    );
    assert!(err.contains("interrupted"), "{err}");
    assert_eq!(shown(&mut repl, "sorted").as_deref(), Some("false"));
}

#[test]
fn ctrl_c_stops_a_coroutine_and_whoever_resumed_it() {
    let mut repl = session();
    repl.eval(
        "local co: Coroutine<integer> = Coroutine.create(fn(c)\n    \
         while true do\n    end\nend)",
    )
    .unwrap();
    let err = stopped(&mut repl, "co.resume()");
    assert!(err.contains("interrupted"), "{err}");
    // The coroutine was stopped part-way, so it is over, and says why.
    assert_eq!(shown(&mut repl, "co.status()").as_deref(), Some("\"dead\""));
    let why = shown(&mut repl, "co.error()").unwrap();
    assert!(why.contains("interrupted"), "{why}");

    // A generator driven by a loop, stopped inside the generator.
    repl.eval(
        "local gen: Coroutine<integer> = Coroutine.create(fn(c)\n    local i = 0\n    \
         while true do\n        i = i + 1\n        if i > 1000000000000 then\n            \
         c.yield(i)\n        end\n    end\nend)",
    )
    .unwrap();
    let err = stopped(&mut repl, "for v in gen do\n    println(v)\nend");
    assert!(err.contains("interrupted"), "{err}");
}

#[test]
fn a_stop_between_turns_does_not_stop_the_next() {
    let mut repl = session();
    let flag = repl.interrupt_flag();
    // Ctrl-C while the prompt waited, or as the last turn ended.
    flag.store(true, Ordering::Relaxed);
    assert_eq!(shown(&mut repl, "1 + 1").as_deref(), Some("2"));
    repl.eval("local total = 0\nfor i = 1, 1000 do\n    total = total + i\nend")
        .unwrap();
    assert_eq!(shown(&mut repl, "total").as_deref(), Some("500500"));
    // And after a turn that was stopped, the next runs to its end.
    let _ = stopped(&mut repl, "while true do\nend");
    repl.eval("for i = 1, 100000 do\n    total = total + 1\nend")
        .unwrap();
    assert_eq!(shown(&mut repl, "total").as_deref(), Some("600500"));
}

#[test]
fn the_same_flag_stops_turns_after_a_reset_and_a_load() {
    let mut repl = session();
    let flag = repl.interrupt_flag();
    repl.reset().unwrap();
    assert!(Arc::ptr_eq(&flag, &repl.interrupt_flag()));
    let err = stopped(&mut repl, "while true do\nend");
    assert!(err.contains("interrupted"), "{err}");

    let dir = std::env::temp_dir().join(format!("saule_repl_stop_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("forever.sau");
    std::fs::write(
        &file,
        "local ticks = 0\nwhile true do\n    ticks = ticks + 1\nend\n",
    )
    .unwrap();
    let err = while_stopping(flag, || repl.load_file(&file).unwrap_err().to_string());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(err.contains("interrupted"), "{err}");
    // A loaded file is one turn: what it declared went with it.
    assert!(repl.eval("ticks").is_err());
}

#[test]
fn a_stop_points_at_the_loop_in_the_turn_that_wrote_it() {
    let mut repl = session();
    repl.eval("fn forever()\n    local i = 0\n    while true do\n        i = i + 1\n    end\nend")
        .unwrap();
    let flag = repl.interrupt_flag();
    let err = while_stopping(flag, || repl.eval("forever()").unwrap_err());
    let report = err.reports[0].to_string();
    assert!(report.starts_with("interrupted"), "{report}");
    // Into the loop, in the turn that wrote it — not the turn that
    // called it, whose source is only `forever()`.
    let r = &err.reports[0];
    let label = r.labels().and_then(|mut l| l.next()).expect("a label");
    let span = r
        .source_code()
        .expect("a source")
        .read_span(label.inner(), 0, 0)
        .expect("the label is inside its source");
    assert_eq!(span.name(), Some("<repl:1>"));
    let at = String::from_utf8_lossy(span.data()).into_owned();
    assert!(
        "    while true do\n        i = i + 1\n    end".contains(at.as_str()) && !at.is_empty(),
        "points at `{at}`"
    );
}
