//! `Fake`: the clock, other programs and the home folder, faked for a test
//! (#146).
//!
//! What a test fakes lasts until the test ends; the runner undoes it all
//! ([`end_test`]), so the next test sees the real system again.
//!
//! - **Clock.** `Fake.clock(at)` pins `Os.time`, `Os.timeMillis`,
//!   `Os.clock` and the "now" of `Os.date` to `at`, in seconds since 1970.
//!   `Fake.advance(seconds)` moves them on, and so does `Os.sleep`, which
//!   then returns at once.
//! - **Programs.** `Fake.command("curl", answer)` answers `Os.spawn`,
//!   `Os.capture` and `Os.execute` for that program without starting it.
//!   `answer` is the text it prints, or a function given the arguments that
//!   returns the text, or an exit code and the text and error text. Once a
//!   test fakes one program, starting any other fails it, unless
//!   `Fake.allow("name")` lets that one through.
//! - **Home.** `Fake.home()` makes an empty folder, points `HOME` (and, on
//!   Windows, `USERPROFILE`) and `XDG_CONFIG_HOME`, `XDG_DATA_HOME`,
//!   `XDG_CACHE_HOME` and `XDG_STATE_HOME` into it, and answers its path:
//!   a program keeping its data where those say keeps it there, not in the
//!   real home's. The folder is removed when the test ends.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::show::show;
use crate::prelude::Prelude;
use crate::value::{ClassObject, NativeClosure, TableObject, Value};

#[derive(Default)]
struct Fakes {
    /// Seconds since 1970, and the monotonic clock, while the clock is fake.
    clock: Option<(f64, f64)>,
    commands: HashMap<String, Value>,
    allowed: HashSet<String>,
    /// Environment variables a fake home replaced, with what they were.
    env: Vec<(String, Option<String>)>,
    homes: Vec<std::path::PathBuf>,
}

thread_local! {
    static FAKES: RefCell<Fakes> = RefCell::new(Fakes::default());
}

/// Undo every fake: the runner calls it as each test ends.
pub fn end_test() {
    let fakes = FAKES.with(|f| std::mem::take(&mut *f.borrow_mut()));
    for (name, value) in fakes.env.into_iter().rev() {
        // SAFETY: tests run on one thread, which is the only one that reads
        // or writes the environment while they run.
        unsafe {
            match value {
                Some(v) => std::env::set_var(&name, v),
                None => std::env::remove_var(&name),
            }
        }
    }
    for home in fakes.homes {
        let _ = std::fs::remove_dir_all(home);
    }
}

/// The fake wall clock, in seconds since 1970, while a test fakes it.
pub fn unix_time() -> Option<f64> {
    FAKES.with(|f| f.borrow().clock.map(|(unix, _)| unix))
}

/// The fake monotonic clock, while a test fakes the clock.
pub fn monotonic() -> Option<f64> {
    FAKES.with(|f| f.borrow().clock.map(|(_, mono)| mono))
}

/// `Os.sleep` while the clock is fake: the clock moves on, nothing waits.
/// `false` when the clock is real.
pub fn sleep(seconds: f64) -> bool {
    FAKES.with(|f| match f.borrow_mut().clock.as_mut() {
        Some((unix, mono)) => {
            *unix += seconds;
            *mono += seconds;
            true
        }
        None => false,
    })
}

/// What a faked program does: its exit code, output and error output.
pub struct Ran {
    pub code: i64,
    pub out: String,
    pub err: String,
}

/// The name a program is faked under: `/usr/bin/curl` and `curl.exe` are
/// both `curl`.
fn short_name(program: &str) -> String {
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program);
    base.strip_suffix(".exe").unwrap_or(base).to_string()
}

/// Run `program` with `args` as the test faked it. `None` when nothing is
/// faked, or the program was let through: the real one runs.
pub fn run(program: &str, args: &[String]) -> Option<Result<Ran, String>> {
    let name = short_name(program);
    let (answer, faking, allowed) = FAKES.with(|f| {
        let f = f.borrow();
        (
            f.commands.get(&name).cloned(),
            !f.commands.is_empty(),
            f.allowed.contains(&name),
        )
    });
    let answer = match answer {
        Some(answer) => answer,
        None if faking && !allowed => {
            return Some(Err(format!(
                "the test fakes programs, and `{name}` is not one of them: fake it with \
                 `Fake.command(\"{name}\", …)`, or let the real one run with `Fake.allow(\"{name}\")`"
            )));
        }
        None => return None,
    };
    Some(answered(&name, &answer, args))
}

fn answered(name: &str, answer: &Value, args: &[String]) -> Result<Ran, String> {
    let text = |v: Option<&Value>| match v {
        Some(Value::Str(s)) => (**s).clone(),
        _ => String::new(),
    };
    let results = match answer {
        Value::Str(_) => vec![answer.clone()],
        callable => {
            let list: Vec<Value> = args.iter().map(|a| Value::Str(a.as_str().into())).collect();
            let table = Value::Table(Rc::new(RefCell::new(TableObject::from_array(list))));
            crate::call::call_value(callable, &[table], 0..0).map_err(|e| e.message_text())?
        }
    };
    match results.as_slice() {
        [Value::Int(code), rest @ ..] => Ok(Ran {
            code: *code,
            out: text(rest.first()),
            err: text(rest.get(1)),
        }),
        [Value::Str(_), ..] => Ok(Ran {
            code: 0,
            out: text(results.first()),
            err: String::new(),
        }),
        other => Err(format!(
            "the fake `{name}` must answer its output, or an exit code and its output, got {}",
            other.first().map_or("nothing".to_string(), show)
        )),
    }
}

/// A shell command line as a program and its arguments, for faking
/// `Os.capture` and `Os.execute`: words split at spaces, with `'…'` and
/// `"…"` kept whole and `\` escaping the next character.
pub fn split_command(line: &str) -> (String, Vec<String>) {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '\'' | '"') => {
                quote = Some(c);
                in_word = true;
            }
            (q, '\\') if q != Some('\'') => {
                if let Some(next) = chars.next() {
                    word.push(next);
                    in_word = true;
                }
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            (_, c) => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    let program = if words.is_empty() {
        String::new()
    } else {
        words.remove(0)
    };
    (program, words)
}

fn text(v: Option<&Value>, what: &str, i: usize) -> Result<String, String> {
    match v {
        Some(Value::Str(s)) => Ok((**s).clone()),
        other => Err(crate::stdlib::wrong_arg(
            &format!("Fake.{what}"),
            i,
            "a `string`",
            other.unwrap_or(&Value::Nil),
        )),
    }
}

fn number(v: Option<&Value>, what: &str, i: usize) -> Result<f64, String> {
    match v {
        Some(Value::Int(n)) => Ok(*n as f64),
        Some(Value::Float(f)) => Ok(*f),
        other => Err(crate::stdlib::wrong_arg(
            &format!("Fake.{what}"),
            i,
            "a number",
            other.unwrap_or(&Value::Nil),
        )),
    }
}

/// `Fake.clock(at)`.
fn clock(args: &[Value]) -> Result<Vec<Value>, String> {
    let at = number(args.first(), "clock", 1)?;
    FAKES.with(|f| {
        let mut f = f.borrow_mut();
        let mono = f.clock.map_or(0.0, |(_, m)| m);
        f.clock = Some((at, mono));
    });
    Ok(vec![Value::Nil])
}

/// `Fake.advance(seconds)`.
fn advance(args: &[Value]) -> Result<Vec<Value>, String> {
    let by = number(args.first(), "advance", 1)?;
    if !sleep(by) {
        return Err("`Fake.advance` moves a fake clock: start one with `Fake.clock(at)`".into());
    }
    Ok(vec![Value::Nil])
}

/// `Fake.command(program, answer)`.
fn command(args: &[Value]) -> Result<Vec<Value>, String> {
    let program = short_name(&text(args.first(), "command", 1)?);
    let answer = match args.get(1) {
        Some(
            v @ (Value::Str(_) | Value::VmFunction(_) | Value::Native(_) | Value::NativeClosure(_)),
        ) => v.clone(),
        other => {
            return Err(crate::stdlib::wrong_arg(
                "Fake.command",
                2,
                "the program's output or a function",
                other.unwrap_or(&Value::Nil),
            ));
        }
    };
    FAKES.with(|f| f.borrow_mut().commands.insert(program, answer));
    Ok(vec![Value::Nil])
}

/// `Fake.allow(program)`.
fn allow(args: &[Value]) -> Result<Vec<Value>, String> {
    let program = short_name(&text(args.first(), "allow", 1)?);
    FAKES.with(|f| f.borrow_mut().allowed.insert(program));
    Ok(vec![Value::Nil])
}

/// `Fake.home() -> string`.
fn home(_args: &[Value]) -> Result<Vec<Value>, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("saule-test-home-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(dir.join(".config")).map_err(|e| {
        format!(
            "Fake.home could not make a folder in {}: {e}",
            std::env::temp_dir().display()
        )
    })?;
    let path = dir.to_string_lossy().into_owned();
    let mut names = vec![
        ("HOME", path.clone()),
        ("XDG_CONFIG_HOME", format!("{path}/.config")),
        ("XDG_DATA_HOME", format!("{path}/.local/share")),
        ("XDG_CACHE_HOME", format!("{path}/.cache")),
        ("XDG_STATE_HOME", format!("{path}/.local/state")),
    ];
    if cfg!(windows) {
        names.push(("USERPROFILE", path.clone()));
    }
    FAKES.with(|f| {
        let mut f = f.borrow_mut();
        for (name, value) in names {
            f.env.push((name.to_string(), std::env::var(name).ok()));
            // SAFETY: as in `end_test`.
            unsafe { std::env::set_var(name, value) };
        }
        f.homes.push(dir);
    });
    Ok(vec![Value::Str(path.into())])
}

type Static = fn(&[Value]) -> Result<Vec<Value>, String>;

const STATICS: &[(&str, &str, Static)] = &[
    ("clock", "Fake.clock", clock),
    ("advance", "Fake.advance", advance),
    ("command", "Fake.command", command),
    ("allow", "Fake.allow", allow),
    ("home", "Fake.home", home),
];

pub(super) fn install(env: &Rc<RefCell<Prelude>>) {
    let statics = STATICS
        .iter()
        .map(|(name, qualified, func)| {
            let closure = NativeClosure {
                name: qualified,
                func: Box::new(*func),
                param_names: Vec::new(),
            };
            (name.to_string(), Value::NativeClosure(Rc::new(closure)))
        })
        .collect();
    let class = ClassObject {
        interfaces: Vec::new(),
        name: "Fake".to_string(),
        parent: None,
        layout: Default::default(),
        methods: Default::default(),
        static_fields: RefCell::new(statics),
        slot_statics: None,
        static_methods: Default::default(),
    };
    env.borrow_mut()
        .define("Fake".to_string(), Value::Class(Rc::new(class)));
}

pub(super) fn register_sigs() {
    use crate::stdlib::sigs::{register, register_overloads, t_any, t_named};
    let nil = || vec![t_named("nil")];
    // Whole seconds or not: `Fake.clock(Os.time())` and `Fake.advance(0.5)`.
    for name in ["Fake.clock", "Fake.advance"] {
        register_overloads(
            name,
            vec![
                (vec![t_named("integer")], nil()),
                (vec![t_named("float")], nil()),
            ],
        );
    }
    register("Fake.command", vec![t_named("string"), t_any()], nil());
    register("Fake.allow", vec![t_named("string")], nil());
    register("Fake.home", vec![], vec![t_named("string")]);
}

#[cfg(test)]
mod tests {
    use super::split_command;

    #[test]
    fn a_command_line_splits_as_a_shell_would() {
        let (p, a) = split_command(r#"curl --silent "a b" 'c "d"' e\ f"#);
        assert_eq!(p, "curl");
        assert_eq!(a, ["--silent", "a b", "c \"d\"", "e f"]);
    }
}
