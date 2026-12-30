//! Call-site checking: argument counts and types for natives, user
//! functions, methods and enum variants, plus the member-access
//! diagnostics (nullable receiver, private access, unknown member).

use saule_ast::{CallArg, Expr, Spanned, Type, TypeArgs};

use crate::TypeCheckError;
use crate::funcs;
use crate::state::{Scope, current_class, lookup_member, with_classes, with_enums};
use crate::to_source_span;

use super::*;

/// The parameter list of whatever `callee` resolves to, in the shape
/// argument expectations need: slot types, slot names (empty for natives,
/// which record no names), and the signature's own type parameters.
///
/// Mirrors the dispatch in [`check_expr`]'s `Call` arm, in the same
/// precedence order.
///
/// Also returns the callee's declared return type where it is a user or
/// builtin-class method — the one kind of callee whose generic parameters a
/// *result* can bind, through [`CALL_HINT`].
type CalleeSignature = (Vec<Type>, Vec<String>, Vec<String>);

fn callee_signature_and_return(
    callee: &Expr,
    scope: &Scope,
) -> Option<(CalleeSignature, Option<Type>)> {
    let from_params = |params: &[saule_ast::Param], type_params: Vec<String>| {
        (
            params.iter().map(|p| p.ty.clone()).collect(),
            params.iter().map(|p| p.name.clone()).collect(),
            type_params,
        )
    };
    match callee {
        Expr::Ident(name) => {
            // Constructor call: `ClassName(args)` dispatches to `init`.
            if with_classes(|r| r.contains_key(name))
                && let Some(sig) = saule_semantic::lookup_method(name, "init")
            {
                // The *class's* parameters are inference variables here too,
                // not just `init`'s own. `class Box<T> … fn init(v: T)` is
                // called as `Box(5)`, and without `T` in this list the slot
                // reads as a rigid type that matches only itself — so every
                // construction of a generic class was an argument error.
                let mut type_params = class_type_params(name);
                type_params.extend(sig.type_params.iter().cloned());
                return Some((from_params(&sig.params, type_params), None));
            }
            // A static of the class being checked, called by its bare name.
            if let Some((_, sig)) = own_static(callee, scope) {
                let ret = sig.return_ty.clone();
                return Some((from_params(&sig.params, sig.type_params), ret));
            }
            if let Some(info) = funcs::lookup(name) {
                return Some((from_params(&info.params, info.type_params.clone()), None));
            }
            if scope.lookup(name).is_some() {
                return None;
            }
            let sig = crate::sigs::lookup(name)?;
            Some(((sig.params, Vec::new(), sig.type_params), None))
        }
        Expr::Member { obj, name } => {
            // `self.super(args)` delegates to the parent's constructor.
            if name == "super"
                && matches!(obj.value, Expr::Self_)
                && let Some(class) = current_class()
                && let Some((_, sig)) = saule_semantic::super_init_target(&class)
            {
                return Some((from_params(&sig.params, sig.type_params), None));
            }
            // A method — static, on `self`, or on a receiver whose type may
            // be generic, with that receiver's type arguments substituted.
            if let Some((_, sig)) = receiver_method(obj, name, scope) {
                let ret = sig.return_ty.clone();
                return Some((from_params(&sig.params, sig.type_params), ret));
            }
            // Stdlib module or value-type member.
            let qname = native_callee_name(&Spanned::new(callee.clone(), 0..0), scope)?;
            let sig = crate::sigs::lookup(&qname)?;
            Some(((sig.params, Vec::new(), sig.type_params), None))
        }
        _ => None,
    }
}

/// The class and signature of the `static fn` a bare `name(...)` calls from
/// inside its own class (LANGUAGE.md, "Implicit `self`").
///
/// In the resolver's order, which is what runs: a local or parameter of the
/// name shadows the static, and the static shadows a function of the module
/// or of an import. An inherited static is not reachable by its bare name.
pub(crate) fn own_static(
    callee: &Expr,
    scope: &Scope,
) -> Option<(String, saule_semantic::MethodSig)> {
    let Expr::Ident(name) = callee else {
        return None;
    };
    if scope.lookup(name).is_some() {
        return None;
    }
    let class = current_class()?;
    let sig = with_classes(|r| r.get(&class)?.methods.get(name).cloned())?;
    sig.is_static.then_some((class, sig))
}

/// A callee's `...name: T` parameter: what a spread `f(...xs)` fills.
pub(crate) struct VariadicSlot {
    /// Its name, `""` for a native's.
    pub name: String,
    /// The type of each element, `T`.
    pub elem: Type,
    /// The callee's generic parameters, which `elem` may mention.
    pub type_params: Vec<String>,
}

/// The `...` parameter of `callee`, resolved as [`callee_signature_and_return`]
/// resolves it. `None` when the callee is not known, so nothing can be said;
/// `Some(None)` when it is known and takes no `...`.
pub(crate) fn variadic_slot(callee: &Expr, scope: &Scope) -> Option<Option<VariadicSlot>> {
    let from_params = |params: &[saule_ast::Param], type_params: Vec<String>| {
        params.last().filter(|p| p.variadic).map(|p| VariadicSlot {
            name: p.name.clone(),
            elem: p.ty.clone(),
            type_params,
        })
    };
    let from_native = |sig: crate::sigs::NativeSig| {
        sig.variadic.map(|elem| VariadicSlot {
            name: String::new(),
            elem,
            type_params: sig.type_params,
        })
    };
    match callee {
        Expr::Ident(name) => {
            if with_classes(|r| r.contains_key(name))
                && let Some(sig) = saule_semantic::lookup_method(name, "init")
            {
                let mut type_params = class_type_params(name);
                type_params.extend(sig.type_params.iter().cloned());
                return Some(from_params(&sig.params, type_params));
            }
            if let Some((_, sig)) = own_static(callee, scope) {
                return Some(from_params(&sig.params, sig.type_params));
            }
            if let Some(info) = funcs::lookup(name) {
                return Some(from_params(&info.params, info.type_params.clone()));
            }
            if scope.lookup(name).is_none()
                && let Some(sig) = crate::sigs::lookup(name)
            {
                return Some(from_native(sig));
            }
        }
        Expr::Member { obj, name } => {
            if name == "super"
                && matches!(obj.value, Expr::Self_)
                && let Some(class) = current_class()
                && let Some((_, sig)) = saule_semantic::super_init_target(&class)
            {
                return Some(from_params(&sig.params, sig.type_params));
            }
            if let Some((_, sig)) = receiver_method(obj, name, scope) {
                return Some(from_params(&sig.params, sig.type_params));
            }
            if let Some(qname) = native_callee_name(&Spanned::new(callee.clone(), 0..0), scope)
                && let Some(sig) = crate::sigs::lookup(&qname)
            {
                return Some(from_native(sig));
            }
        }
        _ => {}
    }
    // A function value: its type has no `...` to fill.
    match infer(&Spanned::new(callee.clone(), 0..0), scope) {
        Some(Type::Function { .. }) => Some(None),
        _ => None,
    }
}

thread_local! {
    /// The type the value of one particular call is headed for, keyed by
    /// the call's node — set by [`with_call_hint`] while that call is
    /// checked.
    ///
    /// A generic method's parameters normally bind from its arguments. When
    /// an argument is a lambda written without parameter types, it says
    /// nothing, and the only thing left that does is where the result goes:
    /// `local gen: Coroutine<integer> = Coroutine.create(fn(co) … end)`
    /// binds `T := integer` from the declaration, which is what types `co`
    /// as a `Yielder<integer>` and checks the body against it.
    ///
    /// Keyed by node so the hint applies to that one call and never leaks
    /// into a call nested inside its arguments.
    static CALL_HINT: std::cell::RefCell<Option<(saule_ast::NodeId, Type)>> =
        const { std::cell::RefCell::new(None) };
}

/// Run `f` — the checking of `call` — knowing its value is headed for a
/// slot of type `expected`.
pub(crate) fn with_call_hint<R>(call: &Spanned<Expr>, expected: &Type, f: impl FnOnce() -> R) -> R {
    let bare = match expected {
        Type::Nullable(inner) => inner.as_ref().clone(),
        other => other.clone(),
    };
    let outer = CALL_HINT.with(|h| h.replace(Some((call.id, bare))));
    let out = f();
    CALL_HINT.with(|h| *h.borrow_mut() = outer);
    out
}

/// The hint for the call `id`, if one was set for exactly that call.
pub(crate) fn call_hint(id: saule_ast::NodeId) -> Option<Type> {
    CALL_HINT.with(|h| match &*h.borrow() {
        Some((hid, ty)) if *hid == id => Some(ty.clone()),
        _ => None,
    })
}

/// The type each argument of `callee(args)` is expected to have, with the
/// callee's generics bound from the arguments themselves.
///
/// Aligned with `args`. `None` where the callee doesn't resolve, the slot
/// doesn't exist, or the type still mentions a parameter nothing pinned
/// down.
///
/// This exists for one construct: a lambda argument whose parameters were
/// written without types. Those parse as `any`, and the callee's
/// signature is the only place their real types can come from — so
/// `keep(nums, x => …)` checks the body with `x: integer`, and a misuse
/// inside it is caught instead of being absorbed by `any`.
pub(crate) fn expected_arg_types(
    callee: &Expr,
    args: &[CallArg],
    scope: &Scope,
    hint: Option<&Type>,
) -> Vec<Option<Type>> {
    let Some(((params, names, type_params), ret)) = callee_signature_and_return(callee, scope)
    else {
        return vec![None; args.len()];
    };
    // Which slot each argument fills: positional arguments consume slots
    // left to right, a named argument targets the slot with its name, and a
    // trailing block takes the callback slot nothing else claimed.
    //
    // Built from the parameter *types*, with the name attached where there is
    // one. A native signature records no names, and keying this off `names`
    // alone gave it no slots at all — so every expected type came back
    // `None`, and the lambda in `Iter.map(xs, s => String.len(s))` typed its
    // parameter as `any` instead of the element type the receiver had already
    // pinned. A nameless slot simply cannot be matched by a named argument,
    // which is right: natives do not take them.
    let slot_count = params.len().max(names.len());
    let param_slots: Vec<saule_ast::ParamSlot<'_>> = (0..slot_count)
        .map(|i| {
            let name = names.get(i).map(String::as_str).unwrap_or("");
            match params.get(i) {
                Some(ty) => saule_ast::ParamSlot::new(name, ty),
                None => saule_ast::ParamSlot::untyped(name),
            }
        })
        .collect();
    let slots = saule_ast::resolve_arg_slots(args, &param_slots);

    let mut found: Vec<Option<Type>> = vec![None; params.len()];
    for (arg, slot) in args.iter().zip(slots.iter()) {
        if let Some(i) = slot {
            let (CallArg::Positional(e) | CallArg::Named { value: e, .. }) = arg;
            found[*i] = infer(e, scope);
        }
    }
    let seed = ret.as_ref().zip(hint);
    let expected = instantiate_param_types_seeded(&params, &type_params, &found, seed);
    slots
        .iter()
        .map(|s| s.and_then(|i| expected.get(i).cloned().flatten()))
        .collect()
}

/// The overload of a native the actual arguments select, plus whether any
/// form accepted this many of them.
pub(crate) struct SelectedSig {
    /// The form to check and infer against. Always present: when no form
    /// fits the argument count this is the closest one, so argument *type*
    /// checking still says something useful alongside the arity error.
    pub sig: crate::sigs::NativeSig,
    /// `Some(arities)` when no registered form accepts this many positional
    /// arguments, listing the counts that are accepted. `None` when one did.
    /// Only ever set for genuine overload sets — a single-form native
    /// reports its own arity through [`check_native_args`], which words the
    /// error in terms of that one signature.
    pub arity_mismatch: Option<Vec<usize>>,
}

/// Pick the registered form of `qname` that a call with `args` selects.
///
/// Single-form natives (nearly all of them) come back unchanged. For an
/// overload set the rule is first-match: among the forms whose arity fits,
/// the earliest one that accepts every argument whose type we could infer,
/// falling back to the last (widest, by the registration convention) when
/// none accepts them all.
pub(crate) fn select_native_sig(
    qname: &str,
    args: &[CallArg],
    scope: &Scope,
) -> Option<SelectedSig> {
    let forms = crate::sigs::lookup_all(qname)?;
    let [only] = &forms[..] else {
        return Some(select_overload(&forms, args, scope));
    };
    Some(SelectedSig {
        sig: only.clone(),
        arity_mismatch: None,
    })
}

/// The bound on the type parameter `expected` *is*, if it is one.
///
/// Only a slot that is exactly a bounded parameter — `N`, `N?`, or the
/// variadic `...N` — is checked. A structural slot like `table<N>` is left to
/// unification: the bound still applies to whatever `N` ends up as, and it is
/// reported against the argument that actually pins it down.
fn bound_for<'a>(
    expected: &Type,
    fresh: &Freshened,
    bounds: &'a [(String, Vec<String>)],
) -> Option<&'a Vec<String>> {
    let name = match expected {
        Type::Named(n) => n.as_str(),
        Type::Nullable(inner) => match inner.as_ref() {
            Type::Named(n) => n.as_str(),
            _ => return None,
        },
        _ => return None,
    };
    // `expected` is in fresh space; the bounds are keyed by the signature's
    // own parameter names.
    let original = fresh.original_of(name)?;
    bounds
        .iter()
        .find(|(p, _)| p == original)
        .map(|(_, allowed)| allowed)
}

/// The plain type name `ty` denotes, looking through nullability. `None` for
/// anything structural (a table, tuple or function type), which no numeric
/// bound can accept anyway.
fn concrete_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Named(n) => Some(n.as_str()),
        Type::Nullable(inner) => concrete_name(inner),
        _ => None,
    }
}

/// The generic type parameters `class_name` declares.
fn class_type_params(class_name: &str) -> Vec<String> {
    with_classes(|r| {
        r.get(class_name)
            .map(|c| c.type_params.clone())
            .unwrap_or_default()
    })
}

fn select_overload(
    forms: &[crate::sigs::NativeSig],
    args: &[CallArg],
    scope: &Scope,
) -> SelectedSig {
    let positional: Vec<&Spanned<Expr>> = args
        .iter()
        .filter_map(|a| match a {
            CallArg::Positional(e) => Some(e),
            CallArg::Named { .. } => None,
        })
        .collect();
    let arg_types: Vec<Option<Type>> = positional.iter().map(|e| infer(e, scope)).collect();

    let fits_arity = |sig: &crate::sigs::NativeSig| {
        let required = sig.params.iter().take_while(|p| !is_nullable(p)).count();
        positional.len() >= required
            && (sig.variadic.is_some() || positional.len() <= sig.params.len())
    };
    let candidates: Vec<&crate::sigs::NativeSig> = forms.iter().filter(|s| fits_arity(s)).collect();

    if candidates.is_empty() {
        // Nothing takes this many arguments. Report against the form
        // closest in size so the argument-type pass still has a signature
        // to work with, and hand back every accepted arity for the error.
        let mut arities: Vec<usize> = forms.iter().map(|s| s.params.len()).collect();
        arities.sort_unstable();
        arities.dedup();
        let closest = forms
            .iter()
            .min_by_key(|s| s.params.len().abs_diff(positional.len()))
            .expect("overload sets are never empty");
        return SelectedSig {
            sig: closest.clone(),
            arity_mismatch: Some(arities),
        };
    }

    // Every argument we could type has to be acceptable in its slot. An
    // argument `infer` gave up on constrains nothing — it neither picks a
    // form nor rules one out.
    let accepts_all = |sig: &crate::sigs::NativeSig| {
        arg_types.iter().enumerate().all(|(i, found)| {
            let Some(found_ty) = found else { return true };
            match sig.params.get(i).or(sig.variadic.as_ref()) {
                Some(expected) => types_compatible(expected, found_ty),
                None => true,
            }
        })
    };
    let chosen = candidates
        .iter()
        .find(|s| accepts_all(s))
        .unwrap_or_else(|| candidates.last().expect("checked non-empty"));
    SelectedSig {
        sig: (*chosen).clone(),
        arity_mismatch: None,
    }
}

/// A native call with named arguments, rewritten into plain parameter
/// order — `Window.create(800, 600, title: "x")` becomes
/// `Window.create(800, 600, "x")` — so everything after (overload selection,
/// arity, argument types) checks it exactly like a positional call. `None`
/// when the call cannot be bound; the reason is in `errors`.
///
/// The names come from the class registry, where a native package's classes
/// are registered with the parameter names its manifest carries. Slots are
/// assigned by `saule_ast::resolve_arg_slots`, the function the compiler
/// reorders with, so the checker and the compiled call agree on which
/// parameter each argument fills. A parameter skipped below the last one
/// given becomes `nil`, which is what an omitted native argument is.
///
/// Stdlib natives carry no parameter names, so a named argument to one is
/// reported rather than silently dropped.
pub(crate) fn bind_native_named_args(
    callee: &str,
    args: &[CallArg],
    call_span: &std::ops::Range<usize>,
    errors: &mut Vec<TypeCheckError>,
) -> Option<Vec<CallArg>> {
    let params = callee
        .rsplit_once('.')
        .and_then(|(class, method)| saule_semantic::lookup_method(class, method))
        .map(|sig| sig.params)
        .filter(|params| !params.is_empty());
    let Some(params) = params else {
        for arg in args {
            if let CallArg::Named { name, value } = arg {
                errors.push(TypeCheckError::NativeNamedArg {
                    callee: callee.to_string(),
                    name: name.clone(),
                    span: to_source_span(value.span.clone()),
                });
            }
        }
        return None;
    };

    let slots: Vec<saule_ast::ParamSlot<'_>> = params.iter().map(saule_ast::ParamSlot::of).collect();
    let assigned = saule_ast::resolve_arg_slots(args, &slots);

    let mut filled: Vec<Option<&Spanned<Expr>>> = vec![None; params.len()];
    // Positionals past the last parameter: a variadic tail, or too many
    // arguments, which the arity check reports as it would for any call.
    let mut extra = Vec::new();
    let mut ok = true;
    for (arg, slot) in args.iter().zip(&assigned) {
        let value = match arg {
            CallArg::Positional(v) => v,
            CallArg::Named { value, .. } => value,
        };
        match (slot, arg) {
            (Some(i), _) if filled[*i].is_none() => filled[*i] = Some(value),
            (Some(i), _) => {
                errors.push(TypeCheckError::NativeArgGivenTwice {
                    callee: callee.to_string(),
                    name: params[*i].name.clone(),
                    span: to_source_span(value.span.clone()),
                });
                ok = false;
            }
            (None, CallArg::Named { name, .. }) => {
                errors.push(TypeCheckError::UnknownNamedArg {
                    callee: callee.to_string(),
                    name: name.clone(),
                    span: to_source_span(value.span.clone()),
                });
                ok = false;
            }
            (None, CallArg::Positional(_)) => extra.push(value),
        }
    }
    if !ok {
        return None;
    }

    let given = filled.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
    let nil = || Spanned::new(Expr::Nil, call_span.clone());
    Some(
        filled[..given]
            .iter()
            .map(|v| CallArg::Positional(v.map_or_else(nil, Spanned::clone)))
            .chain(extra.into_iter().map(|v| CallArg::Positional(v.clone())))
            .collect(),
    )
}

/// Check positional arguments of a native call against the registered
/// signature. Named arguments have already been bound by
/// [`bind_native_named_args`].
///
/// Heuristics intentionally lenient:
///   * `any` and `T?` parameters accept anything (incl. nil) — they're the
///     "I'll figure it out" slots.
///   * Variadic / over-supplied calls aren't penalised when the declared
///     param list runs out — many natives accept `...rest` (variadic) which
///     isn't expressed in the sig yet.
///   * If `infer` can't produce a type for the argument, we skip silently.
pub(crate) fn check_native_args(
    callee: &str,
    sig: &crate::sigs::NativeSig,
    args: &[CallArg],
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
    call_span: std::ops::Range<usize>,
) {
    // Count required positional params. A parameter is *optional* only
    // when its declared type is nullable (`T?`); `any` slots are still
    // required — they just accept any value. Natives that genuinely
    // want an optional `any` should register `Nullable(any)` for that
    // slot (e.g. `Os.exit`).
    let required: usize = sig.params.iter().take_while(|p| !is_nullable(p)).count();
    // `assert` accepts a nil value, which is the point of it, but the value
    // still has to be written: `assert()` asserts nothing and fails at run time.
    let required = if callee == "assert" {
        required.max(1)
    } else {
        required
    };
    let positional: Vec<&CallArg> = args
        .iter()
        .filter(|a| matches!(a, CallArg::Positional(_)))
        .collect();
    if positional.len() < required {
        errors.push(TypeCheckError::NativeArity {
            callee: callee.to_string(),
            expected: required,
            found: positional.len(),
            span: to_source_span(call_span.clone()),
        });
        return;
    }

    // Reject extras when the native is not variadic. Don't bail though —
    // continue checking the known positions for type mismatches.
    if sig.variadic.is_none() && positional.len() > sig.params.len() {
        errors.push(TypeCheckError::NativeArity {
            callee: callee.to_string(),
            expected: sig.params.len(),
            found: positional.len(),
            span: to_source_span(call_span),
        });
    }

    // Build a substitution from this signature's type params (e.g. `V`) to
    // concrete types learned from the actual arguments. Walking left-to-right
    // means earlier args (the table, typically) seed the variable, and later
    // args (the element to insert) get checked against the bound type.
    //
    // The parameters are renamed apart from the caller's first — see
    // [`Freshened`] — so everything below works in fresh space.
    let fresh = Freshened::new(&sig.type_params);
    let type_params = &fresh.params;
    let mut subst: std::collections::HashMap<String, Type> = std::collections::HashMap::new();

    for (i, arg) in args.iter().enumerate() {
        // Pick the expected type for slot `i`:
        //   - within declared params: use `params[i]`
        //   - past the end: use the variadic element type (or stop if absent)
        let expected_raw = match sig.params.get(i) {
            Some(t) => fresh.rename(t),
            None => match &sig.variadic {
                Some(t) => fresh.rename(t),
                None => break,
            },
        };
        let value_expr = match arg {
            CallArg::Positional(e) => e,
            CallArg::Named { .. } => continue,
        };
        // Substitute any already-bound type params before checking.
        let expected = substitute(&expected_raw, &subst, type_params);
        // A parameter that takes `nil` takes a missing element, and an
        // `any` one takes whatever it is handed: `println(t[k])`.
        if is_nullable(&expected) || is_any(&expected) {
            crate::table::allow_nil(value_expr);
        }
        let Some(found_ty) = infer_arg(value_expr, &expected, scope) else {
            // Even without an inferred type, try to refine the substitution
            // from sibling args downstream — but we have nothing to do here.
            continue;
        };
        // A bounded type parameter (`Math.max<N: integer | float>`) only
        // binds to the types its bound names. Checked before unification so
        // the *first* argument out of bounds is the one reported, rather than
        // the second one for disagreeing with a binding that should never
        // have been made.
        if let Some(allowed) = bound_for(&expected_raw, &fresh, &sig.bounds)
            && let Some(found_name) = concrete_name(&found_ty)
            && !allowed.iter().any(|a| a == found_name)
        {
            errors.push(TypeCheckError::NativeArgTypeMismatch {
                callee: callee.to_string(),
                arg: i + 1,
                expected: allowed.join(" or "),
                found: type_to_string(&found_ty),
                span: to_source_span(value_expr.span.clone()),
            });
            continue;
        }
        // Refine the substitution from this arg/expected pair before the
        // compatibility check, so a generic slot that's still free becomes
        // bound rather than rejected.
        unify(&expected, &found_ty, type_params, &mut subst);
        let expected = substitute(&expected, &subst, type_params);
        if is_any(&expected) {
            continue;
        }
        // See `check_user_method_args` for why we reject nullability here
        // even though `types_compatible` would accept it. Skip when the
        // expected type is still a free type parameter — `V` is allowed
        // to bind to `any?` so the nullable arg is legitimate.
        if !is_unbound_type_param(&expected, type_params)
            && !is_nullable(&expected)
            && is_nullable(&found_ty)
        {
            errors.push(TypeCheckError::NativeArgTypeMismatch {
                callee: callee.to_string(),
                arg: i + 1,
                expected: type_to_string(&expected),
                found: type_to_string(&found_ty),
                span: to_source_span(value_expr.span.clone()),
            });
            continue;
        }
        // Table literals are checked entry-by-entry — same rule as the
        // user-method path; see `check_table_literal_compat`.
        if !mentions_unbound_param(&expected, type_params)
            && check_table_literal_compat(&expected, value_expr, scope, errors)
        {
            continue;
        }
        if !compatible_under_sig_params(&expected, &found_ty, type_params) {
            errors.push(TypeCheckError::NativeArgTypeMismatch {
                callee: callee.to_string(),
                arg: i + 1,
                expected: type_to_string(&expected),
                found: type_to_string(&found_ty),
                span: to_source_span(value_expr.span.clone()),
            });
        }
    }
}

/// Check positional arguments of a user-defined class method against its
/// declared parameter types. Mirrors [`check_native_args`] but reads
/// `Param` from the semantic registry. Generic methods (non-empty
/// `sig.type_params`, e.g. a native package's `find<T>`) have their type
/// parameters bound from the actual arguments and substituted before the
/// compatibility check.
///
/// Named arguments are resolved to the parameter that carries the name —
/// both for the arity check (a named arg fills a required slot) and for the
/// per-slot type check.
///
/// Lenient in the same ways: `any` slots accept anything, nullable slots
/// accept anything, and we bail silently when `infer` can't produce a type.
pub(crate) fn check_user_method_args(
    callee_display: &str,
    sig: &saule_semantic::MethodSig,
    args: &[CallArg],
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
    call_span: std::ops::Range<usize>,
) {
    // Required: leading non-variadic, non-defaulted, non-nullable params.
    let required: usize = sig
        .params
        .iter()
        .take_while(|p| !p.variadic && p.default.is_none() && !is_nullable(&p.ty))
        .count();
    let positional: Vec<&CallArg> = args
        .iter()
        .filter(|a| matches!(a, CallArg::Positional(_)))
        .collect();
    let has_variadic = sig.params.last().is_some_and(|p| p.variadic);
    // A required slot counts as filled either by its position or by a named
    // argument carrying its name — `Box(w: 5, h: 6)` fills both of
    // `fn init(w, h = 2)` even though it passes nothing positionally. A
    // trailing block fills the callback slot nothing else claimed.
    let param_slots = saule_ast::param_slots(&sig.params);
    let slots = saule_ast::resolve_arg_slots(args, &param_slots);
    let filled: usize = (0..required).filter(|i| slots.contains(&Some(*i))).count();
    if filled < required {
        errors.push(TypeCheckError::NativeArity {
            callee: callee_display.to_string(),
            expected: required,
            found: filled,
            span: to_source_span(call_span.clone()),
        });
        return;
    }
    if !has_variadic && positional.len() > sig.params.len() {
        errors.push(TypeCheckError::NativeArity {
            callee: callee_display.to_string(),
            expected: sig.params.len(),
            found: positional.len(),
            span: to_source_span(call_span.clone()),
        });
    }

    // Reject named args whose name doesn't match any declared parameter.
    // Without this the call silently drops the arg at runtime, which is
    // a footgun (`obj.add(x, dueDate: y)` against `fn add(x)` looked OK).
    for arg in args {
        if let CallArg::Named { name, value } = arg
            && !sig.params.iter().any(|p| &p.name == name)
        {
            errors.push(TypeCheckError::UnknownNamedArg {
                callee: callee_display.to_string(),
                name: name.clone(),
                span: to_source_span(value.span.clone()),
            });
        }
    }

    // Bind the method's generic type parameters (e.g. `<T, U>`) from the
    // actual arguments left-to-right, then check each slot against the
    // substituted expected type. Non-generic methods skip the unify step
    // and behave like before. Renamed apart from the caller's parameters
    // first — see [`Freshened`].
    let fresh = Freshened::new(&sig.type_params);
    let type_params = &fresh.params;
    let mut subst: std::collections::HashMap<String, Type> = std::collections::HashMap::new();

    // Positional args consume parameter slots left-to-right; a named arg
    // targets the slot that carries its name, so both forms get their type
    // checked (`Text(color: 3)` is as wrong as `Text(3)`).
    for (pos, (arg, slot)) in args.iter().zip(slots.iter()).enumerate() {
        let (CallArg::Positional(value_expr)
        | CallArg::Named {
            value: value_expr, ..
        }) = arg;
        let (p, i) = match slot {
            Some(slot) => (&sig.params[*slot], *slot),
            // Past the declared parameters: a variadic tail swallows it,
            // otherwise the arity check above already reported it. An unknown
            // named argument lands here too and was reported above.
            None if has_variadic && matches!(arg, CallArg::Positional(_)) => {
                let last = sig.params.len() - 1;
                (&sig.params[last], last)
            }
            None => continue,
        };
        // A `...name: T` slot is checked like any other: each argument it
        // takes is a `T`, and is named by its own position, not the slot's.
        let i = if p.variadic { pos } else { i };
        let expected = substitute(&fresh.rename(&p.ty), &subst, type_params);
        // As for a native: `nil` goes where the parameter takes it.
        if is_nullable(&expected) || is_any(&expected) {
            crate::table::allow_nil(value_expr);
        }
        if is_any(&expected) {
            continue;
        }
        let Some(found_ty) = infer_arg(value_expr, &expected, scope) else {
            continue;
        };
        if !type_params.is_empty() {
            unify(&expected, &found_ty, type_params, &mut subst);
        }
        let expected = substitute(&expected, &subst, type_params);
        if is_any(&expected) {
            continue;
        }
        // Pass-a-nullable-into-a-non-nullable-slot is rejected even when
        // the stripped bases match. `types_compatible` deliberately
        // strips `Nullable` on both sides (it's the structural compat
        // predicate), so the nullability check has to live here. Skip
        // when the expected slot is still a free generic parameter —
        // it can legitimately bind to a nullable type.
        if !is_unbound_type_param(&expected, type_params)
            && !is_nullable(&expected)
            && is_nullable(&found_ty)
        {
            errors.push(TypeCheckError::NativeArgTypeMismatch {
                callee: callee_display.to_string(),
                arg: i + 1,
                expected: type_to_string(&expected),
                found: type_to_string(&found_ty),
                span: to_source_span(value_expr.span.clone()),
            });
            continue;
        }
        // A table literal is checked entry-by-entry against the declared
        // shape instead of being inferred and compared whole — see
        // `check_table_literal_compat`. Runs after `unify` so a generic
        // slot still gets bound from the argument first, and is skipped
        // while the expected element type is still an unbound parameter.
        if !mentions_unbound_param(&expected, type_params)
            && check_table_literal_compat(&expected, value_expr, scope, errors)
        {
            continue;
        }
        // A user function's parameters are a coercing site — the
        // interpreter builds the declared class through `Assignable` when it
        // binds them, so accept a value the target converts from.
        if !compatible_under_sig_params(&expected, &found_ty, type_params)
            && !crate::coerce_sites::accepts(&expected, &found_ty)
        {
            errors.push(TypeCheckError::NativeArgTypeMismatch {
                callee: callee_display.to_string(),
                arg: i + 1,
                expected: type_to_string(&expected),
                found: type_to_string(&found_ty),
                span: to_source_span(value_expr.span.clone()),
            });
        }
    }

    // A method's own `<U: Named>` is an obligation on the caller exactly as
    // a free function's is.
    crate::bounds::check_satisfied(
        &sig.type_bounds,
        &sig.type_params,
        &fresh,
        &subst,
        call_span,
        errors,
    );
}

/// Resolve a semantic method's return type, substituting any generic type
/// parameters bound from the call's actual positional arguments. Non-generic
/// methods return their declared `return_ty` unchanged.
pub(crate) fn semantic_method_return(
    sig: &saule_semantic::MethodSig,
    args: &[CallArg],
    scope: &Scope,
) -> Option<Type> {
    semantic_method_return_expecting(sig, args, scope, None)
}

/// [`semantic_method_return`], knowing the type the result is headed for.
///
/// The arguments bind first, as they always have. `expected` then fills
/// only what they left unbound — see [`CALL_HINT`] for why the result is
/// sometimes the only place a parameter can be learned from, and
/// `instantiate_param_types_seeded` for why it must not go first: a seed
/// that won would hide a body whose annotation disagrees with where its
/// coroutine is going.
///
/// A lambda argument is then inferred again, *against* its slot as bound so
/// far, so `fn(co) … end` filling `fn(Yielder<T>) -> nil` once `T := integer`
/// types as `fn(Yielder<integer>) -> nil`.
pub(crate) fn semantic_method_return_expecting(
    sig: &saule_semantic::MethodSig,
    args: &[CallArg],
    scope: &Scope,
    expected: Option<&Type>,
) -> Option<Type> {
    let ret = sig.return_ty.clone()?;
    if sig.type_params.is_empty() {
        return Some(ret);
    }
    let fresh = Freshened::new(&sig.type_params);
    let mut subst: std::collections::HashMap<String, Type> = std::collections::HashMap::new();
    let positional: Vec<&Spanned<Expr>> = args
        .iter()
        .filter_map(|a| match a {
            CallArg::Positional(e) => Some(e),
            CallArg::Named { .. } => None,
        })
        .collect();
    for (p, arg_expr) in sig.params.iter().zip(positional.iter()) {
        if let Some(found_ty) = infer(arg_expr, scope) {
            unify(&fresh.rename(&p.ty), &found_ty, &fresh.params, &mut subst);
        }
    }
    if let Some(want) = expected {
        unify_any_fallback(&fresh.rename(&ret), want, &fresh.params, &mut subst);
    }
    let mut found: Vec<Option<Type>> = Vec::with_capacity(positional.len());
    for (p, arg_expr) in sig.params.iter().zip(positional.iter()) {
        let slot = substitute(&fresh.rename(&p.ty), &subst, &fresh.params);
        let found_ty =
            infer_lambda_expecting(arg_expr, &slot, scope).or_else(|| infer(arg_expr, scope));
        if let Some(found_ty) = &found_ty {
            unify(&fresh.rename(&p.ty), found_ty, &fresh.params, &mut subst);
        }
        found.push(found_ty);
    }
    // Whatever no argument pinned down, but some argument matched against
    // `any`, is `any` — see `unify_any_fallback`.
    for (p, found_ty) in sig.params.iter().zip(found.iter()) {
        if let Some(found_ty) = found_ty {
            unify_any_fallback(&fresh.rename(&p.ty), found_ty, &fresh.params, &mut subst);
        }
    }
    let resolved = substitute(&fresh.rename(&ret), &subst, &fresh.params);
    // A parameter the arguments never pinned down is unknown, not a
    // type. Returning the bare name would hand back the *callee's* `T`
    // for the caller to compare against its own — names that look equal
    // and mean nothing to each other. `instantiate_returns` filters the
    // same case for native signatures.
    if mentions_unbound_param(&resolved, &fresh.params) {
        return None;
    }
    Some(resolved)
}

pub(crate) fn report_if_nullable_receiver(
    obj: &Spanned<Expr>,
    member: &str,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    if let Some(ty) = infer(obj, scope)
        && is_nullable(&ty)
    {
        errors.push(TypeCheckError::NullableMemberAccess {
            ty: type_to_string(&ty),
            member: member.to_string(),
            span: to_source_span(obj.span.clone()),
        });
    }
}

/// Reject access to `local` (private) members from outside the owning class.
/// `self.foo` is allowed only when the *owning* class of `foo` is the class
/// currently being checked — a private field inherited from a parent is
/// **not** visible to the child.
pub(crate) fn report_if_private(
    obj: &Spanned<Expr>,
    member: &str,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    // Resolve the class name we're reading the member off:
    //   * `self.member` → the current class (lookup walks the parent chain).
    //   * `obj.member` where `obj` is an *instance* → infer the receiver type.
    //   * `Class.member` where the receiver is the class itself
    //     (e.g. `Bank.secret`) → use the ident directly.
    let class_name = match &obj.value {
        Expr::Self_ => match current_class() {
            Some(n) => n,
            None => return,
        },
        Expr::Ident(n) if with_classes(|reg| reg.contains_key(n)) => n.clone(),
        _ => match infer(obj, scope) {
            Some(ty) => match strip_nullable(ty) {
                Type::Named(n) => n,
                _ => return,
            },
            None => return,
        },
    };
    let Some((owning, is_private)) = lookup_member(&class_name, member) else {
        return;
    };
    if is_private && current_class().as_deref() != Some(owning.as_str()) {
        errors.push(TypeCheckError::PrivateMemberAccess {
            class: owning,
            member: member.to_string(),
            span: to_source_span(obj.span.end..obj.span.end + member.len() + 1),
        });
    }
}

/// Emit [`TypeCheckError::UnknownMember`] / [`UnknownEnumVariant`] when the
/// receiver's static type is a known class or enum but the member name
/// isn't present. Unknown receivers, generic params, primitives, and types
/// `infer` couldn't resolve are conservatively ignored so we don't generate
/// false positives.
pub(crate) fn report_if_unknown_member(
    obj: &Spanned<Expr>,
    member: &str,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
) {
    // `self.super(...)` is a magic parent-ctor delegation form, not a
    // real member access. Same for the bare-receiver counterpart.
    if member == "super" {
        return;
    }

    // Stdlib module access: `Table.insert`, `String.byte`, etc. The
    // module isn't a class or enum, so the class/enum dispatch below
    // would skip it silently. Catch typos like `Table.insertttt` here
    // by consulting the members registry (which knows both callable
    // sigs *and* value-only fields like `Math.pi`).
    //
    // Only when the name means the package's class here. The registry is
    // process-wide — a native package's static classes land in it the
    // moment the package is discovered, imported here or not — so a module's
    // own `enum Event` lost to a package's `Event` class: `Event.KeyPressed`
    // was looked up among the package's statics and reported missing. An
    // enum, or a class whose statics the registry does not list, is this
    // module's own and answers for its members below.
    if let Expr::Ident(n) = &obj.value
        && crate::sigs::is_module(n)
        && !with_enums(|r| r.contains_key(n))
        && !declared_here(n)
    {
        // Bare `Name.member` access. For real modules (`Table`, `Io`, …)
        // accept any member listed in the registry. For *value types*
        // (`File`) the registry holds instance methods, so bare static
        // access is always invalid — emit the diagnostic regardless.
        if crate::sigs::is_value_type(n) || !crate::sigs::has_member(n, member) {
            errors.push(TypeCheckError::UnknownMember {
                receiver: n.clone(),
                member: member.to_string(),
                span: to_source_span(obj.span.end..obj.span.end + member.len() + 1),
            });
        }
        return;
    }

    // Resolve the receiver to either:
    //   * an enum *class* (lookup the variant) — only via a bare Ident
    //     receiver, since `Color.Red` is the access path; OR
    //   * a regular class (lookup the member, walking inheritance).
    //
    // Receivers whose inferred type is an enum-valued local (e.g.
    // `local s: Status = Status.Alive` then `s.describe()`) intentionally
    // fall through: we don't yet track enum method names statically, so
    // emitting here would generate false positives.
    let (receiver_name, is_enum_class) = match &obj.value {
        Expr::Self_ => match current_class() {
            Some(n) => (n, false),
            None => return,
        },
        Expr::Ident(n) if with_classes(|r| r.contains_key(n)) => (n.clone(), false),
        Expr::Ident(n) if with_enums(|r| r.contains_key(n)) => (n.clone(), true),
        _ => match infer(obj, scope) {
            Some(ty) => match strip_nullable(ty) {
                Type::Named(n) => {
                    if with_classes(|r| r.contains_key(&n)) {
                        (n, false)
                    } else if crate::sigs::is_module(&n) {
                        // Native instance type (e.g. `File`) whose method
                        // set is recorded in the members registry. Catch
                        // typos like `file.readAll` here.
                        if !crate::sigs::has_member(&n, member) {
                            errors.push(TypeCheckError::UnknownMember {
                                receiver: n,
                                member: member.to_string(),
                                span: to_source_span(obj.span.end..obj.span.end + member.len() + 1),
                            });
                        }
                        return;
                    } else if let Some(b) = crate::state::type_param_bound(&n) {
                        // `<T: Named>` — the bound says what a `T` has, so
                        // the check runs against it and a member the bound
                        // does not declare is reported here rather than at
                        // run time.
                        (b.name, false)
                    } else if crate::state::is_type_param(&n) {
                        // An *unbounded* parameter. Nothing is known about
                        // it, so nothing can be read off it — this used to
                        // pass silently and fail when the call ran, with the
                        // blame landing inside the generic function rather
                        // than at the call that chose the type.
                        errors.push(TypeCheckError::MemberOnUnboundedTypeParam {
                            param: n,
                            member: member.to_string(),
                            span: to_source_span(obj.span.end..obj.span.end + member.len() + 1),
                        });
                        return;
                    } else {
                        // Enum-typed locals, primitives, etc.
                        return;
                    }
                }
                // A generic class's instance — `Box<integer>`,
                // `Coroutine<integer>` — has the members its class declares,
                // whatever it was instantiated with. This arm was missing,
                // so a typo on any generic instance went unreported until it
                // ran.
                Type::Generic(g) if with_classes(|r| r.contains_key(&g.name)) => {
                    (g.name.clone(), false)
                }
                _ => return,
            },
            None => return,
        },
    };

    if is_enum_class {
        let known = with_enums(|r| {
            r.get(&receiver_name)
                .is_some_and(|info| info.variants.contains_key(member))
        });
        if !known {
            errors.push(TypeCheckError::UnknownEnumVariant {
                enum_name: receiver_name,
                variant: member.to_string(),
                span: to_source_span(obj.span.end..obj.span.end + member.len() + 1),
            });
        }
    } else if lookup_member(&receiver_name, member).is_none()
        // An interface keeps its methods in its own registry, so a bound
        // like `<T: Named>` is answered here rather than by `lookup_member`.
        && saule_semantic::lookup_interface_method(&receiver_name, member).is_none()
    {
        errors.push(TypeCheckError::UnknownMember {
            receiver: receiver_name,
            member: member.to_string(),
            span: to_source_span(obj.span.end..obj.span.end + member.len() + 1),
        });
    }
}

/// Emit [`TypeCheckError::EnumVariantArity`] for `Enum.Variant(args)` calls
/// when the variant is a known tuple-style variant with a fixed arity.
pub(crate) fn report_if_enum_variant_arity(
    obj: &Spanned<Expr>,
    variant: &str,
    args: &[CallArg],
    errors: &mut Vec<TypeCheckError>,
    span: std::ops::Range<usize>,
) {
    let Expr::Ident(enum_name) = &obj.value else {
        return;
    };
    let Some(arity) = with_enums(|r| {
        r.get(enum_name)
            .and_then(|info| info.variants.get(variant).map(|v| v.arity()))
    }) else {
        return;
    };
    // Arity 0 means a bare/valued variant — those aren't constructed with
    // call syntax, but we'd still error elsewhere. Skip to avoid noise.
    if arity == 0 {
        return;
    }
    if args.len() != arity {
        errors.push(TypeCheckError::EnumVariantArity {
            enum_name: enum_name.clone(),
            variant: variant.to_string(),
            expected: arity,
            found: args.len(),
            span: to_source_span(span),
        });
    }
}

/// Check a call made *through a value* of function type — a parameter,
/// local or loop variable declared `fn(A, B) -> R` — rather than through
/// a name the checker can resolve to a declaration.
///
/// Nothing else covers this shape: `report_if_user_function_arity` looks
/// the name up in the top-level function table, and the native path
/// looks it up in the signature registry, so a callable *binding* fell
/// through both and its call was never checked at all — not arity, not
/// argument types. That is the hole that let
/// `fn map<T, U>(items: table<T>, f: fn(U) -> U)` apply `f` to a `T`
/// without complaint.
///
/// Deliberately narrow:
///
/// * Only the `Expr::Ident` callee shape. `obj.field(...)` parses as a
///   member call and is handled by the class-method paths above.
/// * Named arguments are skipped — a function *type* records no
///   parameter names, so a named argument can't be matched to a slot.
///   The runtime still rejects it.
pub(crate) fn report_if_function_value_call(
    callee: &Spanned<Expr>,
    args: &[CallArg],
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
    span: std::ops::Range<usize>,
) {
    let Expr::Ident(name) = &callee.value else {
        return;
    };
    // A local shadows a function or a native of the same name, so neither
    // of the paths for those has checked this call.
    let Some(ty) = scope.lookup(name) else {
        return;
    };
    let Type::Function {
        params: expected_params,
        ..
    } = strip_nullable(ty.clone())
    else {
        return;
    };
    if args.iter().any(|a| matches!(a, CallArg::Named { .. })) {
        return;
    }

    // A function type states its arity exactly — there are no defaults
    // and no variadic slot to write in one.
    if args.len() != expected_params.len() {
        errors.push(TypeCheckError::FunctionArity {
            callee: name.clone(),
            expected: expected_params.len(),
            found: args.len(),
            span: to_source_span(span),
        });
        return;
    }

    for (i, (arg, expected)) in args.iter().zip(expected_params.iter()).enumerate() {
        let CallArg::Positional(value_expr) = arg else {
            continue;
        };
        if is_any(expected) {
            continue;
        }
        let Some(found_ty) = infer_arg(value_expr, expected, scope) else {
            continue;
        };
        if !is_nullable(expected) && is_nullable(&found_ty) {
            errors.push(TypeCheckError::NativeArgTypeMismatch {
                callee: name.clone(),
                arg: i + 1,
                expected: type_to_string(expected),
                found: type_to_string(&found_ty),
                span: to_source_span(value_expr.span.clone()),
            });
            continue;
        }
        if !types_compatible(expected, &found_ty) {
            errors.push(TypeCheckError::NativeArgTypeMismatch {
                callee: name.clone(),
                arg: i + 1,
                expected: type_to_string(expected),
                found: type_to_string(&found_ty),
                span: to_source_span(value_expr.span.clone()),
            });
        }
    }
}

/// Emit [`TypeCheckError::FunctionArity`] for direct calls to top-level
/// user-defined functions when the supplied positional-argument count
/// can't match the declared signature.
pub(crate) fn report_if_user_function_arity(
    callee: &Spanned<Expr>,
    args: &[CallArg],
    type_args: Option<&TypeArgs>,
    scope: &Scope,
    errors: &mut Vec<TypeCheckError>,
    span: std::ops::Range<usize>,
) {
    let Expr::Ident(name) = &callee.value else {
        return;
    };
    // A local of that name is the one called (`report_if_function_value_call`
    // checks it), and so is the class's own static, checked as a method is.
    if scope.lookup(name).is_some() || own_static(&callee.value, scope).is_some() {
        return;
    }
    let Some(info) = funcs::lookup(name) else {
        return;
    };

    // Skip when any argument is named — those may legitimately fill in
    // defaults out of order. The runtime still validates names.
    if args.iter().any(|a| matches!(a, CallArg::Named { .. })) {
        return;
    }

    // Arity check. Either branch reports and returns on failure, so
    // reaching past this point means the count is good.
    let positional = args.len();
    if info.variadic {
        // With a variadic last param, `total - 1 - defaults` is the
        // minimum required positional count.
        let min_required = info.total.saturating_sub(1).saturating_sub(info.defaults);
        if positional < min_required {
            errors.push(TypeCheckError::FunctionArity {
                callee: name.clone(),
                expected: min_required,
                found: positional,
                span: to_source_span(span),
            });
            return;
        }
    } else {
        let min_required = info.total.saturating_sub(info.defaults);
        if positional < min_required || positional > info.total {
            errors.push(TypeCheckError::FunctionArity {
                callee: name.clone(),
                expected: info.total,
                found: positional,
                span: to_source_span(span),
            });
            return;
        }
    }

    // Argument-type validation. Mirrors `check_user_method_args` /
    // `check_native_args`: walks left-to-right, unifying generic type
    // parameters as we go, then checks each slot for compatibility.
    let fresh = Freshened::new(&info.type_params);
    let type_params = &fresh.params;
    // An explicit `<T, U>` binds the parameters up front; without one this is
    // empty and every parameter is inferred from the arguments as before.
    let mut subst = seed_explicit_type_args(type_args, name, &fresh, errors);

    // Which parameter each argument fills. Positional arguments still line up
    // by index — the rule only differs for a trailing block, which targets the
    // callback slot rather than its own position. Checking `f("x") do … end`
    // at index 1 when the block actually binds to the `fn` slot at index 2
    // reported a mismatch against the wrong parameter entirely.
    let param_slots = saule_ast::param_slots(&info.params);
    let slots = saule_ast::resolve_arg_slots(args, &param_slots);

    for (pos, (arg, slot)) in args.iter().zip(slots.iter()).enumerate() {
        let Some((p, i)) = slot
            .and_then(|s| info.params.get(s).map(|p| (p, s)))
            .or_else(|| {
                if info.variadic {
                    let last = info.params.len().checked_sub(1)?;
                    Some((&info.params[last], last))
                } else {
                    None
                }
            })
        else {
            break;
        };
        // A `...name: T` slot is checked like any other: each argument it
        // takes is a `T`, and is named by its own position, not the slot's.
        let i = if p.variadic { pos } else { i };
        let CallArg::Positional(value_expr) = arg else {
            continue;
        };
        let expected = substitute(&fresh.rename(&p.ty), &subst, type_params);
        // As for a native: `nil` goes where the parameter takes it.
        if is_nullable(&expected) || is_any(&expected) {
            crate::table::allow_nil(value_expr);
        }
        if is_any(&expected) {
            continue;
        }
        let Some(found_ty) = infer_arg(value_expr, &expected, scope) else {
            continue;
        };
        if !type_params.is_empty() {
            unify(&expected, &found_ty, type_params, &mut subst);
        }
        let expected = substitute(&expected, &subst, type_params);
        if is_any(&expected) {
            continue;
        }
        // Same rule, same reasoning, as `check_user_method_args` and
        // `check_native_args`: `types_compatible` is the *structural*
        // predicate and strips `Nullable` on both sides, so passing a `T?`
        // into a `T` slot has to be rejected here or not at all.
        //
        // This path — a direct call to a top-level `fn` — was the one place
        // the check was missing, which made every free function a hole in
        // null safety: `f(maybeNil)` type-checked and then failed at runtime
        // inside `f`, pointing at `f`'s body rather than at the call.
        if !is_unbound_type_param(&expected, type_params)
            && !is_nullable(&expected)
            && is_nullable(&found_ty)
        {
            errors.push(TypeCheckError::NativeArgTypeMismatch {
                callee: name.clone(),
                arg: i + 1,
                expected: type_to_string(&expected),
                found: type_to_string(&found_ty),
                span: to_source_span(value_expr.span.clone()),
            });
            continue;
        }
        // A top-level `fn`'s parameters are a coercing site too — same
        // rule, same reason, as the method path above.
        if !compatible_under_sig_params(&expected, &found_ty, type_params)
            && !crate::coerce_sites::accepts(&expected, &found_ty)
        {
            errors.push(TypeCheckError::NativeArgTypeMismatch {
                callee: name.clone(),
                arg: i + 1,
                expected: type_to_string(&expected),
                found: type_to_string(&found_ty),
                span: to_source_span(value_expr.span.clone()),
            });
        }
    }

    // Finally the obligations: `<T: Named>` means the type the arguments
    // just picked for `T` has to implement `Named`.
    crate::bounds::check_satisfied(
        &info.type_bounds,
        &info.type_params,
        &fresh,
        &subst,
        span,
        errors,
    );
}

// ──────────────────────────────────────────────────────────────────────────────
// Assignment compatibility — only flags the cases we can prove are wrong.
// ──────────────────────────────────────────────────────────────────────────────

/// Whether `name` is a class this module declares rather than the native
/// class of the same name in the process-wide signature table: it is in the
/// class registry, and none of its static methods are ones the table lists.
/// An imported native class is seeded into the registry too, but every one
/// of its statics is also in the table, which is what tells the two apart.
fn declared_here(name: &str) -> bool {
    with_classes(|r| {
        r.get(name).is_some_and(|info| {
            !info
                .methods
                .iter()
                .any(|(m, sig)| sig.is_static && crate::sigs::has_member(name, m))
        })
    })
}
