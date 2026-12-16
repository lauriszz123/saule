//! How a failed expectation shows a value, and what `toEqual` calls equal.
//!
//! Showing is for a reader comparing two values line by line, so it says
//! more than `tostring`: a string keeps its quotes (`"1"` is not `1`), a
//! float its decimal point, and an object its class and fields.

use std::rc::Rc;

use crate::ops::values_equal;
use crate::value::Value;

/// How deep a value is shown or compared before it is cut off. A table that
/// holds itself would otherwise never end.
const DEEPEST: usize = 6;

/// `value` as a failure message shows it.
pub(super) fn show(value: &Value) -> String {
    let mut out = String::new();
    write(value, 0, &mut out);
    out
}

fn write(value: &Value, depth: usize, out: &mut String) {
    if depth > DEEPEST {
        out.push('…');
        return;
    }
    match value {
        Value::Str(s) => out.push_str(&format!("{:?}", &***s)),
        Value::Table(t) => {
            let t = t.borrow();
            out.push('{');
            let mut first = true;
            let mut sep = |out: &mut String| {
                if !std::mem::take(&mut first) {
                    out.push_str(", ");
                }
            };
            for item in &t.array {
                sep(out);
                write(item, depth + 1, out);
            }
            for (key, item) in &t.map {
                sep(out);
                out.push_str(&key.display());
                out.push_str(" = ");
                write(item, depth + 1, out);
            }
            out.push('}');
        }
        Value::Instance(obj) if !crate::ops::has_overload(value, "toString") => {
            let obj = obj.borrow();
            out.push_str(&obj.class.name);
            out.push('(');
            for (i, (name, field)) in obj.iter_fields().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(name);
                out.push_str(": ");
                write(field, depth + 1, out);
            }
            out.push(')');
        }
        Value::EnumVariant(v) => {
            out.push_str(&format!("{}.{}", v.enum_name, v.variant_name));
            let mut fields: Vec<&Value> = (0..).map_while(|i| v.field(i)).collect();
            if fields.is_empty() {
                // A valued variant, or a tuple whose table was already made.
                fields.extend(v.value());
            }
            if !fields.is_empty() {
                out.push('(');
                for (i, field) in fields.into_iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write(field, depth + 1, out);
                }
                out.push(')');
            }
        }
        Value::Nil | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Bytes(_) => {
            out.push_str(&value.to_display_string())
        }
        other => match crate::ops::display_value_native(other) {
            Ok(text) => out.push_str(&text),
            Err(_) => out.push_str(&format!("<{}>", other.type_name())),
        },
    }
}

/// `toEqual`: the same value, or one built the same way. Tables are equal
/// when their items are, objects when they are of one class and their
/// fields are, and enum values when they are the same variant carrying
/// equal values. Everything else is `==`.
pub(super) fn same(a: &Value, b: &Value) -> bool {
    same_at(a, b, 0)
}

fn same_at(a: &Value, b: &Value, depth: usize) -> bool {
    if values_equal(a, b) {
        return true;
    }
    if depth > DEEPEST {
        return false;
    }
    let deep = |x: &Value, y: &Value| same_at(x, y, depth + 1);
    match (a, b) {
        (Value::Table(x), Value::Table(y)) => {
            let (x, y) = (x.borrow(), y.borrow());
            x.array.len() == y.array.len()
                && x.map.len() == y.map.len()
                && x.array.iter().zip(y.array.iter()).all(|(p, q)| deep(p, q))
                && x.map.iter().all(|(k, v)| deep(v, &y.get(&k.to_value())))
        }
        (Value::Instance(x), Value::Instance(y)) => {
            let (x, y) = (x.borrow(), y.borrow());
            Rc::ptr_eq(&x.class, &y.class)
                && x.fields.iter().zip(&y.fields).all(|(p, q)| deep(p, q))
        }
        (Value::EnumVariant(x), Value::EnumVariant(y)) => {
            let carried = |v: &crate::value::EnumVariantObject| -> Vec<Value> {
                // Fields first: asking a tuple variant for its value makes
                // a table of them, and a comparison should change nothing.
                let fields: Vec<Value> = (0..).map_while(|i| v.field(i)).cloned().collect();
                if fields.is_empty() {
                    v.value().cloned().into_iter().collect()
                } else {
                    fields
                }
            };
            let (p, q) = (carried(x), carried(y));
            x.enum_name == y.enum_name
                && x.variant_name == y.variant_name
                && p.len() == q.len()
                && p.iter().zip(&q).all(|(p, q)| deep(p, q))
        }
        _ => false,
    }
}

/// Whether `item` is one of `list`'s items, by [`same`].
pub(super) fn holds(list: &Value, item: &Value) -> bool {
    match list {
        Value::Table(t) => {
            let t = t.borrow();
            t.array.iter().chain(t.map.values()).any(|v| same(v, item))
        }
        _ => false,
    }
}
