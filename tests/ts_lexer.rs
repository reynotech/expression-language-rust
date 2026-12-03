//! Literal port of the TypeScript `lexer.test.ts` (the TS tests are the source
//! of truth). Test names encode the describe/test path.
//!
//! Translation notes:
//! * JS `expression.length` counts UTF-16 code units: `js_len()` does the same.
//! * Integral JS numbers are `TokenValue::Int`, JS floats (or literals written
//!   with a decimal point / exponent) are `TokenValue::Float`.
//! * TS `toStrictEqual(TokenStream)` compares the tokens and the expression.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]
#![allow(non_snake_case)]

use expression_language::{Dialect, Error, Lexer, Token, TokenStream, TokenType, TokenValue};

fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn name(v: &str, c: usize) -> Token {
    Token::new(TokenType::Name, TokenValue::Str(v.into()), c)
}
fn string(v: &str, c: usize) -> Token {
    Token::new(TokenType::String, TokenValue::Str(v.into()), c)
}
fn int(v: i64, c: usize) -> Token {
    Token::new(TokenType::Number, TokenValue::Int(v), c)
}
fn float(v: f64, c: usize) -> Token {
    Token::new(TokenType::Number, TokenValue::Float(v), c)
}
fn op(v: &str, c: usize) -> Token {
    Token::new(TokenType::Operator, TokenValue::Str(v.into()), c)
}
fn punct(v: &str, c: usize) -> Token {
    Token::new(TokenType::Punctuation, TokenValue::Str(v.into()), c)
}
fn eof(c: usize) -> Token {
    Token::new(TokenType::Eof, TokenValue::None, c)
}

fn assert_stream_eq(actual: &TokenStream, expected: &TokenStream) {
    assert_eq!(actual.tokens(), expected.tokens());
    assert_eq!(actual.expression(), expected.expression());
}

fn syntax_message<T: std::fmt::Debug>(r: Result<T, Error>) -> String {
    match r {
        Err(Error::Syntax(m)) => m,
        other => panic!("expected a SyntaxError, got {:?}", other),
    }
}

fn types(expression: &str) -> Vec<String> {
    Lexer::with_dialect(Dialect::Js)
        .tokenize(expression)
        .unwrap()
        .tokens()
        .iter()
        .map(|t| format!("{}:{}", t.kind, t.value))
        .collect()
}

fn getTokenizeData() -> Vec<(Vec<Token>, &'static str)> {
    vec![
        (vec![name("a", 3)], "  a  "),
        (vec![name("a", 1)], "a"),
        (vec![string("foo", 1)], "\"foo\""),
        (vec![int(3, 1)], "3"),
        (vec![op("+", 1)], "+"),
        (vec![punct(".", 1)], "."),
        (
            vec![
                punct("(", 1),
                int(3, 2),
                op("+", 4),
                int(5, 6),
                punct(")", 7),
            ],
            "(3 + 5)",
        ),
        (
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
        ),
        (vec![op("..", 1)], ".."),
        (vec![int(23, 1), op("..", 3), int(26, 5)], "23..26"),
        (vec![string("#foo", 1)], "'#foo'"),
        (vec![string("#foo", 1)], "\"#foo\""),
        (vec![string("it's", 1)], "'it\\'s'"),
        (vec![string("a\"b", 1)], "\"a\\\"b\""),
        (vec![string("c:\\tmp", 1)], "'c:\\\\tmp'"),
        (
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
        ),
        (vec![float(0.787, 1)], "0.787"),
        (vec![float(0.1234, 1)], ".1234"),
        (vec![float(188165.1178, 1)], "188_165.1_178"),
        (vec![op("-", 1), float(7189000000.0, 2)], "-.7_189e+10"),
        (vec![int(65536, 1)], "65536 /* this is 2^16 */"),
        (
            vec![int(2, 1), op("*", 21), int(4, 23)],
            "2 /* /* comment1 */ * 4",
        ),
        (
            vec![
                string("/* this is", 1),
                op("~", 14),
                string("not a comment */", 16),
            ],
            "\"/* this is\" ~ \"not a comment */\"",
        ),
        (
            vec![string("/* this is not a comment */", 1)],
            "\"/* this is not a comment */\"",
        ),
    ]
}

#[test]
fn lexer_tests__should_tokenize_the_expression_correctly() {
    let lexer = Lexer::with_dialect(Dialect::Js);
    let mut failures = Vec::new();
    for (expected_tokens, expression) in getTokenizeData() {
        let mut tokens = expected_tokens;
        tokens.push(eof(js_len(expression) + 1));
        let token_stream = TokenStream::new(tokens, expression);
        match lexer.tokenize(expression) {
            Ok(tokenized) => {
                if tokenized.tokens() != token_stream.tokens()
                    || tokenized.expression() != token_stream.expression()
                {
                    failures.push(format!(
                        "expression `{}`:\n  expected {:?}\n  actual   {:?}",
                        expression,
                        token_stream.tokens(),
                        tokenized.tokens()
                    ));
                }
            }
            Err(e) => failures.push(format!("expression `{}`: error {}", expression, e)),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn lexer_tests__should_tokenize_multiline_comments_correctly() {
    let expression = "\n          /**\n            * This is 2^16, even if we could have\n            * used the hexadecimal representation 0x10000. Just a\n            * matter of taste! \u{1F642}\n          */\n          65536 and\n          /*\n           This time, only one star to start the comment and that's it.\n           It is valid too!\n           */\n          65535 /* this is 2^16 - 1 */";

    let tokens = vec![
        int(65536, 189),
        op("and", 195),
        int(65535, 336),
        eof(js_len(expression) + 1),
    ];

    let token_stream = TokenStream::new(tokens, expression.replace('\n', " "));
    assert_stream_eq(
        &Lexer::with_dialect(Dialect::Js)
            .tokenize(expression)
            .unwrap(),
        &token_stream,
    );
}

#[test]
fn lexer_tests__should_throw_a_syntaxerror_with_a_message_when_there_is_an_unexpected_character() {
    let expression = "service(faulty.expression.example').dummyMethod()";
    assert_eq!(
        syntax_message(Lexer::with_dialect(Dialect::Js).tokenize(expression)),
        "Unexpected character \"'\" around position 33 for expression `service(faulty.expression.example').dummyMethod()`."
    );
}

#[test]
fn lexer_tests__should_throw_a_syntaxerror_when_there_is_an_unclosed_brace() {
    let expression = "service(unclosed.expression.dummyMethod()";
    assert_eq!(
        syntax_message(Lexer::with_dialect(Dialect::Js).tokenize(expression)),
        "Unclosed \"(\" around position 7 for expression `service(unclosed.expression.dummyMethod()`."
    );
}

#[test]
fn lexer_tests__should_throw_a_syntaxerror_when_there_is_an_unexpected_closing_bracket() {
    let expression = "service)not.opened.expression.dummyMethod()";
    assert_eq!(
        syntax_message(Lexer::with_dialect(Dialect::Js).tokenize(expression)),
        "Unexpected \")\" around position 7 for expression `service)not.opened.expression.dummyMethod()`."
    );
}

#[test]
fn lexer_tests__should_tokenize_integer_with_underscores() {
    let expression = "1_000_000 and 2";
    let tokens = vec![
        int(1000000, 1),
        op("and", 11),
        int(2, 15),
        eof(js_len(expression) + 1),
    ];
    let token_stream = TokenStream::new(tokens, expression);
    assert_stream_eq(
        &Lexer::with_dialect(Dialect::Js)
            .tokenize(expression)
            .unwrap(),
        &token_stream,
    );
}

#[test]
fn lexer_tests__should_tokenize_float_with_underscores() {
    let expression = "3.14_15 or 1.0_0";
    let tokens = vec![
        float(3.1415, 1),
        op("or", 9),
        float(1.0, 12),
        eof(js_len(expression) + 1),
    ];
    let token_stream = TokenStream::new(tokens, expression);
    assert_stream_eq(
        &Lexer::with_dialect(Dialect::Js)
            .tokenize(expression)
            .unwrap(),
        &token_stream,
    );
}

#[test]
fn lexer_tests__should_tokenize_an_expression_with_arithmetic_and_comparison_operators_correctly() {
    let expression = "User.age + 5 > 21 and User.score * 2 <= 200";
    let tokens = vec![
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
        eof(js_len(expression) + 1),
    ];
    let token_stream = TokenStream::new(tokens, expression);
    assert_stream_eq(
        &Lexer::with_dialect(Dialect::Js)
            .tokenize(expression)
            .unwrap(),
        &token_stream,
    );
}

#[test]
fn lexer_tests__should_throw_syntaxerror_for_unclosed_bracket() {
    let expression = "(]";
    let r = Lexer::with_dialect(Dialect::Js).tokenize(expression);
    assert!(matches!(r, Err(Error::Syntax(_))), "got {:?}", r);
    assert!(
        syntax_message(Lexer::with_dialect(Dialect::Js).tokenize(expression))
            .contains("Unclosed \"(\"")
    );
}

#[test]
fn lexer_tests__word_operator_boundary__should_tokenize_and_without_space_before_open_paren() {
    let t = types("true and(false)");
    assert!(t.contains(&"operator:and".to_string()), "{:?}", t);
}

#[test]
fn lexer_tests__word_operator_boundary__should_tokenize_or_without_space_before_open_paren() {
    let t = types("false or(true)");
    assert!(t.contains(&"operator:or".to_string()), "{:?}", t);
}

#[test]
fn lexer_tests__word_operator_boundary__should_tokenize_not_without_space_before_open_paren() {
    let t = types("not(true)");
    assert!(t.contains(&"operator:not".to_string()), "{:?}", t);
}

#[test]
fn lexer_tests__word_operator_boundary__should_not_tokenize_not_as_operator_when_it_is_part_of_a_name(
) {
    let t = types("notable");
    assert!(!t.contains(&"operator:not".to_string()), "{:?}", t);
    assert!(t.contains(&"name:notable".to_string()), "{:?}", t);
}

#[test]
fn lexer_tests__word_operator_boundary__should_tokenize_and_adjacent_to_closing_and_opening_parens()
{
    let t = types("(true)and(false)");
    assert!(t.contains(&"operator:and".to_string()), "{:?}", t);
}

#[test]
fn lexer_tests__word_operator_boundary__should_not_tokenize_a_word_operator_used_as_a_property_name(
) {
    let t = types("foo.not");
    assert!(!t.contains(&"operator:not".to_string()), "{:?}", t);
    assert!(t.contains(&"name:not".to_string()), "{:?}", t);
}
