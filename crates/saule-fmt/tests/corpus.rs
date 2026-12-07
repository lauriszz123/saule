//! Round-trip the workspace `tests/*.sau` corpus through the formatter
//! and verify (a) it stays parseable and (b) re-formatting is idempotent.
//!
//! This is the strongest cheap check we can run: every shape used in any
//! integration test must survive a `format → parse → format` cycle
//! unchanged.

use std::{fs, path::PathBuf};

use saule_fmt::{Comment, CommentKind};
use saule_lexer::Token;

fn workspace_root() -> PathBuf {
    // CARGO_MANIFEST_DIR for this crate is `<root>/crates/saule-fmt`.
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crate is two levels below the workspace root")
        .to_path_buf()
}

fn format_str(src: &str) -> Result<String, String> {
    let tokens = saule_lexer::Lexer::new(src)
        .tokenize()
        .map_err(|e| format!("{e:?}"))?;
    let module = saule_parser::parse(tokens).map_err(|e| format!("{e:?}"))?;
    Ok(saule_fmt::format_module(&module))
}

/// Format using the lossless lexer path, threading comments through.
fn format_with_comments(src: &str) -> Result<String, String> {
    let raw = saule_lexer::Lexer::new(src)
        .tokenize_with_trivia()
        .map_err(|e| format!("{e:?}"))?;
    let mut comments: Vec<Comment> = Vec::new();
    let mut tokens = Vec::with_capacity(raw.len());
    for tok in raw {
        match tok.value {
            Token::LineComment(text) => comments.push(Comment {
                span: tok.span,
                kind: CommentKind::Line,
                text,
            }),
            Token::BlockComment(text) => comments.push(Comment {
                span: tok.span,
                kind: CommentKind::Block,
                text,
            }),
            other => tokens.push(saule_ast::Spanned {
                value: other,
                span: tok.span,
                id: saule_ast::NodeId::NONE,
            }),
        }
    }
    let module = saule_parser::parse(tokens).map_err(|e| format!("{e:?}"))?;
    Ok(saule_fmt::format_module_with_comments(
        &module, src, &comments,
    ))
}

#[test]
fn corpus_round_trips_and_is_idempotent() {
    let dir = workspace_root().join("tests");
    let entries = match fs::read_dir(&dir) {
        Ok(it) => it,
        Err(err) => panic!("could not read {}: {err}", dir.display()),
    };

    let mut failures: Vec<String> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("sau") {
            continue;
        }
        // `pipe_then.sau` exercises an aspirational `then`-pipe syntax that
        // the current parser doesn't accept, so it can't round-trip.
        if path.file_name().and_then(|s| s.to_str()) == Some("pipe_then.sau") {
            continue;
        }
        let src = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(err) => {
                failures.push(format!("{}: read failed: {err}", path.display()));
                continue;
            }
        };
        let once = match format_str(&src) {
            Ok(s) => s,
            Err(e) => {
                failures.push(format!("{}: first format failed: {e}", path.display()));
                continue;
            }
        };
        let twice = match format_str(&once) {
            Ok(s) => s,
            Err(e) => {
                failures.push(format!(
                    "{}: second format failed (formatter output isn't parseable): {e}",
                    path.display()
                ));
                continue;
            }
        };
        if once != twice {
            failures.push(format!(
                "{}: formatter is not idempotent\n--- first pass ---\n{once}--- second pass ---\n{twice}",
                path.display()
            ));
            continue;
        }

        // Second axis: the comment-preserving path must also be
        // idempotent. We don't compare against the comment-stripped
        // output (it differs by design when the file has comments) — we
        // just require that two passes through the lossless formatter
        // converge.
        let lossless_once = match format_with_comments(&src) {
            Ok(s) => s,
            Err(e) => {
                failures.push(format!(
                    "{}: lossless first format failed: {e}",
                    path.display()
                ));
                continue;
            }
        };
        let lossless_twice = match format_with_comments(&lossless_once) {
            Ok(s) => s,
            Err(e) => {
                failures.push(format!(
                    "{}: lossless second format failed: {e}",
                    path.display()
                ));
                continue;
            }
        };
        if lossless_once != lossless_twice {
            failures.push(format!(
                "{}: lossless formatter is not idempotent\n--- first ---\n{lossless_once}--- second ---\n{lossless_twice}",
                path.display()
            ));
        }
    }

    if !failures.is_empty() {
        panic!(
            "{} formatter failure(s):\n\n{}",
            failures.len(),
            failures.join("\n\n")
        );
    }
}

#[test]
fn lossless_preserves_comment_text() {
    let src = "\
-- leading comment
fn main()
  -- inside
  local x = 1  -- trailing
  --[[ block
  spanning lines ]]
  return x
end
";
    let out = format_with_comments(src).expect("format");
    for needle in [
        "-- leading comment",
        "-- inside",
        "-- trailing",
        "--[[ block",
        "spanning lines ]]",
    ] {
        assert!(
            out.contains(needle),
            "expected comment fragment {needle:?} in output:\n{out}"
        );
    }
    // And idempotent.
    let twice = format_with_comments(&out).expect("re-format");
    assert_eq!(
        out, twice,
        "lossless re-format diverged:\n{out}\n---\n{twice}"
    );
}

// ── Layout regressions ──────────────────────────────────────────────────────
//
// Each of these pins a behaviour that was wrong (or absent) and is easy to
// regress, since the corpus test above only covers shapes that happen to
// appear in the integration tests.

/// A comment directly above a statement captions it and stays attached; a
/// comment the author separated with a blank line is a section header and
/// keeps its gap. The formatter used to swallow the gap unconditionally.
#[test]
fn blank_line_after_a_comment_follows_the_source() {
    let src = "\
class Main
  static fn main()
    -- section header

    local a: integer = 1
    -- attached caption
    local b: integer = 2
  end
end
";
    let out = format_with_comments(src).expect("format");
    assert!(
        out.contains("-- section header\n\n"),
        "section header lost its blank line:\n{out}"
    );
    assert!(
        out.contains("-- attached caption\n    local b"),
        "attached comment should not gain a blank line:\n{out}"
    );
}

/// A file-header comment is separated from the first declaration. This is the
/// `i == 0` path, which the blank-line logic used to skip entirely.
#[test]
fn file_header_comment_keeps_its_gap() {
    let src = "-- File header.\n\nclass Main\n  static fn main()\n    println(1)\n  end\nend\n";
    let out = format_with_comments(src).expect("format");
    assert!(
        out.starts_with("-- File header.\n\nclass Main"),
        "header comment was glued to the declaration:\n{out}"
    );
}

/// The same rule inside a class body. Members are walked by their own loop,
/// separate from `module` and `block`, so this is a distinct code path.
#[test]
fn blank_line_after_a_comment_applies_to_class_members_too() {
    let src = "\
class Hud
  -- Section header.

  static fn a()
    println(1)
  end

  -- Attached caption.
  static fn b()
    println(2)
  end
end
";
    let out = format_with_comments(src).expect("format");
    assert!(
        out.contains("-- Section header.\n\n"),
        "member section header lost its blank line:\n{out}"
    );
    assert!(
        out.contains("-- Attached caption.\n  static fn b()"),
        "attached member comment should not gain a blank line:\n{out}"
    );
}

/// Over-long argument lists break one-per-line instead of running off the
/// right edge.
#[test]
fn long_call_arguments_wrap() {
    let src = "class Main\n  static fn main()\n    println(111111111, 222222222, 333333333, 444444444, 555555555, 666666666, 777777777, 888888888, 999999999)\n  end\nend\n";
    assert!(
        src.lines().any(|l| l.len() > 100),
        "test input must actually exceed the width target"
    );
    let out = format_str(src).expect("format");
    assert!(out.contains("println(\n"), "call did not wrap:\n{out}");
    for line in out.lines() {
        assert!(line.len() <= 100, "line still over width: {line:?}");
    }
}

/// A match arm whose body doesn't fit on the `case` line moves the body to a
/// line of its own, instead of breaking the body's arguments under the
/// pattern; a short arm stays on one line. Both forms round-trip, in a
/// statement `match` and in a `match` expression.
#[test]
fn long_match_arm_bodies_move_to_their_own_line() {
    let src = "match k\n  case Kind.KeyPressed then Compositor.sendKey(focusedWindow, key, true, shift, ctrl, alt, extra, more)\n  case _ then nil\nend\n";
    assert!(
        src.lines().any(|l| l.len() > 100),
        "test input must actually exceed the width target"
    );
    let out = format_str(src).expect("format");
    assert!(
        out.contains(
            "case Kind.KeyPressed then\n    Compositor.sendKey(focusedWindow, key, true, shift, ctrl, alt, extra, more)\n"
        ),
        "the body did not move to its own line:\n{out}"
    );
    assert!(out.contains("case _ then nil"), "a short arm moved:\n{out}");
    assert_eq!(format_str(&out).expect("reformat"), out, "not idempotent");

    let src = "local s = match k\n  case 1 then \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\" .. \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n  case _ then \"c\"\nend\n";
    let out = format_str(src).expect("format");
    assert!(
        out.contains("case 1 then\n"),
        "the body did not move:\n{out}"
    );
    assert_eq!(format_str(&out).expect("reformat"), out, "not idempotent");
}

/// Over-long signatures break the same way.
#[test]
fn long_parameter_lists_wrap() {
    let src = "class Main\n  static fn wide(alpha: integer, bravo: integer, charlie: integer, delta: integer, echo: integer, foxtrot: integer) -> integer\n    return alpha\n  end\nend\n";
    let out = format_str(src).expect("format");
    assert!(out.contains("wide(\n"), "params did not wrap:\n{out}");
    assert!(
        out.contains(") -> integer"),
        "return type misplaced:\n{out}"
    );
}

/// Wrapped lists must not emit a trailing comma: unlike table literals, the
/// parser demands an argument/parameter after every comma, so a trailing one
/// makes the formatter's own output unparseable.
#[test]
fn wrapped_lists_reparse() {
    let cases = [
        "class Main\n  static fn main()\n    println(111111111, 222222222, 333333333, 444444444, 555555555, 666666666, 777777777, 888888888, 999999999)\n  end\nend\n",
        "class Main\n  static fn wide(alpha: integer, bravo: integer, charlie: integer, delta: integer, echo: integer, foxtrot: integer) -> integer\n    return alpha\n  end\nend\n",
    ];
    for src in cases {
        let once = format_str(src).expect("format");
        let twice = format_str(&once)
            .unwrap_or_else(|e| panic!("wrapped output did not re-parse: {e}\n{once}"));
        assert_eq!(once, twice, "wrapped layout is not idempotent:\n{once}");
    }
}

/// Short calls are left alone — wrapping only kicks in past the width target.
#[test]
fn short_calls_stay_inline() {
    let src = "class Main\n  static fn main()\n    println(1, 2, 3)\n  end\nend\n";
    let out = format_str(src).expect("format");
    assert!(
        out.contains("println(1, 2, 3)"),
        "short call was wrapped:\n{out}"
    );
}

/// Float literals keep the spelling the author chose. The AST only carries the
/// parsed `f64`, so the formatter used to rewrite `0f`, `.5` and `1.50` to the
/// canonical `0.0` / `0.5` / `1.5`.
#[test]
fn float_literals_keep_their_source_spelling() {
    let src = "\
class Main
  static fn main()
    local a = 0f
    local b = .5
    local c = 1.50
    local d = -.25
    local e = 2F
    println(match a case 0f then 1 case -1.0 then 2 case _ then 3 end)
  end
end
";
    let out = format_with_comments(src).expect("format");
    for needle in [
        "= 0f",
        "= .5",
        "= 1.50",
        "= -.25",
        "= 2F",
        "case 0f",
        "case -1.0",
    ] {
        assert!(
            out.contains(needle),
            "literal {needle:?} was rewritten:\n{out}"
        );
    }
    let twice = format_with_comments(&out).expect("re-format");
    assert_eq!(out, twice, "verbatim literals are not idempotent:\n{out}");
}

/// Exponent literals keep their spelling too, which matters more here than
/// anywhere else: `1e9` reprinted as its expansion is ten digits where the
/// author wrote three, and `6.022e23` is unreadable written out.
#[test]
fn exponent_literals_keep_their_source_spelling() {
    let src = "\
class Main
  static fn main()
    local a = 1e9
    local b = 1.5e3
    local c = 2e-7
    local d = 6.022E+23
    local e = .5e2
    local f = 1e3f
    println(match a case 1e9 then 1 case _ then 2 end)
  end
end
";
    let out = format_with_comments(src).expect("format");
    for needle in [
        "= 1e9",
        "= 1.5e3",
        "= 2e-7",
        "= 6.022E+23",
        "= .5e2",
        "= 1e3f",
        "case 1e9",
    ] {
        assert!(
            out.contains(needle),
            "literal {needle:?} was rewritten:\n{out}"
        );
    }
    let twice = format_with_comments(&out).expect("re-format");
    assert_eq!(out, twice, "verbatim literals are not idempotent:\n{out}");
}

/// Without the original source there are no spans to quote, so literals fall
/// back to the canonical rendering — and that rendering must still be a float.
#[test]
fn float_literals_without_source_stay_floats() {
    let src = "class Main\n  static fn main()\n    local a = 0f\n    local b = .5\n  end\nend\n";
    let out = format_str(src).expect("format");
    assert!(out.contains("= 0.0"), "want canonical float:\n{out}");
    assert!(out.contains("= 0.5"), "want canonical float:\n{out}");
}

/// The indent width is configurable, and the width-based layout decisions
/// account for it rather than assuming two spaces.
#[test]
fn indent_width_is_configurable() {
    use saule_fmt::FmtOptions;

    let src = "class Main\n  static fn main()\n    println(1)\n  end\nend\n";
    let tokens = saule_lexer::Lexer::new(src).tokenize().expect("lex");
    let module = saule_parser::parse(tokens).expect("parse");

    let four = saule_fmt::format_module_with_options(
        &module,
        src,
        &[],
        FmtOptions {
            indent_width: 4,
            ..FmtOptions::default()
        },
    );
    assert!(
        four.contains("\n    static fn main()"),
        "want 4 spaces:\n{four}"
    );

    let tabs = saule_fmt::format_module_with_options(
        &module,
        src,
        &[],
        FmtOptions {
            use_tabs: true,
            ..FmtOptions::default()
        },
    );
    assert!(tabs.contains("\n\tstatic fn main()"), "want tabs:\n{tabs}");
}

/// A non-default indent must survive the same round trip as the canonical
/// one: a tab-indented project reformatted by `saule fmt --tabs` (or by a
/// `saule.config` that declares tabs) has to stay parseable and converge.
#[test]
fn corpus_round_trips_under_a_configured_indent() {
    use saule_fmt::{ConfigIndent, FmtOptions};

    let styles = [
        ("indent_style: \"tab\"\n", "\t"),
        ("indent_width: 4\n", "    "),
    ];
    let mut failures: Vec<String> = Vec::new();

    for (config, unit) in styles {
        let options = ConfigIndent::parse(config).apply_to(FmtOptions::default());
        for path in corpus_files() {
            let Ok(src) = fs::read_to_string(&path) else {
                continue;
            };
            let once = match format_with_options(&src, options) {
                Ok(s) => s,
                Err(e) => {
                    failures.push(format!(
                        "{} [{config:?}]: format failed: {e}",
                        path.display()
                    ));
                    continue;
                }
            };
            match format_with_options(&once, options) {
                Ok(twice) if twice == once => {}
                Ok(twice) => failures.push(format!(
                    "{} [{config:?}]: not idempotent\n--- first ---\n{once}--- second ---\n{twice}",
                    path.display()
                )),
                Err(e) => failures.push(format!(
                    "{} [{config:?}]: re-format failed (output isn't parseable): {e}",
                    path.display()
                )),
            }
            // Nothing may leak the canonical two spaces into a file that
            // asked for something else.
            if let Some(bad) = once
                .lines()
                .find(|l| l.starts_with(' ') || l.starts_with('\t'))
                .filter(|l| !l.starts_with(unit))
            {
                failures.push(format!(
                    "{} [{config:?}]: indented line does not use the configured unit: {bad:?}",
                    path.display()
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "{} failure(s):\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// Every `.sau` file the corpus test above formats.
fn corpus_files() -> Vec<PathBuf> {
    let dir = workspace_root().join("tests");
    let Ok(entries) = fs::read_dir(&dir) else {
        panic!("could not read {}", dir.display())
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("sau"))
        // Same exclusion as `corpus_round_trips_and_is_idempotent`.
        .filter(|p| p.file_name().and_then(|s| s.to_str()) != Some("pipe_then.sau"))
        .collect()
}

/// Lossless format with an explicit [`saule_fmt::FmtOptions`].
fn format_with_options(src: &str, options: saule_fmt::FmtOptions) -> Result<String, String> {
    let raw = saule_lexer::Lexer::new(src)
        .tokenize_with_trivia()
        .map_err(|e| format!("{e:?}"))?;
    let mut comments: Vec<Comment> = Vec::new();
    let mut tokens = Vec::with_capacity(raw.len());
    for tok in raw {
        match tok.value {
            Token::LineComment(text) => comments.push(Comment {
                span: tok.span,
                kind: CommentKind::Line,
                text,
            }),
            Token::BlockComment(text) => comments.push(Comment {
                span: tok.span,
                kind: CommentKind::Block,
                text,
            }),
            other => tokens.push(saule_ast::Spanned {
                value: other,
                span: tok.span,
                id: saule_ast::NodeId::NONE,
            }),
        }
    }
    let module = saule_parser::parse(tokens).map_err(|e| format!("{e:?}"))?;
    Ok(saule_fmt::format_module_with_options(
        &module, src, &comments, options,
    ))
}

// ── String quoting ──────────────────────────────────────────────────────────
//
// `Token::String` carries only the decoded value, so the delimiter is gone by
// the time the AST exists. The printer reads it back out of the source at the
// literal's span — the same way it preserves float spelling — so a format is
// not allowed to change which quote the author wrote.

/// Format with the source available, which is what `saule fmt` and the LSP do.
fn format_with_source(src: &str) -> String {
    let tokens = saule_lexer::Lexer::new(src).tokenize().expect("lex ok");
    let module = saule_parser::parse(tokens).expect("parse ok");
    saule_fmt::format_module_with_comments(&module, src, &[])
}

#[test]
fn quote_style_is_preserved() {
    for src in [
        "local s = 'hello'",
        r#"local s = "hello""#,
        r#"local s = 'he said "hi"'"#,
        r#"local s = "it's fine""#,
        // Escaping the delimiter is preserved too, rather than being
        // "optimised" into the other quote style.
        r#"local s = "say \"hi\"""#,
        r#"local s = 'it\'s'"#,
    ] {
        assert_eq!(
            format_with_source(src).trim(),
            src,
            "formatting changed the quote style"
        );
    }
}

#[test]
fn quote_style_is_preserved_in_every_position() {
    for src in [
        // Pattern literal in a match arm.
        "local r = match v\n  case 'a' then 1\n  case _ then 2\nend",
        // Non-identifier table key.
        "local t = { 'a b': 1 }",
        // Import path.
        "from 'a/b' import x",
    ] {
        let out = format_with_source(src);
        assert!(
            out.contains('\''),
            "single quotes lost in: {src}\n got: {out}"
        );
    }
}

#[test]
fn quote_choice_is_idempotent() {
    for src in [
        "local s = 'hello'",
        r#"local s = "hello""#,
        r#"local s = 'he said "hi"'"#,
        "from 'a/b' import x",
    ] {
        let once = format_with_source(src);
        let twice = format_with_source(&once);
        assert_eq!(once, twice, "not idempotent: {src}");
    }
}

#[test]
fn without_source_a_delimiter_is_chosen_by_escape_count() {
    // `format_module` has no source to consult, so it picks whichever quote
    // needs fewer backslashes.
    assert_eq!(
        format_str(r#"local s = 'he said "hi"'"#).unwrap().trim(),
        r#"local s = 'he said "hi"'"#
    );
    assert_eq!(
        format_str("local s = 'hello'").unwrap().trim(),
        r#"local s = "hello""#
    );
}

#[test]
fn control_characters_survive_a_round_trip() {
    // This used to emit `\x00`, which the lexer rejects — formatting produced
    // a file that no longer lexed.
    let once = format_with_source(r#"local s = "a\0b""#);
    let twice = format_with_source(&once);
    assert_eq!(once, twice, "formatted output must still lex");
}

// ── Compound assignment ──────────────────────────────────────────────────

#[test]
fn compound_assignment_is_normalised_to_single_spaces() {
    for (src, expected) in [
        ("n+=2", "n += 2"),
        ("n   -=   3", "n -= 3"),
        ("n*=4", "n *= 4"),
        ("n/=5", "n /= 5"),
        ("n%=6", "n %= 6"),
        ("n^=7", "n ^= 7"),
        ("s..=\"b\"", "s ..= \"b\""),
        ("obj.count+=1", "obj.count += 1"),
        ("t[i]+=1", "t[i] += 1"),
    ] {
        assert_eq!(format_str(src).unwrap().trim(), expected, "source: {src}");
    }
}

#[test]
fn compound_assignment_rhs_is_not_parenthesised() {
    // The RHS runs to the end of the statement, so no operator inside it
    // can bind loosely enough to need brackets.
    assert_eq!(format_str("n *= 3 + 4").unwrap().trim(), "n *= 3 + 4");
    assert_eq!(format_str("s ..= a .. b").unwrap().trim(), "s ..= a .. b");
}

#[test]
fn compound_assignment_formatting_is_idempotent() {
    for src in ["n+=2", "s..=\"b\"", "t[i] %= 3", "obj.f ^= 2"] {
        let once = format_str(src).unwrap();
        let twice = format_str(&once).unwrap();
        assert_eq!(once, twice, "source: {src}");
    }
}

// ── Trailing blocks ─────────────────────────────────────────────────────────
//
// `f(a, fn() … end)` and `f(a) do … end` parse to the same tree, so the
// printer cannot tell them apart from the AST alone — it reads the lambda's
// span back out of the source, the same trick it uses for quotes and floats.
// Moving a lambda out of the parentheses is a rewrite, not a reformat: the
// trailing form binds to the callee's last free function-typed parameter,
// which the formatter has no signatures to reason about.

#[test]
fn a_lambda_written_inside_the_parentheses_stays_there() {
    let src = "MenuItem(\"Open\", fn()\n  showToast(\"Open\")\nend)";
    assert_eq!(format_with_source(src).trim(), src);
}

#[test]
fn a_lambda_written_as_a_trailing_block_stays_one() {
    let src = "MenuItem(\"Open\") do\n  showToast(\"Open\")\nend";
    assert_eq!(format_with_source(src).trim(), src);
}

#[test]
fn a_trailing_block_keeps_its_parameters_and_return_type() {
    let src = "apply() do (n: integer) -> integer\n  return n * 2\nend";
    assert_eq!(format_with_source(src).trim(), src);
}

#[test]
fn both_trailing_block_spellings_are_idempotent() {
    for src in [
        "MenuItem(\"Open\", fn()\n  showToast(\"Open\")\nend)",
        "MenuItem(\"Open\") do\n  showToast(\"Open\")\nend",
        "View(spacing: 10) do\n  print(1)\nend",
    ] {
        let once = format_with_source(src);
        let twice = format_with_source(&once);
        assert_eq!(once, twice, "not idempotent: {src}");
    }
}

// ── Nullable function types ─────────────────────────────────────────────────
//
// `?` binds to the return type inside a function type, so a nullable callback
// has to keep its parentheses. Printing the inner type bare rewrote
// `(fn() -> nil)?` — an optional callback — into `fn() -> nil?`, a callback
// that is always present and returns a nullable nothing. Both spellings parse
// and both are idempotent, so nothing here caught it until the type itself was
// compared.

#[test]
fn a_nullable_function_type_keeps_its_parentheses() {
    for src in [
        "local f: (fn() -> nil)? = nil",
        "local g: (fn(string) -> boolean)? = nil",
        "class C\n  onTap: (fn(float, float) -> nil)?\nend",
        "fn take(cb: (fn() -> nil)? = nil) -> nil\nend",
        "local h: table<(fn() -> nil)?> = {}",
    ] {
        assert_eq!(format_str(src).unwrap().trim(), src);
    }
}

/// The parentheses are not cosmetic: without them the formatted source
/// parses to a *different* type. Compare the trees, not the text.
#[test]
fn formatting_a_nullable_function_type_preserves_the_type() {
    let src = "local f: (fn(string) -> nil)? = nil";
    let before = saule_parser::parse(saule_lexer::Lexer::new(src).tokenize().unwrap()).unwrap();
    let formatted = format_str(src).unwrap();
    let after =
        saule_parser::parse(saule_lexer::Lexer::new(&formatted).tokenize().unwrap()).unwrap();
    assert_eq!(before, after, "formatted to a different type: {formatted}");
}

/// A `?` that really does belong to the return type must not gain parentheses
/// it never had — the fix is a parenthesise-when-nullable rule, not a
/// parenthesise-every-function one.
#[test]
fn a_function_returning_a_nullable_is_left_alone() {
    for src in [
        "local f: fn() -> integer? = nil",
        "local g: fn(string) -> table<integer>? = nil",
    ] {
        assert_eq!(format_str(src).unwrap().trim(), src);
    }
}

// ── Operator parentheses ────────────────────────────────────────────────────
//
// The parser discards grouping, so `(a + b)` and `a + b` reach the printer as
// the same node. That left precedence as the only thing deciding parentheses,
// and it decided two ways badly: it dropped parentheses the author wrote, and
// — where the printer's table disagreed with the parser's ladder — it dropped
// ones the meaning depended on.

/// Re-parsing the formatter's output must give back the same tree. This is the
/// property that matters; the text is secondary.
fn assert_tree_preserved(src: &str) {
    let before = saule_parser::parse(saule_lexer::Lexer::new(src).tokenize().unwrap()).unwrap();
    let formatted = format_with_source(src);
    let after =
        saule_parser::parse(saule_lexer::Lexer::new(&formatted).tokenize().unwrap()).unwrap();
    assert_eq!(
        before, after,
        "`{src}` formatted to a different tree:\n{formatted}"
    );
}

/// `??` binds tighter than every comparison and is right-associative. The
/// printer had it at `or`'s strength and left-associative, so `(a == b) ?? c`
/// lost its parentheses and came back as `a == (b ?? c)` — a different
/// program, and one that no longer type-checks.
#[test]
fn coalesce_keeps_the_grouping_its_precedence_requires() {
    for src in [
        "local x = (a == b) ?? c",
        "local x = (a < b) ?? c",
        "local x = (a ?? b) ?? c",
        "local x = (a ?? b) + c",
        "local x = (a ?? b) .. c",
        "local x = (a or b) ?? c",
        "local x = (a and b) ?? c",
    ] {
        assert_tree_preserved(src);
    }
}

/// Every operator pairing, both nestings, against the parser itself. A future
/// edit to either precedence table that forgets the other fails here.
#[test]
fn no_operator_pairing_survives_a_format_with_a_different_meaning() {
    let ops = [
        "or", "and", "==", "!=", "<", "<=", ">", ">=", "|", "~", "&", "<<", ">>", "??", "..", "+",
        "-", "*", "/", "%", "^",
    ];
    for outer in ops {
        for inner in ops {
            assert_tree_preserved(&format!("local x = (a {inner} b) {outer} c"));
            assert_tree_preserved(&format!("local x = a {outer} (b {inner} c)"));
        }
    }
}

/// Parentheses the author wrote around an operand stay, even where precedence
/// makes them redundant. `"n = " .. (a + b)` reads the way it was written; the
/// reader should not have to know that `..` is looser than `+` to be sure.
#[test]
fn an_operands_parentheses_are_the_authors_to_keep() {
    for src in [
        r#"local s = "n = " .. (a + b)"#,
        "local x = (a > b) == c",
        "local x = (a + b) - c",
        "local x = a + (b * c)",
        "local x = (a * b) + c",
        "local x = -(a + b)",
    ] {
        assert_eq!(
            format_with_source(src).trim(),
            src,
            "the author's parentheses were dropped"
        );
    }
}

/// The other half of that rule: where the surrounding construct already
/// brackets the expression, the parentheses really are noise and go.
#[test]
fn redundant_parentheses_outside_an_operand_still_go() {
    for (src, want) in [
        ("local x = (a + b)", "local x = a + b"),
        ("local x = ((a))", "local x = a"),
        ("f((a + b))", "f(a + b)"),
        ("local x = t[(a + b)]", "local x = t[a + b]"),
    ] {
        assert_eq!(format_with_source(src).trim(), want);
    }
}

/// Preserving the author's parentheses must not cost idempotency: the second
/// format sees them in its own output and has to make the same decision.
#[test]
fn keeping_parentheses_is_idempotent() {
    for src in [
        r#"local s = "n = " .. (a + b)"#,
        "local x = (a == b) ?? c",
        "local x = ((a + b)) * c",
    ] {
        let once = format_with_source(src);
        let twice = format_with_source(&once);
        assert_eq!(once, twice, "second format differed for `{src}`");
    }
}

/// A unary is not the tightest thing in the grammar — `^` and `as` bind above
/// it — but the printer treated it as if nothing could out-bind it and never
/// parenthesised one. `(-a) ^ 2` came back as `-a ^ 2`, which is `-(a ^ 2)`:
/// `print((-a) ^ 2)` went from printing `4` to printing `-4`.
#[test]
fn a_unary_keeps_the_grouping_its_precedence_requires() {
    for src in [
        "local x = (-a) ^ b",
        "local x = (not a) ^ b",
        "local x = (#t) ^ b",
        "local x = (-a) as integer",
        "local x = (-a).field",
        "local x = (-a)!",
        "local x = (-a)[0]",
    ] {
        assert_tree_preserved(src);
    }
}

/// Every unary against every binary, both nestings, and against `as`. The
/// pairing that mattered (`-` under `^`) is one cell of this grid; the grid is
/// what keeps the next precedence edit from reopening a different cell.
#[test]
fn no_unary_pairing_survives_a_format_with_a_different_meaning() {
    let ops = [
        "or", "and", "==", "!=", "<", "<=", ">", ">=", "|", "~", "&", "<<", ">>", "??", "..", "+",
        "-", "*", "/", "%", "^",
    ];
    for un in ["-", "not ", "#", "~"] {
        for op in ops {
            assert_tree_preserved(&format!("local x = ({un}a) {op} b"));
            assert_tree_preserved(&format!("local x = a {op} ({un}b)"));
            assert_tree_preserved(&format!("local x = {un}(a {op} b)"));
        }
        assert_tree_preserved(&format!("local x = ({un}a) as integer"));
        assert_tree_preserved(&format!("local x = ({un}a).field"));
    }
}

/// The shapes the `int()`/`float()` → `as` migration emits.
///
/// `as` binds tighter than every binary operator, so the parentheses in
/// `(a + b) as integer` are the whole meaning: dropped, it re-reads as
/// `a + (b as integer)`, which converts the wrong operand and still
/// compiles. The tree comparison is what catches that — a textual check
/// would pass on output that parses to a different program.
#[test]
fn a_conversion_casts_parentheses_survive() {
    for src in [
        // The parens carry the meaning.
        "local x = (a + b) as integer",
        "local x = (seed % 1000) as float",
        "local x = (count - 1) as float",
        // Unary binds looser than `as`, so these matter too.
        "local x = (-7.9) as integer",
        "local x = (#rows) as float",
        // Parens the reader wants but precedence does not require.
        "local x = (a as float) / (b as float)",
        "local x = health - (dmg as integer)",
        // Postfix around and after a cast.
        "local x = t[1]! as integer",
        "local x = (s as integer)!",
        // Chained readings: probe, then convert.
        "local x = (v as integer) as float",
        "local x = v as integer ?? 0",
    ] {
        assert_tree_preserved(src);
    }
}

/// Parentheses around a unary or a cast are the author's too, on the same
/// terms as a binary's.
#[test]
fn a_unary_or_casts_parentheses_are_the_authors_to_keep() {
    for src in [
        "local x = (-a) * b",
        "local x = a * (-b)",
        "local x = (#t) + a",
        "local x = (not a) == b",
        "local x = (a as integer) + b",
    ] {
        assert_eq!(
            format_with_source(src).trim(),
            src,
            "the author's parentheses were dropped"
        );
    }
}

/// The formatter lays code out; it does not rewrite it.
///
/// Three things it used to change, each found by running `saule fmt` over
/// the documentation's examples and reading the diff:
///
///   * an integer literal came back in decimal whatever base it was
///     written in, so `0xFF_80_00` became `16744448`;
///   * an untyped lambda parameter gained `: any`, an annotation the author
///     left off and one the checker would otherwise refine;
///   * a comment trailing a block-opening keyword moved onto its own line
///     *inside* the block, reattaching it to the first statement.
#[test]
fn formatting_preserves_what_the_author_wrote() {
    let cases: &[(&str, &str)] = &[
        // The base a number was written in.
        (
            "local mask: integer = 0xFF\n",
            "local mask: integer = 0xFF\n",
        ),
        (
            "local bits: integer = 0b1010\n",
            "local bits: integer = 0b1010\n",
        ),
        (
            "local colour: integer = 0xFF_80_00\n",
            "local colour: integer = 0xFF_80_00\n",
        ),
        (
            "local plain: integer = 255\n",
            "local plain: integer = 255\n",
        ),
        // Whether a lambda parameter was annotated.
        (
            "local cmp: fn(integer, integer) -> boolean = (a, b) => a < b\n",
            "local cmp: fn(integer, integer) -> boolean = (a, b) => a < b\n",
        ),
        (
            "local keep: fn(any) -> boolean = (x: any) => x != nil\n",
            "local keep: fn(any) -> boolean = (x: any) => x != nil\n",
        ),
        ("local one = x => x\n", "local one = x => x\n"),
        // …but a declaration's types are its contract and stay put.
        (
            "fn declared(v: any) -> any\n  return v\nend\n",
            "fn declared(v: any) -> any\n  return v\nend\n",
        ),
        // What a comment is attached to.
        (
            "if true then  -- fast path\n  println(1)\nend\n",
            "if true then  -- fast path\n  println(1)\nend\n",
        ),
        (
            "if true then\n  println(1)\nelse  -- the rest\n  println(2)\nend\n",
            "if true then\n  println(1)\nelse  -- the rest\n  println(2)\nend\n",
        ),
        (
            "for i = 1, 3 do  -- thrice\n  println(i)\nend\n",
            "for i = 1, 3 do  -- thrice\n  println(i)\nend\n",
        ),
        (
            "repeat  -- at least once\n  println(1)\nuntil true\n",
            "repeat  -- at least once\n  println(1)\nuntil true\n",
        ),
        (
            "try  -- guarded\n  throw Error(\"x\")\ncatch e: Error  -- only kind\n  println(e)\n\
             finally  -- always\n  println(1)\nend\n",
            "try  -- guarded\n  throw Error(\"x\")\ncatch e: Error  -- only kind\n  println(e)\n\
             finally  -- always\n  println(1)\nend\n",
        ),
    ];

    let mut failures = Vec::new();
    for (src, want) in cases {
        match format_with_comments(src) {
            Ok(got) if got == *want => {}
            Ok(got) => failures.push(format!("--- input\n{src}--- want\n{want}--- got\n{got}")),
            Err(e) => failures.push(format!("--- input\n{src}--- did not parse: {e}")),
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

fn stays_as_written(src: &str) {
    let out = format_with_comments(src).expect("formats");
    assert_eq!(out, src, "the formatter changed what the author wrote");
}

#[test]
fn array_types_keep_the_way_they_were_written() {
    stays_as_written(concat!(
        "local a: string[] = {}\n",
        "local b: string[][] = {}\n",
        "local c: string[,] = {}\n",
        "local d: string[]? = nil\n",
        "local e: string?[] = {}\n",
        "local f: (fn() -> integer)[] = {}\n",
        "local g: (fn() -> integer)[]? = nil\n",
        "local h: fn() -> integer[] = fn()\n  return {}\nend\n",
        "local i: table<integer, string> = {}\n",
        "local j: table<integer, string[]> = {}\n",
        "local k: table<string>[] = {}\n",
        "local l: table<string, Box<string[]>> = {}\n",
        "local m: Box<string>[] = {}\n",
    ));
}

#[test]
fn array_types_keep_their_spelling_in_every_position() {
    stays_as_written(concat!(
        "class Inbox<T>\n",
        "  tags: string[]\n",
        "  local seen: T[] = {}\n\n",
        "  fn add(item: T, others: T[]) -> T[]\n",
        "    return others\n",
        "  end\n",
        "end\n\n",
        "interface Tagged\n",
        "  fn tags() -> string[]\n",
        "end\n\n",
        "export names: string[] = {}\n\n",
        "fn pick(names: string[], ...rest: string[]) -> (string[], integer[])\n",
        "  local cast = names as string[]\n",
        "  local f = (xs: string[]) -> string[] => xs\n",
        "  for n: string[] in {names} do\n",
        "    println(#n)\n",
        "  end\n",
        "  return names, {}\n",
        "end\n",
    ));
}

#[test]
fn a_comment_inside_a_lambda_argument_stays_inside_it() {
    stays_as_written(concat!(
        "out.setBackward(fn()\n",
        "  -- the forward pass already computed this\n",
        "  lhs.accumulate(out.gradient())\n",
        "end)\n",
    ));
}

#[test]
fn a_long_lambda_argument_stays_hugged_by_the_parentheses() {
    stays_as_written(concat!(
        "out.setBackward(fn()\n",
        "  local slope: NDArray = (lhs.value ^ (rhs.value - 1.0)) * rhs.value * rhs.value * rhs.value\n",
        "  lhs.accumulate(out.gradient() * slope * slope * slope * slope * slope * slope)\n",
        "end)\n",
    ));
    stays_as_written("foo(1, \"two\", fn(x: integer) -> integer\n  return x\nend)\n");
}

#[test]
fn string_escapes_keep_the_way_they_were_written() {
    stays_as_written(concat!(
        "println(\"\\x41\")\n",
        "println(\"\\u{2714} done\")\n",
        "println('\\u{e9}')\n",
        "println(\"tab\\there\")\n",
        "local t: table<string, integer> = {\"\\x41\": 1}\n",
    ));
}

#[test]
fn a_bracketed_string_key_keeps_its_brackets() {
    stays_as_written("local t: table<string, integer> = {[\"beta\"]: 2, [\"a b\"]: 3, gamma: 4}\n");
}

#[test]
fn operands_in_parentheses_gain_no_extra_pair() {
    stays_as_written("local a = ((r & m) << 8) | ((g & m) << 4) | (b & m)\n");
    stays_as_written("local a = (x + 1) | (y + 1)\n");
    stays_as_written("local a = -2 ^ 2\n");
    stays_as_written("local a = -(2 ^ 2)\n");
    stays_as_written("local a = (-2) ^ 2\n");
    stays_as_written("local a = 2.0 ^ -1.0\n");
    stays_as_written("local a = 2.0 ^ (-1.0)\n");
    stays_as_written("local a = -(-b)\n");
    stays_as_written("local a = (\")\" .. b) .. (\"(\" .. c)\n");
    stays_as_written("local a = ((x + 1) | (y + 1)) | z\n");
}

/// Every token and comment of every program in order, with what layout may
/// legitimately change set aside: a list's trailing comma, and parentheses in
/// a position that brings its own.
#[test]
fn formatting_the_corpus_changes_no_token() {
    use saule_lexer::{Lexer, Token};
    let spelled = |src: &str| -> Option<Vec<String>> {
        let tokens = Lexer::new(src).tokenize().ok()?;
        Some(
            tokens
                .into_iter()
                .filter_map(|t| {
                    let text = src.get(t.span.clone())?.trim_end().to_string();
                    match t.value {
                        Token::Eof | Token::Comma | Token::LParen | Token::RParen => None,
                        _ => Some(text),
                    }
                })
                .collect(),
        )
    };
    fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "sau") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(&workspace_root().join("tests"), &mut files);
    walk(&workspace_root().join("examples"), &mut files);
    assert!(files.len() > 100, "found only {}", files.len());
    // The corpus holds programs at the parser's nesting limit.
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let mut failures = Vec::new();
            for path in files {
                let Ok(src) = fs::read_to_string(&path) else {
                    continue;
                };
                let Ok(out) = format_with_comments(&src) else {
                    continue;
                };
                if spelled(&src) != spelled(&out) {
                    failures.push(path.display().to_string());
                }
            }
            assert!(failures.is_empty(), "changed: {failures:#?}");
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn every_import_form_keeps_its_spelling() {
    stays_as_written(concat!(
        "import shine\n",
        "import shine as sh\n",
        "import ui.widgets\n",
        "import \"ui/widgets\"\n",
        "import 'ui/widgets' as w\n",
        "import \"my-lib\" as lib\n",
        "from shine import *\n",
        "from \"shine\" import Window, Button as Btn\n",
        "from 'shine' import Window\n",
        "export from shapes import *\n",
        "export from \"shapes\" import Box as Crate\n",
    ));
}

#[test]
fn a_namespace_member_keeps_its_namespace() {
    stays_as_written("import kit\n\nlocal b: kit.Box? = kit.Box(kit.twice(1))\n");
}

#[test]
fn extern_interface_and_async_survive_formatting() {
    let src = "export extern interface Display\n  fn size() -> (integer, integer)\n  async fn ping(n: integer)\nend\n";
    let once = format_str(src).unwrap();
    assert!(once.contains("export extern interface Display"), "{once}");
    assert!(once.contains("async fn ping(n: integer)"), "{once}");
    assert_eq!(format_str(&once).unwrap(), once, "formatting is idempotent");
}

// ─── `type` aliases ─────────────────────────────────────────────────────

#[test]
fn a_type_alias_is_printed_on_one_line() {
    let cases = [
        ("type   Id=integer", "type Id = integer\n"),
        ("export  type Names   =  table< string >", "export type Names = table<string>\n"),
        (
            "type Handler=fn( string,integer )->boolean",
            "type Handler = fn(string, integer) -> boolean\n",
        ),
        ("type Pair< A,B > = table<A,B>", "type Pair<A, B> = table<A, B>\n"),
        ("type Maybe<T> =T?", "type Maybe<T> = T?\n"),
        (
            "type Index = table<string,table<integer>>",
            "type Index = table<string, table<integer>>\n",
        ),
    ];
    for (src, want) in cases {
        assert_eq!(format_str(src).unwrap(), want, "formatting {src:?}");
    }
}

/// A module's aliases read as a glossary, like a run of imports or of
/// module variables: consecutive ones stay together, and a blank line
/// separates them from the declarations around them.
#[test]
fn consecutive_type_aliases_stay_together() {
    let src = "from a import b\ntype Id = integer\ntype Ids = table<Id>\nexport type Name = string\nfn f()\nend\ntype Late = float\nlocal x = 1\n";
    let want = "from a import b\n\ntype Id = integer\ntype Ids = table<Id>\nexport type Name = string\n\nfn f()\nend\n\ntype Late = float\n\nlocal x = 1\n";
    assert_eq!(format_str(src).unwrap(), want);
}

#[test]
fn the_authors_blank_lines_between_aliases_are_kept() {
    let src = "type Id = integer\ntype Ids = table<Id>\n\ntype Name = string\n";
    assert_eq!(format_with_source(src), src);
}

#[test]
fn comments_on_type_aliases_survive() {
    let src = "\
-- Who a thing belongs to.
type Owner = string

type Handler = fn(Owner) -> nil  -- called once per owner
-- What `find` answers.
export type Found<T> = T?
";
    let out = format_with_comments(src).unwrap();
    assert_eq!(out, src);
}

#[test]
fn type_alias_formatting_is_idempotent_and_reparses() {
    let src = "export type   Visit< T > =fn( table<float>,T )->T\ntype Grid<T> =table<table<T>>\nclass C<T>\n  cells: Grid<T> = {}\nend\n";
    let once = format_str(src).unwrap();
    let twice = format_str(&once).unwrap();
    assert_eq!(once, twice);
    assert!(once.contains("export type Visit<T> = fn(table<float>, T) -> T\n"), "{once}");
    assert!(once.contains("type Grid<T> = table<table<T>>\n"), "{once}");
}

// ─── `is` ────────────────────────────────────────────────────────────────

#[test]
fn a_type_test_is_printed_with_single_spaces() {
    let cases = [
        ("local a = v   is   integer", "local a = v is integer\n"),
        ("local a = v is   not  string", "local a = v is not string\n"),
        ("local a = v is table< string,integer >", "local a = v is table<string, integer>\n"),
        ("local a = p . owner is Person?", "local a = p.owner is Person?\n"),
    ];
    for (src, want) in cases {
        assert_eq!(format_str(src).unwrap(), want, "formatting {src:?}");
    }
}

/// Parentheses the precedence does not need are not invented, and the ones
/// it does need are kept: each of these prints as it was written.
#[test]
fn a_type_test_keeps_the_grouping_its_precedence_requires() {
    for src in [
        "local a = x is integer and y is not string\n",
        "local a = a + b is integer\n",
        "local a = not (v is string)\n",
        "local a = not v is boolean\n",
        "local a = (v is string) == (w is string)\n",
        "local a = v is integer or w == nil\n",
        "local a = (a or b) is string\n",
        "if v is not Circle then\n  return\nend\n",
    ] {
        let once = format_with_source(src);
        assert_eq!(once, src, "formatting {src:?}");
        assert_eq!(format_with_source(&once), once, "second pass of {src:?}");
    }
}

/// `grammar/conformance/indent.sau` is the program the three editor plugins
/// check their indentation against: each computes where every line of it
/// should start and compares with where the line is written. That is only a
/// test of anything if the file is laid out the way this formatter lays it
/// out, so it has to come back from the formatter unchanged.
///
/// The plugins carry copies (saule-vscode `test/fixtures/`, saule-intellij
/// `src/test/resources/`, saule-nvim `tests/fixtures/`). After changing this
/// file, or the formatter in a way that moves a line of it, copy it there.
#[test]
fn the_editors_indent_fixture_is_laid_out_by_this_formatter() {
    let path = workspace_root().join("grammar/conformance/indent.sau");
    let source = fs::read_to_string(&path).expect("grammar/conformance/indent.sau is there");
    assert!(!source.contains('\r'), "indent.sau is kept with LF line endings");
    let formatted = format_with_comments(&source).expect("the fixture parses");
    assert!(
        formatted == source,
        "grammar/conformance/indent.sau is not what the formatter prints for it.\n\
         The editor plugins indent by this file: reformat it with `saule fmt -w`,\n\
         read the result, and copy it into their test fixtures.\n\n{}",
        first_difference(&source, &formatted)
    );
}

/// The first line two texts disagree on, for a failure a person can read.
fn first_difference(written: &str, formatted: &str) -> String {
    for (i, (a, b)) in written.lines().zip(formatted.lines()).enumerate() {
        if a != b {
            return format!("line {}:\n  written:   {a}\n  formatted: {b}", i + 1);
        }
    }
    format!(
        "{} lines written, {} formatted",
        written.lines().count(),
        formatted.lines().count()
    )
}
