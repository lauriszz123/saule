//! Constants across turns: a `const` stays constant in every later turn,
//! until a later turn declares the name again.

use super::*;

fn refused(repl: &mut ReplSession, src: &str) -> String {
    match repl.eval(src) {
        Ok(_) => panic!("expected `{src}` to be refused"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn a_constant_cannot_be_assigned_in_a_later_turn() {
    let mut repl = session();
    repl.eval("const MAX = 8").unwrap();
    let err = refused(&mut repl, "MAX = 9");
    assert!(err.contains("cannot assign to constant `MAX`"), "{err}");
    let err = refused(&mut repl, "MAX += 1");
    assert!(err.contains("cannot assign to constant `MAX`"), "{err}");
    // A function written in a later turn cannot either.
    let err = refused(&mut repl, "fn reset()\n    MAX = 0\nend");
    assert!(err.contains("cannot assign to constant `MAX`"), "{err}");
    // The refused turns changed nothing.
    assert_eq!(shown(&mut repl, "MAX").as_deref(), Some("8"));
}

#[test]
fn a_constant_still_holds_what_it_was_given() {
    let mut repl = session();
    repl.eval("const names: table<string> = {}").unwrap();
    repl.eval("Table.insert(names, \"ana\")").unwrap();
    assert_eq!(shown(&mut repl, "#names").as_deref(), Some("1"));
    assert!(refused(&mut repl, "names = {}").contains("constant"));
}

#[test]
fn declaring_the_name_again_in_a_later_turn_replaces_the_constant() {
    let mut repl = session();
    repl.eval("const n = 1").unwrap();
    repl.eval("local n = 2").unwrap();
    repl.eval("n = 3").unwrap();
    assert_eq!(shown(&mut repl, "n").as_deref(), Some("3"));

    // …and the other way round.
    repl.eval("const n = 4").unwrap();
    assert!(refused(&mut repl, "n = 5").contains("constant"));
    assert_eq!(shown(&mut repl, "n").as_deref(), Some("4"));
}

#[test]
fn a_constant_from_a_failing_turn_is_not_kept() {
    let mut repl = session();
    assert!(repl.eval("const gone = 1\nthrow Error(\"no\")").is_err());
    // Not a constant now — not declared at all.
    let err = refused(&mut repl, "gone = 2");
    assert!(!err.contains("constant"), "{err}");
}

#[test]
fn a_constant_field_is_guarded_in_later_turns() {
    let mut repl = session();
    repl.eval(
        "class P\n    const id: integer\n    static const max: integer = 3\n    fn init(id: integer)\n        self.id = id\n    end\nend",
    )
    .unwrap();
    repl.eval("local p = P(7)").unwrap();
    assert_eq!(shown(&mut repl, "p.id").as_deref(), Some("7"));
    let err = refused(&mut repl, "p.id = 1");
    assert!(err.contains("constant field `P.id`"), "{err}");
    let err = refused(&mut repl, "P.max = 1");
    assert!(err.contains("static constant `P.max`"), "{err}");
}

#[test]
fn env_lists_a_constant_as_const() {
    let mut repl = session();
    repl.eval("const MAX: integer = 8").unwrap();
    repl.eval("local n = 1").unwrap();
    let env = repl.env_entries();
    let max = env.iter().find(|e| e.name == "MAX").expect("MAX listed");
    assert_eq!(max.kind, EnvKind::Const);
    assert_eq!(max.kind.label(), "const");
    let n = env.iter().find(|e| e.name == "n").expect("n listed");
    assert_eq!(n.kind, EnvKind::Var);
}

#[test]
fn reset_forgets_the_constants() {
    let mut repl = session();
    repl.eval("const n = 1").unwrap();
    repl.reset().unwrap();
    repl.eval("local n = 2").unwrap();
    repl.eval("n = 3").unwrap();
    assert_eq!(shown(&mut repl, "n").as_deref(), Some("3"));
}

#[test]
fn an_imported_constant_is_constant_in_the_session() {
    let tmp = std::env::temp_dir().join(format!("saule_repl_const_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(
        tmp.join("limits.sau"),
        "export const MAX: integer = 8\nexport count: integer = 0\n",
    )
    .unwrap();

    let mut repl = ReplSession::new(tmp.clone()).unwrap();
    repl.eval("from \"limits\" import MAX, count").unwrap();
    assert_eq!(shown(&mut repl, "MAX").as_deref(), Some("8"));
    let err = refused(&mut repl, "MAX = 1");
    assert!(err.contains("cannot assign to constant `MAX`"), "{err}");
    repl.eval("count = 2").unwrap();

    let _ = std::fs::remove_dir_all(&tmp);
}
