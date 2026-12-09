//! Incremental REPL session over a persistent bytecode [`Vm`].
//!
//! Each turn runs the real Saule pipeline — lex → parse → semantic → typeck →
//! bytecode compile → VM execute — against a single persistent [`Vm`] without
//! replaying earlier turns. Side effects run once, closures capture live
//! session bindings, mutable tables/instances/coroutines stay alive across
//! turns, and errors roll back atomically without corrupting prior state.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use miette::{NamedSource, Report};
use saule_ast::{Decl, Expr, Module, Param, Stmt, Type};
use saule_lexer::LexerError;
use saule_parser::ParseError;
use saule_runtime::{RuntimeError, Value};
use saule_semantic::ModuleSeed;

use crate::chunk::Chunk;
use crate::compile::ctx::ImportBinding;
use crate::compile::layout::Layouts;
use crate::compile::{CompileError, CompileExtras, Tables, compile_into, compile_into_with_extras};
use crate::program::{
    Export, ProgramError, Target, Unit, collect_exports, imported_layouts, in_unit,
    load_ast_imports,
};
use crate::vm::trace::StackTrace;
use crate::{Vm, imported_failure, take_stack_trace};

/// What a single REPL turn produced.
#[derive(Debug)]
pub struct EvalOutcome {
    /// Result value to print, or `None` when the turn ended with a statement
    /// or with a void (`nil`-returning) function call.
    pub value: Option<Value>,
    /// Static type of the final expression, if known.
    pub ty: Option<String>,
}

/// Error returned by [`ReplSession::eval`], [`ReplSession::load_file`], or
/// [`ReplSession::type_of`].
#[derive(Debug)]
pub struct ReplError {
    pub reports: Vec<Report>,
    pub trace: StackTrace,
}

impl ReplError {
    fn from_report(report: Report) -> Self {
        ReplError {
            reports: vec![report],
            trace: StackTrace::default(),
        }
    }

    fn message(msg: impl Into<String>) -> Self {
        ReplError {
            reports: vec![miette::miette!("{}", msg.into())],
            trace: StackTrace::default(),
        }
    }
}

impl std::fmt::Display for ReplError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, r) in self.reports.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{r}")?;
        }
        Ok(())
    }
}

/// Kind of binding shown by `:env`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvKind {
    Var,
    Function,
    Class,
    Enum,
    Interface,
    Alias,
    Import,
}

impl EnvKind {
    pub fn label(self) -> &'static str {
        match self {
            EnvKind::Var => "local",
            EnvKind::Function => "fn",
            EnvKind::Class => "class",
            EnvKind::Enum => "enum",
            EnvKind::Interface => "interface",
            EnvKind::Alias => "type",
            EnvKind::Import => "import",
        }
    }
}

/// One session binding reported by [`ReplSession::env_entries`].
#[derive(Debug, Clone)]
pub struct EnvEntry {
    pub name: String,
    pub kind: EnvKind,
    pub detail: String,
}

/// Persistent incremental Saule REPL session.
pub struct ReplSession {
    vm: Vm,
    tables: Tables,
    seed: ModuleSeed,
    layouts: Layouts,
    /// Session name -> live program-global module slot.
    slots: HashMap<String, u16>,
    /// Session variable names (bound via `local` / `export` variable), kept so
    /// subsequent turns mark them in `Compiler::shadowed_names`.
    var_names: HashSet<String>,
    /// Declared parameters of top-level functions defined or imported in prior
    /// turns, for named/default argument binding across turns.
    fn_params: HashMap<String, Vec<Param>>,
    /// Folded native package exports imported in prior turns.
    native_imports: HashMap<String, Value>,
    /// Canonical path -> unit index in `imported_paths` / `imported_exports`,
    /// so importing a module more than once reuses its compiled exports without
    /// re-running its top-level side effects.
    imported_index: HashMap<PathBuf, usize>,
    imported_paths: Vec<PathBuf>,
    imported_exports: Vec<HashMap<String, Export>>,
    /// Base directory for resolving relative `import` statements.
    dir: PathBuf,
    /// Monotonic counter for naming interactive turns (`<repl:1>`, ...).
    turn: usize,
}

impl ReplSession {
    /// Start a new REPL session whose relative imports resolve from `dir`.
    pub fn new(dir: PathBuf) -> Result<Self, CompileError> {
        Self::stopped_by(dir, Arc::new(AtomicBool::new(false)))
    }

    /// [`new`](Self::new), whose turns `flag` stops.
    fn stopped_by(dir: PathBuf, flag: Arc<AtomicBool>) -> Result<Self, CompileError> {
        saule_runtime::init();

        // Compile an empty bootstrap chunk so `Error` and `RuntimeError` are
        // seeded into `tables` and the VM is always ready to run turns.
        let empty = Module { stmts: Vec::new() };
        let (_, bindings) = saule_semantic::analyze_with_bindings(&empty, ModuleSeed::default());
        let (_, types) = saule_typeck::check_with_types(&empty);
        let mut tables = Tables::default();
        let (mut boot, _) = compile_into(
            &empty,
            "<repl>",
            "",
            &bindings,
            &types,
            &Layouts::default(),
            &mut tables,
            true,
            Vec::new(),
            0,
            HashMap::new(),
        )?;
        boot.classes = Rc::new(tables.classes.clone());
        boot.interfaces = Rc::new(tables.interfaces.clone());
        boot.enums = Rc::new(tables.enums.clone());
        let vm = Vm::stopped_by(vec![Rc::new(boot)], flag);

        let seed = ModuleSeed {
            wildcard_names: Some(HashSet::new()),
            ..ModuleSeed::default()
        };

        Ok(ReplSession {
            vm,
            tables,
            seed,
            layouts: Layouts::default(),
            slots: HashMap::new(),
            var_names: HashSet::new(),
            fn_params: HashMap::new(),
            native_imports: HashMap::new(),
            imported_index: HashMap::new(),
            imported_paths: Vec::new(),
            imported_exports: Vec::new(),
            dir,
            turn: 0,
        })
    }

    pub fn working_dir(&self) -> &Path {
        &self.dir
    }

    /// Clear all bindings, classes, enums, and imports and start fresh.
    /// The interrupt flag is the same one, so a handler holding it still
    /// stops the new session's turns.
    pub fn reset(&mut self) -> Result<(), CompileError> {
        *self = ReplSession::stopped_by(self.dir.clone(), self.interrupt_flag())?;
        Ok(())
    }

    /// The flag that stops the turn running now: set it — from a signal
    /// handler, another thread — and the turn fails with
    /// [`RuntimeError::Interrupted`] at its next jump back or call, however
    /// long it would have run. The session is then as after any failed
    /// turn. Each turn starts with it clear and clears it when it ends.
    pub fn interrupt_flag(&self) -> Arc<AtomicBool> {
        self.vm.interrupt_flag()
    }

    /// Evaluate a Saule snippet as the next interactive turn.
    pub fn eval(&mut self, source: &str) -> Result<EvalOutcome, ReplError> {
        self.turn += 1;
        let label = format!("<repl:{}>", self.turn);
        let dir = self.dir.clone();
        self.interruptible(|s| s.eval_in(&label, source, &dir))
    }

    /// Run a turn with the interrupt flag clear when it starts and when it
    /// ends: a Ctrl-C that lands as the last turn finished — or while the
    /// prompt was waiting — must not stop this one.
    fn interruptible<T>(&mut self, turn: impl FnOnce(&mut Self) -> T) -> T {
        let flag = self.vm.interrupt_flag();
        flag.store(false, Ordering::Relaxed);
        let out = turn(self);
        flag.store(false, Ordering::Relaxed);
        out
    }

    /// Read and execute a `.sau` file into the current REPL session, resolving
    /// its relative imports from the file's parent directory.
    pub fn load_file(&mut self, path: &Path) -> Result<EvalOutcome, ReplError> {
        let source = std::fs::read_to_string(path)
            .map_err(|e| ReplError::message(format!("could not read `{}`: {e}", path.display())))?;
        let label = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let dir = path
            .canonicalize()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| path.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| self.dir.clone());
        self.interruptible(|s| s.eval_in(&label, &source, &dir))
    }

    /// Infer and format the static type of `expr_source` without executing it
    /// or mutating the session.
    pub fn type_of(&self, expr_source: &str) -> Result<String, ReplError> {
        let trimmed = expr_source.trim();
        if trimmed.is_empty() {
            return Err(ReplError::message("usage: :type <expression>"));
        }
        let label = "<type>";
        let tokens = saule_lexer::Lexer::new(trimmed)
            .tokenize()
            .map_err(|e| with_source(e, label, trimmed))?;
        let mut ast = saule_parser::parse(tokens).map_err(|e| with_source(e, label, trimmed))?;

        let is_single_expr = ast.stmts.len() == 1 && matches!(ast.stmts[0].value, Stmt::Expr(_));
        if !is_single_expr {
            return Err(ReplError::message("`:type` expects a single expression"));
        }

        let (sem_errors, _) = saule_semantic::analyze_with_bindings(&ast, self.seed.clone());
        if !sem_errors.is_empty() {
            return Err(ReplError {
                reports: sem_errors
                    .into_iter()
                    .map(|e| {
                        Report::new(e)
                            .with_source_code(NamedSource::new(label, trimmed.to_string()))
                    })
                    .collect(),
                trace: StackTrace::default(),
            });
        }

        let check = saule_typeck::check_and_resolve_for_repl(&mut ast, &self.seed.variables);
        if !check.errors.is_empty() {
            return Err(ReplError {
                reports: check
                    .errors
                    .into_iter()
                    .map(|e| {
                        Report::new(e)
                            .with_source_code(NamedSource::new(label, trimmed.to_string()))
                    })
                    .collect(),
                trace: StackTrace::default(),
            });
        }

        if let Some(ty) = check.last_expr_ty {
            return Ok(saule_typeck::type_to_string(&ty));
        }

        // Fall back to symbol-level descriptions when `infer` has no value
        // type (e.g. generic/variadic functions, class/enum/interface names).
        if let Stmt::Expr(e) = &ast.stmts[0].value
            && let Expr::Ident(name) = &e.value
        {
            if let Some(sig) = self.seed.functions.get(name) {
                return Ok(format_fn_sig(sig));
            }
            if self.seed.classes.contains_key(name) {
                return Ok(format!("class {name}"));
            }
            if self.seed.enums.contains_key(name) {
                return Ok(format!("enum {name}"));
            }
            if self.seed.interfaces.contains_key(name) {
                return Ok(format!("interface {name}"));
            }
            if let Some(alias) = self.seed.aliases.get(name) {
                return Ok(format!(
                    "type {name} = {}",
                    saule_typeck::type_to_string(&alias.ty)
                ));
            }
        }

        Ok("any".to_string())
    }

    /// Snapshot of all bindings currently defined in the REPL session, sorted
    /// by name.
    pub fn env_entries(&self) -> Vec<EnvEntry> {
        let mut entries = Vec::new();
        let mut seen = HashSet::new();

        for name in &self.var_names {
            if !seen.insert(name.clone()) {
                continue;
            }
            let ty_str = self
                .seed
                .variables
                .get(name)
                .map(saule_typeck::type_to_string)
                .unwrap_or_else(|| "any".to_string());
            let val_str = self
                .slots
                .get(name)
                .and_then(|&slot| self.vm.read_module_slot(slot))
                .map(|v| format_value(&v))
                .unwrap_or_else(|| "nil".to_string());
            entries.push(EnvEntry {
                name: name.clone(),
                kind: EnvKind::Var,
                detail: format!("{ty_str} = {val_str}"),
            });
        }

        for (name, sig) in &self.seed.functions {
            if !seen.insert(name.clone()) {
                continue;
            }
            entries.push(EnvEntry {
                name: name.clone(),
                kind: EnvKind::Function,
                detail: format_fn_sig(sig),
            });
        }

        for name in self.seed.classes.keys() {
            if !seen.insert(name.clone()) {
                continue;
            }
            entries.push(EnvEntry {
                name: name.clone(),
                kind: EnvKind::Class,
                detail: format!("class {name}"),
            });
        }

        for name in self.seed.enums.keys() {
            if !seen.insert(name.clone()) {
                continue;
            }
            entries.push(EnvEntry {
                name: name.clone(),
                kind: EnvKind::Enum,
                detail: format!("enum {name}"),
            });
        }

        for name in self.seed.interfaces.keys() {
            if !seen.insert(name.clone()) {
                continue;
            }
            entries.push(EnvEntry {
                name: name.clone(),
                kind: EnvKind::Interface,
                detail: format!("interface {name}"),
            });
        }

        for (name, alias) in &self.seed.aliases {
            if !seen.insert(name.clone()) {
                continue;
            }
            entries.push(EnvEntry {
                name: name.clone(),
                kind: EnvKind::Alias,
                detail: saule_typeck::type_to_string(&alias.ty),
            });
        }

        for (name, val) in &self.native_imports {
            if !seen.insert(name.clone()) {
                continue;
            }
            entries.push(EnvEntry {
                name: name.clone(),
                kind: EnvKind::Import,
                detail: format_value(val),
            });
        }

        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries
    }

    /// Names in scope for interactive Tab completion (session bindings plus
    /// standard prelude).
    pub fn completion_names(&self) -> Vec<String> {
        let mut names: HashSet<String> = HashSet::new();
        if let Some(wild) = &self.seed.wildcard_names {
            names.extend(wild.iter().cloned());
        }
        names.extend(self.seed.classes.keys().cloned());
        names.extend(self.seed.enums.keys().cloned());
        names.extend(self.seed.interfaces.keys().cloned());
        names.extend(self.seed.functions.keys().cloned());
        names.extend(self.seed.variables.keys().cloned());
        names.extend(self.seed.aliases.keys().cloned());
        names.extend(self.native_imports.keys().cloned());
        saule_semantic::prelude::with_names(|set| {
            names.extend(set.iter().cloned());
        });
        let mut out: Vec<String> = names.into_iter().collect();
        out.sort();
        out
    }

    fn eval_in(&mut self, label: &str, source: &str, dir: &Path) -> Result<EvalOutcome, ReplError> {
        if source.trim().is_empty() {
            return Ok(EvalOutcome {
                value: None,
                ty: None,
            });
        }

        // 1. Lex & parse.
        let tokens = saule_lexer::Lexer::new(source)
            .tokenize()
            .map_err(|e| with_source(e, label, source))?;
        let mut ast = saule_parser::parse(tokens).map_err(|e| with_source(e, label, source))?;
        if ast.stmts.is_empty() {
            return Ok(EvalOutcome {
                value: None,
                ty: None,
            });
        }

        let has_imports = ast
            .stmts
            .iter()
            .any(|s| matches!(&s.value, Stmt::Decl(d) if matches!(d.value, Decl::Import { .. })));

        // 2. Collect import seed if the turn has `import` statements, and merge
        //    it onto a copy of the session seed (this turn's imports win over
        //    earlier turns on name collisions).
        let import_seed = if has_imports {
            saule_runtime::module::collect_import_seed(&ast, dir)
        } else {
            ModuleSeed::default()
        };
        let mut turn_seed = self.seed.clone();
        if has_imports {
            merge_import_seed_into(&mut turn_seed, &import_seed);
        }

        // 3. Semantic analysis + name resolution.
        let (sem_errors, bindings) = saule_semantic::analyze_with_bindings(&ast, turn_seed);
        if !sem_errors.is_empty() {
            return Err(ReplError {
                reports: sem_errors
                    .into_iter()
                    .map(|e| {
                        Report::new(e).with_source_code(NamedSource::new(label, source.to_string()))
                    })
                    .collect(),
                trace: StackTrace::default(),
            });
        }

        // Snapshot semantic registries installed by `analyze_with_bindings`
        // BEFORE any imported dependencies run their own analysis passes and
        // overwrite the thread-locals.
        let finalized_classes = saule_semantic::with_classes(|r| r.clone());
        let finalized_enums = saule_semantic::with_enums(|r| r.clone());
        let finalized_functions = saule_semantic::with_functions(|r| r.clone());
        let finalized_aliases = saule_semantic::with_aliases(|r| r.clone());

        // 4. Typecheck + cast resolution + local/last-expr type extraction.
        let check = saule_typeck::check_and_resolve_for_repl(&mut ast, &self.seed.variables);
        if !check.errors.is_empty() {
            return Err(ReplError {
                reports: check
                    .errors
                    .into_iter()
                    .map(|e| {
                        Report::new(e).with_source_code(NamedSource::new(label, source.to_string()))
                    })
                    .collect(),
                trace: StackTrace::default(),
            });
        }

        // Determine whether the final statement is an expression and whether
        // it is a void (`nil`-returning) call whose `nil` should be suppressed.
        let last_expr_info = match ast.stmts.last().map(|s| &s.value) {
            Some(Stmt::Expr(e)) => {
                let is_call = matches!(e.value, Expr::Call { .. });
                // A function declared with no return type has no type the
                // checker can name (`fn hi()` is `any` to it, in a file as
                // here), and it returns `nil`: that `nil` is not a result.
                // One typed `integer?` that returns `nil` still prints it.
                let is_void_call = is_call
                    && match &check.last_expr_ty {
                        None => true,
                        Some(Type::Named(n)) => n == "nil" || n == "any",
                        Some(_) => false,
                    };
                Some(is_void_call)
            }
            _ => None,
        };
        let last_expr_ty_str = check
            .last_expr_ty
            .as_ref()
            .map(saule_typeck::type_to_string);

        // 5. Stage compiler tables & import graph so any error before execution
        //    leaves `self` completely untouched.
        let mut staged_tables = self.tables.clone();
        let mut staged_index = self.imported_index.clone();
        let mut staged_paths = self.imported_paths.clone();
        let mut staged_exports = self.imported_exports.clone();
        let unit_offset = staged_paths.len();
        let base_chunk_idx = self.vm.chunk_count();
        let old_classes_len = self.tables.classes.len();
        let old_enums_len = self.tables.enums.len();
        let old_interfaces_len = self.tables.interfaces.len();
        let old_module_slots = self.tables.module_slots;

        let mut new_units: Vec<Unit> = Vec::new();
        let turn_edges = if has_imports {
            load_ast_imports(
                &ast,
                label,
                source,
                dir,
                unit_offset,
                &mut new_units,
                &mut staged_index,
            )
            .map_err(|e| program_error_to_repl(e, label, source))?
        } else {
            Vec::new()
        };

        // Compile any newly discovered dependency modules in post-order.
        let mut dep_chunks: Vec<Chunk> = Vec::with_capacity(new_units.len());
        let mut dep_via: Vec<Option<std::ops::Range<usize>>> = Vec::with_capacity(new_units.len());
        for (offset, unit) in new_units.iter_mut().enumerate() {
            let unit_dir = unit
                .path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            let dep_seed = saule_runtime::module::collect_import_seed(&unit.ast, &unit_dir);
            let (dep_sem_errs, dep_bindings) =
                saule_semantic::analyze_with_bindings(&unit.ast, dep_seed);
            if let Some(e) = dep_sem_errs.first() {
                return Err(program_error_to_repl(in_unit(unit, e), label, source));
            }
            let (dep_ty_errs, dep_types) =
                saule_typeck::check_and_resolve_with_types(&mut unit.ast);
            if let Some(e) = dep_ty_errs.first() {
                return Err(program_error_to_repl(in_unit(unit, e), label, source));
            }

            let dep_imported =
                imported_layouts(unit, &staged_paths, &staged_exports, &dep_bindings)
                    .map_err(|e| program_error_to_repl(e, label, source))?;
            let dep_module_idx = base_chunk_idx + offset;
            let (mut chunk, dep_layouts) = compile_into(
                &unit.ast,
                &unit.label,
                &unit.source,
                &dep_bindings,
                &dep_types,
                &dep_imported.layouts,
                &mut staged_tables,
                true,
                dep_imported.values,
                dep_module_idx,
                dep_imported.natives,
            )
            .map_err(|e| with_source(e, &unit.label, &unit.source))?;
            chunk.dynamic_imports = dep_imported.dynamic;
            for (local, ty) in dep_imported.type_slots {
                if let Ok(global) = u16::try_from(chunk.module_slot_base + local as usize) {
                    chunk.type_slots.push((global, ty));
                }
            }
            let exported = collect_exports(
                unit,
                chunk.module_slot_base,
                &dep_layouts,
                &dep_bindings,
                &staged_exports,
            )
            .map_err(|e| program_error_to_repl(e, label, source))?;
            for (dst, src) in &exported.value_aliases {
                if let Some(params) = staged_tables.fn_params_by_slot.get(src).cloned() {
                    staged_tables.fn_params_by_slot.insert(*dst, params);
                }
            }
            staged_paths.push(unit.path.clone());
            staged_exports.push(exported.names);
            dep_via.push(unit.via.clone());
            dep_chunks.push(chunk);
        }

        // 6. Compute this turn's declarations, slot overrides, shadowed names,
        //    and imported bindings.
        let declared = collect_turn_declared_names(&ast);
        let turn_unit = Unit {
            path: dir.join(label),
            label: label.to_string(),
            source: source.to_string(),
            ast: Module { stmts: Vec::new() },
            imports: turn_edges,
            via: None,
        };
        let turn_imported = if has_imports {
            imported_layouts(&turn_unit, &staged_paths, &staged_exports, &bindings)
                .map_err(|e| program_error_to_repl(e, label, source))?
        } else {
            crate::program::Imported {
                layouts: Layouts::default(),
                values: Vec::new(),
                natives: HashMap::new(),
                dynamic: Vec::new(),
                type_slots: Vec::new(),
            }
        };

        // Names bound by this turn's `import` statements also get fresh slots
        // (written by `turn_imported.values` / `turn_imported.type_slots`), so
        // they must not reuse an older turn's slot via `slot_overrides`.
        let mut freshly_bound = declared.clone();
        for edge in &turn_unit.imports {
            match &edge.target {
                Target::Native(vals) | Target::Dynamic { exports: vals, .. } => {
                    for (_, local) in edge.names.bind(vals.keys().map(String::as_str)) {
                        freshly_bound.insert(local);
                    }
                }
                Target::Module(i) => {
                    for (_, local) in edge
                        .names
                        .bind(staged_exports[*i].keys().map(String::as_str))
                    {
                        freshly_bound.insert(local);
                    }
                }
            }
        }

        let mut slot_overrides = HashMap::new();
        let mut import_bindings = turn_imported.values;
        let mut pre_seen_decls = HashSet::new();
        let mut has_new_slots = false;

        for (local_idx, name_rc) in bindings.module_slots.iter().enumerate() {
            let name = name_rc.as_ref();
            let local_slot = local_idx as u16;
            if let Some(&existing_global) = self.slots.get(name) {
                if !freshly_bound.contains(name) {
                    // Live reference to a prior turn's binding: share its slot
                    // directly so mutations and closures stay linked.
                    slot_overrides.insert(local_slot, existing_global);
                } else {
                    has_new_slots = true;
                    // Redeclaration of an existing variable (e.g. `local x = x + 1`
                    // or `local x = "new"`): allocate a fresh global slot, seed
                    // it with the old value in the prologue so `x + 1` reads the
                    // old value, and mark `x` pre-seen so `declared_later` does
                    // not fire.
                    if declared.contains(name) {
                        import_bindings.push(ImportBinding {
                            local: local_slot,
                            from: existing_global,
                        });
                        pre_seen_decls.insert(name.to_string());
                    }
                }
            } else {
                has_new_slots = true;
            }
        }

        // Combine prior-turn layouts with this turn's imports, dropping names
        // redeclared in this turn so local declarations win cleanly.
        let mut combined_layouts = self.layouts.clone();
        for (name, idx) in &turn_imported.layouts.index {
            combined_layouts.enums.remove(name);
            combined_layouts.interfaces.remove(name);
            combined_layouts.index.insert(name.clone(), *idx);
        }
        for (name, idx) in &turn_imported.layouts.enums {
            combined_layouts.index.remove(name);
            combined_layouts.interfaces.remove(name);
            combined_layouts.enums.insert(name.clone(), *idx);
        }
        for (name, idx) in &turn_imported.layouts.interfaces {
            combined_layouts.index.remove(name);
            combined_layouts.enums.remove(name);
            combined_layouts.interfaces.insert(name.clone(), *idx);
        }
        for name in &declared {
            combined_layouts.index.remove(name);
            combined_layouts.enums.remove(name);
            combined_layouts.interfaces.remove(name);
        }

        // Combine prior-turn native imports with this turn's native imports.
        let mut combined_natives = self.native_imports.clone();
        for name in &freshly_bound {
            combined_natives.remove(name);
        }
        for (name, val) in &turn_imported.natives {
            combined_natives.insert(name.clone(), val.clone());
        }

        // Prior-turn variable names shadow classes/enums/stdlib unless this
        // turn redeclares or re-imports them as something else.
        let shadowed_names: HashSet<String> = self
            .var_names
            .iter()
            .filter(|n| !freshly_bound.contains(*n))
            .cloned()
            .collect();

        let fn_params: HashMap<String, Vec<Param>> = self
            .fn_params
            .iter()
            .filter(|(n, _)| !freshly_bound.contains(*n))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let turn_module_idx = base_chunk_idx + dep_chunks.len();
        let (mut turn_chunk, turn_layouts) = compile_into_with_extras(
            &ast,
            label,
            source,
            &bindings,
            &check.types,
            &combined_layouts,
            &mut staged_tables,
            true,
            import_bindings,
            turn_module_idx,
            combined_natives,
            CompileExtras {
                slot_overrides: slot_overrides.clone(),
                shadowed_names,
                pre_seen_decls,
                fn_params,
            },
        )
        .map_err(|e| with_source(e, label, source))?;

        turn_chunk.dynamic_imports = turn_imported.dynamic;
        for (local, ty) in turn_imported.type_slots {
            if let Ok(global) = u16::try_from(turn_chunk.module_slot_base + local as usize) {
                turn_chunk.type_slots.push((global, ty));
            }
        }

        let turn_slot_base = turn_chunk.module_slot_base;
        let turn_is_ephemeral = dep_chunks.is_empty()
            && turn_chunk.protos.len() == 1
            && staged_tables.classes.len() == old_classes_len
            && staged_tables.enums.len() == old_enums_len
            && staged_tables.interfaces.len() == old_interfaces_len;

        // 7. Append chunks to the persistent VM and execute deps + turn.
        let class_protos = Rc::new(staged_tables.classes.clone());
        let iface_protos = Rc::new(staged_tables.interfaces.clone());
        let enum_protos = Rc::new(staged_tables.enums.clone());

        let mut all_new_chunks: Vec<Rc<Chunk>> = Vec::with_capacity(dep_chunks.len() + 1);
        let mut all_dynamic: Vec<Vec<(String, std::ops::Range<usize>)>> =
            Vec::with_capacity(dep_chunks.len() + 1);
        let mut all_sources: Vec<Rc<NamedSource<String>>> =
            Vec::with_capacity(dep_chunks.len() + 1);

        for mut c in dep_chunks {
            all_dynamic.push(c.dynamic_imports.clone());
            all_sources.push(Rc::clone(&c.source));
            c.classes = Rc::clone(&class_protos);
            c.interfaces = Rc::clone(&iface_protos);
            c.enums = Rc::clone(&enum_protos);
            all_new_chunks.push(Rc::new(c));
        }
        all_dynamic.push(turn_chunk.dynamic_imports.clone());
        all_sources.push(Rc::clone(&turn_chunk.source));
        turn_chunk.classes = Rc::clone(&class_protos);
        turn_chunk.interfaces = Rc::clone(&iface_protos);
        turn_chunk.enums = Rc::clone(&enum_protos);
        all_new_chunks.push(Rc::new(turn_chunk));

        let total_slots = if has_new_slots {
            staged_tables.module_slots
        } else {
            old_module_slots
        };
        let last_idx = self
            .vm
            .append_chunks(all_new_chunks, class_protos, enum_protos, total_slots)
            .map_err(|e| ReplError::message(format!("internal error: {e}")))?;

        // From here the VM holds this turn's chunks, classes and enums, and
        // it never takes them back. A turn that fails while running keeps
        // none of its names, but the compiler tables must still count what
        // the VM has, or the next turn's first class or enum is numbered as
        // one the VM already built for this one.
        if !has_new_slots {
            staged_tables.module_slots = old_module_slots;
        }

        crate::vm::trace::clear();

        // Execute newly loaded dependency modules first (in post-order).
        for (i, via) in dep_via.iter().enumerate() {
            let chunk_idx = base_chunk_idx + i;
            let at_import = |e: RuntimeError| match via {
                None => e,
                Some(span) => imported_failure(e, &all_sources[i], span.clone()),
            };
            for (pkg, span) in &all_dynamic[i] {
                if let Err(e) =
                    saule_runtime::dynamic_packages::preload(pkg, span.clone()).map_err(at_import)
                {
                    return Err(self.failed_run(e, staged_tables, None, label, source));
                }
            }
            if let Err(e) = self.vm.run_module(chunk_idx).map_err(at_import) {
                return Err(self.failed_run(e, staged_tables, None, label, source));
            }
        }

        let ephemeral = turn_is_ephemeral.then_some(last_idx);

        // Preload any dynamic native packages imported directly by this turn.
        let turn_dyn_idx = all_dynamic.len() - 1;
        for (pkg, span) in &all_dynamic[turn_dyn_idx] {
            if let Err(e) = saule_runtime::dynamic_packages::preload(pkg, span.clone()) {
                return Err(self.failed_run(e, staged_tables, ephemeral, label, source));
            }
        }

        let results = match self.vm.run_module(last_idx) {
            Ok(v) => v,
            Err(e) => return Err(self.failed_run(e, staged_tables, ephemeral, label, source)),
        };

        if turn_is_ephemeral {
            self.vm.pop_ephemeral_chunk(last_idx);
        }

        // 8. Commit turn state to the session!
        self.tables = staged_tables;
        self.imported_index = staged_index;
        self.imported_paths = staged_paths;
        self.imported_exports = staged_exports;

        // Commit imported names from this turn.
        let (_, own_ifaces, _, own_iface_methods, own_iface_params) =
            saule_semantic::build_registry(&ast);

        let slot_of = |name: &str| -> Option<u16> {
            let local = bindings
                .module_slots
                .iter()
                .position(|s| s.as_ref() == name)
                .and_then(|i| u16::try_from(i).ok())?;
            if let Some(&g) = slot_overrides.get(&local) {
                Some(g)
            } else {
                u16::try_from(turn_slot_base + local as usize).ok()
            }
        };

        // First commit imported symbols (in source order).
        for edge in &turn_unit.imports {
            match &edge.target {
                Target::Native(vals) | Target::Dynamic { exports: vals, .. } => {
                    for (orig, local) in edge.names.bind(vals.keys().map(String::as_str)) {
                        if let Some(v) = vals.get(&orig) {
                            self.clear_name(&local);
                            self.native_imports.insert(local.clone(), v.clone());
                            self.copy_seed_name(&local, &import_seed);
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
                                if let Some(g) = slot_of(&local) {
                                    self.slots.insert(local.clone(), g);
                                }
                            }
                            Export::Enum(idx) => {
                                self.layouts.enums.insert(local.clone(), *idx);
                                if let Some(g) = slot_of(&local) {
                                    self.slots.insert(local.clone(), g);
                                }
                            }
                            Export::Interface(idx) => {
                                self.layouts.interfaces.insert(local.clone(), *idx);
                            }
                            Export::Value { slot: from_slot } => {
                                if let Some(g) = slot_of(&local) {
                                    self.slots.insert(local.clone(), g);
                                }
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
                        self.copy_seed_name(&local, &import_seed);
                        self.record_wildcard(&local);
                    }
                }
            }
        }

        // Next commit this turn's own top-level declarations (they win over
        // imports in the same turn).
        for stmt in &ast.stmts {
            match &stmt.value {
                Stmt::Local { name, .. } => {
                    self.clear_value_name(name);
                    if let Some(g) = slot_of(name) {
                        self.slots.insert(name.clone(), g);
                    }
                    self.var_names.insert(name.clone());
                    if let Some(ty) = check.locals.get(name) {
                        self.seed.variables.insert(name.clone(), ty.clone());
                    }
                    self.record_wildcard(name);
                }
                Stmt::LocalMulti { names, .. } => {
                    for (name, _, _) in names {
                        self.clear_value_name(name);
                        if let Some(g) = slot_of(name) {
                            self.slots.insert(name.clone(), g);
                        }
                        self.var_names.insert(name.clone());
                        if let Some(ty) = check.locals.get(name) {
                            self.seed.variables.insert(name.clone(), ty.clone());
                        }
                        self.record_wildcard(name);
                    }
                }
                Stmt::Decl(d) => match &d.value {
                    Decl::Variable { name, ty, .. } => {
                        self.clear_value_name(name);
                        if let Some(g) = slot_of(name) {
                            self.slots.insert(name.clone(), g);
                        }
                        self.var_names.insert(name.clone());
                        if let Some(t) = ty.as_ref().or_else(|| check.locals.get(name)) {
                            self.seed.variables.insert(name.clone(), t.clone());
                        }
                        self.record_wildcard(name);
                    }
                    Decl::Function { name, params, .. } => {
                        self.clear_value_name(name);
                        if let Some(g) = slot_of(name) {
                            self.slots.insert(name.clone(), g);
                        }
                        self.fn_params.insert(name.clone(), params.clone());
                        if let Some(sig) = finalized_functions.get(name) {
                            self.seed.functions.insert(name.clone(), sig.clone());
                        }
                        self.record_wildcard(name);
                    }
                    Decl::Class { name, .. } => {
                        self.clear_name(name);
                        if let Some(idx) = turn_layouts.get(name) {
                            self.layouts.index.insert(name.clone(), idx);
                        }
                        if let Some(g) = slot_of(name) {
                            self.slots.insert(name.clone(), g);
                        }
                        if let Some(info) = finalized_classes.get(name) {
                            self.seed.classes.insert(name.clone(), info.clone());
                        }
                        self.record_wildcard(name);
                    }
                    Decl::Enum { name, .. } => {
                        self.clear_name(name);
                        if let Some(idx) = turn_layouts.enum_of(name) {
                            self.layouts.enums.insert(name.clone(), idx);
                        }
                        if let Some(g) = slot_of(name) {
                            self.slots.insert(name.clone(), g);
                        }
                        if let Some(info) = finalized_enums.get(name) {
                            self.seed.enums.insert(name.clone(), info.clone());
                        }
                        self.record_wildcard(name);
                    }
                    Decl::Interface { name, .. } => {
                        self.clear_name(name);
                        if let Some(idx) = turn_layouts.interface_of(name) {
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
                        if let Some(info) = finalized_aliases.get(name) {
                            self.seed.aliases.insert(name.clone(), info.clone());
                        }
                    }
                    Decl::Import { .. } => {}
                },
                _ => {}
            }
        }

        // 9. Decide whether to return a printable result value.
        let value = match last_expr_info {
            Some(true) => {
                // Void call (`println`, `Table.push`, etc.): suppress `nil`,
                // but still show non-nil if a dynamic call returned one.
                let v = results.into_iter().next().unwrap_or(Value::Nil);
                if matches!(v, Value::Nil) {
                    None
                } else {
                    Some(v)
                }
            }
            Some(false) => Some(results.into_iter().next().unwrap_or(Value::Nil)),
            None => None,
        };

        Ok(EvalOutcome {
            value,
            ty: last_expr_ty_str,
        })
    }

    /// A turn whose chunks were appended failed while running: put the VM
    /// back to no call in progress, and keep the compiler tables the VM now
    /// matches (see the note where the chunks are appended). Nothing else of
    /// the turn is committed: none of its names, imports or types.
    fn failed_run(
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

/// Returns `true` when `source` is syntactically incomplete (needs more lines
/// before execution) — e.g. an unclosed `fn`/`if`/`while`/`for`/`class`/`enum`/
/// `match`/`try` block, unclosed `(`/ `[` / `{`, unterminated block comment,
/// or multi-line string literal.
///
/// Uses the real Saule lexer and parser so single-line lambdas (`fn(x) => x`),
/// function types (`fn(integer) -> integer`), `repeat ... until`, and nested
/// constructs are all detected with 100% grammar fidelity.
pub fn is_incomplete(source: &str) -> bool {
    if source.trim().is_empty() {
        return false;
    }
    let tokens = match saule_lexer::Lexer::new(source).tokenize() {
        Ok(t) => t,
        Err(LexerError::UnterminatedBlockComment(_) | LexerError::UnterminatedString(_)) => {
            return true;
        }
        Err(_) => return false,
    };
    match saule_parser::parse(tokens) {
        Ok(_) => false,
        Err(ParseError::Eof { .. }) => true,
        Err(ParseError::Expected { found, .. }) => found == "end of input",
        Err(_) => false,
    }
}

/// Format a runtime [`Value`] for REPL output.
///
/// Strings are quoted and escaped, tables are expanded recursively with cycle
/// detection, instances invoke `OpToString` if implemented or display their
/// fields otherwise, and tuple enum variants display their payloads.
pub fn format_value(value: &Value) -> String {
    let mut seen = HashSet::new();
    format_value_inner(value, &mut seen)
}

fn format_value_inner(value: &Value, seen: &mut HashSet<usize>) -> String {
    match value {
        Value::Nil => "nil".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(_) => value.to_display_string(),
        Value::Str(s) => quote_saule_string(s.as_str()),
        Value::Table(t) => {
            let ptr = Rc::as_ptr(t) as usize;
            if !seen.insert(ptr) {
                return "{...}".to_string();
            }
            let tbl = t.borrow();
            let mut parts = Vec::with_capacity(tbl.array.len() + tbl.map.len());
            for elem in tbl.array.iter() {
                parts.push(format_value_inner(elem, seen));
            }
            let mut map_entries: Vec<_> = tbl.map.iter().collect();
            map_entries.sort_by_key(|(a, _)| *a);
            for (k, v) in map_entries {
                let key_str = match k {
                    saule_runtime::value::TableKey::Str(s) if is_plain_ident(s.as_str()) => {
                        s.as_str().to_string()
                    }
                    saule_runtime::value::TableKey::Str(s) => {
                        format!("[{}]", quote_saule_string(s.as_str()))
                    }
                    saule_runtime::value::TableKey::Int(i) => format!("[{i}]"),
                    saule_runtime::value::TableKey::Bool(b) => format!("[{b}]"),
                };
                parts.push(format!("{key_str}: {}", format_value_inner(v, seen)));
            }
            seen.remove(&ptr);
            if parts.is_empty() {
                "{}".to_string()
            } else {
                format!("{{ {} }}", parts.join(", "))
            }
        }
        Value::Instance(inst) => {
            let has_to_string = inst.borrow().class.lookup_method("toString").is_some();
            if has_to_string && let Ok(rendered) = saule_runtime::ops::display_value_native(value) {
                return rendered;
            }
            let ptr = Rc::as_ptr(inst) as usize;
            let borrowed = inst.borrow();
            if !seen.insert(ptr) {
                return format!("{} {{ ... }}", borrowed.class.name);
            }
            let mut fields = Vec::new();
            for (name, val) in borrowed.iter_fields() {
                fields.push(format!("{name} = {}", format_value_inner(val, seen)));
            }
            seen.remove(&ptr);
            if fields.is_empty() {
                format!("{} {{}}", borrowed.class.name)
            } else {
                format!("{} {{ {} }}", borrowed.class.name, fields.join(", "))
            }
        }
        Value::EnumVariant(ev) => {
            let is_tuple = ev
                .enum_obj
                .borrow()
                .as_ref()
                .is_some_and(|e| e.tuple_variants.contains_key(ev.variant_name.as_str()));
            if is_tuple && let Some(Value::Table(t)) = ev.value() {
                let args: Vec<String> = t
                    .borrow()
                    .array
                    .iter()
                    .map(|v| format_value_inner(v, seen))
                    .collect();
                return format!(
                    "{}.{}({})",
                    ev.enum_name.as_str(),
                    ev.variant_name.as_str(),
                    args.join(", ")
                );
            }
            format!("{}.{}", ev.enum_name.as_str(), ev.variant_name.as_str())
        }
        other => other.to_display_string(),
    }
}

fn quote_saule_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn is_plain_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn format_fn_sig(sig: &saule_semantic::FunctionSig) -> String {
    let mut out = String::from("fn");
    if !sig.type_params.is_empty() {
        out.push('<');
        out.push_str(&sig.type_params.join(", "));
        out.push('>');
    }
    out.push('(');
    for (i, p) in sig.params.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        if p.variadic {
            out.push_str("...");
        }
        out.push_str(&p.name);
        out.push_str(": ");
        out.push_str(&saule_typeck::type_to_string(&p.ty));
        if p.default.is_some() {
            out.push_str(" = ...");
        }
    }
    out.push(')');
    if let Some(ret) = &sig.return_ty {
        out.push_str(" -> ");
        out.push_str(&saule_typeck::type_to_string(ret));
    }
    out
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

fn merge_import_seed_into(target: &mut ModuleSeed, incoming: &ModuleSeed) {
    let mut imported_names: HashSet<&str> = HashSet::new();
    imported_names.extend(incoming.classes.keys().map(String::as_str));
    imported_names.extend(incoming.interfaces.keys().map(String::as_str));
    imported_names.extend(incoming.enums.keys().map(String::as_str));
    imported_names.extend(incoming.functions.keys().map(String::as_str));
    imported_names.extend(incoming.variables.keys().map(String::as_str));
    imported_names.extend(incoming.aliases.keys().map(String::as_str));

    for name in &imported_names {
        target.classes.remove(*name);
        target.interfaces.remove(*name);
        target.interface_methods.remove(*name);
        target.interface_type_params.remove(*name);
        target.enums.remove(*name);
        target.functions.remove(*name);
        target.variables.remove(*name);
        target.aliases.remove(*name);
    }

    target.classes.extend(incoming.classes.clone());
    target.interfaces.extend(incoming.interfaces.clone());
    target
        .interface_methods
        .extend(incoming.interface_methods.clone());
    target
        .interface_type_params
        .extend(incoming.interface_type_params.clone());
    target.enums.extend(incoming.enums.clone());
    target.functions.extend(incoming.functions.clone());
    target.variables.extend(incoming.variables.clone());
    target.aliases.extend(incoming.aliases.clone());

    match (&mut target.wildcard_names, &incoming.wildcard_names) {
        (Some(dst), Some(src)) => dst.extend(src.iter().cloned()),
        (_, None) => target.wildcard_names = None,
        (None, Some(src)) => target.wildcard_names = Some(src.clone()),
    }
    target.unexported.extend(incoming.unexported.clone());
}

/// A runtime failure as a report, drawn against the turn that ran.
///
/// A failure inside a function an earlier turn declared arrives anchored in
/// that turn (`RuntimeError::InModule`), which is right, but its wrapper is
/// worded for a file a program imported: "runtime error in `<repl:3>`" around
/// the actual error. An earlier turn is not something the user imported, so
/// the error is shown on its own, still drawn against the turn it points at.
/// A `:load`ed or imported file keeps the wrapper, which names a real file.
fn runtime_report(e: RuntimeError, label: &str, source: &str) -> Report {
    match e {
        RuntimeError::InModule {
            module_label,
            inner,
        } if module_label.starts_with("<repl:") => Report::new_boxed(inner),
        e => Report::new(e).with_source_code(NamedSource::new(label, source.to_string())),
    }
}

fn with_source<E>(err: E, label: &str, source: &str) -> ReplError
where
    E: miette::Diagnostic + Send + Sync + 'static,
{
    ReplError::from_report(
        Report::new(err).with_source_code(NamedSource::new(label, source.to_string())),
    )
}

fn program_error_to_repl(err: ProgramError, label: &str, source: &str) -> ReplError {
    match err {
        ProgramError::Entry(diag) => ReplError::from_report(Report::new(*diag)),
        other => with_source(other, label, source),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> ReplSession {
        ReplSession::new(std::env::temp_dir()).expect("init repl session")
    }

    #[test]
    fn basic_expressions_and_locals() {
        let mut repl = session();

        let r = repl.eval("1 + 2 * 3").unwrap();
        assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("7"));
        assert_eq!(r.ty.as_deref(), Some("integer"));

        let r = repl.eval("local x = 10").unwrap();
        assert!(r.value.is_none());

        let r = repl.eval("x * 4").unwrap();
        assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("40"));

        let r = repl.eval("x = x + 5").unwrap();
        assert!(r.value.is_none());

        let r = repl.eval("x").unwrap();
        assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("15"));
    }

    #[test]
    fn live_mutation_and_closures_across_turns() {
        let mut repl = session();

        repl.eval("local count = 0").unwrap();
        repl.eval("fn inc() -> integer\n count += 1\n return count\nend")
            .unwrap();

        assert_eq!(
            repl.eval("inc()").unwrap().value.as_ref().map(format_value),
            Some("1".into())
        );
        assert_eq!(
            repl.eval("inc()").unwrap().value.as_ref().map(format_value),
            Some("2".into())
        );
        assert_eq!(
            repl.eval("count").unwrap().value.as_ref().map(format_value),
            Some("2".into())
        );

        repl.eval("count = 100").unwrap();
        assert_eq!(
            repl.eval("inc()").unwrap().value.as_ref().map(format_value),
            Some("101".into())
        );
    }

    #[test]
    fn shadowing_and_redeclaration_preserve_old_closures() {
        let mut repl = session();

        repl.eval("local x = 10").unwrap();
        repl.eval("fn getOld() -> integer\n return x\nend").unwrap();
        // Redeclare using old value.
        repl.eval("local x = x + 5").unwrap();
        assert_eq!(
            repl.eval("x").unwrap().value.as_ref().map(format_value),
            Some("15".into())
        );
        assert_eq!(
            repl.eval("getOld()")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("10".into())
        );

        // Redeclare with a different type — old closure stays sound.
        repl.eval("local x = \"hello\"").unwrap();
        assert_eq!(
            repl.eval("x").unwrap().value.as_ref().map(format_value),
            Some("\"hello\"".into())
        );
        assert_eq!(
            repl.eval("getOld()")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("10".into())
        );
    }

    #[test]
    fn classes_inheritance_statics_and_tostring() {
        let mut repl = session();

        repl.eval(
            "class Point implements OpToString
                x: integer
                y: integer
                static created: integer = 0
                fn init(x: integer, y: integer)
                    self.x = x
                    self.y = y
                    Point.created += 1
                end
                fn toString() -> string
                    return \"(\" .. tostring(self.x) .. \", \" .. tostring(self.y) .. \")\"
                end
            end",
        )
        .unwrap();

        repl.eval("local p = Point(3, 4)").unwrap();
        assert_eq!(
            repl.eval("p").unwrap().value.as_ref().map(format_value),
            Some("(3, 4)".into())
        );
        assert_eq!(
            repl.eval("Point.created")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("1".into())
        );

        // Subclass declared in a later turn extends the class from an earlier turn.
        repl.eval(
            "class Point3D extends Point
                z: integer
                fn init(x: integer, y: integer, z: integer)
                    self.super(x, y)
                    self.z = z
                end
                fn sum() -> integer
                    return self.x + self.y + self.z
                end
            end",
        )
        .unwrap();

        repl.eval("local p3 = Point3D(1, 2, 3)").unwrap();
        assert_eq!(
            repl.eval("p3.sum()")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("6".into())
        );
        assert_eq!(
            repl.eval("Point.created")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("2".into())
        );
    }

    #[test]
    fn enums_match_and_type_aliases_across_turns() {
        let mut repl = session();

        repl.eval(
            "enum Shape
                Circle(r: integer)
                Square(s: integer)
            end",
        )
        .unwrap();

        repl.eval("type Shapes = table<Shape>").unwrap();
        repl.eval("local s = Shape.Circle(5)").unwrap();
        assert_eq!(
            repl.eval("s").unwrap().value.as_ref().map(format_value),
            Some("Shape.Circle(5)".into())
        );

        let r = repl
            .eval(
                "match s
                    case Shape.Circle(r) then r * 2
                    case Shape.Square(side) then side * 4
                end",
            )
            .unwrap();
        assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("10"));
    }

    #[test]
    fn named_and_default_args_across_turns() {
        let mut repl = session();

        repl.eval(
            "fn greet(name: string, greeting: string = \"hi\") -> string
                return greeting .. \", \" .. name
            end",
        )
        .unwrap();

        assert_eq!(
            repl.eval("greet(\"Saule\")")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("\"hi, Saule\"".into())
        );
        assert_eq!(
            repl.eval("greet(greeting: \"yo\", name: \"world\")")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("\"yo, world\"".into())
        );
    }

    #[test]
    fn errors_do_not_corrupt_session() {
        let mut repl = session();
        repl.eval("local x = 42").unwrap();

        // Syntax error
        assert!(repl.eval("local =").is_err());
        // Semantic error
        assert!(repl.eval("nonexistent + 1").is_err());
        // Type error
        assert!(repl.eval("x = \"nope\"").is_err());
        // Runtime error (division by zero / explicit error)
        assert!(repl.eval("local bad: integer = error(\"boom\")").is_err());

        // `x` is untouched and `bad` was NOT leaked into scope.
        assert_eq!(
            repl.eval("x").unwrap().value.as_ref().map(format_value),
            Some("42".into())
        );
        assert!(repl.eval("bad").is_err());
    }

    #[test]
    fn void_call_suppresses_nil_but_bare_nil_prints() {
        let mut repl = session();

        let (cap, out) = saule_runtime::output::capture(|| repl.eval("println(\"hello\")"));
        assert_eq!(cap.text(), "hello\n");
        assert!(out.unwrap().value.is_none());

        let r = repl.eval("nil").unwrap();
        assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("nil"));

        repl.eval("local maybe: integer? = nil").unwrap();
        let r = repl.eval("maybe").unwrap();
        assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("nil"));
    }

    #[test]
    fn type_of_and_env_and_reset() {
        let mut repl = session();
        repl.eval("local n = 10").unwrap();
        repl.eval("fn dbl(x: integer) -> integer return x * 2 end")
            .unwrap();

        assert_eq!(repl.type_of("n + 5").unwrap(), "integer");
        assert_eq!(repl.type_of("dbl").unwrap(), "fn(integer) -> integer");

        let env = repl.env_entries();
        assert!(env.iter().any(|e| e.name == "n" && e.kind == EnvKind::Var));
        assert!(
            env.iter()
                .any(|e| e.name == "dbl" && e.kind == EnvKind::Function)
        );

        repl.reset().unwrap();
        assert!(repl.env_entries().is_empty());
        assert!(repl.eval("n").is_err());
    }

    #[test]
    fn table_and_cycle_formatting() {
        let mut repl = session();
        let r = repl.eval("{1, 2, 3}").unwrap();
        assert_eq!(
            r.value.as_ref().map(format_value).as_deref(),
            Some("{ 1, 2, 3 }")
        );

        repl.eval("local t: table<any, any> = { a: 1 }").unwrap();
        repl.eval("t[\"self\"] = t").unwrap();
        let r = repl.eval("t").unwrap();
        assert_eq!(
            r.value.as_ref().map(format_value).as_deref(),
            Some("{ a: 1, self: {...} }")
        );
    }

    #[test]
    fn multiline_completeness_detection() {
        assert!(!is_incomplete(""));
        assert!(!is_incomplete("1 + 2"));
        assert!(!is_incomplete("local f = fn(x) => x + 1"));
        assert!(!is_incomplete("local x = 10"));

        assert!(is_incomplete("fn foo(x: integer) -> integer"));
        assert!(is_incomplete("if true then"));
        assert!(is_incomplete("local t = {1, 2,"));
        assert!(is_incomplete("local x = (1 +"));
        assert!(is_incomplete("repeat"));
        assert!(is_incomplete("--[[ comment"));
        assert!(is_incomplete("local s = \"multiline"));

        // Real syntax error is complete (should error immediately, not wait).
        assert!(!is_incomplete("local = 1"));
        assert!(!is_incomplete("1 + * 2"));
    }

    #[test]
    fn imports_from_local_module_work_across_turns() {
        let tmp =
            std::env::temp_dir().join(format!("saule_repl_import_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(
            tmp.join("math_helper.sau"),
            "export calls: integer = 0\n\
             export fn triple(n: integer) -> integer\n\
                 calls += 1\n\
                 return n * 3\n\
             end\n\
             export class Box\n\
                 v: integer\n\
                 fn init(v: integer)\n\
                     self.v = v\n\
                 end\n\
             end\n",
        )
        .unwrap();

        let mut repl = ReplSession::new(tmp.clone()).unwrap();
        repl.eval("from \"math_helper\" import triple, Box")
            .unwrap();
        assert_eq!(
            repl.eval("triple(7)")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("21".into())
        );
        repl.eval("local b = Box(9)").unwrap();
        assert_eq!(
            repl.eval("b.v").unwrap().value.as_ref().map(format_value),
            Some("9".into())
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn many_expression_turns_pop_ephemeral_chunks() {
        let mut repl = session();
        repl.eval("local base = 10").unwrap();
        let initial_chunks = repl.vm.chunk_count();
        for i in 0..300 {
            let r = repl.eval(&format!("base + {i}")).unwrap();
            assert_eq!(
                r.value.as_ref().map(format_value).as_deref(),
                Some(format!("{}", 10 + i).as_str())
            );
        }
        assert_eq!(
            repl.vm.chunk_count(),
            initial_chunks,
            "pure expression turns should pop ephemeral chunks"
        );
    }

    #[test]
    fn coroutines_persist_across_turns() {
        let mut repl = session();
        repl.eval(
            "local co: Coroutine<integer> = Coroutine.create(fn(y)
                y.yield(10)
                y.yield(20)
                y.yield(30)
            end)",
        )
        .unwrap();
        assert_eq!(
            repl.eval("co.resume()")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("10".into())
        );
        assert_eq!(
            repl.eval("co.resume()")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("20".into())
        );
        assert_eq!(
            repl.eval("co.resume()")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("30".into())
        );
    }

    #[test]
    fn load_file_populates_session() {
        let tmp = std::env::temp_dir().join(format!("saule_repl_load_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let script = tmp.join("seed.sau");
        std::fs::write(
            &script,
            "local answer = 42
fn plus(n: integer) -> integer
    return answer + n
end
",
        )
        .unwrap();

        let mut repl = ReplSession::new(tmp.clone()).unwrap();
        repl.load_file(&script).unwrap();
        assert_eq!(
            repl.eval("plus(8)")
                .unwrap()
                .value
                .as_ref()
                .map(format_value),
            Some("50".into())
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// What the REPL would print for `src`: `None` for nothing, the error's
    /// text when it fails.
    fn shown(repl: &mut ReplSession, src: &str) -> Option<String> {
        match repl.eval(src) {
            Ok(out) => out.value.as_ref().map(format_value),
            Err(e) => Some(format!("error: {e}")),
        }
    }

    /// The source text a report's first label points at, read the way a
    /// renderer reads it.
    fn labelled_text(report: &Report) -> String {
        let source = report.source_code().expect("the report has a source");
        let label = report.labels().and_then(|mut l| l.next()).expect("a label");
        let span = source
            .read_span(label.inner(), 0, 0)
            .expect("the label is inside its source");
        String::from_utf8_lossy(span.data()).into_owned()
    }

    #[test]
    fn a_class_declared_by_a_failing_turn_does_not_take_the_next_ones_place() {
        // The VM keeps a failed turn's classes; the compiler tables used to
        // forget them, so the next class was numbered as the failed one and
        // its instances were built as that class.
        let mut repl = session();
        assert!(
            repl.eval(
                "class A\n    fn hi() -> string\n        return \"A\"\n    end\nend\n\
                 throw Error(\"after A\")"
            )
            .is_err()
        );
        repl.eval("class B\n    fn hi() -> string\n        return \"B\"\n    end\nend")
            .unwrap();
        assert_eq!(shown(&mut repl, "B()").as_deref(), Some("B {}"));
        assert_eq!(shown(&mut repl, "B().hi()").as_deref(), Some("\"B\""));
        // The failed turn's name was not kept.
        assert!(repl.eval("A()").is_err());

        // Enums are numbered the same way.
        assert!(
            repl.eval("enum E\n    X\nend\nthrow Error(\"after E\")")
                .is_err()
        );
        repl.eval("enum F\n    Y\nend").unwrap();
        assert_eq!(shown(&mut repl, "F.Y").as_deref(), Some("F.Y"));
    }

    #[test]
    fn many_failing_turns_between_declarations_keep_every_class_itself() {
        let mut repl = session();
        repl.eval("local nothing: integer? = nil").unwrap();
        for i in 0..40 {
            repl.eval(&format!("class Ok{i}\n    n: integer = {i}\nend"))
                .unwrap();
            assert!(
                repl.eval(&format!(
                    "class Failed{i}\nend\nlocal v{i}: integer = 1\nthrow Error(\"no\")"
                ))
                .is_err()
            );
            // A turn of expressions alone that fails while running — the
            // kind whose chunk is dropped again — between the two.
            let err = repl.eval("nothing!").unwrap_err();
            assert!(err.to_string().contains("nil"), "{err}");
        }
        for i in 0..40 {
            assert_eq!(
                shown(&mut repl, &format!("Ok{i}()")),
                Some(format!("Ok{i} {{ n = {i} }}"))
            );
            assert!(repl.eval(&format!("v{i}")).is_err());
        }
    }

    #[test]
    fn a_nil_check_narrows_an_earlier_turns_variable() {
        let mut repl = session();
        repl.eval("local p: string? = \"a\"").unwrap();
        repl.eval("local out = \"\"\nif p != nil then\n    out = String.upper(p)\nend")
            .unwrap();
        assert_eq!(shown(&mut repl, "out").as_deref(), Some("\"A\""));
        repl.eval("while p != nil do\n    out = out .. String.upper(p)\n    p = nil\nend")
            .unwrap();
        assert_eq!(shown(&mut repl, "out").as_deref(), Some("\"AA\""));
        // Narrowing does not outlive its turn: `p` is `string?` again.
        assert!(repl.eval("String.upper(p)").is_err());
    }

    #[test]
    fn a_call_with_no_return_type_prints_nothing_but_a_typed_nil_does() {
        let mut repl = session();
        repl.eval("fn hi()\n    local x = 1\nend").unwrap();
        assert_eq!(shown(&mut repl, "hi()"), None);
        repl.eval("fn maybe() -> integer?\n    return nil\nend")
            .unwrap();
        assert_eq!(shown(&mut repl, "maybe()").as_deref(), Some("nil"));
        assert_eq!(shown(&mut repl, "nil").as_deref(), Some("nil"));
    }

    #[test]
    fn a_type_alias_and_a_value_share_a_name_across_turns() {
        let mut repl = session();
        repl.eval("type Size = integer").unwrap();
        repl.eval("fn Size(w: integer, h: integer) -> Size\n    return w * h\nend")
            .unwrap();
        assert_eq!(shown(&mut repl, "Size(3, 4)").as_deref(), Some("12"));
        repl.eval("local area: Size = Size(2, 5)").unwrap();
        assert_eq!(shown(&mut repl, "area").as_deref(), Some("10"));
        // An alias alone is still not a value.
        repl.eval("type Only = integer").unwrap();
        assert!(repl.eval("Only").is_err());
    }

    #[test]
    fn a_generic_interface_from_an_earlier_turn_keeps_its_type_parameters() {
        let mut repl = session();
        repl.eval("interface Box<T>\n    fn get() -> T\nend")
            .unwrap();
        repl.eval(
            "class IntBox implements Box<integer>\n    v: integer = 5\n    \
             fn get() -> integer\n        return self.v\n    end\nend",
        )
        .unwrap();
        repl.eval("fn unbox(b: Box<integer>) -> integer\n    return b.get() + 1\nend")
            .unwrap();
        assert_eq!(shown(&mut repl, "unbox(IntBox())").as_deref(), Some("6"));
    }

    #[test]
    fn a_failure_in_an_earlier_turns_function_is_reported_on_its_own() {
        let mut repl = session();
        repl.eval("fn deep(n: integer) -> integer\n    return 1 + deep(n + 1)\nend")
            .unwrap();
        let err = repl.eval("deep(0)").unwrap_err();
        let text = err.reports[0].to_string();
        assert!(text.starts_with("stack overflow"), "{text}");
        assert_eq!(labelled_text(&err.reports[0]), "deep(n + 1)");
        // And the session goes on.
        assert_eq!(shown(&mut repl, "1 + 1").as_deref(), Some("2"));
    }

    #[test]
    fn an_uncaught_throw_in_an_earlier_turns_function_points_into_that_turn() {
        let mut repl = session();
        repl.eval("fn boom() -> integer\n    throw Error(\"kaboom\")\nend")
            .unwrap();
        let err = repl.eval("boom()").unwrap_err();
        assert_eq!(labelled_text(&err.reports[0]), "throw Error(\"kaboom\")");
        // One in the turn itself is drawn against the turn.
        let err = repl.eval("throw Error(\"here\")").unwrap_err();
        assert_eq!(labelled_text(&err.reports[0]), "throw Error(\"here\")");
    }

    #[test]
    fn a_callbacks_failure_from_an_earlier_turn_keeps_its_message() {
        let mut repl = session();
        repl.eval(
            "fn cmp(a: integer, b: integer) -> boolean\n    local x: integer? = nil\n    \
             return x! < b\nend",
        )
        .unwrap();
        repl.eval(
            "local msg = \"\"\ntry\n    Table.sort({2, 1}, cmp)\ncatch e: RuntimeError\n    \
             msg = e.message\nend",
        )
        .unwrap();
        let msg = shown(&mut repl, "msg").unwrap();
        assert!(msg.contains("force-unwrapped a `nil` value"), "{msg}");
        assert!(!msg.contains("<repl:"), "{msg}");
    }

    /// Run `src` as a turn that would never end, stopping it from another
    /// thread the way the CLI's Ctrl-C handler does, and hand back why it
    /// failed. The flag is set again and again until the turn returns: the
    /// turn clears it as it starts, and a stop set before that is not for it.
    fn stopped(repl: &mut ReplSession, src: &str) -> String {
        let flag = repl.interrupt_flag();
        let done = Arc::new(AtomicBool::new(false));
        let stopper = {
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    flag.store(true, Ordering::Relaxed);
                }
            })
        };
        let started = std::time::Instant::now();
        let out = repl.eval(src);
        done.store(true, Ordering::Relaxed);
        stopper.join().unwrap();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "took {:?} to stop",
            started.elapsed()
        );
        match out {
            Ok(o) => panic!(
                "`{src}` finished instead of being stopped: {:?}",
                o.value.as_ref().map(format_value)
            ),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn ctrl_c_stops_every_kind_of_loop() {
        let mut repl = session();
        repl.eval("local kept = 7\nlocal n = 0\nlocal f = 0.5")
            .unwrap();
        for (what, src) in [
            ("an empty while", "while true do\nend"),
            // Arithmetic alone, which runs on plain numbers (`vm::plain`).
            ("an arithmetic while", "while true do\n    n = n + 1\nend"),
            (
                "a while on a local",
                "local i = 0\nwhile i >= 0 do\n    i = i + 1\nend",
            ),
            ("a repeat", "repeat\n    n = n + 1\nuntil n < 0"),
            (
                "a numeric for",
                "for i = 1, 4000000000000000000 do\n    n = n + i\nend",
            ),
            (
                "a numeric for, empty",
                "for i = 1, 4000000000000000000 do\nend",
            ),
            (
                "a float for",
                "for x: float = 0.0, 1.0, 0.0000000000000001 do\n    f = f + x\nend",
            ),
            (
                "a float for, empty",
                "for x: float = 0.0, 1.0, 0.0000000000000001 do\nend",
            ),
            (
                "a table loop",
                "local t: table<integer> = {1, 2, 3}\nlocal i = 1\n\
                 while true do\n    i = t[1] + t[2]\nend",
            ),
            (
                "nested loops",
                "for i = 1, 1000000000 do\n    for j = 1, 1000000000 do\n        n = i + j\n    end\nend",
            ),
            (
                "a loop calling",
                "fn step(x: integer) -> integer\n    return x + 1\nend\n\
                 while true do\n    n = step(n)\nend",
            ),
            (
                "a loop over a string",
                "local s = \"\"\nwhile true do\n    s = String.sub(s .. \"ab\", 1, 4)\nend",
            ),
        ] {
            let err = stopped(&mut repl, src);
            assert!(err.contains("interrupted"), "{what}: {err}");
            assert_eq!(shown(&mut repl, "kept").as_deref(), Some("7"), "{what}");
            assert_eq!(shown(&mut repl, "1 + 1").as_deref(), Some("2"), "{what}");
        }
    }

    #[test]
    fn ctrl_c_stops_recursion_that_never_loops() {
        let mut repl = session();
        repl.eval(
            "fn fib(n: integer) -> integer\n    if n < 2 then\n        return n\n    end\n    \
             return fib(n - 1) + fib(n - 2)\nend",
        )
        .unwrap();
        let err = stopped(&mut repl, "fib(80)");
        assert!(err.contains("interrupted"), "{err}");

        // A tail call replaces its frame: no depth limit ever ends it.
        repl.eval("fn spin(n: integer) -> integer\n    return spin(n + 1)\nend")
            .unwrap();
        let err = stopped(&mut repl, "spin(0)");
        assert!(err.contains("interrupted"), "{err}");

        // A method, calling itself through `self`.
        repl.eval(
            "class Walker\n    fn walk(n: integer) -> integer\n        if n < 2 then\n            \
             return n\n        end\n        return self.walk(n - 1) + self.walk(n - 2)\n    \
             end\nend",
        )
        .unwrap();
        let err = stopped(&mut repl, "Walker().walk(80)");
        assert!(err.contains("interrupted"), "{err}");
        assert_eq!(shown(&mut repl, "fib(10)").as_deref(), Some("55"));
    }

    #[test]
    fn ctrl_c_is_not_something_a_catch_can_take() {
        let mut repl = session();
        repl.eval("local caught = 0").unwrap();
        // The loop's own `catch` takes the failures it was written for, and
        // must not take the stop.
        let err = stopped(
            &mut repl,
            "while true do\n    try\n        local z: integer? = nil\n        local w = z!\n    \
             catch e: RuntimeError\n        caught = caught + 1\n    end\nend",
        );
        assert!(err.contains("interrupted"), "{err}");
        let before = shown(&mut repl, "caught").unwrap();
        assert_ne!(before, "0", "the loop's own failures were caught");

        // A `catch` around a callback that a native turns into its own
        // failure is not handed the stop either.
        repl.eval("local sorted = false").unwrap();
        let err = stopped(
            &mut repl,
            "try\n    Table.sort({3, 1, 2}, fn(a: integer, b: integer) -> boolean\n        \
             while true do\n        end\n        return a < b\n    end)\n\
             catch e: RuntimeError\n    sorted = true\nend",
        );
        assert!(err.contains("interrupted"), "{err}");
        assert_eq!(shown(&mut repl, "sorted").as_deref(), Some("false"));
    }

    #[test]
    fn ctrl_c_stops_a_coroutine_and_whoever_resumed_it() {
        let mut repl = session();
        repl.eval(
            "local co: Coroutine<integer> = Coroutine.create(fn(c)\n    \
             while true do\n    end\nend)",
        )
        .unwrap();
        let err = stopped(&mut repl, "co.resume()");
        assert!(err.contains("interrupted"), "{err}");
        // The coroutine was stopped part-way, so it is over, and says why.
        assert_eq!(shown(&mut repl, "co.status()").as_deref(), Some("\"dead\""));
        let why = shown(&mut repl, "co.error()").unwrap();
        assert!(why.contains("interrupted"), "{why}");

        // A generator driven by a loop, stopped inside the generator.
        repl.eval(
            "local gen: Coroutine<integer> = Coroutine.create(fn(c)\n    local i = 0\n    \
             while true do\n        i = i + 1\n        if i > 1000000000000 then\n            \
             c.yield(i)\n        end\n    end\nend)",
        )
        .unwrap();
        let err = stopped(&mut repl, "for v in gen do\n    println(v)\nend");
        assert!(err.contains("interrupted"), "{err}");
    }

    #[test]
    fn a_stop_between_turns_does_not_stop_the_next() {
        let mut repl = session();
        let flag = repl.interrupt_flag();
        // Ctrl-C while the prompt waited, or as the last turn ended.
        flag.store(true, Ordering::Relaxed);
        assert_eq!(shown(&mut repl, "1 + 1").as_deref(), Some("2"));
        repl.eval("local total = 0\nfor i = 1, 1000 do\n    total = total + i\nend")
            .unwrap();
        assert_eq!(shown(&mut repl, "total").as_deref(), Some("500500"));
        // And after a turn that was stopped, the next runs to its end.
        let _ = stopped(&mut repl, "while true do\nend");
        repl.eval("for i = 1, 100000 do\n    total = total + 1\nend")
            .unwrap();
        assert_eq!(shown(&mut repl, "total").as_deref(), Some("600500"));
    }

    #[test]
    fn the_same_flag_stops_turns_after_a_reset_and_a_load() {
        let mut repl = session();
        let flag = repl.interrupt_flag();
        repl.reset().unwrap();
        assert!(Arc::ptr_eq(&flag, &repl.interrupt_flag()));
        let err = stopped(&mut repl, "while true do\nend");
        assert!(err.contains("interrupted"), "{err}");

        let dir = std::env::temp_dir().join(format!("saule_repl_stop_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("forever.sau");
        std::fs::write(
            &file,
            "local ticks = 0\nwhile true do\n    ticks = ticks + 1\nend\n",
        )
        .unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let stopper = {
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    flag.store(true, Ordering::Relaxed);
                }
            })
        };
        let err = repl.load_file(&file).unwrap_err().to_string();
        done.store(true, Ordering::Relaxed);
        stopper.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(err.contains("interrupted"), "{err}");
        // A loaded file is one turn: what it declared went with it.
        assert!(repl.eval("ticks").is_err());
    }

    #[test]
    fn a_stop_points_at_the_loop_in_the_turn_that_wrote_it() {
        let mut repl = session();
        repl.eval(
            "fn forever()\n    local i = 0\n    while true do\n        i = i + 1\n    end\nend",
        )
        .unwrap();
        let flag = repl.interrupt_flag();
        let done = Arc::new(AtomicBool::new(false));
        let stopper = {
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    flag.store(true, Ordering::Relaxed);
                }
            })
        };
        let err = repl.eval("forever()").unwrap_err();
        done.store(true, Ordering::Relaxed);
        stopper.join().unwrap();
        let report = err.reports[0].to_string();
        assert!(report.starts_with("interrupted"), "{report}");
        // Into the loop, in the turn that wrote it — not the turn that
        // called it, whose source is only `forever()`.
        let r = &err.reports[0];
        let label = r.labels().and_then(|mut l| l.next()).expect("a label");
        let span = r
            .source_code()
            .expect("a source")
            .read_span(label.inner(), 0, 0)
            .expect("the label is inside its source");
        assert_eq!(span.name(), Some("<repl:1>"));
        let at = String::from_utf8_lossy(span.data()).into_owned();
        assert!(
            "    while true do\n        i = i + 1\n    end".contains(at.as_str()) && !at.is_empty(),
            "points at `{at}`"
        );
    }

    #[test]
    fn self_super_reaches_a_parent_declared_in_an_earlier_turn() {
        let mut repl = session();
        repl.eval("class A\n    fn describe() -> string\n        return \"A\"\n    end\nend")
            .unwrap();
        repl.eval(
            "class B extends A\n    fn describe() -> string\n        \
             return \"B+\" .. self.super.describe()\n    end\nend",
        )
        .unwrap();
        assert_eq!(
            shown(&mut repl, "B().describe()").as_deref(),
            Some("\"B+A\"")
        );
        repl.eval(
            "class C extends B\n    fn describe() -> string\n        \
             return \"C+\" .. self.super.describe()\n    end\nend",
        )
        .unwrap();
        assert_eq!(
            shown(&mut repl, "C().describe()").as_deref(),
            Some("\"C+B+A\"")
        );
        // A redeclared parent serves the classes declared after it; the
        // ones before keep the parent they were declared against.
        repl.eval("class A\n    fn describe() -> string\n        return \"A2\"\n    end\nend")
            .unwrap();
        repl.eval(
            "class D extends A\n    fn describe() -> string\n        \
             return \"D+\" .. self.super.describe()\n    end\nend",
        )
        .unwrap();
        assert_eq!(
            shown(&mut repl, "D().describe()").as_deref(),
            Some("\"D+A2\"")
        );
        assert_eq!(
            shown(&mut repl, "B().describe()").as_deref(),
            Some("\"B+A\"")
        );
        // And a call `self.super` cannot make is refused in its turn alone.
        assert!(
            repl.eval(
                "class E extends A\n    fn other() -> string\n        \
                 return self.super.missing()\n    end\nend"
            )
            .is_err()
        );
        assert_eq!(shown(&mut repl, "1 + 1").as_deref(), Some("2"));
    }

    #[test]
    fn a_runtime_error_rolls_back_names_but_not_effects() {
        let mut repl = session();
        repl.eval("local t: table<integer> = {}").unwrap();
        // The insert happened before the throw; the new name did not stick.
        let err = repl
            .eval("Table.insert(t, 1)\nlocal later = 2\nthrow Error(\"stop\")")
            .unwrap_err();
        assert!(err.to_string().contains("stop"), "{err}");
        assert_eq!(shown(&mut repl, "#t").as_deref(), Some("1"));
        assert!(repl.eval("later").is_err());
    }
}
