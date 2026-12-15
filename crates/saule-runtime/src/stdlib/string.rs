//! String standard library — exposed as the static class `String`.

use crate::fxhash::fxmap;
use std::cell::RefCell;
use std::rc::Rc;

use crate::native_packages::NativePackage;
use crate::prelude::Prelude;
use crate::stdlib::pattern;
use crate::stdlib::{expect_arity, expect_min_arity};
use crate::value::SauleStr;
use crate::value::{ClassObject, NativeClosure, TableObject, Value};

/// `from "string" import String`. Auto-prelude'd so bare
/// `String.format(…)` also works.
pub static STRING_PACKAGE: NativePackage = NativePackage {
    name: "string",
    version: saule_version::VERSION,
    install,
    exports: &["String"],
    register_sigs,
    builtins: empty_builtins,
    auto_prelude: true,
};

fn empty_builtins() -> saule_semantic::builtins::Builtins {
    saule_semantic::builtins::Builtins::default()
}

pub fn install(env: &Rc<RefCell<Prelude>>) {
    let mut static_fields = fxmap();
    static_fields.insert(
        "byte".to_string(),
        pure("String.byte", str_byte, str_byte_quick),
    );
    static_fields.insert("char".to_string(), native("String.char", str_char));
    static_fields.insert("format".to_string(), native("String.format", str_format));
    static_fields.insert(
        "len".to_string(),
        pure("String.len", str_len, str_len_quick),
    );
    static_fields.insert(
        "sub".to_string(),
        pure("String.sub", str_sub, str_sub_quick),
    );
    static_fields.insert("rep".to_string(), native("String.rep", str_rep));
    static_fields.insert("starts".to_string(), native("String.starts", str_starts));
    static_fields.insert("ends".to_string(), native("String.ends", str_ends));
    static_fields.insert("find".to_string(), native_multi("String.find", str_find));
    static_fields.insert("lower".to_string(), native("String.lower", str_lower));
    static_fields.insert("upper".to_string(), native("String.upper", str_upper));
    static_fields.insert("iter".to_string(), native("String.iter", str_iter));
    static_fields.insert("split".to_string(), native("String.split", str_split));
    static_fields.insert("join".to_string(), native("String.join", str_join));
    static_fields.insert("trim".to_string(), native("String.trim", str_trim));
    static_fields.insert(
        "trimStart".to_string(),
        native("String.trimStart", str_trim_start),
    );
    static_fields.insert(
        "trimEnd".to_string(),
        native("String.trimEnd", str_trim_end),
    );
    static_fields.insert("replace".to_string(), native("String.replace", str_replace));
    static_fields.insert(
        "contains".to_string(),
        native("String.contains", str_contains),
    );
    static_fields.insert(
        "indexOf".to_string(),
        native("String.indexOf", str_index_of),
    );
    static_fields.insert(
        "padStart".to_string(),
        native("String.padStart", str_pad_start),
    );
    static_fields.insert("padEnd".to_string(), native("String.padEnd", str_pad_end));
    static_fields.insert("match".to_string(), native("String.match", str_match));
    static_fields.insert("gmatch".to_string(), native("String.gmatch", str_gmatch));
    static_fields.insert("gsub".to_string(), native_multi("String.gsub", str_gsub));

    let class = ClassObject {
        interfaces: Vec::new(),
        name: "String".to_string(),
        parent: None,
        // Statics only — a stdlib namespace class is never instantiated.
        layout: Default::default(),
        methods: Default::default(),
        static_fields: RefCell::new(static_fields),
        slot_statics: None,
        static_methods: Default::default(),
    };
    env.borrow_mut()
        .define("String".to_string(), Value::Class(Rc::new(class)));
}

/// Register native signatures for the typechecker (lazy, via `sigs::lookup`).
pub fn register_sigs() {
    use crate::stdlib::sigs::{register, register_v, t_any, t_named, t_nullable};
    let s = || t_named("string");
    let i = || t_named("integer");
    let b = || t_named("boolean");
    let any = || t_named("any");
    register(
        "String.byte",
        vec![s(), t_nullable(i())],
        vec![t_nullable(i())],
    );
    // `char(...integer) -> string` — every arg must be an integer codepoint.
    register_v("String.char", vec![], i(), vec![s()]);
    // `format(fmt, ...)` — fmt is a string; rest can be anything (the spec
    // decides per-placeholder).
    register_v("String.format", vec![s()], any(), vec![s()]);
    register("String.len", vec![s()], vec![i()]);
    register("String.sub", vec![s(), i(), t_nullable(i())], vec![s()]);
    register("String.rep", vec![s(), i()], vec![s()]);
    register("String.starts", vec![s(), s()], vec![b()]);
    register("String.ends", vec![s(), s()], vec![b()]);
    register(
        "String.find",
        vec![s(), s(), t_nullable(i())],
        vec![t_nullable(i()), t_nullable(i())],
    );
    register("String.lower", vec![s()], vec![s()]);
    register("String.upper", vec![s()], vec![s()]);
    // `String.iter(s) -> fn(): (string?, integer?)` — step closure for
    // `for c, i in String.iter(s)`.
    use crate::stdlib::sigs::t_function;
    use saule_ast::Type;
    register(
        "String.iter",
        vec![s()],
        vec![t_function(
            vec![],
            Type::Tuple(vec![t_nullable(s()), t_nullable(i())]),
        )],
    );

    // ─── text manipulation ──────────────────────────────────────────────
    //
    // These are the plain-substring operations, and they stay literal on
    // purpose: `String.replace(s, ".", "-")` replaces full stops, not "any
    // character". When a pattern is wanted, `String.gsub` is the one that
    // reads `.` as a wildcard — the two are separate functions precisely so
    // that neither has a flag deciding which language its argument is in.

    use crate::stdlib::sigs::{register_g, t_table};
    // `split(s, sep) -> table<string>`. An empty separator splits into
    // characters rather than looping forever on a zero-width match.
    register("String.split", vec![s(), s()], vec![t_table(s())]);
    // `join(sep, parts) -> string`. Generic in the element type: the parts
    // are rendered the way `tostring` would, so a `table<integer>` joins
    // without being mapped through a conversion first.
    register_g(
        "String.join",
        vec!["V"],
        vec![s(), t_table(t_named("V"))],
        vec![s()],
    );
    register("String.trim", vec![s()], vec![s()]);
    register("String.trimStart", vec![s()], vec![s()]);
    register("String.trimEnd", vec![s()], vec![s()]);
    // `replace(s, from, to, limit?) -> string` — every occurrence by
    // default, at most `limit` when given.
    register(
        "String.replace",
        vec![s(), s(), s(), t_nullable(i())],
        vec![s()],
    );
    register("String.contains", vec![s(), s()], vec![b()]);
    // `indexOf(s, needle, from?) -> integer?` — the start index alone, for
    // when the caller doesn't want `String.find`'s second return. Nullable
    // because a miss is an ordinary outcome, not an error.
    register(
        "String.indexOf",
        vec![s(), s(), t_nullable(i())],
        vec![t_nullable(i())],
    );
    // `padStart(s, width, fill?) -> string` — `fill` defaults to a space.
    // A string already at or past `width` is returned unchanged.
    register(
        "String.padStart",
        vec![s(), i(), t_nullable(s())],
        vec![s()],
    );
    register("String.padEnd", vec![s(), i(), t_nullable(s())], vec![s()]);

    // ─── patterns ───────────────────────────────────────────────────────
    //
    // Each of the three has the return shape that fits how it is *called*,
    // which is why they are not uniform:
    //
    // `match` is called in a `local`, and a single binding against a
    // multi-return takes the whole tuple rather than its first element —
    // `local m = String.find(s, x)` gives `m` the type `(integer?, integer?)`.
    // So `match` returns one value: a table of the captures, or of the whole
    // match when the pattern declared none. That is also Lua's rule, typed.
    register(
        "String.match",
        vec![s(), s(), t_nullable(i())],
        vec![t_nullable(t_table(s()))],
    );
    // `gmatch` is called in a `for`, and a `for` *is* arity-flexible over a
    // tuple, so it can afford to return both without costing the common case
    // anything: `for word in String.gmatch(s, "%a+")` binds the whole match,
    // and `for word, caps in …` binds the captures too.
    register(
        "String.gmatch",
        vec![s(), s()],
        vec![t_function(
            vec![],
            Type::Tuple(vec![t_nullable(s()), t_nullable(t_table(s()))]),
        )],
    );
    // `gsub` returns the new string and how many substitutions were made,
    // destructured as `local out, n = …`, matching both Lua and the 2-tuple
    // `String.find` already returns.
    register(
        "String.gsub",
        vec![s(), s(), s(), t_nullable(i())],
        vec![s(), i()],
    );
    let _ = t_any;
}

fn native(name: &'static str, func: fn(&[Value]) -> Result<Value, String>) -> Value {
    Value::Native(Rc::new(crate::value::NativeFn::new(name, func)))
}

/// `String.format` itself, for a compiler to call a `${value:spec}` with
/// by constant, whatever the program has named `String`. One per thread,
/// so every format in a module shares one constant.
pub fn format_native() -> Value {
    thread_local! {
        static FORMAT: Value = native("String.format", str_format);
    }
    FORMAT.with(Value::clone)
}

/// A native that only works something out of its arguments, with its
/// shorter way in (`NativeFn::quick`): the three a scanner calls once per
/// character, `String.sub`, `String.byte` and `String.len`. The call
/// around each was most of what it cost.
fn pure(
    name: &'static str,
    func: fn(&[Value]) -> Result<Value, String>,
    quick: crate::value::QuickFn,
) -> Value {
    Value::Native(Rc::new(crate::value::NativeFn::pure(name, func, quick)))
}

/// Wrap a multi-return native function as a `NativeClosure` so the call
/// site can destructure `local a, b = f(...)`.
fn native_multi(name: &'static str, func: fn(&[Value]) -> Result<Vec<Value>, String>) -> Value {
    Value::NativeClosure(Rc::new(NativeClosure {
        name,
        func: Box::new(func),
        param_names: Vec::new(),
    }))
}

// ─── helpers ────────────────────────────────────────────────────────────────

/// Borrow a string argument.
///
/// Returns the `Rc`, not a copy of it. Cloning the `String` here meant every
/// `String.*` call allocated and memcpy'd its whole first argument before it
/// looked at the index it was asked about — so a loop scanning a 320k-char
/// document copied 320k bytes per character read, on top of whatever the
/// function itself did.
fn expect_string(name: &str, args: &[Value], idx: usize) -> Result<SauleStr, String> {
    match args.get(idx) {
        Some(Value::Str(s)) => Ok(s.clone()),
        Some(other) => Err(super::wrong_arg(name, idx, "a `string`", other)),
        None => Err(super::missing_arg(name, idx)),
    }
}

fn expect_int(name: &str, args: &[Value], idx: usize) -> Result<i64, String> {
    match args.get(idx) {
        Some(Value::Int(i)) => Ok(*i),
        Some(other) => Err(super::wrong_arg(name, idx, "an `integer`", other)),
        None => Err(super::missing_arg(name, idx)),
    }
}

// Lua-style 1-based index with negative-from-end. Clamps to `[1, len]`. The
// returned value is a 0-based byte offset suitable for slicing the `chars`
// vector (so it's "1-based char index minus 1").
fn resolve_index(i: i64, char_count: usize) -> usize {
    let n = char_count as i64;
    let idx = if i < 0 { n + i + 1 } else { i };
    if idx < 1 {
        0
    } else if idx > n {
        char_count
    } else {
        (idx - 1) as usize
    }
}

// ─── character indexing ─────────────────────────────────────────────────────

/// Number of characters in `s`, for a caller that has no `Rc` to memoise on.
///
/// Saule indexes strings by character, not byte, so this is the length every
/// `String.*` function resolves its arguments against. For an ASCII string —
/// which is nearly all of them — the byte length *is* the character count.
#[inline]
pub(crate) fn char_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.chars().count()
    }
}

thread_local! {
    /// One-entry memo of `(string, is_ascii, char_len)`.
    ///
    /// Character-indexed access into UTF-8 is O(n) unless the answer is
    /// already known, and for an immutable string the answer never changes.
    /// A loop that scans a document asks about the **same** string on every
    /// iteration, which is what kept such loops quadratic even after the
    /// per-call `Vec<char>` and the per-call `String` clone were gone: the
    /// `is_ascii` probe alone re-read 320k bytes twenty thousand times.
    ///
    /// The `Rc` is held, not just its address. Keeping the allocation alive
    /// is what makes pointer identity a sound key — a freed string cannot be
    /// replaced by a different one at the same address while the memo still
    /// refers to it. One entry is enough because the pattern this exists for
    /// is a loop over a single string; anything else simply misses and pays
    /// what it used to.
    static STR_MEMO: RefCell<Option<Memo>> = const { RefCell::new(None) };
}

/// What is remembered of the one long string a loop keeps returning to.
struct Memo {
    s: SauleStr,
    ascii: bool,
    /// Its length in characters.
    n: usize,
    /// Where every [`MARK`]th character starts, in bytes: made at the
    /// first positional read of a string that is not ASCII, so finding
    /// character `i` walks at most `MARK - 1` characters from the mark
    /// before it, not all `i` from the start.
    marks: Option<Vec<usize>>,
    /// Its characters, for the pattern functions: made at the first
    /// match against it, where each match decoded the whole string again.
    chars: Option<Rc<[char]>>,
}

/// How many characters apart [`Memo::marks`] are.
const MARK: usize = 64;

/// The longest string, in characters, whose decoded characters are kept
/// ([`Memo::chars`], four bytes each).
const KEEP_CHARS: usize = 1 << 20;

thread_local! {
    /// The 128 one-character ASCII strings, and the empty string, built once.
    ///
    /// Scanning text means producing one-character strings by the million —
    /// `String.sub(src, i, i)` is the inner loop of every tokeniser, parser
    /// and state machine written in the language. Allocating a fresh `String`
    /// for each one put `malloc`/`free` at ~15% of the JSON benchmark, with
    /// another ~19% in the `Value` clone and drop traffic around it.
    ///
    /// These are immutable and shared, so handing out a clone of the `Rc` is
    /// indistinguishable from a fresh allocation to every observer: Saule
    /// strings have no identity operator and no mutation. This is the same
    /// bargain Lua makes by interning its short strings.
    static ASCII_STRS: [SauleStr; 128] =
        std::array::from_fn(|i| SauleStr::new((i as u8 as char).to_string()));
    static EMPTY_STR: SauleStr = SauleStr::new(String::new());
}

/// The shared one-character string for ASCII byte `b`.
#[inline]
fn interned_ascii(b: u8) -> SauleStr {
    debug_assert!(b < 128);
    ASCII_STRS.with(|t| t[b as usize].clone())
}

/// Longest string worth interning.
///
/// Above this the hash costs more than the allocation it saves. Lua draws
/// the same line at 40 bytes; the exact figure matters less than having one.
const INTERN_MAX: usize = 32;

/// Cap on distinct interned strings.
///
/// The table holds strong references, so without a bound a program that
/// produces endless distinct short strings would retain every one. Past the
/// cap new strings are still returned, just not remembered — the table keeps
/// whatever it learned early, which for a scanner is the vocabulary it will
/// see for the rest of the run.
const INTERN_CAP: usize = 4096;

/// A table entry, keyed by its own text so a lookup needs no allocation.
struct Interned(SauleStr);

impl std::borrow::Borrow<str> for Interned {
    fn borrow(&self) -> &str {
        self.0.as_str()
    }
}
impl PartialEq for Interned {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl Eq for Interned {}
impl std::hash::Hash for Interned {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        // Must hash as the `str` it is looked up by, or `get(&str)` misses.
        self.0.as_str().hash(h);
    }
}

thread_local! {
    static INTERN: RefCell<std::collections::HashSet<Interned, crate::fxhash::FxBuildHasher>> =
        RefCell::new(std::collections::HashSet::default());
}

/// One canonical `Rc` per distinct short string.
///
/// **Deliberately not applied to everything that builds a string.** Interning
/// trades an allocation for a hash and a probe, which only pays when the text
/// recurs: measured over 20M creations, drawing from a small vocabulary is
/// 2.0x faster interned, while creating all-distinct strings is 34% *slower*.
/// So this is called from the places whose output repeats — slicing a token
/// out of a document, case-folding — and not from `..`, whose whole purpose
/// is building strings that did not exist before.
fn intern(s: &str) -> SauleStr {
    if s.len() > INTERN_MAX {
        return SauleStr::new(s.to_string());
    }
    INTERN.with(|t| {
        let mut t = t.borrow_mut();
        if let Some(hit) = t.get(s) {
            return hit.0.clone();
        }
        let rc = SauleStr::new(s.to_string());
        if t.len() < INTERN_CAP {
            t.insert(Interned(rc.clone()));
        }
        rc
    })
}

/// The shared empty string.
#[inline]
fn interned_empty() -> SauleStr {
    EMPTY_STR.with(SauleStr::clone)
}

/// `(is_ascii, char_len)` for `s`, computed once per string.
fn str_facts(s: &SauleStr) -> (bool, usize) {
    // ASCII, which the string itself remembers: a character is a byte.
    if s.ascii() {
        return (true, s.len());
    }
    // A short string is counted faster than it is remembered, and keeps
    // what was remembered of a long one in place: a loop over the words of
    // a long text asks about each word and about the text in turn.
    if s.len() <= 32 {
        let ascii = s.is_ascii();
        return (ascii, if ascii { s.len() } else { s.chars().count() });
    }
    STR_MEMO.with(|m| {
        let mut m = m.borrow_mut();
        if let Some(memo) = m.as_ref()
            && SauleStr::ptr_eq(&memo.s, s)
        {
            return (memo.ascii, memo.n);
        }
        let ascii = s.is_ascii();
        let n = if ascii { s.len() } else { s.chars().count() };
        *m = Some(Memo {
            s: s.clone(),
            ascii,
            n,
            marks: None,
            chars: None,
        });
        (ascii, n)
    })
}

/// Character count of `s`, memoised.
#[inline]
pub(crate) fn char_len_rc(s: &SauleStr) -> usize {
    str_facts(s).1
}

/// Byte offset of character index `ci` (0-based), clamped to `s.len()`.
///
/// The reason this exists at all: the obvious way to index a string by
/// character is `s.chars().collect::<Vec<char>>()[ci]`, and that allocates a
/// copy of the whole string **per call**. Every function here used to do it,
/// which made any loop that scans a string quadratic — 20k single-character
/// reads across a 320k-char document took 3.7s, against Lua's 0.01s.
///
/// A long string that is not ASCII is read from the mark before `ci`
/// ([`Memo::marks`]): scanning one a character at a time was quadratic.
#[inline]
fn byte_at(s: &SauleStr, ci: usize) -> usize {
    let (ascii, n) = str_facts(s);
    if ascii {
        return ci.min(s.len());
    }
    if ci >= n {
        return s.len();
    }
    let from = with_memo(s, |memo| {
        let marks = memo.marks.get_or_insert_with(|| {
            s.char_indices()
                .step_by(MARK)
                .map(|(b, _)| b)
                .collect()
        });
        marks[ci / MARK]
    });
    match from {
        Some(b) => s[b..]
            .char_indices()
            .nth(ci % MARK)
            .map_or(s.len(), |(o, _)| b + o),
        None => s.char_indices().nth(ci).map_or(s.len(), |(b, _)| b),
    }
}

/// `f` of what is remembered of `s`, where `s` is the string remembered
/// (a long one, just asked about: see [`str_facts`]).
fn with_memo<R>(s: &SauleStr, f: impl FnOnce(&mut Memo) -> R) -> Option<R> {
    if s.len() <= 32 {
        return None;
    }
    str_facts(s);
    STR_MEMO.with(|m| {
        let mut m = m.borrow_mut();
        m.as_mut()
            .filter(|memo| SauleStr::ptr_eq(&memo.s, s))
            .map(f)
    })
}

/// The characters of `s`, for a pattern: those remembered of a long string
/// a loop matches against again and again, else decoded for this call.
enum Decoded {
    Kept(Rc<[char]>),
    Now(Chars),
}

impl std::ops::Deref for Decoded {
    type Target = [char];
    fn deref(&self) -> &[char] {
        match self {
            Decoded::Kept(chars) => chars,
            Decoded::Now(chars) => chars,
        }
    }
}

fn decoded(s: &SauleStr) -> Decoded {
    if char_len_rc(s) <= KEEP_CHARS
        && let Some(chars) = with_memo(s, |memo| {
            memo.chars
                .get_or_insert_with(|| s.chars().collect())
                .clone()
        })
    {
        return Decoded::Kept(chars);
    }
    Decoded::Now(Chars::of(s))
}

// ─── functions ──────────────────────────────────────────────────────────────

fn str_byte(args: &[Value]) -> Result<Value, String> {
    expect_min_arity("String.byte", args, 1)?;
    let s = expect_string("String.byte", args, 0)?;
    let pos: i64 = if args.len() >= 2 {
        expect_int("String.byte", args, 1)?
    } else {
        1
    };
    if pos < 1 {
        return Ok(Value::Nil);
    }
    // ASCII indexes straight into the bytes; anything else decodes forward to
    // the requested character and stops there rather than to the end.
    if str_facts(&s).0 {
        return match s.as_bytes().get((pos as usize) - 1) {
            Some(b) => Ok(Value::Int(*b as i64)),
            None => Ok(Value::Nil),
        };
    }
    match s[byte_at(&s, pos as usize - 1)..].chars().next() {
        Some(c) => Ok(Value::Int(c as i64)),
        None => Ok(Value::Nil),
    }
}

fn str_char(args: &[Value]) -> Result<Value, String> {
    let mut out = String::with_capacity(args.len());
    for (i, arg) in args.iter().enumerate() {
        let code = match arg {
            Value::Int(n) => *n,
            other => {
                return Err(format!(
                    "{} — `String.char` builds a string from character codes, e.g. `String.char(72, 105)` is \"Hi\"",
                    super::wrong_arg("String.char", i, "an `integer` character code", other)
                ));
            }
        };
        let Some(c) = u32::try_from(code).ok().and_then(char::from_u32) else {
            return Err(format!(
                "String.char: code {code} at argument {} is not a valid character — \
                 a character code is a Unicode scalar value: 0 to 1114111, excluding 55296 to 57343",
                i + 1
            ));
        };
        out.push(c);
    }
    Ok(Value::Str(SauleStr::new(out)))
}

fn str_len(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.len", args, 1)?;
    let s = expect_string("String.len", args, 0)?;
    Ok(Value::Int(char_len_rc(&s) as i64))
}

fn str_sub(args: &[Value]) -> Result<Value, String> {
    expect_min_arity("String.sub", args, 2)?;
    let s = expect_string("String.sub", args, 0)?;
    let n = char_len_rc(&s) as i64;
    let i = expect_int("String.sub", args, 1)?;
    let j: i64 = if args.len() >= 3 {
        expect_int("String.sub", args, 2)?
    } else {
        n
    };

    // Resolve to 0-based [start, end) range with Lua semantics.
    let mut start = if i < 0 { (n + i + 1).max(1) } else { i.max(1) };
    let mut end = if j < 0 { n + j + 1 } else { j };
    if end > n {
        end = n;
    }
    if start < 1 {
        start = 1;
    }
    if start > end {
        return Ok(Value::Str(interned_empty()));
    }
    // Slice the original bytes rather than rebuilding from characters: the
    // range is already known to fall on character boundaries.
    let from = byte_at(&s, start as usize - 1);
    let to = byte_at(&s, end as usize);
    // `sub(s, i, i)` in a loop is how every hand-written scanner reads text,
    // and a fresh allocation per character is what made that pattern cost
    // more in malloc than in the VM. One-byte results come from the shared
    // table instead.
    if to == from + 1 {
        let b = s.as_bytes()[from];
        if b < 128 {
            return Ok(Value::Str(interned_ascii(b)));
        }
    }
    // Slices of a document repeat — the tokens of a text, the keywords and
    // punctuation of a source file — which is exactly the case interning
    // wins on.
    Ok(Value::Str(intern(&s[from..to])))
}

// ─── the shorter ways in ────────────────────────────────────────────────────
//
// Each answers what its function answers, and `None` where its function
// fails, which sends the call to the function for the failure
// (`NativeFn::quick`). The first branch of each is the call a scanner
// makes — a string, and positions that are integers — answered from the
// arguments where they are: the function proper takes a share of the
// string first, a reference count up and down again per character.
// Anything else is the function itself, its error let go of.
// `the_shorter_ways_in_answer_as_their_functions_do` holds each pair
// together.

fn str_sub_quick(args: &[Value]) -> Option<Value> {
    if let [Value::Str(s), Value::Int(i), Value::Int(j)] = args
        && 1 <= *i
        && *i <= *j
        && (*j as u64) <= s.len() as u64
        && s.ascii()
    {
        // Positions inside an ASCII string: the range is these bytes.
        let (from, to) = (*i as usize - 1, *j as usize);
        if to == from + 1 {
            return Some(Value::Str(interned_ascii(s.as_bytes()[from])));
        }
        return Some(Value::Str(intern(&s[from..to])));
    }
    str_sub(args).ok()
}

fn str_len_quick(args: &[Value]) -> Option<Value> {
    if let [Value::Str(s)] = args {
        return Some(Value::Int(char_len_rc(s) as i64));
    }
    str_len(args).ok()
}

fn str_byte_quick(args: &[Value]) -> Option<Value> {
    if let [Value::Str(s), Value::Int(pos)] = args
        && *pos >= 1
        && s.ascii()
    {
        return Some(match s.as_bytes().get(*pos as usize - 1) {
            Some(b) => Value::Int(*b as i64),
            None => Value::Nil,
        });
    }
    str_byte(args).ok()
}

fn str_rep(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.rep", args, 2)?;
    let s = expect_string("String.rep", args, 0)?;
    let n = expect_int("String.rep", args, 1)?;
    if n <= 0 {
        return Ok(Value::Str(SauleStr::new(String::new())));
    }
    Ok(Value::Str(SauleStr::new(s.repeat(n as usize))))
}

fn str_starts(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.starts", args, 2)?;
    let s = expect_string("String.starts", args, 0)?;
    let prefix = expect_string("String.starts", args, 1)?;
    Ok(Value::Bool(s.starts_with(prefix.as_str())))
}

fn str_ends(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.ends", args, 2)?;
    let s = expect_string("String.ends", args, 0)?;
    let suffix = expect_string("String.ends", args, 1)?;
    Ok(Value::Bool(s.ends_with(suffix.as_str())))
}

fn str_find(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("String.find", args, 2)?;
    let s = expect_string("String.find", args, 0)?;
    let pat = expect_string("String.find", args, 1)?;

    // 1-based char start index (Lua-style); default 1. Negative counts back
    // from the end.
    let init: i64 = if args.len() >= 3 {
        expect_int("String.find", args, 2)?
    } else {
        1
    };
    let start = resolve_index(init, char_len_rc(&s));

    // Search the tail in place. Collecting it into a fresh `String` copied the
    // haystack on every call, which is what made scanning loops quadratic.
    let hay = &s[byte_at(&s, start)..];
    let Some(byte_off) = hay.find(&*pat) else {
        return Ok(vec![Value::Nil]);
    };
    let char_off_in_hay = char_len(&hay[..byte_off]);
    let pat_len = char_len(&pat);
    let s_idx = (start + char_off_in_hay + 1) as i64;
    let e_idx = if pat_len == 0 {
        s_idx - 1
    } else {
        s_idx + pat_len as i64 - 1
    };
    Ok(vec![Value::Int(s_idx), Value::Int(e_idx)])
}

// (placeholder removed)
fn _unused_install_find() {}

fn str_lower(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.lower", args, 1)?;
    let s = expect_string("String.lower", args, 0)?;
    Ok(Value::Str(SauleStr::new(s.to_lowercase())))
}

fn str_upper(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.upper", args, 1)?;
    let s = expect_string("String.upper", args, 0)?;
    Ok(Value::Str(SauleStr::new(s.to_uppercase())))
}

// ─── iter: returns a NativeClosure yielding (char, index) per call ──────────

fn str_iter(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.iter", args, 1)?;
    let s = expect_string("String.iter", args, 0)?;
    let chars: Rc<Vec<char>> = Rc::new(s.chars().collect());
    let cursor = Rc::new(RefCell::new(0usize));
    let chars_for_closure = chars.clone();
    Ok(Value::NativeClosure(Rc::new(NativeClosure {
        name: "String.iter#step",
        func: Box::new(move |_args: &[Value]| {
            let mut i = cursor.borrow_mut();
            if *i >= chars_for_closure.len() {
                return Ok(vec![Value::Nil, Value::Nil]);
            }
            let c = chars_for_closure[*i];
            let idx = *i + 1;
            *i += 1;
            Ok(vec![
                Value::Str(SauleStr::new(c.to_string())),
                Value::Int(idx as i64),
            ])
        }),
        param_names: Vec::new(),
    })))
}

// ─── format: minimal printf-style ───────────────────────────────────────────
//
// Supports `%s`, `%d`, `%i`, `%f`, `%x`, `%X`, `%o`, `%c`, `%%`.
// Optional width/precision: `%5d`, `%.2f`, `%-10s`, `%05d`.

fn str_format(args: &[Value]) -> Result<Value, String> {
    Ok(Value::Str(SauleStr::new(format_args_impl(args)?)))
}

/// Shared formatter used by `String.format` and `printf`. Takes the same
/// argument shape: `args[0]` is the format string, `args[1..]` are the
/// substitutions.
pub(crate) fn format_args_impl(args: &[Value]) -> Result<String, String> {
    expect_min_arity("String.format", args, 1)?;
    let fmt = expect_string("String.format", args, 0)?;
    let mut out = String::with_capacity(fmt.len());
    let mut chars = fmt.chars().peekable();
    let mut arg_idx = 1usize;

    while let Some(ch) = chars.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        // Parse: %[-][0][width][.precision]<spec>
        let mut spec_flags = String::new();
        let mut spec_char: Option<char> = None;
        while let Some(&c) = chars.peek() {
            if matches!(c, '-' | '+' | '0' | ' ' | '#') {
                spec_flags.push(c);
                chars.next();
            } else {
                break;
            }
        }
        let mut width = String::new();
        while let Some(&c) = chars.peek()
            && c.is_ascii_digit()
        {
            width.push(c);
            chars.next();
        }
        let mut precision = String::new();
        if let Some(&'.') = chars.peek() {
            chars.next();
            while let Some(&c) = chars.peek()
                && c.is_ascii_digit()
            {
                precision.push(c);
                chars.next();
            }
        }
        if let Some(&c) = chars.peek() {
            spec_char = Some(c);
            chars.next();
        }
        let Some(spec) = spec_char else {
            return Err(
                "String.format: the format string ends with a lone `%` — write `%%` for a literal percent sign"
                    .to_string(),
            );
        };

        if spec == '%' {
            out.push('%');
            continue;
        }

        let arg = args.get(arg_idx).ok_or_else(|| {
            format!(
                "String.format: placeholder {} has no value to fill it — each `%` placeholder takes one argument after the format string; \
                 pass {} or remove the placeholder (`%%` is a literal percent sign)",
                arg_idx,
                if arg_idx == 1 { "one" } else { "another" }
            )
        })?;
        arg_idx += 1;

        let formatted = format_one(spec, &spec_flags, &width, &precision, arg)?;
        out.push_str(&formatted);
    }
    Ok(out)
}

fn format_one(
    spec: char,
    flags: &str,
    width: &str,
    precision: &str,
    arg: &Value,
) -> Result<String, String> {
    let width: Option<usize> = if width.is_empty() {
        None
    } else {
        width.parse().ok()
    };
    let precision: Option<usize> = if precision.is_empty() {
        None
    } else {
        precision.parse().ok()
    };
    let left_align = flags.contains('-');
    let zero_pad = flags.contains('0') && !left_align;
    let alternate = flags.contains('#');
    // What goes before a number that is not negative: `+` or a space.
    let plus = if flags.contains('+') {
        "+"
    } else if flags.contains(' ') {
        " "
    } else {
        ""
    };

    // A number is written as its sign, a prefix (`0x`), and its digits, so
    // that zero padding goes between the two, as C puts it: `-0005`.
    let (sign, prefix, digits) = match spec {
        's' => {
            // Rendered as `..` and `tostring` render it, so a class's
            // `toString` is called.
            let s = match arg {
                Value::Str(s) => (**s).clone(),
                other => crate::ops::display_value_native(other)?,
            };
            let s = if let Some(p) = precision {
                s.chars().take(p).collect::<String>()
            } else {
                s
            };
            ("", "", s)
        }
        'd' | 'i' => {
            let n = as_int(arg, spec)?;
            let sign = if n < 0 { "-" } else { plus };
            (sign, "", n.unsigned_abs().to_string())
        }
        'x' | 'X' | 'o' => {
            let n = as_int(arg, spec)?;
            let digits = match spec {
                'x' => format!("{n:x}"),
                'X' => format!("{n:X}"),
                _ => format!("{n:o}"),
            };
            let prefix = match spec {
                _ if !alternate || n == 0 => "",
                'x' => "0x",
                'X' => "0X",
                _ => "0",
            };
            ("", prefix, digits)
        }
        'c' => {
            let n = as_int(arg, spec)?;
            let Some(c) = u32::try_from(n).ok().and_then(char::from_u32) else {
                return Err(format!(
                    "String.format `%c`: {n} is not a valid character code — `%c` takes a Unicode scalar value: 0 to 1114111, excluding 55296 to 57343"
                ));
            };
            ("", "", c.to_string())
        }
        'f' | 'g' | 'e' => {
            let x = as_float(arg, spec)?;
            let sign = if x.is_sign_negative() && !x.is_nan() {
                "-"
            } else {
                plus
            };
            let x = x.abs();
            let digits = if x.is_nan() {
                "nan".to_string()
            } else if x.is_infinite() {
                "inf".to_string()
            } else {
                let p = precision.unwrap_or(6);
                match spec {
                    'f' => format!("{x:.p$}"),
                    'e' => c_exponent(x, p),
                    _ => c_general(x, p, alternate),
                }
            };
            (sign, "", digits)
        }
        other => {
            return Err(format!(
                "String.format: unknown placeholder `%{other}` — the placeholders are `%s` (any value), `%d`/`%i` (integer), \
                 `%f`/`%e`/`%g` (float), `%x`/`%X`/`%o` (hex/octal), `%c` (character) and `%%` (a literal `%`)"
            ));
        }
    };

    let len = sign.chars().count() + prefix.len() + digits.chars().count();
    let pad = width.map_or(0, |w| w.saturating_sub(len));
    let numeric = !matches!(spec, 's' | 'c');
    let finite = !(digits == "inf" || digits == "nan");
    let mut out = String::with_capacity(len + pad);
    if left_align {
        out.push_str(sign);
        out.push_str(prefix);
        out.push_str(&digits);
        out.extend(std::iter::repeat_n(' ', pad));
    } else if zero_pad && numeric && finite {
        out.push_str(sign);
        out.push_str(prefix);
        out.extend(std::iter::repeat_n('0', pad));
        out.push_str(&digits);
    } else {
        out.extend(std::iter::repeat_n(' ', pad));
        out.push_str(sign);
        out.push_str(prefix);
        out.push_str(&digits);
    }
    Ok(out)
}

/// `x` (not negative, finite) as C's `%.{p}e`: one digit, `p` places, and
/// an exponent with its sign and at least two digits, `1.2346e+09`.
fn c_exponent(x: f64, p: usize) -> String {
    let rust = format!("{x:.p$e}");
    let (mantissa, exponent) = rust.split_once('e').unwrap_or((&rust, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exponent.unsigned_abs())
}

/// `x` (not negative, finite) as C's `%.{p}g`: `p` significant digits, as
/// `%f` where the exponent is from -4 to below `p` and as `%e` otherwise,
/// with the noughts after the point left out unless `alternate` (`#`).
fn c_general(x: f64, p: usize, alternate: bool) -> String {
    let p = p.max(1);
    // The exponent `%e` would show, after rounding to `p` digits.
    let rounded = format!("{x:.*e}", p - 1);
    let exponent: i32 = rounded
        .split_once('e')
        .and_then(|(_, e)| e.parse().ok())
        .unwrap_or(0);
    let p_i = i32::try_from(p).unwrap_or(i32::MAX);
    let text = if exponent < -4 || exponent >= p_i {
        c_exponent(x, p - 1)
    } else {
        let places = usize::try_from(p_i - 1 - exponent).unwrap_or(0);
        format!("{x:.places$}")
    };
    if alternate {
        return text;
    }
    // Noughts after the point, and then the point, left out.
    let (number, exponent) = match text.split_once('e') {
        Some((m, e)) => (m.to_string(), format!("e{e}")),
        None => (text, String::new()),
    };
    let number = if number.contains('.') {
        number.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        number
    };
    format!("{number}{exponent}")
}

fn as_int(v: &Value, spec: char) -> Result<i64, String> {
    match v {
        Value::Int(i) => Ok(*i),
        Value::Float(f) => Ok(*f as i64),
        other => Err(format!(
            "String.format `%{spec}`: expected a number, got {} — `%{spec}` formats a number; use `%s` for any value",
            crate::error::a_type(other.type_name())
        )),
    }
}

fn as_float(v: &Value, spec: char) -> Result<f64, String> {
    match v {
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        other => Err(format!(
            "String.format `%{spec}`: expected a number, got {} — `%{spec}` formats a number; use `%s` for any value",
            crate::error::a_type(other.type_name())
        )),
    }
}

// ─── text manipulation ──────────────────────────────────────────────────────
//
// Plain-substring operations: `split` / `replace` / `trim` and friends, the
// things every text-handling program starts with, which without them are
// hand-written loops over `String.find` and `String.sub`.
//
// These are the literal-text versions and they stay that way. Lua's pattern
// language has since landed next door, as `String.match` / `gmatch` / `gsub`
// — a separate surface, which is the point: `String.replace(s, ".", "-")`
// replaces full stops, and neither function has a flag deciding which
// language its argument is written in.

// ─── patterns ───────────────────────────────────────────────────────────────
//
// The engine is in [`crate::stdlib::pattern`]; these three are the Saule
// surface over it. The pattern syntax, and the two places it departs from
// Lua's, are documented there and in `DOCS.md`.

thread_local! {
    /// Character buffers for decoding a subject, a pattern or a replacement,
    /// kept between calls. See [`Chars`].
    static CHAR_BUFS: RefCell<Vec<Vec<char>>> = const { RefCell::new(Vec::new()) };
}

/// A string decoded to `char`s in a buffer borrowed from [`CHAR_BUFS`] and
/// handed back when this is dropped.
///
/// The pattern engine works on characters, so `String.match` and
/// `String.gsub` decoded the subject and the pattern — and `gsub` the
/// replacement — into a fresh `Vec<char>` each, every call: an allocation and
/// a free apiece for text that is decoded and thrown away. Taking the buffer
/// out of the pool and putting it back makes a nested call safe too: it
/// finds the pool short and simply allocates.
struct Chars(Vec<char>);

impl Chars {
    fn of(s: &str) -> Chars {
        let mut buf = CHAR_BUFS
            .try_with(|p| p.borrow_mut().pop())
            .ok()
            .flatten()
            .unwrap_or_default();
        buf.clear();
        buf.extend(s.chars());
        Chars(buf)
    }
}

impl std::ops::Deref for Chars {
    type Target = [char];
    fn deref(&self) -> &[char] {
        &self.0
    }
}

impl Drop for Chars {
    fn drop(&mut self) {
        let buf = std::mem::take(&mut self.0);
        // Bounded both ways: one enormous subject is not kept resident, and
        // the pool never holds more than a call's worth of buffers.
        if buf.capacity() <= 1 << 16 {
            let _ = CHAR_BUFS.try_with(|p| {
                let mut p = p.borrow_mut();
                if p.len() < 4 {
                    p.push(buf);
                }
            });
        }
    }
}

/// `String.match(s, pat, init?) -> table<string>?`
///
/// `nil` when nothing matches. On a match, the captures — or a one-element
/// table holding the whole match when the pattern declared none, which is
/// Lua's rule that a pattern without parentheses captures itself.
///
/// Returning a table rather than a tuple is forced by how this gets called: a
/// single binding against a multi-return takes the whole tuple, so
/// `local m = String.match(s, p)` would hand back a `(string?, table?)` and
/// every caller would have to destructure to get at anything.
fn str_match(args: &[Value]) -> Result<Value, String> {
    expect_min_arity("String.match", args, 2)?;
    let s = expect_string("String.match", args, 0)?;
    let pat = expect_string("String.match", args, 1)?;
    let init: i64 = if args.len() >= 3 {
        expect_int("String.match", args, 2)?
    } else {
        1
    };

    // All ASCII: matched where it lies, a byte to a character.
    if both_ascii(&s, &pat) {
        let start = resolve_index(init, s.len());
        return Ok(match pattern::find(s.as_bytes(), pat.as_bytes(), start)? {
            None => Value::Nil,
            Some(m) => captures_table(&s, &m),
        });
    }

    let chars = decoded(&s);
    let pchars = Chars::of(&pat);
    let start = resolve_index(init, chars.len());

    match pattern::find(&chars, &pchars, start)? {
        None => Ok(Value::Nil),
        Some(m) => Ok(string_table(m.capture_texts(&chars))),
    }
}

/// `String.gmatch(s, pat) -> fn() -> (string?, table<string>?)`
///
/// A step closure over every match, for `for … in`. The tuple costs the
/// common case nothing — `for word in String.gmatch(s, "%a+")` binds the
/// whole match — while `for word, caps in …` also gets the captures.
///
/// A zero-width match advances by one character rather than looping forever,
/// which is what makes `String.gmatch(s, "%a*")` terminate.
///
/// An anchored pattern is refused. It can match in only one place, so
/// iterating it is a mistake somewhere — and the two things an implementation
/// could silently do instead are both worse. Lua reads the `^` as a literal
/// character, so `gmatch(s, "^a")` quietly yields nothing; yielding exactly
/// one match would quietly make the loop a no-op `if`. Saying so is better
/// than either.
fn str_gmatch(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.gmatch", args, 2)?;
    let s = expect_string("String.gmatch", args, 0)?;
    let pat = expect_string("String.gmatch", args, 1)?;
    if pat.starts_with('^') {
        return Err(
            "String.gmatch cannot loop over an anchored pattern — `^` matches in one place \
             only; use `String.match` for a single anchored match, or drop the `^`"
                .to_string(),
        );
    }

    // All ASCII: the step holds the two strings as they are and matches
    // their bytes, where the other way decodes both into buffers of its own.
    if both_ascii(&s, &pat) {
        let pos = std::cell::Cell::new(0usize);
        return Ok(Value::NativeClosure(Rc::new(NativeClosure {
            name: "String.gmatch#step",
            func: Box::new(move |_args: &[Value]| {
                let at = pos.get();
                if at > s.len() {
                    return Ok(vec![Value::Nil, Value::Nil]);
                }
                match pattern::find(s.as_bytes(), pat.as_bytes(), at)? {
                    None => {
                        // Park past the end so a loop that keeps calling stays done.
                        pos.set(s.len() + 1);
                        Ok(vec![Value::Nil, Value::Nil])
                    }
                    Some(m) => {
                        pos.set(if m.end == m.start { m.end + 1 } else { m.end });
                        let whole = Value::Str(SauleStr::new(s[m.start..m.end].to_owned()));
                        // With no captures the table holds the whole match:
                        // the same string, not a second copy of it.
                        let captures = if m.captures.is_empty() {
                            table_of(vec![whole.clone()])
                        } else {
                            captures_table(&s, &m)
                        };
                        Ok(vec![whole, captures])
                    }
                }
            }),
            param_names: Vec::new(),
        })));
    }

    let chars: Rc<Vec<char>> = Rc::new(s.chars().collect());
    let pchars: Rc<Vec<char>> = Rc::new(pat.chars().collect());
    let cursor = Rc::new(RefCell::new(0usize));

    Ok(Value::NativeClosure(Rc::new(NativeClosure {
        name: "String.gmatch#step",
        func: Box::new(move |_args: &[Value]| {
            let mut pos = cursor.borrow_mut();
            if *pos > chars.len() {
                return Ok(vec![Value::Nil, Value::Nil]);
            }
            match pattern::find(&chars, &pchars, *pos)? {
                None => {
                    // Park past the end so a loop that keeps calling stays done.
                    *pos = chars.len() + 1;
                    Ok(vec![Value::Nil, Value::Nil])
                }
                Some(m) => {
                    *pos = if m.end == m.start { m.end + 1 } else { m.end };
                    let whole: String = chars[m.start..m.end].iter().collect();
                    Ok(vec![
                        Value::Str(SauleStr::new(whole)),
                        string_table(m.capture_texts(&chars)),
                    ])
                }
            }
        }),
        param_names: Vec::new(),
    })))
}

/// `String.gsub(s, pat, repl, limit?) -> (string, integer)`
///
/// The rewritten string and how many substitutions were made. `repl` is a
/// template: `%1`–`%9` insert a capture, `%0` the whole match, `%%` a literal
/// percent.
///
/// `limit` caps the number of substitutions; without it every match is
/// replaced. A zero-width match advances by one character, so
/// `String.gsub(s, "x*", "-")` terminates.
fn str_gsub(args: &[Value]) -> Result<Vec<Value>, String> {
    expect_min_arity("String.gsub", args, 3)?;
    let s = expect_string("String.gsub", args, 0)?;
    let pat = expect_string("String.gsub", args, 1)?;
    let repl = expect_string("String.gsub", args, 2)?;
    let limit = if args.len() >= 4 {
        let n = expect_int("String.gsub", args, 3)?;
        if n < 0 {
            return Err(format!(
                "String.gsub limit cannot be negative, got {n} — the limit is how many matches to replace; \
                 pass 0 or more, or leave it out to replace every match"
            ));
        }
        Some(n as usize)
    } else {
        None
    };

    // All ASCII: matched as bytes, and what is kept of the subject is
    // copied across a run at a time. The replacement is text either way.
    if both_ascii(&s, &pat) {
        return gsub_ascii(&s, &pat, &repl, limit);
    }

    let chars = Chars::of(&s);
    let pchars = Chars::of(&pat);
    let rchars = Chars::of(&repl);
    // `^` anchors to the start of the subject, so there is at most one match
    // to make. Without this the loop would re-anchor at each new position and
    // `gsub("aaa", "^a", "b")` would replace all three.
    let anchored = pattern::is_anchored(&pchars);

    let mut out = String::with_capacity(s.len());
    let mut pos = 0usize;
    let mut count = 0usize;

    while limit.is_none_or(|l| count < l) {
        let Some(m) = pattern::find(&chars, &pchars, pos)? else {
            break;
        };
        out.extend(&chars[pos..m.start]);
        pattern::expand_replacement_into(&rchars, &chars, &m, &mut out)?;
        count += 1;

        if anchored {
            pos = m.end;
            break;
        }

        if m.end == m.start {
            // Zero-width: emit the character we are standing on and step over
            // it, or stop if there is none left.
            if m.end >= chars.len() {
                pos = m.end;
                break;
            }
            out.push(chars[m.end]);
            pos = m.end + 1;
        } else {
            pos = m.end;
        }
    }

    out.extend(&chars[pos.min(chars.len())..]);
    Ok(vec![
        Value::Str(SauleStr::new(out)),
        Value::Int(count as i64),
    ])
}

/// [`str_gsub`] for a subject and a pattern that are all ASCII: the same
/// loop over bytes, which are that text's characters.
fn gsub_ascii(s: &str, pat: &str, repl: &str, limit: Option<usize>) -> Result<Vec<Value>, String> {
    let (src, p) = (s.as_bytes(), pat.as_bytes());
    let anchored = pattern::is_anchored(p);

    let mut out = String::with_capacity(s.len());
    let mut pos = 0usize;
    let mut count = 0usize;

    while limit.is_none_or(|l| count < l) {
        let Some(m) = pattern::find(src, p, pos)? else {
            break;
        };
        out.push_str(&s[pos..m.start]);
        pattern::expand_replacement_ascii(repl, s, &m, &mut out)?;
        count += 1;

        if anchored {
            pos = m.end;
            break;
        }

        if m.end == m.start {
            // Zero-width: as in `str_gsub`.
            if m.end >= src.len() {
                pos = m.end;
                break;
            }
            out.push(src[m.end] as char);
            pos = m.end + 1;
        } else {
            pos = m.end;
        }
    }

    out.push_str(&s[pos.min(s.len())..]);
    Ok(vec![
        Value::Str(SauleStr::new(out)),
        Value::Int(count as i64),
    ])
}

/// Whether a subject and a pattern are both ASCII, and so matched as the
/// bytes they are (`pattern`'s module docs). The subject's answer is
/// remembered with its length, for the loop that matches one long string
/// again and again; a pattern is short.
#[inline]
fn both_ascii(s: &SauleStr, pat: &str) -> bool {
    // A short subject is looked at faster than it is remembered.
    pat.is_ascii() && if s.len() <= 128 { s.is_ascii() } else { str_facts(s).0 }
}

/// The captures of `m` in the ASCII subject `s` as a `table<string>`, or
/// the whole match when the pattern had none: what
/// [`pattern::Match::capture_texts`] gives, made straight into values.
fn captures_table(s: &str, m: &pattern::Match) -> Value {
    let text = |from: usize, to: usize| Value::Str(SauleStr::new(s[from..to].to_owned()));
    if m.captures.is_empty() {
        table_of(vec![text(m.start, m.end)])
    } else {
        table_of(m.captures.iter().map(|&(from, to)| text(from, to)).collect())
    }
}

fn table_of(values: Vec<Value>) -> Value {
    Value::Table(Rc::new(RefCell::new(TableObject::from_array(values))))
}

/// A `table<string>` value from an iterator of pieces.
fn string_table<I: IntoIterator<Item = String>>(parts: I) -> Value {
    let values: Vec<Value> = parts
        .into_iter()
        .map(|p| Value::Str(SauleStr::new(p)))
        .collect();
    Value::Table(Rc::new(RefCell::new(TableObject::from_array(values))))
}

/// `String.split(s, sep) -> table<string>`
///
/// An empty separator splits into characters. The alternative — matching a
/// zero-width separator between every position — yields an empty piece per
/// character plus two at the ends, which is nobody's intent when they write
/// `String.split(word, "")`.
///
/// Splitting the empty string gives one empty piece, not zero: `#parts` is
/// then always `occurrences + 1`, so a caller counting fields doesn't have to
/// special-case empty input.
fn str_split(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.split", args, 2)?;
    let s = expect_string("String.split", args, 0)?;
    let sep = expect_string("String.split", args, 1)?;

    if sep.is_empty() {
        return Ok(string_table(s.chars().map(|c| c.to_string())));
    }
    Ok(string_table(
        s.split(sep.as_str()).map(|piece| piece.to_string()),
    ))
}

/// `String.join(sep, parts) -> string`
///
/// Elements render as `tostring` would, so a table of numbers joins directly.
/// This is the same operation as `Table.concat(parts, sep)` with the
/// arguments in the order the name suggests — `String.join(", ", names)`
/// reads as the sentence it is, and it is where people look for it.
fn str_join(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.join", args, 2)?;
    let sep = expect_string("String.join", args, 0)?;
    let table = match args.get(1) {
        Some(Value::Table(t)) => t.clone(),
        Some(other) => {
            return Err(format!(
                "{} — the separator comes first: `String.join(\", \", parts)`",
                super::wrong_arg("String.join", 1, "a `table`", other)
            ));
        }
        None => return Err(super::missing_arg("String.join", 1)),
    };
    let t = table.borrow();
    let mut out = String::new();
    for (i, v) in t.array.iter().enumerate() {
        if i > 0 {
            out.push_str(&sep);
        }
        out.push_str(&v.to_display_string());
    }
    Ok(Value::Str(SauleStr::new(out)))
}

/// Trim by Unicode whitespace, not just ASCII spaces — `char::is_whitespace`
/// is what `str::trim` uses, and text arriving from a file or the network
/// carries non-breaking spaces and the like often enough to matter.
fn str_trim(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.trim", args, 1)?;
    let s = expect_string("String.trim", args, 0)?;
    Ok(Value::Str(intern(s.trim())))
}

fn str_trim_start(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.trimStart", args, 1)?;
    let s = expect_string("String.trimStart", args, 0)?;
    Ok(Value::Str(intern(s.trim_start())))
}

fn str_trim_end(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.trimEnd", args, 1)?;
    let s = expect_string("String.trimEnd", args, 0)?;
    Ok(Value::Str(intern(s.trim_end())))
}

/// `String.replace(s, from, to, limit?) -> string`
///
/// Replaces every occurrence, or the first `limit` of them. An empty `from`
/// matches nothing and the string comes back unchanged — the zero-width
/// alternative inserts `to` between every character, which is never what the
/// call meant and reads as a hang when `to` is long.
fn str_replace(args: &[Value]) -> Result<Value, String> {
    expect_min_arity("String.replace", args, 3)?;
    let s = expect_string("String.replace", args, 0)?;
    let from = expect_string("String.replace", args, 1)?;
    let to = expect_string("String.replace", args, 2)?;

    if from.is_empty() {
        return Ok(Value::Str(s));
    }
    let limit = match args.get(3) {
        None | Some(Value::Nil) => None,
        Some(_) => Some(expect_int("String.replace", args, 3)?),
    };
    let out = match limit {
        None => s.replace(from.as_str(), to.as_str()),
        Some(n) if n <= 0 => return Ok(Value::Str(s)),
        Some(n) => s.replacen(from.as_str(), to.as_str(), n as usize),
    };
    Ok(Value::Str(SauleStr::new(out)))
}

fn str_contains(args: &[Value]) -> Result<Value, String> {
    expect_arity("String.contains", args, 2)?;
    let s = expect_string("String.contains", args, 0)?;
    let needle = expect_string("String.contains", args, 1)?;
    Ok(Value::Bool(s.contains(needle.as_str())))
}

/// `String.indexOf(s, needle, from?) -> integer?`
///
/// The start index alone, 1-based in characters like every other index in the
/// language. `String.find` already answers this, but it answers with a pair,
/// and the second half is dead weight at the call sites that only want to
/// know *where*.
fn str_index_of(args: &[Value]) -> Result<Value, String> {
    expect_min_arity("String.indexOf", args, 2)?;
    let s = expect_string("String.indexOf", args, 0)?;
    let needle = expect_string("String.indexOf", args, 1)?;
    let init: i64 = match args.get(2) {
        None | Some(Value::Nil) => 1,
        Some(_) => expect_int("String.indexOf", args, 2)?,
    };
    let start = resolve_index(init, char_len_rc(&s));

    // Search the tail in place rather than copying it, for the same reason
    // `String.find` does: this is the inner loop of every scanner.
    let from_byte = byte_at(&s, start);
    let Some(byte_off) = s[from_byte..].find(needle.as_str()) else {
        return Ok(Value::Nil);
    };
    // Byte offset back to a 1-based character index.
    let abs_byte = from_byte + byte_off;
    let char_index = if str_facts(&s).0 {
        abs_byte
    } else {
        s[..abs_byte].chars().count()
    };
    Ok(Value::Int(char_index as i64 + 1))
}

/// Pad `s` to `width` characters with `fill`, on the given side.
///
/// `width` counts characters, matching `String.len`. A string already that
/// long or longer is returned untouched — padding never truncates, because a
/// caller lining up a column would rather see the overlong value than a
/// silently cut one.
fn pad(name: &str, args: &[Value], at_start: bool) -> Result<Value, String> {
    expect_min_arity(name, args, 2)?;
    let s = expect_string(name, args, 0)?;
    let width = expect_int(name, args, 1)?;
    let fill = match args.get(2) {
        None | Some(Value::Nil) => " ".to_string(),
        Some(_) => expect_string(name, args, 2)?.as_str().to_string(),
    };
    if fill.is_empty() {
        return Err(format!(
            "{name}: the fill string is empty — padding repeats the fill, so it needs at least one character, e.g. \" \" or \"0\""
        ));
    }

    let len = char_len_rc(&s) as i64;
    if width <= len {
        return Ok(Value::Str(s));
    }
    // A multi-character fill repeats and is cut at the boundary, so the
    // result is exactly `width` characters however long the fill is.
    let missing = (width - len) as usize;
    let padding: String = fill.chars().cycle().take(missing).collect();

    let mut out = String::with_capacity(padding.len() + s.len());
    if at_start {
        out.push_str(&padding);
        out.push_str(&s);
    } else {
        out.push_str(&s);
        out.push_str(&padding);
    }
    Ok(Value::Str(SauleStr::new(out)))
}

fn str_pad_start(args: &[Value]) -> Result<Value, String> {
    pad("String.padStart", args, true)
}

fn str_pad_end(args: &[Value]) -> Result<Value, String> {
    pad("String.padEnd", args, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> Value {
        Value::Str(SauleStr::new(text.to_string()))
    }

    /// `String.format(fmt, args…)`, as text.
    fn fmt(format: &str, args: &[Value]) -> String {
        let mut all = vec![s(format)];
        all.extend_from_slice(args);
        format_args_impl(&all).unwrap()
    }

    /// A long text with characters beyond ASCII spread through it.
    fn mixed(n: usize) -> String {
        (0..n).map(|i| if i % 37 == 5 { '°' } else if i % 101 == 7 { 'ž' } else { (b'a' + (i % 26) as u8) as char }).collect()
    }

    #[test]
    fn sub_and_byte_read_every_character_of_a_long_text_that_is_not_ascii() {
        let text = mixed(1000);
        let chars: Vec<char> = text.chars().collect();
        let v = s(&text);
        for i in 1..=chars.len() as i64 + 2 {
            let one = str_sub(&[v.clone(), Value::Int(i), Value::Int(i)]).unwrap();
            let want = chars.get(i as usize - 1).map(|c| c.to_string()).unwrap_or_default();
            assert!(matches!(&one, Value::Str(got) if got.as_str() == want), "sub at {i}");
            let byte = str_byte(&[v.clone(), Value::Int(i)]).unwrap();
            match chars.get(i as usize - 1) {
                Some(c) => assert!(matches!(byte, Value::Int(n) if n == *c as i64), "byte at {i}"),
                None => assert!(matches!(byte, Value::Nil), "byte past the end at {i}"),
            }
        }
        // A run across several marks.
        let run = str_sub(&[v.clone(), Value::Int(60), Value::Int(300)]).unwrap();
        let want: String = chars[59..300].iter().collect();
        assert!(matches!(&run, Value::Str(got) if got.as_str() == want));
    }

    #[test]
    fn match_from_a_position_in_a_long_text_that_is_not_ascii() {
        let v = s(&format!("{}\"temp\": 21.5°, \"wind\": 3", mixed(500)));
        let m = str_match(&[v.clone(), s("\"temp\": ([%d.]+)"), Value::Int(400)]).unwrap();
        let Value::Table(t) = m else { panic!("no match") };
        assert!(matches!(t.borrow().get(&Value::Int(1)), Value::Str(x) if x.as_str() == "21.5"));
        // Asked again, from the same kept characters.
        let again = str_match(&[v, s("\"wind\": (%d+)"), Value::Int(500)]).unwrap();
        let Value::Table(t) = again else { panic!("no match") };
        assert!(matches!(t.borrow().get(&Value::Int(1)), Value::Str(x) if x.as_str() == "3"));
    }

    /// The scanner #142 was about: a character at a time, and a match at
    /// each, across a text with one `°` in it. Walking from the start for
    /// each made this minutes; from the marks it is milliseconds.
    #[test]
    fn scanning_a_long_text_that_is_not_ascii_is_not_quadratic() {
        let text = format!("°{}", "a".repeat(200_000));
        let v = s(&text);
        let started = std::time::Instant::now();
        for i in (1..=200_001i64).step_by(7) {
            str_sub(&[v.clone(), Value::Int(i), Value::Int(i)]).unwrap();
            str_byte(&[v.clone(), Value::Int(i)]).unwrap();
        }
        for i in (1..=200_001i64).step_by(4001) {
            str_match(&[v.clone(), s("a+"), Value::Int(i)]).unwrap();
        }
        assert!(started.elapsed().as_secs_f64() < 2.0, "{:?}", started.elapsed());
    }

    #[test]
    fn format_flags_are_as_in_c() {
        let (i, f) = (Value::Int, Value::Float);
        assert_eq!(fmt("[%+d][% d][%+d]", &[i(5), i(5), i(-5)]), "[+5][ 5][-5]");
        assert_eq!(fmt("[%05d][%05.1f][%-5d|]", &[i(-5), f(-2.5), i(-5)]), "[-0005][-02.5][-5   |]");
        assert_eq!(fmt("[%#x][%#X][%#o][%#x][%06x]", &[i(255), i(255), i(8), i(0), i(255)]), "[0xff][0XFF][010][0][0000ff]");
        assert_eq!(fmt("[%#06x]", &[i(255)]), "[0x00ff]");
        assert_eq!(fmt("[%+.2f][% .1f]", &[f(3.0), f(2.25)]), "[+3.00][ 2.2]");
        assert_eq!(fmt("[%5s][%-5s|][%.2s]", &[s("ab"), s("ab"), s("abc")]), "[   ab][ab   |][ab]");
    }

    #[test]
    fn format_exponent_is_as_in_c() {
        let f = Value::Float;
        assert_eq!(fmt("%.4e", &[f(1_234_567_890.0)]), "1.2346e+09");
        assert_eq!(fmt("%e", &[f(1e-8)]), "1.000000e-08");
        assert_eq!(fmt("%.0e", &[f(5.0)]), "5e+00");
        assert_eq!(fmt("%010.3e", &[f(-12.5)]), "-1.250e+01");
        assert_eq!(fmt("%e", &[f(1e300)]), "1.000000e+300");
    }

    #[test]
    fn format_general_is_as_in_c() {
        let f = Value::Float;
        assert_eq!(fmt("[%g][%g][%g][%g]", &[f(3.0), f(0.0001), f(1_234_567.0), f(100_000.0)]), "[3][0.0001][1.23457e+06][100000]");
        assert_eq!(fmt("[%.3g][%g][%g][%#.3g]", &[f(1.23456), f(1e-10), f(0.0), f(1.0)]), "[1.23][1e-10][0][1.00]");
        assert_eq!(fmt("[%+g][%.10g][%g]", &[f(2.5), f(0.1), f(0.00001234)]), "[+2.5][0.1][1.234e-05]");
    }

    #[test]
    fn format_not_a_number_and_infinity_are_named_as_in_c() {
        let f = Value::Float;
        assert_eq!(fmt("[%f][%e][%g]", &[f(f64::NAN), f(f64::INFINITY), f(f64::NEG_INFINITY)]), "[nan][inf][-inf]");
        assert_eq!(fmt("[%05.1f]", &[f(f64::NEG_INFINITY)]), "[ -inf]");
    }

    /// What a native answered, in a form two answers can be compared in.
    fn shown(v: Option<Value>) -> Option<String> {
        v.map(|v| format!("{}:{}", v.type_name(), v.to_display_string()))
    }

    #[test]
    fn the_shorter_ways_in_answer_as_their_functions_do() {
        // A shorter way in is its function with the error let go of, and
        // each of the three has a branch of its own in front of that. So
        // every argument list here is put to both: in range and out of
        // it, from the end, backwards, ASCII and not, short and past the
        // 32 bytes a slice is interned up to, and the wrong kinds and
        // counts of argument, which are `None` on the one side and an
        // error on the other.
        let long = "the quick brown fox jumps over the lazy dog, twice over";
        let texts = [
            "",
            "a",
            "hello",
            "\u{e9}t\u{e9}",
            "na\u{ef}ve caf\u{e9}",
            long,
        ];
        let places = [-60i64, -6, -3, -1, 0, 1, 2, 3, 5, 6, 40, 55, 56, 99];
        let mut asked = 0;
        for text in texts {
            let mut lists: Vec<Vec<Value>> = vec![vec![], vec![s(text)], vec![Value::Int(1)]];
            for i in places {
                lists.push(vec![s(text), Value::Int(i)]);
                lists.push(vec![s(text), Value::Float(i as f64)]);
                for j in places {
                    lists.push(vec![s(text), Value::Int(i), Value::Int(j)]);
                }
            }
            lists.push(vec![s(text), Value::Int(1), Value::Nil]);
            lists.push(vec![s(text), Value::Int(1), Value::Int(2), Value::Int(3)]);
            for args in &lists {
                assert_eq!(
                    shown(str_sub_quick(args)),
                    shown(str_sub(args).ok()),
                    "String.sub{args:?}"
                );
                assert_eq!(
                    shown(str_len_quick(args)),
                    shown(str_len(args).ok()),
                    "String.len{args:?}"
                );
                assert_eq!(
                    shown(str_byte_quick(args)),
                    shown(str_byte(args).ok()),
                    "String.byte{args:?}"
                );
                asked += 1;
            }
        }
        assert!(asked > 1000, "only {asked} argument lists were tried");
    }

    #[test]
    fn a_slice_of_one_ascii_character_is_the_shared_string() {
        // What makes a scan allocate nothing: every `String.sub(s, i, i)`
        // of an ASCII character is the one string for that character,
        // from the function and from its shorter way in alike.
        let args = [s("a b"), Value::Int(2), Value::Int(2)];
        let (Some(Value::Str(quick)), Ok(Value::Str(slow))) =
            (str_sub_quick(&args), str_sub(&args))
        else {
            panic!("`String.sub` did not answer with a string");
        };
        assert_eq!(quick.as_str(), " ");
        assert!(SauleStr::ptr_eq(&quick, &slow));
        assert!(SauleStr::ptr_eq(&quick, &interned_ascii(b' ')));
    }
}
