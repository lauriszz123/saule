//! Constants: which names may not be assigned, and the two errors that
//! guard them.
//!
//! A `const` is a binding the program never writes again. Only the binding
//! is fixed — the table or instance it holds can still change — so this is
//! a question about names, answered where names are resolved: an assignment
//! whose target resolves to a constant binding is refused, wherever that
//! binding lives.
//!
//! * A `const` in a block is a local like any other, flagged in the block
//!   scope that holds it, so a closure reaching it through an upvalue finds
//!   the same flag, and a `local` of the same name in an inner block shadows
//!   it as it would any local.
//! * A top-level `const` is a module slot, flagged in
//!   [`Resolver::module_consts`]. That set is filled before the walk, as the
//!   module scope is, so a function declared above the constant cannot
//!   assign it either.
//! * A `static const` field is reachable by bare name inside its class's
//!   methods, flagged beside the other statics.
//!
//! Fields reached through `self.x` or `Class.x` are the type checker's: it
//! is the one that knows which class a receiver is.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use saule_ast::{ClassMember, Decl, Module, Stmt};

use super::Resolver;
use crate::error::SemanticError;
use crate::to_source_span;

/// Every name a top-level declaration of `module` binds, with whether that
/// declaration is a constant and the span to report it at. Imports are not
/// declarations: an imported constant arrives through the seed.
fn top_level_declarations(module: &Module) -> Vec<(String, bool, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    for s in &module.stmts {
        match &s.value {
            Stmt::Local {
                name,
                name_span,
                is_const,
                ..
            } => out.push((name.clone(), *is_const, name_span.clone())),
            Stmt::LocalMulti { names, .. } => {
                for (n, span, _) in names {
                    out.push((n.clone(), false, span.clone()));
                }
            }
            Stmt::Decl(d) => match &d.value {
                Decl::Variable {
                    name,
                    name_span,
                    is_const,
                    ..
                } => out.push((name.clone(), *is_const, name_span.clone())),
                Decl::Function { name, .. }
                | Decl::Class { name, .. }
                | Decl::Interface { name, .. }
                | Decl::Enum { name, .. } => out.push((name.clone(), false, d.span.clone())),
                Decl::TypeAlias { .. } | Decl::Import { .. } => {}
            },
            _ => {}
        }
    }
    out
}

/// The names of `module`'s top-level constants: its own `const` and
/// `export const` declarations. What an importer, or the REPL's next turn,
/// must not assign.
pub fn module_constants(module: &Module) -> HashSet<String> {
    top_level_declarations(module)
        .into_iter()
        .filter(|(_, is_const, _)| *is_const)
        .map(|(name, _, _)| name)
        .collect()
}

/// The module-level names that are constant here: this module's own, and
/// the seed's — imports, earlier REPL turns — unless this module declares
/// the name itself. A module's own declaration wins, as it does for every
/// other kind of name.
pub(super) fn constant_module_slots(
    module: &Module,
    seed_constants: &HashSet<String>,
) -> HashSet<Rc<str>> {
    let decls = top_level_declarations(module);
    let declared: HashSet<&str> = decls.iter().map(|(n, _, _)| n.as_str()).collect();
    let mut out: HashSet<Rc<str>> = decls
        .iter()
        .filter(|(_, is_const, _)| *is_const)
        .map(|(n, _, _)| Rc::from(n.as_str()))
        .collect();
    out.extend(
        seed_constants
            .iter()
            .filter(|n| !declared.contains(n.as_str()))
            .map(|n| Rc::from(n.as_str())),
    );
    out
}

/// A top-level name declared more than once where any of the declarations
/// is a `const`. Top-level declarations share one module slot per name, so
/// a second `local MAX = 9` would quietly rewrite the constant — and the
/// first `const` would have promised something that is not true.
///
/// Reported at every declaration after the first.
pub(super) fn check_redeclared(module: &Module, errors: &mut Vec<SemanticError>) {
    let decls = top_level_declarations(module);
    let mut any_const: HashMap<&str, bool> = HashMap::new();
    for (name, is_const, _) in &decls {
        *any_const.entry(name.as_str()).or_default() |= *is_const;
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for (name, _, span) in &decls {
        if !seen.insert(name.as_str()) && any_const[name.as_str()] {
            errors.push(SemanticError::ConstantRedeclared {
                name: name.clone(),
                span: to_source_span(span.clone()),
            });
        }
    }
}

/// The `static const` fields among a class's members, by name.
pub(super) fn static_constants(members: &[saule_ast::Spanned<ClassMember>]) -> Vec<String> {
    members
        .iter()
        .filter_map(|m| match &m.value {
            ClassMember::Field {
                is_static: true,
                is_const: true,
                name,
                ..
            } => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// What kind of constant a name resolves to, when it does.
enum Constant {
    /// A `const` local or module-level name.
    Binding,
    /// A `static const` field of this class, reached by its bare name.
    Static(Rc<str>),
}

impl Resolver {
    /// Whether `name`, as it resolves here, is a constant.
    ///
    /// Follows the order [`Resolver::resolve_binding`] does — locals of
    /// this function and then of each enclosing one, the class's statics,
    /// the module — and answers for the first binding found, so a `local`
    /// that shadows a constant is writable and a constant that shadows a
    /// `local` is not.
    fn constant(&self, name: &str) -> Option<Constant> {
        for f in self.funcs.iter().rev() {
            let found = f
                .blocks
                .iter()
                .rev()
                .find_map(|b| b.iter().rev().find(|(n, _, _)| n.as_ref() == name));
            if let Some((_, _, is_const)) = found {
                return is_const.then_some(Constant::Binding);
            }
        }
        for f in self.funcs[1..].iter().rev() {
            if f.statics.contains(name) {
                let class = f.class.clone().unwrap_or_else(|| Rc::from(""));
                return f
                    .static_consts
                    .contains(name)
                    .then_some(Constant::Static(class));
            }
        }
        self.module_consts
            .contains(name)
            .then_some(Constant::Binding)
    }

    /// Refuse a write to `name` at `span` when it names a constant.
    pub(super) fn check_write(&mut self, name: &str, span: std::ops::Range<usize>) {
        let span = to_source_span(span);
        let name = name.to_string();
        match self.constant(&name) {
            None => {}
            Some(Constant::Binding) => {
                self.errors
                    .push(SemanticError::AssignToConstant { name, span });
            }
            Some(Constant::Static(class)) => {
                self.errors.push(SemanticError::AssignToStaticConstant {
                    class: class.to_string(),
                    name,
                    span,
                });
            }
        }
    }
}
