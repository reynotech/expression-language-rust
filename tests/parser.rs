//! Port of Symfony's `ParserTest` (plus a few cross-checks from the
//! TypeScript port).
//!
//! Translation notes:
//! * Node trees are compared through their `Debug` representation (the nodes
//!   have no `PartialEq`); `dump()` is also checked in a few places.
//! * Symfony's `ArgumentsNode` has no Rust counterpart: arguments are plain
//!   `Vec<Node>` (empty for `new ArgumentsNode()`).
//! * `a ?: b` is `Node::Conditional` with `expr2: None` (Symfony stores the
//!   same node twice).
//! * PHP compares with `assertEquals` (loose): `ConstantNode('3')` equals the
//!   `ConstantNode(3)` the parser produces. Here the exact parsed value
//!   (`Int(3)`) is asserted.
//! * PHP `['foo' => 'bar']` (compiled `foo`, used in the expression as `bar`)
//!   is `Name::aliased("foo", "bar")`.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::{
    ArrayNode, Error, GetAttrType, Lexer, Name, Node, Parser, Value, IGNORE_UNKNOWN_FUNCTIONS,
    IGNORE_UNKNOWN_VARIABLES,
};

fn names(list: &[&str]) -> Vec<Name> {
    list.iter().map(|n| Name::new(*n)).collect()
}

fn parse(expression: &str, names: &[Name], flags: u32) -> Result<Node, Error> {
    let stream = Lexer::new().tokenize(expression)?;
    Parser::new(Vec::<String>::new()).parse(stream, names, flags)
}

fn lint(expression: &str, names: &[Name], flags: u32) -> Result<(), Error> {
    let stream = Lexer::new().tokenize(expression)?;
    Parser::new(Vec::<String>::new()).lint(stream, names, flags)
}

fn syntax_message<T: std::fmt::Debug>(r: Result<T, Error>) -> String {
    match r {
        Err(Error::Syntax(m)) => m,
        other => panic!("expected a SyntaxError, got {:?}", other),
    }
}

fn assert_node(expected: &Node, actual: &Node, expression: &str) {
    assert_eq!(
        format!("{:?}", expected),
        format!("{:?}", actual),
        "node tree mismatch for `{}` (expected dump `{}`, actual dump `{}`)",
        expression,
        expected.dump(),
        actual.dump()
    );
}

// ---- node builders ----

fn int(i: i64) -> Node {
    Node::constant(Value::Int(i))
}
fn float(f: f64) -> Node {
    Node::constant(Value::Float(f))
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
fn prop(node: Node, attr: Node) -> Node {
    Node::get_attr(node, attr, vec![], GetAttrType::Property, false)
}
fn method(node: Node, attr: Node, args: Vec<Node>) -> Node {
    Node::get_attr(node, attr, args, GetAttrType::Method, false)
}
fn index(node: Node, attr: Node, null_safe: bool) -> Node {
    Node::get_attr(node, attr, vec![], GetAttrType::Array, null_safe)
}

// ---------------------------------------------------------------------------

#[test]
fn parse_with_invalid_name() {
    let r = parse("foo", &[], 0);
    assert_eq!(
        syntax_message(r),
        "Variable \"foo\" is not valid around position 1 for expression `foo`."
    );
}

#[test]
fn parse_with_zero_in_names() {
    let r = parse("foo", &names(&["0"]), 0);
    assert_eq!(
        syntax_message(r),
        "Variable \"foo\" is not valid around position 1 for expression `foo`."
    );
}

#[test]
fn parse_primary_expression_with_unknown_function_throws() {
    let r = parse("foo()", &[], 0);
    assert_eq!(
        syntax_message(r),
        "The function \"foo\" does not exist around position 1 for expression `foo()`."
    );
}

#[test]
fn parse_unknown_function() {
    let stream = Lexer::new().tokenize("foo()").unwrap();
    let r = Parser::new(Vec::<String>::new()).parse(stream, &[], 0);
    assert_eq!(
        syntax_message(r),
        "The function \"foo\" does not exist around position 1 for expression `foo()`."
    );
}

#[test]
fn parse_data_provider() {
    let array_node = {
        let mut a = ArrayNode::new();
        a.add_element(var("bar"), None);
        Node::array(a)
    };

    let cases: Vec<(Node, &str, Vec<Name>)> = vec![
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
        (prop(var("foo"), ident("bar")), "foo.bar", names(&["foo"])),
        (
            method(var("foo"), ident("bar"), vec![]),
            "foo.bar()",
            names(&["foo"]),
        ),
        (
            method(var("foo"), ident("not"), vec![]),
            "foo.not()",
            names(&["foo"]),
        ),
        (
            method(var("foo"), ident("bar"), vec![s("arg1"), int(2), b(true)]),
            "foo.bar(\"arg1\", 2, true)",
            names(&["foo"]),
        ),
        (index(var("foo"), int(3), false), "foo[3]", names(&["foo"])),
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
            prop(var("foo"), ident_ns("bar")),
            "foo?.bar",
            names(&["foo"]),
        ),
        (
            method(var("foo"), ident_ns("bar"), vec![]),
            "foo?.bar()",
            names(&["foo"]),
        ),
        (
            method(var("foo"), ident_ns("not"), vec![]),
            "foo?.not()",
            names(&["foo"]),
        ),
        (index(var("foo"), int(0), true), "foo?.[0]", names(&["foo"])),
        (
            Node::null_coalesce(prop(var("foo"), ident("bar")), s("default")),
            "foo.bar ?? \"default\"",
            names(&["foo"]),
        ),
        (
            Node::null_coalesce(index(var("foo"), s("bar"), false), s("default")),
            "foo[\"bar\"] ?? \"default\"",
            names(&["foo"]),
        ),
        // chained calls
        (
            index(
                prop(
                    method(
                        method(var("foo"), ident("bar"), vec![]),
                        ident("foo"),
                        vec![],
                    ),
                    ident("baz"),
                ),
                // PHP builds ConstantNode('3') (loose-equal to the parsed 3)
                int(3),
                false,
            ),
            "foo.bar().foo().baz[3]",
            names(&["foo"]),
        ),
        (var("foo"), "bar", vec![Name::aliased("foo", "bar")]),
        // Operators collisions
        (
            Node::binary("in", prop(var("foo"), ident("not")), array_node),
            "foo.not in [bar]",
            names(&["foo", "bar"]),
        ),
        (
            Node::binary(
                "or",
                Node::unary("not", var("foo")),
                prop(var("foo"), ident("not")),
            ),
            "not foo or foo.not",
            names(&["foo"]),
        ),
        (
            Node::binary("xor", var("foo"), var("bar")),
            "foo xor bar",
            names(&["foo", "bar"]),
        ),
        (Node::binary("..", int(0), int(3)), "0..3", vec![]),
        (Node::binary("+", int(0), float(0.1)), "0+.1", vec![]),
    ];

    for (expected, expression, names) in cases {
        let actual = parse(expression, &names, 0)
            .unwrap_or_else(|e| panic!("`{}` failed to parse: {}", expression, e));
        assert_node(&expected, &actual, expression);
    }
}

#[test]
fn parse_dumps() {
    // Sanity check of the produced trees through dump().
    let cases: &[(&str, &[&str], &str)] = &[
        ("(3 - 3) * 2", &[], "((3 - 3) * 2)"),
        (
            "foo.bar(\"arg1\", 2, true)",
            &["foo"],
            "foo.bar(\"arg1\", 2, true)",
        ),
        ("foo?.[0]", &["foo"], "foo?.[0]"),
        ("foo.not in [bar]", &["foo", "bar"], "(foo.not in [bar])"),
        ("not foo or foo.not", &["foo"], "((not foo) or foo.not)"),
    ];
    for (expr, ns, dump) in cases {
        assert_eq!(
            &parse(expr, &names(ns), 0).unwrap().dump(),
            dump,
            "{}",
            expr
        );
    }
}

#[test]
fn parse_with_invalid_postfix_data() {
    for expr in [
        "foo.\"#\"",
        "foo.\"bar\"",
        "foo.**",
        "foo.123",
        "foo.[0]",
        "foo?.[]",
    ] {
        let r = parse(expr, &names(&["foo"]), 0);
        assert!(
            matches!(r, Err(Error::Syntax(_))),
            "`{}` should fail: {:?}",
            expr,
            r
        );
    }
}

#[test]
fn name_proposal() {
    let r = parse("foo > bar", &names(&["foo", "baz"]), 0);
    let m = syntax_message(r);
    assert!(m.contains("Did you mean \"baz\"?"), "{}", m);
}

struct LintCase {
    label: &'static str,
    expression: &'static str,
    names: &'static [&'static str],
    checks: u32,
    exception: Option<&'static str>,
}

fn ok(label: &'static str, expression: &'static str, names: &'static [&'static str]) -> LintCase {
    LintCase {
        label,
        expression,
        names,
        checks: 0,
        exception: None,
    }
}
fn ok_flags(
    label: &'static str,
    expression: &'static str,
    names: &'static [&'static str],
    checks: u32,
) -> LintCase {
    LintCase {
        label,
        expression,
        names,
        checks,
        exception: None,
    }
}
fn fail(
    label: &'static str,
    expression: &'static str,
    names: &'static [&'static str],
    exception: &'static str,
) -> LintCase {
    LintCase {
        label,
        expression,
        names,
        checks: 0,
        exception: Some(exception),
    }
}

#[test]
fn lint_data_provider() {
    let cases = vec![
        ok(
            "valid expression",
            "foo[\"some_key\"].callFunction(a ? b)",
            &["foo", "a", "b"],
        ),
        ok(
            "valid expression with null safety",
            "foo[\"some_key\"]?.callFunction(a ? b)",
            &["foo", "a", "b"],
        ),
        ok_flags(
            "allow expression with unknown names",
            "foo.bar",
            &[],
            IGNORE_UNKNOWN_VARIABLES,
        ),
        ok_flags(
            "allow expression with unknown functions",
            "foo()",
            &[],
            IGNORE_UNKNOWN_FUNCTIONS,
        ),
        ok_flags(
            "allow expression with unknown functions and names",
            "foo(bar)",
            &[],
            IGNORE_UNKNOWN_FUNCTIONS | IGNORE_UNKNOWN_VARIABLES,
        ),
        ok(
            "array with trailing comma",
            "[value1, value2, value3,]",
            &["value1", "value2", "value3"],
        ),
        ok(
            "hashmap with trailing comma",
            "{val1: value1, val2: value2, val3: value3,}",
            &["value1", "value2", "value3"],
        ),
        fail(
            "disallow expression with unknown names by default",
            "foo.bar",
            &[],
            "Variable \"foo\" is not valid around position 1 for expression `foo.bar",
        ),
        fail(
            "disallow expression with unknown functions by default",
            "foo()",
            &[],
            "The function \"foo\" does not exist around position 1 for expression `foo()",
        ),
        ok("operator collisions", "foo.not in [bar]", &["foo", "bar"]),
        fail(
            "incorrect expression ending",
            "foo[\"a\"] foo[\"b\"]",
            &["foo"],
            "Unexpected token \"name\" of value \"foo\" around position 10 for expression `foo[\"a\"] foo[\"b\"]`.",
        ),
        fail(
            "incorrect operator",
            "foo[\"some_key\"] // 2",
            &["foo"],
            "Unexpected token \"operator\" of value \"/\" around position 18 for expression `foo[\"some_key\"] // 2`.",
        ),
        fail(
            "incorrect array",
            "[value1, value2 value3]",
            &["value1", "value2", "value3"],
            "An array element must be followed by a comma. Unexpected token \"name\" of value \"value3\" (\"punctuation\" expected with value \",\") around position 17 for expression `[value1, value2 value3]`.",
        ),
        fail(
            "incorrect array element",
            "foo[\"some_key\")",
            &["foo"],
            "Unclosed \"[\" around position 3 for expression `foo[\"some_key\")`.",
        ),
        fail(
            "incorrect hash key",
            "{+: value1}",
            &["value1"],
            "A hash key must be a quoted string, a number, a name, or an expression enclosed in parentheses (unexpected token \"operator\" of value \"+\" around position 2 for expression `{+: value1}`.",
        ),
        fail(
            "missed array key",
            "foo[]",
            &["foo"],
            "Unexpected token \"punctuation\" of value \"]\" around position 5 for expression `foo[]`.",
        ),
        fail(
            "missed closing bracket in sub expression",
            "foo[(bar ? bar : \"default\"]",
            &["foo", "bar"],
            "Unclosed \"(\" around position 4 for expression `foo[(bar ? bar : \"default\"]`.",
        ),
        fail(
            "incorrect hash following",
            "{key: foo key2: bar}",
            &["foo", "bar"],
            "A hash value must be followed by a comma. Unexpected token \"name\" of value \"key2\" (\"punctuation\" expected with value \",\") around position 11 for expression `{key: foo key2: bar}`.",
        ),
        fail(
            "incorrect hash assign",
            "{key => foo}",
            &["foo"],
            "Unexpected character \"=\" around position 5 for expression `{key => foo}`.",
        ),
        fail(
            "incorrect array as hash using",
            "[foo: foo]",
            &["foo"],
            "An array element must be followed by a comma. Unexpected token \"punctuation\" of value \":\" (\"punctuation\" expected with value \",\") around position 5 for expression `[foo: foo]`.",
        ),
    ];

    for c in cases {
        let r = lint(c.expression, &names(c.names), c.checks);
        match c.exception {
            None => assert!(r.is_ok(), "[{}] `{}`: {:?}", c.label, c.expression, r),
            Some(exc) => {
                let m = syntax_message(r);
                assert!(
                    m.contains(exc),
                    "[{}] `{}`:\n  expected to contain: {}\n  actual:              {}",
                    c.label,
                    c.expression,
                    exc,
                    m
                );
            }
        }
    }
}

/// NOTE (src/ finding): in a debug build, the default 2 MiB test-thread stack
/// overflows (process abort) while the parser rejects `{a:` repeated 300
/// times, because every nesting level costs several KiB of stack through
/// parse_expression -> get_primary -> parse_primary_expression ->
/// parse_hash_expression. Deep-nesting tests therefore run on a bigger stack
/// so that one overflow does not kill the whole test binary.
fn with_big_stack<F: FnOnce() + Send + 'static>(f: F) {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

const TOO_DEEP: &str = "Expression is nested too deeply, the maximum nesting level is 256";

#[test]
fn deeply_nested_expression_is_rejected() {
    with_big_stack(deeply_nested_expression_is_rejected_impl);
}

fn deeply_nested_expression_is_rejected_impl() {
    let cases: Vec<(&str, String)> = vec![
        ("unary operators", format!("{}1", "!".repeat(300))),
        ("signs", format!("{}1", "-".repeat(300))),
        (
            "parentheses",
            format!("{}1{}", "(".repeat(300), ")".repeat(300)),
        ),
        ("arrays", format!("{}1{}", "[".repeat(300), "]".repeat(300))),
        (
            "hashes",
            format!("{}1{}", "{a:".repeat(300), "}".repeat(300)),
        ),
        ("binary operators", format!("{}1", "1+".repeat(300))),
        ("properties", format!("a{}", ".b".repeat(300))),
        ("array accesses", format!("a{}", "[0]".repeat(300))),
        (
            "ternaries",
            format!("{}1{}", "1?".repeat(300), ":1".repeat(300)),
        ),
        (
            "short ternaries",
            format!("{}1{}", "(".repeat(300), " ?: 1)".repeat(300)),
        ),
        (
            "binary operators in nested parentheses",
            format!(
                "{}1{}",
                "(".repeat(20),
                format!("{})", " + 1".repeat(20)).repeat(20)
            ),
        ),
        (
            "properties in nested parentheses",
            format!(
                "{}a{}",
                "(".repeat(20),
                format!("{})", ".b".repeat(20)).repeat(20)
            ),
        ),
    ];
    for (label, expression) in cases {
        let r = lint(&expression, &[], IGNORE_UNKNOWN_VARIABLES);
        let m = syntax_message(r);
        assert!(
            m.contains(TOO_DEEP),
            "[{}] unexpected message: {}",
            label,
            m
        );
    }
}

#[test]
fn deep_but_reasonable_expression_is_accepted() {
    let e = format!("{}a{}", "(".repeat(100), " + 1)".repeat(100));
    lint(&e, &names(&["a"]), 0).unwrap();
}

#[test]
fn nested_short_ternaries_are_accepted() {
    let e = format!("{}a{}", "(".repeat(100), " ?: a)".repeat(100));
    lint(&e, &names(&["a"]), 0).unwrap();
}

#[test]
fn chained_ternaries_with_binary_conditions_are_accepted() {
    let e = format!("{}0", "a and a and a ? 1 : ".repeat(64));
    lint(&e, &names(&["a"]), 0).unwrap();
}

// ---- cross-checks from the TypeScript port ----

#[test]
fn ts_deeply_nested_extra_shapes() {
    with_big_stack(ts_deeply_nested_extra_shapes_impl);
}

fn ts_deeply_nested_extra_shapes_impl() {
    let cases: Vec<(&str, String)> = vec![
        (
            "right-associative operators",
            format!("{}2", "2**".repeat(300)),
        ),
        ("null-safe properties", format!("a{}", "?.b".repeat(300))),
        ("null coalescing", format!("a{}", " ?? a".repeat(300))),
    ];
    for (label, expression) in cases {
        let m = syntax_message(lint(&expression, &names(&["a"]), 0));
        assert!(
            m.contains(TOO_DEEP),
            "[{}] unexpected message: {}",
            label,
            m
        );
    }
}

#[test]
fn ts_nested_parentheses_make_tree_too_deep() {
    // deep nesting needs a bigger stack than the default of a Windows test thread
    with_big_stack(|| {
        for wrap in [
            (|e: String| format!("({}{})", e, " + 1".repeat(100))) as fn(String) -> String,
            |e: String| format!("({}){}", e, ".b".repeat(100)),
        ] {
            let mut e = "a".to_owned();
            for _ in 0..100 {
                e = wrap(e);
            }
            let m = syntax_message(lint(&e, &names(&["a"]), 0));
            assert!(m.contains(TOO_DEEP), "{}", m);
        }
    });
}

#[test]
fn ts_chained_operator_nesting_levels() {
    // Left-associative chains only charge one level per operator.
    let plus = vec!["2"; 200].join(" + ");
    lint(&plus, &names(&["a"]), 0).unwrap();
    // PHP: a right-associative chain recurses, charging two levels per
    // operator (the TS port expects 200 terms to be accepted; PHP rejects).
    lint(&vec!["2"; 100].join(" ** "), &names(&["a"]), 0).unwrap();
    let m = syntax_message(lint(&vec!["2"; 200].join(" ** "), &names(&["a"]), 0));
    assert!(m.contains(TOO_DEEP), "{}", m);
}

#[test]
fn ts_shared_short_ternary_subtree_is_linear() {
    let mut e = "a".to_owned();
    for _ in 0..60 {
        e = format!("({} ?: 0)", e);
    }
    lint(&e, &names(&["a"]), 0).unwrap();
}

#[test]
fn ts_long_flat_expression_and_reset_between_parses() {
    let flat = format!("[{}]", vec!["a"; 5000].join(", "));
    lint(&flat, &names(&["a"]), 0).unwrap();

    let deep = format!("{}a{}", "(".repeat(100), " + 1)".repeat(100));
    let parser = Parser::new(Vec::<String>::new());
    for _ in 0..2 {
        let stream = Lexer::new().tokenize(&deep).unwrap();
        parser.parse(stream, &names(&["a"]), 0).unwrap();
    }
}

#[test]
fn ts_null_coalesced_unknown_variable() {
    let n = parse("unknownVar ?? \"default\"", &[], 0).unwrap();
    let expected = Node::null_coalesce(Node::NullCoalescedName("unknownVar".into()), s("default"));
    assert_node(&expected, &n, "unknownVar ?? \"default\"");
}

#[test]
fn ts_unexpected_primary_token() {
    let m = syntax_message(parse("* 5", &[], 0));
    assert!(
        m.contains("Unexpected token \"operator\" of value \"*\""),
        "{}",
        m
    );
}

#[test]
fn ts_hash_keys() {
    // key as a parenthesised expression
    parse("{(1+1): 2}", &[], 0).unwrap();
    // PHP message (the TS port words this one differently)
    let m = syntax_message(parse("{[1]: 2}", &[], 0));
    assert_eq!(
        m,
        "A hash key must be a quoted string, a number, a name, or an expression enclosed in parentheses (unexpected token \"punctuation\" of value \"[\" around position 2 for expression `{[1]: 2}`."
    );
}

#[test]
fn ts_flags_and_ternaries() {
    lint("unknown_var + 1", &[], IGNORE_UNKNOWN_VARIABLES).unwrap();
    lint("known + 1", &names(&["known"]), 0).unwrap();
    // `a ?: b`: Symfony stores expr1 twice; Rust uses expr2 = None.
    let n = parse("a ?: b", &names(&["a", "b"]), 0).unwrap();
    assert_node(&Node::conditional(var("a"), None, var("b")), &n, "a ?: b");
    let n = parse("a ? b : c", &names(&["a", "b", "c"]), 0).unwrap();
    assert_node(
        &Node::conditional(var("a"), Some(var("b")), var("c")),
        &n,
        "a ? b : c",
    );
    // `a ? b` (no else branch): else is null.
    let n = parse("a ? b", &names(&["a", "b"]), 0).unwrap();
    assert_node(
        &Node::conditional(var("a"), Some(var("b")), Node::constant(Value::Null)),
        &n,
        "a ? b",
    );
}
