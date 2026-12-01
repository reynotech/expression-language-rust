//! Literal port of the TypeScript `parser.test.ts` (the TS tests are the source
//! of truth). Test names encode the describe/test path.
//!
//! Translation notes:
//! * TS compares `node.toString()` (a tree dump). Rust compares `Node::tree()`
//!   (the equivalent tree dump, stricter about value types: the TS
//!   `ConstantNode('3')` of `createGetAttrNode(..., '3', ARRAY_CALL)` is built
//!   as `Int(3)` because the TS `toString` is type blind).
//! * `new ArgumentsNode()` is an empty `Vec<Node>`; `ArgumentsNode.addElement`
//!   is `vec.push`.
//! * `Parser.parse(stream)` without names is `parse(stream, &[], 0)`.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]
#![allow(non_snake_case)]

use expression_language::{
    ArrayNode, Dialect, Error, GetAttrType, Lexer, Name, Node, Parser, Token, TokenStream,
    TokenType, TokenValue, Value, IGNORE_UNKNOWN_FUNCTIONS, IGNORE_UNKNOWN_VARIABLES,
};

fn names(list: &[&str]) -> Vec<Name> {
    list.iter().map(|n| Name::new(*n)).collect()
}

fn new_parser() -> Parser {
    Parser::new(Vec::<String>::new()).with_dialect(Dialect::Js)
}

fn syntax_message<T: std::fmt::Debug>(r: Result<T, Error>) -> String {
    match r {
        Err(Error::Syntax(m)) => m,
        other => panic!("expected a SyntaxError, got {:?}", other),
    }
}

/// `expect(fn).toThrow(SyntaxError)` + `toThrow(substring)`.
fn assert_syntax_error_containing<T: std::fmt::Debug>(r: Result<T, Error>, needle: &str) {
    let m = syntax_message(r);
    assert!(
        m.contains(needle),
        "message `{}` does not contain `{}`",
        m,
        needle
    );
}

/// Runs `f` on a thread with a big stack: deep trees recurse when dropped.
fn big_stack<F: FnOnce() + Send + 'static>(f: F) {
    std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

fn int(i: i64) -> Node {
    Node::constant(Value::Int(i))
}
fn s(v: &str) -> Node {
    Node::constant(Value::String(v.into()))
}
fn b(v: bool) -> Node {
    Node::constant(Value::Bool(v))
}
fn var(n: &str) -> Node {
    Node::name(n)
}
fn ident(n: &str) -> Node {
    Node::identifier(n, false)
}
fn ident_ns(n: &str) -> Node {
    Node::identifier(n, true)
}
fn get_attr(node: Node, attr: Node, args: Vec<Node>, kind: GetAttrType, null_safe: bool) -> Node {
    Node::get_attr(node, attr, args, kind, null_safe)
}

/// `createGetAttrNode(node, item, type)`.
fn create_get_attr_node(node: Node, item: Node, kind: GetAttrType) -> Node {
    get_attr(node, item, vec![], kind, false)
}

fn getParseData() -> Vec<(Node, &'static str, Vec<Name>)> {
    let args = vec![s("arg1"), int(2), b(true)];

    let array = {
        let mut a = ArrayNode::new();
        a.add_element(var("bar"), None);
        Node::array(a)
    };

    vec![
        (var("a"), "a", names(&["a"])),
        (s("a"), "\"a\"", vec![]),
        (int(3), "3", vec![]),
        (b(false), "false", vec![]),
        (b(true), "true", vec![]),
        (Node::constant(Value::Null), "null", vec![]),
        (Node::unary("-", int(3)), "-3", vec![]),
        (Node::binary("-", int(3), int(3)), "3 - 3", vec![]),
        (
            Node::binary("*", Node::binary("-", int(3), int(3)), int(2)),
            "(3 - 3) * 2",
            vec![],
        ),
        (
            get_attr(
                var("foo"),
                ident("bar"),
                vec![],
                GetAttrType::Property,
                false,
            ),
            "foo.bar",
            names(&["foo"]),
        ),
        (
            get_attr(var("foo"), ident("bar"), vec![], GetAttrType::Method, false),
            "foo.bar()",
            names(&["foo"]),
        ),
        (
            get_attr(var("foo"), ident("not"), vec![], GetAttrType::Method, false),
            "foo.not()",
            names(&["foo"]),
        ),
        (
            get_attr(var("foo"), ident("bar"), args, GetAttrType::Method, false),
            "foo.bar(\"arg1\", 2, true)",
            names(&["foo"]),
        ),
        (
            get_attr(var("foo"), int(3), vec![], GetAttrType::Array, false),
            "foo[3]",
            names(&["foo"]),
        ),
        (
            Node::conditional(b(true), Some(b(true)), b(false)),
            "true ? true : false",
            vec![],
        ),
        (
            Node::binary("matches", s("foo"), s("/foo/")),
            "\"foo\" matches \"/foo/\"",
            vec![],
        ),
        (
            Node::binary("starts with", s("foo"), s("f")),
            "\"foo\" starts with \"f\"",
            vec![],
        ),
        (
            Node::binary("ends with", s("foo"), s("f")),
            "\"foo\" ends with \"f\"",
            vec![],
        ),
        (
            Node::binary("contains", s("foo"), s("f")),
            "\"foo\" contains \"f\"",
            vec![],
        ),
        (
            get_attr(
                var("foo"),
                ident_ns("bar"),
                vec![],
                GetAttrType::Property,
                false,
            ),
            "foo?.bar",
            names(&["foo"]),
        ),
        (
            get_attr(
                var("foo"),
                ident_ns("bar"),
                vec![],
                GetAttrType::Method,
                false,
            ),
            "foo?.bar()",
            names(&["foo"]),
        ),
        (
            get_attr(
                var("foo"),
                ident_ns("not"),
                vec![],
                GetAttrType::Method,
                false,
            ),
            "foo?.not()",
            names(&["foo"]),
        ),
        (
            get_attr(var("foo"), int(0), vec![], GetAttrType::Array, true),
            "foo?.[0]",
            names(&["foo"]),
        ),
        (
            Node::null_coalesce(
                get_attr(
                    var("foo"),
                    ident("bar"),
                    vec![],
                    GetAttrType::Property,
                    false,
                ),
                s("default"),
            ),
            "foo.bar ?? \"default\"",
            names(&["foo"]),
        ),
        (
            Node::null_coalesce(
                get_attr(var("foo"), s("bar"), vec![], GetAttrType::Array, false),
                s("default"),
            ),
            "foo[\"bar\"] ?? \"default\"",
            names(&["foo"]),
        ),
        (
            create_get_attr_node(
                create_get_attr_node(
                    create_get_attr_node(
                        create_get_attr_node(var("foo"), ident("bar"), GetAttrType::Method),
                        ident("foo"),
                        GetAttrType::Method,
                    ),
                    ident("baz"),
                    GetAttrType::Property,
                ),
                int(3),
                GetAttrType::Array,
            ),
            "foo.bar().foo().baz[3]",
            names(&["foo"]),
        ),
        (var("bar"), "bar", names(&["bar"])),
        (
            Node::binary(
                "in",
                get_attr(
                    var("foo"),
                    ident("not"),
                    vec![],
                    GetAttrType::Property,
                    false,
                ),
                array,
            ),
            "foo.not in [bar]",
            names(&["foo", "bar"]),
        ),
        (
            Node::binary(
                "or",
                Node::unary("not", var("foo")),
                get_attr(
                    var("foo"),
                    ident("not"),
                    vec![],
                    GetAttrType::Property,
                    false,
                ),
            ),
            "not foo or foo.not",
            names(&["foo"]),
        ),
        (Node::binary("..", int(0), int(3)), "0..3", vec![]),
        (
            Node::binary("+", int(0), Node::constant(Value::Float(0.1))),
            "0+.1",
            vec![],
        ),
    ]
}

struct LintCase {
    expression: &'static str,
    names: &'static [&'static str],
    checks: u32,
    exception: Option<&'static str>,
}

fn getLintData() -> Vec<LintCase> {
    vec![
        LintCase {
            expression: "foo[\"some_key\"].callFunction(a ? b)",
            names: &["foo", "a", "b"],
            checks: 0,
            exception: None,
        },
        LintCase {
            expression: "foo[\"some_key\"]?.callFunction(a ? b)",
            names: &["foo", "a", "b"],
            checks: 0,
            exception: None,
        },
        LintCase {
            expression: "foo.bar",
            names: &[],
            checks: IGNORE_UNKNOWN_VARIABLES,
            exception: None,
        },
        LintCase {
            expression: "foo()",
            names: &[],
            checks: IGNORE_UNKNOWN_FUNCTIONS,
            exception: None,
        },
        LintCase {
            expression: "foo(bar)",
            names: &[],
            checks: IGNORE_UNKNOWN_FUNCTIONS | IGNORE_UNKNOWN_VARIABLES,
            exception: None,
        },
        LintCase {
            expression: "[value1, value2, value3,]",
            names: &["value1", "value2", "value3"],
            checks: 0,
            exception: None,
        },
        LintCase {
            expression: "{val1: value1, val2: value2, val3: value3,}",
            names: &["value1", "value2", "value3"],
            checks: 0,
            exception: None,
        },
        LintCase {
            expression: "foo.bar",
            names: &[],
            checks: 0,
            exception: Some("Variable \"foo\" is not valid around position 1 for expression `foo.bar`"),
        },
        LintCase {
            expression: "foo()",
            names: &[],
            checks: 0,
            exception: Some("The function \"foo\" does not exist around position 1 for expression `foo()`"),
        },
        LintCase {
            expression: "foo[\"a\"] foo[\"b\"]",
            names: &["foo"],
            checks: 0,
            exception: Some("Unexpected token \"name\" of value \"foo\" around position 10 for expression `foo[\"a\"] foo[\"b\"]`."),
        },
    ]
}

fn run_lint_case(index: usize) {
    let case = &getLintData()[index];
    let nm = names(case.names);
    let r = new_parser().lint(
        Lexer::with_dialect(Dialect::Js)
            .tokenize(case.expression)
            .unwrap(),
        &nm,
        case.checks,
    );
    match case.exception {
        Some(exception) => assert_syntax_error_containing(r, exception),
        None => r.unwrap(),
    }
}

fn lint(expression: &str, nm: &[&str]) -> Result<(), Error> {
    new_parser().lint(
        Lexer::with_dialect(Dialect::Js).tokenize(expression)?,
        &names(nm),
        0,
    )
}

// ---------------------------------------------------------------------------

#[test]
fn parser__should_suggest_a_name_proposal_for_invalid_expressions() {
    let invalid_expression = "foo > bar";
    let r = new_parser().parse(
        Lexer::with_dialect(Dialect::Js)
            .tokenize(invalid_expression)
            .unwrap(),
        &names(&["foo", "baz"]),
        0,
    );
    assert_syntax_error_containing(r, "Did you mean \"baz\"?");
}

#[test]
fn parser__should_throw_an_error_for_invalid_variable_names() {
    let r = new_parser().parse(
        Lexer::with_dialect(Dialect::Js).tokenize("foo").unwrap(),
        &[],
        0,
    );
    assert!(matches!(r, Err(Error::Syntax(_))), "got {:?}", r);
    let r = new_parser().parse(
        Lexer::with_dialect(Dialect::Js).tokenize("foo").unwrap(),
        &names(&["0"]),
        0,
    );
    assert!(matches!(r, Err(Error::Syntax(_))), "got {:?}", r);
}

#[test]
#[ignore = "TS-only: `names` is a statically typed slice in Rust, so passing a non-array ('foo' / null) and the resulting TypeError cannot be expressed"]
fn parser__should_throw_a_clear_error_when_names_is_not_an_array() {
    // TS: parser.parse(stream, 'foo') -> TypeError 'The "names" argument must be an array.'
    // TS: parser.lint(stream, null)   -> same message.
    // Closest Rust expression of the intent: only slices are accepted, so the
    // call below is the only valid shape and must not fail with a TypeError.
    let r = new_parser().parse(
        Lexer::with_dialect(Dialect::Js).tokenize("a + b").unwrap(),
        &names(&["a", "b"]),
        0,
    );
    assert!(!matches!(r, Err(Error::Type(_))));
    panic!("TS expects a TypeError 'The \"names\" argument must be an array.'; not expressible in Rust");
}

#[test]
fn parser__should_create_nullcoalescednamenode_for_unknown_variable_followed_by_null_coalescing_operator(
) {
    let result = new_parser()
        .parse(
            Lexer::with_dialect(Dialect::Js)
                .tokenize("unknownVar ?? \"default\"")
                .unwrap(),
            &[],
            0,
        )
        .unwrap();
    match result {
        Node::NullCoalesce { expr1, expr2 } => {
            match *expr1 {
                Node::NullCoalescedName(ref n) => assert_eq!(n, "unknownVar"),
                ref other => panic!("expected NullCoalescedName, got {:?}", other),
            }
            match *expr2 {
                Node::Constant(ref k) => assert_eq!(k.value, Value::String("default".into())),
                ref other => panic!("expected ConstantNode, got {:?}", other),
            }
        }
        other => panic!("expected NullCoalesceNode, got {:?}", other),
    }
}

#[test]
fn parser__should_throw_an_error_for_unknown_functions() {
    let r = new_parser().parse(
        Lexer::with_dialect(Dialect::Js).tokenize("foo()").unwrap(),
        &[],
        0,
    );
    assert!(matches!(r, Err(Error::Syntax(_))), "got {:?}", r);
}

#[test]
fn parser__should_throw_an_error_for_unexpected_token_in_primary_expression() {
    let stream = Lexer::with_dialect(Dialect::Js).tokenize("* 5").unwrap();
    // TS reuses (and re-parses) the same stream; a clone per call is the same input.
    let r = new_parser().parse(stream.clone(), &[], 0);
    assert!(matches!(r, Err(Error::Syntax(_))), "got {:?}", r);
    assert_syntax_error_containing(
        new_parser().parse(stream, &[], 0),
        "Unexpected token \"operator\" of value \"*\"",
    );
}

#[test]
fn parser__should_parse_valid_expressions() {
    for (node, expression, nm) in getParseData() {
        let parsed = new_parser()
            .parse(
                Lexer::with_dialect(Dialect::Js)
                    .tokenize(expression)
                    .unwrap(),
                &nm,
                0,
            )
            .unwrap_or_else(|e| panic!("`{}` failed: {}", expression, e));
        assert_eq!(parsed.tree(), node.tree(), "expression `{}`", expression);
    }
}

#[test]
fn parser__should_throw_an_error_for_invalid_postfix_expressions() {
    let data: Vec<(&str, Vec<&str>)> = vec![
        ("foo.\"#\"", vec!["foo"]),
        ("foo.\"bar\"", vec!["foo"]),
        ("foo.**", vec!["foo"]),
        ("foo.123", vec!["foo"]),
        ("foo.[0]", vec!["foo"]),
        ("foo?.[]", vec!["foo"]),
    ];
    for (expression, nm) in data {
        let r = Lexer::with_dialect(Dialect::Js)
            .tokenize(expression)
            .and_then(|st| new_parser().parse(st, &names(&nm), 0));
        assert!(
            matches!(r, Err(Error::Syntax(_))),
            "`{}` expected SyntaxError, got {:?}",
            expression,
            r
        );
    }
}

#[test]
fn parser__should_handle_lint_case_1_foo_some_key_callfunction_a_b() {
    run_lint_case(0);
}
#[test]
fn parser__should_handle_lint_case_2_foo_some_key_nullsafe_callfunction_a_b() {
    run_lint_case(1);
}
#[test]
fn parser__should_handle_lint_case_3_foo_bar_ignore_unknown_variables() {
    run_lint_case(2);
}
#[test]
fn parser__should_handle_lint_case_4_foo_call_ignore_unknown_functions() {
    run_lint_case(3);
}
#[test]
fn parser__should_handle_lint_case_5_foo_bar_call_ignore_both() {
    run_lint_case(4);
}
#[test]
fn parser__should_handle_lint_case_6_array_with_trailing_comma() {
    run_lint_case(5);
}
#[test]
fn parser__should_handle_lint_case_7_hash_with_trailing_comma() {
    run_lint_case(6);
}
#[test]
fn parser__should_handle_lint_case_8_foo_bar_unknown_variable_exception() {
    run_lint_case(7);
}
#[test]
fn parser__should_handle_lint_case_9_foo_call_unknown_function_exception() {
    run_lint_case(8);
}
#[test]
fn parser__should_handle_lint_case_10_unexpected_token_exception() {
    run_lint_case(9);
}

#[test]
fn parser__should_parse_hash_key_as_expression_in_parentheses() {
    let stream = Lexer::with_dialect(Dialect::Js)
        .tokenize("{(1+1): 2}")
        .unwrap();
    new_parser().parse(stream, &[], 0).unwrap();
}

#[test]
fn parser__should_throw_syntaxerror_for_invalid_token_type() {
    let mut stream = Lexer::with_dialect(Dialect::Js)
        .tokenize("{[1]: 2}")
        .unwrap();
    // TS parses the same mutable stream twice: the first parse fails at the `[`
    // key and leaves the stream there, the second one resumes from it.
    let r = new_parser().parse_stream(&mut stream, &[], 0);
    assert!(matches!(r, Err(Error::Syntax(_))), "got {:?}", r);
    assert_syntax_error_containing(
        new_parser().parse_stream(&mut stream, &[], 0),
        "Unexpected token \"punctuation\" of value \":\" around position 5 for expression `{[1]: 2}`.",
    );
}

#[test]
fn parser__should_ignore_unknown_variables_when_ignore_unknown_variables_flag_is_used() {
    let stream = Lexer::with_dialect(Dialect::Js)
        .tokenize("unknown_var + 1")
        .unwrap();
    new_parser()
        .lint(stream, &[], IGNORE_UNKNOWN_VARIABLES)
        .unwrap();
}

#[test]
fn parser__lint_should_default_to_strict_parser_flags() {
    new_parser()
        .lint(
            Lexer::with_dialect(Dialect::Js)
                .tokenize("known + 1")
                .unwrap(),
            &names(&["known"]),
            0,
        )
        .unwrap();
}

#[test]
fn parser__should_reject_a_property_operator_without_a_value() {
    let stream = TokenStream::new(
        vec![
            Token::new(TokenType::Name, TokenValue::Str("foo".into()), 0),
            Token::new(TokenType::Punctuation, TokenValue::Str(".".into()), 3),
            Token::new(TokenType::Operator, TokenValue::None, 4),
            Token::new(TokenType::Eof, TokenValue::None, 5),
        ],
        "foo.",
    );
    assert_syntax_error_containing(
        new_parser().parse(stream, &names(&["foo"]), 0),
        "Expected name",
    );
}

#[test]
fn parser__parser_covers_ternary_with_omitted_true_expr_a_b() {
    let tokens = vec![
        Token::new(TokenType::Name, TokenValue::Str("a".into()), 0),
        Token::new(TokenType::Punctuation, TokenValue::Str("?".into()), 1),
        Token::new(TokenType::Punctuation, TokenValue::Str(":".into()), 2),
        Token::new(TokenType::Name, TokenValue::Str("b".into()), 3),
        Token::new(TokenType::Eof, TokenValue::None, 4),
    ];
    let stream = TokenStream::new(tokens, "a ?: b");
    Parser::new(Vec::<String>::new())
        .with_dialect(Dialect::Js)
        .parse(stream, &names(&["a", "b"]), 0)
        .unwrap();
}

#[test]
fn parser__parser_covers_ternary_with_true_expr_a_b_c() {
    let tokens = vec![
        Token::new(TokenType::Name, TokenValue::Str("a".into()), 0),
        Token::new(TokenType::Punctuation, TokenValue::Str("?".into()), 1),
        Token::new(TokenType::Name, TokenValue::Str("b".into()), 2),
        Token::new(TokenType::Punctuation, TokenValue::Str(":".into()), 3),
        Token::new(TokenType::Name, TokenValue::Str("c".into()), 4),
        Token::new(TokenType::Eof, TokenValue::None, 5),
    ];
    let stream = TokenStream::new(tokens, "a ? b : c");
    Parser::new(Vec::<String>::new())
        .with_dialect(Dialect::Js)
        .parse(stream, &names(&["a", "b", "c"]), 0)
        .unwrap();
}

const TOO_DEEP: &str = "Expression is nested too deeply, the maximum nesting level is 256";

fn assert_too_deep(expression: String) {
    big_stack(move || {
        let r = lint(&expression, &["a"]);
        assert!(
            matches!(r, Err(Error::Syntax(_))),
            "expected SyntaxError, got {:?}",
            r
        );
        assert_syntax_error_containing(lint(&expression, &["a"]), TOO_DEEP);
    });
}

#[test]
fn parser__should_reject_a_deeply_nested_expression_unary_operators() {
    assert_too_deep("!".repeat(300) + "1");
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_signs() {
    assert_too_deep("-".repeat(300) + "1");
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_parentheses() {
    assert_too_deep("(".repeat(300) + "1" + &")".repeat(300));
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_arrays() {
    assert_too_deep("[".repeat(300) + "1" + &"]".repeat(300));
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_hashes() {
    assert_too_deep("{a:".repeat(300) + "1" + &"}".repeat(300));
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_binary_operators() {
    assert_too_deep("1+".repeat(300) + "1");
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_right_associative_operators() {
    assert_too_deep("2**".repeat(300) + "2");
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_properties() {
    assert_too_deep("a".to_string() + &".b".repeat(300));
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_null_safe_properties() {
    assert_too_deep("a".to_string() + &"?.b".repeat(300));
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_array_accesses() {
    assert_too_deep("a".to_string() + &"[0]".repeat(300));
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_ternaries() {
    assert_too_deep("1?".repeat(300) + "1" + &":1".repeat(300));
}
#[test]
fn parser__should_reject_a_deeply_nested_expression_null_coalescing() {
    assert_too_deep("a".to_string() + &" ?? a".repeat(300));
}

#[test]
fn parser__should_accept_a_deep_but_reasonable_expression() {
    big_stack(|| {
        lint(&("(".repeat(100) + "a" + &" + 1)".repeat(100)), &["a"]).unwrap();
    });
}

#[test]
fn parser__should_charge_a_chained_operator_the_same_level_whichever_way_it_associates() {
    big_stack(|| {
        let terms = 200;
        lint(&vec!["2"; terms].join(" + "), &["a"]).unwrap();
        lint(&vec!["2"; terms].join(" ** "), &["a"]).unwrap();
    });
}

fn assert_chained_inside_parentheses_too_deep(wrap: fn(&str) -> String) {
    big_stack(move || {
        let levels = 100;
        let mut expression = "a".to_string();
        for _ in 0..levels {
            expression = wrap(&expression);
        }
        assert_syntax_error_containing(lint(&expression, &["a"]), TOO_DEEP);
    });
}

#[test]
fn parser__should_reject_a_node_tree_that_chained_binary_operators_inside_parentheses_make_too_deep(
) {
    assert_chained_inside_parentheses_too_deep(|e| format!("({}{})", e, " + 1".repeat(100)));
}

#[test]
fn parser__should_reject_a_node_tree_that_chained_properties_inside_parentheses_make_too_deep() {
    assert_chained_inside_parentheses_too_deep(|e| format!("({}){}", e, ".b".repeat(100)));
}

#[test]
fn parser__should_accept_chained_ternaries_with_binary_conditions() {
    big_stack(|| {
        lint(&("a and a and a ? 1 : ".repeat(64) + "0"), &["a"]).unwrap();
    });
}

#[test]
fn parser__should_check_a_subtree_shared_by_short_ternaries_in_linear_time() {
    big_stack(|| {
        let mut expression = "a".to_string();
        for _ in 0..60 {
            expression = format!("({} ?: 0)", expression);
        }
        // walking each shared condition again from both of its parents would visit 2^60 nodes
        lint(&expression, &["a"]).unwrap();
    });
}

#[test]
fn parser__should_check_the_depth_of_a_tokenstream_without_source_text() {
    big_stack(|| {
        let mut expression = "a".to_string();
        for _ in 0..100 {
            expression = format!("({}{})", expression, " + 1".repeat(100));
        }
        let tokens = Lexer::with_dialect(Dialect::Js)
            .tokenize(&expression)
            .unwrap()
            .tokens()
            .to_vec();
        let stream = TokenStream::new(tokens, "");
        assert_syntax_error_containing(new_parser().parse(stream, &names(&["a"]), 0), TOO_DEEP);
    });
}

#[test]
fn parser__should_accept_a_long_flat_expression() {
    big_stack(|| {
        lint(&format!("[{}]", vec!["a"; 5000].join(", ")), &["a"]).unwrap();
    });
}

#[test]
fn parser__should_reset_the_nesting_level_between_parses() {
    big_stack(|| {
        let expression = "(".repeat(100) + "a" + &" + 1)".repeat(100);
        let parser = new_parser();
        parser
            .parse(
                Lexer::with_dialect(Dialect::Js)
                    .tokenize(&expression)
                    .unwrap(),
                &names(&["a"]),
                0,
            )
            .unwrap();
        parser
            .parse(
                Lexer::with_dialect(Dialect::Js)
                    .tokenize(&expression)
                    .unwrap(),
                &names(&["a"]),
                0,
            )
            .unwrap();
    });
}
