//! Diagnostic pipeline: cache → analyse → publish, plus the reverse
//! import graph and the initial workspace scan that runs at startup.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use saule_ast::{Decl, Module, Stmt};
use tower_lsp_server::ls_types::{Diagnostic, DiagnosticSeverity, Uri};

use crate::line_index::LineIndex;

use super::{Backend, Document, canonical, path_to_uri, uri_to_path};

impl Backend {
    /// so stale results from an older revision can be discarded.
    pub(super) async fn update(&self, uri: Uri, source: String, version: i32) {
        // Into the database first: this file's new text is an input to
        // every answer derived from it, including every *other* file's
        // import seed. What survives the edit is decided by the dependency
        // graph, not here.
        if let Some(abs) = uri_to_path(&uri).and_then(|p| canonical(&p)) {
            self.with_db(|db| db.set_overlay(&abs, source.clone()));
            // A file made after startup is only ever *announced* by file
            // watching, which some clients never offer — Neovim on Linux
            // leaves it off by default. Opening it is proof it exists, so
            // it joins the workspace here rather than staying invisible to
            // import completion until the server restarts.
            if self.in_workspace(&abs).await {
                self.workspace_files.insert(abs.clone(), ());
            }
            self.open_uris.insert(abs, uri.clone());
        }
        self.docs.insert(
            uri.to_string(),
            Document {
                source,
                version,
                checked: None,
            },
        );
        self.refresh(uri).await;
    }

    /// Re-analyse `uri` from the cached source (or disk) and publish
    /// diagnostics, then chase the reverse-import graph and re-publish
    /// every file that imports this one so cross-file errors stay live.
    pub(super) async fn refresh(&self, uri: Uri) {
        let abs = uri_to_path(&uri).and_then(|p| canonical(&p));
        if let Some(a) = &abs {
            self.refresh_path(a, uri.clone()).await;
            self.refresh_importers(a).await;
        } else {
            // No file path (e.g. `untitled:` buffer) — analyse the open
            // doc only, no cross-file follow-up possible.
            let Some(entry) = self.docs.get(uri.as_str()) else {
                return;
            };
            let source = entry.source.clone();
            let version = entry.version;
            drop(entry);
            let (diagnostics, _) = self.collect_diagnostics(&uri, &source, None, None).await;
            self.client
                .publish_diagnostics(uri, diagnostics, Some(version))
                .await;
        }
    }

    /// Re-publish every file that reaches `changed` through its imports.
    ///
    /// All of them, not just the direct ones: a type declared in `base` can
    /// reach `top` through `mid` without `top` ever naming `base`.
    pub(super) async fn refresh_importers(&self, changed: &Path) {
        let mut queue = vec![changed.to_path_buf()];
        let mut seen: HashSet<PathBuf> = HashSet::from([changed.to_path_buf()]);
        while let Some(next) = queue.pop() {
            let importers: Vec<PathBuf> = self
                .rev_imports
                .get(&next)
                .map(|e| e.iter().cloned().collect())
                .unwrap_or_default();
            for importer in importers {
                if !seen.insert(importer.clone()) {
                    continue;
                }
                queue.push(importer.clone());
                // Only the ones an edit can actually have changed. The
                // database knows whether anything this file reads came out
                // different; when nothing did, its diagnostics are the ones
                // already on screen.
                if !self.analysis_inputs_moved(&importer).await {
                    continue;
                }
                if let Some(uri) = path_to_uri(&importer) {
                    self.refresh_path(&importer, uri).await;
                }
            }
        }
    }

    /// Re-publish every file we know of, unconditionally. For the changes
    /// that alter what imports *resolve to* — a file appearing or vanishing,
    /// a new `saule.config` — which leave no dependency edge to follow, since
    /// an import that did not resolve recorded nothing.
    pub(super) async fn refresh_everything(&self) {
        let mut paths: HashSet<PathBuf> = self
            .workspace_files
            .iter()
            .map(|f| f.key().clone())
            .collect();
        let open: Vec<String> = self.docs.iter().map(|d| d.key().clone()).collect();
        paths.extend(
            open.iter()
                .filter_map(|uri| uri.parse::<Uri>().ok())
                .filter_map(|uri| uri_to_path(&uri))
                .filter_map(|p| canonical(&p)),
        );
        for path in paths {
            if let Some(uri) = path_to_uri(&path) {
                self.refresh_path(&path, uri).await;
            }
        }
    }

    /// Has anything `path`'s analysis reads changed value since its
    /// diagnostics were last published?
    ///
    /// A path with nothing published yet answers `true` — there are no
    /// diagnostics on screen for it to still be right.
    async fn analysis_inputs_moved(&self, path: &Path) -> bool {
        let Some(previous) = self.analysed_at.get(path).map(|r| *r) else {
            return true;
        };
        // Same window the analysis itself runs in — see `collect_diagnostics`.
        let _guard = self.analysis_lock.lock().await;
        self.install_project_for(path.parent()).await;
        previous != self.with_db(|db| db.analysis_revision(path))
    }

    /// Analyse a single file by absolute path. Source is taken from the
    /// open-document cache if present, otherwise read from disk.
    pub(super) async fn refresh_path(&self, abs: &Path, uri: Uri) {
        let uri = self.open_uris.get(abs).map_or(uri, |open| open.clone());
        let (source, version) = if let Some(entry) = self.docs.get(uri.as_str()) {
            let s = entry.source.clone();
            let v = Some(entry.version);
            drop(entry);
            (s, v)
        } else {
            match std::fs::read_to_string(abs) {
                Ok(s) => (s, None),
                Err(_) => return,
            }
        };
        let module_dir = abs.parent().map(|d| d.to_path_buf());
        let (diagnostics, revision) = self
            .collect_diagnostics(&uri, &source, module_dir, Some(abs))
            .await;
        self.client
            .publish_diagnostics(uri, diagnostics, version)
            .await;
        // What is recorded is what is on screen. A file that did not get as
        // far as analysis records nothing, so the next edit re-checks it.
        match revision {
            Some(rev) => {
                self.analysed_at.insert(abs.to_path_buf(), rev);
            }
            None => {
                self.analysed_at.remove(abs);
            }
        }
    }

    async fn collect_diagnostics(
        &self,
        uri: &Uri,
        source: &str,
        module_dir: Option<PathBuf>,
        abs_path: Option<&Path>,
    ) -> (Vec<Diagnostic>, Option<u64>) {
        let line_index = LineIndex::new(source);
        let mut out = Vec::new();

        // ---- lex + parse --------------------------------------------------
        // Recovering rather than strict, so a file with a syntax error near
        // the top still reports the errors further down instead of hiding
        // behind the first one. Everything after this point is skipped when
        // any of them fired: the recovered tree has holes in it by
        // construction, and "undefined name" against a hole is a diagnostic
        // about our repair, not about the user's code.
        //
        // Through the database, so this file's remembered shape is both
        // consulted and — when the parse comes back clean — refreshed, and
        // so the other handlers firing on this same keystroke get the tree
        // rather than parse it again. This pipeline runs on every keystroke
        // and on every file the startup scan touches, which makes it the one
        // that keeps every other feature warm.
        let parsed = self.parsed(uri, source);
        if !parsed.is_clean() {
            out.extend(parsed.lex.iter().map(|e| diag_from(e, source, &line_index)));
            out.extend(
                parsed
                    .parse
                    .iter()
                    .map(|e| diag_from(e, source, &line_index)),
            );
            return (out, None);
        }
        let module = &parsed.module;

        // ---- doc comments -------------------------------------------------
        // Pure source + AST, so this runs before we contend for the
        // analysis lock. Warnings only: a stale `@param` is worth
        // flagging but never blocks anything downstream.
        for w in saule_docs::validate(module, source) {
            out.push(doc_warning_diag(&w, source, &line_index));
        }

        // ---- semantic + typeck --------------------------------------------
        // Both use a shared thread-local registry; serialise the pair.
        let _guard = self.analysis_lock.lock().await;

        // Install this file's own project on whatever tokio worker we landed
        // on — `project::set` is thread-local and the multi-thread runtime
        // can dispatch us anywhere.
        self.install_project_for(module_dir.as_deref()).await;

        // Refresh the reverse-import graph so future edits to imported
        // modules know to re-check this file.
        if let (Some(abs), Some(dir)) = (abs_path, module_dir.as_deref()) {
            self.update_rev_imports(abs, dir, module);
        }

        // ---- import resolution -------------------------------------------
        // Surface unresolved `import` paths as errors so typos like
        // `import "intrprtr"` show up in the editor instead of silently
        // becoming a missing-symbol pile-up downstream. Project info was
        // installed above, so src_dirs / dependency resolution works.
        let mut unresolved_import = false;
        if let Some(dir) = module_dir.as_deref() {
            for e in saule_runtime::module::unresolved_imports(module, dir) {
                out.push(diag_from(&e, source, &line_index));
                unresolved_import = true;
            }
        }

        // Walk imports to seed the semantic registry with classes /
        // interfaces / enums from sibling files so cross-file lookups
        // (e.g. `Json.decode(...)` from `import "json"`) resolve.
        let seed = match &module_dir {
            Some(d) => self.import_seed_at(abs_path, module, d),
            None => saule_semantic::ModuleSeed::default(),
        };
        // A name asked of a file that does not export it: renamed there,
        // deleted, or never exported. `saule run` refuses the program over
        // it; in the editor it is an error at the `import`, the moment the
        // other file changes.
        for missing in &seed.unexported {
            let e = saule_runtime::RuntimeError::ImportError {
                message: format!(
                    "`{}` is not exported from `{}`",
                    missing.name, missing.from
                ),
                span: missing.span.clone(),
            };
            out.push(diag_from(&e, source, &line_index));
        }
        // Read here and nowhere else. The seed walk resolves import paths
        // against the *project*, which lives in thread-local state, so a
        // revision asked for outside this window — different worker, whatever
        // project it was last handed — would be derived from a seed built
        // against the wrong `src_dirs`, and the memo would keep it.
        let revision = abs_path.map(|p| self.with_db(|db| db.analysis_revision(p)));
        let (semantic_errors, bindings) = saule_semantic::analyze_with_bindings(module, seed);
        let semantic_clean = semantic_errors.is_empty();
        for e in semantic_errors {
            out.push(diag_from(&e, source, &line_index));
        }
        // Run typeck even if semantic flagged issues — the type errors are
        // usually still informative. Not past an unresolved import, though:
        // every name it would have bound is unknown, and the type pass would
        // only restate that at each use, burying the one line to fix. `saule
        // check` draws the same line. Typeck reads the registries that
        // `analyze_with_seed` just installed, so the order matters.
        if !unresolved_import {
            let mut resolved = module.clone();
            let (errors, types) = saule_typeck::check_and_resolve_with_types(&mut resolved);
            // Kept for hover and completion, which read types from it
            // rather than infer them again (#87). Only for an open
            // document, and only while it still holds this text.
            if let Some(mut doc) = self.docs.get_mut(uri.as_str())
                && doc.source == source
            {
                let checked = crate::checked::CheckedTypes::new(&resolved, &types, source);
                doc.checked = Some(std::sync::Arc::new(checked));
            }
            let clean = semantic_clean && errors.is_empty();
            for e in errors {
                out.push(diag_from(&e, source, &line_index));
            }
            // What `saule run` would still refuse. `saule check` asks the same
            // question, so the editor and the command line cannot disagree.
            if clean
                && let Some(e) =
                    saule_vm::compile::rejection(&resolved, uri.as_str(), source, &bindings, &types)
            {
                out.push(diag_from(&e, source, &line_index));
            }
        }
        (out, revision)
    }

    /// Replace this file's outgoing-import edges in the reverse graph.
    /// We remove every prior back-edge pointing at `abs` first so deleted
    /// imports don't linger and trigger spurious re-analysis.
    fn update_rev_imports(&self, abs: &Path, dir: &Path, module: &Module) {
        self.rev_imports.iter_mut().for_each(|mut entry| {
            entry.remove(abs);
        });
        for stmt in &module.stmts {
            let Stmt::Decl(d) = &stmt.value else { continue };
            let Decl::Import { path, .. } = &d.value else {
                continue;
            };
            let Some(target) = saule_runtime::module::resolve_import_path(dir, path) else {
                continue;
            };
            let target = canonical(&target).unwrap_or(target);
            self.rev_imports
                .entry(target)
                .or_default()
                .insert(abs.to_path_buf());
        }
    }

    /// One-shot scan invoked from `initialized`: locate `saule.config`,
    /// install the project info, then walk every workspace root and
    /// publish diagnostics for every `.sau` file found.
    /// Is `abs` a Saule source file under one of the workspace roots?
    /// Files opened from elsewhere — an installed package, a stray script —
    /// are analysed when open but never become part of the workspace.
    pub(super) async fn in_workspace(&self, abs: &Path) -> bool {
        let is_source = abs
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e == "sau" || e == "saule");
        if !is_source {
            return false;
        }
        let roots = self.workspace_roots.lock().await;
        roots.iter().any(|root| {
            let root = canonical(root).unwrap_or_else(|| root.clone());
            abs.starts_with(&root)
        })
    }

    /// Bring `workspace_files` back in line with the disk: add files that
    /// appeared since the startup scan and drop ones that are gone.
    ///
    /// Without file watching nothing else notices either change, so import
    /// completion — the one feature that lists files rather than reading
    /// them — would offer a deleted module and miss a new one. A project's
    /// sources are a short walk, and this runs only at an import path.
    pub(super) async fn rescan_workspace_files(&self) {
        let roots: Vec<PathBuf> = self.workspace_roots.lock().await.clone();
        self.workspace_files.retain(|path, _| path.is_file());
        for root in &roots {
            for file in saule_project::scan_sources(root) {
                let canon = canonical(&file).unwrap_or(file);
                self.workspace_files.insert(canon, ());
            }
        }
    }

    pub(super) async fn initial_workspace_scan(&self) {
        let roots: Vec<PathBuf> = self.workspace_roots.lock().await.clone();
        if roots.is_empty() {
            return;
        }

        // First config wins — multi-root workspaces with multiple Saule
        // projects aren't supported (the interpreter holds a single
        // `ProjectInfo` slot).
        for root in &roots {
            if let Some(project_root) = saule_project::find_root(root)
                && let Some(info) = saule_project::load(&project_root)
            {
                *self.project_info.lock().await = Some(info);
                break;
            }
        }

        for root in &roots {
            for file in saule_project::scan_sources(root) {
                let canon = canonical(&file).unwrap_or(file);
                self.workspace_files.insert(canon.clone(), ());
                if let Some(uri) = path_to_uri(&canon) {
                    self.refresh_path(&canon, uri).await;
                }
            }
        }
    }
}

/// Turn any `miette::Diagnostic` into an LSP `Diagnostic`. Uses the
/// first labeled span as the primary location.
fn diag_from<D: miette::Diagnostic>(err: &D, source: &str, line_index: &LineIndex) -> Diagnostic {
    let range = primary_range(err)
        .map(|r| line_index.range(source, r.start, r.end))
        .unwrap_or_default();

    Diagnostic {
        range,
        severity: Some(DiagnosticSeverity::ERROR),
        source: Some("saule".to_string()),
        message: err.to_string(),
        ..Default::default()
    }
}

/// Diagnostic for a doc-comment problem. Emitted as a warning, not an
/// error — the code compiles and runs fine, the prose has just drifted
/// away from the signature it describes.
fn doc_warning_diag(
    w: &saule_docs::DocWarning,
    source: &str,
    line_index: &LineIndex,
) -> Diagnostic {
    Diagnostic {
        range: line_index.range(source, w.span.start, w.span.end),
        severity: Some(DiagnosticSeverity::WARNING),
        source: Some("saule".to_string()),
        message: w.message.clone(),
        ..Default::default()
    }
}

/// Extract the primary byte range from a miette diagnostic by taking the
/// first labelled span. Falls back to `None` if the diagnostic carries
/// no labels (unlikely for the Saule error types, all of which annotate
/// a span).
fn primary_range<D: miette::Diagnostic>(err: &D) -> Option<Range<usize>> {
    let mut labels = err.labels()?;
    let label = labels.next()?;
    let inner = label.inner();
    let start = inner.offset();
    let end = start + inner.len();
    Some(start..end)
}
