//! What an interpolated string's `${…}` may hold.
//!
//! Without a format, exactly what `..` takes: a `string`, an `integer`, a
//! `float`, a `boolean`, `any`, or a class that renders through
//! `OpToString`. With one, the format's letter decides, as `String.format`
//! reads it: `d` `i` `x` `X` `o` `c` take an `integer`, `f` `e` `g` a
//! number, and `s` whatever `${…}` takes.

use saule_ast::{Expr, InterpPart, Spanned, Type};

use super::{infer, is_any, is_nullable, strip_nullable, type_to_string};
use crate::TypeCheckError;
use crate::state::Scope;
use crate::to_source_span;

/// What a value's type is, as far as showing it goes.
enum Shown {
    Text,
    Integer,
    Float,
    Boolean,
    /// A class or bounded parameter: whether it has `OpToString`.
    Class(bool),
    Other,
}

fn shown(ty: &Type) -> Shown {
    if let Some((_, renders)) = crate::ops::interpolated_class(ty) {
        return Shown::Class(renders);
    }
    match ty {
        Type::Named(n) => match n.as_str() {
            "string" => Shown::Text,
            "integer" | "byte" => Shown::Integer,
            "float" => Shown::Float,
            "boolean" => Shown::Boolean,
            _ => Shown::Other,
        },
        _ => Shown::Other,
    }
}

/// The letter that ends `spec`, when `spec` is a format `String.format`
/// reads: flags, a width, a `.` and a precision, then one letter.
pub(crate) fn spec_letter(spec: &str) -> Option<char> {
    let rest = spec.trim_start_matches(['-', '+', ' ', '0', '#']);
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = match rest.strip_prefix('.') {
        Some(after) => after.trim_start_matches(|c: char| c.is_ascii_digit()),
        None => rest,
    };
    let mut chars = rest.chars();
    let letter = chars.next()?;
    (chars.next().is_none() && "dixXocfegs".contains(letter)).then_some(letter)
}

pub(super) fn check_interpolated(
    parts: &[InterpPart],
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    for part in parts {
        let InterpPart::Value { expr, spec } = part else {
            continue;
        };
        super::check_expr(expr, scope, errors);
        let letter = match spec {
            Some(spec) => match spec_letter(&spec.value) {
                Some(letter) => Some(letter),
                None => {
                    errors.push(TypeCheckError::BadFormatSpec {
                        spec: spec.value.clone(),
                        span: to_source_span(spec.span.clone()),
                    });
                    continue;
                }
            },
            None => None,
        };
        check_value(expr, spec.as_ref().map(|s| s.value.as_str()), letter, scope, errors);
    }
}

fn check_value(
    expr: &Spanned<Expr>,
    spec: Option<&str>,
    letter: Option<char>,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    let Some(ty) = infer(expr, scope) else {
        return;
    };
    let found = type_to_string(&ty);
    // As for `..`: a name the checker can see narrowed is the case it can
    // insist on; a field may have been tested where narrowing can't follow.
    if is_nullable(&ty) && matches!(expr.value, Expr::Ident(_)) {
        if !matches!(&ty, Type::Named(n) if n == "nil") {
            errors.push(TypeCheckError::NullableInterpolation {
                found,
                span: to_source_span(expr.span.clone()),
            });
        }
        return;
    }
    let base = strip_nullable(ty);
    if is_any(&base) || matches!(&base, Type::Named(n) if n == "nil") {
        return;
    }
    let shown = shown(&base);
    let span = to_source_span(expr.span.clone());
    let mismatch = |expected: &'static str, help: String| TypeCheckError::FormatTypeMismatch {
        spec: spec.unwrap_or_default().to_string(),
        expected,
        found: type_to_string(&base),
        help,
        span,
    };
    let error = match letter {
        None | Some('s') => match shown {
            Shown::Text | Shown::Integer | Shown::Float | Shown::Boolean | Shown::Class(true) => {
                None
            }
            Shown::Class(false) | Shown::Other => Some(TypeCheckError::CannotInterpolate {
                found: type_to_string(&base),
                span,
            }),
        },
        Some('d' | 'i' | 'x' | 'X' | 'o' | 'c') => match shown {
            Shown::Integer => None,
            Shown::Float => Some(mismatch(
                "an `integer`",
                "turn it into one with `as`, as in `${(x as integer):d}`, or show it as a number with `:.0f`".into(),
            )),
            _ => Some(mismatch("an `integer`", "show it as text with `:s`".into())),
        },
        Some(_) => match shown {
            Shown::Integer | Shown::Float => None,
            _ => Some(mismatch(
                "an `integer` or a `float`",
                "show it as text with `:s`".into(),
            )),
        },
    };
    errors.extend(error);
}
