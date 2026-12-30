//! One turn, end to end: read and checked against the session, compiled
//! with the modules it imports first ([`stage`](super::stage)), run, and
//! what it declared kept ([`commit`](super::commit)). A turn refused before
//! it runs leaves the session as it was; one that fails while running keeps
//! what it did, and none of its names.

use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use miette::NamedSource;
use saule_ast::{Decl, Expr, Module, Stmt, Type};
use saule_runtime::{RuntimeError, Value};
use saule_semantic::ModuleSeed;
use saule_semantic::{AliasRegistry, Bindings, ClassRegistry, EnumRegistry, FunctionRegistry};
use saule_typeck::ReplCheck;

use super::stage::Staged;
use super::{EvalOutcome, ReplError, ReplSession, reports, with_source};
use crate::chunk::Chunk;
use crate::imported_failure;

/// The semantic registries as this turn's analysis left them. Taken before
/// a dependency's own analysis, which replaces them.
pub(super) struct Registries {
    pub(super) classes: ClassRegistry,
    pub(super) enums: EnumRegistry,
    pub(super) functions: FunctionRegistry,
    pub(super) aliases: AliasRegistry,
}

/// A turn read and checked against the session, not yet compiled.
pub(super) struct Checked {
    pub(super) ast: Module,
    pub(super) bindings: Bindings,
    pub(super) check: ReplCheck,
    /// What the turn's `import`s declare, for the checker; empty without any.
    pub(super) import_seed: ModuleSeed,
    pub(super) has_imports: bool,
    pub(super) registries: Registries,
    /// `Some` when the turn ends with an expression: `true` when that is a
    /// call returning nothing, whose `nil` is no result to show.
    pub(super) ends_with: Option<bool>,
}

impl ReplSession {
    pub(super) fn eval_in(
        &mut self,
        label: &str,
        source: &str,
        dir: &Path,
    ) -> Result<EvalOutcome, ReplError> {
        let Some(ast) = parse(label, source)? else {
            return Ok(EvalOutcome {
                value: None,
                ty: None,
            });
        };
        let checked = self.check(ast, label, source, dir)?;
        let ty = checked
            .check
            .last_expr_ty
            .as_ref()
            .map(saule_typeck::type_to_string);

        // Staged against copies of the session's compiler state, so a turn
        // refused before it runs leaves `self` untouched.
        let mut staged = self.stage(&checked, label, source, dir)?;
        let (chunk, compiled) = self.compile_turn(&checked, &mut staged, label, source, dir)?;
        let results = self.run(&mut staged, chunk, compiled.has_new_slots, label, source)?;
        self.commit(staged, &checked, &compiled);

        Ok(EvalOutcome {
            value: printable(checked.ends_with, results),
            ty,
        })
    }

    /// Analyse the turn against the session, its imports' names winning
    /// over earlier turns' where they collide.
    fn check(
        &self,
        mut ast: Module,
        label: &str,
        source: &str,
        dir: &Path,
    ) -> Result<Checked, ReplError> {
        let has_imports = ast
            .stmts
            .iter()
            .any(|s| matches!(&s.value, Stmt::Decl(d) if matches!(d.value, Decl::Import { .. })));
        let import_seed = if has_imports {
            saule_runtime::module::collect_import_seed(&ast, dir)
        } else {
            ModuleSeed::default()
        };
        let mut turn_seed = self.seed.clone();
        if has_imports {
            merge_import_seed_into(&mut turn_seed, &import_seed);
        }

        let (sem_errors, bindings) = saule_semantic::analyze_with_bindings(&ast, turn_seed);
        if !sem_errors.is_empty() {
            return Err(reports(sem_errors, label, source));
        }

        // Before any imported dependency runs its own analysis and replaces
        // the thread-local registries.
        let registries = Registries {
            classes: saule_semantic::with_classes(|r| r.clone()),
            enums: saule_semantic::with_enums(|r| r.clone()),
            functions: saule_semantic::with_functions(|r| r.clone()),
            aliases: saule_semantic::with_aliases(|r| r.clone()),
        };

        let check = saule_typeck::check_and_resolve_for_repl(&mut ast, &self.seed.variables);
        if !check.errors.is_empty() {
            return Err(reports(check.errors, label, source));
        }

        let ends_with = match ast.stmts.last().map(|s| &s.value) {
            Some(Stmt::Expr(e)) => {
                let is_call = matches!(e.value, Expr::Call { .. });
                // A function declared with no return type has no type the
                // checker can name (`fn hi()` is `any` to it, in a file as
                // here), and it returns `nil`: that `nil` is not a result.
                // One typed `integer?` that returns `nil` still prints it.
                Some(
                    is_call
                        && match &check.last_expr_ty {
                            None => true,
                            Some(Type::Named(n)) => n == "nil" || n == "any",
                            Some(_) => false,
                        },
                )
            }
            _ => None,
        };

        Ok(Checked {
            ast,
            bindings,
            check,
            import_seed,
            has_imports,
            registries,
            ends_with,
        })
    }

    /// Hand the turn's chunks to the VM and run them, the modules it
    /// imports for the first time before the turn itself.
    fn run(
        &mut self,
        staged: &mut Staged,
        mut turn_chunk: Chunk,
        has_new_slots: bool,
        label: &str,
        source: &str,
    ) -> Result<Vec<Value>, ReplError> {
        // Expressions alone: its chunk is dropped again once it has run.
        let ephemeral_turn = staged.deps.is_empty()
            && turn_chunk.protos.len() == 1
            && staged.tables.classes.len() == self.tables.classes.len()
            && staged.tables.enums.len() == self.tables.enums.len()
            && staged.tables.interfaces.len() == self.tables.interfaces.len();
        let old_module_slots = self.tables.module_slots;

        let class_protos = Rc::new(staged.tables.classes.clone());
        let iface_protos = Rc::new(staged.tables.interfaces.clone());
        let enum_protos = Rc::new(staged.tables.enums.clone());

        let deps = std::mem::take(&mut staged.deps);
        let dep_count = deps.len();
        let mut chunks: Vec<Rc<Chunk>> = Vec::with_capacity(dep_count + 1);
        let mut dynamic: Vec<Vec<(String, Range<usize>)>> = Vec::with_capacity(dep_count + 1);
        let mut sources: Vec<Rc<NamedSource<String>>> = Vec::with_capacity(dep_count + 1);
        for mut c in deps {
            dynamic.push(c.dynamic_imports.clone());
            sources.push(Rc::clone(&c.source));
            c.classes = Rc::clone(&class_protos);
            c.interfaces = Rc::clone(&iface_protos);
            c.enums = Rc::clone(&enum_protos);
            chunks.push(Rc::new(c));
        }
        dynamic.push(turn_chunk.dynamic_imports.clone());
        turn_chunk.classes = Rc::clone(&class_protos);
        turn_chunk.interfaces = Rc::clone(&iface_protos);
        turn_chunk.enums = Rc::clone(&enum_protos);
        chunks.push(Rc::new(turn_chunk));

        let total_slots = if has_new_slots {
            staged.tables.module_slots
        } else {
            old_module_slots
        };
        let last_idx = self
            .vm
            .append_chunks(chunks, class_protos, enum_protos, total_slots)
            .map_err(|e| ReplError::message(format!("internal error: {e}")))?;

        // From here the VM holds this turn's chunks, classes and enums, and
        // it never takes them back. A turn that fails while running keeps
        // none of its names, but the compiler tables must still count what
        // the VM has, or the next turn's first class or enum is numbered as
        // one the VM already built for this one.
        if !has_new_slots {
            staged.tables.module_slots = old_module_slots;
        }

        crate::vm::trace::clear();

        // The newly loaded modules run first, in post-order.
        for (i, via) in staged.dep_via.iter().enumerate() {
            let at_import = |e: RuntimeError| match via {
                None => e,
                Some(span) => imported_failure(e, &sources[i], span.clone()),
            };
            for (pkg, span) in &dynamic[i] {
                if let Err(e) =
                    saule_runtime::dynamic_packages::preload(pkg, span.clone()).map_err(at_import)
                {
                    let tables = std::mem::take(&mut staged.tables);
                    return Err(self.failed_run(e, tables, None, label, source));
                }
            }
            if let Err(e) = self.vm.run_module(staged.base + i).map_err(at_import) {
                let tables = std::mem::take(&mut staged.tables);
                return Err(self.failed_run(e, tables, None, label, source));
            }
        }

        let ephemeral = ephemeral_turn.then_some(last_idx);
        for (pkg, span) in &dynamic[dep_count] {
            if let Err(e) = saule_runtime::dynamic_packages::preload(pkg, span.clone()) {
                let tables = std::mem::take(&mut staged.tables);
                return Err(self.failed_run(e, tables, ephemeral, label, source));
            }
        }
        let results = match self.vm.run_module(last_idx) {
            Ok(v) => v,
            Err(e) => {
                let tables = std::mem::take(&mut staged.tables);
                return Err(self.failed_run(e, tables, ephemeral, label, source));
            }
        };
        if ephemeral_turn {
            self.vm.pop_ephemeral_chunk(last_idx);
        }
        Ok(results)
    }
}

/// Lex and parse a turn: `None` for one with nothing to run.
fn parse(label: &str, source: &str) -> Result<Option<Module>, ReplError> {
    if source.trim().is_empty() {
        return Ok(None);
    }
    let tokens = saule_lexer::Lexer::new(source)
        .tokenize()
        .map_err(|e| with_source(e, label, source))?;
    let ast = saule_parser::parse(tokens).map_err(|e| with_source(e, label, source))?;
    Ok((!ast.stmts.is_empty()).then_some(ast))
}

/// What a turn shows: the value of the expression it ends with, but not the
/// `nil` of a call that returns nothing — unless that call returned
/// something after all.
fn printable(ends_with: Option<bool>, results: Vec<Value>) -> Option<Value> {
    let value = results.into_iter().next().unwrap_or(Value::Nil);
    match ends_with {
        Some(true) if matches!(value, Value::Nil) => None,
        Some(_) => Some(value),
        None => None,
    }
}

fn merge_import_seed_into(target: &mut ModuleSeed, incoming: &ModuleSeed) {
    let mut imported_names: std::collections::HashSet<&str> = std::collections::HashSet::new();
    imported_names.extend(incoming.classes.keys().map(String::as_str));
    imported_names.extend(incoming.interfaces.keys().map(String::as_str));
    imported_names.extend(incoming.enums.keys().map(String::as_str));
    imported_names.extend(incoming.functions.keys().map(String::as_str));
    imported_names.extend(incoming.variables.keys().map(String::as_str));
    imported_names.extend(incoming.aliases.keys().map(String::as_str));
    imported_names.extend(incoming.constants.iter().map(String::as_str));

    for name in &imported_names {
        target.constants.remove(*name);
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
    target.foreign_names.extend(incoming.foreign_names.clone());
    target.constants.extend(incoming.constants.iter().cloned());

    match (&mut target.wildcard_names, &incoming.wildcard_names) {
        (Some(dst), Some(src)) => dst.extend(src.iter().cloned()),
        (_, None) => target.wildcard_names = None,
        (None, Some(src)) => target.wildcard_names = Some(src.clone()),
    }
    target.unexported.extend(incoming.unexported.clone());
}
