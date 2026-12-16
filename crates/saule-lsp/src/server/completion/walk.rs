//! Locating the cursor and deciding what kind of completion the
//! position calls for (member access, type position, import name,
//! or a bare identifier).

use saule_ast::{
    CallArg, ClassMember, Decl, EnumVariant, Expr, LambdaBody, MatchBody, Module, Param, Spanned,
    Stmt, Type,
};

use super::*;
use crate::checked::ExprTypes;

mod module_vars;

/// A binding visible at the caret.
pub(crate) struct Visible {
    pub(crate) name: String,
    /// Declared type, when the binding was annotated.
    pub(crate) ty: Option<Type>,
    /// Initialiser expression, kept so an un-annotated `local p = Player(…)`
    /// can still be resolved — type annotations are optional in Saule, so
    /// relying on `ty` alone would miss most real code.
    pub(crate) init: Option<Expr>,
    pub(crate) kind: &'static str,
}

/// The block a statement position sits directly inside, which decides
/// which keywords can continue or close it.
///
/// `else` is only a word inside an `if`, `until` only inside a `repeat`,
/// `catch` only inside a `try`. Offering them from the flat statement list
/// would put them everywhere they are invalid; leaving them out, as it did,
/// means the block keywords are the one part of the language completion
/// never helps with — and they are among the most-typed words in it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Block {
    /// The module's top level, closed by nothing.
    Module,
    /// An `if` or `elseif` branch: both `elseif` and `else` may still follow.
    IfBranch,
    /// A `repeat` body, closed by `until` rather than `end`.
    Repeat,
    /// A `try` body, which continues into its `catch`.
    Try,
    /// Everything else that `end` closes — `else`, a loop body, a `catch`,
    /// a function, a method, a `match` arm.
    Ended,
}

impl Block {
    /// The keywords that can be written where this block's statements go,
    /// each with what it does to the block.
    pub(crate) fn keywords(self) -> &'static [(&'static str, &'static str)] {
        const CONT: &str = "continues this block";
        const CLOSE: &str = "closes this block";
        match self {
            Block::Module => &[],
            Block::IfBranch => &[("elseif", CONT), ("else", CONT), ("end", CLOSE)],
            Block::Repeat => &[("until", CLOSE)],
            Block::Try => &[("catch", CONT)],
            Block::Ended => &[("end", CLOSE)],
        }
    }
}

pub(crate) enum Ctx {
    /// `receiver.<caret>` — the receiver expression, and the type the
    /// checker gave it where it checked this text (#87).
    Member(Spanned<Expr>, Option<Type>),
    /// A type annotation or return type.
    TypeName,
    /// `class Foo extends <caret>` — a base class. `exclude` holds the names
    /// that would close a cycle in the inheritance chain.
    BaseClass { exclude: Vec<String> },
    /// `class Foo implements <caret>` or `interface Foo extends <caret>` —
    /// interfaces, minus the ones already named in the header.
    Interfaces { exclude: Vec<String> },
    /// A value position. `stmt_start` is true when the caret begins a
    /// statement, which is the only place statement keywords make sense.
    Value { stmt_start: bool },
    /// A class body, where a member is beginning. The modifiers already
    /// written are excluded — `static <caret>` has no second `static` to
    /// offer.
    ClassMember {
        is_static: bool,
        is_private: bool,
        is_const: bool,
    },
    /// `export <caret>` — only the four declaration keywords `export` can
    /// introduce. A bare identifier there parses as the start of an exported
    /// module variable, which is a name the author is inventing, so nothing
    /// else is worth offering.
    AfterExport,
    /// `case <caret>` — a match arm's pattern. `scrutinee` is what the
    /// `match` is over, so the variants of *its* enum can lead the list.
    Pattern { scrutinee: Option<Spanned<Expr>> },
    /// `case Colour.<caret>` — the enum is already named, so only its own
    /// variants belong here.
    VariantName { enum_name: String },
    /// `from <caret>` or `import <caret>` — offer importable modules. `quoted` mirrors
    /// how the author spelled the path so suggestions match their style.
    ImportPath { quoted: bool },
    /// `from some.module import <caret>` — offer that module's exports.
    ImportName { path: String },
}

pub(crate) struct Found {
    pub(crate) ctx: Ctx,
    pub(crate) scope: Vec<Visible>,
    pub(crate) class: Option<String>,
    /// Parameters of the call the caret sits directly inside, minus the
    /// ones already supplied — offered as `name: ` so writing an
    /// argument can complete the keyword rather than only the value.
    ///
    /// Empty unless the caret is a *positional* argument: inside
    /// `f(child: ca…)` the caret is past a `name:` and is typing a
    /// value, where parameter names are the wrong suggestion.
    pub(crate) named_params: Vec<Param>,
    /// The type the slot under the caret is declared to hold, when the caret
    /// is filling an argument. What the author writes there has to *be* one
    /// of these, so it is the strongest ordering signal completion has —
    /// stronger than how close the name is to what has been typed.
    pub(crate) expected: Option<Type>,
    /// True where a `case` can begin: inside a `match`, at the start of a
    /// statement. An arm body is ordinary statement territory *and* the
    /// place the next arm starts, and the tree cannot tell which one is
    /// being written — so both are offered.
    pub(crate) match_arm: bool,
    /// The block the caret's statement sits directly inside, so the
    /// keywords that continue or close it can be offered alongside the
    /// ones that begin a fresh statement.
    pub(crate) block: Block,
    /// True when the caret is filling the operand of `#`. Only a table, a
    /// string or a class implementing `OpLen` can go there, which is as
    /// strong a signal as an argument slot's declared type — and the same
    /// kind of signal, so it feeds the same ranking.
    pub(crate) count_operand: bool,
}

/// Descends the tree to the sentinel, maintaining the scope stack.
pub(crate) struct Walk<'a> {
    /// The checker's types for this parse, where it checked the text before
    /// the caret (see [`crate::checked`]).
    checked: Option<&'a ExprTypes>,
    scope: Vec<Visible>,
    class: Option<String>,
    found: Option<Found>,
    /// Top-level `fn` signatures, so a lambda argument's parameters can be
    /// refined from the slot they fill. An omitted annotation parses as `any`,
    /// and the callee is the only place the real type comes from — without
    /// this, `each(items) do (item)` offers `item: any`.
    user_fns: std::collections::HashMap<String, (Vec<Param>, Option<Type>)>,
    /// Unfilled parameters of the call currently being descended into.
    /// Saved and restored around each argument list, so a nested call
    /// shadows its parent — in `outer(a, inner(b…))` the caret is
    /// offered `inner`'s parameters, not `outer`'s.
    named_params: Vec<Param>,
    /// The type the expression currently being descended into should
    /// produce: an argument slot's declared type, a `local`'s or a field's
    /// annotation, an assignment's target, a function's return type, the
    /// `boolean` of a condition. Saved and restored around each one, so a
    /// nested expectation shadows its parent's and never leaks sideways.
    expected: Option<Type>,
    /// Whether the statement position currently being walked sits inside a
    /// `match`. Saved and restored around each arm body.
    match_arm: bool,
    /// The block currently being walked. Saved and restored around each
    /// one the same way, so a nested block's keywords shadow its parent's.
    block: Block,
    /// Whether the expression currently being walked is the operand of `#`.
    count_operand: bool,
    /// The declared return type of the function or method being walked, so
    /// `return ⟨caret⟩` knows what fits. Cleared inside a lambda, whose
    /// `return` answers the lambda rather than the function around it.
    returns: Option<Type>,
    /// The module each `import path as name` so far refers to, by name.
    namespaces: std::collections::HashMap<String, String>,
    /// Every top-level variable, for the function bodies declared above it.
    module_vars: Vec<module_vars::ModuleVar>,
}

impl<'a> Walk<'a> {
    /// Is `offset` inside an interface body?
    ///
    /// An interface body takes `fn` and nothing else, so a half-typed member
    /// is not a name the parser can keep — it is recorded as an error and
    /// synchronised past, leaving no sentinel in the tree for [`Walk`] to
    /// find. What does survive is the interface itself, spanning the body it
    /// was dropped from, and that is enough to place the caret.
    ///
    /// Only consulted when the walk found nothing, so a caret in a signature
    /// — a parameter's type, a return type — still resolves as itself.
    pub(crate) fn in_interface_body(module: &Module, offset: usize) -> bool {
        module.stmts.iter().any(|s| {
            let Stmt::Decl(d) = &s.value else {
                return false;
            };
            let Decl::Interface {
                name, type_params, ..
            } = &d.value
            else {
                return false;
            };
            // The header, not the body: the name and the type parameters are
            // the author's to invent.
            if name == SENTINEL || type_params.iter().any(|p| p == SENTINEL) {
                return false;
            }
            d.span.contains(&offset)
        })
    }

    pub(crate) fn run(module: &Module) -> Option<Found> {
        #[cfg(test)]
        {
            // Every completion test runs the way the editor does on a file
            // that checked: through the checker's types first.
            let checked = crate::checked::of_module(module);
            Walk::run_checked(module, Some(&checked))
        }
        #[cfg(not(test))]
        Walk::run_checked(module, None)
    }

    /// [`Walk::run`], reading the receiver of a `.` from `checked` — the
    /// checker's types for this parse — before inferring it.
    pub(crate) fn run_checked(module: &Module, checked: Option<&'a ExprTypes>) -> Option<Found> {
        let mut w = Walk {
            checked,
            scope: Vec::new(),
            class: None,
            found: None,
            user_fns: crate::server::sighelp::walk::collect_user_fns(module),
            named_params: Vec::new(),
            expected: None,
            match_arm: false,
            block: Block::Module,
            count_operand: false,
            returns: None,
            namespaces: Default::default(),
            module_vars: module_vars::module_vars(module),
        };
        w.block(&module.stmts);
        w.found
    }

    /// What the checker made of `e`. Not for `self`, nor for a name that is
    /// a class, an enum or a module used as one (`Player.`, `Math.`): those
    /// offer statics and variants, not an instance's members.
    fn checked_type(&self, e: &Expr) -> Option<Type> {
        let ty = self.checked?.get(e)?;
        match e {
            Expr::Self_ => None,
            Expr::Ident(n)
                if super::infer::Scope::binding(self, n).is_none()
                    && (saule_semantic::registry::with_classes(|r| r.contains_key(n))
                        || saule_semantic::registry::with_enums(|r| r.contains_key(n))
                        || saule_semantic::registry::with_interfaces(|r| r.contains_key(n))
                        || saule_typeck::sigs::is_module(n)) =>
            {
                None
            }
            _ => Some(ty.clone()),
        }
    }

    fn record(&mut self, ctx: Ctx) {
        if self.found.is_none() {
            self.found = Some(Found {
                ctx,
                scope: self
                    .scope
                    .iter()
                    .map(|v| Visible {
                        name: v.name.clone(),
                        ty: v.ty.clone(),
                        init: v.init.clone(),
                        kind: v.kind,
                    })
                    .collect(),
                class: self.class.clone(),
                named_params: std::mem::take(&mut self.named_params),
                expected: self.expected.clone(),
                match_arm: self.match_arm,
                block: self.block,
                count_operand: self.count_operand,
            });
        }
    }

    fn bind(&mut self, name: &str, ty: Option<Type>, kind: &'static str) {
        self.bind_init(name, ty, None, kind);
    }

    /// What `for … in iter` hands each of its `count` loop variables.
    ///
    /// The same rule the checker applies: a `table<V>` yields `V`, and with
    /// two variables a `table<K, V>` yields `K` and `V` — an array's implicit
    /// key being `integer`. Anything else yields nothing rather than a guess.
    fn yielded_by(&self, iter: &Spanned<Expr>, count: usize) -> Vec<Option<Type>> {
        let none = vec![None; count];
        let Some(Type::Table { key, value }) = self.type_of(&iter.value) else {
            return none;
        };
        match count {
            1 => vec![Some(*value)],
            2 => vec![
                Some(key.map(|k| *k).unwrap_or(Type::Named("integer".into()))),
                Some(*value),
            ],
            _ => none,
        }
    }

    /// The type of the container a loop iterates, so its element type can be
    /// read out. Every shape a loop iterates in practice goes through the same
    /// inference completion uses everywhere else: a binding (annotated or
    /// not), `self.field`, and — the common case — a call that hands a table
    /// back, like `Event.poll()` or `world.creatures()`.
    fn type_of(&self, expr: &Expr) -> Option<Type> {
        super::infer::value_type(expr, self, 0).map(super::infer::strip_nullable)
    }

    fn bind_init(&mut self, name: &str, ty: Option<Type>, init: Option<Expr>, kind: &'static str) {
        if name != SENTINEL {
            self.scope.push(Visible {
                name: name.to_string(),
                ty,
                init,
                kind,
            });
        }
    }

    /// Walk a block, adding each statement's bindings only *after* visiting it
    /// — so a `local` is not visible inside its own initialiser, and names
    /// declared later in the block are not offered at the caret.
    /// Walk `stmts` as the body of a `kind` block, restoring the enclosing
    /// block afterwards so a nested one cannot leak its keywords outward.
    fn block_of(&mut self, kind: Block, stmts: &[Spanned<Stmt>]) {
        let outer = std::mem::replace(&mut self.block, kind);
        self.block(stmts);
        self.block = outer;
    }

    fn block(&mut self, stmts: &[Spanned<Stmt>]) {
        let mark = self.scope.len();
        let mut after_match = false;
        for s in stmts {
            // A bare sentinel statement means the caret starts a statement.
            if let Stmt::Expr(e) = &s.value
                && matches!(&e.value, Expr::Ident(n) if n == SENTINEL)
            {
                // `match c` with no arm typed yet is not a `match` the parser
                // could finish: it stops at the missing `case` and the caret
                // lands here, as the statement *after* the match rather than
                // inside it. It is still an arm position, and `case` is still
                // the word being reached for.
                let outer = self.match_arm;
                self.match_arm = outer || after_match;
                self.record(Ctx::Value { stmt_start: true });
                self.match_arm = outer;
                continue;
            }
            after_match = matches!(
                &s.value,
                Stmt::Expr(e) if matches!(&e.value, Expr::Match { .. })
            );
            self.stmt(&s.value);
            self.declare(&s.value);
        }
        self.scope.truncate(mark);
    }

    /// Add the bindings a statement introduces into the enclosing block.
    fn declare(&mut self, s: &Stmt) {
        match s {
            Stmt::Local {
                name, ty, value, ..
            } => self.bind_init(
                name,
                ty.clone(),
                value.as_ref().map(|v| v.value.clone()),
                "local",
            ),
            Stmt::LocalMulti { names, values } => {
                // Only pair names with values when the arity matches; a
                // multi-return call feeding several names is not 1:1.
                let paired = names.len() == values.len();
                for (i, (n, _, ty)) in names.iter().enumerate() {
                    let init = paired.then(|| values[i].value.clone());
                    self.bind_init(n, ty.clone(), init, "local");
                }
            }
            _ => {}
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            // A recovery hole has no children to walk — but the statements
            // around it still do, which is the point of recovering at all.
            Stmt::Error => {}
            // `local done: boolean = ⟨caret⟩` wants a `boolean`.
            Stmt::Local { ty, value, .. } => {
                self.ty(ty.as_ref());
                if let Some(v) = value {
                    self.expecting(ty.clone(), v);
                }
            }
            Stmt::LocalMulti { names, values } => {
                for (_, _, ty) in names {
                    self.ty(ty.as_ref());
                }
                self.exprs(values);
            }
            // `self.destroyed = ⟨caret⟩` wants whatever the target holds —
            // and so does `n += ⟨caret⟩`.
            Stmt::Assign { target, value } | Stmt::CompoundAssign { target, value, .. } => {
                self.expr(target);
                let want = super::infer::value_type(&target.value, &*self, 0);
                self.expecting(want, value);
            }
            Stmt::AssignMulti { targets, values } => {
                self.exprs(targets);
                self.exprs(values);
            }
            Stmt::Expr(e) => self.expr(e),
            // `return ⟨caret⟩` wants the declared return type — for a single
            // value; a multi-value return is a tuple slot-by-slot.
            Stmt::Return(es) if es.len() == 1 => {
                let want = self.returns.clone();
                self.expecting(want, &es[0]);
            }
            Stmt::Return(es) => self.exprs(es),
            Stmt::Throw(e) => self.expr(e),
            Stmt::If {
                cond,
                then_block,
                elseifs,
                else_block,
            } => {
                self.condition(cond);
                // A branch that `else`/`elseif` can still follow; the final
                // `else` cannot be followed by either, only closed.
                self.block_of(Block::IfBranch, then_block);
                for (c, b) in elseifs {
                    self.condition(c);
                    self.block_of(Block::IfBranch, b);
                }
                if let Some(b) = else_block {
                    self.block_of(Block::Ended, b);
                }
            }
            Stmt::While { cond, body } => {
                self.condition(cond);
                self.block_of(Block::Ended, body);
            }
            Stmt::Repeat { body, cond } => {
                self.block_of(Block::Repeat, body);
                self.condition(cond);
            }
            Stmt::ForNumeric {
                var,
                var_ty,
                from,
                to,
                step,
                body,
            } => {
                self.ty(var_ty.as_ref());
                self.expr(from);
                self.expr(to);
                self.opt_expr(step.as_ref());
                let mark = self.scope.len();
                self.bind(var, var_ty.clone(), "loop variable");
                self.block_of(Block::Ended, body);
                self.scope.truncate(mark);
            }
            Stmt::ForIn { vars, iter, body } => {
                for (_, ty) in vars {
                    self.ty(ty.as_ref());
                }
                self.expr(iter);
                let mark = self.scope.len();
                // An annotation is optional and almost never written, so
                // without this a loop variable has no type at all and
                // `item.` offers nothing. What the loop yields is decided by
                // the iterable, exactly as the checker decides it.
                let yielded = self.yielded_by(iter, vars.len());
                for (i, (n, ty)) in vars.iter().enumerate() {
                    let ty = ty.clone().or_else(|| yielded.get(i).cloned().flatten());
                    self.bind(n, ty, "loop variable");
                }
                self.block_of(Block::Ended, body);
                self.scope.truncate(mark);
            }
            Stmt::Try {
                body,
                catches,
                finally,
            } => {
                self.block_of(Block::Try, body);
                for c in catches {
                    self.ty(Some(&c.ty));
                    let mark = self.scope.len();
                    self.bind(&c.var, Some(c.ty.clone()), "caught error");
                    self.block_of(Block::Ended, &c.body);
                    self.scope.truncate(mark);
                }
                if let Some(f) = finally {
                    self.block_of(Block::Ended, f);
                }
            }
            Stmt::Decl(d) => self.decl(&d.value),
            Stmt::Break | Stmt::Continue => {}
        }
    }

    fn decl(&mut self, d: &Decl) {
        match d {
            Decl::Function {
                params,
                return_ty,
                body,
                ..
            } => {
                self.params(params);
                self.ty(return_ty.as_ref());
                let mark = self.scope.len();
                self.bind_later_module_vars();
                for p in params {
                    self.bind(&p.name, Some(p.ty.clone()), "parameter");
                }
                let outer = std::mem::replace(&mut self.returns, return_ty.clone());
                self.block_of(Block::Ended, body);
                self.returns = outer;
                self.scope.truncate(mark);
            }
            Decl::Class {
                name,
                extends,
                implements,
                members,
                ..
            } => {
                if extends.as_ref().is_some_and(|e| e.name == SENTINEL) {
                    self.record(Ctx::BaseClass {
                        exclude: vec![name.clone()],
                    });
                }
                if implements.iter().any(|i| i.name == SENTINEL) {
                    self.record(Ctx::Interfaces {
                        exclude: without_sentinel(implements),
                    });
                }
                let prev = self.class.replace(name.clone());
                for m in members {
                    match &m.value {
                        ClassMember::Field {
                            is_static,
                            is_private,
                            is_const,
                            name,
                            ty,
                            default,
                        } => {
                            // A member that is still only a bare word: the
                            // parser read it as a field name, but it is just
                            // as likely to be a modifier or `fn` the author
                            // hasn't finished typing. The modifiers already
                            // consumed say which are still available.
                            if name == SENTINEL {
                                self.record(Ctx::ClassMember {
                                    is_static: *is_static,
                                    is_private: *is_private,
                                    is_const: *is_const,
                                });
                                continue;
                            }
                            self.ty(Some(ty));
                            // `shown: boolean = ⟨caret⟩` — a field's default.
                            if let Some(d) = default {
                                self.expecting(Some(ty.clone()), d);
                            }
                        }
                        ClassMember::Method(method) => {
                            self.params(&method.params);
                            self.ty(method.return_ty.as_ref());
                            let mark = self.scope.len();
                            self.bind_later_module_vars();
                            for p in &method.params {
                                self.bind(&p.name, Some(p.ty.clone()), "parameter");
                            }
                            let outer =
                                std::mem::replace(&mut self.returns, method.return_ty.clone());
                            self.block_of(Block::Ended, &method.body);
                            self.returns = outer;
                            self.scope.truncate(mark);
                        }
                    }
                }
                self.class = prev;
            }
            Decl::Interface {
                name,
                extends,
                methods,
                ..
            } => {
                if extends.iter().any(|e| e.name == SENTINEL) {
                    let mut exclude = without_sentinel(extends);
                    exclude.push(name.clone());
                    self.record(Ctx::Interfaces { exclude });
                }
                for m in methods {
                    self.params(&m.params);
                    self.ty(m.return_ty.as_ref());
                }
            }
            Decl::Enum {
                variants, methods, ..
            } => {
                // The payload of a tuple variant is a parameter list like any
                // other, and its annotations are type positions like any
                // other — `Text(value: str…)` wants the same names
                // `local x: str…` does. Walking only `methods` left the
                // variant list as the one place in the language where a type
                // annotation offered nothing: the sentinel landed in a
                // `Param` no arm visited, `Walk::run` found no context, and
                // the request answered `None`.
                for v in variants {
                    match &v.value {
                        EnumVariant::Tuple { fields, .. } => self.params(fields),
                        // `Alive = "aliv…"` — a discriminant is an ordinary
                        // expression, so the caret in one completes values.
                        EnumVariant::Valued(_, value) => self.expr(value),
                        EnumVariant::Bare(_) => {}
                    }
                }
                for m in methods {
                    self.params(&m.params);
                    self.ty(m.return_ty.as_ref());
                    let outer = std::mem::replace(&mut self.returns, m.return_ty.clone());
                    self.block_of(Block::Ended, &m.body);
                    self.returns = outer;
                }
            }
            Decl::TypeAlias { ty, .. } => self.ty(Some(ty)),
            // Module variables are in scope for the whole file, so bind the
            // name before walking on — completion inside a later function
            // body should offer it.
            Decl::Variable {
                exported,
                name,
                ty,
                value,
                ..
            } => {
                // `export en…` parses as an exported variable being named,
                // because an identifier is all that distinguishes one from a
                // `fn` / `class` / `interface` / `enum` that hasn't been typed
                // yet. Nothing followed it, so the keyword is what's wanted.
                if *exported && name == SENTINEL && ty.is_none() && value.is_none() {
                    self.record(Ctx::AfterExport);
                    return;
                }
                self.ty(ty.as_ref());
                if let Some(v) = value {
                    self.expecting(ty.clone(), v);
                }
                self.bind_init(
                    name,
                    ty.clone(),
                    value.as_ref().map(|v| v.value.clone()),
                    "module variable",
                );
            }
            Decl::Import {
                names,
                path,
                quoted,
                ..
            } => {
                if let saule_ast::ImportNames::Namespace(name) = names {
                    self.namespaces.insert(name.clone(), path.clone());
                }
                // The sentinel lands inside the path (bare or quoted) when the
                // caret is choosing a module...
                if path.contains(SENTINEL) {
                    self.record(Ctx::ImportPath { quoted: *quoted });
                } else if let saule_ast::ImportNames::List(items) = names {
                    // ...and in the name list when it is choosing what to pull
                    // in. An `as` alias is a fresh name, so it gets nothing.
                    if items.iter().any(|(n, _)| n == SENTINEL) {
                        self.record(Ctx::ImportName { path: path.clone() });
                    }
                }
            }
        }
    }

    /// The module behind `ns` when `name` is `ns.⟨caret⟩`.
    fn namespace_member(&self, name: &str) -> Option<String> {
        let ns = name.strip_suffix(SENTINEL)?.strip_suffix('.')?;
        self.namespaces.get(ns).cloned()
    }

    fn params(&mut self, params: &[Param]) {
        for p in params {
            self.ty(Some(&p.ty));
            self.opt_expr(p.default.as_ref());
        }
    }

    /// A sentinel anywhere inside a type annotation means the caret is
    /// writing a type.
    fn ty(&mut self, ty: Option<&Type>) {
        if let Some(Type::Named(n)) = ty
            && let Some(path) = self.namespace_member(n)
        {
            self.record(Ctx::ImportName { path });
            return;
        }
        if ty.is_some_and(type_mentions_sentinel) {
            self.record(Ctx::TypeName);
        }
    }

    fn exprs(&mut self, es: &[Spanned<Expr>]) {
        for e in es {
            self.expr(e);
        }
    }

    fn opt_expr(&mut self, e: Option<&Spanned<Expr>>) {
        if let Some(e) = e {
            self.expr(e);
        }
    }

    fn expr(&mut self, e: &Spanned<Expr>) {
        match &e.value {
            Expr::Ident(n) if n == SENTINEL => {
                self.record(Ctx::Value { stmt_start: false });
            }
            // `shine.⟨caret⟩`: the parser read it as one name, so what goes
            // here is whatever `shine` exports.
            Expr::Ident(n) if self.namespace_member(n).is_some() => {
                if let Some(path) = self.namespace_member(n) {
                    self.record(Ctx::ImportName { path });
                }
            }
            Expr::Member { obj, name } | Expr::SafeMember { obj, name } => {
                if name == SENTINEL {
                    let checked = self.checked_type(&obj.value);
                    self.record(Ctx::Member((**obj).clone(), checked));
                } else {
                    self.expr(obj);
                }
            }
            Expr::Unary { op, rhs } => {
                // `#⟨caret⟩` takes a table, a string or an `OpLen` class and
                // nothing else — worth saying so, since the list is otherwise
                // every name in scope. Saved and restored so it cannot leak
                // out of the operand into a sibling expression.
                let outer = std::mem::replace(
                    &mut self.count_operand,
                    matches!(op, saule_ast::UnaryOp::Len),
                );
                self.expr(rhs);
                self.count_operand = outer;
            }
            Expr::ForceUnwrap(inner) => self.expr(inner),
            // `x as T` — both halves can hold the caret. The target is a
            // type annotation like any other, so `v as <caret>` wants type
            // names rather than the values `Ctx::Value` would offer.
            Expr::Cast { value, ty, .. } | Expr::Is { value, ty, .. } => {
                self.expr(value);
                self.ty(Some(ty));
            }
            Expr::Binary { op, lhs, rhs } => {
                use saule_ast::BinOp::*;
                match op {
                    // `alive and ⟨caret⟩` — both sides are conditions.
                    And | Or => {
                        let want = Some(Type::Named("boolean".into()));
                        self.expecting(want.clone(), lhs);
                        self.expecting(want, rhs);
                    }
                    // `tile == ⟨caret⟩` wants another of whatever is on the
                    // left — a `Tile` variant, not the `boolean` the whole
                    // comparison yields.
                    Eq | NotEq | Lt | LtEq | Gt | GtEq => {
                        self.expecting(None, lhs);
                        let want = super::infer::value_type(&lhs.value, &*self, 0);
                        self.expecting(want, rhs);
                    }
                    // `name .. ⟨caret⟩` takes anything printable.
                    Concat => {
                        self.expecting(None, lhs);
                        self.expecting(None, rhs);
                    }
                    // Arithmetic and `??` yield the type their operands
                    // have, so the outer expectation carries through.
                    _ => {
                        self.expr(lhs);
                        self.expr(rhs);
                    }
                }
            }
            Expr::Index { obj, index } => {
                self.expr(obj);
                self.expr(index);
            }
            Expr::Call { callee, args, .. } => {
                self.expr(callee);
                self.call_args(&callee.value, args);
            }
            Expr::Table(entries) => {
                for entry in entries {
                    match entry {
                        saule_ast::TableEntry::Positional(v) => self.expr(v),
                        saule_ast::TableEntry::Field { value, .. } => self.expr(value),
                    }
                }
            }
            Expr::Lambda { params, body, .. } => self.lambda(params, body, None),
            Expr::Match { scrutinee, arms } => {
                self.expr(scrutinee);
                for arm in arms {
                    // The pattern is written before anything binds, so this
                    // comes first: `case Col…` is choosing what to match, not
                    // naming something.
                    match pattern_sentinel(&arm.pattern.value) {
                        Some(PatternHole::Whole) => self.record(Ctx::Pattern {
                            scrutinee: Some((**scrutinee).clone()),
                        }),
                        Some(PatternHole::Variant(enum_name)) => {
                            self.record(Ctx::VariantName { enum_name })
                        }
                        None => {}
                    }
                    let mark = self.scope.len();
                    bind_pattern(self, &arm.pattern.value);
                    if let Some(g) = &arm.guard {
                        self.expr(g);
                    }
                    // An arm body is also where the *next* arm starts, so a
                    // statement position inside one can be a `case`.
                    let outer = std::mem::replace(&mut self.match_arm, true);
                    match &arm.body {
                        MatchBody::Expr(e) => self.expr(e),
                        MatchBody::Block(b) => self.block_of(Block::Ended, b),
                    }
                    self.match_arm = outer;
                    self.scope.truncate(mark);
                }
            }
            Expr::Interpolated(parts) => {
                for part in parts {
                    if let saule_ast::InterpPart::Value { expr, .. } = part {
                        self.expr(expr);
                    }
                }
            }
            Expr::Pipe { source, stages } => {
                self.expr(source);
                for st in stages {
                    self.args(&st.args);
                }
            }
            _ => {}
        }
    }

    fn args(&mut self, args: &[CallArg]) {
        for a in args {
            match a {
                CallArg::Positional(e) => self.expr(e),
                CallArg::Named { value, .. } => self.expr(value),
            }
        }
    }

    /// [`Self::args`], but a lambda argument is walked against the parameter
    /// type of the slot it fills — including a trailing block, which takes the
    /// callback slot no other argument claimed.
    fn call_args(&mut self, callee: &Expr, args: &[CallArg]) {
        let Some(params) = self.callee_params(callee) else {
            self.args(args);
            return;
        };
        // A stdlib function takes its arguments by position only.
        let by_name = !params.iter().any(|p| p.span == NATIVE_PARAM);
        let param_slots = saule_ast::param_slots(&params);
        let slots = saule_ast::resolve_arg_slots(args, &param_slots);

        // Which parameters are still unspoken for. `resolve_arg_slots`
        // has already assigned every argument — positional by position,
        // named by name — so "unfilled" is just the complement, and it
        // stays right for the mixed forms (`Widget(x, key: k, ba…)`).
        // The caret's own argument doesn't count as filling anything.
        let sentinel_arg = args.iter().position(is_sentinel_positional);
        let filled: Vec<usize> = slots
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != sentinel_arg)
            .filter_map(|(_, s)| *s)
            .collect();
        let unfilled: Vec<Param> = params
            .iter()
            .enumerate()
            .filter(|(i, _)| !filled.contains(i))
            .map(|(_, p)| p.clone())
            .collect();

        let unfilled = if by_name { unfilled } else { Vec::new() };
        let outer = std::mem::replace(&mut self.named_params, unfilled);
        let outer_expected = self.expected.take();
        for (a, slot) in args.iter().zip(slots.iter()) {
            let (CallArg::Positional(e) | CallArg::Named { value: e, .. }) = a;
            let want = slot.and_then(|i| params.get(i)).map(|p| &p.ty);
            // What this slot is declared to hold, for as long as we are
            // inside it. A positional caret past the last declared parameter
            // has no slot and so no expectation, which is the honest answer.
            self.expected = want.cloned();
            match (&e.value, want) {
                (Expr::Lambda { params, body, .. }, Some(Type::Function { params: want, .. })) => {
                    self.lambda(params, body, Some(want))
                }
                // A named argument's value is a value position — the
                // keyword is already written, so parameter names are
                // not what the caret wants next. Its *type* still is:
                // `alignment: ⟨caret⟩` wants an `Alignment`.
                _ if matches!(a, CallArg::Named { .. }) => {
                    let inner = std::mem::take(&mut self.named_params);
                    self.expr(e);
                    self.named_params = inner;
                }
                _ => self.expr(e),
            }
            self.expected = None;
        }
        self.named_params = outer;
        self.expected = outer_expected;
    }

    /// A condition holds a `boolean`, so that is what fits at its caret.
    fn condition(&mut self, cond: &Spanned<Expr>) {
        let outer = self.expected.replace(Type::Named("boolean".into()));
        self.expr(cond);
        self.expected = outer;
    }

    /// The callee's declared parameters, for the callee shapes a lambda
    /// argument realistically appears under: a top-level `fn`, a method on the
    /// enclosing class, and a class constructor.
    fn callee_params(&self, callee: &Expr) -> Option<Vec<Param>> {
        match callee {
            Expr::Ident(name) => {
                if saule_semantic::with_classes(|r| r.contains_key(name)) {
                    return saule_semantic::lookup_method(name, "init").map(|s| s.params);
                }
                if let Some(class) = &self.class
                    && let Some(sig) = saule_semantic::lookup_method(class, name)
                {
                    return Some(sig.params);
                }
                self.user_fns
                    .get(name)
                    .map(|(ps, _)| ps.clone())
                    .or_else(|| native_params(name))
            }
            // `recv.method(`, `Theme.of(` — resolve the receiver, then
            // the method on it. `lookup_method` walks the parent chain,
            // so an inherited modifier answers too.
            Expr::Member { obj, name } | Expr::SafeMember { obj, name } => {
                if let Some(class) = self.receiver_class(&obj.value)
                    && let Some(sig) = saule_semantic::lookup_method(&class, name)
                {
                    return Some(sig.params);
                }
                // `String.len(` — a stdlib function, named by its module.
                let Expr::Ident(module) = &obj.value else {
                    return None;
                };
                native_params(&format!("{module}.{name}"))
            }
            _ => None,
        }
    }

    /// Which class a call's receiver denotes, for the shapes that turn
    /// up in a chain: `self`, a local, a bare class name, a constructor
    /// call, and — so chains resolve past their first link — a method
    /// call, whose class is that method's declared return type.
    fn receiver_class(&self, obj: &Expr) -> Option<String> {
        match obj {
            Expr::Self_ => self.class.clone(),
            Expr::Ident(name) => {
                if let Some(v) = self.scope.iter().rev().find(|v| v.name == *name)
                    && let Some(class) = v.ty.as_ref().and_then(super::infer::class_of)
                {
                    return Some(class);
                }
                saule_semantic::with_classes(|r| r.contains_key(name)).then(|| name.clone())
            }
            Expr::ForceUnwrap(inner) => self.receiver_class(&inner.value),
            Expr::Call { callee, .. } => match &callee.value {
                Expr::Ident(n) if saule_semantic::with_classes(|r| r.contains_key(n)) => {
                    Some(n.clone())
                }
                Expr::Member { obj, name } | Expr::SafeMember { obj, name } => {
                    let recv = self.receiver_class(&obj.value)?;
                    super::infer::class_of(&saule_semantic::lookup_method(&recv, name)?.return_ty?)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Walk a lambda body with its parameters bound. `want` carries the
    /// parameter types the callee declared, which fill in any the writer
    /// omitted — an explicit annotation on the lambda always wins.
    fn lambda(&mut self, params: &[Param], body: &LambdaBody, want: Option<&[Type]>) {
        let outer_returns = self.returns.take();
        let outer_expected = self.expected.take();
        self.params(params);
        let mark = self.scope.len();
        for (i, p) in params.iter().enumerate() {
            let ty = match want.and_then(|w| w.get(i)) {
                Some(t) if matches!(&p.ty, Type::Named(n) if n == "any") => t.clone(),
                _ => p.ty.clone(),
            };
            self.bind(&p.name, Some(ty), "parameter");
        }
        match body {
            LambdaBody::Expr(e) => self.expr(e),
            LambdaBody::Block(b) => self.block_of(Block::Ended, b),
        }
        self.scope.truncate(mark);
        self.returns = outer_returns;
        self.expected = outer_expected;
    }

    /// Walk `e` knowing it should produce a `want`, then put back whatever
    /// was expected before — the same save-and-restore an argument slot
    /// gets, so an expectation never leaks into a sibling expression.
    fn expecting(&mut self, want: Option<Type>, e: &Spanned<Expr>) {
        let outer = std::mem::replace(&mut self.expected, want);
        self.expr(e);
        self.expected = outer;
    }
}

/// Patterns bind names inside their arm (`case Event.Key(code) then …`).
/// Where a sentinel turned up inside a match pattern.
pub(crate) enum PatternHole {
    /// `case <caret>` — the whole pattern is still to be chosen.
    Whole,
    /// `case Colour.<caret>` — the enum is named, the variant is not.
    Variant(String),
}

/// Locate the sentinel in `pattern`, if it is there.
///
/// Only the two positions a suggestion can help with. A payload sub-pattern
/// (`case Event.Click(x, <caret>)`) binds a name the author is inventing,
/// which is exactly where completion should stay quiet.
pub(crate) fn pattern_sentinel(pattern: &saule_ast::Pattern) -> Option<PatternHole> {
    match pattern {
        saule_ast::Pattern::Bind(n) if n == SENTINEL => Some(PatternHole::Whole),
        saule_ast::Pattern::Variant {
            enum_name, variant, ..
        } if variant == SENTINEL => Some(PatternHole::Variant(enum_name.clone())),
        _ => None,
    }
}

pub(crate) fn bind_pattern(w: &mut Walk, p: &saule_ast::Pattern) {
    use saule_ast::Pattern as P;
    match p {
        P::Bind(n) => w.bind(n, None, "pattern binding"),
        P::Variant {
            enum_name,
            variant,
            fields,
        } => {
            // A payload binding is typed by the variant that declares it:
            // `case Block.List(ordered, start, tight, items)` binds `items`
            // at `table<ListItem>`. Without this the whole arm's bindings are
            // untyped, and nothing derived from them — a loop over `items`,
            // a member off one of them — can be answered either.
            for (i, f) in fields.iter().enumerate() {
                if let P::Bind(n) = &f.value {
                    let ty = saule_semantic::registry::with_enums(|r| {
                        r.get(enum_name)?
                            .variants
                            .get(variant)?
                            .field_ty(i)
                            .cloned()
                    });
                    w.bind(n, ty, "pattern binding");
                    continue;
                }
                bind_pattern(w, &f.value);
            }
        }
        P::Tuple(items) => {
            for i in items {
                bind_pattern(w, &i.value);
            }
        }
        _ => {}
    }
}

/// A positional argument that is nothing but the caret — the shape that
/// means "the author is starting a fresh argument here".
fn is_sentinel_positional(arg: &CallArg) -> bool {
    matches!(arg, CallArg::Positional(e) if matches!(&e.value, Expr::Ident(n) if n == SENTINEL))
}

/// The span a stdlib parameter carries, which has none in any source.
const NATIVE_PARAM: std::ops::Range<usize> = usize::MAX..usize::MAX;

/// A stdlib function's parameters, named the way its documentation names
/// them.
fn native_params(qualified: &str) -> Option<Vec<Param>> {
    let sig = saule_typeck::sigs::lookup(qualified)?;
    let names = crate::server::native_names::param_names(qualified, &sig);
    Some(
        sig.params
            .iter()
            .enumerate()
            .map(|(i, ty)| Param {
                name: names
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| format!("arg{}", i + 1)),
                ty: ty.clone(),
                default: None,
                variadic: false,
                span: NATIVE_PARAM,
            })
            .collect(),
    )
}

/// A loop variable is typed while the walk is still descending, before there
/// is a [`Found`], so the walk answers inference's questions itself.
impl super::infer::Scope for Walk<'_> {
    fn bindings(&self) -> &[Visible] {
        &self.scope
    }
    fn class(&self) -> Option<&String> {
        self.class.as_ref()
    }
}
