//! The tests a module declares, found without running it: what
//! `saule test --list` prints and an editor puts a run button by.
//!
//! A test is a `test "name" do … end` block, inside any number of
//! `describe "name" do … end` groups written at the top level, or a
//! top-level function with no parameters whose name starts with `test_`.
//! A block whose name is not a plain string (`test "${n} items" do`) is
//! only known once it runs, and is left out here.

use std::ops::Range;

use crate::{CallArg, Decl, Expr, LambdaBody, Module, Spanned, Stmt};

/// What a [`TestItem`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestKind {
    /// A `describe "name" do … end` group.
    Group,
    /// A `test "name" do … end` block.
    Block,
    /// A top-level `fn test_name()`.
    Function,
}

/// One test or group, by its full name: its groups' names and its own,
/// joined with `" › "`, as `saule test` reports it and `--filter` matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestItem {
    pub name: String,
    pub kind: TestKind,
    /// The whole `test …`/`describe …` call, or the function.
    pub span: Range<usize>,
}

/// The separator between a group's name and what is in it.
pub const TEST_NAME_SEPARATOR: &str = " › ";

/// Every test and group `module` declares, in source order: a group before
/// what is in it.
pub fn test_items(module: &Module) -> Vec<TestItem> {
    let mut items = Vec::new();
    for stmt in &module.stmts {
        match &stmt.value {
            Stmt::Decl(d) => {
                if let Decl::Function { name, params, .. } = &d.value
                    && name.starts_with("test_")
                    && params.is_empty()
                {
                    items.push(TestItem {
                        name: name.clone(),
                        kind: TestKind::Function,
                        span: stmt.span.clone(),
                    });
                }
            }
            Stmt::Expr(e) => blocks(e, &[], &mut items),
            _ => {}
        }
    }
    items
}

/// `test`/`describe` calls in `e`, under the groups `outer`.
fn blocks(e: &Spanned<Expr>, outer: &[String], items: &mut Vec<TestItem>) {
    let Expr::Call { callee, args, .. } = &e.value else {
        return;
    };
    let Expr::Ident(called) = &callee.value else {
        return;
    };
    let kind = match called.as_str() {
        "test" => TestKind::Block,
        "describe" => TestKind::Group,
        _ => return,
    };
    let [CallArg::Positional(label), CallArg::Positional(body)] = args.as_slice() else {
        return;
    };
    let Expr::Str(label) = &label.value else {
        return;
    };
    let mut path = outer.to_vec();
    path.push(label.clone());
    items.push(TestItem {
        name: path.join(TEST_NAME_SEPARATOR),
        kind,
        span: e.span.clone(),
    });
    if kind == TestKind::Group
        && let Expr::Lambda {
            body: LambdaBody::Block(stmts),
            ..
        } = &body.value
    {
        for stmt in stmts.iter() {
            if let Stmt::Expr(inner) = &stmt.value {
                blocks(inner, &path, items);
            }
        }
    }
}
