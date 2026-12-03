//! Port of Symfony's `LexerTest` (plus `Token` / `TokenStream` behaviour and
//! a few cross-checks from the TypeScript port).
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::{Error, Lexer, Token, TokenStream, TokenType, TokenValue};
use std::time::Instant;

fn tok(kind: TokenType, value: &str, cursor: usize) -> Token {
    Token::new(kind, TokenValue::Str(value.to_owned()), cursor)
}
fn name(v: &str, c: usize) -> Token {
    tok(TokenType::Name, v, c)
}
fn string(v: &str, c: usize) -> Token {
    tok(TokenType::String, v, c)
}
fn op(v: &str, c: usize) -> Token {
    tok(TokenType::Operator, v, c)
}
fn punct(v: &str, c: usize) -> Token {
    tok(TokenType::Punctuation, v, c)
}
fn int(v: i64, c: usize) -> Token {
    Token::new(TokenType::Number, TokenValue::Int(v), c)
}
fn float(v: f64, c: usize) -> Token {
    Token::new(TokenType::Number, TokenValue::Float(v), c)
}

fn syntax_message(expression: &str) -> String {
    match Lexer::new().tokenize(expression) {
        Ok(s) => panic!(
            "expected a SyntaxError for `{}`, got tokens:\n{}",
            expression, s
        ),
        Err(Error::Syntax(m)) => m,
        Err(e) => panic!("expected a SyntaxError, got {:?}", e),
    }
}

/// PHP `testTokenize` (the EOF token is appended like the PHP test does).
fn check_tokenize(mut tokens: Vec<Token>, expression: &str) {
    tokens.push(Token::new(
        TokenType::Eof,
        TokenValue::None,
        expression.len() + 1,
    ));
    let stream = Lexer::new().tokenize(expression).unwrap();
    assert_eq!(
        stream.tokens(),
        tokens.as_slice(),
        "expression: {}",
        expression
    );
    assert_eq!(stream.expression(), expression);
}

#[test]
fn tokenize_data_provider() {
    // NOTE: PHP compares with assertEquals (loose), so `1990` (int) equals the
    // float produced by `1.99E+3`; here the exact PHP type (float) is asserted.
    check_tokenize(vec![name("a", 3)], "  a  ");
    check_tokenize(vec![name("a", 1)], "a");
    check_tokenize(vec![string("foo", 1)], "\"foo\"");
    check_tokenize(vec![string("foo\"bar\\baz", 1)], r#""foo\"bar\\baz""#);
    check_tokenize(vec![int(3, 1)], "3");
    check_tokenize(vec![op("+", 1)], "+");
    check_tokenize(vec![punct(".", 1)], ".");
    check_tokenize(
        vec![
            punct("(", 1),
            int(3, 2),
            op("+", 4),
            int(5, 6),
            punct(")", 7),
            op("~", 9),
            name("foo", 11),
            punct("(", 14),
            string("bar", 15),
            punct(")", 20),
            punct(".", 21),
            name("baz", 22),
            punct("[", 25),
            int(4, 26),
            punct("]", 27),
            op("-", 29),
            float(1990.0, 31),
            op("+", 39),
            op("~", 41),
            name("qux", 42),
        ],
        "(3 + 5) ~ foo(\"bar\").baz[4] - 1.99E+3 + ~qux",
    );
    check_tokenize(vec![op("..", 1)], "..");
    check_tokenize(vec![int(23, 1), op("..", 3), int(26, 5)], "23..26");
    check_tokenize(vec![string("#foo", 1)], "'#foo'");
    check_tokenize(vec![string("#foo", 1)], "\"#foo\"");
    check_tokenize(
        vec![
            name("foo", 1),
            punct(".", 4),
            name("not", 5),
            op("in", 9),
            punct("[", 12),
            name("bar", 13),
            punct("]", 16),
        ],
        "foo.not in [bar]",
    );
    check_tokenize(vec![float(0.787, 1)], "0.787");
    check_tokenize(vec![float(0.1234, 1)], ".1234");
    check_tokenize(vec![float(188165.1178, 1)], "188_165.1_178");
    check_tokenize(vec![op("-", 1), float(7189000000.0, 2)], "-.7_189e+10");
    check_tokenize(vec![int(65536, 1)], "65536 /* this is 2^16 */");
    check_tokenize(
        vec![int(2, 1), op("*", 21), int(4, 23)],
        "2 /* /* comment1 */ * 4",
    );
    check_tokenize(
        vec![
            string("/* this is", 1),
            op("~", 14),
            string("not a comment */", 16),
        ],
        "\"/* this is\" ~ \"not a comment */\"",
    );
    check_tokenize(
        vec![string("/* this is not a comment */", 1)],
        "\"/* this is not a comment */\"",
    );
    check_tokenize(
        vec![name("foo", 1), op("xor", 5), name("bar", 9)],
        "foo xor bar",
    );
}

#[test]
fn tokenize_multiline_comment() {
    let expression = [
        "/**",
        " * This is 2^16, even if we could have",
        " * used the hexadecimal representation 0x10000. Just a",
        " * matter of taste! \u{1F642}",
        " */",
        "65536 and",
        "/*",
        " This time, only one star to start the comment and that's it.",
        " It is valid too!",
        " */",
        "65535 /* this is 2^16 - 1 */",
    ]
    .join("\n");

    let tokens = vec![
        int(65536, 128),
        op("and", 134),
        int(65535, 225),
        Token::new(TokenType::Eof, TokenValue::None, expression.len() + 1),
    ];
    let stream = Lexer::new().tokenize(&expression).unwrap();
    assert_eq!(stream.tokens(), tokens.as_slice());
    // PHP: the stream keeps the expression with "\n" replaced by " ".
    assert_eq!(stream.expression(), expression.replace('\n', " "));
}

#[test]
fn tokenize_throws_error_with_message() {
    assert_eq!(
        syntax_message("service(faulty.expression.example').dummyMethod()"),
        "Unexpected character \"'\" around position 33 for expression `service(faulty.expression.example').dummyMethod()`."
    );
}

#[test]
fn tokenize_throws_error_on_unclosed_brace() {
    assert_eq!(
        syntax_message("service(unclosed.expression.dummyMethod()"),
        "Unclosed \"(\" around position 7 for expression `service(unclosed.expression.dummyMethod()`."
    );
}

#[test]
fn tokenize_throws_error_on_unclosed_comment() {
    let big = "/* ".repeat(10000);
    for (expression, position) in [
        ("1 /* 2 * 3".to_owned(), 2),
        ("1 /* 2 */ + 3 /* 4".to_owned(), 14),
        (big, 0),
    ] {
        let msg = syntax_message(&expression);
        let prefix = format!(
            "Unclosed comment around position {} for expression `",
            position
        );
        assert!(
            msg.contains(&prefix),
            "message {:?} does not contain {:?}",
            &msg[..msg.len().min(80)],
            prefix
        );
    }
}

#[test]
fn tokenize_on_not_opened_bracket() {
    assert_eq!(
        syntax_message("service)not.opened.expression.dummyMethod()"),
        "Unexpected \")\" around position 7 for expression `service)not.opened.expression.dummyMethod()`."
    );
}

#[test]
fn tokenize_unterminated_string_is_linear() {
    let expression = format!("\"{}\\", "\\a".repeat(30));
    let start = Instant::now();
    let result = Lexer::new().tokenize(&expression);
    let elapsed = start.elapsed();
    assert!(
        matches!(result, Err(Error::Syntax(_))),
        "expected SyntaxError"
    );
    assert!(elapsed.as_secs_f64() < 0.5, "took {:?}", elapsed);
}

// ---- cross-checks from the TypeScript port ----

#[test]
fn ts_integer_and_float_with_underscores() {
    check_tokenize(
        vec![int(1_000_000, 1), op("and", 11), int(2, 15)],
        "1_000_000 and 2",
    );
    check_tokenize(
        vec![float(3.1415, 1), op("or", 9), float(1.0, 12)],
        "3.14_15 or 1.0_0",
    );
}

#[test]
fn ts_arithmetic_and_comparison() {
    check_tokenize(
        vec![
            name("User", 1),
            punct(".", 5),
            name("age", 6),
            op("+", 10),
            int(5, 12),
            op(">", 14),
            int(21, 16),
            op("and", 19),
            name("User", 23),
            punct(".", 27),
            name("score", 28),
            op("*", 34),
            int(2, 36),
            op("<=", 38),
            int(200, 41),
        ],
        "User.age + 5 > 21 and User.score * 2 <= 200",
    );
}

#[test]
fn ts_mismatched_bracket() {
    assert!(syntax_message("(]").contains("Unclosed \"(\""));
}

fn has(expression: &str, kind: TokenType, value: &str) -> bool {
    Lexer::new()
        .tokenize(expression)
        .unwrap()
        .tokens()
        .iter()
        .any(|t| t.test(kind, Some(value)))
}

#[test]
fn ts_word_operator_boundaries() {
    assert!(has("true and(false)", TokenType::Operator, "and"));
    assert!(has("false or(true)", TokenType::Operator, "or"));
    assert!(has("not(true)", TokenType::Operator, "not"));
    assert!(!has("notable", TokenType::Operator, "not"));
    assert!(has("notable", TokenType::Name, "notable"));
    // The TS port treats `)and(` as an operator; PHP's lookbehind only allows
    // start-of-string, whitespace or `(` before a word operator, so it is a name.
    assert!(!has("(true)and(false)", TokenType::Operator, "and"));
    assert!(has("(true)and(false)", TokenType::Name, "and"));
    assert!(!has("foo.not", TokenType::Operator, "not"));
    assert!(has("foo.not", TokenType::Name, "not"));
}

// ---- Token ----

#[test]
fn token_to_string() {
    assert_eq!(name("foo", 7).to_string(), "  7 NAME        foo");
    assert_eq!(int(3, 1).to_string(), "  1 NUMBER      3");
    assert_eq!(
        Token::new(TokenType::Punctuation, TokenValue::None, 2).to_string(),
        "  2 PUNCTUATION "
    );
    assert_eq!(
        Token::new(TokenType::Eof, TokenValue::None, 12).to_string(),
        " 12 END OF EXPRESSION "
    );
}

#[test]
fn token_test() {
    let t = name("foo", 1);
    assert!(t.test(TokenType::Name, Some("foo")));
    assert!(t.test(TokenType::Name, None));
    assert!(!t.test(TokenType::Number, Some("foo")));
    assert!(!t.test(TokenType::Name, Some("bar")));
    let p = Token::new(TokenType::Punctuation, TokenValue::None, 1);
    assert!(p.test(TokenType::Punctuation, None));
    assert!(!p.test(TokenType::Punctuation, Some(".")));
}

/// PHP `Token::test` compares with `==`, so `number 42` tests true for "42".
#[test]
fn token_test_number_value_loose_comparison() {
    let t = int(42, 1);
    assert!(t.test(TokenType::Number, Some("42")));
    assert!(!t.test(TokenType::Number, Some("43")));
}

// ---- TokenStream ----

#[test]
fn token_stream_to_string_joins_with_newline() {
    let t1 = name("foo", 1);
    let t2 = int(42, 2);
    let ts = TokenStream::new(vec![t1.clone(), t2.clone()], "foo 42");
    assert_eq!(ts.to_string(), format!("{}\n{}", t1, t2));
}

#[test]
fn token_stream_current_next_and_end() {
    let t1 = name("foo", 1);
    let t2 = int(42, 5);
    let mut ts = TokenStream::new(vec![t1.clone(), t2.clone()], "foo 42");
    assert_eq!(ts.current(), &t1);
    ts.next().unwrap();
    assert_eq!(ts.current(), &t2);
    let err = ts.next().unwrap_err();
    assert_eq!(
        err.message(),
        "Unexpected end of expression around position 5 for expression `foo 42`."
    );
}

#[test]
fn token_stream_expect() {
    let t1 = name("foo", 1);
    let t2 = int(42, 5);
    let mut ts = TokenStream::new(vec![t1, t2.clone()], "foo 42");
    // type mismatch with value and custom message
    let err = ts
        .expect(TokenType::Number, Some("bar"), Some("Custom error"))
        .unwrap_err();
    assert_eq!(
        err.message(),
        "Custom error. Unexpected token \"name\" of value \"foo\" (\"number\" expected with value \"bar\") around position 1 for expression `foo 42`."
    );
    // type only, no message
    let err = ts.expect(TokenType::Number, None, None).unwrap_err();
    assert_eq!(
        err.message(),
        "Unexpected token \"name\" of value \"foo\" (\"number\" expected) around position 1 for expression `foo 42`."
    );
    // value mismatch
    assert!(ts.expect(TokenType::Name, Some("bar"), None).is_err());
    // match advances
    ts.expect(TokenType::Name, Some("foo"), None).unwrap();
    assert_eq!(ts.current(), &t2);
}

#[test]
fn token_stream_is_eof_and_expression() {
    let ts = TokenStream::new(vec![Token::new(TokenType::Eof, TokenValue::None, 3)], "");
    assert!(ts.is_eof());
    let ts = TokenStream::new(vec![name("foo", 1)], "foo");
    assert!(!ts.is_eof());
    assert_eq!(ts.expression(), "foo");
}

#[test]
#[should_panic]
fn token_stream_requires_at_least_one_token() {
    let _ = TokenStream::new(vec![], "expr");
}
