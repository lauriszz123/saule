//! Expression typing rules shared by the LSP's two walkers.
//!
//! Hover ([`crate::hover::walker`]) and inlay hints ([`crate::server::inlay`])
//! both answer "what type does this expression produce?", and both used to
//! answer it with their own copy of the rules. The copies drifted from each
//! other and from the checker: `a ?? b` kept a nullability the checker
//! strips, `a or b` reported `boolean` where the checker reports an operand
//! type, `-x` skipped the nullable strip, and neither consulted operator
//! overloads at all — so a class overloading `OpConcat` was labelled
//! `string` and a `Matrix * Vector -> Vector` was labelled `Matrix`.
//!
//! These rules live here once, and both walkers reach them through
//! [`TypeSource`]. The authority is `saule_typeck`'s own `infer`: each
//! function below mirrors its corresponding arm, and the overload lookups
//! call straight into [`saule_typeck::ops`] rather than re-deriving it.
//!
//! **The fallback.** Where the diagnostics pass checked the same text, the
//! walkers read the checker's own types first (see [`crate::checked`]);
//! these rules answer only what that leaves: a file that did not parse
//! cleanly, text edited since the last check, and the expressions the
//! checker did not type.
//!
//! One deliberate difference from the checker: where `infer` must return
//! *some* type and falls back to `any`, these return `None`. The checker
//! has to type every expression; a walker may decline, and no hint beats a
//! hint reading `: any` — the same "rather skip than mislead" rule the
//! inlay module documents.

use saule_ast::{BinOp, CallArg, Expr, PipeStage, Type, UnaryOp};
use saule_typeck::sigs::NativeSig;

/// What the shared rules need from a walker: the walker's own recursive
/// inference, plus the two lookups a pipeline stage resolves through.
pub(crate) trait TypeSource {
    /// The walker's own `infer` — recursion re-enters the caller so its
    /// local scope, class registry and lambda handling still apply.
    fn type_of(&self, expr: &Expr) -> Option<Type>;

    /// Signature for a pipeline stage's free function: the module's own
    /// top-level `fn`s first, then the native signature table.
    fn stage_sig(&self, name: &str) -> Option<NativeSig>;

    /// Inferred types of a call's positional arguments, in declaration
    /// order, with `None` where inference failed.
    fn arg_types(&self, args: &[CallArg]) -> Vec<Option<Type>>;
}

fn strip_nullable(ty: Type) -> Type {
    match ty {
        Type::Nullable(inner) => *inner,
        other => other,
    }
}

fn is_nullable(ty: &Type) -> bool {
    match ty {
        Type::Nullable(_) => true,
        Type::Named(n) => n == "nil",
        _ => false,
    }
}

fn named(n: &str) -> Option<Type> {
    Some(Type::Named(n.into()))
}

/// Type of `op rhs`.
///
/// An `OpNeg` / `OpLen` / `OpBNot` overload names its own result and wins;
/// otherwise `-x` keeps the operand's type (with any nullability stripped,
/// as the checker does), `#x` counts, `~x` is an integer bit pattern, and
/// `not x` is a boolean.
pub(crate) fn unary_type<S: TypeSource + ?Sized>(cx: &S, op: UnaryOp, rhs: &Expr) -> Option<Type> {
    let rhs_ty = cx.type_of(rhs);
    if let Some(ty) = rhs_ty
        .as_ref()
        .and_then(|t| saule_typeck::ops::overload_unary_result(op, t))
    {
        return Some(ty);
    }
    match op {
        UnaryOp::Neg => rhs_ty.map(strip_nullable),
        UnaryOp::Len | UnaryOp::BNot => named("integer"),
        UnaryOp::Not => named("boolean"),
    }
}

/// Type of `lhs op rhs`, mirroring `saule_typeck`'s `infer`.
pub(crate) fn binary_type<S: TypeSource + ?Sized>(
    cx: &S,
    op: BinOp,
    lhs: &Expr,
    rhs: &Expr,
) -> Option<Type> {
    match op {
        // `lhs ?? rhs` drops the left side's nullability — that is the
        // whole point of the operator — and is nullable again only when
        // the *fallback* is.
        BinOp::Coalesce => match (cx.type_of(lhs), cx.type_of(rhs)) {
            (Some(lt), Some(rt)) => {
                let base = strip_nullable(lt);
                Some(if is_nullable(&rt) {
                    Type::Nullable(Box::new(base))
                } else {
                    base
                })
            }
            (Some(lt), None) => Some(strip_nullable(lt)),
            (None, Some(rt)) => Some(rt),
            (None, None) => None,
        },

        BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
            named("boolean")
        }

        // Lua semantics: `and` / `or` evaluate to one of their *operands*,
        // not to a boolean. `local name = maybe ?? nil or "default"` is a
        // string, and labelling it `boolean` contradicts the checker.
        // Operands that disagree are a genuine union — decline rather than
        // pick a side.
        BinOp::And | BinOp::Or => match (cx.type_of(lhs), cx.type_of(rhs)) {
            (Some(lt), Some(rt)) => {
                let (lb, rb) = (strip_nullable(lt), strip_nullable(rt));
                (lb == rb).then_some(lb)
            }
            _ => None,
        },

        // `..` yields whatever an `OpConcat` overload returns, and a plain
        // `string` otherwise.
        BinOp::Concat => overload(cx, op, lhs).or_else(|| named("string")),

        // Arithmetic dispatches on the left operand's overload, else takes
        // whichever side we can type.
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow => {
            // Asked once: `a + b + c` nests to the left, so asking twice per
            // level doubles the work for every term.
            let lhs_ty = cx.type_of(lhs);
            lhs_ty
                .as_ref()
                .and_then(|t| saule_typeck::ops::overload_binary_result(op, t))
                .or(lhs_ty)
                .or_else(|| cx.type_of(rhs))
        }

        // Bitwise operands and results are both `integer`, so unlike
        // arithmetic there is no operand kind to follow.
        BinOp::BAnd | BinOp::BOr | BinOp::BXor | BinOp::Shl | BinOp::Shr => {
            overload(cx, op, lhs).or_else(|| named("integer"))
        }
    }
}

fn overload<S: TypeSource + ?Sized>(cx: &S, op: BinOp, lhs: &Expr) -> Option<Type> {
    saule_typeck::ops::overload_binary_result(op, &cx.type_of(lhs)?)
}

/// Type produced by a `when(source):a():b()` chain.
///
/// Each stage is an ordinary call with the piped value spliced in as
/// argument 0, so threading the value type through the chain is what binds
/// each stage's type parameters from what actually reaches it. Reading the
/// last stage's declared return alone reports its own parameter name
/// (`table<U>`), which is not a type the reader can act on.
///
/// `None` at any stage — an unresolvable stage name, or a type parameter
/// nothing pinned down — makes the whole chain unknown.
pub(crate) fn pipe_type<S: TypeSource + ?Sized>(
    cx: &S,
    source: &Expr,
    stages: &[PipeStage],
) -> Option<Type> {
    let mut current = cx.type_of(source);
    for stage in stages {
        let sig = cx.stage_sig(&stage.name)?;
        let arg_types = cx.arg_types(&stage.args);
        current = saule_typeck::sigs::instantiate_pipe_stage(&sig, current, &arg_types);
    }
    current
}

/// The type each stage's *explicit* arguments are expected to have, one
/// list per stage of the chain.
///
/// Threading the value type through the chain is what makes these
/// concrete: `when(nums):filter(x => …)` binds `T := integer` from the
/// piped `table<integer>`, so the predicate slot expects
/// `fn(integer) -> boolean` — and that is where the untyped `x` gets its
/// type. Mirrors what the checker does in `check_pipe`, so hover reports
/// the type the body is actually checked against.
pub(crate) fn pipe_stage_expectations<S: TypeSource + ?Sized>(
    cx: &S,
    source: &Expr,
    stages: &[PipeStage],
) -> Vec<Vec<Option<Type>>> {
    let mut current = cx.type_of(source);
    let mut out = Vec::with_capacity(stages.len());
    for stage in stages {
        let Some(sig) = cx.stage_sig(&stage.name) else {
            // Chain broken — no expectations from here on.
            out.resize(stages.len(), Vec::new());
            return out;
        };
        let arg_types = cx.arg_types(&stage.args);
        out.push(saule_typeck::sigs::instantiate_pipe_stage_params(
            &sig,
            current.clone(),
            &arg_types,
        ));
        current = saule_typeck::sigs::instantiate_pipe_stage(&sig, current, &arg_types);
    }
    out
}

/// Fill in a lambda's untyped parameters from the function type its slot
/// expects.
///
/// An omitted parameter type parses as `any`, and the target's function
/// type is the only place the real one can come from. An explicit
/// annotation on the lambda always wins — same rule the checker applies.
pub(crate) fn refine_lambda_params(
    params: &[saule_ast::Param],
    expected: Option<&Type>,
) -> Vec<saule_ast::Param> {
    let Some(Type::Function { params: want, .. }) = expected else {
        return params.to_vec();
    };
    params
        .iter()
        .enumerate()
        .map(|(i, p)| match want.get(i) {
            Some(t) if matches!(&p.ty, Type::Named(n) if n == "any") => saule_ast::Param {
                ty: t.clone(),
                ..p.clone()
            },
            _ => p.clone(),
        })
        .collect()
}

/// The signature of a function the semantic pass knows by this local name,
/// which is how an imported function is reached: its body is in another file.
pub(crate) fn imported_sig(name: &str) -> Option<saule_typeck::sigs::NativeSig> {
    let sig = saule_semantic::lookup_function(name)?;
    Some(saule_typeck::sigs::NativeSig {
        type_params: sig.type_params,
        bounds: Vec::new(),
        params: sig.params.into_iter().map(|p| p.ty).collect(),
        variadic: None,
        returns: sig.return_ty.into_iter().collect(),
    })
}

/// What each variable of `for a, b in iter` binds, for as many as are known.
///
/// A table yields its value to one variable and key then value to two. A step
/// closure yields what it returns, without the `nil` that ends the loop. A
/// class yields what its `Iterable<T>` or `Iterable2<K, V>` says.
pub(crate) fn loop_binding_types(iter: Option<Type>, vars: usize) -> Vec<Type> {
    let iter = match iter {
        Some(Type::Nullable(inner)) => *inner,
        Some(t) => t,
        None => return Vec::new(),
    };
    match iter {
        Type::Table { key, value } if vars >= 2 => vec![
            key.map_or_else(|| Type::Named("integer".into()), |k| *k),
            *value,
        ],
        Type::Table { value, .. } => vec![*value],
        Type::Function { ret, .. } => match *ret {
            Type::Tuple(parts) => parts.into_iter().map(without_nil).collect(),
            other => vec![without_nil(other)],
        },
        Type::Named(class) => class_iteration(&class, &[], vars, 0),
        Type::Generic(g) => class_iteration(&g.name, &g.args, vars, 0),
        _ => Vec::new(),
    }
}

fn without_nil(ty: Type) -> Type {
    match ty {
        Type::Nullable(inner) => *inner,
        other => other,
    }
}

fn class_iteration(class: &str, args: &[Type], vars: usize, depth: usize) -> Vec<Type> {
    let Some(info) = saule_semantic::with_classes(|reg| reg.get(class).cloned()) else {
        return Vec::new();
    };
    if depth > 32 {
        return Vec::new();
    }
    let wanted = if vars >= 2 { "Iterable2" } else { "Iterable" };
    let bind = |ty: &Type| saule_semantic::substitute_type_params(ty, &info.type_params, args);
    for (name, given) in info.implements.iter().zip(&info.implements_args) {
        if name == wanted && !given.is_empty() {
            return given.iter().map(bind).collect();
        }
    }
    if let Some(parent) = &info.parent {
        let parent_args: Vec<Type> = info.parent_args.iter().map(bind).collect();
        let inherited = class_iteration(parent, &parent_args, vars, depth + 1);
        if !inherited.is_empty() {
            return inherited;
        }
    }
    // `implements Iterable` with no arguments: the method says what it yields.
    match saule_semantic::lookup_method(class, "iter").and_then(|sig| sig.return_ty) {
        Some(step) => loop_binding_types(Some(bind(&step)), vars),
        None => Vec::new(),
    }
}
