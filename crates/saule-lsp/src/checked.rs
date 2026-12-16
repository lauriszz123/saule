//! The checker's own types, for hover and completion to read (#87).
//!
//! Hover, completion and inlay hints each answer "what type is this
//! expression?", and each used to answer it only by inferring it again,
//! with rules copied from `saule_typeck` (see [`crate::exprty`]). A copy
//! that missed a language change showed up as a wrong hover, not as a
//! failing test.
//!
//! The diagnostics pass already runs the checker on every edit, with
//! [`saule_typeck::check_and_resolve_with_types`], and that records the type
//! of every expression it checks. [`CheckedTypes`] keeps those types, by
//! each expression's span, for the text that was checked. A request then
//! matches its own parse of the same text against them ([`ExprTypes`]),
//! and its walker asks that first. Its own inference stays as the
//! fallback, for what the checker never typed: a file that did not parse
//! cleanly (diagnostics stop there), text edited since the last check, a
//! completion's spliced buffer past the caret, and the expressions the
//! checker had no reason to ask about.
//!
//! The table is read once per request, and never cached across files, so
//! nothing here depends on which file's registries are installed: it is
//! the value the check produced, not a side effect of it.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::mem::Discriminant;

use saule_ast::visit_exprs;
use saule_ast::{Expr, Module, Type};
use saule_typeck::TypeTable;

/// Where an expression is and what kind it is: two nodes of one span (a
/// call and the call it wraps, say) are told apart by kind.
type Key = (usize, usize, Discriminant<Expr>);

/// The checker's types for one text.
#[derive(Debug, Default)]
pub struct CheckedTypes {
    /// The text that was checked, as a hash and a length.
    text: (u64, usize),
    by_span: HashMap<Key, Type>,
}

fn stamp(source: &str) -> (u64, usize) {
    let mut h = DefaultHasher::new();
    source.hash(&mut h);
    (h.finish(), source.len())
}

/// Whether the checker's answer says anything. `any` is what it falls back
/// to when it cannot tell, and a walker that declines does better than a
/// hover reading `any`.
fn tells(ty: &Type) -> bool {
    !matches!(ty, Type::Named(n) if n == "any")
}

impl CheckedTypes {
    /// The types `types` gives the expressions of `module`, which the
    /// checker checked, parsed from `source`.
    pub fn new(module: &Module, types: &TypeTable, source: &str) -> CheckedTypes {
        let mut by_span: HashMap<Key, Option<Type>> = HashMap::new();
        visit_exprs(module, &mut |e| {
            let Some(ty) = types.get(&e.id) else {
                return;
            };
            if !tells(ty) {
                return;
            }
            let key = (e.span.start, e.span.end, std::mem::discriminant(&e.value));
            // Two nodes of one kind over one span with different types
            // cannot be told apart from another parse: neither is kept.
            by_span
                .entry(key)
                .and_modify(|had| {
                    if had.as_ref() != Some(ty) {
                        *had = None;
                    }
                })
                .or_insert_with(|| Some(ty.clone()));
        });
        CheckedTypes {
            text: stamp(source),
            by_span: by_span
                .into_iter()
                .filter_map(|(k, t)| Some((k, t?)))
                .collect(),
        }
    }

    /// Whether these are the types of `source`.
    pub fn of(&self, source: &str) -> bool {
        self.text == stamp(source)
    }

    /// The types of `module`'s expressions, `module` being another parse of
    /// `source`. Nothing when `source` is not the text that was checked.
    pub fn for_module(&self, module: &Module, source: &str) -> ExprTypes {
        self.matched(module, self.of(source), usize::MAX)
    }

    /// The types of `module`'s expressions that end at or before `upto`,
    /// `module` being a parse of a text that is `document`, the text that
    /// was checked, up to `upto` and differs after it (completion's buffer,
    /// spliced at the caret).
    pub fn before(&self, module: &Module, document: &str, upto: usize) -> ExprTypes {
        self.matched(module, self.of(document), upto)
    }

    fn matched(&self, module: &Module, same_text: bool, upto: usize) -> ExprTypes {
        let mut by_node = HashMap::new();
        if same_text && !self.by_span.is_empty() {
            visit_exprs(module, &mut |e| {
                if e.span.end > upto {
                    return;
                }
                let key = (e.span.start, e.span.end, std::mem::discriminant(&e.value));
                if let Some(ty) = self.by_span.get(&key) {
                    by_node.insert(&e.value as *const Expr as usize, ty.clone());
                }
            });
        }
        ExprTypes { by_node }
    }

    /// How many expressions have a type.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.by_span.len()
    }
}

/// The checker's types for `module` itself, as the diagnostics pass would
/// have them for its text, for tests of the walkers that read them. The
/// registries the test installed for `module` are what the checker reads,
/// as in the editor.
#[cfg(test)]
pub(crate) fn of_module(module: &Module) -> ExprTypes {
    let mut resolved = module.clone();
    let (_, types) = saule_typeck::check_and_resolve_with_types(&mut resolved);
    CheckedTypes::new(&resolved, &types, "").for_module(module, "")
}

/// The checker's types for the nodes of one parse, for as long as that
/// parse is being walked: looked up by the node itself.
#[derive(Debug, Default)]
pub struct ExprTypes {
    /// By the address of the node in the module it was matched against.
    by_node: HashMap<usize, Type>,
}

impl ExprTypes {
    /// The checker's type for `expr`, a node of the module this was made
    /// for.
    pub fn get(&self, expr: &Expr) -> Option<&Type> {
        self.by_node.get(&(expr as *const Expr as usize))
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.by_node.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> Module {
        let tokens = saule_lexer::Lexer::new(src).tokenize().expect("lex");
        saule_parser::parse(tokens).expect("parse")
    }

    /// The checker's types for `src`, and a second parse of it to read them
    /// against, as a request has.
    fn checked(src: &str) -> (CheckedTypes, Module) {
        saule_runtime::init();
        let module = parse(src);
        let _ = saule_semantic::analyze(&module);
        let mut resolved = module.clone();
        let (_, types) = saule_typeck::check_and_resolve_with_types(&mut resolved);
        (CheckedTypes::new(&resolved, &types, src), parse(src))
    }

    /// The type of the expression `local <name> = …` is given.
    fn init_type(module: &Module, types: &ExprTypes, name: &str) -> Option<Type> {
        let mut found = None;
        for stmt in &module.stmts {
            if let saule_ast::Stmt::Local {
                name: n,
                value: Some(value),
                ..
            } = &stmt.value
                && n == name
            {
                found = types.get(&value.value).cloned();
            }
        }
        found
    }

    const SRC: &str = "local a = 1 + 2\nlocal b = \"x\" .. tostring(a)\nlocal c = a ?? 3\n";

    #[test]
    fn another_parse_of_the_same_text_reads_the_checkers_types() {
        let (checked, module) = checked(SRC);
        assert!(checked.len() > 0);
        let types = checked.for_module(&module, SRC);
        assert_eq!(
            init_type(&module, &types, "a"),
            Some(Type::Named("integer".into()))
        );
        assert_eq!(
            init_type(&module, &types, "b"),
            Some(Type::Named("string".into()))
        );
    }

    #[test]
    fn other_text_reads_nothing() {
        let (checked, module) = checked(SRC);
        let edited = SRC.replace("1 + 2", "1 + 22");
        assert!(checked.for_module(&parse(&edited), &edited).is_empty());
        // Only the text matters, not which parse: the same text from an
        // older parse still reads.
        assert!(!checked.for_module(&module, SRC).is_empty());
    }

    #[test]
    fn before_the_caret_only() {
        let (checked, module) = checked(SRC);
        let caret = SRC.find("local b").unwrap();
        let types = checked.before(&module, SRC, caret);
        assert!(init_type(&module, &types, "a").is_some());
        assert_eq!(init_type(&module, &types, "b"), None);
    }
}
