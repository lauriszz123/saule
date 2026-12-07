//! The published type table (`VM_DESIGN.md` §21.1 item 0.5).
//!
//! Today `check` computes a type for most expressions, uses it for one
//! diagnostic, and throws it away. The bytecode compiler needs exactly that
//! information and cannot recompute it — choosing `ADDI` over `ARITHX` *is*
//! the question "did the checker prove both operands are integers?".
//!
//! ## How it is collected
//!
//! Recording hangs off [`infer`](crate::expr::infer) rather than a second
//! pass. `check_stmt` / `check_expr` are plain recursive walks with no
//! context parameter, and the crate already keeps `CURRENT_CLASS`,
//! `RETURN_TY` and friends in thread-locals for that reason — a thread-local
//! sink is consistent with that, and it avoids threading a `&mut TypeTable`
//! through every signature in the crate.
//!
//! The sink is `None` during a plain [`check`](crate::check), so the
//! ordinary path — which the language server runs on every keystroke — pays
//! one thread-local read per `infer` call and allocates nothing.
//!
//! ## What it does *not* contain
//!
//! Coverage is partial by construction. `infer` is documented as
//! "intentionally partial", and it only runs on nodes the checker had a
//! reason to ask about. **Every missing entry is an opcode that degrades to
//! its dynamic form, never a miscompile** — which is why the table is
//! allowed to ship incomplete, and why [`crate::coverage`] exists to say how
//! incomplete.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use saule_ast::{Expr, NodeId, Spanned, Type};

/// Inferred type per AST node, keyed by [`NodeId`], and the table reads
/// that may answer `nil`.
///
/// It reads as the map it was (`get`, `len`, `iter`), with one set beside
/// it. See [`TypeTable::nil_ok`].
#[derive(Debug, Default, Clone)]
pub struct TypeTable {
    types: HashMap<NodeId, Type>,
    nil_ok: HashSet<NodeId>,
}

impl TypeTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the table read `id` (`t[k]`, `t.name`) is somewhere a `nil`
    /// is an answer: under `??`, `!`, `?.`, `== nil`, a condition, or in a
    /// slot whose type is nullable.
    ///
    /// **The other way round from the types.** A missing type is an opcode
    /// that degrades to its dynamic form; a missing mark is a read that
    /// fails on a key the table does not have, which is the sound reading:
    /// the checker gave that read the element type, and the element type
    /// has no `nil` in it.
    pub fn nil_ok(&self, id: NodeId) -> bool {
        self.nil_ok.contains(&id)
    }
}

impl std::ops::Deref for TypeTable {
    type Target = HashMap<NodeId, Type>;

    fn deref(&self) -> &Self::Target {
        &self.types
    }
}

impl std::ops::DerefMut for TypeTable {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.types
    }
}

thread_local! {
    /// `Some` only while `check_with_types` is running.
    static SINK: RefCell<Option<TypeTable>> = const { RefCell::new(None) };
}

/// Record `ty` for `id`.
///
/// **Last write wins.** A node can be inferred more than once — flow
/// narrowing re-infers an identifier inside a proven-non-nil branch, for
/// instance — and the later answer is the narrower one, which is the more
/// useful of the two. Nodes carrying [`NodeId::NONE`] are dropped rather
/// than colliding on a shared key; that only happens for a tree that never
/// went through `saule_ast::assign_ids`.
#[inline]
pub(crate) fn record(id: NodeId, ty: &Type) {
    if id.is_none() {
        return;
    }
    SINK.with(|s| {
        if let Some(table) = s.borrow_mut().as_mut() {
            table.insert(id, ty.clone());
        }
    });
}

/// Say that the table read `e` may answer `nil`: what is around it takes one.
///
/// Looks through the operators that hand one of their operands on as their
/// own value, so `(a[k] or b[k]) ?? d` marks both reads. Anything that is
/// not a read is left alone, and a read of something other than a table
/// has no use for the mark.
pub(crate) fn allow_nil(e: &Spanned<Expr>) {
    use saule_ast::BinOp;
    match &e.value {
        Expr::Index { .. } | Expr::Member { .. } => {
            if e.id.is_none() {
                return;
            }
            SINK.with(|s| {
                if let Some(table) = s.borrow_mut().as_mut() {
                    table.nil_ok.insert(e.id);
                }
            });
        }
        Expr::Binary {
            op: BinOp::Or | BinOp::And | BinOp::Coalesce,
            lhs,
            rhs,
        } => {
            allow_nil(lhs);
            allow_nil(rhs);
        }
        _ => {}
    }
}

/// Install an empty sink for the duration of a check, returning whatever was
/// there before so nested checks restore it.
pub(crate) fn begin() -> Option<TypeTable> {
    SINK.with(|s| s.borrow_mut().replace(TypeTable::new()))
}

/// Take the collected table back out and restore `previous`.
pub(crate) fn end(previous: Option<TypeTable>) -> TypeTable {
    SINK.with(|s| std::mem::replace(&mut *s.borrow_mut(), previous))
        .unwrap_or_default()
}
