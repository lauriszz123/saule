//! What a name means because of the module around it, rather than the
//! block it is written in: the module's own top-level variables, the
//! enclosing class's statics, and the names an import line brings in.
//!
//! Both walkers ask these questions and have to agree on the answers, or
//! go to definition would land somewhere find references doesn't list.

use std::ops::Range;

use saule_ast::{Decl, Expr, ImportNames, Module, Spanned, Stmt, Type};
use saule_semantic::{with_classes, with_functions};

use super::Symbol;
use super::util::{
    LocalBind, inferred_type_of, is_ident_byte, locate_word_in, static_method_owner,
    type_name_symbol,
};

/// The module's top-level `local`s and `const`s, and the variables it
/// exports.
///
/// These are module slots, not locals of the module's body: every function
/// in the file reaches them, a function declared above one included. A walk
/// that entered each function with an empty scope lost them, so a use inside
/// a function went nowhere and was missing from the declaration's
/// references.
pub(super) fn module_bindings(module: &Module, source: &str) -> Vec<LocalBind> {
    let mut out: Vec<LocalBind> = Vec::new();
    for s in &module.stmts {
        match &s.value {
            Stmt::Local {
                name, ty, value, ..
            } => {
                let ty = binding_type(ty, value.as_ref(), &out);
                let def_span =
                    locate_word_in(source, &s.span, name).unwrap_or_else(|| s.span.clone());
                out.push(LocalBind {
                    name: name.clone(),
                    def_span,
                    ty,
                });
            }
            Stmt::LocalMulti { names, values } => {
                for (i, (name, name_span, ty)) in names.iter().enumerate() {
                    let ty = binding_type(ty, values.get(i), &out);
                    out.push(LocalBind {
                        name: name.clone(),
                        def_span: name_span.clone(),
                        ty,
                    });
                }
            }
            Stmt::Decl(d) => {
                if let Decl::Variable {
                    name,
                    name_span,
                    ty,
                    value,
                    ..
                } = &d.value
                {
                    let ty = binding_type(ty, value.as_ref(), &out);
                    out.push(LocalBind {
                        name: name.clone(),
                        def_span: name_span.clone(),
                        ty,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

fn binding_type(ty: &Option<Type>, value: Option<&Spanned<Expr>>, earlier: &[LocalBind]) -> Type {
    ty.clone()
        .or_else(|| value.and_then(|v| inferred_type_of(&v.value, earlier, &None)))
        .unwrap_or_else(|| Type::Named("any".into()))
}

/// A module variable named `name`, when nothing nearer has that name.
///
/// Inside a class, its statics come first: a bare `count` in a method is
/// the class's `static count` before it is a module `local count`, as the
/// compiler resolves it.
pub(super) fn module_binding<'b>(
    module_locals: &'b [LocalBind],
    enclosing_class: Option<&str>,
    name: &str,
) -> Option<&'b LocalBind> {
    if let Some(class) = enclosing_class
        && (static_method_owner(class, name).is_some() || static_field_owner(class, name).is_some())
    {
        return None;
    }
    module_locals.iter().rev().find(|l| l.name == name)
}

/// The class, `class` or one of its ancestors, that declares a static field
/// `name`. A bare `count` inside a method of the class is that field.
pub(super) fn static_field_owner(class: &str, name: &str) -> Option<String> {
    with_classes(|reg| {
        let mut cur = Some(class.to_string());
        while let Some(cname) = cur {
            let info = reg.get(&cname)?;
            if info.static_fields.contains(name) {
                return Some(cname);
            }
            cur = info.parent.clone();
        }
        None
    })
}

/// Where each unaliased name of a `from path import A, B as C` list is
/// written, with what it names.
///
/// The names are looked for after the `import` keyword, one after another,
/// so a path that spells the same word is not taken for one. An aliased
/// name is skipped: what the file uses is the alias, which no declaration
/// is called.
pub(super) fn import_list_names(
    source: &str,
    decl: &Range<usize>,
    names: &ImportNames,
) -> Vec<(Range<usize>, Symbol)> {
    let ImportNames::List(list) = names else {
        return Vec::new();
    };
    let end = decl.end.min(source.len());
    let Some(mut at) = import_keyword_end(source, decl) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, alias) in list {
        let Some(span) = locate_word_in(source, &(at..end), name) else {
            break;
        };
        at = span.end;
        if let Some(alias) = alias {
            if let Some(alias_span) = locate_word_in(source, &(at..end), alias) {
                at = alias_span.end;
            }
            continue;
        }
        if let Some(symbol) = imported_symbol(name) {
            out.push((span, symbol));
        }
    }
    out
}

/// What an imported name declares, from the registries the import filled.
fn imported_symbol(name: &str) -> Option<Symbol> {
    type_name_symbol(name).or_else(|| {
        with_functions(|r| r.contains_key(name)).then(|| Symbol::Function(name.to_string()))
    })
}

/// The byte just past the `import` keyword of an import declaration,
/// skipping a quoted path that might contain the word.
fn import_keyword_end(source: &str, decl: &Range<usize>) -> Option<usize> {
    let bytes = source.as_bytes();
    let end = decl.end.min(bytes.len());
    let mut i = decl.start.min(end);
    while i < end {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < end && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            _ if bytes[i..end].starts_with(b"import")
                && (i == 0 || !is_ident_byte(bytes[i - 1]))
                && bytes.get(i + 6).is_none_or(|b| !is_ident_byte(*b)) =>
            {
                return Some(i + 6);
            }
            _ => i += 1,
        }
    }
    None
}
