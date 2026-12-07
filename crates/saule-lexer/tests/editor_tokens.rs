//! What the lexer makes of `grammar/conformance/tokens.sau`, written down
//! for the editors.
//!
//! Each editor plugin colours Saule with a tokenizer of its own: a TextMate
//! grammar in VS Code, a hand-written lexer in the JetBrains plugin, a Vim
//! syntax file in Neovim. None of them can call this crate, and each has
//! drifted from it at some point: `1e9` is a float here and was an integer
//! and a name in one of them.
//!
//! So the lexer's answer for one source file that holds every kind of token
//! is recorded next to it, as `tokens.txt`: one token a line, its kind and
//! its text. The plugins carry a copy of both files and check their own
//! tokenizers against them, and this test is what keeps the recording true.
//!
//! After a change to the lexer that is meant to alter it:
//!
//! ```sh
//! SAULE_BLESS=1 cargo test -p saule-lexer --test editor_tokens
//! ```
//!
//! then copy `grammar/conformance/` into each plugin's test fixtures.

use saule_lexer::{Lexer, Token};
use std::path::{Path, PathBuf};

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the crate lives two levels under the repository root")
        .join("grammar/conformance")
}

/// The kind an editor is asked to tell apart. Coarser than [`Token`] on
/// purpose: which colour `and` gets is the editor's business, and that it
/// is a keyword and not a name is the lexer's.
fn kind(token: &Token) -> &'static str {
    match token {
        Token::LineComment(_) | Token::BlockComment(_) => "comment",
        Token::String(_) => "string",
        Token::Int(_) => "integer",
        Token::Float(_) => "float",
        Token::True | Token::False | Token::Nil => "constant",
        Token::Identifier(_) => "name",
        other if is_keyword(other) => "keyword",
        _ => "op",
    }
}

/// A reserved word other than the three constants.
fn is_keyword(token: &Token) -> bool {
    // A keyword's text is the keyword: lexing it alone gives the same token
    // back, which nothing else in the language does.
    saule_lexer::KEYWORDS.iter().any(|word| {
        Lexer::new(word)
            .tokenize()
            .ok()
            .and_then(|tokens| tokens.into_iter().next())
            .is_some_and(|first| &first.value == token)
    })
}

/// One line per token: the kind, a tab, and the token's text with its line
/// breaks, tabs and backslashes written as escapes.
fn recording(source: &str) -> String {
    let tokens = Lexer::new(source)
        .tokenize_with_trivia()
        .expect("the conformance source lexes");
    let mut out = String::new();
    for token in &tokens {
        let text = &source[token.span.clone()];
        if text.is_empty() {
            continue;
        }
        out.push_str(kind(&token.value));
        out.push('\t');
        for c in text.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c => out.push(c),
            }
        }
        out.push('\n');
    }
    out
}

#[test]
fn the_recording_is_what_the_lexer_says() {
    let dir = conformance();
    let source = std::fs::read_to_string(dir.join("tokens.sau")).expect("tokens.sau is there");
    assert!(!source.contains('\r'), "tokens.sau is kept with LF line endings");
    let now = recording(&source);
    let path = dir.join("tokens.txt");

    if std::env::var_os("SAULE_BLESS").is_some() {
        std::fs::write(&path, &now).expect("write tokens.txt");
        return;
    }
    let recorded = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        recorded == now,
        "grammar/conformance/tokens.txt is not what the lexer makes of tokens.sau.\n\
         If the lexer was meant to change, record it again with\n\
         \x20   SAULE_BLESS=1 cargo test -p saule-lexer --test editor_tokens\n\
         and copy grammar/conformance/ into the test fixtures of saule-vscode,\n\
         saule-intellij and saule-nvim, where their tokenizers are checked against it."
    );
}

/// The source is only worth agreeing on if it holds everything: a keyword
/// the fixture never uses is a keyword no editor is checked on.
#[test]
fn the_source_uses_every_keyword_and_every_kind() {
    let source = std::fs::read_to_string(conformance().join("tokens.sau")).expect("tokens.sau");
    let recorded = recording(&source);
    let has = |kind: &str, text: &str| recorded.lines().any(|l| l == format!("{kind}\t{text}"));

    for word in saule_lexer::KEYWORDS {
        let kind = if matches!(*word, "true" | "false" | "nil") {
            "constant"
        } else {
            "keyword"
        };
        assert!(has(kind, word), "tokens.sau never uses the keyword `{word}`");
    }
    for op in [
        "+", "-", "*", "/", "%", "^", "&", "|", "~", "<<", ">>", "==", "!=", "<", ">", "<=",
        ">=", ".", "..", "...", ",", ":", ";", "=", "?", "?.", "??", "!", "#", "(", ")", "{",
        "}", "[", "]", "->", "=>", "+=", "-=", "*=", "/=", "%=", "^=", "..=", "&=", "|=", "<<=",
        ">>=",
    ] {
        assert!(has("op", op), "tokens.sau never uses `{op}`");
    }
    for kind in ["comment", "string", "integer", "float", "name"] {
        assert!(
            recorded.lines().any(|l| l.starts_with(&format!("{kind}\t"))),
            "tokens.sau has no {kind}"
        );
    }
}
