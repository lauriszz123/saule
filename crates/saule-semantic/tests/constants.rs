//! `const` names: which writes are refused, and which only look like they
//! should be.
//!
//! The resolver guards a name wherever it lives — a local, an upvalue, a
//! module slot, a class static reached by bare name, an import — so each of
//! those has a case here. Fields reached through a receiver are the type
//! checker's, and tested there.

use std::collections::HashSet;

use saule_ast::Module;
use saule_semantic::{ModuleSeed, SemanticError, analyze, analyze_with_seed, module_constants};

fn parse(src: &str) -> Module {
    let tokens = saule_lexer::Lexer::new(src)
        .tokenize()
        .unwrap_or_else(|e| panic!("source should lex: {e:?}\n{src}"));
    saule_parser::parse(tokens).unwrap_or_else(|e| panic!("source should parse: {e:?}\n{src}"))
}

fn errors(src: &str) -> Vec<SemanticError> {
    analyze(&parse(src))
}

fn accepts(src: &str) {
    let errs = errors(src);
    assert!(errs.is_empty(), "expected no errors, got {errs:?}\n{src}");
}

/// The errors about constants `src` produces, rendered.
fn constant_errors(errs: &[SemanticError]) -> Vec<String> {
    errs.iter()
        .filter(|e| {
            matches!(
                e,
                SemanticError::AssignToConstant { .. }
                    | SemanticError::AssignToStaticConstant { .. }
                    | SemanticError::ConstantRedeclared { .. }
            )
        })
        .map(|e| e.to_string())
        .collect()
}

/// Assert `src` produces exactly the constant errors in `expected`.
fn rejects(src: &str, expected: &[&str]) {
    let got = constant_errors(&errors(src));
    assert_eq!(got, expected, "\n{src}");
}

// ── writes that are refused ─────────────────────────────────────────────────

#[test]
fn assigning_a_constant_is_refused() {
    rejects(
        "const MAX = 8\nMAX = 9\n",
        &["cannot assign to constant `MAX`"],
    );
}

#[test]
fn every_compound_operator_is_a_write() {
    for op in ["+=", "-=", "*=", "/=", "%=", "^=", "..="] {
        let src = format!("const n = 1\nn {op} 2\n");
        rejects(&src, &["cannot assign to constant `n`"]);
    }
}

#[test]
fn a_multiple_assignment_is_refused_per_constant_target() {
    rejects(
        "const a = 1\nlocal b = 2\nconst c = 3\na, b, c = 4, 5, 6\n",
        &[
            "cannot assign to constant `a`",
            "cannot assign to constant `c`",
        ],
    );
}

#[test]
fn a_typed_constant_is_as_constant_as_an_untyped_one() {
    rejects(
        "const MAX: integer = 8\nMAX = 9\n",
        &["cannot assign to constant `MAX`"],
    );
}

#[test]
fn a_function_declared_above_a_top_level_constant_cannot_assign_it() {
    rejects(
        "fn reset()\n  MAX = 0\nend\nconst MAX = 8\n",
        &["cannot assign to constant `MAX`"],
    );
}

#[test]
fn a_method_cannot_assign_a_top_level_constant() {
    rejects(
        "const MAX = 8\nclass C\n  fn go()\n    MAX = 0\n  end\nend\n",
        &["cannot assign to constant `MAX`"],
    );
}

#[test]
fn a_constant_in_a_function_body_is_constant() {
    rejects(
        "fn f()\n  const n = 1\n  n = 2\nend\n",
        &["cannot assign to constant `n`"],
    );
}

#[test]
fn a_constant_is_constant_in_the_blocks_below_it() {
    rejects(
        "fn f()\n  const n = 1\n  if true then\n    while true do\n      n = 2\n      break\n    end\n  end\nend\n",
        &["cannot assign to constant `n`"],
    );
}

#[test]
fn a_closure_cannot_assign_a_captured_constant() {
    rejects(
        "fn f()\n  const n = 1\n  local g = fn()\n    local h = fn()\n      n = 2\n    end\n  end\nend\n",
        &["cannot assign to constant `n`"],
    );
}

#[test]
fn a_constant_inside_a_top_level_block_is_constant() {
    rejects(
        "if true then\n  const n = 1\n  n = 2\nend\n",
        &["cannot assign to constant `n`"],
    );
}

#[test]
fn a_constant_lambda_cannot_be_replaced_even_from_inside_itself() {
    rejects(
        "const fact = fn(n: integer) -> integer\n  fact = nil\n  return n\nend\n",
        &["cannot assign to constant `fact`"],
    );
}

#[test]
fn a_static_constant_cannot_be_assigned_by_its_bare_name() {
    rejects(
        "class Config\n  static const max: integer = 8\n  static fn reset()\n    max = 0\n  end\n  fn bump()\n    max += 1\n  end\nend\n",
        &[
            "cannot assign to static constant `Config.max`",
            "cannot assign to static constant `Config.max`",
        ],
    );
}

// ── writes that are not to the constant ─────────────────────────────────────

#[test]
fn reading_a_constant_is_fine() {
    accepts("const MAX = 8\nlocal twice = MAX * 2\nfn f() -> integer\n  return MAX\nend\n");
}

#[test]
fn only_the_binding_is_constant_not_what_it_holds() {
    accepts(
        "class P\n  n: integer = 0\nend\nconst players: table<string> = {}\nplayers[1] = \"ana\"\nconst p = P()\np.n = 3\n",
    );
}

#[test]
fn a_local_in_a_function_shadows_a_top_level_constant() {
    accepts("const n = 1\nfn f()\n  local n = 2\n  n = 3\nend\n");
}

#[test]
fn a_local_in_an_inner_block_shadows_a_constant() {
    accepts("fn f()\n  const n = 1\n  if true then\n    local n = 2\n    n = 3\n  end\nend\n");
}

#[test]
fn a_parameter_shadows_a_constant() {
    accepts("const n = 1\nfn f(n: integer)\n  n = 2\nend\n");
}

#[test]
fn a_loop_variable_shadows_a_constant() {
    accepts("const i = 1\nfn f()\n  for i = 1, 3 do\n    i = 5\n  end\nend\n");
}

#[test]
fn a_constant_shadows_a_local_until_its_block_ends() {
    rejects(
        "fn f()\n  local n = 1\n  if true then\n    const n = 2\n    n = 3\n  end\n  n = 4\nend\n",
        &["cannot assign to constant `n`"],
    );
}

#[test]
fn a_sibling_function_s_constant_is_not_this_one_s() {
    accepts("fn f()\n  const n = 1\nend\nfn g()\n  local n = 2\n  n = 3\nend\n");
}

#[test]
fn a_mutable_static_beside_a_constant_one_is_writable() {
    accepts(
        "class C\n  static const max: integer = 8\n  static count: integer = 0\n  static fn bump()\n    count = count + max\n  end\nend\n",
    );
}

#[test]
fn a_parameter_shadows_a_static_constant() {
    accepts(
        "class C\n  static const max: integer = 8\n  static fn f(max: integer)\n    max = 2\n  end\nend\n",
    );
}

// ── declaring the name again ────────────────────────────────────────────────

#[test]
fn a_top_level_constant_cannot_be_declared_again() {
    for again in [
        "local MAX = 9",
        "const MAX = 9",
        "export MAX = 9",
        "export const MAX = 9",
        "local MAX, other = 1, 2",
        "fn MAX()\nend",
        "class MAX\nend",
    ] {
        rejects(
            &format!("const MAX = 8\n{again}\n"),
            &["`MAX` is already declared as a constant"],
        );
    }
}

#[test]
fn a_name_declared_before_a_constant_cannot_be_reused_for_it() {
    rejects(
        "local MAX = 8\nconst MAX = 9\n",
        &["`MAX` is already declared as a constant"],
    );
}

#[test]
fn redeclaring_a_mutable_top_level_name_is_still_allowed() {
    accepts("local n = 1\nlocal n = 2\n");
}

#[test]
fn a_constant_inside_a_function_may_be_declared_again_there() {
    // Each `const` in a body is a binding of its own, not a module slot, so a
    // second one shadows the first rather than rewriting it.
    accepts("fn f()\n  const n = 1\n  const n = 2\nend\n");
}

// ── constants from elsewhere ────────────────────────────────────────────────

fn seeded(src: &str, constants: &[&str]) -> Vec<String> {
    let seed = ModuleSeed {
        constants: constants.iter().map(|c| c.to_string()).collect(),
        wildcard_names: Some(constants.iter().map(|c| c.to_string()).collect()),
        ..ModuleSeed::default()
    };
    constant_errors(&analyze_with_seed(&parse(src), seed))
}

#[test]
fn an_imported_constant_cannot_be_assigned() {
    assert_eq!(
        seeded("from \"lib\" import MAX\nMAX = 1\n", &["MAX"]),
        ["cannot assign to constant `MAX`"]
    );
    assert_eq!(
        seeded(
            "from \"lib\" import MAX\nfn f()\n  MAX += 1\nend\n",
            &["MAX"]
        ),
        ["cannot assign to constant `MAX`"]
    );
}

#[test]
fn a_module_s_own_declaration_wins_over_an_imported_constant() {
    assert!(seeded("local MAX = 1\nMAX = 2\n", &["MAX"]).is_empty());
}

#[test]
fn module_constants_lists_the_top_level_constants() {
    let module = parse(
        "const A = 1\nexport const B = 2\nlocal c = 3\nexport d = 4\nfn f()\n  const inner = 5\nend\nclass K\n  static const s: integer = 6\nend\n",
    );
    let got = module_constants(&module);
    let want: HashSet<String> = ["A", "B"].iter().map(|s| s.to_string()).collect();
    assert_eq!(got, want);
}

// ── the messages ────────────────────────────────────────────────────────────

#[test]
fn the_error_points_at_the_name_written() {
    let src = "const MAX = 8\nMAX = 9\n";
    let errs = errors(src);
    let err = errs
        .iter()
        .find(|e| matches!(e, SemanticError::AssignToConstant { .. }))
        .expect("an error");
    let label = miette::Diagnostic::labels(err)
        .and_then(|mut l| l.next())
        .expect("a label");
    assert_eq!(&src[label.offset()..label.offset() + label.len()], "MAX");
    assert_eq!(label.label(), Some("`MAX` is a constant"));
    let help = miette::Diagnostic::help(err).unwrap().to_string();
    assert!(help.contains("declare it with `local`"), "{help}");
}

#[test]
fn a_redeclaration_points_at_the_second_name() {
    let src = "const MAX = 8\nlocal MAX = 9\n";
    let errs = errors(src);
    let err = errs
        .iter()
        .find(|e| matches!(e, SemanticError::ConstantRedeclared { .. }))
        .expect("an error");
    let label = miette::Diagnostic::labels(err)
        .and_then(|mut l| l.next())
        .expect("a label");
    assert_eq!(
        label.offset(),
        src.find("local MAX").unwrap() + "local ".len()
    );
}
