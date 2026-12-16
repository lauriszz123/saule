//! The module's own variables inside a function body.
//!
//! A top-level `local`, `const` or exported variable is a module slot, and
//! every function in the file reaches it — one declared above it too, since
//! the function only runs once the module has. The walk adds a block's
//! bindings as it passes them, so without this a function offered only the
//! variables written above it.

use saule_ast::{Decl, Expr, Module, Stmt, Type};

use super::{SENTINEL, Walk};

/// One module variable: its name, annotation and initialiser.
pub(super) type ModuleVar = (String, Option<Type>, Option<Expr>);

pub(super) fn module_vars(module: &Module) -> Vec<ModuleVar> {
    let mut out = Vec::new();
    for s in &module.stmts {
        match &s.value {
            Stmt::Local {
                name, ty, value, ..
            } => out.push((
                name.clone(),
                ty.clone(),
                value.as_ref().map(|v| v.value.clone()),
            )),
            Stmt::LocalMulti { names, values } => {
                for (i, (name, _, ty)) in names.iter().enumerate() {
                    let init = values.get(i).map(|v| v.value.clone());
                    out.push((name.clone(), ty.clone(), init));
                }
            }
            Stmt::Decl(d) => {
                if let Decl::Variable {
                    name, ty, value, ..
                } = &d.value
                {
                    out.push((
                        name.clone(),
                        ty.clone(),
                        value.as_ref().map(|v| v.value.clone()),
                    ));
                }
            }
            _ => {}
        }
    }
    out.retain(|(name, _, _)| name != SENTINEL);
    out
}

impl Walk<'_> {
    /// Bind the module variables not yet in scope, under the parameters
    /// about to be bound, so a parameter of the same name still wins.
    pub(super) fn bind_later_module_vars(&mut self) {
        let later: Vec<ModuleVar> = self
            .module_vars
            .iter()
            .filter(|(name, _, _)| !self.scope.iter().any(|v| &v.name == name))
            .cloned()
            .collect();
        for (name, ty, init) in later {
            self.bind_init(&name, ty, init, "module variable");
        }
    }
}
