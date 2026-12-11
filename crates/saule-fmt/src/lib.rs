//! Saule source pretty-printer.
//!
//! Walks a parsed [`saule_ast::Module`] and renders it back to canonical
//! Saule source: 2-space indent, one statement per line, blank line between
//! top-level declarations.
//!
//! ## Comment preservation
//!
//! [`format_module`] discards comments — the AST never sees them. To round
//! trip comments, use [`format_module_with_comments`] together with the
//! lexer's `tokenize_with_trivia` entry point: extract every
//! [`saule_lexer::Token::LineComment`] / `BlockComment` into a [`Comment`]
//! and pass it in.
//!
//! Interleaving is best-effort but covers the common shapes:
//!
//! * Comments before a statement / declaration are emitted on their own
//!   line at the surrounding indent.
//! * A comment that sits on the same source line as the statement it
//!   trails is re-emitted as a same-line trailing comment.
//! * Comments at the tail of a block (just before the closing `end`) are
//!   drained at the right indent so they don't leak past the block.
//! * Blank lines between source comments are preserved when ≥ 2 newlines
//!   separated them in the original source.
//!
//! ## Indentation
//!
//! [`FmtOptions`] carries the indent unit and width. A project can declare
//! them once in its `saule.config` — see [`config`] for the keys and for the
//! precedence between that file, an editor's LSP options, and `saule fmt`'s
//! own flags.

mod decls;
mod exprs;
mod output;
mod stmts;

use std::{collections::VecDeque, ops::Range};

pub mod config;

pub use config::ConfigIndent;

use saule_ast::{BinOp, Decl, Expr, Module, Param, Spanned, Stmt, TableEntry, Type};

/// A single source comment extracted from the lexer's trivia stream.
/// `text` is the verbatim payload between the comment delimiters (no
/// `--` / `--[[` / `]]`), matching what `tokenize_with_trivia` emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub span: Range<usize>,
    pub kind: CommentKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentKind {
    /// `-- text` to end of line.
    Line,
    /// `--[[ text ]]` (may span multiple source lines).
    Block,
}

/// Render a parsed module back to source, dropping any comments. Use
/// [`format_module_with_comments`] to preserve them. The result always
/// ends with exactly one trailing newline (or is empty for an empty
/// module).
pub fn format_module(module: &Module) -> String {
    let mut p = Printer::new("", &[], FmtOptions::default());
    p.module(module);
    p.finish()
}

/// Like [`format_module`] but threads `comments` (sorted or not, by span
/// start) back into the output. `source` is the original text, used to
/// tell same-line trailing comments from leading ones and to preserve
/// blank-line gaps.
pub fn format_module_with_comments(module: &Module, source: &str, comments: &[Comment]) -> String {
    format_module_with_options(module, source, comments, FmtOptions::default())
}

/// Like [`format_module_with_comments`] but with an explicit layout
/// configuration.
///
/// This is what the language server calls, mapping the editor's LSP
/// `FormattingOptions` (`tabSize` / `insertSpaces`) onto [`FmtOptions`] — so an
/// IDE's Code Style page actually drives the output instead of being ignored.
pub fn format_module_with_options(
    module: &Module,
    source: &str,
    comments: &[Comment],
    options: FmtOptions,
) -> String {
    let spelled = parse_as_written(source);
    let mut p = Printer::new(source, comments, options);
    p.module(spelled.as_ref().unwrap_or(module));
    p.finish()
}

/// `source` parsed with its array suffixes intact, so `string[]` prints as
/// `string[]`. The caller's tree has them desugared, which is what the rest
/// of the toolchain wants. `None` leaves the printer with that tree.
fn parse_as_written(source: &str) -> Option<Module> {
    use saule_lexer::{Lexer, Token};
    let mut tokens = Lexer::new(source).tokenize().ok()?;
    tokens.retain(|t| !matches!(t.value, Token::LineComment(_) | Token::BlockComment(_)));
    saule_parser::parse_keeping_array_suffixes(tokens).ok()
}

/// Layout configuration for the printer.
///
/// [`Default`] is the canonical Saule style — 2-space indent, 100-column soft
/// target — and is what `saule fmt` uses when the caller has no opinion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FmtOptions {
    /// Columns per indent level. Clamped to `1..=16` on use, so a client
    /// sending `0` can't produce unindented output.
    pub indent_width: usize,
    /// Indent with hard tabs instead of spaces. `indent_width` still
    /// describes how wide one level *displays*, which is what the width
    /// calculations need.
    pub use_tabs: bool,
    /// Soft target for one rendered line; layouts that can break (table
    /// literals, pipelines, argument lists) flip to multi-line past it.
    pub max_width: usize,
}

impl Default for FmtOptions {
    fn default() -> Self {
        FmtOptions {
            indent_width: 2,
            use_tabs: false,
            max_width: 100,
        }
    }
}

impl FmtOptions {
    /// One indent level as it is written to the output.
    fn unit(&self) -> String {
        if self.use_tabs {
            "\t".to_string()
        } else {
            " ".repeat(self.indent_width.clamp(1, 16))
        }
    }

    /// Display width of one indent level, used for column arithmetic. A hard
    /// tab is counted as `indent_width` columns.
    fn display_width(&self) -> usize {
        self.indent_width.clamp(1, 16)
    }
}

struct Printer<'a> {
    out: String,
    indent: usize,
    /// Set right after a newline so the next `write_str` knows to prepend
    /// the current indentation. Avoids trailing whitespace on blank lines.
    needs_indent: bool,
    /// Original source text. Only consulted for newline-counting between
    /// byte positions when interleaving comments; empty when comments are
    /// disabled.
    source: &'a str,
    /// Pending comments, ordered by `span.start`. Drained as the printer
    /// reaches the corresponding source positions.
    comments: VecDeque<&'a Comment>,
    /// Highest source offset we've "consumed" so far — either the end of
    /// the last comment we drained, or 0. Used for blank-line preservation
    /// between consecutive comments.
    last_pos: usize,
    /// End offset of the most recently drained leading comment. Unlike
    /// `last_pos` this is never advanced past the comment, so it can measure
    /// the gap the author left between a comment and the code below it.
    last_comment_end: usize,
    /// Layout configuration: indent unit and the soft line-width target.
    opts: FmtOptions,
    /// `opts.unit()`, precomputed — it is written on every indented line.
    indent_unit: String,
    /// Set on measurement sub-printers: every breakable construct must render
    /// on one line.
    ///
    /// Without this a nested table or pipeline could emit newlines *into* the
    /// candidate string being measured, so the caller would compare a
    /// multi-line blob against the width budget and could then splice those
    /// newlines back in as if they were an inline form.
    force_inline: bool,
}

// ---- precedence / formatting helpers ---------------------------------------

/// Higher than every `bin_prec`, used as the lower bound for operands of
/// unary / postfix expressions so they always parenthesize inner binaries.
const MAX_PREC: u8 = 100;

/// Binding strength of `-x`, `not x`, `#x` and `~x`.
///
/// Tighter than every binary operator *except* `^`, which is the rung the
/// parser puts above it — so `-a ^ b` is `-(a ^ b)`, and expressing the other
/// tree needs `(-a) ^ b`. Unary used to have no strength at all here: the
/// printer never parenthesised a unary node, whatever it was an operand of,
/// so `(-a) ^ b` came back as `-a ^ b` and `print((-a) ^ 2)` went from
/// printing `4` to printing `-4`.
const UNARY_PREC: u8 = 13;

/// Binding strength of `x as T` — above every binary operator (max 14) and
/// below the postfix chain, mirroring where `cast_expr` sits in the
/// parser's precedence ladder.
const CAST_PREC: u8 = MAX_PREC - 1;

/// Binding strength of `v is T`: the comparisons' rung, where the parser
/// reads it (see [`bin_prec`]).
const IS_PREC: u8 = 4;

/// (precedence, right_associative) for each binary operator.
///
/// This table has to mirror
/// [`saule_parser`'s ladder](../saule_parser/expr/binary/index.html) rung for
/// rung, because the printer's only defence against changing a program's
/// meaning is that re-parsing its output yields the same tree. Anywhere the
/// two disagree, the printer omits parentheses the parser needs, or keeps
/// ones it does not.
///
/// The parser's order, loosest first: `or`, `and`, equality, comparison,
/// `|`, `~`, `&`, shift, `??`, `..`, additive, multiplicative,
/// [unary](UNARY_PREC), `^`, [`as`](CAST_PREC).
fn bin_prec(op: BinOp) -> (u8, bool) {
    match op {
        BinOp::Or => (1, false),
        BinOp::And => (2, false),
        BinOp::Eq | BinOp::NotEq => (3, false),
        BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => (4, false),
        // The bitwise rungs, in Lua 5.3's order: `|` loosest, then `~`, then
        // `&`, then the shifts.
        BinOp::BOr => (5, false),
        BinOp::BXor => (6, false),
        BinOp::BAnd => (7, false),
        BinOp::Shl | BinOp::Shr => (8, false),
        // `??` binds *tighter* than any comparison and is right-associative,
        // so `a == b ?? c` is `a == (b ?? c)`. Printing it at `or`'s strength
        // dropped the parentheses from `(a == b) ?? c` and silently produced
        // the other tree.
        BinOp::Coalesce => (9, true),
        BinOp::Concat => (10, true),
        BinOp::Add | BinOp::Sub => (11, false),
        BinOp::Mul | BinOp::Div | BinOp::Mod => (12, false),
        // `^` binds tighter than unary minus (hence above [`UNARY_PREC`]) and
        // is right-associative.
        BinOp::Pow => (14, true),
    }
}

fn bin_sym(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Pow => "^",
        BinOp::BAnd => "&",
        BinOp::BOr => "|",
        BinOp::BXor => "~",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::Eq => "==",
        BinOp::NotEq => "!=",
        BinOp::Lt => "<",
        BinOp::LtEq => "<=",
        BinOp::Gt => ">",
        BinOp::GtEq => ">=",
        BinOp::And => "and",
        BinOp::Or => "or",
        BinOp::Concat => "..",
        BinOp::Coalesce => "??",
    }
}

/// Whether `raw` is a Saule float literal that reads back as exactly `f`.
///
/// Guards the verbatim path in [`Printer::float_lit`] against spans that
/// don't line up with the text we were handed — a synthesised AST, or a
/// `source` that isn't what the module was parsed from. Accepts the same
/// shapes the lexer does: digits with an optional single `.` (either side
/// may be empty, but not both), an optional `f`/`F` suffix, and the leading
/// `-` that negative literal *patterns* fold into their span.
/// Whether `raw` is an integer literal that reads back as exactly `n`.
///
/// Accepts the three bases the lexer accepts and the `_` separator, and
/// re-parses rather than trusting the shape: a span that is not a literal at
/// all, or one whose digits overflow, falls through to the decimal value.
fn int_text_matches(raw: &str, n: i64) -> bool {
    let body = raw.strip_prefix('-').unwrap_or(raw);
    let (digits, radix) = match body.get(..2) {
        Some("0x") | Some("0X") => (&body[2..], 16),
        Some("0b") | Some("0B") => (&body[2..], 2),
        _ => (body, 10),
    };
    // A separator may sit between digits but not at either end, which is
    // also what the lexer accepts.
    if digits.starts_with('_') || digits.ends_with('_') {
        return false;
    }
    let cleaned: String = digits.chars().filter(|&c| c != '_').collect();
    if cleaned.is_empty() || !cleaned.chars().all(|c| c.is_digit(radix)) {
        return false;
    }
    let Ok(parsed) = i64::from_str_radix(&cleaned, radix) else {
        return false;
    };
    let parsed = if body.len() < raw.len() {
        -parsed
    } else {
        parsed
    };
    parsed == n
}

fn float_text_matches(raw: &str, f: f64) -> bool {
    let body = raw
        .strip_suffix('f')
        .or_else(|| raw.strip_suffix('F'))
        .unwrap_or(raw);
    let digits = body.strip_prefix('-').unwrap_or(body);
    // An exponent is split off first: it carries a sign of its own, so
    // `1.5e-3` would otherwise fail the mantissa's digits-and-one-dot test
    // and be reprinted as its expansion, losing the spelling the author
    // chose exactly where that spelling matters most.
    let (mantissa, exponent) = match digits.find(['e', 'E']) {
        Some(i) => (&digits[..i], Some(&digits[i + 1..])),
        None => (digits, None),
    };
    let mantissa_ok = mantissa.chars().any(|c| c.is_ascii_digit())
        && mantissa.chars().all(|c| c.is_ascii_digit() || c == '.')
        && mantissa.chars().filter(|&c| c == '.').count() <= 1;
    let exponent_ok = match exponent {
        None => true,
        Some(e) => {
            let e = e.strip_prefix(['+', '-']).unwrap_or(e);
            !e.is_empty() && e.chars().all(|c| c.is_ascii_digit())
        }
    };
    mantissa_ok && exponent_ok && matches!(body.parse::<f64>(), Ok(v) if v == f)
}

/// Render an `f64` so it always reads back as a float (i.e. `1.0` rather
/// than `1`) and round-trips through `parse::<f64>()` losslessly for
/// finite values.
///
/// Only a fallback: [`Printer::float_lit`] prefers the author's own text.
fn format_float(f: f64) -> String {
    if !f.is_finite() {
        // Saule has no syntax for these; keep something readable.
        return format!("{f}");
    }
    let s = format!("{f}");
    if s.contains('.') || s.contains('e') || s.contains('E') {
        s
    } else {
        format!("{s}.0")
    }
}

/// Render `s` as a string literal, using `preferred` as the delimiter when the
/// caller knows which one the source had.
///
/// With no preference the rule is whichever needs the fewest backslashes:
/// double quotes normally, single quotes only when the text contains a `"` and
/// no `'`, so a synthesised `he said "hi"` still comes out readable.
fn quote_str_with(s: &str, preferred: Option<char>) -> String {
    let quote = preferred.unwrap_or(if s.contains('"') && !s.contains('\'') {
        '\''
    } else {
        '"'
    });

    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            // Everything else that would be *invisible in source* is escaped,
            // now that `\x` and `\u` exist to escape it with. A raw control
            // byte or a zero-width character written through as itself is a
            // file nobody can read or review — and for a while this did
            // exactly that, because the lexer had no hex escape to use and a
            // literal `\x00` would not have lexed.
            c if needs_escaping(c) => out.push_str(&escape_of(c)),
            c => out.push(c),
        }
    }
    out.push(quote);
    // A `${` in the text is a `$` and a `{`, not a value.
    out.replace("${", "\\${")
}

/// Characters a formatter must not write through as themselves: they would
/// be invisible, or indistinguishable from an ordinary space, in the source
/// it produces.
///
/// Printable characters are *not* on this list, so `"\x41"` is reformatted
/// to `"A"`. The value is identical and the result is what a reader wants;
/// the spelling only earns preservation where the character cannot be seen.
fn needs_escaping(c: char) -> bool {
    matches!(c,
        // C0 and C1 controls, and DEL.
        '\u{1}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}'..='\u{9f}'
        // Soft hyphen, the zero-width and bidi family, line/paragraph
        // separators, word joiner, and the byte-order mark.
        | '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}' | '\u{2029}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// The shortest escape that reproduces `c`: `\xHH` while two hex digits are
/// enough, `\u{...}` beyond that.
fn escape_of(c: char) -> String {
    let n = c as u32;
    if n <= 0xFF {
        format!("\\x{n:02x}")
    } else {
        format!("\\u{{{n:x}}}")
    }
}

/// Whether a single-param lambda came from the `name => expr` shortcut
/// (no type annotation, no return type, default-`any`). Matches the
/// parser's reconstruction so re-parsing produces the same AST.
fn is_bare_arrow_param(params: &[Param], return_ty: &Option<Type>) -> bool {
    if return_ty.is_some() || params.len() != 1 {
        return false;
    }
    let p = &params[0];
    !p.variadic && p.default.is_none() && matches!(&p.ty, Type::Named(n) if n == "any")
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Byte offset where a table entry starts in the source — used by the
/// formatter to detect a user-introduced line break between two entries
/// so the multi-line layout sticks.
fn entry_start(entry: &TableEntry) -> usize {
    match entry {
        TableEntry::Positional(e) => e.span.start,
        TableEntry::Field { key, .. } => key.span.start,
    }
}

/// Byte offset where a table entry ends in the source.
fn entry_end(entry: &TableEntry) -> usize {
    match entry {
        TableEntry::Positional(e) => e.span.end,
        TableEntry::Field { value, .. } => value.span.end,
    }
}

/// Whether two adjacent top-level statements should be separated by a
/// blank line. Declarations get breathing room; tight runs of locals or
/// expression statements stay compact. Consecutive `import` statements
/// are an exception — they read as a single block and stay packed.
fn needs_top_separator(prev: &Stmt, next: &Stmt) -> bool {
    let p_is_import = matches!(prev, Stmt::Decl(d) if matches!(d.value, Decl::Import { .. }));
    let n_is_import = matches!(next, Stmt::Decl(d) if matches!(d.value, Decl::Import { .. }));
    if p_is_import && n_is_import {
        return false;
    }
    // Module variables read as a block of constants, like a run of imports:
    // keep consecutive ones together and let the author's own blank lines
    // group them.
    let p_is_var = matches!(prev, Stmt::Decl(d) if matches!(d.value, Decl::Variable { .. }));
    let n_is_var = matches!(next, Stmt::Decl(d) if matches!(d.value, Decl::Variable { .. }));
    if p_is_var && n_is_var {
        return false;
    }
    // So do `type` aliases: each is one line, and a module's few read as a
    // glossary.
    let p_is_alias = matches!(prev, Stmt::Decl(d) if matches!(d.value, Decl::TypeAlias { .. }));
    let n_is_alias = matches!(next, Stmt::Decl(d) if matches!(d.value, Decl::TypeAlias { .. }));
    if p_is_alias && n_is_alias {
        return false;
    }
    let p_is_decl = matches!(prev, Stmt::Decl(_));
    let n_is_decl = matches!(next, Stmt::Decl(_));
    p_is_decl || n_is_decl
}

/// Byte offset of the first character on the line that contains `pos`.
/// Walks backwards in `source` to find the previous `\n`; returns
/// `pos` itself when out of range. Used at block entry to anchor
/// `last_pos` so a comment placed right under a header doesn't get
/// charged for the newlines above the header.
fn line_start_in_source(source: &str, pos: usize) -> usize {
    if pos > source.len() {
        return source.len();
    }
    source[..pos].rfind('\n').map(|n| n + 1).unwrap_or(0)
}

/// The byte offset where the next chunk of an `if … elseif … else … end`
/// starts. Used as the body-block ceiling when draining comments so they
/// don't escape past the `elseif` / `else` keyword.
fn next_if_chunk_start(
    remaining_elseifs: &[(Spanned<Expr>, Vec<Spanned<Stmt>>)],
    else_block: &Option<Vec<Spanned<Stmt>>>,
    fallback: usize,
) -> usize {
    if let Some((cond, _)) = remaining_elseifs.first() {
        return cond.span.start;
    }
    if let Some(eb) = else_block
        && let Some(first) = eb.first()
    {
        return first.span.start;
    }
    fallback
}
