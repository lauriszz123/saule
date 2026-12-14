//! Tests moved out of src/lib.rs.
use saule_ast::*;
use saule_lexer::Lexer;
use saule_parser::parse;

fn parse_src(src: &str) -> Module {
    let tokens = Lexer::new(src).tokenize().expect("lex ok");
    parse(tokens).expect("parse ok")
}

#[test]
fn parses_local_with_arithmetic() {
    let m = parse_src("local x: integer = 1 + 2 * 3");
    assert_eq!(m.stmts.len(), 1);
    match &m.stmts[0].value {
        Stmt::Local {
            name,
            value: Some(_),
            ..
        } => assert_eq!(name, "x"),
        _ => panic!("expected local"),
    }
}

#[test]
fn parses_if_else_chain() {
    let src = r#"
        if a then
            x = 1
        elseif b then
            x = 2
        else
            x = 3
        end
    "#;
    let m = parse_src(src);
    match &m.stmts[0].value {
        Stmt::If {
            elseifs,
            else_block,
            ..
        } => {
            assert_eq!(elseifs.len(), 1);
            assert!(else_block.is_some());
        }
        _ => panic!("expected if"),
    }
}

#[test]
fn parses_numeric_for() {
    let m = parse_src("for i: integer = 1, 10, 2 do x = i end");
    assert!(matches!(m.stmts[0].value, Stmt::ForNumeric { .. }));
}

#[test]
fn parses_for_in() {
    let m = parse_src("for v: Player in queue do v.greet() end");
    assert!(matches!(m.stmts[0].value, Stmt::ForIn { .. }));
}

#[test]
fn parses_class_with_init_and_method() {
    let src = r#"
        class Player extends Entity implements Damageable
            local health: integer

            fn init(name: string, health: integer)
                self.health = health
            end

            fn isAlive() -> boolean
                return self.health > 0
            end
        end
    "#;
    let m = parse_src(src);
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Class {
                name,
                extends,
                implements,
                members,
                ..
            } => {
                assert_eq!(name, "Player");
                assert_eq!(extends.as_ref().map(|e| e.name.as_str()), Some("Entity"));
                assert_eq!(implements, &vec![TypeRef::plain("Damageable")]);
                assert_eq!(members.len(), 3);
            }
            _ => panic!("expected class"),
        },
        _ => panic!("expected decl"),
    }
}

#[test]
fn parses_interface_and_enum() {
    let src = r#"
        interface Greetable
            fn greet(self)
        end

        enum Direction
            North
            South
            East
            West
        end
    "#;
    let m = parse_src(src);
    assert_eq!(m.stmts.len(), 2);
    match &m.stmts[1].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Enum { variants, .. } => assert_eq!(variants.len(), 4),
            _ => panic!("expected enum"),
        },
        _ => panic!("expected decl"),
    }
}

#[test]
fn parses_lambda_and_call() {
    let m = parse_src("local f: any = (x: integer) => x * 2");
    match &m.stmts[0].value {
        Stmt::Local { value: Some(e), .. } => match &e.value {
            Expr::Lambda { params, .. } => assert_eq!(params.len(), 1),
            _ => panic!("expected lambda"),
        },
        _ => panic!("expected local"),
    }
}

#[test]
fn parses_tuple_return_type() {
    let m = parse_src("fn pair() -> (integer, integer) return 1, 2 end");
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Function {
                return_ty: Some(Type::Tuple(items)),
                ..
            } => assert_eq!(items.len(), 2),
            other => panic!("expected function with tuple return, got {other:?}"),
        },
        _ => panic!("expected decl"),
    }
}

#[test]
fn parses_null_safety_chain() {
    let m = parse_src("local v: any = a?.b ?? c!");
    assert!(matches!(
        m.stmts[0].value,
        Stmt::Local { value: Some(_), .. }
    ));
}

#[test]
fn parses_try_catch() {
    let src = r#"
        try
            doStuff()
        catch err: Error
            print(err)
        end
    "#;
    let m = parse_src(src);
    assert!(matches!(m.stmts[0].value, Stmt::Try { .. }));
}

#[test]
fn parses_import() {
    let m = parse_src(r#"from "game.entities" import Player, Entity as E"#);
    match &m.stmts[0].value {
        Stmt::Decl(d) => assert!(matches!(d.value, Decl::Import { .. })),
        _ => panic!("expected import"),
    }
}

#[test]
fn parses_glob_import_with_from() {
    // The explicit glob spelling stays supported.
    let m = parse_src(r#"from "shine" import *"#);
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Import {
                names,
                path,
                quoted,
                ..
            } => {
                assert_eq!(names, &ImportNames::All);
                assert_eq!(path, "shine");
                assert!(quoted);
            }
            _ => panic!("expected import"),
        },
        _ => panic!("expected import"),
    }
}

#[test]
fn parses_unquoted_dotted_module_path() {
    // `from some.folder.module` — no quotes; `.` is already a path separator.
    let m = parse_src("from some.folder.module import *");
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Import {
                names,
                path,
                quoted,
                ..
            } => {
                assert_eq!(names, &ImportNames::All);
                assert_eq!(path, "some.folder.module");
                assert!(!quoted);
            }
            _ => panic!("expected import"),
        },
        _ => panic!("expected import"),
    }
}

#[test]
fn unquoted_import_does_not_swallow_next_statement() {
    // No statement can begin with `.`, so the bare path stops at `shine`
    // and the following call parses as its own statement.
    let m = parse_src("from shine import *\nGraphics.present()");
    assert_eq!(m.stmts.len(), 2);
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Import { path, quoted, .. } => {
                assert_eq!(path, "shine");
                assert!(!quoted);
            }
            _ => panic!("expected import"),
        },
        _ => panic!("expected import"),
    }
}

#[test]
fn parses_unquoted_named_import_with_alias() {
    let m = parse_src("from some.folder.module import View as V, Button");
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Import { names, path, .. } => {
                assert_eq!(
                    names,
                    &ImportNames::List(vec![
                        ("View".to_string(), Some("V".to_string())),
                        ("Button".to_string(), None),
                    ])
                );
                assert_eq!(path, "some.folder.module");
            }
            _ => panic!("expected import"),
        },
        _ => panic!("expected import"),
    }
}

// ── Trailing blocks ─────────────────────────────────────────────────────────

/// Unwraps `stmts[0]` as an expression statement holding a call, returning its
/// argument list.
fn call_args_of(m: &Module) -> &[CallArg] {
    match &m.stmts[0].value {
        Stmt::Expr(e) => match &e.value {
            Expr::Call { args, .. } => args,
            other => panic!("expected call, got {other:?}"),
        },
        other => panic!("expected expression statement, got {other:?}"),
    }
}

#[test]
fn trailing_block_becomes_final_lambda_argument() {
    let m = parse_src("View(spacing: 10)\ndo\n    Text(\"Hello\")\nend");
    let args = call_args_of(&m);
    assert_eq!(args.len(), 2);
    assert!(matches!(args[0], CallArg::Named { .. }));
    match &args[1] {
        CallArg::Positional(e) => match &e.value {
            Expr::Lambda {
                params,
                return_ty,
                body: LambdaBody::Block(stmts),
            } => {
                assert!(params.is_empty());
                assert!(return_ty.is_none());
                assert_eq!(stmts.len(), 1);
            }
            other => panic!("expected block lambda, got {other:?}"),
        },
        other => panic!("expected positional arg, got {other:?}"),
    }
}

#[test]
fn trailing_block_is_identical_to_explicit_lambda_argument() {
    let sugar = parse_src("each(items)\ndo (item)\n    print(item)\nend");
    let desugared = parse_src("each(items, fn(item)\n    print(item)\nend)");
    // Spans differ; the shapes must not.
    let (a, b) = (call_args_of(&sugar), call_args_of(&desugared));
    assert_eq!(a.len(), b.len());
    match (&a[1], &b[1]) {
        (CallArg::Positional(x), CallArg::Positional(y)) => match (&x.value, &y.value) {
            (
                Expr::Lambda {
                    params: pa,
                    body: LambdaBody::Block(ba),
                    ..
                },
                Expr::Lambda {
                    params: pb,
                    body: LambdaBody::Block(bb),
                    ..
                },
            ) => {
                assert_eq!(pa.len(), pb.len());
                assert_eq!(pa[0].name, pb[0].name);
                assert_eq!(ba.len(), bb.len());
            }
            other => panic!("expected two block lambdas, got {other:?}"),
        },
        other => panic!("expected positional args, got {other:?}"),
    }
}

#[test]
fn trailing_block_takes_typed_params_and_return_type() {
    let m = parse_src("map(nums)\ndo (n: integer) -> integer\n    return n * 2\nend");
    match &call_args_of(&m)[1] {
        CallArg::Positional(e) => match &e.value {
            Expr::Lambda {
                params, return_ty, ..
            } => {
                assert_eq!(params.len(), 1);
                assert_eq!(params[0].ty, Type::Named("integer".to_string()));
                assert_eq!(
                    return_ty.as_ref(),
                    Some(&Type::Named("integer".to_string()))
                );
            }
            other => panic!("expected lambda, got {other:?}"),
        },
        other => panic!("expected positional arg, got {other:?}"),
    }
}

#[test]
fn trailing_block_attaches_to_method_calls() {
    let m = parse_src("ui.panel(title: \"x\")\ndo\n    ui.text(\"y\")\nend");
    assert_eq!(call_args_of(&m).len(), 2);
}

#[test]
fn trailing_block_chains_with_further_postfix() {
    // The result of the call is still an ordinary expression.
    let m = parse_src("build()\ndo\n    return 1\nend.value");
    match &m.stmts[0].value {
        Stmt::Expr(e) => assert!(matches!(e.value, Expr::Member { .. })),
        other => panic!("expected expression statement, got {other:?}"),
    }
}

#[test]
fn while_header_do_belongs_to_the_loop() {
    // Without the header suppression this parses as `while (queue.pop() do … end)`
    // and then fails looking for the loop's own `do`.
    let m = parse_src("while queue.pop() do\n    x = 1\nend");
    assert!(matches!(m.stmts[0].value, Stmt::While { .. }));
}

#[test]
fn for_in_header_do_belongs_to_the_loop() {
    let m = parse_src("for v in items() do\n    x = v\nend");
    assert!(matches!(m.stmts[0].value, Stmt::ForIn { .. }));
}

#[test]
fn numeric_for_header_do_belongs_to_the_loop() {
    let m = parse_src("for i = 1, count() do\n    x = i\nend");
    assert!(matches!(m.stmts[0].value, Stmt::ForNumeric { .. }));
}

#[test]
fn trailing_block_allowed_inside_a_loop_body() {
    // Suppression is scoped to the header, not the whole statement.
    let m = parse_src("while ok do\n    View()\n    do\n        Text(\"hi\")\n    end\nend");
    match &m.stmts[0].value {
        Stmt::While { body, .. } => match &body[0].value {
            Stmt::Expr(e) => match &e.value {
                Expr::Call { args, .. } => assert_eq!(args.len(), 1),
                other => panic!("expected call, got {other:?}"),
            },
            other => panic!("expected expression statement, got {other:?}"),
        },
        other => panic!("expected while, got {other:?}"),
    }
}

#[test]
fn trailing_block_allowed_inside_a_loop_header_when_parenthesised() {
    let m = parse_src("while (frame() do\n    return true\nend) do\n    x = 1\nend");
    assert!(matches!(m.stmts[0].value, Stmt::While { .. }));
}

#[test]
fn trailing_block_allowed_inside_an_argument_list_in_a_header() {
    let m = parse_src("while any(check() do\n    return true\nend) do\n    x = 1\nend");
    assert!(matches!(m.stmts[0].value, Stmt::While { .. }));
}

#[test]
fn bare_identifier_with_a_block_is_a_call_with_one_argument() {
    // `before do … end` is `before() do … end` (#144).
    let m = parse_src("View do\n    Text(\"hi\")\nend");
    let Stmt::Expr(e) = &m.stmts[0].value else { panic!("not an expression statement") };
    let Expr::Call { callee, args, .. } = &e.value else { panic!("not a call") };
    assert!(matches!(&callee.value, Expr::Ident(n) if n == "View"));
    assert_eq!(args.len(), 1);
}

#[test]
fn bare_identifier_with_a_string_and_a_block_is_a_call_with_two_arguments() {
    // `test "x" do … end` is `test("x") do … end` (#144).
    let m = parse_src("test \"adds\" do\n    x = 1\nend");
    let Stmt::Expr(e) = &m.stmts[0].value else { panic!("not an expression statement") };
    let Expr::Call { args, .. } = &e.value else { panic!("not a call") };
    assert!(matches!(&args[0], CallArg::Positional(s) if matches!(&s.value, Expr::Str(t) if t == "adds")));
    assert_eq!(args.len(), 2);
}

#[test]
fn a_loop_header_still_ends_at_do() {
    let m = parse_src("while running do\n    x = 1\nend");
    assert!(matches!(m.stmts[0].value, Stmt::While { .. }));
}

// ── Arrow lambdas with a declared return type ───────────────────────────────

/// Unwraps `local x = <lambda>` and returns the lambda's parts.
fn local_lambda(m: &Module) -> (&Vec<Param>, &Option<Type>) {
    match &m.stmts[0].value {
        Stmt::Local { value: Some(e), .. } => match &e.value {
            Expr::Lambda {
                params, return_ty, ..
            } => (params, return_ty),
            other => panic!("expected lambda, got {other:?}"),
        },
        other => panic!("expected local with initialiser, got {other:?}"),
    }
}

#[test]
fn parses_arrow_lambda_with_a_return_type() {
    let m = parse_src("local f = (n: integer) -> integer => n * 2");
    let (params, return_ty) = local_lambda(&m);
    assert_eq!(params.len(), 1);
    assert_eq!(
        return_ty.as_ref(),
        Some(&Type::Named("integer".to_string()))
    );
}

#[test]
fn parses_arrow_lambda_with_a_return_type_and_untyped_params() {
    let m = parse_src("local f = (n) -> integer => n + 1");
    let (params, return_ty) = local_lambda(&m);
    assert_eq!(params[0].ty, Type::Named("any".to_string()));
    assert_eq!(
        return_ty.as_ref(),
        Some(&Type::Named("integer".to_string()))
    );
}

#[test]
fn parses_arrow_lambda_with_a_generic_return_type() {
    // The return type is the full type grammar, not a single token — the
    // lookahead has to parse it to find the `=>` past the `<...>`.
    let m = parse_src("local f = (n: integer) -> table<integer> => {n}");
    let (_, return_ty) = local_lambda(&m);
    assert_eq!(
        return_ty.as_ref(),
        Some(&Type::Table {
            key: None,
            value: Box::new(Type::Named("integer".to_string())),
        })
    );
}

#[test]
fn parses_arrow_lambda_with_a_nullable_return_type() {
    let m = parse_src("local f = (n: integer) -> integer? => nil");
    let (_, return_ty) = local_lambda(&m);
    assert!(matches!(return_ty, Some(Type::Nullable(_))));
}

#[test]
fn parses_arrow_lambda_returning_a_function_type() {
    // `-> fn(integer) -> integer` contains its own `->`, so a scanner looking
    // for the first `=>` after the parens has several chances to go wrong.
    let m = parse_src("local f = (n: integer) -> fn(integer) -> integer => (m: integer) => n + m");
    let (_, return_ty) = local_lambda(&m);
    assert!(matches!(return_ty, Some(Type::Function { .. })));
}

#[test]
fn parses_zero_param_arrow_lambda_with_a_return_type() {
    let m = parse_src("local f = () -> integer => 1");
    let (params, return_ty) = local_lambda(&m);
    assert!(params.is_empty());
    assert_eq!(
        return_ty.as_ref(),
        Some(&Type::Named("integer".to_string()))
    );
}

/// The lookahead speculatively parses a parameter list; when that doesn't pan
/// out the `(` must still parse as an ordinary parenthesised expression.
#[test]
fn parenthesised_expressions_are_unaffected_by_the_lambda_lookahead() {
    for src in [
        "local x = (1 + 2) * 3",
        "local x = (twice)(4)",
        "local x = (Box(5)).get()",
        "local x = ((7))",
        "local x = (-3) + 1",
        "local x = (a.b).c",
    ] {
        let m = parse_src(src);
        match &m.stmts[0].value {
            Stmt::Local { value: Some(e), .. } => assert!(
                !matches!(e.value, Expr::Lambda { .. }),
                "{src} parsed as a lambda"
            ),
            other => panic!("expected local, got {other:?}"),
        }
    }
}

/// A parameter list that parses but isn't followed by `=>` is not a lambda.
#[test]
fn a_parenthesised_identifier_without_a_fat_arrow_is_not_a_lambda() {
    let m = parse_src("local x = (y)");
    match &m.stmts[0].value {
        Stmt::Local { value: Some(e), .. } => {
            assert!(matches!(e.value, Expr::Ident(_)), "got {:?}", e.value)
        }
        other => panic!("expected local, got {other:?}"),
    }
}

// ── Semicolon separators ────────────────────────────────────────────────────
//
// `;` is a separator, never a statement. It used to be consumed *inside*
// `parse_statement`, which meant a `;` sitting immediately before the end of a
// block committed the parser to a statement that wasn't there — every one of
// these parsed as "expected an expression".

#[test]
fn trailing_semicolon_at_end_of_file() {
    let m = parse_src("local a = 1;");
    assert_eq!(m.stmts.len(), 1);
}

#[test]
fn file_of_only_semicolons_is_empty() {
    let m = parse_src(";;;");
    assert!(m.stmts.is_empty());
}

#[test]
fn leading_and_doubled_semicolons_are_separators() {
    let m = parse_src("; local a = 1;; local b = 2");
    assert_eq!(m.stmts.len(), 2);
}

#[test]
fn semicolon_before_block_terminators() {
    // One case per terminator `parse_block_until` is asked to stop at.
    for src in [
        "if c then\n x = 1;\nend",
        "if c then\n x = 1;\nelse\n y = 2;\nend",
        "while c do\n x = 1;\nend",
        "repeat\n x = 1;\nuntil c",
        "fn f()\n x = 1;\nend",
        "try\n x = 1;\ncatch e: Error\n y = 2;\nend",
    ] {
        let m = parse_src(src);
        assert_eq!(m.stmts.len(), 1, "expected one statement from: {src}");
    }
}

#[test]
fn semicolon_does_not_produce_an_empty_statement() {
    // The block is a single statement, not one statement plus a stray empty.
    let m = parse_src("fn f()\n x = 1;\nend");
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Function { body, .. } => assert_eq!(body.len(), 1),
            _ => panic!("expected a function"),
        },
        _ => panic!("expected a declaration"),
    }
}

#[test]
fn parses_exported_module_variable() {
    let m = parse_src("export appName: string = \"Saule\"");
    assert_eq!(m.stmts.len(), 1);
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Variable {
                exported,
                name,
                ty: Some(Type::Named(ty)),
                value: Some(_),
                ..
            } => {
                assert!(exported);
                assert_eq!(name, "appName");
                assert_eq!(ty, "string");
            }
            other => panic!("expected a variable decl, got {other:?}"),
        },
        other => panic!("expected a decl, got {other:?}"),
    }
}

/// The annotation and the initializer are independently optional: the
/// bare-name form is what the "never initialized" check reports against.
#[test]
fn parses_module_variable_without_initializer() {
    let m = parse_src("export pending: string?");
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Variable {
                name,
                ty: Some(Type::Nullable(_)),
                value: None,
                ..
            } => assert_eq!(name, "pending"),
            other => panic!("expected a nullable variable decl, got {other:?}"),
        },
        other => panic!("expected a decl, got {other:?}"),
    }
}

#[test]
fn parses_module_variable_with_inferred_type() {
    let m = parse_src("export retries = 3");
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Variable {
                name,
                ty: None,
                value: Some(_),
                ..
            } => assert_eq!(name, "retries"),
            other => panic!("expected an un-annotated variable decl, got {other:?}"),
        },
        other => panic!("expected a decl, got {other:?}"),
    }
}

// ── Compound assignment ──────────────────────────────────────────────────

#[test]
fn parses_every_compound_assignment_operator() {
    let cases = [
        ("a += 1", BinOp::Add),
        ("a -= 1", BinOp::Sub),
        ("a *= 1", BinOp::Mul),
        ("a /= 1", BinOp::Div),
        ("a %= 1", BinOp::Mod),
        ("a ^= 1", BinOp::Pow),
        ("a ..= 1", BinOp::Concat),
    ];
    for (src, expected) in cases {
        let m = parse_src(src);
        match &m.stmts[0].value {
            Stmt::CompoundAssign { target, op, .. } => {
                assert_eq!(*op, expected, "{src}");
                assert!(matches!(&target.value, Expr::Ident(n) if n == "a"), "{src}");
            }
            other => panic!("expected compound assign for `{src}`, got {other:?}"),
        }
    }
}

#[test]
fn compound_assignment_rhs_is_a_full_expression() {
    // `x *= 3 + 4` multiplies by 7, not by 3 — the RHS runs to the end of
    // the statement rather than binding only the next primary.
    let m = parse_src("x *= 3 + 4");
    match &m.stmts[0].value {
        Stmt::CompoundAssign { op, value, .. } => {
            assert_eq!(*op, BinOp::Mul);
            assert!(matches!(&value.value, Expr::Binary { op: BinOp::Add, .. }));
        }
        other => panic!("expected compound assign, got {other:?}"),
    }
}

#[test]
fn compound_assignment_accepts_member_and_index_targets() {
    match &parse_src("obj.count += 1").stmts[0].value {
        Stmt::CompoundAssign { target, .. } => {
            assert!(matches!(&target.value, Expr::Member { name, .. } if name == "count"));
        }
        other => panic!("expected compound assign, got {other:?}"),
    }
    match &parse_src("t[i] ..= \"x\"").stmts[0].value {
        Stmt::CompoundAssign { target, op, .. } => {
            assert_eq!(*op, BinOp::Concat);
            assert!(matches!(&target.value, Expr::Index { .. }));
        }
        other => panic!("expected compound assign, got {other:?}"),
    }
}

#[test]
fn compound_assignment_span_covers_target_through_value() {
    let m = parse_src("count += 10");
    assert_eq!(m.stmts[0].span, 0..11);
}

#[test]
fn plain_assignment_is_still_plain() {
    assert!(matches!(
        &parse_src("a = 1").stmts[0].value,
        Stmt::Assign { .. }
    ));
}

// ── Bitwise operators ────────────────────────────────────────────────────

/// The operator at the root of the expression in a single-statement module,
/// plus its two operands, so a test can assert the *shape* of the tree the
/// precedence ladder built.
fn root_binary(src: &str) -> (BinOp, Spanned<Expr>, Spanned<Expr>) {
    let m = parse_src(src);
    let expr = match &m.stmts[0].value {
        Stmt::Local { value: Some(e), .. } => e.clone(),
        Stmt::Expr(e) => e.clone(),
        other => panic!("expected an expression statement for `{src}`, got {other:?}"),
    };
    match expr.value {
        Expr::Binary { op, lhs, rhs } => (op, *lhs, *rhs),
        other => panic!("expected a binary at the root of `{src}`, got {other:?}"),
    }
}

/// The operator at the root of `src`'s expression.
fn root_op(src: &str) -> BinOp {
    root_binary(src).0
}

#[test]
fn parses_every_bitwise_operator() {
    let cases = [
        ("local x = a & b", BinOp::BAnd),
        ("local x = a | b", BinOp::BOr),
        ("local x = a ~ b", BinOp::BXor),
        ("local x = a << b", BinOp::Shl),
        ("local x = a >> b", BinOp::Shr),
    ];
    for (src, expected) in cases {
        assert_eq!(root_op(src), expected, "{src}");
    }
}

#[test]
fn unary_tilde_is_bitwise_complement() {
    let m = parse_src("local x = ~a");
    match &m.stmts[0].value {
        Stmt::Local { value: Some(e), .. } => assert!(
            matches!(
                &e.value,
                Expr::Unary {
                    op: UnaryOp::BNot,
                    ..
                }
            ),
            "got {:?}",
            e.value
        ),
        other => panic!("expected local, got {other:?}"),
    }
}

#[test]
fn bitwise_precedence_follows_lua() {
    // Loosest to tightest: `|`, `~`, `&`, shifts. The root of each
    // expression is therefore the *loosest* operator in it.
    assert_eq!(root_op("local x = a | b ~ c"), BinOp::BOr);
    assert_eq!(root_op("local x = a ~ b & c"), BinOp::BXor);
    assert_eq!(root_op("local x = a & b << c"), BinOp::BAnd);

    // Comparison is looser than all of them, so `flags & mask != 0` masks
    // first and compares second — the reading that makes the idiom work
    // without parentheses.
    let (op, lhs, _) = root_binary("local x = a & b != 0");
    assert_eq!(op, BinOp::NotEq);
    assert!(matches!(
        &lhs.value,
        Expr::Binary {
            op: BinOp::BAnd,
            ..
        }
    ));

    // …and `..`, additive and multiplicative all bind tighter than a shift,
    // as they do in Lua.
    let (op, _, rhs) = root_binary("local x = a << b + c");
    assert_eq!(op, BinOp::Shl);
    assert!(matches!(&rhs.value, Expr::Binary { op: BinOp::Add, .. }));
}

#[test]
fn bitwise_operators_are_left_associative() {
    // `a - b - c` is `(a - b) - c`, and so is `a >> b >> c`. Only `??`,
    // `..` and `^` lean the other way.
    let (op, lhs, _) = root_binary("local x = a >> b >> c");
    assert_eq!(op, BinOp::Shr);
    assert!(matches!(&lhs.value, Expr::Binary { op: BinOp::Shr, .. }));
}

#[test]
fn unary_tilde_binds_tighter_than_binary_tilde() {
    // `~a ~ b` is `(~a) ~ b`. The two spellings are told apart by position,
    // exactly as `-` already is.
    let (op, lhs, rhs) = root_binary("local x = ~a ~ b");
    assert_eq!(op, BinOp::BXor);
    assert!(matches!(
        &lhs.value,
        Expr::Unary {
            op: UnaryOp::BNot,
            ..
        }
    ));
    assert!(matches!(&rhs.value, Expr::Ident(n) if n == "b"));
}

#[test]
fn parses_every_bitwise_compound_assignment() {
    let cases = [
        ("a &= 1", BinOp::BAnd),
        ("a |= 1", BinOp::BOr),
        ("a <<= 1", BinOp::Shl),
        ("a >>= 1", BinOp::Shr),
    ];
    for (src, expected) in cases {
        let m = parse_src(src);
        match &m.stmts[0].value {
            Stmt::CompoundAssign { target, op, .. } => {
                assert_eq!(*op, expected, "{src}");
                assert!(matches!(&target.value, Expr::Ident(n) if n == "a"), "{src}");
            }
            other => panic!("expected compound assign for `{src}`, got {other:?}"),
        }
    }
}

#[test]
fn tilde_eq_does_not_parse() {
    // Left deliberately meaningless so a Lua-habit `a ~= b` is reported
    // rather than silently read as xor-assignment.
    let tokens = Lexer::new("a ~= b").tokenize().expect("lex ok");
    assert!(parse(tokens).is_err());
}

#[test]
fn nested_generic_closer_is_not_a_right_shift() {
    // `>>` is one token out of the lexer. Inside a type argument list the
    // parser splits it back into two `>`s, so nested generics still parse.
    let m = parse_src("local grid: table<table<integer>> = {}");
    match &m.stmts[0].value {
        Stmt::Local { ty: Some(ty), .. } => match ty {
            Type::Table { key: None, value } => assert!(
                matches!(&**value, Type::Table { key: None, .. }),
                "expected an inner table type, got {value:?}"
            ),
            other => panic!("expected a table type, got {other:?}"),
        },
        other => panic!("expected an annotated local, got {other:?}"),
    }
}

#[test]
fn a_right_shift_still_parses_next_to_a_generic() {
    // The split is scoped to the type grammar, so an expression-position
    // `>>` immediately after one is untouched.
    let m = parse_src("local n: table<table<integer>> = {}\nlocal k = 8 >> 1");
    assert_eq!(root_op("local k = 8 >> 1"), BinOp::Shr);
    assert_eq!(m.stmts.len(), 2);
}

#[test]
fn a_shift_after_a_comparison_is_not_torn_apart() {
    // `a < b >> c` first probes `<…>` as a generic-call instantiation. That
    // probe walks over the `>>`, and an earlier version split it there —
    // permanently, because `speculate` rewinds the cursor and not the token
    // stream. The probe then failed and the expression was left facing a
    // lone `>`, so a comparison next to a shift stopped parsing entirely.
    let (op, _, rhs) = root_binary("local x = a < b >> c");
    assert_eq!(op, BinOp::Lt);
    assert!(
        matches!(&rhs.value, Expr::Binary { op: BinOp::Shr, .. }),
        "expected `a < (b >> c)`, got {:?}",
        rhs.value
    );
}

#[test]
fn a_generic_call_can_close_with_a_right_shift() {
    // `first<table<integer>>(rows)` — the instantiation's own closer is the
    // second half of a `>>`. The inner `table<…>` splits it, leaving a plain
    // `>` for the outer list, so the probe still recognises the call.
    let m = parse_src("local head = first<table<integer>>(rows)");
    match &m.stmts[0].value {
        Stmt::Local { value: Some(e), .. } => assert!(
            matches!(&e.value, Expr::Call { .. }),
            "expected a call, got {:?}",
            e.value
        ),
        other => panic!("expected a local, got {other:?}"),
    }
}

// ── `from` stays a keyword ───────────────────────────────────────────────

#[test]
fn from_is_reserved_as_a_name() {
    // `from` opens an import tail and cannot be *declared* as a name: not as
    // a local, not as a parameter, not as a method.
    //
    // It once had a contextual exemption after `fn` and `.`, so that the
    // conversion contract could spell its method `from`; renaming that method
    // to `of` let the exemption go, and with it "the half-permitted state
    // where `from` worked in two places and failed in the rest".
    //
    // Reading a member name after `.` is now uniform for every keyword, which
    // is the opposite of that half state rather than a return to it — see
    // `keywords_are_member_names_after_a_dot`. So `C.from("x")` parses, while
    // everything that would *bind* the name still does not.
    for src in [
        "class C\n\tstatic fn from(s: string) -> C\n\t\treturn C()\n\tend\nend",
        "local from = 1",
        "fn slice(from: integer) -> integer\n\treturn from\nend",
    ] {
        let tokens = Lexer::new(src).tokenize().expect("lex ok");
        assert!(
            parse(tokens).is_err(),
            "`from` should be reserved in: {src}"
        );
    }
}

#[test]
fn from_still_opens_an_import_tail() {
    let m = parse_src("from \"mod\" import A, B");
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Import { path, .. } => assert_eq!(path, "mod"),
            other => panic!("expected an import, got {other:?}"),
        },
        other => panic!("expected a decl, got {other:?}"),
    }
}

#[test]
fn of_is_an_ordinary_name() {
    // The conversion contract's method. Not a keyword, so it needs no
    // special case anywhere.
    let m = parse_src("class C\n\tstatic fn of(s: string) -> C\n\t\treturn C()\n\tend\nend");
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Class { members, .. } => assert_eq!(members.len(), 1),
            other => panic!("expected a class, got {other:?}"),
        },
        other => panic!("expected a decl, got {other:?}"),
    }
}

// ── Array type sugar: `T[]` ────────────────────────────────────────────────

/// The type an annotation parsed to, for the array-sugar tests below.
fn local_ty(src: &str) -> Type {
    let m = parse_src(src);
    match &m.stmts[0].value {
        Stmt::Local { ty: Some(ty), .. } => ty.clone(),
        other => panic!("expected an annotated local, got {other:?}"),
    }
}

/// `table<integer, T>` nested `depth` times around a named leaf — what every
/// array suffix is sugar for.
fn assert_int_keyed_nest(ty: &Type, depth: usize, leaf: &str) {
    let mut cur = ty;
    for level in 0..depth {
        match cur {
            Type::Table {
                key: Some(key),
                value,
            } => {
                assert_eq!(
                    **key,
                    Type::Named("integer".to_string()),
                    "level {level} should be integer-keyed"
                );
                cur = value;
            }
            other => panic!("level {level} should be a keyed table, got {other:?}"),
        }
    }
    assert_eq!(*cur, Type::Named(leaf.to_string()), "leaf type");
}

#[test]
fn array_sugar_desugars_to_an_integer_keyed_table() {
    assert_int_keyed_nest(&local_ty("local x: Dog[] = {}"), 1, "Dog");
}

#[test]
fn stacked_array_suffixes_nest_once_each() {
    assert_int_keyed_nest(&local_ty("local x: integer[][] = {}"), 2, "integer");
    assert_int_keyed_nest(&local_ty("local x: integer[][][] = {}"), 3, "integer");
}

#[test]
fn commas_in_one_suffix_nest_the_same_as_stacking() {
    // `T[,]` and `T[][]` are the same type; a comma is another dimension.
    assert_eq!(
        local_ty("local x: integer[,] = {}"),
        local_ty("local x: integer[][] = {}")
    );
    assert_eq!(
        local_ty("local x: integer[,,] = {}"),
        local_ty("local x: integer[][][] = {}")
    );
}

#[test]
fn the_sugar_is_the_same_type_as_the_spelled_out_form() {
    assert_eq!(
        local_ty("local x: string[] = {}"),
        local_ty("local x: table<integer, string> = {}")
    );
}

#[test]
fn array_and_nullable_suffixes_apply_in_writing_order() {
    // `T[]?` is a nullable array: the `?` wraps the table.
    match local_ty("local x: Dog[]? = nil") {
        Type::Nullable(inner) => assert_int_keyed_nest(&inner, 1, "Dog"),
        other => panic!("expected a nullable array, got {other:?}"),
    }
    // `T?[]` is an array of nullables: the `?` is inside the table.
    match local_ty("local x: Dog?[] = {}") {
        Type::Table {
            key: Some(_),
            value,
        } => assert!(
            matches!(&*value, Type::Nullable(_)),
            "expected nullable elements, got {value:?}"
        ),
        other => panic!("expected an array of nullables, got {other:?}"),
    }
}

#[test]
fn a_suffix_applies_to_a_table_type_too() {
    // `table<string>[]` — the suffix wraps whatever base type precedes it.
    match local_ty("local x: table<string>[] = {}") {
        Type::Table {
            key: Some(_),
            value,
        } => assert!(
            matches!(&*value, Type::Table { key: None, .. }),
            "expected an inner array-form table, got {value:?}"
        ),
        other => panic!("expected a keyed table, got {other:?}"),
    }
}

#[test]
fn a_bracket_holding_an_expression_is_not_an_array_suffix() {
    // `parse_type` is reachable from `cast_expr`, where the `[` after the
    // type opens an index. Only an empty bracket group is a suffix, so this
    // still parses as a cast followed by an index rather than failing on a
    // malformed array type.
    let m = parse_src("local n: integer = (a as table<integer, integer>)[1]");
    assert_eq!(m.stmts.len(), 1);
    let m = parse_src("local n: integer = (a as integer[])[1]");
    assert_eq!(m.stmts.len(), 1);
}

/// A keyword is a legal member name after `.` or `?.`.
///
/// The grammar demands a name there, so nothing a keyword could mean instead
/// is reachable — and without this, the reserved-word list decides what a
/// library may call its methods. `String.match` is the case that forced it.
#[test]
fn keywords_are_member_names_after_a_dot() {
    for src in [
        "local x = String.match(s, p)",
        "local x = t.class",
        "local x = t.enum",
        "local x = t.for",
        "local x = t.end",
        "local x = t.if",
        "local x = t.local",
        "local x = t?.match",
        "local x = a.match.enum",
    ] {
        let tokens = Lexer::new(src).tokenize().expect("lex ok");
        parse(tokens).unwrap_or_else(|e| panic!("`{src}` should parse, got {e:?}"));
    }
}

/// The member name is the keyword's own spelling, not a placeholder.
#[test]
fn a_keyword_member_keeps_its_name() {
    let m = parse_src("local x = String.match(s, p)");
    let Stmt::Local {
        value: Some(value), ..
    } = &m.stmts[0].value
    else {
        panic!("expected local");
    };
    // `String.match(...)` is a call whose callee is the member access.
    let Expr::Call { callee, .. } = &value.value else {
        panic!("expected a call, got {:?}", value.value);
    };
    match &callee.value {
        Expr::Member { name, .. } => assert_eq!(name, "match"),
        other => panic!("expected member access, got {other:?}"),
    }
}

/// A keyword after `.` must not swallow the token a statement needs.
///
/// `end` is the risk case: if the member rule applied where no `.` preceded
/// it, a block would lose its terminator.
#[test]
fn a_keyword_is_still_a_keyword_without_a_dot() {
    let m = parse_src("if a then\n    x = 1\nend\nlocal y = 2");
    assert_eq!(m.stmts.len(), 2, "the `end` closed the `if`");
}

/// The keyword-as-member rule requires adjacency, so a keyword separated from
/// the dot by whitespace is still a keyword.
///
/// This is what stops `local c = player.` from eating the `local` on the next
/// line while the file is half-typed — see `member_access_with_nothing_after_
/// the_dot` in the recovery suite, and `Parser::member_name`.
#[test]
fn a_keyword_is_only_a_member_name_when_tight_against_the_dot() {
    // Adjacent: a member name.
    let tokens = Lexer::new("local x = t.match").tokenize().expect("lex ok");
    assert!(parse(tokens).is_ok(), "`t.match` should parse");

    // Separated: not a member name, so this is a parse error rather than a
    // silent reinterpretation of the next statement.
    for src in ["local x = t. match", "local x = t.\nmatch"] {
        let tokens = Lexer::new(src).tokenize().expect("lex ok");
        assert!(parse(tokens).is_err(), "`{src}` should not parse");
    }
}

// ── imports ──────────────────────────────────────────────────────────────────

fn only_import(src: &str) -> (ImportNames, String, bool, bool) {
    let m = parse_src(src);
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::Import {
                names,
                path,
                quoted,
                exported,
            } => (names.clone(), path.clone(), *quoted, *exported),
            other => panic!("expected an import, got {other:?}"),
        },
        other => panic!("expected an import, got {other:?}"),
    }
}

fn parse_error(src: &str) -> String {
    let tokens = Lexer::new(src).tokenize().expect("lex");
    match parse(tokens) {
        Ok(m) => panic!("expected an error, parsed {m:?}"),
        Err(e) => {
            let help = miette::Diagnostic::help(&e)
                .map(|h| h.to_string())
                .unwrap_or_default();
            format!("{e} {help}")
        }
    }
}

#[test]
fn a_namespace_import_is_named_by_its_last_segment() {
    let ns = |s: &str| ImportNames::Namespace(s.to_string());
    assert_eq!(
        only_import("import shine"),
        (ns("shine"), "shine".into(), false, false)
    );
    assert_eq!(
        only_import("import ui.widgets"),
        (ns("widgets"), "ui.widgets".into(), false, false)
    );
    assert_eq!(
        only_import("import \"ui/widgets\""),
        (ns("widgets"), "ui/widgets".into(), true, false)
    );
    assert_eq!(
        only_import("import shine as sh"),
        (ns("sh"), "shine".into(), false, false)
    );
    assert_eq!(
        only_import("import \"my-lib\" as lib"),
        (ns("lib"), "my-lib".into(), true, false)
    );
}

#[test]
fn a_path_that_is_not_a_name_needs_as() {
    let err = parse_error("import \"my-lib\"\n");
    assert!(err.contains("`as name`"), "{err}");
}

#[test]
fn from_imports_take_a_list_or_a_wildcard() {
    assert_eq!(
        only_import("from shine import Window, Button as Btn"),
        (
            ImportNames::List(vec![
                ("Window".into(), None),
                ("Button".into(), Some("Btn".into())),
            ]),
            "shine".into(),
            false,
            false
        )
    );
    assert_eq!(
        only_import("from \"ui/widgets\" import *"),
        (ImportNames::All, "ui/widgets".into(), true, false)
    );
}

#[test]
fn export_from_marks_a_re_export() {
    assert!(
        only_import("export from shapes import *").3,
        "a wildcard re-export"
    );
    let (names, _, _, exported) = only_import("export from shapes import Box as Crate");
    assert!(exported);
    assert_eq!(
        names,
        ImportNames::List(vec![("Box".into(), Some("Crate".into()))])
    );
}

#[test]
fn a_namespace_cannot_be_re_exported() {
    let err = parse_error("export import shine\n");
    assert!(err.contains("export from path import"), "{err}");
}

#[test]
fn the_removed_import_forms_say_what_to_write_instead() {
    for old in [
        "import * from \"uikit\"",
        "import * from shine",
        "import Window from shine",
        "import Window, Button from \"shine\"",
        "import Window as W from shine",
        "import Window as W, Button from shine",
    ] {
        let err = parse_error(old);
        assert!(err.contains("from \"uikit\" import *"), "{old}: {err}");
    }
}

#[test]
fn a_namespace_import_then_a_from_import_are_two_statements() {
    let m = parse_src(
        "import kit\nfrom kit import twice as tw\nimport kit as k\nfrom shine import *\n",
    );
    assert_eq!(m.stmts.len(), 4);
}

#[test]
fn a_namespace_member_is_one_name() {
    let m = parse_src("import kit\nlocal b = kit.Box(1).size\n");
    let Stmt::Local {
        value: Some(value), ..
    } = &m.stmts[1].value
    else {
        panic!("expected a local");
    };
    let Expr::Member { obj, name } = &value.value else {
        panic!("expected `.size`, got {:?}", value.value);
    };
    assert_eq!(name, "size");
    let Expr::Call { callee, .. } = &obj.value else {
        panic!("expected a call");
    };
    assert_eq!(callee.value, Expr::Ident("kit.Box".into()));
}

#[test]
fn a_member_of_a_value_is_not_a_namespace() {
    let m = parse_src("local kit = {}\nlocal b = kit.Box\n");
    let Stmt::Local {
        value: Some(value), ..
    } = &m.stmts[1].value
    else {
        panic!("expected a local");
    };
    assert!(
        matches!(value.value, Expr::Member { .. }),
        "{:?}",
        value.value
    );
}

#[test]
fn a_namespace_member_is_a_type_too() {
    let m = parse_src(
        "import kit\nlocal a: kit.Box = nil\nlocal b: kit.Box? = nil\nlocal c: kit.Box[] = {}\nlocal d: kit.Pair<integer>? = nil\n",
    );
    let ty = |i: usize| match &m.stmts[i].value {
        Stmt::Local { ty: Some(t), .. } => t.clone(),
        other => panic!("expected a typed local, got {other:?}"),
    };
    assert_eq!(ty(1), Type::Named("kit.Box".into()));
    assert_eq!(
        ty(2),
        Type::Nullable(Box::new(Type::Named("kit.Box".into())))
    );
    assert_eq!(
        ty(3),
        Type::Table {
            key: Some(Box::new(Type::Named("integer".into()))),
            value: Box::new(Type::Named("kit.Box".into())),
        }
    );
    assert_eq!(
        ty(4),
        Type::Nullable(Box::new(Type::generic(
            "kit.Pair",
            vec![Type::Named("integer".into())]
        )))
    );
}

#[test]
fn a_from_line_being_typed_does_not_break_the_import_above_it() {
    for src in [
        "import uikit\nfrom H",
        "import uikit as ui\nfrom H",
        "import uikit\nfrom H\n\nlocal x = 1\n",
    ] {
        let tokens = Lexer::new(src).tokenize().expect("lex");
        let parsed = saule_parser::parse_recover(tokens, src);
        let first_line_end = src.find('\n').unwrap();
        assert!(
            !parsed.errors.is_empty(),
            "{src}: the unfinished line is an error"
        );
        for e in &parsed.errors {
            let at = miette::Diagnostic::labels(e)
                .and_then(|mut l| l.next())
                .map(|l| l.offset())
                .unwrap_or(0);
            let second_line_end = src[first_line_end + 1..]
                .find('\n')
                .map_or(src.len(), |i| first_line_end + 1 + i);
            assert!(
                at > first_line_end && at <= second_line_end,
                "{src}: the error belongs on the `from` line: {e}"
            );
        }
        assert!(matches!(
            &parsed.module.stmts[0].value,
            Stmt::Decl(d) if matches!(&d.value, Decl::Import { names: ImportNames::Namespace(_), .. })
        ));
    }
}

// ── extern interface ─────────────────────────────────────────────────────────

#[test]
fn parses_extern_interface_with_async_methods() {
    let m = parse_src(
        "export extern interface Display\n  fn size() -> (integer, integer)\n  async fn ping(n: integer)\nend\n",
    );
    let Stmt::Decl(d) = &m.stmts[0].value else {
        panic!("expected a declaration");
    };
    let Decl::Interface {
        exported,
        is_extern,
        name,
        methods,
        ..
    } = &d.value
    else {
        panic!("expected an interface, got {:?}", d.value);
    };
    assert!(*exported && *is_extern);
    assert_eq!(name, "Display");
    assert_eq!(
        methods.iter().map(|m| (m.name.as_str(), m.is_async)).collect::<Vec<_>>(),
        [("size", false), ("ping", true)]
    );
    // The declaration's span starts at `extern`, not at `interface`.
    assert_eq!(d.span.start, "export ".len());
}

#[test]
fn a_local_extern_interface_and_a_plain_one_parse() {
    let m = parse_src("extern interface A\n  fn x()\nend\ninterface B\n  fn y()\nend\n");
    let flags: Vec<bool> = m
        .stmts
        .iter()
        .filter_map(|s| match &s.value {
            Stmt::Decl(d) => match &d.value {
                Decl::Interface { is_extern, .. } => Some(*is_extern),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(flags, [true, false]);
}

#[test]
fn extern_and_async_are_still_ordinary_names_elsewhere() {
    // Contextual keywords: only `extern interface` and `async fn` (inside
    // one) mean anything, so existing programs using the words keep working.
    let m = parse_src("local async = 1\nlocal extern = async + 1\nprintln(extern)\n");
    assert_eq!(m.stmts.len(), 3);
}

#[test]
fn async_fn_outside_an_extern_interface_is_refused() {
    let tokens = Lexer::new("interface A\n  async fn x()\nend\n")
        .tokenize()
        .unwrap();
    let err = format!("{:?}", parse(tokens).unwrap_err());
    assert!(err.contains("extern interface"), "{err}");
}

// ─── `type` aliases ──────────────────────────────────────────────────────

/// The one alias declared by `src`.
fn alias_of(src: &str) -> (bool, String, Vec<String>, Type) {
    let m = parse_src(src);
    assert_eq!(m.stmts.len(), 1, "one statement in {src:?}");
    match &m.stmts[0].value {
        Stmt::Decl(d) => match &d.value {
            Decl::TypeAlias {
                exported,
                name,
                type_params,
                ty,
                ..
            } => (*exported, name.clone(), type_params.clone(), ty.clone()),
            other => panic!("expected a type alias, got {other:?}"),
        },
        other => panic!("expected a declaration, got {other:?}"),
    }
}

fn named(n: &str) -> Type {
    Type::Named(n.into())
}

#[test]
fn parses_a_type_alias_of_a_named_type() {
    let (exported, name, params, ty) = alias_of("type UserId = integer");
    assert!(!exported);
    assert_eq!(name, "UserId");
    assert!(params.is_empty());
    assert_eq!(ty, named("integer"));
}

#[test]
fn parses_a_type_alias_of_a_function_type() {
    let (_, name, _, ty) = alias_of("type Handler = fn(string, integer) -> boolean");
    assert_eq!(name, "Handler");
    assert_eq!(
        ty,
        Type::Function {
            params: vec![named("string"), named("integer")],
            ret: Box::new(named("boolean")),
        }
    );
}

#[test]
fn parses_a_type_alias_of_a_nested_table_type() {
    let (_, _, _, ty) = alias_of("type Index = table<string, table<integer>>");
    assert_eq!(
        ty,
        Type::Table {
            key: Some(Box::new(named("string"))),
            value: Box::new(Type::Table {
                key: None,
                value: Box::new(named("integer")),
            }),
        }
    );
}

#[test]
fn parses_a_nullable_type_alias() {
    let (_, _, _, ty) = alias_of("type MaybeName = string?");
    assert_eq!(ty, Type::Nullable(Box::new(named("string"))));
}

#[test]
fn parses_an_exported_type_alias() {
    let (exported, name, _, _) = alias_of("export type Callback = fn() -> nil");
    assert!(exported);
    assert_eq!(name, "Callback");
}

#[test]
fn parses_a_generic_type_alias() {
    let (_, name, params, ty) = alias_of("type Pair<A, B> = table<A, B>");
    assert_eq!(name, "Pair");
    assert_eq!(params, ["A", "B"]);
    assert_eq!(
        ty,
        Type::Table {
            key: Some(Box::new(named("A"))),
            value: Box::new(named("B")),
        }
    );
}

#[test]
fn parses_a_type_alias_of_a_generic_application() {
    let (_, _, params, ty) = alias_of("type Outcome<T> = Result<T>?");
    assert_eq!(params, ["T"]);
    assert_eq!(
        ty,
        Type::Nullable(Box::new(Type::generic("Result", vec![named("T")])))
    );
}

/// The spans are what diagnostics and the editor point with.
#[test]
fn a_type_alias_records_where_its_name_and_its_type_are() {
    let src = "export type Names = table<string>";
    let m = parse_src(src);
    let Stmt::Decl(d) = &m.stmts[0].value else {
        panic!("expected a declaration");
    };
    let Decl::TypeAlias {
        name_span, ty_span, ..
    } = &d.value
    else {
        panic!("expected a type alias");
    };
    assert_eq!(&src[name_span.clone()], "Names");
    assert_eq!(&src[ty_span.clone()], "table<string>");
    // The declaration itself starts at `type`, as `export fn` starts at `fn`.
    assert_eq!(&src[d.span.clone()], "type Names = table<string>");
}

#[test]
fn type_aliases_sit_among_other_declarations() {
    let m = parse_src(
        "type Id = integer\n\
         class User\n  id: Id = 0\nend\n\
         type Users = table<User>\n\
         fn first(users: Users) -> User?\n  return users[1]\nend\n",
    );
    let kinds: Vec<&str> = m
        .stmts
        .iter()
        .map(|s| match &s.value {
            Stmt::Decl(d) => match &d.value {
                Decl::TypeAlias { .. } => "alias",
                Decl::Class { .. } => "class",
                Decl::Function { .. } => "fn",
                _ => "other",
            },
            _ => "statement",
        })
        .collect();
    assert_eq!(kinds, ["alias", "class", "alias", "fn"]);
}

/// `type` is a reserved word, like `class` and `enum`: it begins a
/// declaration and cannot name anything else.
#[test]
fn type_is_a_reserved_word() {
    for src in [
        "local type = 1\n",
        "fn f(type: string)\nend\n",
        "class Token\n  type: string = \"\"\nend\n",
        "type type = string\n",
        "local kind = type(3)\n",
        "fn type()\nend\n",
    ] {
        let tokens = Lexer::new(src).tokenize().unwrap();
        assert!(parse(tokens).is_err(), "should not parse: {src:?}");
    }
}

/// And the error for using it as a name says so, as for any keyword.
#[test]
fn naming_something_type_says_it_is_reserved() {
    let err = alias_error("local type = 1\n");
    assert!(err.contains("reserved word"), "{err}");
}

/// A member read is not a declaration position: a table or an object from
/// elsewhere may have a field of that name, and it stays reachable.
#[test]
fn a_member_called_type_can_still_be_read() {
    let m = parse_src("local kind = token.type\nlocal n = Math.type(1)\n");
    assert_eq!(m.stmts.len(), 2);
}

// ─── `is` ────────────────────────────────────────────────────────────────

/// The `v is T` at the root of the one expression statement in `src`.
fn is_of(src: &str) -> (Expr, Type, bool) {
    let m = parse_src(&format!("local probe = {src}\n"));
    match &m.stmts[0].value {
        Stmt::Local {
            value: Some(v), ..
        } => match &v.value {
            Expr::Is { value, ty, negated } => (value.value.clone(), ty.clone(), *negated),
            other => panic!("expected an `is` at the root of {src:?}, got {other:?}"),
        },
        other => panic!("expected a local, got {other:?}"),
    }
}

#[test]
fn parses_a_type_test() {
    let (value, ty, negated) = is_of("v is integer");
    assert_eq!(value, Expr::Ident("v".into()));
    assert_eq!(ty, named("integer"));
    assert!(!negated);
}

#[test]
fn parses_a_negated_type_test() {
    let (value, ty, negated) = is_of("v is not string");
    assert_eq!(value, Expr::Ident("v".into()));
    assert_eq!(ty, named("string"));
    assert!(negated);
}

#[test]
fn a_type_test_takes_any_type() {
    assert_eq!(is_of("v is Person").1, named("Person"));
    assert_eq!(
        is_of("v is string?").1,
        Type::Nullable(Box::new(named("string")))
    );
    assert_eq!(
        is_of("v is table<string, integer>").1,
        Type::Table {
            key: Some(Box::new(named("string"))),
            value: Box::new(named("integer")),
        }
    );
    assert_eq!(
        is_of("v is fn(integer) -> boolean").1,
        Type::Function {
            params: vec![named("integer")],
            ret: Box::new(named("boolean")),
        }
    );
    assert_eq!(
        is_of("v is Box<integer>").1,
        Type::generic("Box", vec![named("integer")])
    );
}

/// `is` sits with the comparisons: tighter than `and` / `or` / `==`,
/// looser than arithmetic and everything above it.
#[test]
fn a_type_test_binds_like_a_comparison() {
    // Arithmetic, a call, a member read and a cast all belong to its left.
    assert!(matches!(is_of("a + b is integer").0, Expr::Binary { op: BinOp::Add, .. }));
    assert!(matches!(is_of("f(x) is string").0, Expr::Call { .. }));
    assert!(matches!(is_of("p.owner is Person").0, Expr::Member { .. }));
    assert!(matches!(is_of("a ?? b is string").0, Expr::Binary { op: BinOp::Coalesce, .. }));

    // `and` / `or` take whole tests as operands.
    let m = parse_src("local both = a is integer and b is not string or c is Person\n");
    let Stmt::Local { value: Some(v), .. } = &m.stmts[0].value else {
        panic!("expected a local");
    };
    let Expr::Binary { op: BinOp::Or, lhs, rhs } = &v.value else {
        panic!("expected `or` at the root, got {:?}", v.value);
    };
    assert!(matches!(&rhs.value, Expr::Is { negated: false, .. }));
    let Expr::Binary { op: BinOp::And, lhs: l, rhs: r } = &lhs.value else {
        panic!("expected `and` under it");
    };
    assert!(matches!(&l.value, Expr::Is { negated: false, .. }));
    assert!(matches!(&r.value, Expr::Is { negated: true, .. }));

    // `==` is looser still: the test is its operand.
    let m = parse_src("local same = a is integer == b is integer\n");
    let Stmt::Local { value: Some(v), .. } = &m.stmts[0].value else {
        panic!("expected a local");
    };
    assert!(matches!(&v.value, Expr::Binary { op: BinOp::Eq, .. }));
}

/// `not` binds tighter than `is`, as it does than `==`: `not v is T` is
/// `(not v) is T`. The spelling for the other meaning is `v is not T`.
#[test]
fn a_leading_not_belongs_to_the_operand() {
    let (value, _, negated) = is_of("not v is boolean");
    assert!(matches!(value, Expr::Unary { op: UnaryOp::Not, .. }));
    assert!(!negated);
}

#[test]
fn a_type_test_is_a_condition() {
    let m = parse_src(
        "if v is integer then\n  x = 1\nelseif v is not string then\n  x = 2\nend\n\
         while node is Branch do\n  node = node.next\nend\n",
    );
    assert_eq!(m.stmts.len(), 2);
    let Stmt::If { cond, elseifs, .. } = &m.stmts[0].value else {
        panic!("expected an if");
    };
    assert!(matches!(&cond.value, Expr::Is { negated: false, .. }));
    assert!(matches!(&elseifs[0].0.value, Expr::Is { negated: true, .. }));
}

#[test]
fn a_type_test_records_its_whole_span() {
    let src = "local ok = shape is not Circle";
    let m = parse_src(src);
    let Stmt::Local { value: Some(v), .. } = &m.stmts[0].value else {
        panic!("expected a local");
    };
    assert_eq!(&src[v.span.clone()], "shape is not Circle");
}

/// `is` is reserved too: as an infix word it could not also be a name
/// without making `a\nis(b)` mean two things.
#[test]
fn is_is_a_reserved_word() {
    for src in ["local is = 1\n", "fn is(x: integer)\nend\n", "is(3)\n"] {
        let tokens = Lexer::new(src).tokenize().unwrap();
        assert!(parse(tokens).is_err(), "should not parse: {src:?}");
    }
    // A member of that name is still reachable.
    let m = parse_src("local yes = token.is(kind)\n");
    assert_eq!(m.stmts.len(), 1);
}

#[test]
fn a_type_test_needs_a_type() {
    let err = alias_error("local ok = v is\n");
    assert!(err.contains("Expected") || err.contains("Eof"), "{err}");
    let err = alias_error("local ok = v is 3\n");
    assert!(err.contains("type"), "{err}");
}

fn alias_error(src: &str) -> String {
    let tokens = Lexer::new(src).tokenize().unwrap();
    format!("{:?}", parse(tokens).expect_err("should not parse"))
}

#[test]
fn a_type_alias_needs_its_equals_sign() {
    let err = alias_error("type Id integer\n");
    assert!(err.contains("`=`"), "{err}");
}

#[test]
fn a_type_alias_needs_a_type_on_the_right() {
    let err = alias_error("type Id =\n");
    assert!(err.contains("Expected") || err.contains("Eof"), "{err}");
}

#[test]
fn a_type_alias_parameter_takes_no_bound() {
    let err = alias_error("type Sorted<T: Comparable> = table<T>\n");
    assert!(err.contains("take no bounds"), "{err}");
}

#[test]
fn a_type_alias_with_an_empty_parameter_list_is_refused() {
    let err = alias_error("type Box<> = table<integer>\n");
    assert!(err.contains("EmptyTypeParams"), "{err}");
}

/// Recovery keeps going past a broken alias: the declarations around it
/// still reach the checker.
#[test]
fn a_broken_alias_does_not_take_its_neighbours_with_it() {
    let src = "type Id integer\nfn after() -> integer\n  return 1\nend\n";
    let tokens = Lexer::new(src).tokenize().unwrap();
    let parsed = saule_parser::parse_recover(tokens, src);
    assert_eq!(parsed.errors.len(), 1, "{:?}", parsed.errors);
    assert!(
        parsed.module.stmts.iter().any(|s| matches!(
            &s.value,
            Stmt::Decl(d) if matches!(&d.value, Decl::Function { name, .. } if name == "after")
        )),
        "the function after the broken alias should survive"
    );
}
