//! Tokens and token streams.

use crate::error::{Error, Result};
use crate::function::Dialect;
use std::fmt;

/// The kind of a [`Token`] (Symfony's `Token::*_TYPE` constants).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenType {
    Eof,
    Name,
    Number,
    String,
    Operator,
    Punctuation,
}

impl TokenType {
    /// The label Symfony uses in messages (`"end of expression"`, `"name"`...).
    pub fn as_str(self) -> &'static str {
        match self {
            TokenType::Eof => "end of expression",
            TokenType::Name => "name",
            TokenType::Number => "number",
            TokenType::String => "string",
            TokenType::Operator => "operator",
            TokenType::Punctuation => "punctuation",
        }
    }
}

impl fmt::Display for TokenType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The payload of a token.
#[derive(Clone, Debug, PartialEq)]
pub enum TokenValue {
    None,
    Str(String),
    Int(i64),
    Float(f64),
}

impl fmt::Display for TokenValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenValue::None => Ok(()),
            TokenValue::Str(s) => f.write_str(s),
            TokenValue::Int(i) => write!(f, "{}", i),
            TokenValue::Float(x) => f.write_str(&crate::ops::float_to_string(*x)),
        }
    }
}

/// A lexical token. `cursor` is the 1-based position in the source: a byte
/// offset in the PHP dialect, a UTF-16 code unit offset in the JS dialect
/// (`0` when the token has no position).
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenType,
    pub value: TokenValue,
    pub cursor: usize,
}

impl Token {
    pub fn new(kind: TokenType, value: TokenValue, cursor: usize) -> Self {
        Token {
            kind,
            value,
            cursor,
        }
    }

    /// The string value (`""` for numbers and EOF).
    pub fn str_value(&self) -> &str {
        match &self.value {
            TokenValue::Str(s) => s,
            _ => "",
        }
    }

    /// Tests the token for a type and, optionally, a string value.
    pub fn test(&self, kind: TokenType, value: Option<&str>) -> bool {
        self.kind == kind
            && match value {
                None => true,
                // PHP compares loosely: a number token matches its string form
                Some(v) => match &self.value {
                    TokenValue::Str(s) => s == v,
                    TokenValue::None => false,
                    other => other.to_string() == v,
                },
            }
    }
}

impl Token {
    /// The token as the given [`Dialect`] prints it. [`Dialect::Php`] is the
    /// `Display` output. [`Dialect::Js`] is the TypeScript `Token.toString()`:
    /// a missing cursor (`0`) is blank and a missing value reads `null`.
    pub fn display(&self, dialect: Dialect) -> String {
        match dialect {
            Dialect::Js => self.to_string_js(),
            Dialect::Php | Dialect::Strict => self.to_string(),
        }
    }

    /// The TypeScript `Token.toString()` layout, see [`display`](Self::display).
    pub fn to_string_js(&self) -> String {
        let cursor = if self.cursor == 0 {
            "   ".to_owned()
        } else {
            format!("{:>3}", self.cursor)
        };
        let value = match &self.value {
            TokenValue::None => "null".to_owned(),
            other => other.to_string(),
        };
        format!(
            "{} {:<11} {}",
            cursor,
            self.kind.as_str().to_uppercase(),
            value
        )
    }
}

/// `to_string()` for a [`Token`] in the TypeScript layout (see
/// [`Token::to_string_js`]).
///
/// It takes the token by value, so with this trait in scope (for instance
/// through `use expression_language::*`) `token.to_string()` on an owned
/// `Token` resolves to it before `ToString::to_string(&self)`, mirroring the
/// TS `toString()`. `Display` (and so `to_string()` on a `&Token` or without
/// this trait in scope) stays the PHP layout.
pub trait TokenToStringJs {
    fn to_string(self) -> String;
}

impl TokenToStringJs for Token {
    fn to_string(self) -> String {
        self.to_string_js()
    }
}

impl fmt::Display for Token {
    /// Same layout as Symfony: `%3d %-11s %s` (a missing value prints as empty).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:>3} {:<11} {}",
            self.cursor,
            self.kind.as_str().to_uppercase(),
            self.value
        )
    }
}

/// A sequence of tokens with a moving cursor.
#[derive(Clone, Debug)]
pub struct TokenStream {
    tokens: Vec<Token>,
    expression: String,
    position: usize,
    /// byte range of each token in `expression`, when the lexer recorded them
    ranges: Option<Vec<(usize, usize)>>,
}

impl TokenStream {
    /// `tokens` must end with an EOF token.
    pub fn new(tokens: Vec<Token>, expression: impl Into<String>) -> Self {
        assert!(
            !tokens.is_empty(),
            "TokenStream requires at least one token."
        );
        TokenStream {
            tokens,
            expression: expression.into(),
            position: 0,
            ranges: None,
        }
    }

    /// Attaches the byte range of every token (see
    /// [`Lexer::tokenize_with_spans`](crate::Lexer::tokenize_with_spans)).
    pub(crate) fn with_ranges(mut self, ranges: Vec<(usize, usize)>) -> Self {
        debug_assert_eq!(ranges.len(), self.tokens.len());
        self.ranges = Some(ranges);
        self
    }

    /// The byte range `(start, end)` of every token in
    /// [`expression`](Self::expression), when the stream comes from
    /// [`Lexer::tokenize_with_spans`](crate::Lexer::tokenize_with_spans)
    /// (`None` otherwise). The end of the last (EOF) token is the length of
    /// the expression.
    pub fn token_ranges(&self) -> Option<&[(usize, usize)]> {
        self.ranges.as_deref()
    }

    /// The index of the current token.
    pub fn position(&self) -> usize {
        self.position
    }

    /// The current token.
    pub fn current(&self) -> &Token {
        &self.tokens[self.position]
    }

    /// Moves to the next token.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<()> {
        if self.position + 1 >= self.tokens.len() {
            return Err(Error::syntax(
                "Unexpected end of expression.",
                self.current().cursor,
                &self.expression,
                None,
                None,
            ));
        }
        self.position += 1;
        Ok(())
    }

    /// Consumes the current token if it matches, errors otherwise.
    pub fn expect(
        &mut self,
        kind: TokenType,
        value: Option<&str>,
        message: Option<&str>,
    ) -> Result<()> {
        let token = self.current();
        if !token.test(kind, value) {
            let prefix = match message {
                Some(m) if !m.is_empty() => format!("{}. ", m),
                _ => String::new(),
            };
            let with_value = match value {
                Some(v) if !v.is_empty() => format!(" with value \"{}\"", v),
                _ => String::new(),
            };
            return Err(Error::syntax(
                format!(
                    "{}Unexpected token \"{}\" of value \"{}\" (\"{}\" expected{}).",
                    prefix, token.kind, token.value, kind, with_value
                ),
                token.cursor,
                &self.expression,
                None,
                None,
            ));
        }
        self.next()
    }

    /// Whether the end of the stream was reached.
    pub fn is_eof(&self) -> bool {
        self.current().kind == TokenType::Eof
    }

    /// The source expression.
    pub fn expression(&self) -> &str {
        &self.expression
    }

    /// All the tokens.
    pub fn tokens(&self) -> &[Token] {
        &self.tokens
    }
}

impl TokenStream {
    /// The stream in the TypeScript layout (`Token::to_string_js()` per line).
    pub fn to_string_js(&self) -> String {
        let lines: Vec<String> = self.tokens.iter().map(Token::to_string_js).collect();
        lines.join("\n")
    }
}

impl fmt::Display for TokenStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<String> = self.tokens.iter().map(ToString::to_string).collect();
        f.write_str(&lines.join("\n"))
    }
}
