//! Lexer for Saule.
//!
//! ## Error recovery
//!
//! Lexing never stops at the first problem. Each of the six ways a character
//! run can be wrong has a repair that keeps the token stream shaped like the
//! code the author is writing:
//!
//! | Problem | Repair |
//! |---------|--------|
//! | Unexpected character | dropped; no token emitted |
//! | Unterminated string  | closed at the end of its line — see [`Lexer::string`] |
//! | Unterminated `[[` string | closed at end of file |
//! | Bad escape (`"\q"`)  | the character is kept literally |
//! | Unterminated block comment | closed at end of file |
//! | Malformed number     | becomes `0`, keeping its span |
//!
//! [`Lexer::tokenize`] still reports the first error and no tokens, for the
//! callers that must not act on a guess. [`Lexer::tokenize_recover`] returns
//! both the tokens and every error, for the language server — the two agree on
//! *which* input is wrong, and differ only in whether a token stream comes
//! back with the diagnostic.

mod error;
mod token;

pub use error::LexerError;
use saule_ast::Spanned;
pub use token::{Piece, Token};

/// How many lexical errors are worth reporting from one file. Matches the
/// parser's cap for the same reason: past a certain point nobody reads them.
pub const MAX_ERRORS: usize = 64;

/// A recovered lex: the tokens, plus everything that went wrong producing
/// them. `errors` is empty exactly when the input was clean.
#[derive(Debug)]
pub struct Lexed {
    pub tokens: Vec<Spanned<Token>>,
    pub errors: Vec<LexerError>,
}

/// The reserved words, paired with the token each becomes.
///
/// One list, expanded twice: into [`KEYWORDS`] and into the lookup
/// [`ident_or_keyword`] uses. They cannot drift apart, which matters because
/// three editor plugins carry their own copy of this list and nothing outside
/// this repository can be made to fail when one of them falls behind — see
/// `tests/keyword_parity.rs`.
macro_rules! keywords {
    ($($text:literal => $variant:ident,)*) => {
        /// Every reserved word, exactly as it is written in source.
        ///
        /// This is the list an editor grammar has to match. A word here is
        /// never an identifier, so adding one is a breaking change for any
        /// program that used it as a name.
        pub const KEYWORDS: &[&str] = &[$($text),*];

        /// The token for a reserved word, or `None` for an identifier.
        fn keyword_token(text: &str) -> Option<Token> {
            match text {
                $($text => Some(Token::$variant),)*
                _ => None,
            }
        }
    };
}

keywords! {
    "class" => Class,
    "fn" => Fn,
    "if" => If,
    "else" => Else,
    "elseif" => Elseif,
    "true" => True,
    "false" => False,
    "nil" => Nil,
    "return" => Return,
    "import" => Import,
    "export" => Export,
    "extends" => Extends,
    "implements" => Implements,
    "interface" => Interface,
    "enum" => Enum,
    "super" => Super,
    "self" => Self_,
    "static" => Static,
    "local" => Local,
    "const" => Const,
    "throw" => Throw,
    "try" => Try,
    "catch" => Catch,
    "finally" => Finally,
    "for" => For,
    "while" => While,
    "repeat" => Repeat,
    "until" => Until,
    "break" => Break,
    "continue" => Continue,
    "end" => End,
    "then" => Then,
    "do" => Do,
    "in" => In,
    "as" => As,
    "is" => Is,
    "type" => Type,
    "from" => From,
    "match" => Match,
    "case" => Case,
    "when" => When,
    "and" => And,
    "or" => Or,
    "not" => Not,
}

impl Lexed {
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }

    fn without_trivia(mut self) -> Self {
        self.tokens
            .retain(|t| !matches!(t.value, Token::LineComment(_) | Token::BlockComment(_)));
        self
    }

    fn into_result(self) -> Result<Vec<Spanned<Token>>, LexerError> {
        match self.errors.into_iter().next() {
            // Recovery begins only after an error is recorded, so this is the
            // same error, at the same span, that bailing would have produced.
            Some(first) => Err(first),
            None => Ok(self.tokens),
        }
    }
}

pub struct Lexer<'src> {
    source: &'src str,
    chars: std::iter::Peekable<std::str::CharIndices<'src>>,
    errors: Vec<LexerError>,
}

impl<'src> Lexer<'src> {
    pub fn new(source: &'src str) -> Self {
        Self {
            source,
            chars: source.char_indices().peekable(),
            errors: Vec::new(),
        }
    }

    /// Tokenize and discard comments. The default entry point: matches
    /// the lexer's historical behaviour and keeps the parser unaware of
    /// trivia.
    pub fn tokenize(self) -> Result<Vec<Spanned<Token>>, LexerError> {
        self.run().without_trivia().into_result()
    }

    /// Tokenize and preserve `--` line / `--[[ … ]]` block comments as
    /// `Token::LineComment` / `Token::BlockComment` with their full span
    /// (including delimiters). Used by the formatter to round-trip
    /// comments; the parser still goes through [`Self::tokenize`].
    pub fn tokenize_with_trivia(self) -> Result<Vec<Spanned<Token>>, LexerError> {
        self.run().into_result()
    }

    /// [`Self::tokenize`], recovering: always a token stream, plus every
    /// error found producing it.
    pub fn tokenize_recover(self) -> Lexed {
        self.run().without_trivia()
    }

    /// [`Self::tokenize_with_trivia`], recovering.
    pub fn tokenize_with_trivia_recover(self) -> Lexed {
        self.run()
    }

    /// Record a lexical error. Capped at [`MAX_ERRORS`]; lexing itself never
    /// stops, since the token stream is the reason recovery exists.
    fn error(&mut self, e: LexerError) {
        if self.errors.len() < MAX_ERRORS {
            self.errors.push(e);
        }
    }

    fn run(mut self) -> Lexed {
        let mut out = Vec::new();

        while let Some(&(start, c)) = self.chars.peek() {
            // Whitespace
            if c.is_whitespace() {
                self.chars.next();
                continue;
            }

            // Lua-style comments: `--` line, `--[[ ... ]]` block.
            if c == '-' {
                let mut look = self.chars.clone();
                look.next(); // skip first '-'

                if matches!(look.peek(), Some(&(_, '-'))) {
                    // Consume the two '-'s.
                    self.chars.next();
                    self.chars.next();

                    // Block comment opener `--[[`, or `--[==[` with a
                    // level, which closes only at `]==]`, as a long string
                    // does.
                    let level = if matches!(self.chars.peek(), Some(&(_, '['))) {
                        self.long_open(start + 2)
                    } else {
                        None
                    };

                    if let Some(level) = level {
                        let body_start = start + level + 4; // after `--[==[`
                        let close = format!("]{}]", "=".repeat(level));
                        // An unclosed block comment runs to the end of the
                        // file: it is meant to span lines, and there is no
                        // better guess.
                        let (body_end, span_end) = match self.source[body_start..].find(&close) {
                            // The span includes the closing bracket.
                            Some(i) => (body_start + i, body_start + i + close.len()),
                            None => {
                                self.error(LexerError::UnterminatedBlockComment {
                                    span: start..self.source.len(),
                                    close,
                                });
                                (self.source.len(), self.source.len())
                            }
                        };
                        while matches!(self.chars.peek(), Some(&(i, _)) if i < span_end) {
                            self.chars.next();
                        }
                        let text = self.source[body_start..body_end].to_string();
                        out.push(Spanned {
                            value: Token::BlockComment(text),
                            span: start..span_end,
                            id: saule_ast::NodeId::NONE,
                        });
                    } else {
                        // Line comment: until end of line (or EOF).
                        let body_start = start + 2; // after `--`
                        let mut end = body_start;
                        while let Some(&(i, ch)) = self.chars.peek() {
                            if ch == '\n' {
                                break;
                            }
                            self.chars.next();
                            end = i + ch.len_utf8();
                        }
                        let text = self.source[body_start..end].to_string();
                        out.push(Spanned {
                            value: Token::LineComment(text),
                            span: start..end,
                            id: saule_ast::NodeId::NONE,
                        });
                    }
                    continue;
                }
                // Not a comment — fall through so '-' becomes Minus or Arrow.
            }

            // A `.` immediately followed by a digit opens a leading-dot float
            // (`.5`). Checking the *next* character is what keeps `..` and
            // `...` intact: in `1..2` the char after the first dot is another
            // dot, so this never fires and `..` still lexes as concat.
            let dot_starts_float = c == '.' && {
                let mut look = self.chars.clone();
                look.next();
                matches!(look.peek(), Some(&(_, d)) if d.is_ascii_digit())
            };

            let tok = match c {
                '0'..='9' => Some(self.number(start)),
                _ if dot_starts_float => Some(self.number(start)),
                'a'..='z' | 'A'..='Z' | '_' => Some(self.ident_or_keyword(start)),
                '"' | '\'' => Some(self.string(start, c)),
                // `[[` can open nothing else: no expression starts with `[`,
                // and a type's array suffix is `[]`.
                '[' if let Some(level) = self.long_open(start) => {
                    Some(self.long_string(start, level))
                }
                // The only repair that emits nothing: an unexpected character
                // stands for no token at all, so dropping it is exactly right
                // and leaves the tokens on either side adjacent.
                _ => self.symbol(start),
            };

            out.extend(tok);
        }

        let end = self.source.len();
        out.push(Spanned {
            value: Token::Eof,
            span: end..end,
            id: saule_ast::NodeId::NONE,
        });

        Lexed {
            tokens: out,
            errors: self.errors,
        }
    }

    fn ident_or_keyword(&mut self, start: usize) -> Spanned<Token> {
        let mut end = start;
        while let Some(&(i, c)) = self.chars.peek() {
            if c.is_ascii_alphanumeric() || c == '_' {
                end = i + c.len_utf8();
                self.chars.next();
            } else {
                break;
            }
        }
        let text = &self.source[start..end];
        let tok = keyword_token(text).unwrap_or_else(|| Token::Identifier(text.to_string()));

        Spanned {
            value: tok,
            span: start..end,
            id: saule_ast::NodeId::NONE,
        }
    }

    /// Lex a numeric literal.
    ///
    /// Accepts `12`, `1.5`, `.5` (the integer part may be omitted), a trailing
    /// `f`/`F` suffix that forces a float — so `1f` is `1.0` — and the
    /// base-prefixed integer forms `0xFF` and `0b1010`.
    fn number(&mut self, start: usize) -> Spanned<Token> {
        let mut end = start;
        let mut is_float = false;

        // A base prefix has to be checked before the decimal scan, or the `0`
        // would be eaten as an ordinary integer and `x` left as an identifier.
        // Nothing is consumed yet at this point, so the marker is the character
        // *after* the leading zero.
        if self.source[start..].starts_with('0') {
            let mut look = self.chars.clone();
            look.next();

            if let Some(&(_, marker)) = look.peek() {
                let radix = match marker {
                    'x' | 'X' => Some(16),
                    'b' | 'B' => Some(2),
                    _ => None,
                };

                if let Some(radix) = radix {
                    self.chars.next(); // the leading `0`

                    return self.radix_number(start, radix);
                }
            }
        }

        // Integer part. Consumes nothing for a leading-dot literal like `.5`,
        // which the fractional branch below picks up.
        while let Some(&(i, c)) = self.chars.peek() {
            if c.is_ascii_digit() {
                end = i + c.len_utf8();
                self.chars.next();
            } else {
                break;
            }
        }

        // Optional fractional part. Only consume `.` if a digit follows, so
        // `1..2` (concat) and `1.foo` (member access) still tokenize correctly.
        if let Some(&(dot_i, '.')) = self.chars.peek() {
            let mut look = self.chars.clone();
            look.next(); // skip '.'
            if matches!(look.peek(), Some(&(_, d)) if d.is_ascii_digit()) {
                is_float = true;
                self.chars.next(); // consume '.'
                end = dot_i + 1;
                while let Some(&(i, c)) = self.chars.peek() {
                    if c.is_ascii_digit() {
                        end = i + c.len_utf8();
                        self.chars.next();
                    } else {
                        break;
                    }
                }
            }
        }

        // Optional exponent: `1e9`, `1.5e3`, `2e-7`, `6E+23`. Always a
        // float, whether or not the mantissa has a fractional part — the
        // notation is for real numbers, and `integer` and `float` are
        // separate types here, so `1e9` being an `integer` on the strength
        // of its value would make the type of a literal depend on where the
        // decimal point landed. Lua 5.3 draws the same line, as Saule
        // already does for `/`, `^` and the bitwise operators.
        //
        // Consumed only when a digit really follows, after an optional
        // sign. That is what keeps `1end` lexing as `1` then `end`, and a
        // bare `1e` as `1` then the name `e` — the same care the `f` suffix
        // below takes, for the same reason.
        if let Some(&(e_i, e_c)) = self.chars.peek()
            && (e_c == 'e' || e_c == 'E')
        {
            let mut look = self.chars.clone();
            look.next(); // the `e`
            let signed = matches!(look.peek(), Some(&(_, '+' | '-')));
            if signed {
                look.next();
            }
            if matches!(look.peek(), Some(&(_, d)) if d.is_ascii_digit()) {
                is_float = true;
                self.chars.next(); // the `e`
                end = e_i + e_c.len_utf8();
                if signed {
                    let (i, c) = self.chars.next().expect("peeked above");
                    end = i + c.len_utf8();
                }
                while let Some(&(i, c)) = self.chars.peek() {
                    if c.is_ascii_digit() {
                        end = i + c.len_utf8();
                        self.chars.next();
                    } else {
                        break;
                    }
                }
            }
        }

        // The numeric text ends here; a suffix extends the span but must stay
        // out of the string handed to `parse`.
        let digits_end = end;

        // Optional `f` / `F` suffix, so an integral value can be written as a
        // float without a fractional part: `1f` is `1.0`. Only treat it as a
        // suffix when no further identifier character follows, which keeps
        // `1foo` lexing as `1` then `foo` rather than `1f` then `oo`.
        if let Some(&(sfx_i, sfx)) = self.chars.peek()
            && (sfx == 'f' || sfx == 'F')
        {
            let mut look = self.chars.clone();
            look.next(); // skip the suffix
            let continues_ident =
                matches!(look.peek(), Some(&(_, c)) if c.is_alphanumeric() || c == '_');
            if !continues_ident {
                self.chars.next();
                is_float = true;
                end = sfx_i + sfx.len_utf8();
            }
        }

        let text = &self.source[start..digits_end];
        // A literal that doesn't parse still occupies a value position, so the
        // repair is a number — `0`, keeping the original span. Dropping the
        // token instead would leave a hole in an expression and turn one bad
        // literal into a cascade of parse errors around it.
        let tok = if is_float {
            match text.parse() {
                Ok(f) => Token::Float(f),
                Err(_) => {
                    self.error(LexerError::BadNumber(start..end));
                    Token::Float(0.0)
                }
            }
        } else {
            match text.parse() {
                Ok(n) => Token::Int(n),
                Err(_) => {
                    self.error(LexerError::BadNumber(start..end));
                    Token::Int(0)
                }
            }
        };

        Spanned {
            value: tok,
            span: start..end,
            id: saule_ast::NodeId::NONE,
        }
    }

    /// Lex `0x…` / `0b…` after the leading `0`, with `radix` already chosen.
    ///
    /// Underscores are allowed as digit separators (`0xFF_FF`), because the
    /// literals this form is for — colour values, bit masks, codepoints — are
    /// exactly the ones that are hard to read in one run.
    fn radix_number(&mut self, start: usize, radix: u32) -> Spanned<Token> {
        // Consume the base marker itself.
        let (marker_i, marker) = self.chars.next().expect("peeked by the caller");
        let mut end = marker_i + marker.len_utf8();
        let mut digits = String::new();

        while let Some(&(i, c)) = self.chars.peek() {
            if c == '_' {
                end = i + c.len_utf8();
                self.chars.next();
            } else if c.is_digit(radix) {
                digits.push(c);
                end = i + c.len_utf8();
                self.chars.next();
            } else if c.is_alphanumeric() {
                // `0xGG` or `0b2`: consume the offending run so the error span
                // covers the whole literal rather than stopping mid-token.
                end = i + c.len_utf8();
                self.chars.next();
                digits.push(c);
            } else {
                break;
            }
        }

        // `0x` with nothing after it is not a number. As in `number`, the
        // repair is `0` over the literal's own span.
        let value = if digits.is_empty() {
            self.error(LexerError::BadNumber(start..end));
            0
        } else {
            match i64::from_str_radix(&digits, radix) {
                Ok(v) => v,
                Err(_) => {
                    self.error(LexerError::BadNumber(start..end));
                    0
                }
            }
        };

        Spanned {
            value: Token::Int(value),
            span: start..end,
            id: saule_ast::NodeId::NONE,
        }
    }

    fn symbol(&mut self, start: usize) -> Option<Spanned<Token>> {
        let (_, c) = self.chars.next().unwrap();
        let (tok, len) = match c {
            '+' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::PlusEq, 2)
                }
                _ => (Token::Plus, 1),
            },
            // `--` never reaches here: the comment scan in
            // `tokenize_with_trivia` claims it before `symbol` is called.
            '-' => match self.chars.peek() {
                Some(&(_, '>')) => {
                    self.chars.next();
                    (Token::Arrow, 2)
                }
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::MinusEq, 2)
                }
                _ => (Token::Minus, 1),
            },
            '=' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::EqEq, 2)
                }
                Some(&(_, '>')) => {
                    self.chars.next();
                    (Token::FatArrow, 2)
                }
                _ => (Token::Assign, 1),
            },
            '!' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::NotEq, 2)
                }
                _ => (Token::Bang, 1),
            },
            '<' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::LtEq, 2)
                }
                Some(&(_, '<')) => {
                    self.chars.next();
                    match self.chars.peek() {
                        Some(&(_, '=')) => {
                            self.chars.next();
                            (Token::ShlEq, 3)
                        }
                        _ => (Token::Shl, 2),
                    }
                }
                _ => (Token::Lt, 1),
            },
            // `>>` is one token here, which collides with the closing `>` of a
            // nested generic (`table<table<integer>>`). The parser splits it
            // back into two `Gt`s at exactly the four places a type argument
            // list closes — see `Parser::split_closing_shr` — because that is
            // the side that knows it is reading a type.
            '>' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::GtEq, 2)
                }
                Some(&(_, '>')) => {
                    self.chars.next();
                    match self.chars.peek() {
                        Some(&(_, '=')) => {
                            self.chars.next();
                            (Token::ShrEq, 3)
                        }
                        _ => (Token::Shr, 2),
                    }
                }
                _ => (Token::Gt, 1),
            },
            '?' => match self.chars.peek() {
                Some(&(_, '.')) => {
                    self.chars.next();
                    (Token::QuestionDot, 2)
                }
                Some(&(_, '?')) => {
                    self.chars.next();
                    (Token::QuestionQuestion, 2)
                }
                _ => (Token::Question, 1),
            },
            '.' => match self.chars.peek() {
                Some(&(_, '.')) => {
                    self.chars.next();
                    // Third '.' to form `...` (variadic)?
                    if matches!(self.chars.peek(), Some(&(_, '.'))) {
                        self.chars.next();
                        (Token::Ellipsis, 3)
                    } else if matches!(self.chars.peek(), Some(&(_, '='))) {
                        self.chars.next();
                        (Token::DotDotEq, 3)
                    } else {
                        (Token::DotDot, 2)
                    }
                }
                _ => (Token::Dot, 1),
            },
            '(' => (Token::LParen, 1),
            ')' => (Token::RParen, 1),
            '{' => (Token::LBrace, 1),
            '}' => (Token::RBrace, 1),
            '[' => (Token::LBracket, 1),
            ']' => (Token::RBracket, 1),
            ',' => (Token::Comma, 1),
            ':' => (Token::Colon, 1),
            ';' => (Token::Semi, 1),
            '*' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::StarEq, 2)
                }
                _ => (Token::Star, 1),
            },
            '/' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::SlashEq, 2)
                }
                _ => (Token::Slash, 1),
            },
            '%' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::PercentEq, 2)
                }
                _ => (Token::Percent, 1),
            },
            '^' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::CaretEq, 2)
                }
                _ => (Token::Caret, 1),
            },
            '&' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::AmpEq, 2)
                }
                _ => (Token::Amp, 1),
            },
            '|' => match self.chars.peek() {
                Some(&(_, '=')) => {
                    self.chars.next();
                    (Token::PipeEq, 2)
                }
                _ => (Token::Pipe, 1),
            },
            // No `~=` — see `Token::AmpEq` and friends for why that spelling
            // is left to fail rather than mean xor-assignment.
            '~' => (Token::Tilde, 1),
            '#' => (Token::Hash, 1),
            _ => {
                // The character was already consumed above, so dropping it is
                // all the repair there is — and the right one: a character
                // that spells no token leaves the tokens around it adjacent,
                // exactly as if it had never been typed.
                self.error(LexerError::Unexpected(start..start + c.len_utf8()));
                return None;
            }
        };
        Some(Spanned {
            value: tok,
            span: start..start + len,
            id: saule_ast::NodeId::NONE,
        })
    }

    /// Lex a string literal delimited by `quote` — `"` or `'`.
    ///
    /// The two spellings are interchangeable, as in Lua: only the delimiter
    /// that opened the literal closes it, so the *other* quote needs no
    /// escaping inside it (`'he said "hi"'`). Both `\"` and `\'` are accepted
    /// in either kind, so moving a literal between them never invalidates an
    /// escape that was already there.
    ///
    /// The delimiter is not recorded on the token: `Token::String` carries the
    /// decoded value, and nothing downstream can tell the two spellings apart.
    /// See `quote_str` in `saule-fmt` for how the formatter picks one again.
    /// ## Recovery
    ///
    /// An unterminated literal is closed **at the end of its own line**, not
    /// at the end of the file. This is the whole reason the closing quote is
    /// located up front rather than discovered by the scan below: the moment
    /// someone types `local s = "hello`, every remaining line of the file is
    /// syntactically inside that literal, and a repair that ran to EOF would
    /// delete the rest of the program from the token stream — precisely when
    /// the editor is being asked about it.
    ///
    /// A literal *may* legally span lines, so the line limit is applied only
    /// once we know there is no closing quote anywhere. That keeps a valid
    /// multi-line string lexing exactly as before.
    ///
    /// A bad escape keeps its character verbatim: `"\q"` lexes as `\q`, which
    /// is what the author typed and what they are about to fix.
    fn string(&mut self, start: usize, quote: char) -> Spanned<Token> {
        self.chars.next(); // consume the opening quote
        let limit = match self.closing_quote(start, quote) {
            Some(_) => self.source.len(),
            None => self.line_end(start),
        };

        let mut s = String::new();
        let mut pieces = Vec::new();
        let mut end = None;
        while end.is_none() {
            // Stopping *before* consuming keeps the newline itself unconsumed,
            // so the next line lexes normally.
            if matches!(self.chars.peek(), Some(&(i, _)) if i >= limit) {
                break;
            }
            match self.chars.next() {
                Some((i, c)) if c == quote => end = Some(i + c.len_utf8()),
                Some((open, '$')) if matches!(self.chars.peek(), Some(&(_, '{'))) => {
                    self.chars.next(); // the `{`
                    let Some((close, colon)) = self.interpolation_end(open + 2, limit) else {
                        self.error(LexerError::UnterminatedInterpolation(open..open + 2));
                        // The rest of the line is not the string's: it is the
                        // value that never closed.
                        while matches!(self.chars.peek(), Some(&(i, _)) if i < limit) {
                            self.chars.next();
                        }
                        break;
                    };
                    let value_end = colon.unwrap_or(close);
                    let tokens = self.lex_inside(open + 2, value_end);
                    let spec = colon.map(|at| Spanned {
                        value: self.source[at + 1..close].to_string(),
                        span: at + 1..close,
                        id: saule_ast::NodeId::NONE,
                    });
                    if !s.is_empty() {
                        pieces.push(Piece::Text(std::mem::take(&mut s)));
                    }
                    pieces.push(Piece::Value {
                        tokens,
                        span: open + 2..value_end,
                        spec,
                    });
                    while matches!(self.chars.peek(), Some(&(i, _)) if i <= close) {
                        self.chars.next();
                    }
                }
                // A `\` as the last character on the line of an unterminated
                // literal (`"abc\`, still being typed): the newline is not an
                // escapee, it is the limit. Consuming it would step past the
                // line the repair is trying to stop at, and report a bad
                // escape for the line break on the way.
                Some((_, '\\')) if matches!(self.chars.peek(), Some(&(i, _)) if i >= limit) => {
                    s.push('\\');
                }
                Some((_, '\\')) => match self.chars.next() {
                    Some((_, 'n')) => s.push('\n'),
                    Some((_, 't')) => s.push('\t'),
                    Some((_, 'r')) => s.push('\r'),
                    Some((_, '0')) => s.push('\0'),
                    Some((_, '\\')) => s.push('\\'),
                    Some((_, '"')) => s.push('"'),
                    Some((_, '\'')) => s.push('\''),
                    // `\${` is a `$` that opens no value.
                    Some((_, '$')) => s.push('$'),
                    // `\x41` — exactly two hex digits, read as the codepoint
                    // U+0041 rather than as a raw byte. A Saule `string` is
                    // always valid UTF-8, so `\x80` is U+0080 (two bytes on
                    // the wire) and not a lone 0x80, which would not be text
                    // at all. `Bytes.of(0x80)` is how that byte is written.
                    Some((i, 'x')) => self.hex_escape(i, &mut s),
                    // `\u{1F600}` — one to six hex digits in braces, a
                    // Unicode scalar value. Braced because a bare `\uXXXX`
                    // cannot reach past U+FFFF without surrogate pairs, and
                    // a surrogate is not a scalar value a `string` can hold.
                    Some((i, 'u')) => self.unicode_escape(i, &mut s),
                    Some((i, c)) => {
                        self.error(LexerError::BadEscape(i..i + c.len_utf8()));
                        s.push('\\');
                        s.push(c);
                    }
                    None => break,
                },
                Some((_, c)) => s.push(c),
                None => break,
            }
        }

        let end = end.unwrap_or_else(|| {
            self.error(LexerError::UnterminatedString(start..limit));
            limit
        });
        let value = if pieces.is_empty() {
            Token::String(s)
        } else {
            if !s.is_empty() {
                pieces.push(Piece::Text(s));
            }
            Token::Interpolated(pieces)
        };
        Spanned {
            value,
            span: start..end,
            id: saule_ast::NodeId::NONE,
        }
    }

    /// Where the `${` whose value starts at `body` ends: the offset of its
    /// `}`, and of the `:` that starts a format, if there is one. `None` when
    /// it does not close before `limit`.
    ///
    /// Brackets nest, and a string inside is skipped whole, `${…}`s and all,
    /// so `${t["}"]}` and `${f("a:b")}` end where they look like they do.
    /// Only a `:` outside every bracket starts a format: the ones inside a
    /// call's named arguments or a lambda's parameters belong to the value.
    fn interpolation_end(&self, body: usize, limit: usize) -> Option<(usize, Option<usize>)> {
        let text = self.source.get(..limit)?;
        let mut depth = 0usize;
        let mut colon = None;
        let mut i = body;
        while i < text.len() {
            let c = text[i..].chars().next()?;
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                '}' if depth == 0 => return Some((i, colon)),
                '}' => depth -= 1,
                ':' if depth == 0 && colon.is_none() => colon = Some(i),
                '"' | '\'' => {
                    i = self.quoted_end(i, c, limit)?;
                    continue;
                }
                _ => {}
            }
            i += c.len_utf8();
        }
        None
    }

    /// The offset just past the quoted string opening at `open`, or `None`
    /// when it does not close before `limit`.
    fn quoted_end(&self, open: usize, quote: char, limit: usize) -> Option<usize> {
        let text = self.source.get(..limit)?;
        let mut i = open + quote.len_utf8();
        while i < text.len() {
            let c = text[i..].chars().next()?;
            match c {
                '\\' => {
                    i += 1;
                    i += text[i..].chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                '$' if text[i + 1..].starts_with('{') => {
                    let (close, _) = self.interpolation_end(i + 2, limit)?;
                    i = close + 1;
                    continue;
                }
                _ if c == quote => return Some(i + c.len_utf8()),
                _ => {}
            }
            i += c.len_utf8();
        }
        None
    }

    /// The tokens of the source from `from` to `to`, as one `${…}` holds
    /// them: spans in the whole source, comments dropped, and any error
    /// recorded as this lexer's own.
    fn lex_inside(&mut self, from: usize, to: usize) -> Vec<Spanned<Token>> {
        let source = &self.source[..to];
        let mut chars = source.char_indices().peekable();
        while matches!(chars.peek(), Some(&(i, _)) if i < from) {
            chars.next();
        }
        let inner = Lexer {
            source,
            chars,
            errors: Vec::new(),
        };
        let lexed = inner.run().without_trivia();
        for e in lexed.errors {
            self.error(e);
        }
        lexed
            .tokens
            .into_iter()
            .filter(|t| !matches!(t.value, Token::Eof))
            .collect()
    }

    /// The number of `=` in a long bracket opening at `at`: `[[` is 0,
    /// `[==[` is 2. `None` when the `[` at `at` opens no long bracket.
    fn long_open(&self, at: usize) -> Option<usize> {
        let rest = self.source.as_bytes().get(at + 1..)?;
        let level = rest.iter().take_while(|&&b| b == b'=').count();
        (rest.get(level) == Some(&b'[')).then_some(level)
    }

    /// Lex a multi-line string, `[[ … ]]`, as Lua writes one.
    ///
    /// The text is taken as written: no escapes are read, so a `\` is a
    /// backslash, which is what help text, a regex or a Windows path wants.
    /// A line break straight after the opening bracket is dropped, so the
    /// text can start on the next line, and every line break becomes a
    /// `\n`, so a file checked out with CRLF holds the same string.
    ///
    /// `[==[ … ]==]`, with any number of `=`, closes only at the bracket with
    /// as many, so the text can hold a `]]`.
    ///
    /// ## Recovery
    ///
    /// An unclosed one runs to the end of the file, like a block comment:
    /// it is meant to span lines, and there is no better guess.
    fn long_string(&mut self, start: usize, level: usize) -> Spanned<Token> {
        let body_start = start + level + 2;
        let close = format!("]{}]", "=".repeat(level));
        let (body_end, end) = match self.source[body_start..].find(&close) {
            Some(i) => (body_start + i, body_start + i + close.len()),
            None => {
                self.error(LexerError::UnterminatedLongString {
                    span: start..self.source.len(),
                    close,
                });
                (self.source.len(), self.source.len())
            }
        };
        while matches!(self.chars.peek(), Some(&(i, _)) if i < end) {
            self.chars.next();
        }

        let body = &self.source[body_start..body_end];
        let body = body
            .strip_prefix("\r\n")
            .or_else(|| body.strip_prefix('\n'))
            .or_else(|| body.strip_prefix('\r'))
            .unwrap_or(body);
        let text = body.replace("\r\n", "\n").replace('\r', "\n");
        Spanned {
            value: Token::String(text),
            span: start..end,
            id: saule_ast::NodeId::NONE,
        }
    }

    /// `\xHH` after the `x` has been consumed. `at` is the `x`'s offset, so
    /// a bad escape underlines the escape rather than the whole literal.
    ///
    /// A malformed escape pushes the text verbatim, like every other one:
    /// the author is mid-fix, and inventing a character would make the
    /// error message describe a string they did not write.
    fn hex_escape(&mut self, at: usize, out: &mut String) {
        let mut digits = String::new();
        for _ in 0..2 {
            match self.chars.peek() {
                Some(&(_, c)) if c.is_ascii_hexdigit() => {
                    digits.push(c);
                    self.chars.next();
                }
                _ => break,
            }
        }
        if digits.len() != 2 {
            self.error(LexerError::BadHexEscape(at - 1..at + 1 + digits.len()));
            out.push_str("\\x");
            out.push_str(&digits);
            return;
        }
        // Two hex digits cannot exceed 0xFF, and every value up to there is
        // a scalar value, so this cannot fail.
        let n = u32::from_str_radix(&digits, 16).expect("two hex digits");
        out.push(char::from_u32(n).expect("0..=0xFF is always a scalar value"));
    }

    /// `\u{...}` after the `u` has been consumed.
    fn unicode_escape(&mut self, at: usize, out: &mut String) {
        let verbatim = |out: &mut String, digits: &str, braced: bool| {
            out.push_str("\\u");
            if braced {
                out.push('{');
            }
            out.push_str(digits);
        };
        if !matches!(self.chars.peek(), Some(&(_, '{'))) {
            self.error(LexerError::BadUnicodeEscape(at - 1..at + 1));
            verbatim(out, "", false);
            return;
        }
        self.chars.next(); // `{`
        let mut digits = String::new();
        while let Some(&(_, c)) = self.chars.peek() {
            if c.is_ascii_hexdigit() && digits.len() < 6 {
                digits.push(c);
                self.chars.next();
            } else {
                break;
            }
        }
        let closed = matches!(self.chars.peek(), Some(&(_, '}')));
        if closed {
            self.chars.next();
        }
        let span = at - 1..at + 2 + digits.len() + usize::from(closed);
        if digits.is_empty() || !closed {
            self.error(LexerError::BadUnicodeEscape(span));
            verbatim(out, &digits, true);
            return;
        }
        // Rejected here rather than silently replaced: a surrogate half or a
        // value past U+10FFFF is not a character, and substituting U+FFFD
        // would hide a mistake in exactly the data that is hardest to eyeball.
        let n = u32::from_str_radix(&digits, 16).expect("one to six hex digits");
        match char::from_u32(n) {
            Some(c) => out.push(c),
            None => {
                self.error(LexerError::BadUnicodeEscape(span));
                verbatim(out, &digits, true);
                out.push('}');
            }
        }
    }

    /// Offset just past the closing `quote` for the literal opening at
    /// `start`, or `None` if the literal is never closed. Skips `\x` pairs so
    /// an escaped quote doesn't count.
    fn closing_quote(&self, start: usize, quote: char) -> Option<usize> {
        // A quote inside a `${…}` belongs to the value's own strings.
        self.quoted_end(start, quote, self.source.len())
    }

    /// Offset of the newline ending the line `at` sits on, or the end of the
    /// source when it is the last line.
    fn line_end(&self, at: usize) -> usize {
        self.source[at..]
            .find('\n')
            .map(|i| at + i)
            .unwrap_or(self.source.len())
    }
}
