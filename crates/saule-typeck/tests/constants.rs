//! `const` fields: where `self.field = v` is the one write allowed, and
//! where it is not.
//!
//! An instance `const` field is set by its default or directly in the
//! `init` of the class that declares it. A `static const` is never
//! assigned. A bare-name write to a constant is the resolver's, and tested
//! with it; these are the writes through a receiver.

use saule_ast::Module;
use saule_typeck::{TypeCheckError, check};

fn parse(src: &str) -> Module {
    let tokens = saule_lexer::Lexer::new(src)
        .tokenize()
        .unwrap_or_else(|e| panic!("source should lex: {e:?}\n{src}"));
    saule_parser::parse(tokens).unwrap_or_else(|e| panic!("source should parse: {e:?}\n{src}"))
}

fn errors(src: &str) -> Vec<TypeCheckError> {
    let module = parse(src);
    let _ = saule_semantic::analyze(&module);
    check(&module)
}

fn accepts(src: &str) {
    let errs = errors(src);
    assert!(
        errs.is_empty(),
        "expected no type errors, got {errs:?}\n{src}"
    );
}

/// The errors about constant fields, as `title | label`.
fn rejects(src: &str, expected: &[&str]) {
    let got: Vec<String> = errors(src)
        .iter()
        .filter(|e| {
            matches!(
                e,
                TypeCheckError::AssignToConstField { .. }
                    | TypeCheckError::AssignToStaticConst { .. }
            )
        })
        .map(|e| {
            let label = miette::Diagnostic::labels(e)
                .and_then(|mut l| l.next())
                .and_then(|l| l.label().map(str::to_string))
                .unwrap_or_default();
            format!("{e} | {label}")
        })
        .collect();
    assert_eq!(got, expected, "\n{src}");
}

const PLAYER: &str = "class Player\n  const id: integer\n  name: string = \"\"\n";

// ── the write that is allowed ───────────────────────────────────────────────

#[test]
fn init_sets_a_constant_field() {
    accepts(&format!(
        "{PLAYER}  fn init(id: integer)\n    self.id = id\n  end\nend\n"
    ));
}

#[test]
fn init_may_set_it_on_any_path_and_more_than_once() {
    accepts(&format!(
        "{PLAYER}  fn init(id: integer)\n    self.id = 0\n    if id > 0 then\n      self.id = id\n    end\n    self.id += 1\n    while false do\n      self.id = 2\n    end\n  end\nend\n"
    ));
}

#[test]
fn a_constant_field_with_a_default_needs_no_init() {
    accepts(
        "class C\n  const id: integer = 1\n  local const secret: string = \"s\"\nend\nlocal c = C()\nlocal n = c.id\n",
    );
}

#[test]
fn a_constant_field_is_read_like_any_other() {
    accepts(&format!(
        "{PLAYER}  fn init(id: integer)\n    self.id = id\n  end\n  fn label() -> string\n    return self.name .. tostring(self.id)\n  end\nend\nlocal p = Player(1)\nlocal n: integer = p.id\n"
    ));
}

#[test]
fn a_constant_field_holding_a_table_can_still_be_changed_through() {
    accepts(
        "class Bag\n  const items: table<string> = {}\n  fn add(s: string)\n    self.items[#self.items + 1] = s\n    Table.insert(self.items, s)\n  end\nend\n",
    );
}

#[test]
fn a_subclass_may_redeclare_a_constant_field_as_constant() {
    accepts(
        "class Base\n  const id: integer = 0\nend\nclass Child extends Base\n  const id: integer = 1\nend\n",
    );
}

#[test]
fn a_subclass_cannot_redeclare_a_constant_field_as_mutable() {
    // A redeclared field is the parent's slot, so this would let `bump`
    // rewrite what `Base` promised never changes.
    let errs = errors(
        "class Base\n  const id: integer = 0\nend\nclass Mid extends Base\nend\nclass Child extends Mid\n  id: integer = 1\nend\n",
    );
    let got: Vec<String> = errs
        .iter()
        .filter(|e| matches!(e, TypeCheckError::ConstFieldRedeclared { .. }))
        .map(|e| e.to_string())
        .collect();
    assert_eq!(
        got,
        ["`Child.id` redeclares the constant field `Base.id` without `const`"]
    );
}

// ── the writes that are not ─────────────────────────────────────────────────

#[test]
fn a_method_cannot_set_a_constant_field() {
    rejects(
        &format!(
            "{PLAYER}  fn init(id: integer)\n    self.id = id\n  end\n  fn rename()\n    self.id = 2\n  end\nend\n"
        ),
        &["cannot assign to constant field `Player.id` | assigned outside `init`"],
    );
}

#[test]
fn a_compound_assignment_outside_init_is_a_write_too() {
    rejects(
        &format!(
            "{PLAYER}  fn init()\n    self.id = 0\n  end\n  fn bump()\n    self.id += 1\n  end\nend\n"
        ),
        &["cannot assign to constant field `Player.id` | assigned outside `init`"],
    );
}

#[test]
fn a_multiple_assignment_outside_init_is_refused() {
    rejects(
        &format!(
            "{PLAYER}  fn init()\n    self.id = 0\n  end\n  fn swap()\n    self.name, self.id = \"x\", 2\n  end\nend\n"
        ),
        &["cannot assign to constant field `Player.id` | assigned outside `init`"],
    );
}

#[test]
fn code_outside_the_class_cannot_set_it() {
    rejects(
        &format!(
            "{PLAYER}  fn init()\n    self.id = 0\n  end\nend\nlocal p = Player()\np.id = 3\n"
        ),
        &["cannot assign to constant field `Player.id` | assigned outside `init`"],
    );
}

#[test]
fn a_static_method_cannot_set_it_on_an_instance() {
    rejects(
        &format!(
            "{PLAYER}  fn init()\n    self.id = 0\n  end\n  static fn reset(p: Player)\n    p.id = 0\n  end\nend\n"
        ),
        &["cannot assign to constant field `Player.id` | assigned outside `init`"],
    );
}

#[test]
fn init_cannot_set_it_on_another_object() {
    rejects(
        &format!(
            "{PLAYER}  fn init(other: Player?)\n    self.id = 0\n    if other != nil then\n      other.id = 1\n    end\n  end\nend\n"
        ),
        &[
            "cannot assign to constant field `Player.id` | assigned on another object, not on `self`",
        ],
    );
}

#[test]
fn a_lambda_written_in_init_cannot_set_it() {
    rejects(
        &format!(
            "{PLAYER}  fn init()\n    self.id = 0\n    local later = fn()\n      self.id = 5\n    end\n    later()\n  end\nend\n"
        ),
        &["cannot assign to constant field `Player.id` | assigned outside `init`"],
    );
}

#[test]
fn init_is_init_again_after_a_lambda_in_it() {
    accepts(&format!(
        "{PLAYER}  fn init()\n    local f = fn() -> integer\n      return 1\n    end\n    self.id = f()\n  end\nend\n"
    ));
}

#[test]
fn a_subclass_init_cannot_set_its_parent_s_constant_field() {
    rejects(
        "class Base\n  const id: integer = 0\nend\nclass Child extends Base\n  fn init()\n    self.super()\n    self.id = 5\n  end\nend\n",
        &[
            "cannot assign to constant field `Base.id` | assigned in `Child`'s `init`, not in `Base`'s",
        ],
    );
}

#[test]
fn a_grandchild_reaches_the_declaring_class_through_the_chain() {
    rejects(
        "class A\n  const id: integer = 0\nend\nclass B extends A\nend\nclass C extends B\n  fn rename()\n    self.id = 1\n  end\nend\n",
        &["cannot assign to constant field `A.id` | assigned outside `init`"],
    );
}

#[test]
fn a_private_constant_field_is_guarded_too() {
    rejects(
        "class C\n  local const secret: string = \"s\"\n  fn leak()\n    self.secret = \"t\"\n  end\nend\n",
        &["cannot assign to constant field `C.secret` | assigned outside `init`"],
    );
}

#[test]
fn a_static_constant_cannot_be_assigned_through_the_class() {
    rejects(
        "class Config\n  static const max: integer = 8\nend\nConfig.max = 0\n",
        &["cannot assign to static constant `Config.max` | `Config.max` is a constant"],
    );
}

#[test]
fn a_static_constant_cannot_be_assigned_even_in_init() {
    rejects(
        "class Config\n  static const max: integer = 8\n  fn init()\n    Config.max = 1\n  end\nend\n",
        &["cannot assign to static constant `Config.max` | `Config.max` is a constant"],
    );
}

#[test]
fn an_inherited_static_constant_is_guarded_through_the_subclass() {
    rejects(
        "class Base\n  static const max: integer = 8\nend\nclass Child extends Base\nend\nChild.max = 0\n",
        &["cannot assign to static constant `Base.max` | `Base.max` is a constant"],
    );
}

// ── the message ─────────────────────────────────────────────────────────────

#[test]
fn the_help_names_the_class_whose_init_may_set_it() {
    let errs = errors(
        "class Base\n  const id: integer = 0\nend\nclass Child extends Base\n  fn go()\n    self.id = 1\n  end\nend\n",
    );
    let help = errs
        .iter()
        .find_map(|e| miette::Diagnostic::help(e).map(|h| h.to_string()))
        .expect("a help line");
    assert!(help.contains("in `Base`'s own `init`"), "{help}");
    assert!(help.contains("`self.id = ...`"), "{help}");
}
