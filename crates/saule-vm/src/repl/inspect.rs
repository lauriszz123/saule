//! Looking at the session without running anything: `:type`, `:env` and the
//! names Tab completes.

use std::collections::HashSet;

use saule_ast::{Expr, Stmt};

use super::format::{format_fn_sig, format_value};
use super::{EnvEntry, EnvKind, ReplError, ReplSession, reports, with_source};

impl ReplSession {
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
            return Err(reports(sem_errors, label, trimmed));
        }

        let check = saule_typeck::check_and_resolve_for_repl(&mut ast, &self.seed.variables);
        if !check.errors.is_empty() {
            return Err(reports(check.errors, label, trimmed));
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
            let kind = if self.seed.constants.contains(name) {
                EnvKind::Const
            } else {
                EnvKind::Var
            };
            entries.push(EnvEntry {
                name: name.clone(),
                kind,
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
}
