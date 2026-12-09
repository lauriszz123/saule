//! Statement nodes — everything that can appear in a block body.

use std::ops::Range;

use crate::{BinOp, Decl, Expr, Spanned, Type};

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// `local x: T = expr`
    Local {
        name: String,
        /// Byte range of the declaring identifier (`x` above) in the
        /// source. Used by tooling (hover, go-to-definition) to point
        /// at the binding name itself rather than the whole statement.
        name_span: Range<usize>,
        ty: Option<Type>,
        /// Byte range of the type ascription (`T` above), if one was
        /// written. Covers from the start of the type to the end of
        /// any trailing `?` suffix. `None` when the binding has no
        /// annotation.
        ty_span: Option<Range<usize>>,
        value: Option<Spanned<Expr>>,
        /// Written `const x: T = expr`: the name is bound once and never
        /// assigned again. Only the binding is fixed — a table or an
        /// instance it holds can still change. Nothing at runtime differs
        /// from a `local`; the checker refuses every later write.
        is_const: bool,
    },
    /// `local a: T, b: U = e1, e2` — parallel binding. Extra names are nil,
    /// extra values are dropped. Each entry is `(name, name_span, ty)`
    /// where `name_span` is the byte range of the declaring identifier,
    /// used by tooling (hover, go-to-definition, inlay hints).
    LocalMulti {
        names: Vec<(String, Range<usize>, Option<Type>)>,
        values: Vec<Spanned<Expr>>,
    },
    /// `lhs = rhs` (lhs is restricted to an assignable expression)
    Assign {
        target: Spanned<Expr>,
        value: Spanned<Expr>,
    },
    /// `a, b = e1, e2` — RHS is evaluated entirely before any assignment,
    /// so `a, b = b, a` swaps.
    AssignMulti {
        targets: Vec<Spanned<Expr>>,
        values: Vec<Spanned<Expr>>,
    },
    /// `lhs op= rhs` — compound assignment: `+=`, `-=`, `*=`, `/=`, `%=`,
    /// `^=`, `..=`. `op` is the underlying binary operator, so the result
    /// is whatever `lhs op rhs` produces, including through an `Op*`
    /// overload.
    ///
    /// This is a node of its own rather than parse-time sugar for
    /// `target = target op value` because the target must be evaluated
    /// exactly once: desugaring would call `f()` twice in `t[f()] += 1`
    /// and re-evaluate the receiver in `next().count += 1`.
    CompoundAssign {
        target: Spanned<Expr>,
        op: BinOp,
        value: Spanned<Expr>,
    },
    /// Expression used as a statement (typically a call).
    Expr(Spanned<Expr>),

    If {
        cond: Spanned<Expr>,
        then_block: Vec<Spanned<Stmt>>,
        elseifs: Vec<(Spanned<Expr>, Vec<Spanned<Stmt>>)>,
        else_block: Option<Vec<Spanned<Stmt>>>,
    },
    While {
        cond: Spanned<Expr>,
        body: Vec<Spanned<Stmt>>,
    },
    Repeat {
        body: Vec<Spanned<Stmt>>,
        cond: Spanned<Expr>,
    },
    /// `for i: integer = from to to [step step] do ... end`
    ForNumeric {
        var: String,
        var_ty: Option<Type>,
        from: Spanned<Expr>,
        to: Spanned<Expr>,
        step: Option<Spanned<Expr>>,
        body: Vec<Spanned<Stmt>>,
    },
    /// `for v: T in iter do ... end` or `for i: int, v: T in iter do ... end`
    ForIn {
        vars: Vec<(String, Option<Type>)>,
        iter: Spanned<Expr>,
        body: Vec<Spanned<Stmt>>,
    },

    Return(Vec<Spanned<Expr>>),
    Throw(Spanned<Expr>),
    /// `try … catch e: T … [catch f: U …] [finally …] end`
    ///
    /// Several clauses are tried in source order, so the first whose type
    /// matches the thrown value handles it — which is why the order is
    /// worth writing deliberately: `catch e: any` first would shadow every
    /// clause after it.
    Try {
        body: Vec<Spanned<Stmt>>,
        catches: Vec<CatchClause>,
        /// Runs on the way out however the `try` is left: normal
        /// completion, a clause that handled a throw, a throw nothing
        /// handled, or a `return` / `break` / `continue` from inside.
        finally: Option<Vec<Spanned<Stmt>>>,
    },

    Break,
    Continue,

    /// Nested declaration (function / class / interface / enum / import).
    Decl(Spanned<Decl>),

    /// A run of tokens that could not be parsed as a statement.
    ///
    /// The recovery counterpart of [`Expr::Error`] — see its documentation
    /// for the invariant. Its span covers the skipped tokens, so tooling can
    /// still tell "there is *something* here" apart from "the file ends".
    Error,
}

/// One `catch e: T … ` clause of a [`Stmt::Try`].
#[derive(Debug, Clone, PartialEq)]
pub struct CatchClause {
    /// The name the thrown value is bound to inside `body`.
    pub var: String,
    /// The type this clause handles. A value of any other type is left for
    /// the clauses after it, and then for the enclosing `try`.
    pub ty: Type,
    pub body: Vec<Spanned<Stmt>>,
    /// Byte range of the `catch` keyword through its binding, for
    /// diagnostics that point at the clause rather than the whole `try`.
    pub span: std::ops::Range<usize>,
}
