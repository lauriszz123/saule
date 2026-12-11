//! Expression-tree nodes: literals, operators, postfix chains, lambdas,
//! `match`, plus the function-parameter shape that lambdas and declarations
//! share.

use std::sync::Arc;

use crate::{Spanned, Stmt, Type};

/// One part of an [`Expr::Interpolated`] string.
#[derive(Debug, Clone, PartialEq)]
pub enum InterpPart {
    /// Text, with its escapes already applied.
    Text(String),
    /// `${expr}`, or `${expr:spec}` with the format after the `:`.
    Value {
        expr: Spanned<Expr>,
        /// A `String.format` specifier without its `%`: `.2f`, `05d`, `x`.
        spec: Option<Spanned<String>>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    // Literals
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    /// `"${name} has ${hp} HP"`: a quoted string with values in it, as text
    /// and values in order. A node of its own, not `..` chains: a value is
    /// rendered as text whatever its type's `OpConcat` says, a format
    /// (`${price:.2f}`) is checked against its value's type, and the
    /// formatter prints the literal back as it was written.
    Interpolated(Vec<InterpPart>),
    Nil,

    // Names
    Ident(String),
    Self_,

    // Operators
    Unary {
        op: UnaryOp,
        rhs: Box<Spanned<Expr>>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Spanned<Expr>>,
        rhs: Box<Spanned<Expr>>,
    },

    // Postfix
    /// `obj.name`
    Member {
        obj: Box<Spanned<Expr>>,
        name: String,
    },
    /// `obj?.name`
    SafeMember {
        obj: Box<Spanned<Expr>>,
        name: String,
    },
    /// `obj[index]`
    Index {
        obj: Box<Spanned<Expr>>,
        index: Box<Spanned<Expr>>,
    },
    /// `obj?[index]` — the index half of the safe chain. `nil` when `obj`
    /// is `nil`, and `obj[index]` otherwise, with `obj` evaluated once.
    ///
    /// A node of its own rather than sugar over [`Expr::Match`]: the
    /// formatter prints the tree back as source, so a desugared form would
    /// reformat `t?[i]` into a `match` nobody wrote.
    SafeIndex {
        obj: Box<Spanned<Expr>>,
        index: Box<Spanned<Expr>>,
    },
    /// `f(a, b, c)`
    Call {
        callee: Box<Spanned<Expr>>,
        args: Vec<CallArg>,
        /// Explicit type arguments — the `<integer>` in
        /// `filter<integer>(nums)`. `None` when the call site wrote none and
        /// every type parameter is inferred from the actual arguments.
        ///
        /// Boxed because it is the rare case: inline, its `Vec` + `Range`
        /// put 40 bytes into *every* `Expr` in every program, which
        /// `node_size.rs` exists to catch. Behind a pointer the common
        /// call pays 8 bytes and only a written `<...>` allocates.
        type_args: Option<Box<TypeArgs>>,
    },
    /// `x!`
    ForceUnwrap(Box<Spanned<Expr>>),

    /// `...args` — each element of a table passed as its own argument
    /// (#54). Only the last positional argument of a call, and only into
    /// the callee's own `...` parameter: the checker refuses it anywhere
    /// else, so no other pass meets one outside a call's argument list.
    Spread(Box<Spanned<Expr>>),

    /// `x as T` — one keyword, two readings, chosen by the operand's type.
    ///
    /// On an `any` (or a generic parameter) it is a **checked downcast**:
    /// the escape hatch from `any`, and the reason `any` can be sound —
    /// values enter freely, but nothing leaves without a runtime type
    /// test. Evaluates to `T?`, the value when it really is a `T` and
    /// `nil` otherwise, so it composes with the existing nullable
    /// machinery (`x as integer ?? 0`, `(x as integer)!`) instead of
    /// introducing a second failure mode.
    ///
    /// On a value whose type is already known it is a **conversion**:
    /// `10f as integer` truncates to `10`, `2 as float` widens to `2.0`,
    /// `n as string` renders. The pairs that convert are listed in
    /// `saule_typeck::casts`; anything not on that list is an error rather
    /// than a silent no-op, so a cast never lies about what it did.
    Cast {
        value: Box<Spanned<Expr>>,
        ty: Type,
        /// Which of the two readings this cast is, filled in by
        /// [`saule_typeck::resolve_casts`] once the operand's static type is
        /// known. The parser cannot decide it — see [`CastKind`].
        kind: CastKind,
    },

    /// `{a, b, c}` or `{name: "alice", "x y": 1, 42}` — array, map, and
    /// mixed table literals all share this single shape.
    /// `v is T`, and with `negated`, `v is not T` — whether the value is a
    /// `T` when the program runs. A boolean; the same test the checked
    /// reading of `as` makes, without handing the value back.
    Is {
        value: Box<Spanned<Expr>>,
        ty: Type,
        negated: bool,
    },

    Table(Vec<TableEntry>),

    // Lambdas
    Lambda {
        params: Vec<Param>,
        return_ty: Option<Type>,
        body: LambdaBody,
    },

    /// `match scrutinee case <pat> [when <guard>] then <expr-or-block> ... end`
    ///
    /// `match` is an expression: every arm evaluates to a value of the same
    /// type, and that's the value of the whole `match`. Used as a statement,
    /// the value is simply discarded. See the README for the full surface.
    Match {
        scrutinee: Box<Spanned<Expr>>,
        arms: Vec<MatchArm>,
    },

    /// `when(source):stage1(args):stage2(args)…` — colon-based piping
    /// ("Saule style"). Each stage is a free-function call where the
    /// previous stage's value is implicitly threaded in as the first
    /// argument. Lowering happens late (the typechecker and interpreter
    /// know how to walk a `Pipe`) so the formatter can round-trip the
    /// surface syntax faithfully.
    Pipe {
        source: Box<Spanned<Expr>>,
        stages: Vec<PipeStage>,
    },

    /// A hole where an expression was expected but could not be parsed.
    ///
    /// Only ever produced by [`saule_parser::parse_recover`], the error-
    /// recovering entry point the language server uses; the strict `parse`
    /// still returns `Err` for the same input, so no tree that reaches the
    /// typechecker or the interpreter contains one. Downstream passes treat
    /// it as "unknown" and stay silent — the parse error itself is already
    /// reported, and a second diagnostic on the same broken text is noise.
    ///
    /// Keeping the hole rather than dropping the enclosing statement is what
    /// lets `local pos = ` still bind `pos` for completion on the next line.
    Error,
}

impl Expr {
    /// The `self` in a `self.super` receiver.
    pub fn super_receiver(&self) -> Option<&Spanned<Expr>> {
        match self {
            Self::Member { obj, name } if name == "super" && matches!(obj.value, Self::Self_) => {
                Some(obj)
            }
            _ => None,
        }
    }
}

/// One `:name(args)` step inside an [`Expr::Pipe`] chain.
/// The `<T, U>` written at a call site.
///
/// Distinct from a declaration's type *parameters*: those introduce names,
/// these supply types for them. Kept as its own struct rather than a bare
/// `Vec<Type>` so the angle brackets carry a span — an arity complaint has to
/// point at the list, not at the call's arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeArgs {
    pub types: Vec<Type>,
    /// Span covering `<...>`, for diagnostics.
    pub span: std::ops::Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PipeStage {
    /// Free-function name invoked at this step. Resolved as a regular
    /// identifier (locals / globals / top-level `fn`).
    pub name: String,
    /// Extra positional/named arguments. The piped value is *prepended*
    /// to this list at call time, so the function's first parameter is
    /// always the upstream value.
    pub args: Vec<CallArg>,
    /// Explicit type arguments, as on a plain call: the `<integer>` in
    /// `:filter<integer>(x => x % 2 == 0)`. Boxed to match `Expr::Call`.
    pub type_args: Option<Box<TypeArgs>>,
    /// Span covering `:name(args)` for diagnostics.
    pub span: std::ops::Range<usize>,
}

/// One `case <pattern> [when <guard>] then <body>` clause inside a `match`.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub pattern: Spanned<Pattern>,
    /// Optional `when <expr>` guard — evaluated only after the pattern matches.
    pub guard: Option<Spanned<Expr>>,
    /// Arm body. Either a single expression (typical `case x then 1`) or a
    /// block of statements whose final value becomes the arm's value.
    pub body: MatchBody,
    pub span: std::ops::Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MatchBody {
    Expr(Spanned<Expr>),
    Block(Vec<Spanned<Stmt>>),
}

/// Patterns supported in `match` arms.
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    /// `_` — matches anything, binds nothing.
    Wildcard,
    /// Lowercase identifier — matches anything, binds the value under that
    /// name in the arm's scope.
    Bind(String),
    /// `nil` — matches only the nil value.
    Nil,
    /// Literal pattern: `1`, `"x"`, `true`, `false`.
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    /// Enum variant: `Status.Ok` or `Event.Click(x, y)`.
    Variant {
        enum_name: String,
        variant: String,
        /// Optional payload sub-patterns (empty when matching a bare variant).
        fields: Vec<Spanned<Pattern>>,
    },
    /// Tuple destructuring: `(q, r)` — bound positionally from a multi-return
    /// scrutinee.
    Tuple(Vec<Spanned<Pattern>>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CallArg {
    Positional(Spanned<Expr>),
    Named { name: String, value: Spanned<Expr> },
}

impl CallArg {
    /// Whether this argument has the shape a **trailing block** desugars to:
    /// a positional, block-bodied lambda.
    ///
    /// `f(a) do … end` is sugar for `f(a, fn() … end)` — the parser produces
    /// the same tree for both, so this is a shape test, not a flag. Only the
    /// *final* argument of a call is a trailing block; see
    /// [`resolve_arg_slots`] for the binding rule that follows from it.
    pub fn is_trailing_block(&self) -> bool {
        matches!(
            self,
            CallArg::Positional(e)
                if matches!(&e.value, Expr::Lambda { body: LambdaBody::Block(_), .. })
        )
    }
}

/// One of the callee's parameters, in the shape slot resolution needs: the
/// name a named argument matches on, whether the declared type can hold a
/// function — which is what the trailing-block rule targets — and whether
/// a call must fill it.
#[derive(Debug, Clone, Copy)]
pub struct ParamSlot<'a> {
    pub name: &'a str,
    pub takes_function: bool,
    /// No default, not nullable, not variadic: a call that leaves it empty
    /// is wrong. Only known for a declared parameter ([`ParamSlot::of`]).
    pub required: bool,
}

impl<'a> ParamSlot<'a> {
    pub fn new(name: &'a str, ty: &Type) -> Self {
        Self {
            name,
            takes_function: type_holds_function(ty),
            required: false,
        }
    }

    /// A declared parameter, with whether a call must fill it.
    pub fn of(param: &'a Param) -> Self {
        Self {
            name: &param.name,
            takes_function: type_holds_function(&param.ty),
            required: param.default.is_none()
                && !param.variadic
                && !matches!(param.ty, Type::Nullable(_)),
        }
    }

    /// A parameter whose declared type isn't available — native signatures
    /// record names without types. Falls back to "last parameter".
    pub fn untyped(name: &'a str) -> Self {
        Self {
            name,
            takes_function: false,
            required: false,
        }
    }
}

/// The slots of a declared parameter list, in declaration order.
pub fn param_slots(params: &[Param]) -> Vec<ParamSlot<'_>> {
    params.iter().map(ParamSlot::of).collect()
}

/// Whether a declared type can hold a function value: `fn(…) -> R`, or that
/// made nullable.
///
/// `any` is deliberately excluded. It holds a function too, but it holds
/// everything else as well, so treating it as a callback slot would make the
/// trailing block land somewhere the author never pointed it.
pub fn type_holds_function(ty: &Type) -> bool {
    match ty {
        Type::Function { .. } => true,
        Type::Nullable(inner) => type_holds_function(inner),
        _ => false,
    }
}

/// The parameter a trailing block binds to: the **last function-typed
/// parameter no other argument claimed**, falling back to the last parameter.
///
/// `claimed` reports whether the argument list already filled slot `i` by
/// position or by name.
///
/// Targeting the last *function-typed* free slot rather than the last slot
/// outright is what makes the form work when a non-callback parameter trails
/// the callback:
///
/// ```text
/// fn init(label: string = "", onSelected: fn() -> nil = () => nil, enabled: boolean = true)
///
/// MenuItem("Open") do … end     -- block → `onSelected`, `enabled` defaults
/// ```
///
/// Binding to `enabled` there puts a function in a `boolean` and leaves the
/// callback at its default — the call reads as a type mismatch and, worse,
/// silently does nothing at runtime.
///
/// The "no other argument claimed" half keeps a fully-supplied call honest:
/// in `MenuItem("Open", true) do … end` the positional `true` already owns
/// `onSelected`, so the block falls through to the last parameter and the
/// mismatch is reported rather than papered over. The same fallback is what
/// makes `view(body: f) do … end` a reportable duplicate.
pub fn trailing_block_slot(
    params: &[ParamSlot<'_>],
    claimed: impl Fn(usize) -> bool,
) -> Option<usize> {
    slot_for_trailing_block(params.len(), |i| params[i].takes_function && !claimed(i))
}

/// [`trailing_block_slot`] against a declared parameter list, without building
/// the intermediate [`ParamSlot`] vector — the interpreter binds arguments on
/// every call.
pub fn trailing_block_param(params: &[Param], claimed: impl Fn(usize) -> bool) -> Option<usize> {
    slot_for_trailing_block(params.len(), |i| {
        type_holds_function(&params[i].ty) && !claimed(i)
    })
}

/// The trailing-block rule itself, stated once: last free function-typed
/// slot, else last slot.
fn slot_for_trailing_block(len: usize, is_target: impl Fn(usize) -> bool) -> Option<usize> {
    (0..len)
        .rev()
        .find(|&i| is_target(i))
        .or_else(|| len.checked_sub(1))
}

/// Resolve which parameter slot each call argument fills.
///
/// Positional arguments consume slots left to right; a named argument targets
/// the slot carrying its name. The one exception is a **trailing block** — the
/// final argument when it is a positional block-bodied lambda, which is what
/// `f(x) do … end` produces. It binds to the slot [`trailing_block_slot`]
/// picks, wherever the arguments before it landed, and it is the only
/// positional argument allowed to follow named ones.
///
/// Binding to the callback slot rather than to the next free slot is what
/// makes the form work with defaults in between:
///
/// ```text
/// fn panel(title: string, spacing: integer = 0, body: fn() -> nil) -> nil
///
/// panel(title: "Stats") do … end     -- block → `body`, `spacing` defaults
/// panel("Stats", 2) do … end         -- block → `body`, spacing → 2
/// ```
///
/// Filling the next free slot would put the block in `spacing` and report
/// `body` as missing. Swift and Kotlin resolve trailing closures the same way.
///
/// `params` is the callee's parameter list in declaration order. A slot
/// past its end, or a name matching no parameter, yields `None` — reporting
/// arity, duplicate and unknown-name errors is the caller's job. In particular
/// a trailing block can land on a slot a named argument already claimed
/// (`view(body: f) do … end`), which is a duplicate for the caller to report.
pub fn resolve_arg_slots(args: &[CallArg], params: &[ParamSlot<'_>]) -> Vec<Option<usize>> {
    let trailing = args
        .len()
        .checked_sub(1)
        .filter(|&i| args[i].is_trailing_block());

    // First pass: everything but the trailing block, which needs to know
    // which slots the rest of the call already claimed.
    let mut next = 0usize;
    let mut slots: Vec<Option<usize>> = args
        .iter()
        .enumerate()
        .map(|(idx, a)| match a {
            _ if Some(idx) == trailing => None,
            CallArg::Named { name, .. } => params.iter().position(|p| p.name == name.as_str()),
            CallArg::Positional(_) => {
                let i = next;
                next += 1;
                (i < params.len()).then_some(i)
            }
        })
        .collect();

    if let Some(idx) = trailing {
        // The slot its position gives it, when that is a function the call
        // must pass: `C("x", fn() … end)` against
        // `fn init(label, onPressed: fn() -> nil, menu: (fn() -> …)? = nil)`
        // fills `onPressed`. The rule below would bind `menu` and leave
        // `onPressed` empty, so this only changes calls that were wrong.
        let own = (next < params.len()
            && params[next].required
            && params[next].takes_function
            && !slots.contains(&Some(next)))
        .then_some(next);
        slots[idx] = own.or_else(|| trailing_block_slot(params, |i| slots.contains(&Some(i))));
    }
    slots
}

/// One entry inside a `{ ... }` table literal.
///
/// * `Positional` — appended to the array part with successive 1-based keys.
/// * `Field` — written into the map part. Both `name: expr` and `"text": expr`
///   parse the key into a `Spanned<Expr::Str>`; arbitrary computed keys are
///   not currently exposed in the surface but the shape leaves room for them.
#[derive(Debug, Clone, PartialEq)]
pub enum TableEntry {
    Positional(Spanned<Expr>),
    Field {
        key: Spanned<Expr>,
        value: Spanned<Expr>,
    },
}

/// The body of a lambda expression.
///
/// Held behind `Arc` rather than `Box`/`Vec` because evaluating a lambda
/// expression builds a runtime function object from this body, and a lambda
/// written inside a loop is evaluated once per iteration. Sharing means
/// that's a refcount bump instead of a deep copy of the whole body.
#[derive(Debug, Clone, PartialEq)]
pub enum LambdaBody {
    Expr(Arc<Spanned<Expr>>),
    Block(Arc<[Spanned<Stmt>]>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,  // `-x`
    Not,  // `not x`
    Len,  // `#x`
    BNot, // `~x` — bitwise complement
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    // Arithmetic
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    // Bitwise. Integer-only, Lua 5.3 spellings — except that `^` is already
    // exponentiation here (Lua 5.1 style), which is why `~` carries xor.
    BAnd, // `&`
    BOr,  // `|`
    BXor, // `~`
    Shl,  // `<<`
    Shr,  // `>>`
    // Comparison
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    // Logical (short-circuit)
    And,
    Or,
    // Strings
    Concat,
    // Null-coalescing
    Coalesce,
}

/// Function/method/lambda parameter.
///
/// Shared between [`Expr::Lambda`], [`crate::Decl::Function`], [`crate::Method`],
/// and [`crate::EnumVariant::Tuple`] payloads.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub ty: Type,
    pub default: Option<Spanned<Expr>>,
    pub variadic: bool,
    pub span: std::ops::Range<usize>,
}

/// Which reading an [`Expr::Cast`] carries, once the checker has seen the
/// operand's static type.
///
/// The parser cannot tell these apart — `x as integer` is the same three
/// tokens whether `x` is an `any` being probed or a `float` being
/// truncated — and the runtime cannot either, because both readings can
/// meet the very same value. A `3.9` reached through an `any` must stay
/// `nil` (the type test failed; `any` stays honest), while a `3.9` whose
/// type was known must become `3`. So the decision is recorded here, by
/// the one pass that knows both types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CastKind {
    /// Not yet resolved. Runs as [`Checked`](CastKind::Checked) so a tree
    /// that never met the typechecker keeps the older, conservative
    /// meaning instead of converting something behind the user's back.
    #[default]
    Unresolved,
    /// Runtime type test against `T`, yielding the value or `nil`.
    Checked,
    /// Value conversion into `T`, per `saule_typeck::casts`.
    Convert,
}
