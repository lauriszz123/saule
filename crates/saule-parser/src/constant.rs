//! `const NAME: T = value`, and the error every `const` form shares when
//! its value is missing.
//!
//! A constant is a `local` the checker refuses to assign again, so it parses
//! to a [`Stmt::Local`] with `is_const` set. Only one name per declaration:
//! `const a, b = f()` would be a binding the program can never reread as a
//! single fact about one name, and nothing is lost by writing two lines.

use saule_ast::{Spanned, Stmt};
use saule_lexer::Token;

use crate::Parser;
use crate::error::ParseError;

impl Parser {
    pub(crate) fn parse_const(&mut self) -> Result<Spanned<Stmt>, ParseError> {
        let kw = self.advance(); // `const`
        if self.check(&Token::Fn) {
            let tok = self.peek().clone();
            return Err(ParseError::Expected {
                expected: "a name after `const`".into(),
                found: "`fn`".into(),
                help: Some(
                    "a function declared with `fn` is never reassigned by accident; \
                     write `fn name() ... end`, or `const name = fn() ... end` for a \
                     function value"
                        .to_string(),
                ),
                span: kw.span.start..tok.span.end,
                label: "`const` declares a value, not a function".into(),
            });
        }
        let (name, name_span) = self.expect_ident_recover("constant name after `const`")?;
        let ty_from = self.pos;
        let (ty, ty_span) = if self.eat(&Token::Colon) {
            let start = self.peek().span.start;
            let t = self.parse_type()?;
            (Some(t), Some(self.span_to_here(start)))
        } else {
            (None, None)
        };
        let ty_text = self.tokens_text(ty_from..self.pos);
        let several = self.check(&Token::Comma);
        if several {
            let tok = self.peek().clone();
            let err = ParseError::Expected {
                expected: "`=` and the value of the constant".into(),
                found: "`,`".into(),
                help: Some(format!(
                    "a `const` declares one name; write each constant on its own line: \
                     `const {name} = ...`"
                )),
                span: tok.span,
                label: "only one name per `const`".into(),
            };
            if !self.recovering() {
                return Err(err);
            }
            self.record(err);
            while self.eat(&Token::Comma) {
                self.expect_ident_recover("constant name")?;
                if self.eat(&Token::Colon) {
                    self.parse_type()?;
                }
            }
        }
        let (value, end) = if self.eat(&Token::Assign) {
            let e = self.parse_expression()?;
            let mut end = e.span.end;
            // Only reached when recovering: the values of the names already
            // reported, read so they do not become a second error.
            if several {
                while self.eat(&Token::Comma) {
                    end = self.parse_expression()?.span.end;
                }
            }
            (Some(e), end)
        } else {
            let example = format!("const {name}{ty_text} = value");
            self.const_without_value(&name, name_span.clone(), &example)?;
            (None, self.last_consumed_end().max(name_span.end))
        };
        Ok(Spanned::new(
            Stmt::Local {
                name,
                name_span,
                ty,
                ty_span,
                value,
                is_const: true,
            },
            kw.span.start..end,
        ))
    }

    /// A `const` (or `export const`, or `static const`) with no `=`. Its
    /// value can only be given where it is declared — nothing may assign it
    /// later — so a missing one is a mistake in the declaration itself.
    ///
    /// Reported at the constant's name, which is what has no value — the
    /// token after it is usually on the next line, or is the `end` of a
    /// class. `example` is the declaration written out correctly.
    ///
    /// Recorded and carried on from when recovering, as the editor does.
    pub(crate) fn const_without_value(
        &mut self,
        name: &str,
        name_span: std::ops::Range<usize>,
        example: &str,
    ) -> Result<(), ParseError> {
        let err = ParseError::ConstWithoutValue {
            name: name.to_string(),
            example: example.to_string(),
            span: name_span,
        };
        if !self.recovering() {
            return Err(err);
        }
        self.record(err);
        Ok(())
    }

    /// The tokens at `range` written back out, for quoting a type the
    /// author wrote in a suggested fix: `table<string>`, `fn(integer) -> T`.
    pub(crate) fn tokens_text(&self, range: std::ops::Range<usize>) -> String {
        let mut out = String::new();
        for tok in &self.tokens[range] {
            match &tok.value {
                Token::Identifier(name) => out.push_str(name),
                Token::Colon => out.push_str(": "),
                Token::Comma => out.push_str(", "),
                Token::Arrow => out.push_str(" -> "),
                other => out.push_str(other.lexeme().unwrap_or("?")),
            }
        }
        out
    }
}
