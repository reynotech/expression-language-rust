//! The lexer: turns an expression string into a [`TokenStream`].

use crate::error::{Error, Result};
use crate::function::Dialect;
use crate::limits::{exceeded, ExecutionLimits, LimitKind};
use crate::token::{Token, TokenStream, TokenType, TokenValue};

/// Operators in the exact order Symfony's regular expression tries them
/// (first match wins). The flag marks word operators, which must be preceded
/// by start-of-string, a space or `(` and followed by a space or `(`.
const OPERATORS: &[(&str, bool)] = &[
    ("starts with", true),
    ("ends with", true),
    ("contains", true),
    ("matches", true),
    ("not in", true),
    ("not", true),
    ("xor", true),
    ("and", true),
    ("===", false),
    ("!==", false),
    ("or", true),
    ("||", false),
    ("&&", false),
    ("==", false),
    ("!=", false),
    (">=", false),
    ("<=", false),
    ("in", true),
    ("..", false),
    ("**", false),
    ("<<", false),
    (">>", false),
    ("!", false),
    ("|", false),
    ("^", false),
    ("&", false),
    ("<", false),
    (">", false),
    ("+", false),
    ("-", false),
    ("~", false),
    ("*", false),
    ("/", false),
    ("%", false),
];

/// The TypeScript package's operator order (`Lexer.SYMBOL_OPERATORS`). Word
/// operators are tried first; their boundary rule is in [`match_operator_js`].
const OPERATORS_JS: &[(&str, bool)] = &[
    ("starts with", true),
    ("ends with", true),
    ("contains", true),
    ("matches", true),
    ("not in", true),
    ("and", true),
    ("not", true),
    ("or", true),
    ("in", true),
    ("xor", true),
    ("===", false),
    ("!==", false),
    ("&&", false),
    ("||", false),
    ("==", false),
    ("!=", false),
    (">=", false),
    ("<=", false),
    ("<<", false),
    (">>", false),
    ("**", false),
    ("..", false),
    ("!", false),
    ("|", false),
    ("^", false),
    ("&", false),
    ("<", false),
    (">", false),
    ("+", false),
    ("-", false),
    ("~", false),
    ("*", false),
    ("/", false),
    ("%", false),
];

/// Tokenizes expressions.
///
/// A lexer can enforce the parse-time part of an
/// [`ExecutionLimits`]: the length of the expression
/// and the number of tokens.
///
/// ```
/// use expression_language::{Error, ExecutionLimits, LimitKind, Lexer};
///
/// let lexer = Lexer::with_limits(&ExecutionLimits::default().with_max_tokens(3));
/// assert!(lexer.tokenize("1 + 2").is_ok());
/// match lexer.tokenize("1 + 2 + 3").unwrap_err() {
///     Error::Limit(e) => assert_eq!(e.limit, LimitKind::MaxTokens),
///     other => panic!("{other:?}"),
/// }
/// ```
#[derive(Clone, Copy, Debug, Default)]
pub struct Lexer {
    dialect: Dialect,
    max_length: Option<usize>,
    max_tokens: Option<usize>,
}

impl Lexer {
    pub fn new() -> Self {
        Lexer {
            dialect: Dialect::Php,
            max_length: None,
            max_tokens: None,
        }
    }

    /// A lexer speaking the given [`Dialect`].
    pub fn with_dialect(dialect: Dialect) -> Self {
        Lexer {
            dialect,
            ..Lexer::new()
        }
    }

    /// A PHP-dialect lexer enforcing `max_expression_length` and `max_tokens`
    /// of the limits.
    pub fn with_limits(limits: &ExecutionLimits) -> Self {
        Lexer::new().limited_by(limits)
    }

    /// This lexer, enforcing `max_expression_length` and `max_tokens` of the
    /// limits (keeps the dialect).
    #[must_use]
    pub fn limited_by(mut self, limits: &ExecutionLimits) -> Self {
        self.max_length = limits.max_expression_length;
        self.max_tokens = limits.max_tokens;
        self
    }

    /// The dialect this lexer follows.
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Tokenizes an expression.
    pub fn tokenize(&self, expression: &str) -> Result<TokenStream> {
        self.tokenize_impl(expression, false)
    }

    /// Like [`tokenize`](Self::tokenize), also recording the byte range of
    /// every token ([`TokenStream::token_ranges`]), which
    /// [`Parser::parse_with_spans`](crate::Parser::parse_with_spans) needs.
    ///
    /// ```
    /// use expression_language::Lexer;
    ///
    /// let stream = Lexer::new().tokenize_with_spans("a + 12").unwrap();
    /// // a, +, 12 and the end of the expression
    /// assert_eq!(stream.token_ranges().unwrap(), &[(0, 1), (2, 3), (4, 6), (6, 6)]);
    /// ```
    pub fn tokenize_with_spans(&self, expression: &str) -> Result<TokenStream> {
        self.tokenize_impl(expression, true)
    }

    fn tokenize_impl(&self, expression: &str, record: bool) -> Result<TokenStream> {
        // before anything is copied or scanned
        if let Some(max) = self.max_length {
            if expression.len() > max {
                return Err(exceeded(
                    LimitKind::MaxExpressionLength,
                    max,
                    expression.len(),
                ));
            }
        }
        let expression: String = expression
            .chars()
            .map(|c| {
                if matches!(c, '\r' | '\n' | '\t' | '\x0b' | '\x0c') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let b = expression.as_bytes();
        let end = b.len();
        let js = self.dialect == Dialect::Js;
        // Token cursors are byte offsets in the PHP dialect and UTF-16 code
        // unit offsets (JS string indexes) in the JS dialect.
        let units: Vec<usize> = if js {
            let mut units = vec![0usize; end + 1];
            let mut acc = 0usize;
            for (i, ch) in expression.char_indices() {
                for slot in units.iter_mut().skip(i).take(ch.len_utf8()) {
                    *slot = acc;
                }
                acc += ch.len_utf16();
            }
            units[end] = acc;
            units
        } else {
            Vec::new()
        };
        let pos = |i: usize| if js { units[i] } else { i };
        let mut cursor = 0usize;
        let mut tokens: Vec<Token> = Vec::new();
        let mut brackets: Vec<(u8, usize)> = Vec::new();
        let mut ranges: Vec<(usize, usize)> = Vec::new();

        let syntax = |msg: String, at: usize| Error::syntax(msg, pos(at), &expression, None, None);

        let max_tokens = self.max_tokens.unwrap_or(usize::MAX);
        while cursor < end {
            if tokens.len() > max_tokens {
                return Err(exceeded(LimitKind::MaxTokens, max_tokens, tokens.len()));
            }
            let c = b[cursor];
            if c == b' ' {
                cursor += 1;
                continue;
            }
            let (token_start, token_count) = (cursor, tokens.len());

            let number_end = if js {
                match_number_js(b, cursor)
            } else {
                match_number(b, cursor)
            };
            if let Some(num_end) = number_end {
                let len = num_end - cursor;
                let text = expression[cursor..cursor + len].replace('_', "");
                tokens.push(Token::new(
                    TokenType::Number,
                    parse_number(&text),
                    pos(cursor) + 1,
                ));
                cursor += len;
            } else if matches!(c, b'(' | b'[' | b'{') {
                brackets.push((c, cursor));
                tokens.push(punct(&expression[cursor..cursor + 1], pos(cursor) + 1));
                cursor += 1;
            } else if matches!(c, b')' | b']' | b'}') {
                let Some((expect, cur)) = brackets.pop() else {
                    return Err(syntax(format!("Unexpected \"{}\".", c as char), cursor));
                };
                if c != closing(expect) {
                    return Err(syntax(format!("Unclosed \"{}\".", expect as char), cur));
                }
                tokens.push(punct(&expression[cursor..cursor + 1], pos(cursor) + 1));
                cursor += 1;
            } else if let Some(len) = match_string(b, cursor) {
                let value = if js {
                    unescape_js(&expression[cursor + 1..cursor + len - 1])
                } else {
                    let bytes = stripcslashes(&b[cursor + 1..cursor + len - 1]);
                    String::from_utf8_lossy(&bytes).into_owned()
                };
                tokens.push(Token::new(
                    TokenType::String,
                    TokenValue::Str(value),
                    pos(cursor) + 1,
                ));
                cursor += len;
            } else if let Some(comment_end) = match_comment(b, cursor, js) {
                cursor = comment_end;
            } else if c == b'/' && b.get(cursor + 1) == Some(&b'*') && !js {
                return Err(syntax("Unclosed comment.".into(), cursor));
            } else if let Some(op) = if js {
                match_operator_js(&expression, cursor)
            } else {
                match_operator(b, cursor)
            } {
                tokens.push(Token::new(
                    TokenType::Operator,
                    TokenValue::Str(op.to_owned()),
                    pos(cursor) + 1,
                ));
                cursor += op.len();
            } else if c == b'?' && b.get(cursor + 1) == Some(&b'.') {
                tokens.push(punct("?.", pos(cursor) + 1));
                cursor += 2;
            } else if c == b'?' && b.get(cursor + 1) == Some(&b'?') {
                tokens.push(punct("??", pos(cursor) + 1));
                cursor += 2;
            } else if matches!(c, b'.' | b',' | b'?' | b':') {
                tokens.push(punct(&expression[cursor..cursor + 1], pos(cursor) + 1));
                cursor += 1;
            } else if js {
                let name_len = match_name_js(&expression[cursor..]);
                if name_len == 0 {
                    let ch = expression[cursor..].chars().next().unwrap_or(' ');
                    return Err(syntax(format!("Unexpected character \"{}\".", ch), cursor));
                }
                tokens.push(Token::new(
                    TokenType::Name,
                    TokenValue::Str(expression[cursor..cursor + name_len].to_owned()),
                    pos(cursor) + 1,
                ));
                cursor += name_len;
            } else if is_name_start(c) {
                let mut j = cursor + 1;
                while j < end && is_name_char(b[j]) {
                    j += 1;
                }
                tokens.push(Token::new(
                    TokenType::Name,
                    TokenValue::Str(expression[cursor..j].to_owned()),
                    pos(cursor) + 1,
                ));
                cursor = j;
            } else {
                return Err(syntax(
                    format!("Unexpected character \"{}\".", c as char),
                    cursor,
                ));
            }
            if record && tokens.len() > token_count {
                ranges.push((token_start, cursor));
            }
        }

        if tokens.len() > max_tokens {
            return Err(exceeded(LimitKind::MaxTokens, max_tokens, tokens.len()));
        }
        tokens.push(Token::new(
            TokenType::Eof,
            TokenValue::None,
            pos(cursor) + 1,
        ));

        if let Some((expect, cur)) = brackets.pop() {
            return Err(syntax(format!("Unclosed \"{}\".", expect as char), cur));
        }

        let stream = TokenStream::new(tokens, expression);
        if record {
            ranges.push((end, end));
            return Ok(stream.with_ranges(ranges));
        }
        Ok(stream)
    }
}

fn punct(s: &str, cursor: usize) -> Token {
    Token::new(
        TokenType::Punctuation,
        TokenValue::Str(s.to_owned()),
        cursor,
    )
}

fn closing(open: u8) -> u8 {
    match open {
        b'(' => b')',
        b'[' => b']',
        _ => b'}',
    }
}

fn is_name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c >= 0x7f
}

fn is_name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x7f
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// `[0-9]+(_[0-9]+)*` starting at `i`; returns the end offset.
fn lnum(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    if j == i {
        return None;
    }
    loop {
        if j < b.len() && b[j] == b'_' {
            let mut k = j + 1;
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            if k > j + 1 {
                j = k;
                continue;
            }
        }
        return Some(j);
    }
}

/// `(?:\.LNUM|LNUM(?:\.(?!\.)LNUM?)?)(?:[eE][+-]?LNUM)?`
fn match_number(b: &[u8], i: usize) -> Option<usize> {
    let mut end;
    if b[i] == b'.' {
        end = lnum(b, i + 1)?;
    } else {
        end = lnum(b, i)?;
        if b.get(end) == Some(&b'.') && b.get(end + 1) != Some(&b'.') {
            end += 1;
            if let Some(e) = lnum(b, end) {
                end = e;
            }
        }
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let mut j = end + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if let Some(e) = lnum(b, j) {
            end = e;
        }
    }
    Some(end)
}

/// The source text of the number literal that starts at byte `offset` of
/// `expression` (separators included), as the PHP lexer reads it.
pub(crate) fn number_literal_at(expression: &str, offset: usize) -> Option<&str> {
    let b = expression.as_bytes();
    if offset >= b.len() {
        return None;
    }
    let end = match_number(b, offset)?;
    expression.get(offset..end)
}

/// `0 + "12"` in PHP: an int when it fits, a float otherwise.
fn parse_number(text: &str) -> TokenValue {
    let is_float = text.contains(['.', 'e', 'E']);
    if !is_float {
        if let Ok(i) = text.parse::<i64>() {
            return TokenValue::Int(i);
        }
    }
    TokenValue::Float(text.parse::<f64>().unwrap_or(f64::INFINITY))
}

/// Matches a quoted string (single or double) with backslash escapes.
/// Returns the length including both quotes.
fn match_string(b: &[u8], i: usize) -> Option<usize> {
    let quote = b[i];
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => {
                if j + 1 >= b.len() {
                    return None;
                }
                j += 2;
            }
            c if c == quote => return Some(j + 1 - i),
            _ => j += 1,
        }
    }
    None
}

fn match_operator(b: &[u8], i: usize) -> Option<&'static str> {
    for &(op, is_word) in OPERATORS {
        let ob = op.as_bytes();
        if !b[i..].starts_with(ob) {
            continue;
        }
        if is_word {
            let before_ok = i == 0 || matches!(b[i - 1], b' ' | b'(');
            let after_ok = matches!(b.get(i + ob.len()), Some(b' ' | b'('));
            if !(before_ok && after_ok) {
                continue;
            }
        }
        return Some(op);
    }
    None
}

/// PHP's `stripcslashes()`.
fn stripcslashes(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] != b'\\' || i + 1 >= s.len() {
            if s[i] != b'\\' {
                out.push(s[i]);
            }
            i += 1;
            continue;
        }
        i += 1;
        match s[i] {
            b'n' => out.push(b'\n'),
            b't' => out.push(b'\t'),
            b'r' => out.push(b'\r'),
            b'a' => out.push(0x07),
            b'v' => out.push(0x0b),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'x' if i + 1 < s.len() && s[i + 1].is_ascii_hexdigit() => {
                let mut v = 0u32;
                let mut n = 0;
                while n < 2 && i + 1 < s.len() && s[i + 1].is_ascii_hexdigit() {
                    v = v * 16 + (s[i + 1] as char).to_digit(16).unwrap();
                    i += 1;
                    n += 1;
                }
                out.push(v as u8);
            }
            b'0'..=b'7' => {
                let mut v = u32::from(s[i] - b'0');
                let mut n = 1;
                while n < 3 && i + 1 < s.len() && (b'0'..=b'7').contains(&s[i + 1]) {
                    v = v * 8 + u32::from(s[i + 1] - b'0');
                    i += 1;
                    n += 1;
                }
                out.push(v as u8);
            }
            other => out.push(other),
        }
        i += 1;
    }
    out
}

/// The TS `NUMBER_REGEX`:
/// `^(?:\d[\d_]*(?:\.\d[\d_]*)?|\.\d[\d_]*)(?:[eE][+-]?\d[\d_]*)?`
fn match_number_js(b: &[u8], i: usize) -> Option<usize> {
    let digits = |mut j: usize| {
        while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'_') {
            j += 1;
        }
        j
    };
    let is_digit = |j: usize| b.get(j).is_some_and(u8::is_ascii_digit);
    let mut end;
    if is_digit(i) {
        end = digits(i + 1);
        if b.get(end) == Some(&b'.') && is_digit(end + 1) {
            end = digits(end + 2);
        }
    } else if b[i] == b'.' && is_digit(i + 1) {
        end = digits(i + 2);
    } else {
        return None;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let mut j = end + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if is_digit(j) {
            end = digits(j + 1);
        }
    }
    Some(end)
}

/// The end offset of a comment starting at `i`, if any. PHP: `/* ... */`
/// (an unclosed one is an error, reported by the caller). TS:
/// `^/\*\*[\s\S]*?\*/|^/\*[\s\S]*?\*/`, which just does not match when unclosed.
fn match_comment(b: &[u8], i: usize, js: bool) -> Option<usize> {
    if b[i] != b'/' || b.get(i + 1) != Some(&b'*') {
        return None;
    }
    if js && b.get(i + 2) == Some(&b'*') {
        if let Some(e) = find(b, b"*/", i + 3) {
            return Some(e + 2);
        }
    }
    find(b, b"*/", i + 2).map(|e| e + 2)
}

/// Same class as the TS `NAME_REGEX` (`[a-zA-Z0-9_\x7f-\xff]`).
fn is_js_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || ('\u{7f}'..='\u{ff}').contains(&c)
}

/// Byte length of the name at the start of `s` (`0` when there is none).
fn match_name_js(s: &str) -> usize {
    let mut len = 0;
    for (n, ch) in s.chars().enumerate() {
        if !is_js_name_char(ch) || (n == 0 && ch.is_ascii_digit()) {
            break;
        }
        len += ch.len_utf8();
    }
    len
}

/// The TS `extractOperator`: word operators must not touch a name character or
/// a `.` on either side (a missing neighbour counts as a space).
fn match_operator_js(expression: &str, i: usize) -> Option<&'static str> {
    let rest = &expression[i..];
    for &(op, is_word) in OPERATORS_JS {
        if !rest.starts_with(op) {
            continue;
        }
        if is_word {
            let before = expression[..i].chars().next_back();
            let after = expression[i + op.len()..].chars().next();
            let boundary = |c: Option<char>| !c.is_some_and(|c| is_js_name_char(c) || c == '.');
            if !(boundary(before) && boundary(after)) {
                continue;
            }
        }
        return Some(op);
    }
    None
}

/// The TS `unescapeString`: only `\'`, `\"` and `\\` lose their backslash, any
/// other escape (`\d`, `\n`...) is kept as written.
fn unescape_js(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(&next) = chars.peek() {
                if matches!(next, '\'' | '"' | '\\') {
                    out.push(next);
                    chars.next();
                    continue;
                }
            }
        }
        out.push(ch);
    }
    out
}
