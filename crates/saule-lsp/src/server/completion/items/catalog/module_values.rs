//! The values a file can name by bare name without a declaration in the
//! scope the caret is in: its functions, what its imports bring in, and
//! the names its namespace imports bind.

use saule_ast::ImportNames;
use saule_semantic::registry::{with_functions, with_variables};

use super::*;

/// Functions, imported variables and namespaces, ranked for `slot`.
/// `in_scope` is what the scope walk already offered, which a module
/// variable of the same name is shadowed by.
pub(super) fn module_value_items(
    module: &Module,
    slot: &Slot,
    in_scope: &[String],
) -> Vec<CompletionItem> {
    let mut items = Vec::new();

    // The registries hold this file's functions and every imported one,
    // filed under the name the file uses for it: `area`, or `U` for
    // `UNIT as U`. A namespace's members are filed as `ns.name` and are
    // reached through the dot, not offered bare.
    let bare = |name: &str| !name.contains('.') && name != SENTINEL;
    let functions: Vec<_> = with_functions(|r| {
        r.iter()
            .filter(|(name, _)| bare(name))
            .map(|(name, sig)| (name.clone(), sig.params.clone(), sig.return_ty.clone()))
            .collect()
    });
    for (name, params, return_ty) in functions {
        let detail = render_fn_sig(&name, &params, return_ty.as_ref());
        items.push(sorted(
            item(name, CompletionItemKind::FUNCTION, Some(detail)),
            &slot.rank_ty(return_ty.as_ref(), "2"),
        ));
    }

    let variables: Vec<_> = with_variables(|r| {
        r.iter()
            .filter(|(name, _)| bare(name) && !in_scope.contains(name))
            .map(|(name, ty)| (name.clone(), ty.clone()))
            .collect()
    });
    for (name, ty) in variables {
        let detail = format!("module variable: {}", render_type(&ty));
        items.push(sorted(
            item(name, CompletionItemKind::VARIABLE, Some(detail)),
            &slot.rank_ty(Some(&ty), "0"),
        ));
    }

    // `import shapes` binds `shapes` itself, which is written before a dot.
    for stmt in &module.stmts {
        if let Stmt::Decl(d) = &stmt.value
            && let Decl::Import {
                names: ImportNames::Namespace(ns),
                path,
                ..
            } = &d.value
        {
            items.push(sorted(
                item(
                    ns.clone(),
                    CompletionItemKind::MODULE,
                    Some(format!("module {path}")),
                ),
                "4",
            ));
        }
    }
    items
}
