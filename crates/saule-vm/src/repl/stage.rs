//! Compiling a turn: the modules it imports for the first time, then the
//! turn itself, against copies of the session's compiler state and import
//! graph. Nothing here changes the session; [`commit`](super::commit) does,
//! once the turn has run.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use saule_ast::{Decl, Module, Param, Stmt};
use saule_semantic::Bindings;

use super::turn::Checked;
use super::{ReplError, ReplSession, program_error_to_repl, with_source};
use crate::chunk::{Chunk, TypeSlot};
use crate::compile::ctx::ImportBinding;
use crate::compile::layout::Layouts;
use crate::compile::{CompileExtras, Tables, compile_into, compile_into_with_extras};
use crate::program::{
    Edge, Export, Imported, ProgramError, Target, Unit, collect_exports, imported_layouts, in_unit,
    load_ast_imports,
};

/// What a turn adds to the session's compiler state and import graph, held
/// apart from the session's own until the turn has run.
pub(super) struct Staged {
    pub(super) tables: Tables,
    pub(super) index: HashMap<PathBuf, usize>,
    pub(super) paths: Vec<PathBuf>,
    pub(super) exports: Vec<HashMap<String, Export>>,
    /// The VM's chunk count before the turn: where the turn's chunks start.
    pub(super) base: usize,
    /// The modules the turn imports for the first time, compiled, in the
    /// order they run.
    pub(super) deps: Vec<Chunk>,
    /// For each of `deps`, the turn's `import` that reached it.
    pub(super) dep_via: Vec<Option<Range<usize>>>,
    /// The turn's own `import`s, resolved.
    edges: Vec<Edge>,
}

/// The compiled turn, but for its chunk: what keeping its names needs.
pub(super) struct Compiled {
    /// Where the turn put its classes, enums and interfaces.
    pub(super) layouts: Layouts,
    /// The turn's local slot -> the earlier turn's global slot it shares.
    pub(super) slot_overrides: HashMap<u16, u16>,
    /// The turn's first global slot.
    pub(super) slot_base: usize,
    pub(super) has_new_slots: bool,
    /// The turn's own `import`s, resolved.
    pub(super) edges: Vec<Edge>,
}

/// Which global slot each of the turn's names reads and writes.
struct SlotPlan {
    overrides: HashMap<u16, u16>,
    /// Imported values, and the old values of names the turn redeclares,
    /// copied into the turn's slots before it runs.
    import_bindings: Vec<ImportBinding>,
    /// Names the turn redeclares, which its own initializers may still read.
    pre_seen: HashSet<String>,
    has_new_slots: bool,
}

impl ReplSession {
    /// Resolve the turn's `import`s, and compile the modules they reach for
    /// the first time.
    pub(super) fn stage(
        &self,
        checked: &Checked,
        label: &str,
        source: &str,
        dir: &Path,
    ) -> Result<Staged, ReplError> {
        let mut staged = Staged {
            tables: self.tables.clone(),
            index: self.imported_index.clone(),
            paths: self.imported_paths.clone(),
            exports: self.imported_exports.clone(),
            base: self.vm.chunk_count(),
            deps: Vec::new(),
            dep_via: Vec::new(),
            edges: Vec::new(),
        };
        if !checked.has_imports {
            return Ok(staged);
        }
        let mut units: Vec<Unit> = Vec::new();
        staged.edges = load_ast_imports(
            &checked.ast,
            label,
            source,
            dir,
            staged.paths.len(),
            &mut units,
            &mut staged.index,
        )
        .map_err(|e| program_error_to_repl(e, label, source))?;
        // In post-order, each after the modules it imports.
        for (offset, unit) in units.iter_mut().enumerate() {
            staged.compile_dependency(unit, offset, label, source)?;
        }
        Ok(staged)
    }

    /// Compile the turn. A name an earlier turn bound, and this one only
    /// uses, shares that turn's slot, so mutations and closures stay linked;
    /// a name this turn binds gets a slot of its own.
    pub(super) fn compile_turn(
        &self,
        checked: &Checked,
        staged: &mut Staged,
        label: &str,
        source: &str,
        dir: &Path,
    ) -> Result<(Chunk, Compiled), ReplError> {
        let declared = collect_turn_declared_names(&checked.ast);
        let turn_unit = Unit {
            path: dir.join(label),
            label: label.to_string(),
            source: source.to_string(),
            ast: Module { stmts: Vec::new() },
            imports: std::mem::take(&mut staged.edges),
            via: None,
        };
        let imported = if checked.has_imports {
            imported_layouts(
                &turn_unit,
                &staged.paths,
                &staged.exports,
                &checked.bindings,
            )
            .map_err(|e| program_error_to_repl(e, label, source))?
        } else {
            Imported {
                layouts: Layouts::default(),
                values: Vec::new(),
                natives: HashMap::new(),
                dynamic: Vec::new(),
                type_slots: Vec::new(),
            }
        };

        let fresh = freshly_bound(&declared, &turn_unit.imports, &staged.exports);
        let plan = self.slot_plan(&checked.bindings, &declared, &fresh, imported.values);
        let layouts = self.combined_layouts(&imported.layouts, &declared);

        let mut natives = self.native_imports.clone();
        natives.retain(|name, _| !fresh.contains(name));
        natives.extend(imported.natives);

        // Earlier turns' variables shadow classes, enums and the prelude,
        // unless this turn binds the name as something else.
        let shadowed_names: HashSet<String> = self
            .var_names
            .iter()
            .filter(|n| !fresh.contains(*n))
            .cloned()
            .collect();
        let fn_params: HashMap<String, Vec<Param>> = self
            .fn_params
            .iter()
            .filter(|(n, _)| !fresh.contains(*n))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let (mut chunk, turn_layouts) = compile_into_with_extras(
            &checked.ast,
            label,
            source,
            &checked.bindings,
            &checked.check.types,
            &layouts,
            &mut staged.tables,
            true,
            plan.import_bindings,
            staged.base + staged.deps.len(),
            natives,
            CompileExtras {
                slot_overrides: plan.overrides.clone(),
                shadowed_names,
                pre_seen_decls: plan.pre_seen,
                fn_params,
            },
        )
        .map_err(|e| with_source(e, label, source))?;
        chunk.dynamic_imports = imported.dynamic;
        add_type_slots(&mut chunk, imported.type_slots);

        let compiled = Compiled {
            layouts: turn_layouts,
            slot_overrides: plan.overrides,
            slot_base: chunk.module_slot_base,
            has_new_slots: plan.has_new_slots,
            edges: turn_unit.imports,
        };
        Ok((chunk, compiled))
    }

    fn slot_plan(
        &self,
        bindings: &Bindings,
        declared: &HashSet<String>,
        fresh: &HashSet<String>,
        mut import_bindings: Vec<ImportBinding>,
    ) -> SlotPlan {
        let mut overrides = HashMap::new();
        let mut pre_seen = HashSet::new();
        let mut has_new_slots = false;
        for (local_idx, name_rc) in bindings.module_slots.iter().enumerate() {
            let name = name_rc.as_ref();
            let local_slot = local_idx as u16;
            let Some(&existing_global) = self.slots.get(name) else {
                has_new_slots = true;
                continue;
            };
            if !fresh.contains(name) {
                // Live reference to a prior turn's binding: share its slot
                // directly so mutations and closures stay linked.
                overrides.insert(local_slot, existing_global);
                continue;
            }
            has_new_slots = true;
            // Redeclaration of an existing variable (e.g. `local x = x + 1`
            // or `local x = "new"`): allocate a fresh global slot, seed it
            // with the old value in the prologue so `x + 1` reads the old
            // value, and mark `x` pre-seen so `declared_later` does not fire.
            if declared.contains(name) {
                import_bindings.push(ImportBinding {
                    local: local_slot,
                    from: existing_global,
                });
                pre_seen.insert(name.to_string());
            }
        }
        SlotPlan {
            overrides,
            import_bindings,
            pre_seen,
            has_new_slots,
        }
    }

    /// Earlier turns' layouts with this turn's imports over them, less the
    /// names the turn declares, so its own declarations win cleanly.
    fn combined_layouts(&self, imported: &Layouts, declared: &HashSet<String>) -> Layouts {
        let mut combined = self.layouts.clone();
        for (name, idx) in &imported.index {
            combined.enums.remove(name);
            combined.interfaces.remove(name);
            combined.index.insert(name.clone(), *idx);
        }
        for (name, idx) in &imported.enums {
            combined.index.remove(name);
            combined.interfaces.remove(name);
            combined.enums.insert(name.clone(), *idx);
        }
        for (name, idx) in &imported.interfaces {
            combined.index.remove(name);
            combined.enums.remove(name);
            combined.interfaces.insert(name.clone(), *idx);
        }
        for name in declared {
            combined.index.remove(name);
            combined.enums.remove(name);
            combined.interfaces.remove(name);
        }
        combined
    }
}

impl Staged {
    /// Check and compile one module the turn imports for the first time.
    fn compile_dependency(
        &mut self,
        unit: &mut Unit,
        offset: usize,
        label: &str,
        source: &str,
    ) -> Result<(), ReplError> {
        let fail = |e: ProgramError| program_error_to_repl(e, label, source);
        let unit_dir = unit
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let seed = saule_runtime::module::collect_import_seed(&unit.ast, &unit_dir);
        let (sem_errors, bindings) = saule_semantic::analyze_with_bindings(&unit.ast, seed);
        if let Some(e) = sem_errors.first() {
            return Err(fail(in_unit(unit, e)));
        }
        let (ty_errors, types) = saule_typeck::check_and_resolve_with_types(&mut unit.ast);
        if let Some(e) = ty_errors.first() {
            return Err(fail(in_unit(unit, e)));
        }

        let imported =
            imported_layouts(unit, &self.paths, &self.exports, &bindings).map_err(fail)?;
        let (mut chunk, layouts) = compile_into(
            &unit.ast,
            &unit.label,
            &unit.source,
            &bindings,
            &types,
            &imported.layouts,
            &mut self.tables,
            true,
            imported.values,
            self.base + offset,
            imported.natives,
        )
        .map_err(|e| with_source(e, &unit.label, &unit.source))?;
        chunk.dynamic_imports = imported.dynamic;
        add_type_slots(&mut chunk, imported.type_slots);

        let exported = collect_exports(
            unit,
            chunk.module_slot_base,
            &layouts,
            &bindings,
            &self.exports,
        )
        .map_err(fail)?;
        for (dst, src) in &exported.value_aliases {
            if let Some(params) = self.tables.fn_params_by_slot.get(src).cloned() {
                self.tables.fn_params_by_slot.insert(*dst, params);
            }
        }
        self.paths.push(unit.path.clone());
        self.exports.push(exported.names);
        self.dep_via.push(unit.via.clone());
        self.deps.push(chunk);
        Ok(())
    }
}

/// Give the imported classes and enums, held in the chunk's own local slots,
/// their program-global slot numbers.
fn add_type_slots(chunk: &mut Chunk, type_slots: Vec<(u16, TypeSlot)>) {
    for (local, ty) in type_slots {
        if let Ok(global) = u16::try_from(chunk.module_slot_base + local as usize) {
            chunk.type_slots.push((global, ty));
        }
    }
}

/// The names the turn binds: what it declares, and what its `import`s bring
/// in. Each gets a slot of its own, never an earlier turn's.
fn freshly_bound(
    declared: &HashSet<String>,
    edges: &[Edge],
    exports: &[HashMap<String, Export>],
) -> HashSet<String> {
    let mut fresh = declared.clone();
    for edge in edges {
        let names: Vec<&str> = match &edge.target {
            Target::Native(vals) | Target::Dynamic { exports: vals, .. } => {
                vals.keys().map(String::as_str).collect()
            }
            Target::Module(i) => exports[*i].keys().map(String::as_str).collect(),
        };
        for (_, local) in edge.names.bind(names) {
            fresh.insert(local);
        }
    }
    fresh
}

fn collect_turn_declared_names(module: &Module) -> HashSet<String> {
    let mut names = HashSet::new();
    for stmt in &module.stmts {
        match &stmt.value {
            Stmt::Local { name, .. } => {
                names.insert(name.clone());
            }
            Stmt::LocalMulti { names: list, .. } => {
                for (n, _, _) in list {
                    names.insert(n.clone());
                }
            }
            Stmt::Decl(d) => match &d.value {
                Decl::Function { name, .. }
                | Decl::Class { name, .. }
                | Decl::Interface { name, .. }
                | Decl::Enum { name, .. }
                | Decl::Variable { name, .. }
                | Decl::TypeAlias { name, .. } => {
                    names.insert(name.clone());
                }
                Decl::Import { .. } => {}
            },
            _ => {}
        }
    }
    names
}
