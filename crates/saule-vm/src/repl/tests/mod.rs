//! A session's behaviour across turns. `turns.rs` has the turns that fail
//! or fail later, and earlier turns' declarations reached from later ones;
//! `ctrl_c.rs` has stopping a turn from outside.

use miette::Report;

use super::*;

mod consts;
mod ctrl_c;
mod turns;

fn session() -> ReplSession {
    ReplSession::new(std::env::temp_dir()).expect("init repl session")
}

/// What the REPL would print for `src`: `None` for nothing, the error's
/// text when it fails.
fn shown(repl: &mut ReplSession, src: &str) -> Option<String> {
    match repl.eval(src) {
        Ok(out) => out.value.as_ref().map(format_value),
        Err(e) => Some(format!("error: {e}")),
    }
}

/// The source text a report's first label points at, read the way a
/// renderer reads it.
fn labelled_text(report: &Report) -> String {
    let source = report.source_code().expect("the report has a source");
    let label = report.labels().and_then(|mut l| l.next()).expect("a label");
    let span = source
        .read_span(label.inner(), 0, 0)
        .expect("the label is inside its source");
    String::from_utf8_lossy(span.data()).into_owned()
}

#[test]
fn basic_expressions_and_locals() {
    let mut repl = session();

    let r = repl.eval("1 + 2 * 3").unwrap();
    assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("7"));
    assert_eq!(r.ty.as_deref(), Some("integer"));

    let r = repl.eval("local x = 10").unwrap();
    assert!(r.value.is_none());

    let r = repl.eval("x * 4").unwrap();
    assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("40"));

    let r = repl.eval("x = x + 5").unwrap();
    assert!(r.value.is_none());

    let r = repl.eval("x").unwrap();
    assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("15"));
}

#[test]
fn live_mutation_and_closures_across_turns() {
    let mut repl = session();

    repl.eval("local count = 0").unwrap();
    repl.eval("fn inc() -> integer\n count += 1\n return count\nend")
        .unwrap();

    assert_eq!(
        repl.eval("inc()").unwrap().value.as_ref().map(format_value),
        Some("1".into())
    );
    assert_eq!(
        repl.eval("inc()").unwrap().value.as_ref().map(format_value),
        Some("2".into())
    );
    assert_eq!(
        repl.eval("count").unwrap().value.as_ref().map(format_value),
        Some("2".into())
    );

    repl.eval("count = 100").unwrap();
    assert_eq!(
        repl.eval("inc()").unwrap().value.as_ref().map(format_value),
        Some("101".into())
    );
}

#[test]
fn shadowing_and_redeclaration_preserve_old_closures() {
    let mut repl = session();

    repl.eval("local x = 10").unwrap();
    repl.eval("fn getOld() -> integer\n return x\nend").unwrap();
    // Redeclare using old value.
    repl.eval("local x = x + 5").unwrap();
    assert_eq!(
        repl.eval("x").unwrap().value.as_ref().map(format_value),
        Some("15".into())
    );
    assert_eq!(
        repl.eval("getOld()")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("10".into())
    );

    // Redeclare with a different type — old closure stays sound.
    repl.eval("local x = \"hello\"").unwrap();
    assert_eq!(
        repl.eval("x").unwrap().value.as_ref().map(format_value),
        Some("\"hello\"".into())
    );
    assert_eq!(
        repl.eval("getOld()")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("10".into())
    );
}

#[test]
fn classes_inheritance_statics_and_tostring() {
    let mut repl = session();

    repl.eval(
        "class Point implements OpToString
            x: integer
            y: integer
            static created: integer = 0
            fn init(x: integer, y: integer)
                self.x = x
                self.y = y
                Point.created += 1
            end
            fn toString() -> string
                return \"(\" .. tostring(self.x) .. \", \" .. tostring(self.y) .. \")\"
            end
        end",
    )
    .unwrap();

    repl.eval("local p = Point(3, 4)").unwrap();
    assert_eq!(
        repl.eval("p").unwrap().value.as_ref().map(format_value),
        Some("(3, 4)".into())
    );
    assert_eq!(
        repl.eval("Point.created")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("1".into())
    );

    // Subclass declared in a later turn extends the class from an earlier turn.
    repl.eval(
        "class Point3D extends Point
            z: integer
            fn init(x: integer, y: integer, z: integer)
                self.super(x, y)
                self.z = z
            end
            fn sum() -> integer
                return self.x + self.y + self.z
            end
        end",
    )
    .unwrap();

    repl.eval("local p3 = Point3D(1, 2, 3)").unwrap();
    assert_eq!(
        repl.eval("p3.sum()")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("6".into())
    );
    assert_eq!(
        repl.eval("Point.created")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("2".into())
    );
}

#[test]
fn enums_match_and_type_aliases_across_turns() {
    let mut repl = session();

    repl.eval(
        "enum Shape
            Circle(r: integer)
            Square(s: integer)
        end",
    )
    .unwrap();

    repl.eval("type Shapes = table<Shape>").unwrap();
    repl.eval("local s = Shape.Circle(5)").unwrap();
    assert_eq!(
        repl.eval("s").unwrap().value.as_ref().map(format_value),
        Some("Shape.Circle(5)".into())
    );

    let r = repl
        .eval(
            "match s
                case Shape.Circle(r) then r * 2
                case Shape.Square(side) then side * 4
            end",
        )
        .unwrap();
    assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("10"));
}

#[test]
fn named_and_default_args_across_turns() {
    let mut repl = session();

    repl.eval(
        "fn greet(name: string, greeting: string = \"hi\") -> string
            return greeting .. \", \" .. name
        end",
    )
    .unwrap();

    assert_eq!(
        repl.eval("greet(\"Saule\")")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("\"hi, Saule\"".into())
    );
    assert_eq!(
        repl.eval("greet(greeting: \"yo\", name: \"world\")")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("\"yo, world\"".into())
    );
}

#[test]
fn errors_do_not_corrupt_session() {
    let mut repl = session();
    repl.eval("local x = 42").unwrap();

    // Syntax error
    assert!(repl.eval("local =").is_err());
    // Semantic error
    assert!(repl.eval("nonexistent + 1").is_err());
    // Type error
    assert!(repl.eval("x = \"nope\"").is_err());
    // Runtime error (division by zero / explicit error)
    assert!(repl.eval("local bad: integer = error(\"boom\")").is_err());

    // `x` is untouched and `bad` was NOT leaked into scope.
    assert_eq!(
        repl.eval("x").unwrap().value.as_ref().map(format_value),
        Some("42".into())
    );
    assert!(repl.eval("bad").is_err());
}

#[test]
fn void_call_suppresses_nil_but_bare_nil_prints() {
    let mut repl = session();

    let (cap, out) = saule_runtime::output::capture(|| repl.eval("println(\"hello\")"));
    assert_eq!(cap.text(), "hello\n");
    assert!(out.unwrap().value.is_none());

    let r = repl.eval("nil").unwrap();
    assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("nil"));

    repl.eval("local maybe: integer? = nil").unwrap();
    let r = repl.eval("maybe").unwrap();
    assert_eq!(r.value.as_ref().map(format_value).as_deref(), Some("nil"));
}

#[test]
fn type_of_and_env_and_reset() {
    let mut repl = session();
    repl.eval("local n = 10").unwrap();
    repl.eval("fn dbl(x: integer) -> integer return x * 2 end")
        .unwrap();

    assert_eq!(repl.type_of("n + 5").unwrap(), "integer");
    assert_eq!(repl.type_of("dbl").unwrap(), "fn(integer) -> integer");

    let env = repl.env_entries();
    assert!(env.iter().any(|e| e.name == "n" && e.kind == EnvKind::Var));
    assert!(
        env.iter()
            .any(|e| e.name == "dbl" && e.kind == EnvKind::Function)
    );

    repl.reset().unwrap();
    assert!(repl.env_entries().is_empty());
    assert!(repl.eval("n").is_err());
}

#[test]
fn table_and_cycle_formatting() {
    let mut repl = session();
    let r = repl.eval("{1, 2, 3}").unwrap();
    assert_eq!(
        r.value.as_ref().map(format_value).as_deref(),
        Some("{ 1, 2, 3 }")
    );

    repl.eval("local t: table<any, any> = { a: 1 }").unwrap();
    repl.eval("t[\"self\"] = t").unwrap();
    let r = repl.eval("t").unwrap();
    assert_eq!(
        r.value.as_ref().map(format_value).as_deref(),
        Some("{ a: 1, self: {...} }")
    );
}

#[test]
fn multiline_completeness_detection() {
    assert!(!is_incomplete(""));
    assert!(!is_incomplete("1 + 2"));
    assert!(!is_incomplete("local f = fn(x) => x + 1"));
    assert!(!is_incomplete("local x = 10"));

    assert!(is_incomplete("fn foo(x: integer) -> integer"));
    assert!(is_incomplete("if true then"));
    assert!(is_incomplete("local t = {1, 2,"));
    assert!(is_incomplete("local x = (1 +"));
    assert!(is_incomplete("repeat"));
    assert!(is_incomplete("--[[ comment"));
    assert!(is_incomplete("local s = \"multiline"));

    // Real syntax error is complete (should error immediately, not wait).
    assert!(!is_incomplete("local = 1"));
    assert!(!is_incomplete("1 + * 2"));
}

#[test]
fn imports_from_local_module_work_across_turns() {
    let tmp = std::env::temp_dir().join(format!("saule_repl_import_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(
        tmp.join("math_helper.sau"),
        "export calls: integer = 0\n\
         export fn triple(n: integer) -> integer\n\
             calls += 1\n\
             return n * 3\n\
         end\n\
         export class Box\n\
             v: integer\n\
             fn init(v: integer)\n\
                 self.v = v\n\
             end\n\
         end\n",
    )
    .unwrap();

    let mut repl = ReplSession::new(tmp.clone()).unwrap();
    repl.eval("from \"math_helper\" import triple, Box")
        .unwrap();
    assert_eq!(
        repl.eval("triple(7)")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("21".into())
    );
    repl.eval("local b = Box(9)").unwrap();
    assert_eq!(
        repl.eval("b.v").unwrap().value.as_ref().map(format_value),
        Some("9".into())
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn many_expression_turns_pop_ephemeral_chunks() {
    let mut repl = session();
    repl.eval("local base = 10").unwrap();
    let initial_chunks = repl.vm.chunk_count();
    for i in 0..300 {
        let r = repl.eval(&format!("base + {i}")).unwrap();
        assert_eq!(
            r.value.as_ref().map(format_value).as_deref(),
            Some(format!("{}", 10 + i).as_str())
        );
    }
    assert_eq!(
        repl.vm.chunk_count(),
        initial_chunks,
        "pure expression turns should pop ephemeral chunks"
    );
}

#[test]
fn coroutines_persist_across_turns() {
    let mut repl = session();
    repl.eval(
        "local co: Coroutine<integer> = Coroutine.create(fn(y)
            y.yield(10)
            y.yield(20)
            y.yield(30)
        end)",
    )
    .unwrap();
    assert_eq!(
        repl.eval("co.resume()")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("10".into())
    );
    assert_eq!(
        repl.eval("co.resume()")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("20".into())
    );
    assert_eq!(
        repl.eval("co.resume()")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("30".into())
    );
}

#[test]
fn load_file_populates_session() {
    let tmp = std::env::temp_dir().join(format!("saule_repl_load_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let script = tmp.join("seed.sau");
    std::fs::write(
        &script,
        "local answer = 42
fn plus(n: integer) -> integer
    return answer + n
end
",
    )
    .unwrap();

    let mut repl = ReplSession::new(tmp.clone()).unwrap();
    repl.load_file(&script).unwrap();
    assert_eq!(
        repl.eval("plus(8)")
            .unwrap()
            .value
            .as_ref()
            .map(format_value),
        Some("50".into())
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
