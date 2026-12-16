//! `expect(value)` and its matchers.
//!
//! `expect` wraps a value in an `Expectation`, an object of a class the
//! runtime defines the way a native package defines its classes, and each
//! matcher checks the value and fails the test when the check does not
//! hold. `.not` turns every matcher around.
//!
//! A failure names the matcher and shows both sides, one per line, as
//! [`show`] writes them, so a test's report reads:
//!
//! ```text
//! expect(received).toBe(expected)
//!   expected: "Kaunas"
//!   received: "Vilnius"
//! ```

use std::cmp::Ordering;
use std::ffi::c_void;
use std::rc::Rc;

use saule_ast::Type;

use super::show::{holds, same, show};
use crate::fxhash::FxHashMap;
use crate::value::foreign::{ForeignClass, ForeignObject};
use crate::value::{ClassObject, NativeClosure, Value};

/// What an `Expectation` object holds.
struct Expectation {
    value: Value,
    negated: bool,
}

/// Gives back an `Expectation` once the last value holding it is gone.
unsafe extern "C" fn release(ptr: *mut c_void) {
    // SAFETY: `ptr` came from `Box::into_raw` in `wrap`, and a foreign
    // object releases its pointer exactly once.
    drop(unsafe { Box::from_raw(ptr.cast::<Expectation>()) });
}

thread_local! {
    static CLASS: Rc<ForeignClass> = Rc::new(class());
}

fn wrap(value: Value, negated: bool) -> Value {
    let ptr = Box::into_raw(Box::new(Expectation { value, negated })).cast::<c_void>();
    // SAFETY: the pointer is a fresh, owned `Expectation`, and `release` is
    // the function that frees one.
    CLASS.with(|class| {
        Value::Foreign(Rc::new(unsafe {
            ForeignObject::adopt(ptr, Rc::clone(class), release)
        }))
    })
}

/// `expect(value)`.
pub(super) fn expect(args: &[Value]) -> Result<Value, String> {
    match args {
        [value] => Ok(wrap(value.clone(), false)),
        _ => Err("`expect` takes the value to check: expect(value).toBe(expected)".into()),
    }
}

/// The `Expectation` a matcher was called on, and the matcher's own
/// arguments.
fn split(args: &[Value]) -> (&Expectation, &[Value]) {
    match args {
        [Value::Foreign(obj), rest @ ..] => {
            // SAFETY: only `wrap` makes objects of this class, so the
            // pointer is an `Expectation`, alive while `obj` is.
            (unsafe { &*obj.ptr().cast::<Expectation>() }, rest)
        }
        _ => unreachable!("a matcher is only reached through an Expectation"),
    }
}

/// Pass, or fail with the matcher's name and both sides.
fn verdict(
    e: &Expectation,
    held: bool,
    matcher: &str,
    expected: Option<String>,
) -> Result<Vec<Value>, String> {
    if held != e.negated {
        return Ok(vec![Value::Nil]);
    }
    let not = if e.negated { "not." } else { "" };
    let mut text = format!("expect(received).{not}{matcher}");
    if let Some(expected) = expected {
        let not = if e.negated { "not " } else { "" };
        text.push_str(&format!("\n  expected: {not}{expected}"));
    }
    text.push_str(&format!("\n  received: {}", show(&e.value)));
    Err(text)
}

fn arg(rest: &[Value], i: usize) -> Value {
    rest.get(i).cloned().unwrap_or(Value::Nil)
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Int(n) => Some(*n as f64),
        Value::Float(f) => Some(*f),
        _ => None,
    }
}

fn order(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => Some(x.cmp(y)),
        (Value::Str(x), Value::Str(y)) => Some(x.as_str().cmp(y.as_str())),
        _ => number(a)?.partial_cmp(&number(b)?),
    }
}

fn compare(
    args: &[Value],
    matcher: &str,
    words: &str,
    wanted: fn(Ordering) -> bool,
) -> Result<Vec<Value>, String> {
    let (e, rest) = split(args);
    let other = arg(rest, 0);
    let held = order(&e.value, &other).is_some_and(wanted);
    verdict(
        e,
        held,
        &format!("{matcher}(expected)"),
        Some(format!("{words} {}", show(&other))),
    )
}

fn to_be(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, rest) = split(args);
    let other = arg(rest, 0);
    let held = crate::ops::values_equal(&e.value, &other);
    verdict(e, held, "toBe(expected)", Some(show(&other)))
}

fn to_equal(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, rest) = split(args);
    let other = arg(rest, 0);
    verdict(
        e,
        same(&e.value, &other),
        "toEqual(expected)",
        Some(show(&other)),
    )
}

fn to_be_nil(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, _) = split(args);
    verdict(
        e,
        matches!(e.value, Value::Nil),
        "toBeNil()",
        Some("nil".into()),
    )
}

fn to_be_true(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, _) = split(args);
    verdict(
        e,
        matches!(e.value, Value::Bool(true)),
        "toBeTrue()",
        Some("true".into()),
    )
}

fn to_be_false(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, _) = split(args);
    verdict(
        e,
        matches!(e.value, Value::Bool(false)),
        "toBeFalse()",
        Some("false".into()),
    )
}

fn to_be_near(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, rest) = split(args);
    let target = number(&arg(rest, 0)).ok_or("`toBeNear` takes the number to be near")?;
    let within = number(&arg(rest, 1)).unwrap_or(1e-6);
    let held = number(&e.value).is_some_and(|n| (n - target).abs() <= within);
    verdict(
        e,
        held,
        "toBeNear(expected, within)",
        Some(format!("{target} ± {within}")),
    )
}

fn to_contain(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, rest) = split(args);
    let item = arg(rest, 0);
    let held = match (&e.value, &item) {
        (Value::Str(s), Value::Str(part)) => s.contains(part.as_str()),
        (list @ Value::Table(_), item) => holds(list, item),
        _ => false,
    };
    verdict(
        e,
        held,
        "toContain(item)",
        Some(format!("to contain {}", show(&item))),
    )
}

fn to_have_length(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, rest) = split(args);
    let want = arg(rest, 0);
    let length = match &e.value {
        Value::Str(s) => Some(s.chars().count() as i64),
        Value::Table(t) => Some(t.borrow().array_len() as i64),
        Value::Bytes(b) => Some(b.len() as i64),
        _ => None,
    };
    let held = matches!((length, &want), (Some(n), Value::Int(w)) if n == *w);
    let measured = length.map_or(String::new(), |n| format!(" (length {n})"));
    let mut out = verdict(
        e,
        held,
        "toHaveLength(expected)",
        Some(format!("length {}", show(&want))),
    );
    if let Err(text) = &mut out {
        text.push_str(&measured);
    }
    out
}

fn to_match(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, rest) = split(args);
    let Value::Str(pattern) = arg(rest, 0) else {
        return Err("`toMatch` takes a pattern, as `String.match` does".into());
    };
    let held = match &e.value {
        Value::Str(s) => {
            let text: Vec<char> = s.chars().collect();
            let pat: Vec<char> = pattern.chars().collect();
            crate::stdlib::pattern::find(&text, &pat, 0)?.is_some()
        }
        _ => false,
    };
    verdict(
        e,
        held,
        "toMatch(pattern)",
        Some(format!("to match {:?}", pattern.as_str())),
    )
}

/// Whether `v` is an object of `class` or of a class that extends it.
fn is_a(v: &Value, class: &ClassObject) -> bool {
    let Value::Instance(obj) = v else {
        return false;
    };
    let mut at = Some(Rc::clone(&obj.borrow().class));
    while let Some(c) = at {
        if std::ptr::eq(&*c, class) || c.name == class.name {
            return true;
        }
        at = c.parent.clone();
    }
    false
}

/// `toThrow(expected?)`: the value is a function, and calling it fails —
/// with a `throw` of `expected` (or of a class extending it) when that is a
/// class, and with a message holding `expected` when that is a string.
fn to_throw(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, rest) = split(args);
    let expected = arg(rest, 0);
    let (kind, containing) = match &expected {
        Value::Str(_) => (Value::Nil, expected.clone()),
        _ => (expected.clone(), Value::Nil),
    };
    if !matches!(
        e.value,
        Value::VmFunction(_) | Value::Native(_) | Value::NativeClosure(_)
    ) {
        return Err(format!(
            "`toThrow` checks a function by calling it: expect(fn() … end).toThrow(), got {}",
            show(&e.value)
        ));
    }
    let outcome = crate::call::call_value(&e.value, &[], 0..0);
    let thrown = crate::error::parked_thrown();
    crate::error::clear_thrown();
    let (failed, text, received) = match &outcome {
        Ok(_) => (false, String::new(), "it returned".to_string()),
        Err(err) => {
            let text = match &thrown {
                Some(value) => {
                    crate::ops::display_value_native(value).unwrap_or_else(|_| err.message_text())
                }
                None => err.message_text(),
            };
            (true, text.clone(), format!("it failed: {text}"))
        }
    };
    let kind_holds = match &kind {
        Value::Nil => true,
        Value::Class(class) => match &thrown {
            Some(value) => is_a(value, class),
            // A failure that was not a `throw` — `error(…)`, a bad index —
            // is what `catch e: RuntimeError` catches.
            None => failed && matches!(class.name.as_str(), "RuntimeError" | "Error"),
        },
        other => {
            return Err(format!(
                "`toThrow` takes an error class or a part of the message, got {}",
                show(other)
            ));
        }
    };
    let text_holds = match &containing {
        Value::Str(part) => text.contains(part.as_str()),
        _ => true,
    };
    let mut wanted = String::from("to fail");
    if let Value::Class(class) = &kind {
        wanted = format!("to throw {}", class.name);
    }
    if let Value::Str(part) = &containing {
        wanted = format!("to fail with a message containing {:?}", part.as_str());
    }
    let held = failed && kind_holds && text_holds;
    if held != e.negated {
        return Ok(vec![Value::Nil]);
    }
    let not = if e.negated { "not." } else { "" };
    let not_word = if e.negated { "not " } else { "" };
    Err(format!(
        "expect(function).{not}toThrow(expected)\n  expected: {not_word}{wanted}\n  received: {received}"
    ))
}

/// `.not`: the same value, every matcher turned around.
fn negate(args: &[Value]) -> Result<Vec<Value>, String> {
    let (e, _) = split(args);
    Ok(vec![wrap(e.value.clone(), !e.negated)])
}

type Matcher = fn(&[Value]) -> Result<Vec<Value>, String>;

const MATCHERS: &[(&str, Matcher)] = &[
    ("toBe", to_be),
    ("toEqual", to_equal),
    ("toBeNil", to_be_nil),
    ("toBeTrue", to_be_true),
    ("toBeFalse", to_be_false),
    ("toBeNear", to_be_near),
    ("toBeGreaterThan", |a| {
        compare(a, "toBeGreaterThan", "greater than", Ordering::is_gt)
    }),
    ("toBeLessThan", |a| {
        compare(a, "toBeLessThan", "less than", Ordering::is_lt)
    }),
    ("toBeAtLeast", |a| {
        compare(a, "toBeAtLeast", "at least", Ordering::is_ge)
    }),
    ("toBeAtMost", |a| {
        compare(a, "toBeAtMost", "at most", Ordering::is_le)
    }),
    ("toContain", to_contain),
    ("toHaveLength", to_have_length),
    ("toMatch", to_match),
    ("toThrow", to_throw),
];

fn closure(name: &'static str, func: Matcher) -> Value {
    Value::NativeClosure(Rc::new(NativeClosure {
        name,
        func: Box::new(func),
        param_names: Vec::new(),
    }))
}

fn class() -> ForeignClass {
    let methods: FxHashMap<String, Value> = MATCHERS
        .iter()
        .map(|(name, func)| (name.to_string(), closure(name, *func)))
        .collect();
    let mut getters = FxHashMap::default();
    getters.insert("not".to_string(), closure("not", negate));
    ForeignClass {
        name: "Expectation".to_string(),
        package: Rc::from("testing"),
        methods,
        getters,
        setters: FxHashMap::default(),
    }
}

/// `Expectation<inner>`.
pub(super) fn expectation_of(inner: Type) -> Type {
    Type::Generic(Box::new(saule_ast::GenericType {
        name: "Expectation".to_string(),
        args: vec![inner],
    }))
}

/// What the checker knows of `Expectation<T>`:
///
/// ```text
/// class Expectation<T>
///   not: Expectation<T>
///   fn toBe(expected: T)            fn toEqual(expected: any)
///   fn toBeNil()  fn toBeTrue()  fn toBeFalse()
///   fn toBeNear(expected: float, within: float?)
///   fn toBeGreaterThan(other: T)    fn toBeLessThan(other: T)
///   fn toBeAtLeast(other: T)        fn toBeAtMost(other: T)
///   fn toContain(item: any)         fn toHaveLength(length: integer)
///   fn toMatch(pattern: string)     fn toThrow(expected: any?)
/// end
/// ```
pub(super) fn builtins() -> saule_semantic::builtins::Builtins {
    use saule_semantic::{ClassInfo, MethodSig};

    let named = |n: &str| Type::Named(n.to_string());
    let nullable = |t: Type| Type::Nullable(Box::new(t));
    let param = |name: &str, ty: Type| saule_ast::Param {
        name: name.to_string(),
        ty,
        default: None,
        variadic: false,
        span: 0..0,
    };
    let method = |params: Vec<saule_ast::Param>| MethodSig {
        remote: Default::default(),
        is_static: false,
        is_private: false,
        type_params: Vec::new(),
        type_bounds: Vec::new(),
        params,
        return_ty: Some(named("nil")),
    };
    let t = || named("T");
    let methods = vec![
        ("toBe", vec![param("expected", t())]),
        // Not `T`: what it compares is the shape, and a literal written to
        // match (`{{true}}`) is rarely the exact table type of the value.
        ("toEqual", vec![param("expected", named("any"))]),
        ("toBeNil", vec![]),
        ("toBeTrue", vec![]),
        ("toBeFalse", vec![]),
        (
            "toBeNear",
            vec![
                param("expected", named("float")),
                param("within", nullable(named("float"))),
            ],
        ),
        ("toBeGreaterThan", vec![param("other", t())]),
        ("toBeLessThan", vec![param("other", t())]),
        ("toBeAtLeast", vec![param("other", t())]),
        ("toBeAtMost", vec![param("other", t())]),
        ("toContain", vec![param("item", named("any"))]),
        ("toHaveLength", vec![param("length", named("integer"))]),
        ("toMatch", vec![param("pattern", named("string"))]),
        ("toThrow", vec![param("expected", nullable(named("any")))]),
    ];
    let mut info = ClassInfo {
        type_params: vec!["T".to_string()],
        ..ClassInfo::default()
    };
    for (name, params) in methods {
        info.members.insert(name.to_string(), false);
        info.methods.insert(name.to_string(), method(params));
    }
    info.members.insert("not".to_string(), false);
    info.field_types
        .insert("not".to_string(), expectation_of(t()));
    let mut builtins = saule_semantic::builtins::Builtins::default();
    builtins.classes.insert("Expectation".to_string(), info);
    builtins
}
