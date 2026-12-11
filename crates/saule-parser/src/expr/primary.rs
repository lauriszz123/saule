//! Atoms: literals, identifiers, parenthesised expressions, and
//! table literals.

use crate::Parser;
use crate::error::ParseError;
use saule_ast::{Expr, InterpPart, LambdaBody, Param, Spanned, TableEntry, Type};
use saule_lexer::Token;

impl Parser {
    pub(crate) fn primary_expr(&mut self) -> Result<Spanned<Expr>, ParseError> {
        let tok = self.peek().clone();
        match tok.value {
            Token::Int(n) => {
                self.advance();
                Ok(Spanned::new(Expr::Int(n), tok.span))
            }
            Token::Float(f) => {
                self.advance();
                Ok(Spanned::new(Expr::Float(f), tok.span))
            }
            Token::True => {
                self.advance();
                Ok(Spanned::new(Expr::Bool(true), tok.span))
            }
            Token::False => {
                self.advance();
                Ok(Spanned::new(Expr::Bool(false), tok.span))
            }
            Token::Nil => {
                self.advance();
                Ok(Spanned::new(Expr::Nil, tok.span))
            }
            Token::String(s) => {
                self.advance();
                Ok(Spanned::new(Expr::Str(s), tok.span))
            }
            Token::Interpolated(pieces) => {
                self.advance();
                let parts = self.parse_interpolated(pieces)?;
                Ok(Spanned::new(Expr::Interpolated(parts), tok.span))
            }
            Token::Self_ => {
                self.advance();
                Ok(Spanned::new(Expr::Self_, tok.span))
            }
            Token::Identifier(name) => {
                self.advance();
                if self.eat(&Token::FatArrow) {
                    let body_expr = self.parse_expression()?;
                    let span = tok.span.start..body_expr.span.end;
                    let param = Param {
                        name,
                        ty: Type::Named("any".to_string()),
                        default: None,
                        variadic: false,
                        span: tok.span.clone(),
                    };
                    Ok(Spanned::new(
                        Expr::Lambda {
                            params: vec![param],
                            return_ty: None,
                            body: LambdaBody::Expr(std::sync::Arc::new(body_expr)),
                        },
                        span,
                    ))
                } else {
                    Ok(Spanned::new(Expr::Ident(name), tok.span))
                }
            }
            Token::LBrace => self.parse_table_literal(),
            Token::Fn => self.parse_fn_lambda(),
            Token::Match => self.parse_match_expr(),
            Token::When => self.parse_when_pipe(),
            Token::LParen => {
                if self.looks_like_arrow_lambda() {
                    self.parse_arrow_lambda()
                } else {
                    // Parenthesised expression.
                    self.advance();
                    let inner = self.with_trailing_block(|p| p.parse_expression())?;
                    self.expect_recover(&Token::RParen, "`)`")?;
                    Ok(inner)
                }
            }
            // `type` and `is` where a value belongs: a name from before the
            // two were reserved, most often the old `type(v)` function.
            Token::Type | Token::Is => self.reserved_as_value(&tok),
            _ => self.error_expr(),
        }
    }

    /// `type` or `is` written where an expression was expected.
    ///
    /// Both used to be ordinary names — `type(v)` was a prelude function —
    /// so this is the error a program written before then meets first, and
    /// it says what to write now. Recovery reads the word as the name it
    /// was meant as and carries on, so that one stale call is one
    /// diagnostic and the rest of the line is still checked.
    fn reserved_as_value(&mut self, tok: &Spanned<Token>) -> Result<Spanned<Expr>, ParseError> {
        let word = tok.value.lexeme().unwrap_or("type");
        let called = matches!(self.peek_at(1).value, Token::LParen);
        let help = match (&tok.value, called) {
            (Token::Type, true) => {
                "`type(v)` is no longer a function. To ask whether a value is some type, \
                 write `v is T` — `if v is string then … end` — and for the name of its \
                 type as text, `typeof(v)`"
            }
            (Token::Type, false) => {
                "`type` begins a `type Name = T` declaration and cannot name a variable; \
                 choose another name"
            }
            _ => {
                "`is` is the type test, `v is T`, and cannot name a variable or a function; \
                 choose another name"
            }
        };
        let err = ParseError::Expected {
            expected: "an expression".into(),
            found: format!("keyword `{word}`").into(),
            help: Some(help.to_string()),
            span: tok.span.clone(),
            label: format!("`{word}` is a reserved word").into(),
        };
        if !self.recovering() {
            return Err(err);
        }
        self.record(err);
        self.advance();
        // `typeof` for the old call, so the checker sees a function that
        // exists and the one mistake is reported once.
        let name = if called && word == "type" { "typeof" } else { word };
        Ok(Spanned::new(Expr::Ident(name.to_string()), tok.span.clone()))
    }

    pub(crate) fn parse_table_literal(&mut self) -> Result<Spanned<Expr>, ParseError> {
        let open = self.advance(); // consume `{`
        let mut items: Vec<TableEntry> = Vec::new();
        self.with_trailing_block(|p| {
            if !p.check(&Token::RBrace) {
                items.push(p.parse_table_entry()?);
                while p.eat(&Token::Comma) {
                    if p.check(&Token::RBrace) {
                        break; // allow trailing comma
                    }
                    items.push(p.parse_table_entry()?);
                }
            }
            Ok(())
        })?;
        let close = self.expect_close(&Token::RBrace, "`}` to close table literal")?;
        let span = open.span.start..close.max(open.span.end);
        Ok(Spanned::new(Expr::Table(items), span))
    }

    /// One `{ ... }` entry. Recognises four shapes:
    ///
    /// * `ident: expr`   — sugar for `"ident": expr`
    /// * `"str": expr`   — explicit string key
    /// * `[expr]: expr`  — computed key, any expression
    /// * `expr`          — positional (appended to the array part)
    ///
    /// Only the literal-key forms are treated as field entries without
    /// brackets, so a bare-identifier expression like `foo` (looking up a
    /// binding) still works as a positional entry — the lookahead requires
    /// the `:` to follow immediately. A key that is *computed* says so with
    /// brackets, which is what tells `{ [k]: v }` from the one-element array
    /// `{ k }` where `k` happens to be followed by something.
    pub(crate) fn parse_table_entry(&mut self) -> Result<TableEntry, ParseError> {
        // `[expr] :` field — the key is whatever the expression evaluates to.
        if matches!(self.peek().value, Token::LBracket) {
            let open = self.advance(); // `[`
            let key = self.parse_expression()?;
            self.expect_close(&Token::RBracket, "`]` to close a computed key")?;
            self.expect(&Token::Colon, "`:` after a computed key")?;
            let value = self.parse_expression()?;
            let _ = open;
            return Ok(TableEntry::Field { key, value });
        }
        // `ident :` field
        if let Token::Identifier(name) = self.peek().value.clone()
            && matches!(self.peek_at(1).value, Token::Colon)
        {
            let name_tok = self.advance();
            self.advance(); // `:`
            let key_span = name_tok.span.clone();
            let key = Spanned::new(Expr::Str(name), key_span);
            let value = self.parse_expression()?;
            return Ok(TableEntry::Field { key, value });
        }
        // `keyword :` field — `{type: "click"}`. A reserved word cannot
        // name a variable, but a key is not one: it is the string `"type"`,
        // read back with `t.type`, where the same words are allowed. Nothing
        // that begins an expression is a keyword followed by `:`, so this
        // takes nothing from the positional form. The literals and `self`
        // are left out: `{nil: 1}` is far more likely a mistake than a key.
        if self.peek().value.is_keyword()
            && !matches!(
                self.peek().value,
                Token::Nil | Token::True | Token::False | Token::Self_ | Token::Super
            )
            && matches!(self.peek_at(1).value, Token::Colon)
            && let Some(word) = self.peek().value.lexeme()
        {
            let name_tok = self.advance();
            self.advance(); // `:`
            let key = Spanned::new(Expr::Str(word.to_string()), name_tok.span);
            let value = self.parse_expression()?;
            return Ok(TableEntry::Field { key, value });
        }
        // `"str" :` field
        if let Token::String(s) = self.peek().value.clone()
            && matches!(self.peek_at(1).value, Token::Colon)
        {
            let str_tok = self.advance();
            self.advance(); // `:`
            let key = Spanned::new(Expr::Str(s), str_tok.span);
            let value = self.parse_expression()?;
            return Ok(TableEntry::Field { key, value });
        }
        // positional
        Ok(TableEntry::Positional(self.parse_expression()?))
    }

    // ── `match` expression ──────────────────────────────────────────────────
    //
    // Surface (per README):
    //
    //   match <scrutinee>
    //       case <pattern> [when <guard>] then <body>
    //       ...
    //   end
    //
    // Body is parsed as a single expression — multi-statement arms aren't
    // supported in the v1 surface and would clash with the `case`/`end`
    // boundaries. The whole match is itself an expression.

    /// The parts of an interpolated string: each `${…}`'s tokens parsed as
    /// one expression, by this parser, so its errors and the module's
    /// imported names are the same as anywhere else.
    fn parse_interpolated(
        &mut self,
        pieces: Vec<saule_lexer::Piece>,
    ) -> Result<Vec<InterpPart>, ParseError> {
        let mut parts = Vec::with_capacity(pieces.len());
        for piece in pieces {
            match piece {
                saule_lexer::Piece::Text(text) => parts.push(InterpPart::Text(text)),
                saule_lexer::Piece::Value { tokens, span, spec } => {
                    let expr = self.parse_value(tokens, &span)?;
                    parts.push(InterpPart::Value { expr, spec });
                }
            }
        }
        Ok(parts)
    }

    /// One `${…}`'s value: exactly one expression, from its own tokens.
    fn parse_value(
        &mut self,
        mut tokens: Vec<Spanned<Token>>,
        span: &std::ops::Range<usize>,
    ) -> Result<Spanned<Expr>, ParseError> {
        if tokens.is_empty() {
            return Err(ParseError::Expected {
                expected: "a value".into(),
                found: "nothing".into(),
                help: Some(
                    "write what to show between `${` and `}`, as in `\"${name}\"`; a literal `${` is written `\\${`"
                        .into(),
                ),
                span: span.start.saturating_sub(2)..span.end + 1,
                label: "empty".into(),
            });
        }
        tokens.push(Spanned::new(Token::Eof, span.end..span.end));
        let outer = std::mem::replace(&mut self.tokens, tokens);
        let outer_pos = std::mem::replace(&mut self.pos, 0);
        let parsed = self.parse_expression().and_then(|expr| {
            if matches!(self.peek().value, Token::Eof) {
                Ok(expr)
            } else {
                Err(self
                    .expected_here("`}` after the value")
                    .with_help("a `${…}` holds one expression; a format goes after a `:`, as in `${price:.2f}`"))
            }
        });
        self.tokens = outer;
        self.pos = outer_pos;
        parsed
    }
}
