//! Lightweight type inference.
//!
//! Returns `Some(ty)` only when we can prove the type. Anything we can't
//! see through (calls, member reads on unknown classes, indexing) returns
//! `None`, and callers treat that as "don't know, don't complain".

use saule_ast::{BinOp, CallArg, Expr, LambdaBody, Spanned, TableEntry, Type, UnaryOp};

use crate::funcs;
use crate::state::{Scope, current_class, with_classes, with_enums};

use super::*;

/// Infer `expr`'s type, recording the answer in the type table when one is
/// being collected (see [`crate::table`]).
///
/// The recording lives in this wrapper rather than in the body so it happens
/// once per node no matter which of the ~25 arms produced the answer, and so
/// it cannot be forgotten when a new arm is added.
pub(crate) fn infer(expr: &Spanned<Expr>, scope: &Scope) -> Option<Type> {
    let ty = infer_uncollected(expr, scope);
    if let Some(t) = &ty {
        // One thread-local access, and the `Type` is cloned only if a table
        // is actually being collected — `check` runs on every language-server
        // keystroke and must not pay for a table nobody asked for.
        crate::table::record(expr.id, t);
    }
    ty
}

fn infer_uncollected(expr: &Spanned<Expr>, scope: &Scope) -> Option<Type> {
    match &expr.value {
        // A recovery hole: the text that would have given this expression a
        // type didn't parse. "Don't know" is already this function's answer
        // for anything it can't see through, and it keeps the hole from
        // provoking a second diagnostic on top of the parse error.
        Expr::Error => None,
        // It stands for its elements, so where a call's generics are bound
        // from its arguments, `...xs` binds the `...` parameter's `T` as one
        // element would.
        Expr::Spread(inner) => match infer(inner, scope)? {
            Type::Table { value, .. } => Some(*value),
            _ => None,
        },
        Expr::Nil => Some(Type::Named("nil".into())),
        Expr::Int(_) => Some(Type::Named("integer".into())),
        Expr::Float(_) => Some(Type::Named("float".into())),
        Expr::Bool(_) => Some(Type::Named("boolean".into())),
        Expr::Str(_) | Expr::Interpolated(_) => Some(Type::Named("string".into())),
        // A module variable (`export name: T = ...`) is visible file-wide
        // but lives in no lexical scope, so it is consulted only after the
        // scope misses — a local of the same name shadows it.
        // A static field is reachable by its bare name from any method of its
        // class, closures inside those methods included, so a name nothing
        // closer declares is tried there before looking up a top-level function.
        Expr::Ident(n) => scope
            .lookup(n)
            .cloned()
            .or_else(|| bare_static_field(n, scope))
            .or_else(|| crate::vars::lookup(n))
            .or_else(|| {
                let info = funcs::lookup(n)?;
                // A plain function type cannot express generic or variadic parameters.
                if !info.type_params.is_empty() || info.variadic {
                    return None;
                }
                Some(Type::Function {
                    params: info.params.into_iter().map(|p| p.ty).collect(),
                    ret: Box::new(info.return_ty?),
                })
            }),
        // In a class, the class. In an enum's method there is no current
        // class, and `self` is what the method's scope bound it to: the enum.
        Expr::Self_ => current_class()
            .map(Type::Named)
            .or_else(|| scope.lookup("self").cloned()),
        // `x as T` produces `T?` whenever the cast can fail — a type test
        // that finds the wrong type, or a parse that finds no number —
        // which is what keeps the escape from `any` sound: the caller has
        // to deal with the failure via `??`, `!`, or a nil test. A
        // conversion that cannot fail (`10f as integer`) produces a plain
        // `T`, so it can be assigned straight to a non-nullable slot.
        Expr::Cast { value, ty, .. } => {
            let source = infer(value, scope);
            Some(crate::casts::resolve(source.as_ref(), ty).result(ty))
        }
        // `v is T` answers yes or no, whatever `v` and `T` are.
        Expr::Is { .. } => Some(Type::Named("boolean".into())),
        // `obj.field` — when `obj` resolves to a known class, return the
        // declared type of that field (walks parents). Methods aren't fields,
        // so this only fires for stored slots declared with `local x: T`.
        Expr::Member { obj, name } => {
            // `Direction.North` — a variant of a known enum has that enum's
            // type. Checked before the general member path because the
            // receiver here is a type name, not a value.
            //
            // A binding of the same name shadows it: `local FsKind = {…}`
            // makes `FsKind.File` an ordinary member read off that table,
            // and answering from the prelude's enum instead would type the
            // program as something it does not run as.
            if let Expr::Ident(enum_name) = &obj.value
                && scope.lookup(enum_name).is_none()
                && with_enums(|reg| {
                    reg.get(enum_name)
                        .is_some_and(|e| e.variants.contains_key(name))
                })
            {
                return Some(Type::Named(enum_name.clone()));
            }
            // `Math.pi`, `Os.sep`, `Io.stdout` — a stdlib member holding a
            // value rather than a callable. Checked before the general
            // path because the receiver is a module name, which has no
            // inferable type of its own: falling through would return
            // `None` and every annotated use would be `UndeterminedType`.
            if let Expr::Ident(module) = &obj.value
                && let Some(t) = crate::sigs::lookup_const(&format!("{module}.{name}"))
            {
                return Some(t);
            }
            // `Cursors.requested` — a static member read off the class
            // itself. Like the module case above, the receiver is a *name*
            // and not a value, so `infer` on it answers `None` and the whole
            // access would come back "type unknown". `Class.method(...)`
            // already resolves this way in the `Call` arm; a static *field*
            // read needs the same. A local of the same name wins, which is
            // why the scope is consulted first.
            if let Expr::Ident(class_name) = &obj.value
                && scope.lookup(class_name).is_none()
                && with_classes(|r| r.contains_key(class_name))
            {
                if let Some(t) = saule_semantic::lookup_field_type(class_name, name) {
                    return Some(t);
                }
                if let Some(sig) = saule_semantic::lookup_method(class_name, name) {
                    return Some(Type::Function {
                        params: sig.params.iter().map(|p| p.ty.clone()).collect(),
                        ret: Box::new(sig.return_ty.clone().unwrap_or(Type::Named("any".into()))),
                    });
                }
            }
            let ty = infer(obj, scope)?;
            let stripped = strip_nullable(ty);
            // `t.foo` on a table is Lua map sugar for `t["foo"]`. The value
            // type of a bare `table` is genuinely unknown, so it is `any` —
            // the checker's explicit "could be anything" — rather than an
            // absence of information that would silently skip checks.
            if let Type::Table { value, .. } = &stripped {
                return Some((**value).clone());
            }
            let Some((class_name, type_args)) = named_head(&stripped) else {
                return Some(Type::Named("any".into()));
            };
            // `<T: Named>` — a bounded type parameter has exactly the members
            // its bound declares, so the lookup continues against the bound.
            // Without this a `T` resolves to nothing and the whole access
            // answers "type unknown", which is how an unchecked `x.name()`
            // used to reach the runtime.
            let (class_name, type_args) = crate::state::through_bound(class_name, type_args);
            // A member of an `any` is itself `any` — the chain stays
            // explicitly unknown instead of collapsing to "no information".
            //
            // A bare `table` annotation (no element types, e.g. a scratch
            // slot declared `data: table`) lands here as a plain name
            // rather than as `Type::Table`, so it needs the same answer as
            // the branch above: reading a member off it is `any`, not the
            // absence of a type.
            if is_any(&Type::Named(class_name.clone())) || class_name == "table" {
                return Some(Type::Named("any".into()));
            }
            if let Some(sig) = saule_semantic::lookup_interface_method(&class_name, name) {
                // An interface bound (or an interface-typed receiver): its
                // methods live in their own registry, not the class one.
                let sig = substitute_receiver_args(&sig, &class_name, &type_args);
                return Some(Type::Function {
                    params: sig.params.iter().map(|p| p.ty.clone()).collect(),
                    ret: Box::new(sig.return_ty.clone().unwrap_or(Type::Named("any".into()))),
                });
            }
            if let Some(t) = saule_semantic::lookup_field_type(&class_name, name) {
                // A field declared `T` on `class Box<T>` is an `integer` when
                // read off a `Box<integer>` — the same substitution methods
                // get, applied to the one declared type a field has.
                return Some(substitute_class_args(&t, &class_name, &type_args));
            }
            // Not a field — fall back to method-as-value: a bare `obj.method`
            // reference (no parens) yields a function value. We surface this
            // so downstream checks (e.g. `match` against a method ref) can
            // detect a missing call.
            let sig = saule_semantic::lookup_method(&class_name, name)?;
            let sig = substitute_receiver_args(&sig, &class_name, &type_args);
            Some(Type::Function {
                params: sig.params.iter().map(|p| p.ty.clone()).collect(),
                ret: Box::new(sig.return_ty.clone().unwrap_or(Type::Named("any".into()))),
            })
        }
        // `obj?.field` — the same lookup as `obj.field`, wrapped in
        // `Nullable` because the whole chain yields `nil` when the
        // receiver is `nil`.
        //
        // This used to answer a flat `any?` regardless of the receiver.
        // That was invisible while an `any` value could flow into any
        // slot; now that it can't, `b?.label` has to report the field's
        // real type or every safe-chain would demand a cast.
        Expr::SafeMember { obj, name } => {
            let inner = infer(
                &Spanned::new(
                    Expr::Member {
                        obj: obj.clone(),
                        name: name.clone(),
                    },
                    expr.span.clone(),
                ),
                scope,
            )
            .unwrap_or_else(|| Type::Named("any".into()));
            Some(Type::Nullable(Box::new(strip_nullable(inner))))
        }
        // `t?[k]` — the same lookup as `t[k]`, made nullable, because the
        // whole expression is `nil` when the receiver is. Mirrors
        // `SafeMember` above, for the same reason.
        Expr::SafeIndex { obj, index } => {
            let inner = infer(
                &Spanned::new(
                    Expr::Index {
                        obj: obj.clone(),
                        index: index.clone(),
                    },
                    expr.span.clone(),
                ),
                scope,
            )
            .unwrap_or_else(|| Type::Named("any".into()));
            Some(Type::Nullable(Box::new(strip_nullable(inner))))
        }
        // `t[k]` — return the declared element type as-is. If the table
        // was declared `table<V?>` the result is nullable and member
        // access on it will trip the nullable-receiver check; if it was
        // declared `table<V>` we trust the declaration and yield `V`.
        Expr::Index { obj, index: _ } => {
            let ty = infer(obj, scope)?;
            match strip_nullable(ty) {
                Type::Table { value, .. } => Some(*value),
                // A class indexes through `OpIndex`, whose own `index`
                // method names the element type — the same way every other
                // contract reads its result off the implementing class.
                other => crate::ops::index_result(&other)
                    // Indexing a string or an `any` yields something the
                    // declaration cannot pin down. `any` says that explicitly.
                    .or_else(|| Some(Type::Named("any".into()))),
            }
        }
        Expr::ForceUnwrap(inner) => match infer(inner, scope)? {
            Type::Nullable(t) => Some(*t),
            other => Some(other),
        },
        // A table literal infers to a typed `table<…>` so a bare `table`
        // annotation can be refined (`local xs: table = {"a"}` → `table<string>`)
        // and a literal passed straight to a native is checked element-wise.
        Expr::Table(items) => Some(infer_table_literal(items, scope)),
        Expr::Binary { op, lhs, rhs } => match op {
            BinOp::Coalesce => {
                // `lhs ?? rhs`: result is non-nullable iff `rhs` is non-nullable.
                match (infer(lhs, scope), infer(rhs, scope)) {
                    (Some(lt), Some(rt)) => {
                        let base = strip_nullable(lt);
                        if is_nullable(&rt) {
                            Some(Type::Nullable(Box::new(base)))
                        } else {
                            Some(base)
                        }
                    }
                    // One side unknown: the coalesce still produces whatever
                    // the other side says, which is better than knowing
                    // nothing about the whole expression.
                    (Some(lt), None) => Some(strip_nullable(lt)),
                    (None, Some(rt)) => Some(rt),
                    (None, None) => Some(Type::Named("any".into())),
                }
            }
            BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                Some(Type::Named("boolean".into()))
            }
            // Lua semantics: `and`/`or` evaluate to one of their operands,
            // not to a boolean. Same base on both sides is that base;
            // anything else is genuinely a union, reported as `any`.
            BinOp::And | BinOp::Or => match (infer(lhs, scope), infer(rhs, scope)) {
                (Some(lt), Some(rt)) => {
                    let (lb, rb) = (strip_nullable(lt), strip_nullable(rt));
                    if lb == rb {
                        Some(lb)
                    } else {
                        Some(Type::Named("any".into()))
                    }
                }
                _ => Some(Type::Named("any".into())),
            },
            // `..` yields whatever an `OpConcat` overload returns, and a
            // plain `string` otherwise.
            BinOp::Concat => crate::ops::infer_binary(*op, lhs, scope)
                .or_else(|| Some(Type::Named("string".into()))),
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow => {
                let lhs_ty = infer(lhs, scope);
                crate::ops::infer_binary_given(*op, lhs_ty.as_ref())
                    .or(lhs_ty)
                    .or_else(|| infer(rhs, scope))
                    .map(widen_byte)
            }
            // Bitwise operands are integers and so is the result — no need
            // to consult either side, unlike arithmetic where the operand
            // kind (`integer` vs `float`) is what the result follows.
            BinOp::BAnd | BinOp::BOr | BinOp::BXor | BinOp::Shl | BinOp::Shr => {
                crate::ops::infer_binary(*op, lhs, scope)
                    .or_else(|| Some(Type::Named("integer".into())))
            }
        },
        // `Foo(args)` where `Foo` is a known class → produces a `Foo`.
        // Otherwise, look up the qualified callee name in:
        //   1. the local class registry as a user-defined method
        //      (`Foo.bar(...)` → return type of `Foo.bar`); or
        //   2. the native signature table (`String.byte`, `Math.tointeger`,
        //      `assert`).
        Expr::Call {
            callee,
            args,
            type_args,
        } => {
            // `obj?.method(args)` — every rule below dispatches on a plain
            // `Member` callee, so a safe call used to match none of them and
            // inferred as "no type at all", which then defaulted the binding
            // it initialised to `any`. Re-infer it as the plain call and put
            // the chain's own nullability back: the result is `nil` whenever
            // the receiver is, whatever the method returns. Mirrors the
            // `SafeMember` arm above, which does the same for field reads.
            if let Expr::SafeMember { obj, name } = &callee.value {
                let plain = Spanned::new(
                    Expr::Call {
                        callee: Box::new(Spanned::new(
                            Expr::Member {
                                obj: obj.clone(),
                                name: name.clone(),
                            },
                            callee.span.clone(),
                        )),
                        args: args.clone(),
                        type_args: type_args.clone(),
                    },
                    expr.span.clone(),
                );
                return Some(safe_call_result(infer(&plain, scope)?));
            }
            if let Expr::Ident(n) = &callee.value
                && with_classes(|reg| reg.contains_key(n))
            {
                return Some(class_instance_type(n, args, scope));
            }
            // `Mock.of(Weather)` in a test is a `Weather`: the compiler writes
            // a subclass of it for the mock, or a class implementing it for
            // an interface (`saule_vm::mock`).
            if let Expr::Member { obj, name } = &callee.value
                && name == "of"
                && matches!(&obj.value, Expr::Ident(m) if m == "Mock" && !declares(m, scope))
                && let [CallArg::Positional(class)] = args.as_slice()
                && let Expr::Ident(class) = &class.value
                && (with_classes(|reg| reg.get(class).is_some_and(|c| c.type_params.is_empty()))
                    || (saule_semantic::is_interface(class)
                        && saule_semantic::interface_type_params(class).is_empty()))
            {
                return Some(Type::Named(class.clone()));
            }
            // `Result.Ok(5)` — constructing a payload variant. Checked
            // before the `Class.method` path because an enum is not in the
            // class registry, so nothing below would answer for it.
            if let Expr::Member { obj, name } = &callee.value
                && let Expr::Ident(enum_name) = &obj.value
                && scope.lookup(enum_name).is_none()
                && with_enums(|reg| {
                    reg.get(enum_name)
                        .is_some_and(|e| e.variants.contains_key(name))
                })
            {
                return Some(enum_variant_type(enum_name, name, args, scope));
            }
            // `Display.connect(name)` / `Display.publish(name, service)` on
            // an `extern interface` — statics it has without declaring them.
            if let Expr::Member { obj, name } = &callee.value
                && let Expr::Ident(iface) = &obj.value
                && scope.lookup(iface).is_none()
                && let Some(sig) = crate::extern_iface::extern_static(iface, name)
            {
                return semantic_method_return(&sig, args, scope);
            }
            if let Expr::Member { obj, name } = &callee.value
                && obj.value.super_receiver().is_some()
            {
                let (_, sig) = receiver_method(obj, name, scope)?;
                return semantic_method_return(&sig, args, scope);
            }
            // `Class.method(args)` — receiver is the class itself.
            if let Expr::Member { obj, name } = &callee.value
                && let Expr::Ident(class_name) = &obj.value
                && let Some(sig) = saule_semantic::lookup_method(class_name, name)
            {
                return semantic_method_return(&sig, args, scope);
            }
            // `instance.method(args)` — receiver inferred to a class, or
            // to an **interface**. The interface arm was missing entirely,
            // so `local a: integer = s.half()` on an interface-typed `s`
            // was `cannot determine the type of this expression` even for a
            // single-valued method: the registry held only what each
            // interface extends, never its signatures.
            if let Expr::Member { obj, name } = &callee.value
                && let Some(ty) = infer(obj, scope)
                && let Some((type_name, type_args)) = named_head(&strip_nullable(ty))
                // A bounded `T` resolves through its bound here too, so a
                // call on one has the bound's declared return type.
                && let (type_name, type_args) = crate::state::through_bound(type_name, type_args)
                && let Some(sig) = saule_semantic::lookup_method(&type_name, name)
                    .or_else(|| saule_semantic::lookup_interface_method(&type_name, name))
            {
                // Substitute the *receiver's* type arguments before the
                // method's own generics are considered. On a `Box<integer>`,
                // `fn get() -> T` returns `integer`; without this the caller
                // gets the declaration's bare `T`, which names nothing it
                // can use.
                let sig = substitute_receiver_args(&sig, &type_name, &type_args);
                return semantic_method_return(&sig, args, scope);
            }
            // `obj.callback(args)` — a *field* holding a function, called.
            // Not a method, so neither arm above answers; the field read
            // itself (the `Member` arm) knows the field's type, receiver
            // type arguments substituted, and the call returns that
            // function's declared return. It used to be "no type at all",
            // so `local t: Thing = self.make()` was refused as unknowable
            // while `local f = self.make; f()` was fine.
            if let Expr::Member { .. } = &callee.value
                && let Some(field_ty) = infer(callee, scope)
                && let Type::Function { ret, .. } = strip_nullable(field_ty)
            {
                return Some(*ret);
            }
            // `x.method(args)` on an `any` receiver is `any`, as `x.field`
            // already is (see the `Member` arm). The call is dispatched by
            // name at run time and nothing is known about what it returns,
            // so the result stays *explicitly* unknown. Without this it was
            // "no type at all", and the result of a dynamic call could not
            // be bound, passed or returned anywhere a type is checked — not
            // even into a slot declared `any`.
            if let Expr::Member { obj, .. } = &callee.value
                && infer(obj, scope).is_some_and(|ty| is_any(&ty))
            {
                return Some(Type::Named("any".into()));
            }
            if let Some(qname) = native_callee_name(callee, scope)
                // The *selected* form, not merely the first: `Math.random()`
                // is a float where `Math.random(1, 6)` is an integer, and
                // the call's own arguments are what choose between them.
                && let Some(sig) = calls::select_native_sig(&qname, args, scope).map(|s| s.sig)
            {
                // Generic native: bind type params from the actual args, then
                // substitute the return list. Falls back to the raw returns
                // for non-generic sigs.
                let returns = if sig.type_params.is_empty() {
                    sig.returns
                } else {
                    let mut subst: std::collections::HashMap<String, Type> =
                        std::collections::HashMap::new();
                    let positional: Vec<&Spanned<Expr>> = args
                        .iter()
                        .filter_map(|a| match a {
                            CallArg::Positional(e) => Some(e),
                            CallArg::Named { .. } => None,
                        })
                        .collect();
                    let mut actuals = Vec::with_capacity(positional.len());
                    for (expected, arg_expr) in sig.params.iter().zip(positional) {
                        // Substituting first is what makes the callback slot
                        // useful: after argument 0 has bound `V`, the slot
                        // `fn(V) -> U` reads as `fn(User) -> U`, which is
                        // enough to type the lambda's parameter and infer its
                        // body — and that body is the only place `U` can come
                        // from. Left-to-right order is therefore load-bearing,
                        // and it is why the receiver comes first in every
                        // `Iter.*` signature.
                        let slot = substitute(expected, &subst, &sig.type_params);
                        let found = infer_lambda_expecting(arg_expr, &slot, scope)
                            .or_else(|| infer(arg_expr, scope));
                        if let Some(found_ty) = found {
                            unify(expected, &found_ty, &sig.type_params, &mut subst);
                            actuals.push((expected, found_ty));
                        }
                    }
                    // Let concrete arguments bind first, then resolve any
                    // remaining parameters supplied by dynamic arguments.
                    for (expected, found) in actuals {
                        unify_any_fallback(expected, &found, &sig.type_params, &mut subst);
                    }
                    // A parameter no argument bound, inside a generic result
                    // (`expect(x)` whose `x` has no known type gives an
                    // `Expectation<T>`), is unknown: `any`, not the bare name
                    // `T`, which nothing could ever be passed as.
                    let mut open = subst.clone();
                    for p in &sig.type_params {
                        open.entry(p.clone())
                            .or_insert_with(|| Type::Named("any".into()));
                    }
                    sig.returns
                        .iter()
                        .map(|t| match t {
                            Type::Generic(_) => substitute(t, &open, &sig.type_params),
                            _ => substitute(t, &subst, &sig.type_params),
                        })
                        .collect()
                };
                return first_or_tuple(returns);
            }
            // A native whose name is known but whose signature is
            // deliberately unregistered — `Math.abs` and friends, whose
            // return kind follows their input. That is `any`, not "no
            // information": the distinction matters because an unknown
            // type now fails the check rather than skipping it.
            if let Expr::Member { obj, name } = &callee.value
                && let Expr::Ident(module) = &obj.value
                && crate::sigs::has_member(module, name)
            {
                return Some(Type::Named("any".into()));
            }
            // A sibling `static fn` called by its bare name, which is nearer
            // than a top-level `fn` of that name; or a static field holding
            // a function.
            if let Expr::Ident(name) = &callee.value {
                if let Some((_, sig)) = bare_static_method(name, scope) {
                    return semantic_method_return(&sig, args, scope);
                }
                if let Some(ty) = bare_static_field(name, scope) {
                    return match strip_nullable(ty) {
                        Type::Function { ret, .. } => Some(*ret),
                        ty if is_any(&ty) => Some(ty),
                        _ => None,
                    };
                }
            }
            // A call through a value of function type — `f(x)` where `f`
            // is a parameter or local declared `fn(A) -> R`. Its result is
            // the declared return type; without this the call inferred as
            // `None` and everything downstream of it went unchecked.
            if let Expr::Ident(name) = &callee.value
                && funcs::lookup(name).is_none()
                && let Some(ty) = scope.lookup(name)
                && let Type::Function { ret, .. } = strip_nullable(ty.clone())
            {
                return Some(*ret);
            }
            // A call to a top-level user `fn`. Checked last so every rule
            // above keeps priority — in particular a prelude native of the
            // same name still resolves the way it always has.
            //
            // Without this arm the call inferred as `None`, and because
            // `check_assignment_compat` treats `None` as "nothing to check",
            // `local s: string = returns_an_integer()` was accepted silently.
            if let Expr::Ident(name) = &callee.value
                && let Some(info) = crate::funcs::lookup(name)
            {
                let ret = info.return_ty.as_ref()?;
                if info.type_params.is_empty() {
                    return Some(ret.clone());
                }
                // Generic `fn id<T>(x: T) -> T`: an explicit `<T>` at the
                // call site pins the parameters outright, and anything it
                // leaves unset is bound from the actual argument types, as
                // the native path above does.
                let mut subst: std::collections::HashMap<String, Type> =
                    std::collections::HashMap::new();
                // A wrong-length list is ignored rather than reported: `infer`
                // runs many times over the same node, and `check_expr` already
                // raises exactly one `TypeArgArity` for it.
                if let Some(ta) = type_args
                    && ta.types.len() == info.type_params.len()
                {
                    for (param, ty) in info.type_params.iter().zip(ta.types.iter()) {
                        subst.insert(param.clone(), ty.clone());
                    }
                }
                let positional: Vec<&Spanned<Expr>> = args
                    .iter()
                    .filter_map(|a| match a {
                        CallArg::Positional(e) => Some(e),
                        CallArg::Named { .. } => None,
                    })
                    .collect();
                for (i, param) in info.params.iter().enumerate() {
                    let Some(arg_expr) = positional.get(i) else {
                        break;
                    };
                    if let Some(found_ty) = infer(arg_expr, scope) {
                        unify(&param.ty, &found_ty, &info.type_params, &mut subst);
                    }
                }
                let substituted = substitute(ret, &subst, &info.type_params);
                // An unbound type param (nothing in the args pinned it down)
                // stays unknown rather than leaking `T` as a concrete name.
                if mentions_unbound_param(&substituted, &info.type_params) {
                    return None;
                }
                return Some(substituted);
            }
            None
        }
        // A `match` expression has the type of its unified arm bodies.
        // We collect every arm's inferred type and:
        //   * if any arm yields nil / Nullable → the result is `Nullable(base)`;
        //   * if arm bases agree → that base (wrapped if nullable seen);
        //   * if arm bases disagree → `any`;
        //   * if no arm could be inferred → `None` (give up conservatively).
        // A bare `nil` arm contributes nullability but no base: the common
        // `case _ then nil` fallback must not make the arms "disagree" and
        // widen an otherwise uniform `string` result to `any`.
        // Block-bodied arms aren't inferable today; they're skipped, but
        // their presence still widens the result to `any` rather than
        // silently dropping a possibly-different branch. One that ends in
        // `throw` has no value to drop, and leaves the result alone.
        Expr::Match { arms, .. } => {
            let mut any_nullable = false;
            let mut bases: Vec<Type> = Vec::new();
            let mut had_block = false;
            for a in arms {
                match &a.body {
                    saule_ast::MatchBody::Expr(e) => {
                        let Some(t) = infer(e, scope) else { continue };
                        if matches!(&t, Type::Named(n) if n == "nil") {
                            // A bare `nil` arm only tells us the result is
                            // nullable — it carries no base of its own, so it
                            // must not count as a disagreeing shape.
                            any_nullable = true;
                            continue;
                        }
                        if is_nullable(&t) {
                            any_nullable = true;
                        }
                        bases.push(strip_nullable(t));
                    }
                    // An arm that ends by throwing gives the match no
                    // value, so the other arms alone decide its type (#141).
                    saule_ast::MatchBody::Block(stmts) => {
                        if !matches!(
                            stmts.last().map(|s| &s.value),
                            Some(saule_ast::Stmt::Throw(_))
                        ) {
                            had_block = true;
                        }
                    }
                }
            }
            if bases.is_empty() {
                return None;
            }
            let first = bases[0].clone();
            let same = bases.iter().all(|t| matches_base(t, &first));
            let base = if same && !had_block {
                first
            } else {
                Type::Named("any".into())
            };
            Some(if any_nullable {
                Type::Nullable(Box::new(base))
            } else {
                base
            })
        }
        // `when(x):a():b():c()` has the return type of the last stage's
        // declared function — instantiated against the value that reaches
        // it, so a generic chain answers `table<integer>` rather than the
        // last stage's own parameter name.
        Expr::Pipe { source, stages } => infer_pipe(source, stages, scope),
        // `-x` keeps the operand's numeric type, `#x` is always an integer
        // count, `~x` is always an integer bit pattern, `not x` is always a
        // boolean — unless the operand is a class overloading `OpNeg` /
        // `OpLen` / `OpBNot`, which names its own result.
        Expr::Unary { op, rhs } => {
            let rhs_ty = infer(rhs, scope);
            crate::ops::infer_unary_given(*op, rhs_ty.as_ref()).or_else(|| match op {
                UnaryOp::Neg => rhs_ty.map(strip_nullable).map(widen_byte),
                UnaryOp::Len | UnaryOp::BNot => Some(Type::Named("integer".into())),
                UnaryOp::Not => Some(Type::Named("boolean".into())),
            })
        }
        // A lambda is a function value. Parameters carry their declared
        // types (`any` when the writer left them off); the return type comes
        // from the annotation when present, and from the body otherwise.
        Expr::Lambda {
            params,
            return_ty,
            body,
        } => {
            let ret = return_ty.clone().or_else(|| match body {
                // In a scope seeded with the lambda's own *annotated*
                // parameters. The body can mention them, and inferring it in
                // the enclosing scope left them unknown — so a generic call
                // whose type argument comes from a parameter had nothing to
                // resolve against and handed back the type variable itself.
                // `(x: float) => Math.abs(x)` inferred `fn(float) -> N`,
                // which then failed against every `fn(float) -> float` slot
                // it was written into, naming a type the author never wrote.
                //
                // An *unannotated* parameter is deliberately left unbound.
                // It parses as `any`, and binding it to `any` is worse than
                // leaving it unknown: the fallbacks that infer a body from
                // its other operands stop firing, and a pipeline stage that
                // binds `U` from `x => x * 2` loses the trail entirely. The
                // real type of such a parameter comes from the slot being
                // filled, which is [`infer_lambda_expecting`]'s job — it
                // refines them first and then seeds all of them.
                LambdaBody::Expr(e) => {
                    let annotated: Vec<saule_ast::Param> = params
                        .iter()
                        .filter(|p| !crate::expr::is_any(&p.ty))
                        .cloned()
                        .collect();

                    if annotated.is_empty() {
                        infer(e, scope)
                    } else {
                        let mut lscope = scope.clone();
                        crate::stmt::seed_params(&mut lscope, &annotated);
                        infer(e, &lscope)
                    }
                }
                LambdaBody::Block(_) => None,
            });
            Some(Type::Function {
                params: params.iter().map(|p| p.ty.clone()).collect(),
                ret: Box::new(ret.unwrap_or(Type::Named("any".into()))),
            })
        }
    }
}

/// Split a type into the name it heads and the arguments it applies, so one
/// code path serves `Player` and `Box<integer>` alike.
///
/// `None` for anything that heads no name — a table, a tuple, a function.
/// The class `obj.name(…)` dispatches to, and that method's signature with
/// the receiver's own type arguments already substituted in.
///
/// One answer for every place that needs it — checking the arguments,
/// typing an untyped lambda argument, reporting an unknown member — because
/// they used to each resolve the receiver themselves, and each only knew a
/// plain `Named` receiver. A **generic** one, `Box<integer>` or
/// `Coroutine<integer>`, matched none of them: its method calls had no
/// argument checking at all, and `box.put("x")` on a `Box<integer>` was
/// accepted.
///
/// * `Class.method` — a static call on the class itself, no type arguments;
/// * `self.method` — the class being checked, whose parameters are rigid;
/// * anything else — the receiver's inferred type, through a bound if it
///   is a type parameter.
pub(crate) fn receiver_method(
    obj: &Spanned<Expr>,
    name: &str,
    scope: &Scope,
) -> Option<(String, saule_semantic::MethodSig)> {
    if obj.value.super_receiver().is_some() {
        if !scope.has_instance_self {
            return None;
        }
        return saule_semantic::super_method_target(&current_class()?, name);
    }
    if let Expr::Ident(iface) = &obj.value
        && scope.lookup(iface).is_none()
        && let Some(sig) = crate::extern_iface::extern_static(iface, name)
    {
        return Some((iface.clone(), sig));
    }
    let (class, type_args) = match &obj.value {
        Expr::Ident(n) if with_classes(|r| r.contains_key(n)) => (n.clone(), Vec::new()),
        Expr::Self_ if current_class().is_some() => (current_class()?, Vec::new()),
        _ => {
            let ty = infer(obj, scope)?;
            let (n, args) = named_head(&strip_nullable(ty))?;
            crate::state::through_bound(n, args)
        }
    };
    let sig = saule_semantic::lookup_method(&class, name)?;
    let sig = substitute_receiver_args(&sig, &class, &type_args);
    Some((class, sig))
}

pub(crate) fn named_head(ty: &Type) -> Option<(String, Vec<Type>)> {
    match ty {
        Type::Named(n) => Some((n.clone(), Vec::new())),
        Type::Generic(g) => Some((g.name.clone(), g.args.clone())),
        _ => None,
    }
}

/// Substitute a receiver's type arguments into one declared type.
///
/// The single-type counterpart of [`substitute_receiver_args`], for a field
/// rather than a whole signature.
fn substitute_class_args(ty: &Type, type_name: &str, type_args: &[Type]) -> Type {
    if type_args.is_empty() {
        return ty.clone();
    }
    let params =
        with_classes(|r| r.get(type_name).map(|c| c.type_params.clone())).unwrap_or_default();
    if params.len() != type_args.len() {
        return ty.clone();
    }
    let subst: std::collections::HashMap<String, Type> = params
        .iter()
        .cloned()
        .zip(type_args.iter().cloned())
        .collect();
    substitute(ty, &subst, &params)
}

/// Rewrite `sig` with the receiver's type arguments substituted for the
/// declaring type's parameters.
///
/// `class Box<T> … fn get() -> T` read off a `Box<integer>` receiver becomes
/// `fn get() -> integer`. Parameters are rewritten too, so passing the wrong
/// thing to `Box<integer>.set(…)` is caught against `integer` rather than
/// against a `T` that matches everything.
///
/// Returns `sig` untouched when the receiver supplied no arguments, or the
/// wrong number of them — there is nothing to substitute, and inventing a
/// binding would be worse than leaving the declaration's own names in place.
pub(crate) fn substitute_receiver_args(
    sig: &saule_semantic::MethodSig,
    type_name: &str,
    type_args: &[Type],
) -> saule_semantic::MethodSig {
    if type_args.is_empty() {
        return sig.clone();
    }
    let params = with_classes(|r| r.get(type_name).map(|c| c.type_params.clone()))
        .or_else(|| with_enums(|r| r.get(type_name).map(|e| e.type_params.clone())))
        .unwrap_or_else(|| saule_semantic::interface_type_params(type_name));
    if params.len() != type_args.len() {
        return sig.clone();
    }
    let subst: std::collections::HashMap<String, Type> = params
        .iter()
        .cloned()
        .zip(type_args.iter().cloned())
        .collect();

    let mut out = sig.clone();
    out.return_ty = out.return_ty.map(|t| substitute(&t, &subst, &params));
    for p in &mut out.params {
        p.ty = substitute(&p.ty, &subst, &params);
    }
    out
}

/// The type `EnumName.Variant(args)` produces.
///
/// For a non-generic enum that is just the enum's name. For a generic one the
/// arguments are what pin the parameters down: `Result.Ok(5)` unifies the
/// declared payload `T` against `integer` and answers `Result<integer>`.
///
/// A parameter nothing pinned down stays as the declaration wrote it —
/// `Result.Err("boom")` says nothing about `T`, so it infers as `Result<T>`.
/// That is deliberate: the annotation on the binding supplies the missing
/// half (`local r: Result<integer> = Result.Err("boom")` is accepted because
/// an unbound parameter is compatible with anything), and guessing `any`
/// instead would silently widen every error-only construction.
fn enum_variant_type(enum_name: &str, variant: &str, args: &[CallArg], scope: &Scope) -> Type {
    let Some(info) = with_enums(|r| r.get(enum_name).cloned()) else {
        return Type::Named(enum_name.to_string());
    };
    if info.type_params.is_empty() {
        return Type::Named(enum_name.to_string());
    }
    let declared: Vec<Type> = info
        .variants
        .get(variant)
        .map(|v| v.fields.iter().map(|f| f.ty.clone()).collect())
        .unwrap_or_default();

    let mut subst = std::collections::HashMap::new();
    for (expected, arg) in declared.iter().zip(args.iter()) {
        let CallArg::Positional(e) = arg else {
            continue;
        };
        if let Some(found) = infer(e, scope) {
            unify(expected, &found, &info.type_params, &mut subst);
        }
    }
    applied_or_bare(enum_name, &info.type_params, &subst)
}

/// The type `ClassName(args)` produces — the class, with its parameters
/// pinned down from the arguments `init` received.
///
/// `Box(5)` on `class Box<T> … fn init(v: T)` answers `Box<integer>`, which
/// is what lets `b.get()` come back an `integer` rather than a bare `T`.
fn class_instance_type(class_name: &str, args: &[CallArg], scope: &Scope) -> Type {
    let Some(info) = with_classes(|r| r.get(class_name).cloned()) else {
        return Type::Named(class_name.to_string());
    };
    if info.type_params.is_empty() {
        return Type::Named(class_name.to_string());
    }
    let mut subst = std::collections::HashMap::new();
    if let Some(init) = info.methods.get("init") {
        for (p, arg) in init.params.iter().zip(args.iter()) {
            let CallArg::Positional(e) = arg else {
                continue;
            };
            if let Some(found) = infer(e, scope) {
                unify(&p.ty, &found, &info.type_params, &mut subst);
            }
        }
    }
    applied_or_bare(class_name, &info.type_params, &subst)
}

/// `Name<args…>` when every parameter was pinned down, and the bare `Name`
/// when any was not.
///
/// The bare name is what "some instantiation, unknown which" is spelled as,
/// and [`types_compatible`] already accepts it against any instantiation in
/// both directions. Emitting `Result<T>` instead would put the *declaration's*
/// parameter name into a caller's type, where it matches nothing — so
/// `local e: Result<integer> = Result.Err("boom")` would be rejected even
/// though `Err` says nothing about `T` and cannot contradict it.
fn applied_or_bare(
    name: &str,
    type_params: &[String],
    subst: &std::collections::HashMap<String, Type>,
) -> Type {
    let args: Option<Vec<Type>> = type_params.iter().map(|p| subst.get(p).cloned()).collect();
    match args {
        Some(args) => Type::generic(name, args),
        None => Type::Named(name.to_string()),
    }
}

/// Infer a lambda's type with its untyped parameters filled in from the slot
/// it is being passed to.
///
/// Plain [`infer`] types `u => u.name` in the caller's scope, where `u` is
/// not bound to anything — so the body yields nothing and the whole lambda
/// comes back as `fn(any) -> any`. That is enough for a callback whose result
/// type the signature already fixes (`Table.sort` wants a `boolean` whatever
/// happens), and useless for one the signature has to *learn*:
/// `Iter.map<V, U>(t: table<V>, f: fn(V) -> U) -> table<U>` can only answer
/// `table<string>` if something reads `u.name` and sees a string.
///
/// So the expected slot — already substituted, so `V` has become the real
/// element type — seeds the parameters, and the body is inferred against
/// them. An explicit annotation on the lambda still wins, exactly as in
/// [`crate::expr::check_expr_expecting`], which does the same refinement for
/// *checking* the body.
///
/// `None` when this doesn't apply: a non-lambda, a non-function slot, or a
/// block-bodied lambda that declares no return type. Block bodies are not
/// walked for a result type anywhere in the checker; writing `-> T` on the
/// lambda supplies it.
pub(crate) fn infer_lambda_expecting(
    expr: &Spanned<Expr>,
    expected: &Type,
    scope: &Scope,
) -> Option<Type> {
    let Expr::Lambda {
        params,
        return_ty,
        body,
    } = &expr.value
    else {
        return None;
    };
    let Type::Function { params: want, .. } = expected else {
        return None;
    };
    let refined: Vec<saule_ast::Param> = params
        .iter()
        .enumerate()
        .map(|(i, p)| match want.get(i) {
            Some(t) if crate::expr::is_any(&p.ty) => saule_ast::Param {
                ty: t.clone(),
                ..p.clone()
            },
            _ => p.clone(),
        })
        .collect();

    let ret = match return_ty {
        Some(rt) => rt.clone(),
        None => {
            let LambdaBody::Expr(e) = body else {
                return None;
            };
            let mut lscope = scope.clone();
            crate::stmt::seed_params(&mut lscope, &refined);
            infer(e, &lscope)?
        }
    };
    Some(Type::Function {
        params: refined.into_iter().map(|p| p.ty).collect(),
        ret: Box::new(ret),
    })
}

/// [`infer`], with the slot the value is headed for in hand.
///
/// Exactly one expression form cares: a lambda. Its unannotated parameters
/// take their types from the target signature, and its body then has to be
/// inferred *with those types in scope* — otherwise a generic call in the
/// body has nothing to resolve against and `x => Math.abs(x)` infers
/// `fn(any) -> N` rather than the `fn(float) -> float` the slot asked for.
/// Everything else ignores the slot and infers as usual.
///
/// The `?` comes off the slot first: a lambda written into a
/// `(fn(string) -> nil)?` callback field is still a lambda, and the
/// signature inside the nullable is the one that supplies its parameters.
pub(crate) fn infer_into(value: &Spanned<Expr>, slot: &Type, scope: &Scope) -> Option<Type> {
    let bare = match slot {
        Type::Nullable(inner) => inner.as_ref(),
        other => other,
    };

    infer_byte_literal_expecting(value, bare)
        .or_else(|| infer_lambda_expecting(value, bare, scope))
        .or_else(|| infer_generic_call_expecting(value, bare, scope))
        .or_else(|| infer(value, scope))
}

/// A call of a *generic* method, inferred knowing where its value goes.
///
/// `local gen: Coroutine<integer> = Coroutine.create(fn(co) … end)`: nothing
/// in the arguments says what `T` is, the declaration does. Plain [`infer`]
/// has no declaration to look at and answers nothing; this hands it over.
/// Every other expression — and every call of a non-generic method, whose
/// result does not depend on where it goes — is left to `infer`.
fn infer_generic_call_expecting(value: &Spanned<Expr>, slot: &Type, scope: &Scope) -> Option<Type> {
    let Expr::Call { callee, args, .. } = &value.value else {
        return None;
    };
    let (_, sig) = match &callee.value {
        Expr::Member { obj, name } => receiver_method(obj, name, scope)?,
        Expr::Ident(name) => bare_static_method(name, scope)?,
        _ => return None,
    };
    if sig.type_params.is_empty() {
        return None;
    }
    semantic_method_return_expecting(&sig, args, scope, Some(slot))
}

/// An integer literal filling a `byte` slot types as `byte`, when it fits.
///
/// Without this, `local b: byte = 200` would be rejected: the literal infers
/// as `integer`, and an `integer` is deliberately not assignable to a `byte`.
/// The range is knowable here, though, because the value is written right
/// there — so a literal in `0..=255` needs no cast, and one outside it is
/// reported as the ordinary type mismatch it is, at the literal rather than
/// at some later runtime check.
///
/// Deliberately literals only. A computed `integer` still needs `as byte`,
/// since nothing at this layer can know its range.
pub(crate) fn infer_byte_literal_expecting(value: &Spanned<Expr>, slot: &Type) -> Option<Type> {
    // A `byte?` slot wants the same reading — the `?` is about absence, not
    // about range — so look through it.
    let bare = match slot {
        Type::Nullable(inner) => inner.as_ref(),
        other => other,
    };
    if !matches!(bare, Type::Named(n) if n == "byte") {
        return None;
    }
    match &value.value {
        Expr::Int(n) if (0..=255).contains(n) => Some(Type::Named("byte".to_string())),
        _ => None,
    }
}

/// The type an argument supplies, for checking against the parameter it
/// fills.
///
/// Plain [`infer`] plus the `byte`-literal rule, and deliberately *not*
/// [`infer_into`]: that one also re-infers a lambda against the expected
/// signature, which these call sites handle themselves. So the only
/// behaviour this adds is for an integer literal meeting a `byte`
/// parameter — a combination that was an error until now, which is what
/// makes it safe to add everywhere arguments are checked.
///
/// One more case, for the same reason a `local` gets it: an argument that is
/// itself a call of a *generic* method learns its type parameters from the
/// parameter it fills when nothing else pins them — `drain(Coroutine.create(
/// fn(co) … end))` makes a `Coroutine<integer>` for a `drain` that takes one.
/// Only from a parameter type that is fully concrete, though: one still
/// mentioning the callee's own (renamed) parameters says nothing yet.
pub(crate) fn infer_arg(value: &Spanned<Expr>, expected: &Type, scope: &Scope) -> Option<Type> {
    infer_byte_literal_expecting(value, expected)
        .or_else(|| {
            let bare = match expected {
                Type::Nullable(inner) => inner.as_ref(),
                other => other,
            };
            (!mentions_fresh_param(bare))
                .then(|| infer_generic_call_expecting(value, bare, scope))
                .flatten()
        })
        .or_else(|| infer(value, scope))
}

/// Whether `ty` mentions a type parameter renamed apart for a call — see
/// [`Freshened`]. Such a name is a placeholder, not a type.
fn mentions_fresh_param(ty: &Type) -> bool {
    match ty {
        Type::Named(n) => unfreshen_name(n) != n,
        Type::Nullable(inner) => mentions_fresh_param(inner),
        Type::Table { key, value } => {
            key.as_deref().is_some_and(mentions_fresh_param) || mentions_fresh_param(value)
        }
        Type::Tuple(items) => items.iter().any(mentions_fresh_param),
        Type::Function { params, ret } => {
            params.iter().any(mentions_fresh_param) || mentions_fresh_param(ret)
        }
        Type::Generic(g) => g.args.iter().any(mentions_fresh_param),
    }
}

/// Arithmetic on a `byte` yields an `integer`.
///
/// `200 + 100` is 300, which is not a byte — so a result that stayed `byte`
/// would be a lie the moment either operand was near an end of the range.
/// Widening instead makes the overflow visible in the type, and narrowing
/// back is the explicit `as byte` that range-checks. Same reasoning as
/// `-b`, which cannot be a `byte` for any `b` but zero.
fn widen_byte(ty: Type) -> Type {
    match ty {
        Type::Named(n) if n == "byte" => Type::Named("integer".to_string()),
        other => other,
    }
}

pub(crate) fn strip_nullable(ty: Type) -> Type {
    match ty {
        Type::Nullable(t) => *t,
        other => other,
    }
}

/// The type a safe call (`recv?.method(...)`) yields: the method's own
/// result, plus the nil the chain produces when the receiver is nil.
///
/// A multi-return distributes that over its components rather than
/// wrapping the tuple. `fn twin() -> (integer?, integer?)` called through
/// `?.` is still a two-value return — a nil receiver just makes every
/// value nil — so `return b?.twin()` from a `-> (integer?, integer?)`
/// function has to keep matching. Wrapping the tuple instead would type
/// it `(integer?, integer?)?`, which is a shape no return list has.
pub(crate) fn safe_call_result(ty: Type) -> Type {
    match ty {
        Type::Tuple(parts) => Type::Tuple(parts.into_iter().map(safe_call_result).collect()),
        other => Type::Nullable(Box::new(strip_nullable(other))),
    }
}

/// Infer the static type of a table literal.
///
/// * All-positional (`{a, b, c}`) → `table<T>` when every element shares the
///   same inferred base type, otherwise `table<any>`.
/// * All-field (`{x: a, y: b}`) → `table<string, V>` with `V` unified the same
///   way.
/// * Empty (`{}`) or mixed positional+field → `table<any>` (element type
///   can't be pinned down without false positives).
///
/// Any element whose type can't be inferred widens the result to `any`, so the
/// outcome is always at least as permissive as the old `None` behaviour.
pub(crate) fn infer_table_literal(items: &[TableEntry], scope: &Scope) -> Type {
    let mut has_positional = false;
    let mut has_field = false;
    let mut elem: Option<Type> = None;
    let mut unknown = false;

    for item in items {
        let value_expr = match item {
            TableEntry::Positional(e) => {
                has_positional = true;
                e
            }
            TableEntry::Field { value, .. } => {
                has_field = true;
                value
            }
        };
        match infer(value_expr, scope) {
            Some(t) => {
                let base = strip_nullable(t);
                elem = match elem {
                    None => Some(base),
                    Some(prev) if matches_base(&prev, &base) => Some(prev),
                    Some(_) => Some(Type::Named("any".into())),
                };
            }
            None => unknown = true,
        }
    }

    let value_ty = match elem {
        Some(t) if !unknown => t,
        _ => Type::Named("any".into()),
    };

    if has_field && !has_positional {
        Type::Table {
            key: Some(Box::new(Type::Named("string".into()))),
            value: Box::new(value_ty),
        }
    } else if has_positional && !has_field {
        Type::Table {
            key: None,
            value: Box::new(value_ty),
        }
    } else {
        // Empty or mixed — known to be a table, element type left open.
        Type::Table {
            key: None,
            value: Box::new(Type::Named("any".into())),
        }
    }
}

/// Structural equality on stripped bases — used by `Match` inference to
/// decide whether all arms produce the same shape (in which case we keep
/// that type) or whether to widen to `any`.
pub(crate) fn matches_base(a: &Type, b: &Type) -> bool {
    match (a, b) {
        (Type::Named(x), Type::Named(y)) => x == y,
        (Type::Nullable(x), Type::Nullable(y)) => matches_base(x, y),
        (Type::Tuple(xs), Type::Tuple(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(a, b)| matches_base(a, b))
        }
        (Type::Table { key: kx, value: vx }, Type::Table { key: ky, value: vy }) => {
            // An absent key *is* `integer` — `table<T>`, `table<integer, T>`
            // and `T[]` are three spellings of one type, so normalise before
            // comparing rather than calling the spellings different shapes.
            // `compat.rs` already does this; matching on `(None, None)` here
            // made two arms yielding the same table widen to `any`.
            matches_base(&table_key(kx), &table_key(ky)) && matches_base(vx, vy)
        }
        (
            Type::Function {
                params: px,
                ret: rx,
            },
            Type::Function {
                params: py,
                ret: ry,
            },
        ) => {
            px.len() == py.len()
                && px.iter().zip(py).all(|(a, b)| matches_base(a, b))
                && matches_base(rx, ry)
        }
        _ => false,
    }
}

/// Build a qualified callee name suitable for `stdlib::sigs::lookup`:
/// `assert`, `String.byte`, or — for instance calls on stdlib value types
/// — `File.read` (resolved by looking at the receiver's inferred type).
pub(crate) fn native_callee_name(callee: &Spanned<Expr>, scope: &Scope) -> Option<String> {
    match &callee.value {
        // A name the program declares, as a function or a variable, is its
        // own and not the prelude's: `fn describe(x)` in a program shadows
        // the prelude's `describe`, at run time and so here.
        Expr::Ident(n) if declares(n, scope) => None,
        Expr::Ident(n) => Some(n.clone()),
        Expr::Member { obj, name } => {
            // Prefer the receiver Ident as a module name only when it
            // actually denotes a known module / value-type. Otherwise
            // (e.g. `file.read` where `file` is a local of type `File`)
            // fall through to the inferred-type path below so we build
            // `File.read`, not `file.read`.
            if let Expr::Ident(class) = &obj.value
                && (crate::sigs::is_module(class) || crate::sigs::lookup(class).is_some())
            {
                return Some(format!("{class}.{name}"));
            }
            // `instance.method(...)` where `instance` has a stdlib
            // value-type (e.g. `File`). Build the qname so the existing
            // sig-based arg / return checks apply to instance methods
            // the same way they do for static `Class.method` calls.
            let ty = infer(obj, scope)?;
            if let Type::Named(n) = strip_nullable(ty)
                && crate::sigs::is_value_type(&n)
            {
                return Some(format!("{n}.{name}"));
            }
            None
        }
        _ => None,
    }
}

/// Whether the program declares `name` itself — a top-level function, a
/// variable in scope, or a static of the class being checked, read without
/// `self.` — which shadows a prelude native of the same name.
pub(crate) fn declares(name: &str, scope: &Scope) -> bool {
    funcs::lookup(name).is_some() || scope.lookup(name).is_some() || is_bare_static(name, scope)
}

/// Collapse a returns-list into a single inferred type: single returns stay
/// as-is, multi-returns become a `Type::Tuple`.
pub(crate) fn first_or_tuple(returns: Vec<Type>) -> Option<Type> {
    match returns.len() {
        0 => None,
        1 => returns.into_iter().next(),
        _ => Some(Type::Tuple(returns)),
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Flow narrowing.
//
// `narrow_truthy(cond, scope)` — apply the assumptions that hold when `cond`
// is true. Today: `x != nil` and `nil != x` strip `Nullable` off `x`. `and`
// chains compose.
//
// `narrow_falsy(cond, scope)` — apply the assumptions when `cond` is false.
// Used by the else-branch: `if x == nil then ... else ... end` narrows `x`
// in the else.
// ──────────────────────────────────────────────────────────────────────────────

/// The declared type of the static field `name` of the class whose method is
/// being checked.
///
/// The language reaches every member of a class by its bare name from inside
/// that class (LANGUAGE.md, "Implicit `self`"), and for a field read that
/// only means a static one: an instance field is written `self.x`. Members
/// of an ancestor aren't reachable bare (the resolver reports them as
/// undefined), so only the class's own statics are looked at. A local of
/// the same name is nearer.
pub(crate) fn bare_static_field(name: &str, scope: &Scope) -> Option<Type> {
    if scope.lookup(name).is_some() {
        return None;
    }
    let class = current_class()?;
    with_classes(|reg| {
        let info = reg.get(&class)?;
        if !info.static_fields.contains(name) {
            return None;
        }
        info.field_types.get(name).cloned()
    })
}

/// The `static fn` `name` of the class whose method is being checked, with
/// that class's name: what `show(x)` calls inside a class that declares
/// `static fn show`.
///
/// The resolver's rule, so that the checker and the compiler mean the same
/// function: a local is nearer, a top-level or imported `fn` of the name is
/// further off, and neither an instance method nor an ancestor's static is
/// reachable bare. Checked against the top-level `fn` instead, a wrong call
/// passed and stopped at run time (#168).
pub(crate) fn bare_static_method(
    name: &str,
    scope: &Scope,
) -> Option<(String, saule_semantic::MethodSig)> {
    if scope.lookup(name).is_some() || with_classes(|reg| reg.contains_key(name)) {
        return None;
    }
    let class = current_class()?;
    let sig = with_classes(|reg| {
        let sig = reg.get(&class)?.methods.get(name)?;
        sig.is_static.then(|| sig.clone())
    })?;
    Some((class, sig))
}

/// Whether `name`, written bare here, is a static of the class being
/// checked: a method or a field.
pub(crate) fn is_bare_static(name: &str, scope: &Scope) -> bool {
    bare_static_method(name, scope).is_some() || bare_static_field(name, scope).is_some()
}
