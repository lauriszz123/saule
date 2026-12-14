//! `Mock`: what a test sets on a mock and reads back from it (#145).
//!
//! The mock itself is an object of a subclass the compiler writes for
//! `Mock.of(Weather)` (see `saule_vm::mock`). Each of its methods calls
//! [`answer`], which records the call and gives back what the test set.
//! What a test set, and the calls made, are kept here, by object.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::show::show;
use crate::fxhash::fxmap;
use crate::prelude::Prelude;
use crate::value::{ClassObject, NativeClosure, TableObject, Value};

/// What a test set on one mock, and the calls made to it.
#[derive(Default)]
struct MockState {
    /// Held so the object outlives its entry: its address is the key.
    _object: Option<Value>,
    stubs: HashMap<String, Value>,
    handlers: HashMap<String, Value>,
    calls: HashMap<String, Vec<Value>>,
}

thread_local! {
    static MOCKS: RefCell<HashMap<usize, MockState>> = RefCell::new(HashMap::new());
}

/// A mock's identity, and its class's name without the `#Mock`.
fn mock_of<'a>(v: &'a Value, what: &str) -> Result<(usize, String, &'a Value), String> {
    if let Value::Instance(obj) = v {
        let class = &obj.borrow().class;
        if let Some(real) = class.name.strip_suffix("#Mock") {
            return Ok((Rc::as_ptr(obj) as usize, real.to_string(), v));
        }
    }
    Err(format!(
        "`Mock.{what}` takes a mock made by `Mock.of(Class)`, got {}",
        show(v)
    ))
}

fn with_state<R>(key: usize, object: &Value, f: impl FnOnce(&mut MockState) -> R) -> R {
    MOCKS.with(|m| {
        let mut m = m.borrow_mut();
        let state = m.entry(key).or_default();
        if state._object.is_none() {
            state._object = Some(object.clone());
        }
        f(state)
    })
}

fn text(v: &Value, what: &str, i: usize) -> Result<String, String> {
    match v {
        Value::Str(s) => Ok((**s).clone()),
        other => Err(crate::stdlib::wrong_arg(
            &format!("Mock.{what}"),
            i,
            "a `string`",
            other,
        )),
    }
}

/// A method of the mock's class, by name: a typo in a test is an error, not
/// a stub nothing ever reads.
fn method(v: &Value, class: &str, name: &str) -> Result<(), String> {
    let Value::Instance(obj) = v else {
        unreachable!("checked by mock_of")
    };
    if obj.borrow().class.lookup_method(name).is_some() {
        return Ok(());
    }
    Err(format!(
        "`{class}` has no method `{name}` to set on its mock"
    ))
}

/// `Mock.answer(mock, "Class.method", args, nilOk)`: a call to a mock's
/// method. Not for tests to call; the mock's methods do.
fn answer(args: &[Value]) -> Result<Vec<Value>, String> {
    let [
        object,
        Value::Str(called),
        Value::Table(given),
        Value::Bool(nil_ok),
    ] = args
    else {
        return Err("`Mock.answer` is called by a mock's own methods".into());
    };
    let (key, _, _) = mock_of(object, "answer")?;
    let name = called.rsplit('.').next().unwrap_or(called).to_string();
    let copied = Value::Table(Rc::new(RefCell::new(TableObject::from_array(
        given.borrow().array.iter().cloned().collect(),
    ))));
    let (handler, stub) = with_state(key, object, |s| {
        s.calls.entry(name.clone()).or_default().push(copied);
        (s.handlers.get(&name).cloned(), s.stubs.get(&name).cloned())
    });
    if let Some(handler) = handler {
        let given: Vec<Value> = given.borrow().array.iter().cloned().collect();
        // What the function throws, the mock throws, for a `catch` around
        // the call to take: a mock of a service that fails, as one that has
        // gone does.
        return crate::call::call_value(&handler, &given, 0..0).map_err(|e| {
            if matches!(e, crate::RuntimeError::Thrown { .. })
                && let Some(value) = crate::error::parked_thrown()
            {
                crate::error::clear_thrown();
                crate::call::throw_from_native(value);
            }
            e.message_text()
        });
    }
    if let Some(value) = stub {
        return Ok(vec![value]);
    }
    if *nil_ok {
        return Ok(vec![Value::Nil]);
    }
    Err(format!(
        "`{called}()` was called on a mock, and it must answer a value: set one with \
         `Mock.stub(mock, \"{name}\", value)` or `Mock.on(mock, \"{name}\", fn(…) … end)`"
    ))
}

/// `Mock.stub(mock, "method", value)`: the method answers `value`.
fn stub(args: &[Value]) -> Result<Vec<Value>, String> {
    let [object, name, value] = args else {
        return Err("`Mock.stub` takes a mock, a method's name and the value it answers".into());
    };
    let (key, class, _) = mock_of(object, "stub")?;
    let name = text(name, "stub", 2)?;
    method(object, &class, &name)?;
    with_state(key, object, |s| {
        s.handlers.remove(&name);
        s.stubs.insert(name, value.clone());
    });
    Ok(vec![Value::Nil])
}

/// `Mock.on(mock, "method", fn(args…) … end)`: the method answers what the
/// function does, called with the method's arguments.
fn on(args: &[Value]) -> Result<Vec<Value>, String> {
    let [object, name, handler] = args else {
        return Err("`Mock.on` takes a mock, a method's name and a function".into());
    };
    let (key, class, _) = mock_of(object, "on")?;
    let name = text(name, "on", 2)?;
    method(object, &class, &name)?;
    if !matches!(
        handler,
        Value::VmFunction(_) | Value::Native(_) | Value::NativeClosure(_)
    ) {
        return Err(crate::stdlib::wrong_arg(
            "Mock.on",
            3,
            "a function",
            handler,
        ));
    }
    with_state(key, object, |s| {
        s.stubs.remove(&name);
        s.handlers.insert(name, handler.clone());
    });
    Ok(vec![Value::Nil])
}

/// `Mock.calls(mock, "method")`: one table of arguments per call, oldest
/// first.
fn calls(args: &[Value]) -> Result<Vec<Value>, String> {
    let [object, name] = args else {
        return Err("`Mock.calls` takes a mock and a method's name".into());
    };
    let (key, class, _) = mock_of(object, "calls")?;
    let name = text(name, "calls", 2)?;
    method(object, &class, &name)?;
    let made = with_state(key, object, |s| {
        s.calls.get(&name).cloned().unwrap_or_default()
    });
    Ok(vec![Value::Table(Rc::new(RefCell::new(
        TableObject::from_array(made),
    )))])
}

/// `Mock.reset(mock)`: forget the calls made so far; what was set stays.
fn reset(args: &[Value]) -> Result<Vec<Value>, String> {
    let [object] = args else {
        return Err("`Mock.reset` takes a mock".into());
    };
    let (key, _, _) = mock_of(object, "reset")?;
    with_state(key, object, |s| s.calls.clear());
    Ok(vec![Value::Nil])
}

/// `Mock.of(Class)` reached at run time: the compiler writes a mock class
/// for every `Mock.of` naming a class it knows, so this is one it could not.
fn of(args: &[Value]) -> Result<Vec<Value>, String> {
    match args {
        [Value::Class(class)] => Err(format!(
            "`{}` cannot be mocked: `Mock.of` takes a class that is not generic, named directly as `Mock.of({})`",
            class.name, class.name
        )),
        _ => Err("`Mock.of` takes a class, named directly: `Mock.of(Weather)`".into()),
    }
}

/// Every mock's settings and calls, gone: between test files.
pub fn clear() {
    MOCKS.with(|m| m.borrow_mut().clear());
}

type Static = fn(&[Value]) -> Result<Vec<Value>, String>;

const STATICS: &[(&str, &str, Static)] = &[
    ("of", "Mock.of", of),
    ("answer", "Mock.answer", answer),
    ("stub", "Mock.stub", stub),
    ("on", "Mock.on", on),
    ("calls", "Mock.calls", calls),
    ("reset", "Mock.reset", reset),
];

pub(super) fn install(env: &Rc<RefCell<Prelude>>) {
    let mut statics = fxmap();
    for (name, qualified, func) in STATICS {
        statics.insert(
            name.to_string(),
            Value::NativeClosure(Rc::new(NativeClosure {
                name: qualified,
                func: Box::new(*func),
                param_names: Vec::new(),
            })),
        );
    }
    let class = ClassObject {
        interfaces: Vec::new(),
        name: "Mock".to_string(),
        parent: None,
        layout: Default::default(),
        methods: Default::default(),
        static_fields: RefCell::new(statics),
        slot_statics: None,
        static_methods: Default::default(),
    };
    env.borrow_mut()
        .define("Mock".to_string(), Value::Class(Rc::new(class)));
}

pub(super) fn register_sigs() {
    use crate::stdlib::sigs::{register, t_any, t_named, t_table};
    let nil = || vec![t_named("nil")];
    // `Mock.of(Weather)` is a `Weather` to the checker, which says so itself.
    register("Mock.of", vec![t_any()], vec![t_any()]);
    register(
        "Mock.answer",
        vec![
            t_any(),
            t_named("string"),
            t_table(t_any()),
            t_named("boolean"),
        ],
        vec![t_any()],
    );
    register(
        "Mock.stub",
        vec![t_any(), t_named("string"), t_any()],
        nil(),
    );
    register("Mock.on", vec![t_any(), t_named("string"), t_any()], nil());
    register(
        "Mock.calls",
        vec![t_any(), t_named("string")],
        vec![t_table(t_table(t_any()))],
    );
    register("Mock.reset", vec![t_any()], nil());
}
