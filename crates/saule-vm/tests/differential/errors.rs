//! `try`/`catch`/`throw` (§12).

use crate::harness::*;

// ── try / catch / throw ───────────────────────────────────────────────────

#[test]
fn a_caught_throw_matches() {
    must_agree(
        "local r: string = \"none\"\n\
         try\n  throw Error(\"boom\")\ncatch e: Error\n  r = e.message\nend\nr",
    );
}

#[test]
fn a_try_that_does_not_throw_runs_no_handler() {
    // The happy path emits no instructions for the `try` at all.
    must_agree(
        "local r: integer = 0\n\
         try\n  r = 1\ncatch e: Error\n  r = 2\nend\nr",
    );
}

#[test]
fn a_throw_from_a_called_function_unwinds_to_the_caller() {
    must_agree(
        "fn boom() -> nil\n  throw Error(\"deep\")\nend\n\
         local r: string = \"none\"\n\
         try\n  boom()\ncatch e: Error\n  r = e.message\nend\nr",
    );
}

#[test]
fn an_uncaught_throw_reports_the_same_way() {
    must_agree("throw Error(\"escaped\")");
    must_agree("fn f() -> nil\n  throw Error(\"from f\")\nend\nf()");
}

#[test]
fn a_catch_of_the_wrong_type_does_not_catch() {
    must_agree(
        "class Missing extends Error\nend\n\
         class Denied extends Error\nend\n\
         local r: integer = 0\n\
         try\n  throw Denied(\"no\")\ncatch e: Missing\n  r = 1\nend\nr",
    );
}

#[test]
fn nested_try_catches_at_the_inner_handler() {
    must_agree(
        "local r: string = \"none\"\n\
         try\n\
         \x20 try\n    throw Error(\"inner\")\n  catch e: Error\n    r = \"caught \" .. e.message\n  end\n\
         catch e2: Error\n  r = \"outer\"\nend\nr",
    );
}

#[test]
fn a_loop_inside_a_try_still_works() {
    must_agree(
        "local s: integer = 0\n\
         try\n  for i = 1, 5 do s = s + i end\ncatch e: Error\n  s = -1\nend\ns",
    );
}

#[test]
fn a_clause_for_a_class_takes_its_subclasses_and_no_others() {
    // What a `catch` asks is whether the error is an instance of its class,
    // walking up from the error's own: a parent's clause takes a child, a
    // sibling's does not, and `Error`'s takes them all.
    must_agree(
        "class Refused extends Error\nend\n\
         class Frozen extends Refused\nend\n\
         class Missing extends Error\nend\n\
         fn sort(which: integer) -> string\n\
         \x20 try\n\
         \x20   if which == 1 then throw Frozen(\"f\") end\n\
         \x20   if which == 2 then throw Refused(\"r\") end\n\
         \x20   if which == 3 then throw Missing(\"m\") end\n\
         \x20   if which == 4 then throw Error(\"e\") end\n\
         \x20   return \"none\"\n\
         \x20 catch e: Missing\n    return \"missing \" .. e.message\n\
         \x20 catch e: Refused\n    return \"refused \" .. e.message\n\
         \x20 catch e: Error\n    return \"error \" .. e.message\n\
         \x20 end\n\
         end\n\
         sort(0) .. \",\" .. sort(1) .. \",\" .. sort(2) .. \",\" .. sort(3) .. \",\" .. sort(4)",
    );
}

#[test]
fn an_any_that_is_not_an_error_fails_where_it_is_thrown() {
    // The checker cannot place an `any`, so `THROW` asks the value. One
    // that is an `Error` goes on to its `catch`; one that is not is a
    // failure of the `throw` itself, which a `RuntimeError` clause takes.
    must_agree(
        "fn raise(v: any)\n  throw v\nend\n\
         local out: string = \"\"\n\
         try\n  raise(Error(\"real\"))\ncatch e: Error\n  out = e.message\nend\n\
         try\n  raise(\"text\")\ncatch e: RuntimeError\n  out = out .. \"|\" .. e.message\nend\n\
         out",
    );
    must_agree("fn raise(v: any)\n  throw v\nend\nraise(42)");
}
