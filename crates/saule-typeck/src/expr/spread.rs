//! `f(...xs)`: a table's elements passed as the arguments of a `...`
//! parameter (#54).
//!
//! A spread fills the callee's own `...name: T` parameter and nothing else.
//! How many elements a table holds is known only when the program runs, so
//! a spread into fixed parameters could not be checked; into a `...`
//! parameter any number is right, and only the element type is asked.

use saule_ast::{CallArg, Expr, Spanned, Type};

use super::*;
use crate::TypeCheckError;
use crate::state::Scope;
use crate::to_source_span;

/// The spread a call ends with, if it ends with one.
pub(crate) fn trailing_spread(args: &[CallArg]) -> Option<&Spanned<Expr>> {
    match args.last() {
        Some(CallArg::Positional(Spanned {
            value: Expr::Spread(inner),
            ..
        })) => Some(inner),
        _ => None,
    }
}

/// Check a call whose last argument is `...xs`.
///
/// The call is checked as if the spread were not there, which reports a
/// fixed parameter left unfilled, and then the spread on its own: the
/// callee has to take a `...`, and `xs` has to be a list of what it takes.
pub(crate) fn check_spread_call(
    call: &Spanned<Expr>,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    let Expr::Call {
        callee,
        args,
        type_args,
    } = &call.value
    else {
        return;
    };
    let Some(spread) = args.last() else {
        return;
    };
    let CallArg::Positional(spread) = spread else {
        return;
    };
    let Expr::Spread(list) = &spread.value else {
        return;
    };
    let rest = &args[..args.len() - 1];

    // Only positional arguments beside it: a named one or a trailing block
    // fills a slot by name, and which of them the elements would land
    // before is anybody's guess.
    if rest.iter().any(|a| matches!(a, CallArg::Named { .. })) {
        errors.push(TypeCheckError::MisplacedSpread {
            span: to_source_span(spread.span.clone()),
        });
    }

    let slot = variadic_slot(&callee.value, scope);
    // A callee with no `...` is the one thing wrong: checked as if the
    // spread were not there, it would also be short of arguments, which is
    // the same mistake said a second time.
    if let Some(None) = slot {
        errors.push(TypeCheckError::SpreadWithoutVariadic {
            callee: callee_text(&callee.value),
            span: to_source_span(spread.span.clone()),
        });
        check_expr(callee, scope, errors);
        for a in rest {
            let (CallArg::Positional(e) | CallArg::Named { value: e, .. }) = a;
            check_expr(e, scope, errors);
        }
        check_expr(list, scope, errors);
        return;
    }

    let without = Spanned {
        value: Expr::Call {
            callee: callee.clone(),
            args: rest.to_vec(),
            type_args: type_args.clone(),
        },
        span: call.span.clone(),
        id: call.id,
    };
    check_expr(&without, scope, errors);
    check_expr(list, scope, errors);

    let Some(Some(slot)) = slot else {
        return;
    };
    let Some(found) = infer(list, scope) else {
        return;
    };
    let elem_found = match &found {
        Type::Table { key: None, value } => Some(value.as_ref()),
        Type::Table {
            key: Some(k),
            value,
        } if matches!(k.as_ref(), Type::Named(n) if n == "integer") => Some(value.as_ref()),
        _ => None,
    };
    let any = |t: &Type| matches!(t, Type::Named(n) if n == "any");
    let fits = match elem_found {
        Some(elem) => {
            any(&slot.elem)
                || (!is_nullable(elem) || is_nullable(&slot.elem))
                    && compatible_under_sig_params(&slot.elem, elem, &slot.type_params)
        }
        None => false,
    };
    if !fits {
        errors.push(TypeCheckError::SpreadTypeMismatch {
            param: slot.name,
            elem: type_to_string(&slot.elem),
            found: type_to_string(&found),
            span: to_source_span(list.span.clone()),
        });
    }
}

/// How the callee reads in a message: `log`, `Logger.warn`, `self.add`.
fn callee_text(callee: &Expr) -> String {
    match callee {
        Expr::Ident(name) => name.clone(),
        Expr::Self_ => "self".into(),
        Expr::Member { obj, name } => format!("{}.{name}", callee_text(&obj.value)),
        _ => "this function".into(),
    }
}
