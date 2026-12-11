//! Values and function signatures as the REPL prints them.

use std::collections::HashSet;
use std::rc::Rc;

use saule_runtime::Value;

/// Format a runtime [`Value`] for REPL output.
///
/// Strings are quoted and escaped, tables are expanded recursively with cycle
/// detection, instances invoke `OpToString` if implemented or display their
/// fields otherwise, and tuple enum variants display their payloads.
pub fn format_value(value: &Value) -> String {
    let mut seen = HashSet::new();
    format_value_inner(value, &mut seen)
}

fn format_value_inner(value: &Value, seen: &mut HashSet<usize>) -> String {
    match value {
        Value::Nil => "nil".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(_) => value.to_display_string(),
        Value::Str(s) => quote_saule_string(s.as_str()),
        Value::Table(t) => {
            let ptr = Rc::as_ptr(t) as usize;
            if !seen.insert(ptr) {
                return "{...}".to_string();
            }
            let tbl = t.borrow();
            let mut parts = Vec::with_capacity(tbl.array.len() + tbl.map.len());
            for elem in tbl.array.iter() {
                parts.push(format_value_inner(elem, seen));
            }
            let mut map_entries: Vec<_> = tbl.map.iter().collect();
            map_entries.sort_by_key(|(a, _)| *a);
            for (k, v) in map_entries {
                let key_str = match k {
                    saule_runtime::value::TableKey::Str(s) if is_plain_ident(s.as_str()) => {
                        s.as_str().to_string()
                    }
                    saule_runtime::value::TableKey::Str(s) => {
                        format!("[{}]", quote_saule_string(s.as_str()))
                    }
                    saule_runtime::value::TableKey::Int(i) => format!("[{i}]"),
                    saule_runtime::value::TableKey::Bool(b) => format!("[{b}]"),
                };
                parts.push(format!("{key_str}: {}", format_value_inner(v, seen)));
            }
            seen.remove(&ptr);
            if parts.is_empty() {
                "{}".to_string()
            } else {
                format!("{{ {} }}", parts.join(", "))
            }
        }
        Value::Instance(inst) => {
            let has_to_string = inst.borrow().class.lookup_method("toString").is_some();
            if has_to_string && let Ok(rendered) = saule_runtime::ops::display_value_native(value) {
                return rendered;
            }
            let ptr = Rc::as_ptr(inst) as usize;
            let borrowed = inst.borrow();
            if !seen.insert(ptr) {
                return format!("{} {{ ... }}", borrowed.class.name);
            }
            let mut fields = Vec::new();
            for (name, val) in borrowed.iter_fields() {
                fields.push(format!("{name} = {}", format_value_inner(val, seen)));
            }
            seen.remove(&ptr);
            if fields.is_empty() {
                format!("{} {{}}", borrowed.class.name)
            } else {
                format!("{} {{ {} }}", borrowed.class.name, fields.join(", "))
            }
        }
        Value::EnumVariant(ev) => {
            let is_tuple = ev
                .enum_obj
                .borrow()
                .as_ref()
                .is_some_and(|e| e.tuple_variants.contains_key(ev.variant_name.as_str()));
            if is_tuple && let Some(Value::Table(t)) = ev.value() {
                let args: Vec<String> = t
                    .borrow()
                    .array
                    .iter()
                    .map(|v| format_value_inner(v, seen))
                    .collect();
                return format!(
                    "{}.{}({})",
                    ev.enum_name.as_str(),
                    ev.variant_name.as_str(),
                    args.join(", ")
                );
            }
            format!("{}.{}", ev.enum_name.as_str(), ev.variant_name.as_str())
        }
        other => other.to_display_string(),
    }
}

fn quote_saule_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn is_plain_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) fn format_fn_sig(sig: &saule_semantic::FunctionSig) -> String {
    let mut out = String::from("fn");
    if !sig.type_params.is_empty() {
        out.push('<');
        out.push_str(&sig.type_params.join(", "));
        out.push('>');
    }
    out.push('(');
    for (i, p) in sig.params.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        if p.variadic {
            out.push_str("...");
        }
        out.push_str(&p.name);
        out.push_str(": ");
        out.push_str(&saule_typeck::type_to_string(&p.ty));
        if p.default.is_some() {
            out.push_str(" = ...");
        }
    }
    out.push(')');
    if let Some(ret) = &sig.return_ty {
        out.push_str(" -> ");
        out.push_str(&saule_typeck::type_to_string(ret));
    }
    out
}
