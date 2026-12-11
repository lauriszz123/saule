//! What completion offers, through the real server, at the places people
//! actually ask: after a dot on each kind of receiver, at the start of a
//! statement, in the middle of a name, and in the places it should offer
//! nothing at all.
//!
//! Each case is the navigation program with a line typed into it, `@` where
//! the cursor is. The program around it is otherwise whole, so what is in
//! scope is exactly what a person would expect there.

use super::navigation::{MAIN as NAV_MAIN, SHAPES as NAV_SHAPES, lsp_position};
use super::*;

/// `NAV_MAIN` with `line` typed after the line that is exactly `after`.
fn typed_after(after: &str, line: &str) -> String {
    let mut out = String::new();
    let mut done = false;
    for l in NAV_MAIN.lines() {
        out.push_str(l);
        out.push('\n');
        if !done && l == after {
            out.push_str(line);
            out.push('\n');
            done = true;
        }
    }
    assert!(done, "no line {after:?}");
    out
}

struct Session {
    project: Project,
    server: Server,
}

impl Session {
    fn new() -> Session {
        let project = Project::new(&[("shapes.sau", NAV_SHAPES), ("main.sau", NAV_MAIN)]);
        let mut server = Server::start(Some(&project.0));
        server.open(&project.path("main.sau"));
        Session { project, server }
    }

    /// The labels offered at the `@` in `marked`, once it is main.sau's text.
    fn labels(&mut self, marked: &str) -> Vec<String> {
        let at = marked.find('@').expect("a cursor");
        let text = marked.replacen('@', "", 1);
        let main = self.project.path("main.sau");
        self.server.change(&main, &text);
        let (line, character) = lsp_position(&text, at);
        let result = self.server.request(
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri(&main)},
                "position": {"line": line, "character": character},
            }),
        );
        let items = match &result {
            Value::Array(a) => a.clone(),
            Value::Object(_) => result["items"].as_array().cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        items
            .iter()
            .map(|i| i["label"].as_str().unwrap().to_string())
            .collect()
    }
}

fn has_all(labels: &[String], want: &[&str]) -> Vec<String> {
    want.iter()
        .filter(|w| !labels.iter().any(|l| l == *w))
        .map(|w| format!("missing {w}"))
        .collect()
}

fn has_none(labels: &[String], unwanted: &[&str]) -> Vec<String> {
    unwanted
        .iter()
        .filter(|w| labels.iter().any(|l| l == *w))
        .map(|w| format!("offered {w}"))
        .collect()
}

#[test]
fn members_after_a_dot_follow_what_is_before_it() {
    let mut s = Session::new();
    let mut wrong = Vec::new();
    let mut check = |what: &str, labels: Vec<String>, want: &[&str], unwanted: &[&str]| {
        let mut w = has_all(&labels, want);
        w.extend(has_none(&labels, unwanted));
        if !w.is_empty() {
            wrong.push(format!("{what}: {} — offered {labels:?}", w.join(", ")));
        }
    };

    let at_measure_end = |line: &str| typed_after("  println(word)", line);
    check(
        "a typed parameter",
        s.labels(&at_measure_end("  b.@")),
        &["side", "label", "grow", "name"],
        &["scale", "LIMIT", "measure"],
    );
    check(
        "a call's result",
        s.labels(&at_measure_end("  b.grow(1).@")),
        &["side", "label", "grow"],
        &["scale"],
    );
    check(
        "an enum",
        s.labels(&at_measure_end("  local q = Kind.@")),
        &["Small", "Big"],
        &["side", "scale"],
    );
    check(
        "a class's statics",
        s.labels(&at_measure_end("  Box.@")),
        &["count"],
        &["scale"],
    );
    check(
        "a module namespace",
        s.labels(&at_measure_end("  shapes.@")),
        &["Shape", "area", "UNIT"],
        &["scale", "Box"],
    );
    check(
        "self in a method",
        s.labels(&typed_after("  fn grow(by: integer) -> Box", "    self.@")),
        &["side", "label", "grow", "name"],
        &["by", "LIMIT"],
    );
    check(
        "a module variable inside a function",
        s.labels(&at_measure_end("  box.@")),
        &["side", "grow"],
        &["scale"],
    );
    check(
        "a half-typed member",
        s.labels(&at_measure_end("  b.gr@")),
        &["grow"],
        &[],
    );
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn a_bare_name_is_offered_where_it_is_in_scope_and_not_elsewhere() {
    let mut s = Session::new();
    let mut wrong = Vec::new();
    let mut check = |what: &str, labels: Vec<String>, want: &[&str], unwanted: &[&str]| {
        let mut w = has_all(&labels, want);
        w.extend(has_none(&labels, unwanted));
        if !w.is_empty() {
            wrong.push(format!("{what}: {}", w.join(", ")));
        }
    };

    check(
        "a statement in a function",
        s.labels(&typed_after("  println(word)", "  @")),
        &[
            "scale", "f", "word", "b", "k", "LIMIT", "total", "measure", "Box", "Kind", "Shape",
            "area", "U", "shapes",
        ],
        // A lambda's parameter, a loop variable and a caught error end with
        // their blocks.
        &["x", "i", "e", "by", "side"],
    );
    check(
        "inside a lambda",
        s.labels(&typed_after("    return x * scale", "    @")),
        &["x", "scale", "LIMIT"],
        &["word", "i"],
    );
    check(
        "inside a loop",
        s.labels(&typed_after("    total += f(i)", "    @")),
        &["i", "f", "total"],
        &["word", "x"],
    );
    check(
        "a method of the class",
        s.labels(&typed_after("  fn grow(by: integer) -> Box", "    @")),
        &["by", "count", "LIMIT", "Box"],
        &["scale", "b", "k", "word"],
    );
    check(
        "a half-typed name",
        s.labels(&typed_after("  println(word)", "  sca@")),
        &["scale"],
        &[],
    );
    check(
        "at the top level",
        s.labels(&format!("{NAV_MAIN}@")),
        &["box", "LIMIT", "total", "measure", "Box"],
        &["scale", "b", "word", "by"],
    );
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn nothing_is_offered_inside_a_string_or_a_comment() {
    let mut s = Session::new();
    for (what, line) in [
        ("a string", "  println(\"b.@\")"),
        ("a string's start", "  println(\"@\")"),
        ("a comment", "  -- b.@"),
        ("a comment's words", "  -- see sca@"),
    ] {
        let labels = s.labels(&typed_after("  println(word)", line));
        assert!(labels.is_empty(), "{what}: offered {labels:?}");
    }
}
