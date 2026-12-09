//! Keeping a turn: what it imported and declared becomes the session's,
//! replacing whatever earlier turns bound to the same names — or, for a
//! turn that failed while running, none of it.

use std::collections::{HashMap, HashSet};

use saule_ast::{Decl, Stmt, Type};
use saule_runtime::RuntimeError;
use saule_semantic::{Bindings, ModuleSeed};

use super::stage::{Compiled, Staged};
use super::turn::Checked;
use super::{ReplError, ReplSession, runtime_report};
use crate::compile::Tables;
use crate::compile::layout::Layouts;
use crate::program::{Edge, Export, Target};
use crate::take_stack_trace;

/// Where each of the turn's names lives: in a slot of the turn's own, or one
/// it shares with an earlier turn.
struct SlotMap<'a> {
    bindings: &'a Bindings,
    overrides: &'a HashMap<u16, u16>,
    base: usize,
}

impl SlotMap<'_> {
    fn of(&self, name: &str) -> Option<u16> {
        let local = self
            .bindings
            .module_slots
            .iter()
            .position(|s| s.as_ref() == name)
            .and_then(|i| u16::try_from(i).ok())?;
        match self.overrides.get(&local) {
            Some(&global) => Some(global),
            None => u16::try_from(self.base + local as usize).ok(),
        }
    }
}

impl ReplSession {
    /// Make the turn that just ran the session's: its compiler state, its
    /// imports, then its own declarations, which win over its imports.
    pub(super) fn commit(&mut self, staged: Staged, checked: &Checked, compiled: &Compiled) {
        self.tables = staged.tables;
        self.imported_index = staged.index;
        self.imported_paths = staged.paths;
        self.imported_exports = staged.exports;

        let slots = SlotMap {
            bindings: &checked.bindings,
            overrides: &compiled.slot_overrides,
            base: compiled.slot_base,
        };
        self.commit_imports(&compiled.edges, &checked.import_seed, &slots);
        self.commit_declarations(checked, &compiled.layouts, &slots);
    }

    /// A turn whose chunks were appended failed while running: put the VM
    /// back to no call in progress, and keep the compiler tables the VM now
    /// matches (see the note where the chunks are appended). Nothing else of
    /// the turn is committed: none of its names, imports or types.
    pub(super) fn failed_run(
        &mut self,
        e: RuntimeError,
        staged_tables: Tables,
        ephemeral: Option<usize>,
        label: &str,
        source: &str,
    ) -> ReplError {
        let trace = take_stack_trace();
        self.vm.reset_after_failure();
        if let Some(idx) = ephemeral {
            self.vm.pop_ephemeral_chunk(idx);
        }
        self.tables = staged_tables;
        ReplError {
            reports: vec![runtime_report(e, label, source)],
            trace,
        }
    }

    /// The names the turn's `import`s bind, in source order.
    fn commit_imports(&mut self, edges: &[Edge], import_seed: &ModuleSeed, slots: &SlotMap) {
        for edge in edges {
            match &edge.target {
                Target::Native(vals) | Target::Dynamic { exports: vals, .. } => {
                    for (orig, local) in edge.names.bind(vals.keys().map(String::as_str)) {
                        if let Some(v) = vals.get(&orig) {
                            self.clear_name(&local);
                            self.native_imports.insert(local.clone(), v.clone());
                            self.copy_seed_name(&local, import_seed);
                            self.record_wildcard(&local);
                        }
                    }
                }
                Target::Module(unit_idx) => {
                    let from_exports = self.imported_exports[*unit_idx].clone();
                    for (orig, local) in edge.names.bind(from_exports.keys().map(String::as_str)) {
                        let Some(exp) = from_exports.get(&orig) else {
                            continue;
                        };
                        self.clear_name(&local);
                        match exp {
                            Export::Class(idx) => {
                                self.layouts.index.insert(local.clone(), *idx);
                                self.take_slot(&local, slots);
                            }
                            Export::Enum(idx) => {
                                self.layouts.enums.insert(local.clone(), *idx);
                                self.take_slot(&local, slots);
                            }
                            Export::Interface(idx) => {
                                self.layouts.interfaces.insert(local.clone(), *idx);
                            }
                            Export::Value { slot: from_slot } => {
                                self.take_slot(&local, slots);
                                if let Some(params) =
                                    self.tables.fn_params_by_slot.get(from_slot).cloned()
                                {
                                    self.fn_params.insert(local.clone(), params);
                                } else if !import_seed.functions.contains_key(&local) {
                                    self.var_names.insert(local.clone());
                                }
                            }
                            Export::Native(v) => {
                                self.native_imports.insert(local.clone(), v.clone());
                            }
                            Export::Alias => {}
                        }
                        self.copy_seed_name(&local, import_seed);
                        self.record_wildcard(&local);
                    }
                }
            }
        }
    }

    /// The turn's own top-level declarations.
    fn commit_declarations(&mut self, checked: &Checked, layouts: &Layouts, slots: &SlotMap) {
        let (_, own_ifaces, _, own_iface_methods, own_iface_params) =
            saule_semantic::build_registry(&checked.ast);
        let registries = &checked.registries;
        let locals = &checked.check.locals;
        for stmt in &checked.ast.stmts {
            match &stmt.value {
                Stmt::Local { name, is_const, .. } => {
                    self.commit_variable(name, locals.get(name), *is_const, slots)
                }
                Stmt::LocalMulti { names, .. } => {
                    for (name, _, _) in names {
                        self.commit_variable(name, locals.get(name), false, slots);
                    }
                }
                Stmt::Decl(d) => match &d.value {
                    Decl::Variable {
                        name, ty, is_const, ..
                    } => {
                        let ty = ty.as_ref().or_else(|| locals.get(name));
                        self.commit_variable(name, ty, *is_const, slots);
                    }
                    Decl::Function { name, params, .. } => {
                        self.clear_value_name(name);
                        self.take_slot(name, slots);
                        self.fn_params.insert(name.clone(), params.clone());
                        if let Some(sig) = registries.functions.get(name) {
                            self.seed.functions.insert(name.clone(), sig.clone());
                        }
                        self.record_wildcard(name);
                    }
                    Decl::Class { name, .. } => {
                        self.clear_name(name);
                        if let Some(idx) = layouts.get(name) {
                            self.layouts.index.insert(name.clone(), idx);
                        }
                        self.take_slot(name, slots);
                        if let Some(info) = registries.classes.get(name) {
                            self.seed.classes.insert(name.clone(), info.clone());
                        }
                        self.record_wildcard(name);
                    }
                    Decl::Enum { name, .. } => {
                        self.clear_name(name);
                        if let Some(idx) = layouts.enum_of(name) {
                            self.layouts.enums.insert(name.clone(), idx);
                        }
                        self.take_slot(name, slots);
                        if let Some(info) = registries.enums.get(name) {
                            self.seed.enums.insert(name.clone(), info.clone());
                        }
                        self.record_wildcard(name);
                    }
                    Decl::Interface { name, .. } => {
                        self.clear_name(name);
                        if let Some(idx) = layouts.interface_of(name) {
                            self.layouts.interfaces.insert(name.clone(), idx);
                        }
                        if let Some(ext) = own_ifaces.get(name) {
                            self.seed.interfaces.insert(name.clone(), ext.clone());
                        }
                        if let Some(methods) = own_iface_methods.get(name) {
                            self.seed
                                .interface_methods
                                .insert(name.clone(), methods.clone());
                        }
                        if let Some(params) = own_iface_params.get(name) {
                            self.seed
                                .interface_type_params
                                .insert(name.clone(), params.clone());
                        }
                        self.record_wildcard(name);
                    }
                    Decl::TypeAlias { name, .. } => {
                        self.clear_type_name(name);
                        if let Some(info) = registries.aliases.get(name) {
                            self.seed.aliases.insert(name.clone(), info.clone());
                        }
                    }
                    Decl::Import { .. } => {}
                },
                _ => {}
            }
        }
    }

    /// A variable the turn declared, with the type it was declared with.
    ///
    /// A `const` stays constant in every later turn. Declaring the name
    /// again in a later turn — `local` or `const` — is a new binding, not a
    /// write, and replaces it, as it would any other.
    fn commit_variable(&mut self, name: &str, ty: Option<&Type>, is_const: bool, slots: &SlotMap) {
        self.clear_value_name(name);
        self.take_slot(name, slots);
        self.var_names.insert(name.to_string());
        if let Some(ty) = ty {
            self.seed.variables.insert(name.to_string(), ty.clone());
        }
        if is_const {
            self.seed.constants.insert(name.to_string());
        }
        self.record_wildcard(name);
    }

    /// Point `name` at the slot the turn wrote it to.
    fn take_slot(&mut self, name: &str, slots: &SlotMap) {
        if let Some(global) = slots.of(name) {
            self.slots.insert(name.to_string(), global);
        }
    }

    /// Forget what an earlier turn bound to `name`, before this turn binds it.
    fn clear_name(&mut self, name: &str) {
        self.clear_value_name(name);
        self.seed.aliases.remove(name);
    }

    /// [`clear_name`](Self::clear_name) for a variable or a function. A type
    /// alias is a name for a type only, and a value may share it — `type
    /// Size = integer` beside `fn Size(...)`, as a file may have — so the
    /// alias stays.
    fn clear_value_name(&mut self, name: &str) {
        self.seed.classes.remove(name);
        self.seed.interfaces.remove(name);
        self.seed.interface_methods.remove(name);
        self.seed.interface_type_params.remove(name);
        self.seed.enums.remove(name);
        self.seed.functions.remove(name);
        self.seed.variables.remove(name);
        self.seed.constants.remove(name);
        self.layouts.index.remove(name);
        self.layouts.enums.remove(name);
        self.layouts.interfaces.remove(name);
        self.slots.remove(name);
        self.var_names.remove(name);
        self.fn_params.remove(name);
        self.native_imports.remove(name);
    }

    /// [`clear_name`](Self::clear_name) for a type alias: the value of the
    /// same name, if any, stays — the converse of
    /// [`clear_value_name`](Self::clear_value_name).
    fn clear_type_name(&mut self, name: &str) {
        self.seed.classes.remove(name);
        self.seed.interfaces.remove(name);
        self.seed.interface_methods.remove(name);
        self.seed.interface_type_params.remove(name);
        self.seed.enums.remove(name);
        self.seed.aliases.remove(name);
        self.layouts.index.remove(name);
        self.layouts.enums.remove(name);
        self.layouts.interfaces.remove(name);
    }

    fn copy_seed_name(&mut self, name: &str, from: &ModuleSeed) {
        if let Some(c) = from.classes.get(name) {
            self.seed.classes.insert(name.to_string(), c.clone());
        }
        if let Some(i) = from.interfaces.get(name) {
            self.seed.interfaces.insert(name.to_string(), i.clone());
        }
        if let Some(m) = from.interface_methods.get(name) {
            self.seed
                .interface_methods
                .insert(name.to_string(), m.clone());
        }
        if let Some(p) = from.interface_type_params.get(name) {
            self.seed
                .interface_type_params
                .insert(name.to_string(), p.clone());
        }
        if let Some(e) = from.enums.get(name) {
            self.seed.enums.insert(name.to_string(), e.clone());
        }
        if let Some(f) = from.functions.get(name) {
            self.seed.functions.insert(name.to_string(), f.clone());
        }
        if let Some(v) = from.variables.get(name) {
            self.seed.variables.insert(name.to_string(), v.clone());
        }
        if from.constants.contains(name) {
            self.seed.constants.insert(name.to_string());
        }
        if let Some(a) = from.aliases.get(name) {
            self.seed.aliases.insert(name.to_string(), a.clone());
        }
    }

    fn record_wildcard(&mut self, name: &str) {
        self.seed
            .wildcard_names
            .get_or_insert_with(HashSet::new)
            .insert(name.to_string());
    }
}
