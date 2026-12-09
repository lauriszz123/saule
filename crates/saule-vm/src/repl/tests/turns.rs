//! Turns that fail, before or while they run, and what an earlier turn
//! declared as later turns reach it.

use super::*;

#[test]
fn a_class_declared_by_a_failing_turn_does_not_take_the_next_ones_place() {
    // The VM keeps a failed turn's classes; the compiler tables used to
    // forget them, so the next class was numbered as the failed one and
    // its instances were built as that class.
    let mut repl = session();
    assert!(
        repl.eval(
            "class A\n    fn hi() -> string\n        return \"A\"\n    end\nend\n\
             throw Error(\"after A\")"
        )
        .is_err()
    );
    repl.eval("class B\n    fn hi() -> string\n        return \"B\"\n    end\nend")
        .unwrap();
    assert_eq!(shown(&mut repl, "B()").as_deref(), Some("B {}"));
    assert_eq!(shown(&mut repl, "B().hi()").as_deref(), Some("\"B\""));
    // The failed turn's name was not kept.
    assert!(repl.eval("A()").is_err());

    // Enums are numbered the same way.
    assert!(
        repl.eval("enum E\n    X\nend\nthrow Error(\"after E\")")
            .is_err()
    );
    repl.eval("enum F\n    Y\nend").unwrap();
    assert_eq!(shown(&mut repl, "F.Y").as_deref(), Some("F.Y"));
}

#[test]
fn many_failing_turns_between_declarations_keep_every_class_itself() {
    let mut repl = session();
    repl.eval("local nothing: integer? = nil").unwrap();
    for i in 0..40 {
        repl.eval(&format!("class Ok{i}\n    n: integer = {i}\nend"))
            .unwrap();
        assert!(
            repl.eval(&format!(
                "class Failed{i}\nend\nlocal v{i}: integer = 1\nthrow Error(\"no\")"
            ))
            .is_err()
        );
        // A turn of expressions alone that fails while running — the
        // kind whose chunk is dropped again — between the two.
        let err = repl.eval("nothing!").unwrap_err();
        assert!(err.to_string().contains("nil"), "{err}");
    }
    for i in 0..40 {
        assert_eq!(
            shown(&mut repl, &format!("Ok{i}()")),
            Some(format!("Ok{i} {{ n = {i} }}"))
        );
        assert!(repl.eval(&format!("v{i}")).is_err());
    }
}

#[test]
fn a_runtime_error_rolls_back_names_but_not_effects() {
    let mut repl = session();
    repl.eval("local t: table<integer> = {}").unwrap();
    // The insert happened before the throw; the new name did not stick.
    let err = repl
        .eval("Table.insert(t, 1)\nlocal later = 2\nthrow Error(\"stop\")")
        .unwrap_err();
    assert!(err.to_string().contains("stop"), "{err}");
    assert_eq!(shown(&mut repl, "#t").as_deref(), Some("1"));
    assert!(repl.eval("later").is_err());
}

#[test]
fn a_nil_check_narrows_an_earlier_turns_variable() {
    let mut repl = session();
    repl.eval("local p: string? = \"a\"").unwrap();
    repl.eval("local out = \"\"\nif p != nil then\n    out = String.upper(p)\nend")
        .unwrap();
    assert_eq!(shown(&mut repl, "out").as_deref(), Some("\"A\""));
    repl.eval("while p != nil do\n    out = out .. String.upper(p)\n    p = nil\nend")
        .unwrap();
    assert_eq!(shown(&mut repl, "out").as_deref(), Some("\"AA\""));
    // Narrowing does not outlive its turn: `p` is `string?` again.
    assert!(repl.eval("String.upper(p)").is_err());
}

#[test]
fn a_call_with_no_return_type_prints_nothing_but_a_typed_nil_does() {
    let mut repl = session();
    repl.eval("fn hi()\n    local x = 1\nend").unwrap();
    assert_eq!(shown(&mut repl, "hi()"), None);
    repl.eval("fn maybe() -> integer?\n    return nil\nend")
        .unwrap();
    assert_eq!(shown(&mut repl, "maybe()").as_deref(), Some("nil"));
    assert_eq!(shown(&mut repl, "nil").as_deref(), Some("nil"));
}

#[test]
fn a_type_alias_and_a_value_share_a_name_across_turns() {
    let mut repl = session();
    repl.eval("type Size = integer").unwrap();
    repl.eval("fn Size(w: integer, h: integer) -> Size\n    return w * h\nend")
        .unwrap();
    assert_eq!(shown(&mut repl, "Size(3, 4)").as_deref(), Some("12"));
    repl.eval("local area: Size = Size(2, 5)").unwrap();
    assert_eq!(shown(&mut repl, "area").as_deref(), Some("10"));
    // An alias alone is still not a value.
    repl.eval("type Only = integer").unwrap();
    assert!(repl.eval("Only").is_err());
}

#[test]
fn a_generic_interface_from_an_earlier_turn_keeps_its_type_parameters() {
    let mut repl = session();
    repl.eval("interface Box<T>\n    fn get() -> T\nend")
        .unwrap();
    repl.eval(
        "class IntBox implements Box<integer>\n    v: integer = 5\n    \
         fn get() -> integer\n        return self.v\n    end\nend",
    )
    .unwrap();
    repl.eval("fn unbox(b: Box<integer>) -> integer\n    return b.get() + 1\nend")
        .unwrap();
    assert_eq!(shown(&mut repl, "unbox(IntBox())").as_deref(), Some("6"));
}

#[test]
fn a_failure_in_an_earlier_turns_function_is_reported_on_its_own() {
    let mut repl = session();
    repl.eval("fn deep(n: integer) -> integer\n    return 1 + deep(n + 1)\nend")
        .unwrap();
    let err = repl.eval("deep(0)").unwrap_err();
    let text = err.reports[0].to_string();
    assert!(text.starts_with("stack overflow"), "{text}");
    assert_eq!(labelled_text(&err.reports[0]), "deep(n + 1)");
    // And the session goes on.
    assert_eq!(shown(&mut repl, "1 + 1").as_deref(), Some("2"));
}

#[test]
fn an_uncaught_throw_in_an_earlier_turns_function_points_into_that_turn() {
    let mut repl = session();
    repl.eval("fn boom() -> integer\n    throw Error(\"kaboom\")\nend")
        .unwrap();
    let err = repl.eval("boom()").unwrap_err();
    assert_eq!(labelled_text(&err.reports[0]), "throw Error(\"kaboom\")");
    // One in the turn itself is drawn against the turn.
    let err = repl.eval("throw Error(\"here\")").unwrap_err();
    assert_eq!(labelled_text(&err.reports[0]), "throw Error(\"here\")");
}

#[test]
fn a_callbacks_failure_from_an_earlier_turn_keeps_its_message() {
    let mut repl = session();
    repl.eval(
        "fn cmp(a: integer, b: integer) -> boolean\n    local x: integer? = nil\n    \
         return x! < b\nend",
    )
    .unwrap();
    repl.eval(
        "local msg = \"\"\ntry\n    Table.sort({2, 1}, cmp)\ncatch e: RuntimeError\n    \
         msg = e.message\nend",
    )
    .unwrap();
    let msg = shown(&mut repl, "msg").unwrap();
    assert!(msg.contains("force-unwrapped a `nil` value"), "{msg}");
    assert!(!msg.contains("<repl:"), "{msg}");
}

#[test]
fn self_super_reaches_a_parent_declared_in_an_earlier_turn() {
    let mut repl = session();
    repl.eval("class A\n    fn describe() -> string\n        return \"A\"\n    end\nend")
        .unwrap();
    repl.eval(
        "class B extends A\n    fn describe() -> string\n        \
         return \"B+\" .. self.super.describe()\n    end\nend",
    )
    .unwrap();
    assert_eq!(
        shown(&mut repl, "B().describe()").as_deref(),
        Some("\"B+A\"")
    );
    repl.eval(
        "class C extends B\n    fn describe() -> string\n        \
         return \"C+\" .. self.super.describe()\n    end\nend",
    )
    .unwrap();
    assert_eq!(
        shown(&mut repl, "C().describe()").as_deref(),
        Some("\"C+B+A\"")
    );
    // A redeclared parent serves the classes declared after it; the
    // ones before keep the parent they were declared against.
    repl.eval("class A\n    fn describe() -> string\n        return \"A2\"\n    end\nend")
        .unwrap();
    repl.eval(
        "class D extends A\n    fn describe() -> string\n        \
         return \"D+\" .. self.super.describe()\n    end\nend",
    )
    .unwrap();
    assert_eq!(
        shown(&mut repl, "D().describe()").as_deref(),
        Some("\"D+A2\"")
    );
    assert_eq!(
        shown(&mut repl, "B().describe()").as_deref(),
        Some("\"B+A\"")
    );
    // And a call `self.super` cannot make is refused in its turn alone.
    assert!(
        repl.eval(
            "class E extends A\n    fn other() -> string\n        \
             return self.super.missing()\n    end\nend"
        )
        .is_err()
    );
    assert_eq!(shown(&mut repl, "1 + 1").as_deref(), Some("2"));
}
