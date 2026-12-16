//! `test`, `describe`, `before`, `after` and `expect`: what `saule test`
//! runs (#144).
//!
//! ```text
//! describe "Places" do
//!   before do … end
//!   test "adding a city puts it last" do
//!     expect(#places.list).toBe(1)
//!   end
//! end
//! ```
//!
//! Declaring a test only records it. A file's top level runs first, as for
//! any program; `describe` runs its block there and then, so the tests and
//! hooks inside are recorded under its name. The runner then takes the
//! record ([`take_tests`]) and runs each test with the `before` blocks of
//! every group around it, outermost first, and their `after` blocks,
//! innermost first. A hook applies to every test of its group, whether it
//! is written before or after them.
//!
//! The names are prelude names in every program, as `assert` is, so a test
//! file needs no import. Outside `saule test` nothing takes the record, and
//! declaring a test does nothing.

mod expect;
pub mod fake;
pub mod mock;
mod show;

use std::cell::RefCell;
use std::rc::Rc;

use crate::native_packages::NativePackage;
use crate::prelude::Prelude;
use crate::value::Value;

pub static TESTING_PACKAGE: NativePackage = NativePackage {
    // Not "test": a native package's name wins over a project's own module
    // of the same name, and a project may well have a `test.sau`.
    name: "testing",
    version: saule_version::VERSION,
    install,
    exports: &[
        "test", "describe", "before", "after", "expect", "Mock", "Fake",
    ],
    register_sigs,
    builtins: expect::builtins,
    auto_prelude: true,
};

/// A `describe` block, or a file's top level: a name, and the hooks that
/// wrap each test inside it.
#[derive(Default)]
struct Group {
    name: String,
    befores: Vec<Value>,
    afters: Vec<Value>,
}

/// One declared test.
pub struct TestCase {
    /// Its groups' names and its own, joined with " › ".
    pub name: String,
    pub body: Value,
    /// Outermost first; the file's top level is the first.
    groups: Vec<Rc<RefCell<Group>>>,
}

impl TestCase {
    /// The `before` blocks to run ahead of the body, outermost group first.
    pub fn befores(&self) -> Vec<Value> {
        self.groups
            .iter()
            .flat_map(|g| g.borrow().befores.clone())
            .collect()
    }

    /// The `after` blocks to run once the body is done, innermost group
    /// first, each group's in the order they were written.
    pub fn afters(&self) -> Vec<Value> {
        self.groups
            .iter()
            .rev()
            .flat_map(|g| g.borrow().afters.clone())
            .collect()
    }
}

thread_local! {
    /// The groups open while a file's top level runs; the first is the top
    /// level itself and is never closed.
    static OPEN: RefCell<Vec<Rc<RefCell<Group>>>> = RefCell::new(vec![Rc::default()]);
    static TESTS: RefCell<Vec<TestCase>> = const { RefCell::new(Vec::new()) };
    /// Set while the runner runs a test, so that one declared inside it is
    /// refused rather than silently never run.
    static RUNNING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Every test declared so far, in the order they were declared, leaving the
/// record empty for the next file.
pub fn take_tests() -> Vec<TestCase> {
    OPEN.with(|o| *o.borrow_mut() = vec![Rc::default()]);
    TESTS.with(|t| std::mem::take(&mut *t.borrow_mut()))
}

/// Forget everything an earlier file declared or set: its tests, and what
/// its tests set on their mocks. The runner calls it before loading a file.
pub fn start_file() {
    drop(take_tests());
    mock::clear();
}

/// Whether a test is running; the runner sets it around each one. When one
/// ends, what it faked is undone.
pub fn set_running(on: bool) {
    RUNNING.with(|r| r.set(on));
    if !on {
        fake::end_test();
    }
}

fn declaring(what: &str) -> Result<(), String> {
    if RUNNING.with(|r| r.get()) {
        return Err(format!(
            "`{what}` declares tests, so it belongs at a file's top level or in a `describe`, not inside a test"
        ));
    }
    Ok(())
}

fn name_and_body<'a>(what: &str, args: &'a [Value]) -> Result<(String, &'a Value), String> {
    match args {
        [Value::Str(name), body] if is_callable(body) => Ok(((**name).clone(), body)),
        [Value::Str(_), other] => Err(super::wrong_arg(what, 2, "a function", other)),
        [other, _] => Err(super::wrong_arg(what, 1, "a `string`", other)),
        _ => Err(format!(
            "`{what}` takes a name and a block: {what} \"name\" do … end"
        )),
    }
}

fn block<'a>(what: &str, args: &'a [Value]) -> Result<&'a Value, String> {
    match args {
        [body] if is_callable(body) => Ok(body),
        [other] => Err(super::wrong_arg(what, 1, "a function", other)),
        _ => Err(format!("`{what}` takes a block: {what} do … end")),
    }
}

fn is_callable(v: &Value) -> bool {
    matches!(
        v,
        Value::VmFunction(_) | Value::Native(_) | Value::NativeClosure(_)
    )
}

/// `test "name" do … end`.
fn test(args: &[Value]) -> Result<Value, String> {
    declaring("test")?;
    let (name, body) = name_and_body("test", args)?;
    let groups = OPEN.with(|o| o.borrow().clone());
    let mut path: Vec<String> = groups[1..]
        .iter()
        .map(|g| g.borrow().name.clone())
        .collect();
    path.push(name);
    TESTS.with(|t| {
        t.borrow_mut().push(TestCase {
            name: path.join(" › "),
            body: body.clone(),
            groups,
        })
    });
    Ok(Value::Nil)
}

/// `describe "name" do … end`: runs the block now, with the group open.
fn describe(args: &[Value]) -> Result<Value, String> {
    declaring("describe")?;
    let (name, body) = name_and_body("describe", args)?;
    let group = Rc::new(RefCell::new(Group {
        name,
        ..Group::default()
    }));
    OPEN.with(|o| o.borrow_mut().push(group));
    let ran = crate::call::call_value(body, &[], 0..0);
    OPEN.with(|o| o.borrow_mut().pop());
    ran.map(|_| Value::Nil).map_err(|e| e.message_text())
}

fn hook(what: &str, args: &[Value], add: fn(&mut Group, Value)) -> Result<Value, String> {
    declaring(what)?;
    let body = block(what, args)?.clone();
    OPEN.with(|o| {
        add(
            &mut o
                .borrow()
                .last()
                .expect("the top level is always open")
                .borrow_mut(),
            body,
        )
    });
    Ok(Value::Nil)
}

/// `before do … end`: runs ahead of every test in its group.
fn before(args: &[Value]) -> Result<Value, String> {
    hook("before", args, |g, b| g.befores.push(b))
}

/// `after do … end`: runs after every test in its group, failed or not.
fn after(args: &[Value]) -> Result<Value, String> {
    hook("after", args, |g, b| g.afters.push(b))
}

pub fn install(env: &Rc<RefCell<Prelude>>) {
    use super::define_native;
    define_native(env, "test", test);
    define_native(env, "describe", describe);
    define_native(env, "before", before);
    define_native(env, "after", after);
    define_native(env, "expect", expect::expect);
    mock::install(env);
    fake::install(env);
}

pub fn register_sigs() {
    use crate::stdlib::sigs::{register, register_g, t_function, t_named};
    let block = || t_function(vec![], t_named("nil"));
    let nil = || vec![t_named("nil")];
    register("test", vec![t_named("string"), block()], nil());
    register("describe", vec![t_named("string"), block()], nil());
    register("before", vec![block()], nil());
    register("after", vec![block()], nil());
    register_g(
        "expect",
        vec!["T"],
        vec![t_named("T")],
        vec![expect::expectation_of(t_named("T"))],
    );
    mock::register_sigs();
    fake::register_sigs();
}
