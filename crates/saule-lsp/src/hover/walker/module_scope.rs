//! The module's own variables, as a function body sees them.
//!
//! A top-level `local`, `const` or exported variable is a module slot that
//! every function in the file reaches, a function declared above it
//! included. Entering a function starts the local stack afresh, so without
//! these a use inside one had no type and no card.

use saule_ast::{Decl, Module, Stmt};
use saule_semantic::with_classes;

use super::{Cx, LocalKind, LocalVar, first_value_type};

impl Cx<'_> {
    /// Type each top-level variable as its declaration does, in order, so
    /// one initialised from another takes its type.
    pub(super) fn collect_module_locals(&mut self, module: &Module) {
        for s in &module.stmts {
            match &s.value {
                Stmt::Local {
                    name,
                    ty,
                    value,
                    is_const,
                    ..
                } => {
                    let ty = match ty.clone() {
                        Some(t) => t,
                        None => first_value_type(
                            value.as_ref().and_then(|v| self.infer_init_type(&v.value)),
                        ),
                    };
                    let kind = if *is_const {
                        LocalKind::Const
                    } else {
                        LocalKind::Local
                    };
                    self.module_locals.push(LocalVar {
                        name: name.clone(),
                        ty,
                        kind,
                    });
                }
                Stmt::LocalMulti { names, values } => {
                    for (i, (name, _, ty)) in names.iter().enumerate() {
                        let ty = match ty.clone() {
                            Some(t) => t,
                            None => first_value_type(
                                values.get(i).and_then(|v| self.infer_init_type(&v.value)),
                            ),
                        };
                        self.module_locals.push(LocalVar {
                            name: name.clone(),
                            ty,
                            kind: LocalKind::Local,
                        });
                    }
                }
                Stmt::Decl(d) => {
                    if let Decl::Variable {
                        name,
                        ty,
                        value,
                        is_const,
                        ..
                    } = &d.value
                    {
                        let ty = match ty.clone() {
                            Some(t) => t,
                            None => first_value_type(
                                value.as_ref().and_then(|v| self.infer_init_type(&v.value)),
                            ),
                        };
                        let kind = if *is_const {
                            LocalKind::Const
                        } else {
                            LocalKind::Local
                        };
                        self.module_locals.push(LocalVar {
                            name: name.clone(),
                            ty,
                            kind,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    /// A module variable named `name`, unless the enclosing class has a
    /// static of that name, which a bare name in its methods means first.
    pub(super) fn module_local(&self, name: &str) -> Option<&LocalVar> {
        if let Some(class) = &self.enclosing_class
            && class_has_static(class, name)
        {
            return None;
        }
        self.module_locals.iter().rev().find(|l| l.name == name)
    }
}

fn class_has_static(class: &str, name: &str) -> bool {
    with_classes(|reg| {
        let mut cur = Some(class.to_string());
        while let Some(cname) = cur {
            let Some(info) = reg.get(&cname) else {
                return false;
            };
            if info.static_fields.contains(name)
                || info.methods.get(name).is_some_and(|m| m.is_static)
            {
                return true;
            }
            cur = info.parent.clone();
        }
        false
    })
}
