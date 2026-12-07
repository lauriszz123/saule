//! Parsing a buffer mid-keystroke.
//!
//! A sentinel identifier is spliced in at the cursor so the
//! incomplete expression parses; everything downstream then works on
//! a real AST and strips the sentinel back out.

use saule_ast::{Module, Type};
use saule_parser::PriorShape;

/// Identifier spliced in at the caret. Deliberately unlikely to collide with
/// real user code.
pub(crate) const SENTINEL: &str = "__saule_completion__";

/// Whether a path segment can appear in an unquoted import (`import x from
/// a.b.c`), where each segment has to look like an identifier.
pub(crate) fn is_ident_segment(seg: &str) -> bool {
    !seg.is_empty() && seg.chars().all(|c| c == '_' || c.is_alphanumeric())
}

/// How many blocks we're willing to close for the author.
pub(crate) const MAX_REPAIR: usize = 8;

/// A tree for the buffer, however far from valid it currently is.
///
/// Three tiers, best-shaped tree first:
///
/// 1. **As written.** Nothing to repair.
/// 2. **With the missing `end`s appended.** Code is written top-down, so the
///    `end` closing the declaration the caret sits in usually hasn't been
///    typed yet. Adding them back yields a tree that is *correct*, not merely
///    recovered — worth trying before anything guesses.
/// 3. **Recovered.** `parse_recover` always produces a tree, holes and all,
///    which covers the cases appending `end`s cannot: a broken line above the
///    caret, a stray token, a half-written type.
///
/// Only tier 1 can fire on valid input, so this can add suggestions but never
/// change existing ones.
///
/// `prior` is the document's last clean shape, which tier 3 uses to untangle
/// a forgotten `end`; `None` falls back to indentation alone.
pub(crate) fn parse_tolerant(src: &str, prior: Option<&PriorShape>) -> Option<Module> {
    if let Some(m) = crate::syntax::strict(src) {
        return Some(m);
    }
    let mut patched = src.to_string();
    for _ in 0..MAX_REPAIR {
        patched.push_str("\nend");
        if let Some(m) = crate::syntax::strict(&patched) {
            return Some(m);
        }
    }
    Some(crate::syntax::tolerant_with_prior(src, prior))
}

/// Replace the identifier under the caret with [`SENTINEL`], returning the
/// patched source and the text the user had typed.
///
/// The whole identifier goes, the part after the caret too. With the caret
/// in `e.|message`, or in `pri|ntln`, what is being completed is that word,
/// and an editor that accepts an item writes it over the word. Leaving the
/// rest in place glued it to the sentinel, which made a name that is not the
/// sentinel: the walk found nothing to answer, and a completion asked for
/// anywhere but the end of a word came back empty.
///
/// A keyword with the caret before its first letter is not under the caret,
/// it is what comes next (`|end`, with a name about to be typed on that
/// line), and removing it would take a block's close with it. It stays, a
/// space apart from the sentinel.
pub(crate) fn splice_sentinel(source: &str, offset: usize) -> Option<(String, String)> {
    let before = source.get(..offset)?;
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| !(*c == '_' || c.is_alphanumeric()))
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let prefix = before[start..].to_string();

    let mut patched = String::with_capacity(source.len() + SENTINEL.len());
    patched.push_str(&source[..start]);
    patched.push_str(SENTINEL);
    let after = &source[offset..];
    let rest = after
        .find(|c: char| !(c == '_' || c.is_alphanumeric()))
        .unwrap_or(after.len());
    if prefix.is_empty() && saule_lexer::KEYWORDS.contains(&&after[..rest]) {
        patched.push(' ');
        patched.push_str(after);
    } else {
        patched.push_str(&after[rest..]);
    }
    Some((patched, prefix))
}

/// The keyword the caret's line is waiting for, with the label to show it
/// under — or `None` when the line isn't waiting for one.
///
/// These are the positions the tree cannot answer, and they are all the same
/// shape: a construct whose *next* keyword hasn't been typed, so the parser
/// has already recovered past it and the sentinel has landed somewhere that
/// looks identical to the keyword having been there all along.
/// `class Foo ext…` reads as a malformed class member; `case P th…` and
/// `if c th…` read as the body having started. Nothing in the tree separates
/// those from the real thing — the line the caret sits on does.
///
/// Only the keywords are decided here. What comes *after* one of them
/// (`extends Ent…`, `case Col…`) is a real position with a real node, and
/// stays with the walk.
pub(crate) fn line_keywords(
    source: &str,
    offset: usize,
) -> Option<(Vec<&'static str>, &'static str)> {
    let line = caret_line(source, offset)?;

    // The identifier under the caret is still being typed; everything before
    // it is what the author has committed to. Cut at the same boundary
    // [`splice_sentinel`] uses — the trailing run of identifier characters —
    // rather than at whitespace, so the two agree about where the partial
    // token starts even when it sits flush against what precedes it.
    // Dropping a whole whitespace-word instead swallowed the operator in
    // `at >#self.li`, leaving a condition that looked complete.
    let committed = line.trim_end_matches(|c: char| c == '_' || c.is_alphanumeric());
    let words: Vec<&str> = committed.split_whitespace().collect();

    if let Some(kws) = header_keywords(&words) {
        return Some((kws, "class header"));
    }
    if let Some(kws) = import_keywords(&words) {
        return Some((kws, "import"));
    }
    // From the *last* opener on the line, so a one-line `match c case P …`
    // is read as the arm it ends in rather than the match it starts with.
    let tail = words
        .iter()
        .rposition(|w| matches!(*w, "case" | "if" | "elseif" | "while" | "for"))
        .map(|i| &words[i..])?;
    match tail.first() {
        Some(&"case") => arm_keywords(tail).map(|k| (k, "match arm")),
        Some(&"while") | Some(&"for") => loop_keywords(tail).map(|k| (k, "loop header")),
        _ => condition_keywords(tail).map(|k| (k, "condition")),
    }
}

/// The keyword an import line is waiting for: `import` after `from path`,
/// and `as` after the module of `import path` or a name in `from path import
/// A`. A line still choosing its module or its names is the tree's to answer.
fn import_keywords(words: &[&str]) -> Option<Vec<&'static str>> {
    let words = match words.first() {
        Some(&"export") => &words[1..],
        _ => words,
    };
    match words {
        ["from", _path] => Some(vec!["import"]),
        ["import", _path] => Some(vec!["as"]),
        ["from", _path, "import", .., last]
            if !last.ends_with(',') && !matches!(*last, "import" | "as" | "*") =>
        {
            Some(vec!["as"])
        }
        _ => None,
    }
}

/// The caret's line, with strings and a trailing comment removed, or `None`
/// when the caret is somewhere no keyword can be suggested.
///
/// Quoted text is masked rather than dropped so a `"then"` inside a string
/// can't be mistaken for the keyword, and so brackets inside one don't
/// unbalance the count. An unclosed bracket means the caret is inside a
/// sub-expression — a payload pattern, a parenthesised condition — where the
/// construct's own next keyword is not what comes next.
///
/// The mask is an identifier character rather than a space, so the literal
/// still reads as *one word*: it is an operand, and blanking it to spaces
/// left `if s == "x" ` looking like a condition that still owed its
/// right-hand side. `--` inside a literal is masked out with everything
/// else, so a string mentioning one is not mistaken for a comment either.
fn caret_line(source: &str, offset: usize) -> Option<String> {
    const MASK: char = '_';
    let before = source.get(..offset)?;
    let raw = &before[before.rfind('\n').map(|i| i + 1).unwrap_or(0)..];

    let mut out = String::with_capacity(raw.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in raw.chars() {
        match quote {
            Some(q) => {
                out.push(MASK);
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                out.push(MASK);
            }
            None => out.push(c),
        }
    }
    // Inside an unterminated string there is no keyword position at all.
    if quote.is_some() {
        return None;
    }
    // A `--` before the caret puts the caret *inside* the comment, where
    // nothing is being written but prose.
    if out.contains("--") {
        return None;
    }

    let opens = out.chars().filter(|c| "([{".contains(*c)).count();
    let closes = out.chars().filter(|c| ")]}".contains(*c)).count();
    if opens != closes {
        return None;
    }
    Some(out)
}

/// `class Foo <caret>` / `interface Bar <caret>` — the header keywords not
/// yet written.
fn header_keywords(words: &[&str]) -> Option<Vec<&'static str>> {
    let mut words = words;
    if words.first() == Some(&"export") {
        words = &words[1..];
    }
    let is_class = match words.first() {
        Some(&"class") => true,
        Some(&"interface") => false,
        _ => return None,
    };

    // The name has to be there already — in `class F…` the author is
    // inventing it, and no suggestion can help with that.
    let name = words.get(1)?;
    // An unclosed generic list means the caret is naming a type parameter.
    if name.matches('<').count() != name.matches('>').count() {
        return None;
    }

    let rest = &words[2..];
    let has = |kw: &str| rest.contains(&kw);
    // Straight after `extends` / `implements` / a comma a *type* is wanted.
    if rest
        .last()
        .is_some_and(|w| *w == "extends" || *w == "implements" || w.ends_with(','))
    {
        return None;
    }

    let mut out = Vec::new();
    // `extends` comes first in the header, so once `implements` is written
    // there is no longer a place to put it.
    if !has("extends") && !has("implements") {
        out.push("extends");
    }
    if is_class && !has("implements") {
        out.push("implements");
    }
    (!out.is_empty()).then_some(out)
}

/// `case <pattern> <caret>` — a guard, or the body. Both are still open
/// until one of them is written.
fn arm_keywords(words: &[&str]) -> Option<Vec<&'static str>> {
    // The pattern has to be finished. `case <caret>` and `case Colour.<caret>`
    // are pattern positions, which the walk answers with real variants.
    if words.len() < 2 {
        return None;
    }
    // Past `then` the arm's body has started, and neither keyword has a
    // second place to go.
    if words.contains(&"then") {
        return None;
    }
    // `when <caret>`, and any later point in the guard where an operand is
    // still owed, want the expression rather than a keyword.
    if owes_operand(words) {
        return None;
    }
    match words.last() {
        // A guard is already written, so only the body is still to come.
        _ if words.contains(&"when") => Some(vec!["then"]),
        _ => Some(vec!["when", "then"]),
    }
}

/// `while <cond> <caret>` / `for <binding> in <iter> <caret>` — the `do` that
/// opens the loop body.
///
/// A loop header only reaches its `do` once it is complete, and the two
/// `for` forms complete differently: `for v in iter` needs its `in`, and the
/// numeric `for i = from, to` needs the comma that separates the bounds.
/// Until then the author is still writing the header, and `do` is not what
/// comes next — though for a `for` that has named its variables and
/// committed to neither form, `in` is.
///
/// The *other* `do` — the one opening a trailing block, `Canvas() do … end` —
/// is not offered here. Whether a call can take one depends on the callee's
/// last parameter being a function, which is a question for the registries
/// rather than for the line.
fn loop_keywords(words: &[&str]) -> Option<Vec<&'static str>> {
    // Past `do` the body has started.
    if words.contains(&"do") {
        return None;
    }
    // Something has to have been written to loop over.
    if words.len() < 2 {
        return None;
    }
    // A dangling `in` / `=` / `,` means the next thing is an expression, and
    // a dangling `:` means the next thing is the loop variable's type.
    if owes_operand(words) {
        return None;
    }
    if words[0] == "for" {
        let numeric = words.iter().any(|w| w.contains('='));
        let for_in = words.contains(&"in");
        // Neither form has committed yet: the variables are named, so what
        // comes next is the `in` that says what to loop over. (`= from, to`
        // is the other way through, but that is punctuation rather than a
        // word, and nothing to suggest.)
        if !numeric && !for_in {
            return Some(vec!["in"]);
        }
        // `for i = 1 <caret>` still owes its upper bound.
        if numeric && !words.iter().any(|w| w.contains(',')) {
            return None;
        }
    }
    Some(vec!["do"])
}

/// `if <cond> <caret>` / `elseif <cond> <caret>` — the `then` that opens the
/// branch. `when` has no place here: it guards a match arm, nothing else.
fn condition_keywords(words: &[&str]) -> Option<Vec<&'static str>> {
    // The condition has to be there, and `then` not already written.
    if words.len() < 2 || words.contains(&"then") {
        return None;
    }
    // A condition still owing an operand isn't finished, so `then` is not
    // what comes next: `if at < 1 or at > #self.li…` is a *member* position
    // that happens to sit on an `if` line.
    if owes_operand(words) {
        return None;
    }
    Some(vec!["then"])
}

/// Words after which an expression is still owed, so whatever the caret is
/// on is an operand rather than the enclosing construct's next keyword.
///
/// Every binary and prefix operator the lexer knows, plus the punctuation
/// that separates or introduces an operand. `..` is here as concatenation;
/// so is `:`, which introduces a loop variable's type rather than a value,
/// and is a position with a real node either way.
const OPERAND_OWED_AFTER: &[&str] = &[
    "and", "or", "not", "in", "when", "+", "-", "*", "/", "%", "^", "..", "&", "|", "~", "<<",
    ">>", "==", "!=", "<", "<=", ">", ">=", "=", "#",
];

/// Whether the last word the author has committed to leaves an operand
/// outstanding.
///
/// This is what separates "the caret is writing this construct's keyword"
/// from "the caret is writing a value inside it". Two operands cannot sit
/// side by side, so a bare word after a *complete* operand can only be the
/// keyword — but a word after an operator is the operand that operator is
/// waiting for, and belongs to the tree walk, which resolves it against
/// real scope. Getting this wrong is not a missing keyword but a silent
/// one: [`line_keywords`] answers the request alone, so a keyword claimed
/// here suppresses every member and value suggestion on the line.
fn owes_operand(words: &[&str]) -> bool {
    words.last().is_some_and(|w| {
        OPERAND_OWED_AFTER.contains(w)
            // A trailing operator written flush against its left operand
            // (`at >`, `n +`, `x =`) — the same position, spelled without
            // the space. A trailing `.` owes a *member* name, which is the
            // walk's answer (`case Colour.…`, `#self.…`), never a keyword.
            || w.ends_with(',')
            || w.ends_with(':')
            || w.chars().last().is_some_and(|c| "+-*/%^&|~<>=.".contains(c))
    })
}

// ─── what the caret can see ─────────────────────────────────────────────────

/// The names in a header list the author has already committed to.
pub(crate) fn without_sentinel(refs: &[saule_ast::TypeRef]) -> Vec<String> {
    refs.iter()
        .filter(|r| r.name != SENTINEL)
        .map(|r| r.name.clone())
        .collect()
}

pub(crate) fn type_mentions_sentinel(ty: &Type) -> bool {
    match ty {
        Type::Named(n) => n == SENTINEL,
        Type::Nullable(inner) => type_mentions_sentinel(inner),
        Type::Table { key, value } => {
            key.as_ref().is_some_and(|k| type_mentions_sentinel(k)) || type_mentions_sentinel(value)
        }
        Type::Tuple(items) => items.iter().any(type_mentions_sentinel),
        Type::Function { params, ret } => {
            params.iter().any(type_mentions_sentinel) || type_mentions_sentinel(ret)
        }
        Type::Generic(g) => g.name == SENTINEL || g.args.iter().any(type_mentions_sentinel),
    }
}

// ─── receiver inference ─────────────────────────────────────────────────────
