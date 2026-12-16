//! `textDocument/completion` — a parse-driven completion engine.
//!
//! The cursor position is turned into a real AST node rather than guessed at
//! from the surrounding characters: the partial word under the caret is
//! replaced with a unique **sentinel identifier** and the patched source is
//! parsed. Wherever that sentinel lands in the tree *is* the context —
//!
//! * `Expr::Member { obj, name: SENTINEL }` → complete members of `obj`
//! * `Type::Named(SENTINEL)`               → complete type names
//! * `Expr::Ident(SENTINEL)`               → complete values in scope
//! * `Decl::Class { extends: SENTINEL }`   → complete base classes
//!
//! Two things fall out of this for free. A caret inside a comment or a string
//! swallows the sentinel into a trivia/literal token, so it never appears in
//! the tree and no suggestions are offered — no textual guard needed. And `..`
//! (concatenation) parses as a binary operator rather than member access, so
//! it can't be mistaken for a `.` field lookup.
//!
//! Candidates are then drawn strictly from what is *visible* at that node: a
//! scope stack built while descending to it (parameters, `local`s declared
//! earlier in the enclosing blocks, loop and catch bindings, the enclosing
//! class's own members) plus the module's imports. Nothing is offered that the
//! position cannot actually use.

mod infer;
mod items;
mod repair;
#[cfg(test)]
mod tests;
mod walk;

pub(crate) use infer::*;
pub(crate) use items::*;
pub(crate) use repair::*;
pub(crate) use walk::*;

use lsp_types::{CompletionItem, CompletionItemKind};
#[cfg(feature = "server")]
use lsp_types::{CompletionResponse, Position, Url};

#[cfg(feature = "server")]
use super::{Backend, canonical};
#[cfg(feature = "server")]
use crate::line_index::LineIndex;

/// Completions at byte `offset` in a lone buffer, with no file behind it.
///
/// The same engine [`Backend::completion_at`] runs, minus what only a
/// workspace has: there are no sibling files to import from or to offer as
/// import paths, and no editing history to recover a broken parse with. This
/// is what the web playground calls; the caller must have run
/// `saule_runtime::init()` so the stdlib's names and signatures are seeded.
pub fn complete(source: &str, offset: usize) -> Vec<CompletionItem> {
    let Some((patched, prefix)) = splice_sentinel(source, offset) else {
        return Vec::new();
    };
    if let Some((keywords, detail)) = line_keywords(source, offset) {
        return filter(keyword_items(&keywords, detail), &prefix);
    }
    let Some(module) = parse_tolerant(&patched, None) else {
        return Vec::new();
    };
    let _ = saule_semantic::analyze_with_seed(&module, saule_semantic::ModuleSeed::default());
    let module = saule_semantic::aliases::written_out(&module);

    let Some(found) = Walk::run(&module) else {
        if Walk::in_interface_body(&module, offset - prefix.len()) {
            let items = keyword_items(INTERFACE_KEYWORDS, "interface member");
            return filter(items, &prefix);
        }
        return Vec::new();
    };
    let items = match &found.ctx {
        Ctx::Member(recv, checked) => member_items(recv, checked.as_ref(), &found),
        Ctx::TypeName => type_items(),
        Ctx::BaseClass { exclude } => class_items(exclude),
        Ctx::Interfaces { exclude } => interface_items(exclude),
        Ctx::Value { stmt_start } => value_items(&found, &module, *stmt_start),
        Ctx::AfterExport => export_items(),
        Ctx::Pattern { scrutinee } => pattern_items(scrutinee.as_ref(), &found),
        Ctx::VariantName { enum_name } => enum_variants(enum_name),
        Ctx::ClassMember {
            is_static,
            is_private,
            is_const,
        } => class_member_items(*is_static, *is_private, *is_const),
        Ctx::ImportPath { .. } => native_import_items(),
        Ctx::ImportName { path } => import_name_items(path, None),
    };
    let items = if found.expected.is_none() {
        case_first(items, &prefix)
    } else {
        items
    };
    filter(items, &prefix)
}

/// The native packages an `import` can name. Anything with `auto_prelude`
/// (the stdlib: `table`, `math`, `io`, …) is already installed into every
/// scope, so importing it is meaningless and it is left out.
fn native_import_items() -> Vec<CompletionItem> {
    let mut items = Vec::new();
    for pkg in saule_runtime::native_packages::all() {
        if pkg.auto_prelude {
            continue;
        }
        items.push(sorted(
            item(
                pkg.name.to_string(),
                CompletionItemKind::MODULE,
                Some("native package".into()),
            ),
            "0",
        ));
    }
    for name in saule_runtime::dynamic_packages::package_names() {
        let n = saule_runtime::dynamic_packages::export_names(&name).len();
        items.push(sorted(
            item(
                name,
                CompletionItemKind::MODULE,
                Some(format!("native package ({n} exported classes)")),
            ),
            "0",
        ));
    }
    items
}

#[cfg(feature = "server")]
impl Backend {
    pub(super) async fn completion_at(
        &self,
        uri: &Url,
        pos: Position,
    ) -> Option<CompletionResponse> {
        let entry = self.docs.get(uri.as_str())?;
        let source = entry.source.clone();
        let checked = entry.checked.clone();
        drop(entry);

        let line_index = LineIndex::new(&source);
        let offset = line_index.offset(&source, pos);
        let (patched, prefix) = splice_sentinel(&source, offset)?;

        // A construct still waiting for its next keyword — `class Foo ext…`,
        // `case P th…`, `if c th…`. The tree cannot resolve these, and nothing
        // else can be meant at them, so they answer alone.
        if let Some((keywords, detail)) = line_keywords(&source, offset) {
            let items = keyword_items(&keywords, detail);
            return Some(CompletionResponse::Array(filter(items, &prefix)));
        }

        let module_dir = uri
            .to_file_path()
            .ok()
            .and_then(|p| canonical(&p))
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));

        // The semantic passes write thread-local registries; serialise them.
        let _guard = self.analysis_lock.lock().await;
        self.install_project_for(module_dir.as_deref()).await;

        // The sentinel only renames an identifier, so the document's
        // remembered shape still describes this text. Asked of the database
        // rather than parsed here, because the patched buffer is not the
        // document and must never be what the shape is learned from.
        let prior = uri
            .to_file_path()
            .ok()
            .and_then(|p| canonical(&p))
            .and_then(|abs| self.with_db(|db| db.prior_shape(&abs)));
        let module = parse_tolerant(&patched, prior.as_ref())?;

        // Populate the class / enum / interface registries with this module's
        // declarations *and* everything it imports, so member lookups and type
        // names resolve across files.
        let seed = match &module_dir {
            Some(d) => self.import_seed(uri, &module, d),
            None => saule_semantic::ModuleSeed::default(),
        };
        let _ = saule_semantic::analyze_with_seed(&module, seed);
        // What follows a `.` depends on what the value is, and a value
        // annotated with a `type` alias is what the alias stands for.
        let module = saule_semantic::aliases::written_out(&module);

        // The checker's types, for the text before the caret: the spliced
        // buffer is the document up to there.
        let types = checked
            .map(|c| c.before(&module, &source, offset - prefix.len()))
            .unwrap_or_default();
        let Some(found) = Walk::run_checked(&module, Some(&types)) else {
            // Nothing in the tree stands for the caret. An interface body is
            // the one position where that is itself the answer.
            if Walk::in_interface_body(&module, offset - prefix.len()) {
                let items = keyword_items(INTERFACE_KEYWORDS, "interface member");
                return Some(CompletionResponse::Array(filter(items, &prefix)));
            }
            return None;
        };

        // The file list may be stale when the editor never reports files
        // being created or deleted; an import path is the one position that
        // lists files, so it is the one that refreshes them first.
        if matches!(found.ctx, Ctx::ImportPath { .. }) {
            self.rescan_workspace_files().await;
        }

        let items = match &found.ctx {
            Ctx::Member(recv, checked) => member_items(recv, checked.as_ref(), &found),
            Ctx::TypeName => type_items(),
            Ctx::BaseClass { exclude } => class_items(exclude),
            Ctx::Interfaces { exclude } => interface_items(exclude),
            Ctx::Value { stmt_start } => value_items(&found, &module, *stmt_start),
            Ctx::AfterExport => export_items(),
            Ctx::Pattern { scrutinee } => pattern_items(scrutinee.as_ref(), &found),
            Ctx::VariantName { enum_name } => enum_variants(enum_name),
            Ctx::ClassMember {
                is_static,
                is_private,
                is_const,
            } => class_member_items(*is_static, *is_private, *is_const),
            Ctx::ImportPath { quoted } => self.import_path_items(module_dir.as_deref(), *quoted),
            Ctx::ImportName { path } => import_name_items(path, module_dir.as_deref()),
        };
        let items = if found.expected.is_none() {
            case_first(items, &prefix)
        } else {
            items
        };

        Some(CompletionResponse::Array(filter(items, &prefix)))
    }

    /// Modules that can be imported from here: installed native packages plus
    /// every `.sau` file and folder module in the workspace, expressed the way
    /// the author is already spelling paths.
    fn import_path_items(
        &self,
        dir: Option<&std::path::Path>,
        quoted: bool,
    ) -> Vec<CompletionItem> {
        let sep = if quoted { "/" } else { "." };
        let mut items = native_import_items();

        // Dependencies declared in `saule.config`. These live outside the
        // workspace (`../json`) and are not under the project's own
        // `src_dirs`, so the workspace scan below never reaches them — without
        // this, a dependency that can be imported is a dependency with no
        // suggestion for it.
        for dep in saule_project::get()
            .map(|p| p.dependencies)
            .unwrap_or_default()
        {
            // The package itself is importable by bare name only when it
            // exposes an `init.sau` — the same rule `resolve_import_path`
            // applies, so completion never offers a path that won't resolve.
            let has_init = dep
                .src_dirs
                .iter()
                .any(|d| d.join("init.sau").is_file() || d.join("init.saule").is_file());
            if has_init {
                items.push(sorted(
                    item(
                        dep.name.clone(),
                        CompletionItemKind::MODULE,
                        Some("package".into()),
                    ),
                    "0",
                ));
            }

            // …and every module inside it, as `<dep>/<path>`. A barrel stands
            // for its folder, matching how the workspace scan below treats one.
            for src_dir in &dep.src_dirs {
                for file in saule_project::scan_sources(src_dir) {
                    let is_barrel = file.file_stem().and_then(|s| s.to_str()) == Some("init");
                    let target = if is_barrel {
                        match file.parent() {
                            Some(p) => p.to_path_buf(),
                            None => continue,
                        }
                    } else {
                        file.with_extension("")
                    };
                    let Ok(rel) = target.strip_prefix(src_dir) else {
                        continue;
                    };
                    let Some(rel) = rel.to_str() else { continue };
                    if rel.is_empty() {
                        continue;
                    }
                    let path = format!("{}/{}", dep.name, rel.replace('\\', "/"));
                    if !quoted && !path.split('/').all(is_ident_segment) {
                        continue;
                    }
                    items.push(sorted(
                        item(
                            path.replace('/', sep),
                            CompletionItemKind::MODULE,
                            Some(format!("module in `{}`", dep.name)),
                        ),
                        "1",
                    ));
                }
            }
        }

        // Workspace files, relative to this file's folder first, then to the
        // project's `src_dirs`. A folder holding `init.sau` is offered as the
        // folder itself, since that is what is imported.
        let src_dirs: Vec<std::path::PathBuf> = saule_project::get()
            .map(|p| p.src_dirs.clone())
            .unwrap_or_default();

        let mut seen: Vec<String> = Vec::new();
        for entry in self.workspace_files.iter() {
            let file = entry.key().clone();
            let is_barrel = file.file_stem().and_then(|s| s.to_str()) == Some("init");
            // For a barrel the importable thing is its directory.
            let target = if is_barrel {
                match file.parent() {
                    Some(p) => p.to_path_buf(),
                    None => continue,
                }
            } else {
                file.with_extension("")
            };

            let mut bases: Vec<&std::path::Path> = Vec::new();
            if let Some(d) = dir {
                bases.push(d);
            }
            for sd in &src_dirs {
                bases.push(sd.as_path());
            }

            let rel = bases
                .iter()
                .find_map(|base| target.strip_prefix(base).ok())
                .and_then(|r| r.to_str())
                .map(|r| r.replace('\\', "/"));

            let Some(rel) = rel else { continue };
            if rel.is_empty() {
                continue;
            }
            let label = rel.replace('/', sep);
            // A bare path can only be written with identifier segments.
            if !quoted && !label.split('.').all(is_ident_segment) {
                continue;
            }
            if seen.contains(&label) {
                continue;
            }
            seen.push(label.clone());

            let detail = if is_barrel {
                "folder module".to_string()
            } else {
                "module".to_string()
            };
            items.push(sorted(
                item(label, CompletionItemKind::FILE, Some(detail)),
                "1",
            ));
        }

        items
    }
}
