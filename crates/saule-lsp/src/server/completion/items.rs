//! Building the completion items themselves: members, classes,
//! interfaces, types, values, enum variants and import names, plus
//! the signature rendering and the sort/filter/dedup passes.

mod catalog;
mod render;

pub(crate) use catalog::*;
pub(crate) use render::*;

use crate::server::sighelp::render_type;
use lsp_types::{CompletionItem, CompletionItemKind};
use saule_ast::{Decl, Expr, Spanned, Stmt, Type};
use saule_semantic::registry::{lookup_field_type, lookup_method, with_classes, with_enums};
use saule_typeck::sigs::{self};

use super::*;

/// The members to offer after `recv.`: of the class the checker typed it
/// as (`checked`), where it did, else of what completion infers it to be.
pub(crate) fn member_items(
    recv: &Spanned<Expr>,
    checked: Option<&Type>,
    found: &Found,
) -> Vec<CompletionItem> {
    let kind = checked
        .and_then(class_of)
        .map(Recv::Instance)
        .or_else(|| infer(&recv.value, found));
    match kind {
        Some(Recv::SelfClass(c)) => class_members(&c, Visibility::IncludePrivate, MemberSet::All),
        // A stdlib *value* type (`File`) or a native-package class has no
        // entry in the class registry — an instance of one gets its members
        // from the native signature registry instead. A user class of the
        // same name still wins, so shadowing behaves as it reads.
        Some(Recv::Instance(c)) if !with_classes(|r| r.contains_key(&c)) => module_members(&c),
        Some(Recv::Instance(c)) => {
            class_members(&c, visibility_from(&c, found), MemberSet::Instance)
        }
        Some(Recv::Static(c)) => class_members(&c, visibility_from(&c, found), MemberSet::Static),
        Some(Recv::Module(m)) => module_members(&m),
        Some(Recv::Enum(e)) => enum_variants(&e),
        None => Vec::new(),
    }
}

/// What of `class` the caret may see. A `local` member is reachable from
/// anywhere inside the class that declares it — through `self`, through the
/// class name (`Object.nextId` in `Object`'s own `init`) and through another
/// instance of it — and from nowhere else, a subclass included. The checker
/// enforces exactly that, so completion offers exactly that.
fn visibility_from(class: &str, found: &Found) -> Visibility {
    if found.class.as_deref() == Some(class) {
        Visibility::IncludePrivate
    } else {
        Visibility::PublicOnly
    }
}

#[derive(PartialEq)]
pub(crate) enum Visibility {
    PublicOnly,
    IncludePrivate,
}

#[derive(PartialEq)]
pub(crate) enum MemberSet {
    All,
    Instance,
    Static,
}

/// Members of `class` and its ancestors, filtered by visibility and by
/// whether the access was through an instance or the class itself.
pub(crate) fn class_members(class: &str, vis: Visibility, set: MemberSet) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut current = Some(class.to_string());

    while let Some(cls) = current {
        let (members, parent, static_fields) = with_classes(|r| {
            r.get(&cls)
                .map(|i| (i.members.clone(), i.parent.clone(), i.static_fields.clone()))
                .unwrap_or_default()
        });

        for (name, is_private) in members {
            // A parent's `local` members are not the child's to use, so even
            // `self.` inside a subclass stops at the class it starts from.
            if is_private && (vis == Visibility::PublicOnly || cls != class) {
                continue;
            }
            if seen.contains(&name) {
                continue;
            }

            let method = lookup_method(&cls, &name);
            // `init` is called as `Player(...)`, never as a member.
            if name == "init" {
                continue;
            }
            // Fields as well as methods: `Thing.shown` on an instance field
            // is a runtime error, so the class name offers statics only and
            // an object offers everything else.
            let is_static = match &method {
                Some(sig) => sig.is_static,
                None => static_fields.contains(&name),
            };
            let wanted = match set {
                MemberSet::All => true,
                MemberSet::Instance => !is_static,
                MemberSet::Static => is_static,
            };
            if !wanted {
                continue;
            }
            seen.push(name.clone());

            let detail = match &method {
                Some(sig) => render_method_sig(&name, sig),
                None => lookup_field_type(&cls, &name)
                    .as_ref()
                    .map(render_type)
                    .unwrap_or_else(|| "field".into()),
            };
            let kind = if method.is_some() {
                CompletionItemKind::METHOD
            } else {
                CompletionItemKind::FIELD
            };
            let doc = (cls != class).then(|| format!("inherited from `{cls}`"));
            items.push(doc_of(item(name, kind, Some(detail)), doc));
        }
        current = parent;
    }

    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}

pub(crate) fn module_members(module: &str) -> Vec<CompletionItem> {
    let mut items: Vec<CompletionItem> = sigs::module_members(module)
        .into_iter()
        .map(|m| {
            let qname = format!("{module}.{m}");
            let sig = sigs::lookup(&qname);
            let documented = saule_docs::stdlib().entry(&qname);
            let kind = match (documented.map(|d| d.kind), sig.is_some()) {
                (Some(saule_docs::EntryKind::Constant), _) => CompletionItemKind::CONSTANT,
                (_, true) => CompletionItemKind::METHOD,
                (_, false) => CompletionItemKind::FIELD,
            };
            // The documented signature carries parameter names, so the detail
            // column reads `sub(s: string, from: integer, …)` rather than
            // `sub(string, integer, …)` — which is the difference between
            // knowing the order and having to guess it.
            let detail = documented
                .map(crate::hover::render::render_stdlib_detail)
                .or_else(|| sig.map(|s| render_native_sig(&m, &s)));
            let doc = documented.map(crate::hover::render::render_stdlib_completion_doc);
            doc_of(item(m, kind, detail), doc)
        })
        .collect();
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}

pub(crate) fn enum_variants(name: &str) -> Vec<CompletionItem> {
    let mut items: Vec<CompletionItem> = with_enums(|r| {
        r.get(name)
            .map(|e| {
                e.variants
                    .keys()
                    .map(|v| {
                        item(
                            v.clone(),
                            CompletionItemKind::ENUM_MEMBER,
                            Some(format!("{name}.{v}")),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}

/// The names a given module actually exports — so `import <caret> from x`
/// offers exactly what `x` provides, and nothing else.
pub(crate) fn import_name_items(path: &str, dir: Option<&std::path::Path>) -> Vec<CompletionItem> {
    // Native packages describe their surface directly.
    if let Some(pkg) = saule_runtime::native_packages::lookup(path) {
        return pkg
            .exports
            .iter()
            .map(|n| {
                item(
                    (*n).to_string(),
                    CompletionItemKind::CLASS,
                    Some("native package export".into()),
                )
            })
            .collect();
    }
    if saule_runtime::dynamic_packages::is_dynamic_package(path) {
        return saule_runtime::dynamic_packages::export_names(path)
            .into_iter()
            .map(|n| {
                item(
                    n,
                    CompletionItemKind::CLASS,
                    Some("native package class".into()),
                )
            })
            .collect();
    }

    let Some(dir) = dir else { return Vec::new() };
    let Some(abs) = saule_runtime::module::resolve_import_path(dir, path) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut seen = Vec::new();
    collect_exports(&abs, 0, &mut out, &mut seen);
    out.sort_by(|a, b| a.label.cmp(&b.label));
    out
}

/// Exported declarations of the module at `abs`, and what its
/// `export from … import …` statements pass on.
pub(crate) fn collect_exports(
    abs: &std::path::Path,
    depth: usize,
    out: &mut Vec<CompletionItem>,
    seen: &mut Vec<String>,
) {
    if depth > 4 || seen.iter().any(|s| s == &abs.display().to_string()) {
        return;
    }
    seen.push(abs.display().to_string());

    let Ok(src) = std::fs::read_to_string(abs) else {
        return;
    };
    // Tolerant: a sibling module with a syntax error somewhere should still
    // offer the exports it does have.
    let module = crate::syntax::tolerant(&src);

    for stmt in &module.stmts {
        let Stmt::Decl(d) = &stmt.value else { continue };
        let (name, kind) = match &d.value {
            Decl::Function {
                exported: true,
                name,
                params,
                return_ty,
                ..
            } => {
                out.push(item(
                    name.clone(),
                    CompletionItemKind::FUNCTION,
                    Some(render_fn_sig(name, params, return_ty.as_ref())),
                ));
                continue;
            }
            Decl::Class {
                exported: true,
                name,
                ..
            } => (name, CompletionItemKind::CLASS),
            Decl::Interface {
                exported: true,
                name,
                ..
            } => (name, CompletionItemKind::INTERFACE),
            Decl::Enum {
                exported: true,
                name,
                ..
            } => (name, CompletionItemKind::ENUM),
            Decl::TypeAlias {
                exported: true,
                name,
                ..
            } => (name, CompletionItemKind::TYPE_PARAMETER),
            // `export const UNIT: integer = 1` is as much the module's
            // surface as its classes are.
            Decl::Variable {
                exported: true,
                name,
                ty,
                is_const,
                ..
            } => {
                let (kind, what) = if *is_const {
                    (CompletionItemKind::CONSTANT, "constant")
                } else {
                    (CompletionItemKind::VARIABLE, "variable")
                };
                let detail = match ty {
                    Some(t) => format!("{what}: {}", render_type(t)),
                    None => what.to_string(),
                };
                out.push(item(name.clone(), kind, Some(detail)));
                continue;
            }
            Decl::Import {
                path,
                names,
                exported: true,
                ..
            } => {
                let mut passed = Vec::new();
                if let Some(parent) = abs.parent() {
                    if let Some(pkg) = saule_runtime::native_packages::lookup(path) {
                        passed = import_name_items(pkg.name, None);
                    } else if saule_runtime::dynamic_packages::is_dynamic_package(path) {
                        passed = import_name_items(path, None);
                    } else if let Some(next) =
                        saule_runtime::module::resolve_import_path(parent, path)
                    {
                        collect_exports(&next, depth + 1, &mut passed, seen);
                    }
                }
                let labels: Vec<String> = passed.iter().map(|i| i.label.clone()).collect();
                for (orig, local) in names.bind(labels.iter().map(String::as_str)) {
                    if let Some(found) = passed.iter().find(|i| i.label == orig) {
                        let mut found = found.clone();
                        found.label = local;
                        out.push(found);
                    }
                }
                continue;
            }
            _ => continue,
        };
        out.push(item(
            name.clone(),
            kind,
            Some(format!("{kind:?}").to_lowercase()),
        ));
    }
}
