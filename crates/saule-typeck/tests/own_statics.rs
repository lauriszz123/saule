//! A class's own `static fn`, called by its bare name from inside the class,
//! is checked as `Class.method(...)` is (lauriszz123/saule#168).

use saule_typeck::check;

/// The messages of every type error in `src`.
fn errors(src: &str) -> Vec<String> {
    let tokens = saule_lexer::Lexer::new(src)
        .tokenize()
        .unwrap_or_else(|e| panic!("source should lex: {e:?}\n{src}"));
    let module =
        saule_parser::parse(tokens).unwrap_or_else(|e| panic!("source should parse: {e:?}\n{src}"));
    let _ = saule_semantic::analyze(&module);
    check(&module).iter().map(ToString::to_string).collect()
}

/// A class with a static `show`, a function of the same name outside it, and
/// `body` as the class's method.
fn with_body(body: &str) -> Vec<String> {
    errors(&format!(
        "fn show(view: string) -> string\n  return view\nend\n\n\
         class Panel\n  static fn show(name: string, top: integer = 0) -> boolean\n    return top > 0\n  end\n\n\
         \x20 fn body()\n    {body}\n  end\nend\n"
    ))
}

#[test]
fn a_call_that_fits_is_accepted() {
    assert_eq!(
        with_body("local ok: boolean = show(\"a\", 2)"),
        Vec::<String>::new()
    );
    assert_eq!(
        with_body("local ok: boolean = show(top: 2, name: \"a\")"),
        Vec::<String>::new()
    );
}

#[test]
fn the_wrong_number_of_arguments_is_refused() {
    for call in ["show()", "show(\"a\", 1, 2)"] {
        let found = with_body(call);
        assert!(
            found.len() == 1 && found[0].contains("`Panel.show` expects"),
            "{call}: {found:?}"
        );
    }
}

#[test]
fn a_wrong_argument_is_refused() {
    let found = with_body("show(\"a\", \"b\")");
    assert_eq!(
        found,
        ["argument 2 of `Panel.show` expects `integer`, got `string`"]
    );
}

#[test]
fn the_static_is_the_one_meant_and_not_the_function_outside() {
    // One string is all the function takes; what comes back is the static's.
    let found = with_body("local s: string = show(\"a\")");
    assert!(found.iter().any(|m| m.contains("boolean")), "{found:?}");
}

#[test]
fn a_local_of_the_name_shadows_the_static() {
    let found = with_body(
        "local show = fn(n: integer) -> integer return n end\n    local n: integer = show(3)",
    );
    assert_eq!(found, Vec::<String>::new());
    // Its own parameters are the ones checked.
    let found = with_body(
        "local show = fn(n: integer) -> integer return n end\n    local n: integer = show(\"a\")",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("expects `integer`"), "{found:?}");
}
