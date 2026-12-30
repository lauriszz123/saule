//! Expression-level checks: nullable-receiver detection, private-member
//! access, native-call argument checking, lightweight type inference, and
//! the `?? != nil` style flow narrowing.

mod calls;
mod compat;
pub(crate) mod generics;
pub(crate) mod infer;
mod interp;
mod narrow;
mod operators;
mod pipe;
mod spread;
pub(crate) mod type_test;

pub(crate) use calls::*;
pub(crate) use compat::*;
pub(crate) use generics::*;
pub(crate) use infer::*;
pub(crate) use narrow::*;
pub(crate) use operators::*;
pub(crate) use pipe::*;
pub(crate) use spread::*;

use saule_ast::{CallArg, Expr, LambdaBody, Param, Spanned, TableEntry, Type};

use super::TypeCheckError;
use super::matches::check_match;
use super::state::{Scope, current_class, set_init_of, set_return_ty, with_classes};
use super::stmt::{check_stmt, seed_params};
use super::to_source_span;

// ──────────────────────────────────────────────────────────────────────────────
// Expression checker — walks expressions looking for `obj.member` /
// `obj.method(...)` where `obj` has a statically-known nullable type.
// ──────────────────────────────────────────────────────────────────────────────

pub(super) fn check_expr(expr: &Spanned<Expr>, scope: &Scope, errors: &mut Vec<TypeCheckError>) {
    match &expr.value {
        Expr::Member { obj, name } => {
            if expr.value.super_receiver().is_some() {
                errors.push(TypeCheckError::InvalidSuperReceiver {
                    span: to_source_span(expr.span.clone()),
                });
                return;
            }
            check_expr(obj, scope, errors);
            report_if_nullable_receiver(obj, name, scope, errors);
            report_if_private(obj, name, scope, errors);
            report_if_unknown_member(obj, name, scope, errors);
            crate::receivers::check_member(obj, name, scope, errors);
        }
        Expr::Call { args, .. } if trailing_spread(args).is_some() => {
            check_spread_call(expr, scope, errors);
        }
        Expr::Call {
            callee,
            args,
            type_args,
        } => {
            // `obj.method(args)` is parsed as Call(Member { obj, name }, args)
            // — same nullable-receiver rule applies.
            if let Expr::Member { obj, name } = &callee.value {
                if obj.value.super_receiver().is_some() {
                    let span = to_source_span(callee.span.clone());
                    if !scope.has_instance_self {
                        errors.push(TypeCheckError::InvalidSuperReceiver { span });
                    } else {
                        match receiver_method(obj, name, scope) {
                            None => errors.push(TypeCheckError::UnknownSuperMethod {
                                member: name.clone(),
                                span,
                            }),
                            Some((class, sig)) if sig.is_private => {
                                errors.push(TypeCheckError::PrivateMemberAccess {
                                    class,
                                    member: name.clone(),
                                    span,
                                });
                            }
                            _ => {}
                        }
                    }
                } else {
                    check_expr(obj, scope, errors);
                    report_if_nullable_receiver(obj, name, scope, errors);
                    report_if_private(obj, name, scope, errors);
                    report_if_unknown_member(obj, name, scope, errors);
                    crate::receivers::check_member(obj, name, scope, errors);
                    report_if_enum_variant_arity(obj, name, args, errors, expr.span.clone());
                }
            } else {
                check_expr(callee, scope, errors);
                crate::receivers::check_call(callee, scope, errors);
                report_if_user_function_arity(
                    callee,
                    args,
                    type_args.as_deref(),
                    scope,
                    errors,
                    expr.span.clone(),
                );
                report_if_function_value_call(callee, args, scope, errors, expr.span.clone());
            }
            // Each argument is walked against the type its slot expects,
            // which is what types an untyped lambda's parameters — see
            // `expected_arg_types`. Every other expression ignores the
            // expectation and checks exactly as before.
            let hint = call_hint(expr.id);
            let expected = expected_arg_types(&callee.value, args, scope, hint.as_ref());
            for (i, a) in args.iter().enumerate() {
                let want = expected.get(i).and_then(|t| t.as_ref());
                // A parameter that takes `nil` takes a missing element.
                if want.is_some_and(|t| is_nullable(t) || is_any(t)) {
                    let (CallArg::Positional(e) | CallArg::Named { value: e, .. }) = a;
                    crate::table::allow_nil(e);
                }
                check_arg_expecting(a, want, scope, errors);
            }
            // Constructor call: `ClassName(args)` dispatches to `init`.
            // Validate args against the class's `init` signature so that
            // bogus extras (`Entry(item, dueDate)` against `fn init(todo)`)
            // and unknown named params get caught at typeck time.
            if let Expr::Ident(class_name) = &callee.value
                && with_classes(|r| r.contains_key(class_name))
                && let Some(mut sig) = saule_semantic::lookup_method(class_name, "init")
            {
                // A generic class's parameters are inference variables at its
                // constructor, exactly as they are in `callee_signature`:
                // `Box(5)` has to bind `T := integer` rather than compare an
                // `integer` against a rigid `T` and reject it.
                let class_params = with_classes(|r| {
                    r.get(class_name)
                        .map(|c| c.type_params.clone())
                        .unwrap_or_default()
                });
                sig.type_params = class_params
                    .into_iter()
                    .chain(sig.type_params.iter().cloned())
                    .collect();
                check_user_method_args(
                    &format!("{class_name}.init"),
                    &sig,
                    args,
                    scope,
                    errors,
                    expr.span.clone(),
                );
            }
            // A static of the class being checked, called by its bare name:
            // `Class.method(args)` without the `Class.`, and checked as it.
            if let Expr::Ident(name) = &callee.value
                && let Some((class_name, sig)) = calls::own_static(&callee.value, scope)
            {
                check_user_method_args(
                    &format!("{class_name}.{name}"),
                    &sig,
                    args,
                    scope,
                    errors,
                    expr.span.clone(),
                );
            }
            // If the callee resolves to a known native signature, check the
            // arguments against it. Named arguments are bound to the native's
            // parameter names first, so the rest checks a positional call.
            if let Some(qname) = native_callee_name(callee, scope)
                && let Some(args) = if args.iter().any(|a| matches!(a, CallArg::Named { .. }))
                    // Only a registered native: a bare name here can just as
                    // well be a Saule class's constructor (`Panel(title: …)`),
                    // whose named arguments are bound by its declaration.
                    && crate::sigs::lookup(&qname).is_some()
                {
                    calls::bind_native_named_args(&qname, args, &expr.span, errors)
                        .map(std::borrow::Cow::Owned)
                } else {
                    Some(std::borrow::Cow::Borrowed(&args[..]))
                }
            {
                let args = &args[..];
                if let Some(selected) = calls::select_native_sig(&qname, args, scope) {
                    // An overloaded native that no form's arity accepts is
                    // reported once, against the whole set — checking the
                    // closest form as well would add a second, narrower
                    // arity error contradicting the first.
                    if let Some(arities) = selected.arity_mismatch {
                        errors.push(TypeCheckError::NativeArityOverload {
                            callee: qname,
                            expected: arities,
                            found: args.len(),
                            span: to_source_span(expr.span.clone()),
                        });
                    } else {
                        check_native_args(
                            &qname,
                            &selected.sig,
                            args,
                            scope,
                            errors,
                            expr.span.clone(),
                        );
                    }
                } else if crate::sigs::lookup_const(&qname).is_some() {
                    // `Math.huge()` — the member exists but holds a value.
                    // Say so directly; otherwise the call infers as `any`
                    // and surfaces as a baffling mismatch at the binding.
                    errors.push(TypeCheckError::CallOfConstant {
                        name: qname,
                        span: to_source_span(expr.span.clone()),
                    });
                }
            }
            // `self.super(args)` delegates to the parent's constructor.
            // The receiver-based path below can't see it: `super` is not a
            // member of the current class, so `lookup_method` walks the
            // whole chain and finds nothing. `super_init_target` resolves
            // it the way the interpreter does — nearest ancestor that
            // actually declares `init`.
            if let Expr::Member { obj, name } = &callee.value
                && name == "super"
                && matches!(obj.value, Expr::Self_)
                && let Some(class) = current_class()
                && let Some((owner, sig)) = saule_semantic::super_init_target(&class)
            {
                check_user_method_args(
                    &format!("{owner}.init"),
                    &sig,
                    args,
                    scope,
                    errors,
                    expr.span.clone(),
                );
            }
            // `obj?.method(args)`. The `Expr::Call` arm dispatches on the
            // *shape* of the callee rather than walking into it, so a safe
            // method call is the one receiver position nothing infers — and
            // an uninferred node has no `TypeTable` entry, which leaves the
            // bytecode compiler unable to resolve the method's vtable slot
            // (§21.1 0.5). Inferring it here records the type; no diagnostic
            // is produced, so `check` and `check_with_types` still agree
            // byte for byte.
            //
            // The arguments go through the same receiver lookup as a plain
            // `obj.method(args)`: a safe call used to skip it, so
            // `g?.twice("no")` passed `check` and trapped inside `twice`.
            let receiver_call = match &callee.value {
                Expr::Member { obj, name } | Expr::SafeMember { obj, name } => Some((obj, name)),
                _ => None,
            };
            if let Some((obj, name)) = receiver_call {
                if matches!(callee.value, Expr::SafeMember { .. }) {
                    let _ = infer(obj, scope);
                }
                // User-defined class methods: `Class.method(args)` (static) or
                // `instance.method(args)` (instance). The native-sig path above
                // never matches these because they aren't registered as natives.
                //
                // The receiver may be generic — `box.put(x)` on a `Box<integer>`
                // — in which case its type arguments are already substituted
                // into `sig`, so `put` is checked as taking an `integer`.
                if let Some((class_name, sig)) = receiver_method(obj, name, scope) {
                    check_user_method_args(
                        &format!("{class_name}.{name}"),
                        &sig,
                        args,
                        scope,
                        errors,
                        expr.span.clone(),
                    );
                }
            }
        }
        // `t[k]?.name`: the `?.` is there for the `nil`.
        Expr::SafeMember { obj, .. } => {
            crate::table::allow_nil(obj);
            report_nil_test_of_checked_read(obj, scope, errors);
            check_expr(obj, scope, errors)
        }
        Expr::SafeIndex { obj, index } => {
            crate::table::allow_nil(obj);
            check_expr(obj, scope, errors);
            check_expr(index, scope, errors);
        }
        Expr::Index { obj, index } => {
            check_expr(obj, scope, errors);
            check_expr(index, scope, errors);
            super::ops::check_index_receiver(obj, index, scope, errors);
            crate::receivers::check_index(obj, scope, errors);
        }
        Expr::Unary { op, rhs } => {
            // `not seen[k]` asks whether it is there.
            if *op == saule_ast::UnaryOp::Not {
                crate::table::allow_nil(rhs);
            }
            check_expr(rhs, scope, errors);
            if *op == saule_ast::UnaryOp::Len {
                crate::receivers::check_length(rhs, scope, errors);
            }
            // `-v` / `#v` on a class instance need an `OpNeg` / `OpLen`
            // overload; anything else is a runtime type error.
            super::ops::check_unary(*op, rhs, scope, errors);
        }
        Expr::Binary { op, lhs, rhs } => {
            // Where a missing element is an answer and not a failure: the
            // left of `??` and of `or`, which hand on the right when it is
            // `nil`, and either side of `==` and `!=`, which compare it.
            match op {
                saule_ast::BinOp::Coalesce => {
                    crate::table::allow_nil(lhs);
                    report_nil_test_of_checked_read(lhs, scope, errors);
                }
                saule_ast::BinOp::Or => crate::table::allow_nil(lhs),
                saule_ast::BinOp::Eq | saule_ast::BinOp::NotEq => {
                    crate::table::allow_nil(lhs);
                    crate::table::allow_nil(rhs);
                    if matches!(rhs.value, Expr::Nil) {
                        report_nil_test_of_checked_read(lhs, scope, errors);
                    } else if matches!(lhs.value, Expr::Nil) {
                        report_nil_test_of_checked_read(rhs, scope, errors);
                    }
                }
                _ => {}
            }
            check_expr(lhs, scope, errors);
            check_expr(rhs, scope, errors);
            check_binary_op(*op, lhs, rhs, scope, errors);
        }
        Expr::ForceUnwrap(inner) => {
            crate::table::allow_nil(inner);
            check_expr(inner, scope, errors)
        }
        // A call's trailing spread is checked with its call, so one met on
        // its own is anywhere else.
        Expr::Spread(inner) => {
            errors.push(TypeCheckError::MisplacedSpread {
                span: to_source_span(expr.span.clone()),
            });
            check_expr(inner, scope, errors)
        }
        // `x as T` reads two ways, and `casts::resolve` picks which — a
        // type test when the checker cannot know what `x` holds (`any`,
        // and a generic type parameter, which is exactly as unknown inside
        // the body: it stands for whatever the caller chose), a conversion
        // when it can. The two error rules are the ends of that spectrum:
        // a cast that would do nothing, and one with no reading at all.
        Expr::Is { value, ty, .. } => {
            crate::table::allow_nil(value);
            check_expr(value, scope, errors);
            type_test::check(expr, value, ty, scope, errors);
        }
        Expr::Cast { value, ty, .. } => {
            check_expr(value, scope, errors);
            // `x as function` used to be a bare callability test. The target
            // of a cast is a type like any other, so it has to name the
            // signature the value is being narrowed to.
            super::stmt::reject_non_types(ty, expr.span.clone(), errors);
            let source = infer(value, scope);
            let rule = crate::casts::resolve(source.as_ref(), ty);
            // Publish the decision before reporting on it: an erroring
            // module never runs, and recording unconditionally keeps the
            // "every cast the checker saw has a kind" invariant simple.
            crate::casts::record(expr.id, &rule);
            // A cast that tests answers `nil` for what is not there.
            if rule.kind() == saule_ast::CastKind::Checked {
                crate::table::allow_nil(value);
            }
            match rule {
                crate::casts::CastRule::Redundant => errors.push(TypeCheckError::RedundantCast {
                    found: type_to_string(source.as_ref().unwrap_or(ty)),
                    span: to_source_span(value.span.clone()),
                }),
                crate::casts::CastRule::Impossible => errors.push(TypeCheckError::ImpossibleCast {
                    from: type_to_string(source.as_ref().unwrap_or(ty)),
                    to: type_to_string(ty),
                    span: to_source_span(expr.span.clone()),
                }),
                _ => {}
            }
        }
        Expr::Table(items) => {
            for entry in items {
                match entry {
                    TableEntry::Positional(e) => check_expr(e, scope, errors),
                    TableEntry::Field { key, value } => {
                        check_expr(key, scope, errors);
                        check_expr(value, scope, errors);
                    }
                }
            }
        }
        // No target type here, so the lambda's own annotation is the only
        // contract its body has — without it a declared `-> T` on a lambda
        // that isn't being assigned anywhere would go unchecked.
        Expr::Lambda {
            params,
            body,
            return_ty,
        } => {
            check_lambda_return_ty(return_ty.as_ref(), expr.span.clone(), errors);
            check_lambda_body(params, body, return_ty.as_ref(), scope, errors)
        }
        Expr::Match { scrutinee, arms } => {
            check_match(expr, scrutinee, arms, scope, errors);
        }
        Expr::Pipe { source, stages } => {
            check_pipe(source, stages, scope, errors);
        }
        Expr::Interpolated(parts) => interp::check_interpolated(parts, scope, errors),
        _ => {}
    }
}

/// `v == nil`, `v ?? d` or `v?.x` where `v` is a local bound by
/// `local v = t[k]`: see [`TypeCheckError::NilTestOfCheckedRead`].
fn report_nil_test_of_checked_read(
    e: &Spanned<Expr>,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    if let Expr::Ident(name) = &e.value
        && scope.is_checked_read(name)
    {
        errors.push(TypeCheckError::NilTestOfCheckedRead {
            name: name.clone(),
            span: to_source_span(e.span.clone()),
        });
    }
}

/// Check a lambda's body in a scope seeded with its parameters.
///
/// `expected_ret` is the return type the lambda's body is required to
/// produce: its own `-> T` annotation when it has one, otherwise the return
/// type of whatever target it is being checked against. `None` means neither
/// exists and the body's returns are unconstrained.
/// A lambda's own `-> T` annotation is a type ascription like any other, so
/// it goes through the same rejection as a declaration's.
fn check_lambda_return_ty(
    return_ty: Option<&Type>,
    span: std::ops::Range<usize>,
    errors: &mut Vec<TypeCheckError>,
) {
    if let Some(rt) = return_ty {
        super::stmt::reject_unknown_types(rt, span.clone(), errors);
        super::stmt::reject_non_types(rt, span, errors);
    }
}

fn check_lambda_body(
    params: &[Param],
    body: &LambdaBody,
    expected_ret: Option<&Type>,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    for p in params {
        super::stmt::check_binding_type(&p.ty, p.span.clone(), errors);
    }
    let mut lscope = scope.clone();
    seed_params(&mut lscope, params);
    // A `return` inside the lambda returns from the *lambda*, so the body is
    // walked under the lambda's own return type — `None` included. Inheriting
    // the enclosing function's would check these returns against a signature
    // they have nothing to do with.
    let prev_ret = set_return_ty(expected_ret.cloned());
    // A lambda written in `init` can run after the object is built, so its
    // body is not `init`'s: a `const` field is not assignable there.
    let prev_init = set_init_of(None);
    match body {
        LambdaBody::Expr(e) => {
            check_expr(e, &lscope, errors);
            // `x => expr` — the expression *is* the return value.
            if let Some(rt) = expected_ret {
                check_assignment_compat(rt, e, &lscope, errors);
            }
        }
        LambdaBody::Block(stmts) => {
            for s in stmts.iter() {
                check_stmt(s, &mut lscope, errors);
            }
        }
    }
    set_init_of(prev_init);
    set_return_ty(prev_ret);
}

/// [`check_expr`], plus the type the expression is expected to produce.
///
/// The expectation matters for one construct: a lambda whose parameters were
/// written without types. Those parse as `any`, and the target's function
/// type is the only place their real types can come from — so
/// `local f: fn(integer) -> integer = fn(x) ... end` checks the body with
/// `x: integer` rather than `x: any`, and a misuse inside the body is caught.
/// Every other expression ignores the expectation and checks as usual.
pub(super) fn check_expr_expecting(
    expr: &Spanned<Expr>,
    expected: Option<&Type>,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    if let Expr::Lambda {
        params,
        body,
        return_ty,
    } = &expr.value
        && let Some(Type::Function {
            params: want,
            ret: want_ret,
        }) = expected
    {
        check_lambda_return_ty(return_ty.as_ref(), expr.span.clone(), errors);
        let refined: Vec<Param> = params
            .iter()
            .enumerate()
            .map(|(i, p)| match want.get(i) {
                // Only fill in what the writer left off; an explicit
                // annotation on the lambda always wins.
                Some(t) if is_any(&p.ty) => Param {
                    ty: t.clone(),
                    ..p.clone()
                },
                _ => p.clone(),
            })
            .collect();
        // A declared return type governs the body: it is the contract the
        // `return` statements have to meet, and `types_compatible` separately
        // checks it against the target. Only fall back to the target's return
        // type when the lambda omitted one.
        let expected_ret = match return_ty {
            Some(rt) => Some(rt),
            None if is_any(want_ret) => None,
            None => Some(&**want_ret),
        };
        check_lambda_body(&refined, body, expected_ret, scope, errors);
        return;
    }
    // A call checks its arguments knowing where its value goes, which is
    // what types an untyped lambda argument of a generic method — see
    // `CALL_HINT`.
    if let (Expr::Call { .. }, Some(want)) = (&expr.value, expected) {
        with_call_hint(expr, want, || check_expr(expr, scope, errors));
        return;
    }
    check_expr(expr, scope, errors);
}

pub(super) fn check_arg(arg: &CallArg, scope: &Scope, errors: &mut Vec<TypeCheckError>) {
    check_arg_expecting(arg, None, scope, errors)
}

/// [`check_arg`] carrying the type the argument's slot expects, so a
/// lambda written without parameter types is checked as the callee
/// declared it rather than as `any`.
pub(super) fn check_arg_expecting(
    arg: &CallArg,
    expected: Option<&Type>,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    match arg {
        CallArg::Positional(e) | CallArg::Named { value: e, .. } => {
            check_expr_expecting(e, expected, scope, errors)
        }
    }
}

pub(super) fn type_to_string(ty: &Type) -> String {
    match ty {
        // A call check renames the callee's type parameters apart from
        // the caller's; undo that here so a diagnostic quotes `T`, not
        // the internal `T$`.
        Type::Named(n) => unfreshen_name(n).to_string(),
        // A function under `?` needs parens: `fn() -> nil?` reads as a
        // function returning `nil?`, which is not the nullable function the
        // annotation declares — and a diagnostic has to quote a type the
        // reader can paste back into the source.
        Type::Nullable(inner) => match &**inner {
            Type::Function { .. } => format!("({})?", type_to_string(inner)),
            _ => format!("{}?", type_to_string(inner)),
        },
        Type::Table { key: None, value } => format!("table<{}>", type_to_string(value)),
        Type::Table {
            key: Some(k),
            value,
        } => format!("table<{}, {}>", type_to_string(k), type_to_string(value)),
        Type::Tuple(elems) => {
            let parts: Vec<String> = elems.iter().map(type_to_string).collect();
            format!("({})", parts.join(", "))
        }
        Type::Function { params, ret } => {
            let parts: Vec<String> = params.iter().map(type_to_string).collect();
            // `->`, not the legacy `: R` — the parser stopped accepting that
            // spelling, so quoting it handed the reader a type they could not
            // write down.
            format!("fn({}) -> {}", parts.join(", "), type_to_string(ret))
        }
        Type::Generic(g) => {
            let parts: Vec<String> = g.args.iter().map(type_to_string).collect();
            // The head is unfreshened for the same reason a bare name is:
            // a diagnostic about `Box<T>` must not quote the internal `T$`.
            format!("{}<{}>", unfreshen_name(&g.name), parts.join(", "))
        }
    }
}

pub(super) fn is_nullable(ty: &Type) -> bool {
    match ty {
        Type::Nullable(_) => true,
        Type::Named(n) => n == "nil",
        _ => false,
    }
}
