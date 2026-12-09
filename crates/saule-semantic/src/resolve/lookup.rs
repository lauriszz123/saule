//! Looking a name up: the block scopes of each function, the capture chain
//! that turns an outer local into an upvalue, a class's statics, the module,
//! the prelude — and recording the answer against the node that asked.

use std::rc::Rc;

use saule_ast::NodeId;

use super::Resolver;
use crate::binding::{Binding, UpvalRef};
use crate::prelude;

impl Resolver {
    /// Find `name` among the block scopes of function level `level`.
    pub(super) fn local_in(&self, level: usize, name: &str) -> Option<u16> {
        self.funcs[level]
            .blocks
            .iter()
            .rev()
            .find_map(|b| b.iter().rev().find(|(n, _, _)| n.as_ref() == name))
            .map(|(_, s, _)| *s)
    }

    /// Make `name` reachable from function `level` as an upvalue, adding a
    /// link to every function between it and the one that owns the variable.
    ///
    /// This is the exact free-variable analysis: a name becomes an upvalue
    /// only because the body actually mentioned it, and the chain records
    /// precisely which frame it came from.
    fn capture(&mut self, level: usize, name: &str) -> Option<u16> {
        if level == 0 {
            return None;
        }
        // Note the chain *does* reach level 0's block scopes. A top-level
        // `local` is a module slot and is found by name later, but one
        // declared inside a block at top level is an ordinary local of the
        // module body, and a closure written next to it captures it like any
        // other.
        let parent = level - 1;
        let source = match self.local_in(parent, name) {
            Some(slot) => UpvalRef::ParentLocal { slot },
            None => UpvalRef::ParentUpvalue {
                index: self.capture(parent, name)?,
            },
        };
        Some(self.add_upvalue(level, name, source))
    }

    fn add_upvalue(&mut self, level: usize, name: &str, source: UpvalRef) -> u16 {
        let key: Rc<str> = Rc::from(name);
        if let Some(i) = self.funcs[level].upval_index.get(&key) {
            return *i;
        }
        let f = &mut self.funcs[level];
        let index = f.upvals.len() as u16;
        f.upvals.push(source);
        f.upval_names.push(Rc::clone(&key));
        f.upval_index.insert(key, index);
        index
    }

    /// Resolve `name`, adding capture links as a side effect.
    pub(super) fn resolve_binding(&mut self, name: &str) -> Option<Binding> {
        let level = self.funcs.len() - 1;

        if let Some(slot) = self.local_in(level, name) {
            return Some(Binding::Local { slot });
        }
        if let Some(index) = self.capture(level, name) {
            return Some(Binding::Upvalue { index });
        }
        // A static of the enclosing class, visible by bare name. Checked
        // after locals so a parameter of the same name still shadows it.
        for f in self.funcs[1..].iter().rev() {
            if f.statics.contains(name) {
                return Some(Binding::ClassStatic {
                    class: f.class.clone().unwrap_or_else(|| Rc::from("")),
                    name: Rc::from(name),
                });
            }
        }
        if let Some(slot) = self.module_index.get(name) {
            return Some(Binding::Module { slot: *slot });
        }
        if prelude::contains(name) {
            return Some(Binding::Prelude {
                name: Rc::from(name),
            });
        }
        None
    }

    /// Resolve `name` and record the answer against `id`.
    ///
    /// Returns whether it resolved, which is what the `UndefinedName` and
    /// `AssignToUndeclared` diagnostics are asking. The wildcard fallback is
    /// applied here so both the diagnostic and the table agree about it.
    pub(super) fn resolve_at(&mut self, id: NodeId, name: &str) -> bool {
        match self.resolve_binding(name) {
            Some(b) => {
                self.record(id, b);
                true
            }
            None if self.has_opaque_wildcard_import => {
                self.record(id, Binding::WildcardImport);
                true
            }
            None => false,
        }
    }

    pub(super) fn record(&mut self, id: NodeId, b: Binding) {
        if id.is_none() {
            return;
        }
        if let Some(t) = self.bindings.as_mut() {
            t.names.insert(id, b);
        }
    }

    pub(super) fn resolved(&mut self, name: &str) -> bool {
        self.resolve_at(NodeId::NONE, name)
    }
}
