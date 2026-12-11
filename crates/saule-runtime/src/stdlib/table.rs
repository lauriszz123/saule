//! `Table` static class — array-part helpers.
//!
//! All functions operate on the array side of a `table` value. The shapes
//! follow Saule's strict-typing aesthetic — the optional `pos` parameter
//! always comes *last* (unlike Lua's `table.insert(list, pos, value)`).
//!
//! * `Table.insert(list, value, pos?)` — append, or insert-at-position.
//! * `Table.remove(list, pos?)`        — remove last, or remove-at-position; returns the removed value (nullable).
//! * `Table.sort(list, comp)`           — in-place sort using the user comparator.
//! * `Table.concat(list, sep?, i?, j?)` — join array elements with a separator.
//!
//! Overloading is done by arg count (Lua-style) rather than by named
//! parameters, because native callables don't yet route named args. The
//! ergonomic equivalents are preserved:
//!
//!   `Table.insert(list, x)`        -- append
//!   `Table.insert(list, x, 1)`     -- prepend
//!   `Table.remove(list)`           -- pop last
//!   `Table.remove(list, 1)`        -- shift first
//!   `Table.concat(list)`           -- join with ""
//!   `Table.concat(list, ", ")`     -- join with separator
//!   `Table.concat(list, ", ", 2)`  -- from index 2 to end
//!   `Table.concat(list, ", ", 2, 4)` -- range

use crate::fxhash::fxmap;
use std::cell::RefCell;
use std::rc::Rc;

use crate::native_packages::NativePackage;
use crate::prelude::Prelude;
use crate::stdlib::expect_min_arity;
use crate::value::SauleStr;
use crate::value::{ClassObject, NativeClosure, TableObject, Value};

/// `from "table" import Table`. Auto-prelude'd so bare `Table.insert(…)`
/// also works.
pub static TABLE_PACKAGE: NativePackage = NativePackage {
    name: "table",
    version: saule_version::VERSION,
    install,
    exports: &["Table"],
    register_sigs,
    builtins: empty_builtins,
    auto_prelude: true,
};

fn empty_builtins() -> saule_semantic::builtins::Builtins {
    saule_semantic::builtins::Builtins::default()
}

pub fn install(env: &Rc<RefCell<Prelude>>) {
    let mut static_fields = fxmap();
    static_fields.insert(
        "insert".to_string(),
        native_multi("Table.insert", tbl_insert),
    );
    static_fields.insert(
        "remove".to_string(),
        native_multi("Table.remove", tbl_remove),
    );
    static_fields.insert(
        "removeKey".to_string(),
        native_multi("Table.removeKey", tbl_remove_key),
    );
    static_fields.insert("sort".to_string(), native_multi("Table.sort", tbl_sort));
    static_fields.insert(
        "concat".to_string(),
        native_multi("Table.concat", tbl_concat),
    );
    static_fields.insert("len".to_string(), native_multi("Table.len", tbl_len));
    static_fields.insert(
        "contains".to_string(),
        native_multi("Table.contains", tbl_contains),
    );
    static_fields.insert(
        "indexOf".to_string(),
        native_multi("Table.indexOf", tbl_index_of),
    );
    static_fields.insert("keys".to_string(), native_multi("Table.keys", tbl_keys));
    static_fields.insert(
        "values".to_string(),
        native_multi("Table.values", tbl_values),
    );
    static_fields.insert(
        "reverse".to_string(),
        native_multi("Table.reverse", tbl_reverse),
    );
    static_fields.insert("slice".to_string(), native_multi("Table.slice", tbl_slice));
    static_fields.insert("copy".to_string(), native_multi("Table.copy", tbl_copy));
    static_fields.insert("clear".to_string(), native_multi("Table.clear", tbl_clear));

    let class = ClassObject {
        interfaces: Vec::new(),
        name: "Table".to_string(),
        parent: None,
        // Statics only — a stdlib namespace class is never instantiated.
        layout: Default::default(),
        methods: Default::default(),
        static_fields: RefCell::new(static_fields),
        slot_statics: None,
        static_methods: Default::default(),
    };
    env.borrow_mut()
        .define("Table".to_string(), Value::Class(Rc::new(class)));
}

/// Register native signatures for the typechecker (lazy, via `sigs::lookup`).
pub fn register_sigs() {
    use crate::stdlib::sigs::{register_g, t_any, t_named, t_nullable, t_table, t_table_map};
    use saule_ast::Type;
    let any = || t_any();
    let i = || t_named("integer");
    let s = || t_named("string");
    let b = || t_named("boolean");
    let nil = || t_named("nil");
    // First arg of every Table.* function must be a table.
    let table_any = || Type::Table {
        key: None,
        value: Box::new(t_any()),
    };
    // `table<V>` — the element-typed table used by the generic `Table.*`
    // sigs below. `V` is unified against the actual receiver's element type
    // so e.g. `Table.insert(self.storage, "")` rejects `string` when
    // `self.storage: table<Entry>`.
    let table_v = || Type::Table {
        key: None,
        value: Box::new(t_named("V")),
    };

    // `Table.insert<V>(list: table<V>, value: V, pos: integer?)` — appends,
    // or inserts at `pos`. Generic so the element type is enforced.
    register_g(
        "Table.insert",
        vec!["V"],
        vec![table_v(), t_named("V"), t_nullable(i())],
        vec![nil()],
    );
    // `Table.remove<V>(list: table<V>, pos: integer?) -> V?` — removes and
    // returns the element, or `nil` when the slot is empty / out of range.
    register_g(
        "Table.remove",
        vec!["V"],
        vec![table_v(), t_nullable(i())],
        vec![t_nullable(t_named("V"))],
    );
    // `Table.sort<V>(list: table<V>, cmp: fn(V, V) -> boolean) -> nil` —
    // generic so the comparator's parameter types are tied to the table's
    // element type. (Lambda parameter inference is still a separate work
    // item; the binding at least propagates `V` from the receiver.)
    use crate::stdlib::sigs::t_function;
    register_g(
        "Table.sort",
        vec!["V"],
        vec![
            table_v(),
            t_function(vec![t_named("V"), t_named("V")], t_named("boolean")),
        ],
        vec![nil()],
    );
    // `Table.concat<V>(list: table<V>, sep?, from?, to?) -> string` — joins
    // any element type, rendering each the way `tostring` would.
    //
    // The signature used to insist on `table<string>` even though the
    // implementation has always called `to_display_string` on every element,
    // so `Table.concat({1, 2, 3}, ",")` was a type error against a
    // restriction the code did not have. The docs described the generic
    // behaviour; only the signature disagreed.
    register_g(
        "Table.concat",
        vec!["V"],
        vec![table_v(), t_nullable(s()), t_nullable(i()), t_nullable(i())],
        vec![s()],
    );

    // ─── queries and reshaping ──────────────────────────────────────────
    //
    // These describe a table rather than change one — except `reverse` and
    // `clear`, which are in-place because that is what `Table` is for. The
    // rule across the two modules: `Table.*` mutates or answers questions
    // about a table, `Iter.*` transforms a sequence into a new one. Nothing
    // appears in both under the same meaning.

    // `Table.len(t) -> integer` — the array length, the same number `#t`
    // gives. Worth a name of its own so it is discoverable next to
    // `String.len`, and so it can be passed where `#` cannot go.
    register_g("Table.len", vec!["V"], vec![table_v()], vec![i()]);
    // `Table.contains<V>(t: table<V>, value: V) -> boolean` and its index
    // counterpart. Both search the array part only, and both compare with
    // `==` — so a class that implements `OpEq` is matched by its own rule
    // rather than by identity.
    register_g(
        "Table.contains",
        vec!["V"],
        vec![table_v(), t_named("V")],
        vec![b()],
    );
    register_g(
        "Table.indexOf",
        vec!["V"],
        vec![table_v(), t_named("V")],
        vec![t_nullable(i())],
    );
    // `Table.keys<K, V>(t: table<K, V>) -> table<K>` /
    // `Table.values<K, V>(t) -> table<V>` — the map side, which until now
    // could only be read one key at a time by a caller who already knew the
    // keys. Array entries are included under their integer indices, so an
    // array table answers `{1, 2, …, #t}` and its own elements.
    let table_kv = || Type::Table {
        key: Some(Box::new(t_named("K"))),
        value: Box::new(t_named("V")),
    };
    register_g(
        "Table.keys",
        vec!["K", "V"],
        vec![table_kv()],
        vec![t_table(t_named("K"))],
    );
    register_g(
        "Table.removeKey",
        vec!["K", "V"],
        vec![table_kv(), t_named("K")],
        vec![t_nullable(t_named("V"))],
    );
    register_g(
        "Table.values",
        vec!["K", "V"],
        vec![table_kv()],
        vec![t_table(t_named("V"))],
    );
    // In-place: reverses / empties the receiver and answers `nil`, matching
    // `insert` and `sort` rather than returning a new table.
    register_g("Table.reverse", vec!["V"], vec![table_v()], vec![nil()]);
    // Keyed `table<K, V>`, not `table<V>`: `clear` empties *both* halves, so
    // typing it to the array form alone refused the map-only tables it is
    // documented to work on — and an array table satisfies `table<K, V>`
    // with `K` bound to `integer`.
    register_g(
        "Table.clear",
        vec!["K", "V"],
        vec![t_table_map(t_named("K"), t_named("V"))],
        vec![nil()],
    );
    // `Table.slice<V>(t, from, to?) -> table<V>` — a new table holding the
    // 1-based range `[from, to]`, `to` defaulting to the end. Negative
    // indices count from the end, as they do in `String.sub`, and an
    // out-of-range slice is empty rather than an error: slicing is how
    // "up to n items" is asked for, and that question has an answer when there
    // are fewer.
    register_g(
        "Table.slice",
        vec!["V"],
        vec![table_v(), i(), t_nullable(i())],
        vec![table_v()],
    );
    // `Table.copy<V>(t) -> table<V>` — a shallow copy of both the array and
    // the map part. Elements are shared, so copying a table of instances
    // gives a new table pointing at the same instances.
    register_g("Table.copy", vec!["V"], vec![table_v()], vec![table_v()]);
    let _ = (any, table_any, s);
}

fn native_multi(name: &'static str, func: fn(&[Value]) -> Result<Vec<Value>, String>) -> Value {
    Value::NativeClosure(Rc::new(NativeClosure {
        name,
        func: Box::new(func),
        param_names: Vec::new(),
    }))
}

// ─── helpers ────────────────────────────────────────────────────────────────

fn expect_table(
    name: &str,
    args: &[Value],
    idx: usize,
) -> Result<Rc<RefCell<TableObject>>, String> {
    match args.get(idx) {
        Some(Value::Table(t)) => Ok(t.clone()),
        Some(other) => Err(super::wrong_arg(name, idx, "a `table`", other)),
        None => Err(super::missing_arg(name, idx)),
    }
}

fn expect_int_arg(name: &str, args: &[Value], idx: usize) -> Result<i64, String> {
    match args.get(idx) {
        Some(Value::Int(n)) => Ok(*n),
        Some(other) => Err(super::wrong_arg(name, idx, "an `integer`", other)),
        None => Err(super::missing_arg(name, idx)),
    }
}

fn expect_string_arg(name: &str, args: &[Value], idx: usize) -> Result<String, String> {
    match args.get(idx) {
        Some(Value::Str(s)) => Ok((**s).clone()),
        Some(other) => Err(super::wrong_arg(name, idx, "a `string`", other)),
        None => Err(super::missing_arg(name, idx)),
    }
}

// ─── Table.insert ────────────────────────────────────────────────────────────
//
// Two arities (Saule convention: optional `pos` comes *last*):
//   Table.insert(list, value)         -- append
//   Table.insert(list, value, pos)    -- shift right and insert at pos (1-based)

fn tbl_insert(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.insert", args, 2)?;
    let table = expect_table("Table.insert", args, 0)?;

    match args.len() {
        2 => {
            let value = args[1].clone();
            table.borrow_mut().array.push(value);
            Ok(vec![Value::Nil])
        }
        3 => {
            let value = args[1].clone();
            let pos = expect_int_arg("Table.insert", args, 2)?;
            let mut t = table.borrow_mut();
            let len = t.array.len() as i64;
            if pos < 1 || pos > len + 1 {
                return Err(format!(
                    "Table.insert: position {pos} is out of range for a table of length {len} — \
                     the position comes last, `Table.insert(t, value, pos)`, and must be from 1 to {}; leave it out to append",
                    len + 1
                ));
            }
            t.array.insert((pos - 1) as usize, value);
            Ok(vec![Value::Nil])
        }
        n => Err(format!("`Table.insert` takes 2 or 3 arguments, got {n}")),
    }
}

// ─── Table.remove ────────────────────────────────────────────────────────────
//
//   Table.remove(list)        -- remove + return the last element (or nil if empty)
//   Table.remove(list, pos)   -- remove + return the element at pos (or nil if oor)

fn tbl_remove(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.remove", args, 1)?;
    let table = expect_table("Table.remove", args, 0)?;

    // Two flavours, dispatched by the type of the second argument:
    //   Table.remove(t)             -> pop last from the array
    //   Table.remove(t, n: integer) -> remove array slot n
    //   Table.remove(t, k: string | boolean) -> delete a map entry
    if args.len() >= 2 && !matches!(&args[1], Value::Int(_) | Value::Nil) {
        let mut t = table.borrow_mut();
        return Ok(vec![t.remove(&args[1])]);
    }

    let mut t = table.borrow_mut();
    let len = t.array.len();

    let pos: i64 = if args.len() >= 2 {
        expect_int_arg("Table.remove", args, 1)?
    } else if len == 0 {
        return Ok(vec![Value::Nil]);
    } else {
        len as i64
    };

    if len == 0 || pos < 1 || (pos as usize) > len {
        return Ok(vec![Value::Nil]);
    }
    let removed = t.array.remove((pos - 1) as usize);
    Ok(vec![removed])
}

// ─── Table.sort ──────────────────────────────────────────────────────────────
//
//   Table.sort(list, comp)
//   - `comp(a, b)` should return true if `a` must come before `b`.
//   - Comparator is required; for default ordering wrap it explicitly.

fn tbl_sort(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.sort", args, 2)?;
    let table = expect_table("Table.sort", args, 0)?;
    let comp = args[1].clone();

    // Copy out, sort, write back — keeps the comparator from re-entering the
    // borrowed table while the sort is in flight.
    let mut src: Vec<Value> = table.borrow().array.clone();
    let n = src.len();

    // Bottom-up merge sort, driven by `cmp(a, b)` alone.
    //
    // `sort_by` wants a three-way `Ordering`, which a boolean "a before b"
    // predicate can only produce by asking twice — once as `cmp(a, b)` and,
    // when that is false, again as `cmp(b, a)` to tell Greater from Equal.
    // That is a Saule-level call per extra probe, and it fired on rougly half
    // of every comparison in the sort. Merging needs only the one question
    // ("does the right element belong before the left?"), so this asks it
    // once, and taking the left element on a tie keeps the sort stable.
    //
    // Two buffers that swap roles every pass, and every element **moved**
    // from one to the other rather than copied. Merging into a scratch buffer
    // and copying the run back cost two clones and a drop per element per
    // pass — for a heap value two refcount bumps and a decrement, on each of
    // the ~18 passes a 200k-element sort makes — and that bookkeeping was
    // more of the `sort` benchmark than the comparisons it was arranging.
    // A move is a 16-byte copy that leaves a `Nil` behind, and a `Nil` owns
    // nothing: when a comparator fails part-way, dropping both buffers frees
    // every element exactly once, and the table itself was never touched.
    let mut dst: Vec<Value> = vec![Value::Nil; n];
    fn take(v: &mut Value) -> Value {
        std::mem::replace(v, Value::Nil)
    }
    // Scratch for the comparator's two arguments, allocated once for the
    // whole sort rather than once per comparison.
    let mut argbuf: Vec<Value> = Vec::with_capacity(2);
    // The register file the comparator runs on, opened once for the whole
    // sort rather than taken from the re-entry pool and handed back on every
    // comparison. `None` for a native comparator, which has nothing to hold
    // open — see `call_value_session`.
    let mut session = crate::call::call_value_session(&comp);
    // A comparator that only compares its arguments, over values it can
    // compare: sorted here, with no call at all.
    if let Some(how) = session.as_ref().and_then(|s| s.compares())
        && sort_plainly(&mut src, how)
    {
        *table.borrow_mut().array = src;
        return Ok(vec![Value::Nil]);
    }
    let mut width = 1;
    while width < n {
        let mut lo = 0;
        while lo < n {
            let mid = (lo + width).min(n);
            let hi = (lo + 2 * width).min(n);
            let (mut i, mut j, mut k) = (lo, mid, lo);
            while i < mid && j < hi {
                if invoke_comp(&comp, session.as_deref_mut(), &src[j], &src[i], &mut argbuf)? {
                    dst[k] = take(&mut src[j]);
                    j += 1;
                } else {
                    dst[k] = take(&mut src[i]);
                    i += 1;
                }
                k += 1;
            }
            // Whichever run is left over — and, on the last stretch of a
            // pass, a run with no partner at all, which still has to reach
            // the other buffer.
            for x in (i..mid).chain(j..hi) {
                dst[k] = take(&mut src[x]);
                k += 1;
            }
            lo += 2 * width;
        }
        std::mem::swap(&mut src, &mut dst);
        width *= 2;
    }

    // Through the array itself, not round it: a loop going over the table
    // keeps the order it began with.
    *table.borrow_mut().array = src;
    Ok(vec![Value::Nil])
}

/// Sort `items` as a comparator that is `how` would have them, without
/// calling it. `false`, and `items` as they were, when they are not all
/// what it compares: the sort that asks the comparator then says what a
/// call of it says.
///
/// `(a, b) => a < b` is two instructions, and calling it took a frame
/// pushed and popped for each of the three and a half million times a
/// sort of 200 000 numbers asks: nine tenths of the sort.
///
/// The order is the one the merge above gives. Integers that compare equal
/// are the same value, so any correct sort of them is that order. Floats
/// have two zeros that compare equal and are not the same, and a NaN that
/// answers `false` to everything: a NaN sends the whole sort back to the
/// comparator, and the strict comparisons, the only ones taken for floats,
/// leave equal values in the order they came in, as the merge does.
fn sort_plainly(items: &mut [Value], how: crate::value::Comparison) -> bool {
    use crate::value::Comparison::*;
    match how {
        IntLess | IntAtMost | IntGreater | IntAtLeast => {
            if !items.iter().all(|v| matches!(v, Value::Int(_))) {
                return false;
            }
            let key = |v: &Value| match v {
                Value::Int(n) => *n,
                _ => 0,
            };
            if matches!(how, IntLess | IntAtMost) {
                items.sort_unstable_by_key(key);
            } else {
                items.sort_unstable_by_key(|v| std::cmp::Reverse(key(v)));
            }
        }
        FloatLess | FloatGreater => {
            if !items
                .iter()
                .all(|v| matches!(v, Value::Float(f) if !f.is_nan()))
            {
                return false;
            }
            let key = |v: &Value| match v {
                Value::Float(f) => *f,
                _ => 0.0,
            };
            // No NaN among them, so every pair has an order.
            let order = |a: &Value, b: &Value| {
                key(a)
                    .partial_cmp(&key(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            };
            if how == FloatLess {
                items.sort_by(order);
            } else {
                items.sort_by(|a, b| order(b, a));
            }
        }
    }
    true
}

/// Ask the comparator whether `a` precedes `b`.
///
/// `buf` is the caller's scratch, reused across the whole sort. A sort of
/// 200k elements asks this about 3.5 million times, so the arguments go in a
/// buffer that already exists, and a bytecode comparator answers through
/// `invoke_first` with no `Vec` around the one boolean it returns.
fn invoke_comp(
    comp: &Value,
    session: Option<&mut (dyn crate::value::CallSession + '_)>,
    a: &Value,
    b: &Value,
    buf: &mut Vec<Value>,
) -> Result<bool, String> {
    if !matches!(
        comp,
        Value::Native(_) | Value::NativeClosure(_) | Value::VmFunction(_)
    ) {
        return Err(format!(
            "{} — pass a comparator such as `fn(a, b) -> boolean return a > b end`, or leave it out to sort ascending",
            super::wrong_arg("Table.sort", 1, "a function", comp)
        ));
    }
    let failed = |e: crate::error::RuntimeError| {
        format!("Table.sort: comparator failed: {}", e.plain_message())
    };
    match session {
        // A bytecode comparator: its answer is read where it left it, and
        // the two arguments are lent from here (`CallSession::call_ref`).
        Some(s) => {
            let asked = [a.clone_parts(), b.clone_parts()];
            Ok(s.call_ref(&asked, 0..0).map_err(failed)?.is_truthy())
        }
        None => {
            buf.clear();
            buf.push(a.clone());
            buf.push(b.clone());
            let result = crate::call::call_value_first(comp, buf, 0..0).map_err(failed)?;
            Ok(result.is_truthy())
        }
    }
}

// ─── Table.concat ────────────────────────────────────────────────────────────
//
//   Table.concat(list)                       -- join with ""
//   Table.concat(list, sep)                  -- join with sep
//   Table.concat(list, sep, i)               -- from index i to end
//   Table.concat(list, sep, i, j)            -- range [i, j]

fn tbl_concat(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.concat", args, 1)?;
    let table = expect_table("Table.concat", args, 0)?;
    let sep = if args.len() >= 2 && !matches!(args[1], Value::Nil) {
        expect_string_arg("Table.concat", args, 1)?
    } else {
        String::new()
    };
    let t = table.borrow();
    let len = t.array.len() as i64;
    let i = if args.len() >= 3 && !matches!(args[2], Value::Nil) {
        expect_int_arg("Table.concat", args, 2)?
    } else {
        1
    };
    let j = if args.len() >= 4 && !matches!(args[3], Value::Nil) {
        expect_int_arg("Table.concat", args, 3)?
    } else {
        len
    };

    if i > j {
        return Ok(vec![Value::Str(SauleStr::new(String::new()))]);
    }
    if i < 1 || j > len {
        return Err(format!(
            "Table.concat: range {i} to {j} is out of bounds for a table of length {len} — \
             `Table.concat(t, sep, i, j)` joins elements `i` through `j`, which must lie between 1 and {len}"
        ));
    }

    let mut out = String::new();
    for k in i..=j {
        if k > i {
            out.push_str(&sep);
        }
        out.push_str(&t.array[(k - 1) as usize].to_display_string());
    }
    Ok(vec![Value::Str(SauleStr::new(out))])
}

// ─── queries and reshaping ──────────────────────────────────────────────────
//
// `Table` was four functions — insert, remove, sort, concat — which meant
// every "is this in the list?", "what are the keys?", "give me the first ten"
// was a hand-written loop. These are the table-shaped answers; the
// sequence-shaped ones (map / filter / reduce and friends) live in `Iter`,
// and nothing is spelled the same way in both.

/// Compare two elements with the language's own `==`.
///
/// Not [`crate::ops::values_equal`], which compares instances by identity.
/// A class that implements `OpEq` has said what equality means for its
/// values, and `Table.contains(points, Vec2(1, 2))` should honour that —
/// otherwise the answer depends on which allocation the caller happens to
/// hold, which is never the question being asked.
fn element_eq(a: &Value, b: &Value) -> Result<bool, String> {
    crate::ops::binary(saule_ast::BinOp::Eq, a.clone(), b.clone(), 0..0)
        .map(|v| v.is_truthy())
        .map_err(|e| format!("Table: comparison failed: {e}"))
}

fn tbl_len(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.len", args, 1)?;
    let table = expect_table("Table.len", args, 0)?;
    let len = table.borrow().array.len() as i64;
    Ok(vec![Value::Int(len)])
}

fn tbl_contains(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.contains", args, 2)?;
    let table = expect_table("Table.contains", args, 0)?;
    // Copy the array out before comparing: `==` may run an `OpEq` method,
    // and that method is free to touch the table it was called about. Holding
    // the borrow across the call would panic instead.
    let elements: Vec<Value> = table.borrow().array.clone();
    for element in &elements {
        if element_eq(element, &args[1])? {
            return Ok(vec![Value::Bool(true)]);
        }
    }
    Ok(vec![Value::Bool(false)])
}

fn tbl_index_of(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.indexOf", args, 2)?;
    let table = expect_table("Table.indexOf", args, 0)?;
    let elements: Vec<Value> = table.borrow().array.clone();
    for (i, element) in elements.iter().enumerate() {
        if element_eq(element, &args[1])? {
            return Ok(vec![Value::Int(i as i64 + 1)]);
        }
    }
    Ok(vec![Value::Nil])
}

/// Array indices first, in order, then the map entries.
///
/// The map half has no order of its own — it is a hash map — so only the
/// array prefix is promised to come back sorted. Callers who need the rest
/// ordered should sort what they get.
fn tbl_keys(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.keys", args, 1)?;
    let table = expect_table("Table.keys", args, 0)?;
    let t = table.borrow();
    let mut keys: Vec<Value> = (1..=t.array.len() as i64).map(Value::Int).collect();
    keys.extend(t.map.keys().map(key_to_value));
    Ok(vec![Value::Table(Rc::new(RefCell::new(
        TableObject::from_array(keys),
    )))])
}

fn tbl_values(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.values", args, 1)?;
    let table = expect_table("Table.values", args, 0)?;
    let t = table.borrow();
    let mut values: Vec<Value> = t.array.clone();
    values.extend(t.map.values().cloned());
    Ok(vec![Value::Table(Rc::new(RefCell::new(
        TableObject::from_array(values),
    )))])
}

fn key_to_value(key: &crate::value::TableKey) -> Value {
    use crate::value::TableKey;
    match key {
        TableKey::Int(i) => Value::Int(*i),
        TableKey::Str(s) => Value::Str(s.clone()),
        TableKey::Bool(b) => Value::Bool(*b),
    }
}

fn tbl_reverse(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.reverse", args, 1)?;
    let table = expect_table("Table.reverse", args, 0)?;
    table.borrow_mut().array.reverse();
    Ok(vec![Value::Nil])
}

fn tbl_clear(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.clear", args, 1)?;
    let table = expect_table("Table.clear", args, 0)?;
    let mut t = table.borrow_mut();
    t.array.clear();
    t.map.clear();
    Ok(vec![Value::Nil])
}

/// `Table.slice(t, from, to?)` — a new table over the 1-based range.
///
/// Out-of-range is empty, not an error. Slicing is how "up to the
/// first n" is written, and that has a sensible answer when there are fewer than n —
/// unlike `Table.concat`, whose range is a claim about content that *should*
/// be checked. Negative indices count from the end, matching `String.sub`.
fn tbl_slice(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.slice", args, 2)?;
    let table = expect_table("Table.slice", args, 0)?;
    let t = table.borrow();
    let len = t.array.len() as i64;

    let from_raw = expect_int_arg("Table.slice", args, 1)?;
    let to_raw = if args.len() >= 3 && !matches!(args[2], Value::Nil) {
        expect_int_arg("Table.slice", args, 2)?
    } else {
        len
    };

    let resolve = |i: i64| if i < 0 { len + i + 1 } else { i };
    let from = resolve(from_raw).max(1);
    let to = resolve(to_raw).min(len);
    if from > to {
        return Ok(vec![Value::Table(Rc::new(
            RefCell::new(TableObject::new()),
        ))]);
    }
    let picked: Vec<Value> = t.array[(from - 1) as usize..to as usize].to_vec();
    Ok(vec![Value::Table(Rc::new(RefCell::new(
        TableObject::from_array(picked),
    )))])
}

/// Shallow copy of both halves. Elements are shared `Rc`s, so a copied table
/// of instances points at the same instances — the copy protects the *table*
/// from mutation, not what it holds.
fn tbl_copy(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.copy", args, 1)?;
    let table = expect_table("Table.copy", args, 0)?;
    let t = table.borrow();
    Ok(vec![Value::Table(Rc::new(RefCell::new(TableObject {
        array: t.array.clone().into(),
        map: t.map.clone(),
    })))])
}

/// Removes a key from the table, returning the value that was removed.
fn tbl_remove_key(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("Table.removeKey", args, 2)?;
    let table = expect_table("Table.removeKey", args, 0)?;
    let removed = table.borrow_mut().remove(&args[1]);
    Ok(vec![removed])
}
