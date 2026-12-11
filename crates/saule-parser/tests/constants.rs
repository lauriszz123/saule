//! `const`: the forms it parses to, and the mistakes in writing one.
//!
//! Each error is checked in both modes: the strict parse stops on it, and
//! the recovering parse the editor uses reports it once and reads on.

use miette::Diagnostic;
use saule_ast::{ClassMember, Decl, Stmt};
use saule_lexer::Lexer;
use saule_parser::{ParseError, Parsed, parse, parse_recover};

fn stmts(src: &str) -> Vec<Stmt> {
    let tokens = Lexer::new(src).tokenize().expect("lex ok");
    parse(tokens)
        .unwrap_or_else(|e| panic!("should parse: {e:?}\n{src}"))
        .stmts
        .into_iter()
        .map(|s| s.value)
        .collect()
}

fn recover(src: &str) -> Parsed {
    let tokens = Lexer::new(src).tokenize().expect("lex ok");
    parse_recover(tokens, src)
}

fn strict_error(src: &str) -> ParseError {
    let tokens = Lexer::new(src).tokenize().expect("lex ok");
    match parse(tokens) {
        Ok(_) => panic!("strict parse should have rejected:\n{src}"),
        Err(e) => e,
    }
}

/// The class members of the one class `src` declares.
fn members(src: &str) -> Vec<ClassMember> {
    match stmts(src).remove(0) {
        Stmt::Decl(d) => match d.value {
            Decl::Class { members, .. } => members.into_iter().map(|m| m.value).collect(),
            other => panic!("expected a class, got {other:?}"),
        },
        other => panic!("expected a declaration, got {other:?}"),
    }
}

/// `(is_static, is_private, is_const, has_default)` of a field.
fn field_shape(m: &ClassMember) -> (bool, bool, bool, bool) {
    match m {
        ClassMember::Field {
            is_static,
            is_private,
            is_const,
            default,
            ..
        } => (*is_static, *is_private, *is_const, default.is_some()),
        other => panic!("expected a field, got {other:?}"),
    }
}

// ── the forms ───────────────────────────────────────────────────────────────

#[test]
fn const_is_a_local_marked_constant() {
    match &stmts("const MAX: integer = 8\n")[0] {
        Stmt::Local {
            name,
            ty,
            value,
            is_const,
            ..
        } => {
            assert_eq!(name, "MAX");
            assert!(ty.is_some() && value.is_some() && *is_const);
        }
        other => panic!("expected a local, got {other:?}"),
    }
    match &stmts("const greeting = \"hi\"\n")[0] {
        Stmt::Local { ty, is_const, .. } => assert!(ty.is_none() && *is_const),
        other => panic!("expected a local, got {other:?}"),
    }
}

#[test]
fn local_is_not_constant() {
    match &stmts("local n = 1\n")[0] {
        Stmt::Local { is_const, .. } => assert!(!is_const),
        other => panic!("expected a local, got {other:?}"),
    }
}

#[test]
fn const_spans_the_whole_declaration() {
    let src = "const MAX = 8\n";
    let tokens = Lexer::new(src).tokenize().unwrap();
    let module = parse(tokens).unwrap();
    assert_eq!(module.stmts[0].span, 0..13);
    match &module.stmts[0].value {
        Stmt::Local { name_span, .. } => assert_eq!(&src[name_span.clone()], "MAX"),
        other => panic!("expected a local, got {other:?}"),
    }
}

#[test]
fn const_parses_inside_a_body() {
    let src = "fn f() -> integer\n  const n = 2\n  return n\nend\n";
    assert_eq!(stmts(src).len(), 1);
}

#[test]
fn export_const_is_a_constant_module_variable() {
    match &stmts("export const MAX: integer = 8\n")[0] {
        Stmt::Decl(d) => match &d.value {
            Decl::Variable {
                exported,
                is_const,
                name,
                ..
            } => assert!(*exported && *is_const && name == "MAX"),
            other => panic!("expected a variable, got {other:?}"),
        },
        other => panic!("expected a declaration, got {other:?}"),
    }
    match &stmts("export version: integer = 1\n")[0] {
        Stmt::Decl(d) => match &d.value {
            Decl::Variable { is_const, .. } => assert!(!is_const),
            other => panic!("expected a variable, got {other:?}"),
        },
        other => panic!("expected a declaration, got {other:?}"),
    }
}

#[test]
fn const_fields_take_the_modifiers_in_any_order() {
    let ms = members(
        "class C\n  const a: integer\n  static const b: integer = 1\n  const static c: integer = 2\n  local const d: integer\n  const local e: integer\n  static local const f: integer = 3\n  const local static g: integer = 4\n  h: integer = 5\nend\n",
    );
    let shapes: Vec<_> = ms.iter().map(field_shape).collect();
    assert_eq!(
        shapes,
        vec![
            (false, false, true, false),
            (true, false, true, true),
            (true, false, true, true),
            (false, true, true, false),
            (false, true, true, false),
            (true, true, true, true),
            (true, true, true, true),
            (false, false, false, true),
        ]
    );
}

#[test]
fn const_is_a_reserved_word() {
    let err = strict_error("local const = 1\n");
    assert!(
        err.help()
            .map(|h| h.to_string())
            .unwrap_or_default()
            .contains("`const` is a reserved word"),
        "{err}"
    );
}

// ── the mistakes ────────────────────────────────────────────────────────────

#[test]
fn a_const_without_a_value_is_refused_at_its_name() {
    for (src, example) in [
        ("const MAX: integer\n", "`const MAX: integer = value`"),
        ("const MAX\n", "`const MAX = value`"),
        (
            "export const MAX: integer\n",
            "`export const MAX: integer = value`",
        ),
        (
            "class C\n  static const max: table<string, integer>\nend\n",
            "`static const max: table<string, integer> = value`",
        ),
        (
            "class C\n  static local const max: integer?\nend\n",
            "`static local const max: integer? = value`",
        ),
    ] {
        let err = strict_error(src);
        assert!(
            matches!(err, ParseError::ConstWithoutValue { .. }),
            "{err:?}"
        );
        let name = if src.contains("max") { "max" } else { "MAX" };
        assert_eq!(&src[err.span().clone()], name, "{src}");
        assert_eq!(err.to_string(), format!("constant `{name}` has no value"));
        let help = err.help().unwrap().to_string();
        assert!(help.contains(example), "{help}");

        let parsed = recover(src);
        assert_eq!(parsed.errors.len(), 1, "{:?}", parsed.errors);
    }
}

#[test]
fn an_instance_const_field_may_leave_its_value_to_init() {
    let ms = members("class C\n  const id: integer\nend\n");
    assert_eq!(field_shape(&ms[0]), (false, false, true, false));
}

#[test]
fn a_const_declares_one_name() {
    let src = "const a, b = 1, 2\n";
    let err = strict_error(src);
    assert!(err.to_string().contains("found `,`"), "{err}");
    let help = err.help().unwrap().to_string();
    assert!(help.contains("a `const` declares one name"), "{help}");

    // Read on as one declaration: no second error for `, 2`.
    let parsed = recover(src);
    assert_eq!(parsed.errors.len(), 1, "{:?}", parsed.errors);
}

#[test]
fn const_fn_is_refused() {
    let err = strict_error("const fn f()\nend\n");
    assert!(err.to_string().contains("found `fn`"), "{err}");
    assert!(
        err.help()
            .unwrap()
            .to_string()
            .contains("const name = fn()"),
        "{err:?}"
    );
}

#[test]
fn a_const_method_is_refused() {
    let err = strict_error("class C\n  const fn go()\n  end\nend\n");
    assert!(err.to_string().contains("a field after `const`"), "{err}");
}

#[test]
fn recovery_reads_past_a_broken_const_to_the_next_statement() {
    let parsed = recover("const = 1\nlocal ok = 2\n");
    assert!(!parsed.errors.is_empty());
    assert!(
        parsed.module.stmts.iter().any(|s| matches!(
            &s.value,
            Stmt::Local { name, .. } if name == "ok"
        )),
        "{:?}",
        parsed.module.stmts
    );
}
