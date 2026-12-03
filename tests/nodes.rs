//! Port of Symfony's `Tests/Node/*Test.php` (PHP is the source of truth, the
//! TS port of the library is used as a secondary cross-check).
//!
//! Every PHP data-provider row is checked three times, like
//! `AbstractNodeTestCase` does: `evaluate()`, `compile()` and `dump()`.
//!
//! Skipped (PHP specific, no Rust equivalent):
//!  - `testSerialization` (ArrayNode, NodeTest) and
//!    `testUnserializeMissingIsNullSafeDefaultsToFalse` (GetAttrNode):
//!    PHP `serialize()`/`__unserialize()` specific.
//!  - `NodeTest::testCompileActuallyCompilesAllNodes` / `testEvaluate...`:
//!    PHPUnit mocks of the generic `Node` class (no generic node in Rust);
//!    `NodeTest::testToString` dumps the generic `Node(...)` tree format.
//!  - `BinaryNodeTest::testCompileMatchesWithInvalidRegexpAsExpression`: it
//!    `eval()`s the compiled PHP source.
//!  - `ArgumentsNodeTest` has no node of its own in Rust (arguments are a
//!    `Vec<Node>`); its compile output is checked through a function whose
//!    compiler just joins its already-compiled arguments.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::*;

// ---------------------------------------------------------------- helpers

fn c(v: impl Into<Value>) -> Node {
    Node::constant(v)
}

fn n(name: &str) -> Node {
    Node::name(name)
}

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

fn k(key: &str) -> Key {
    Key::from(key)
}

fn ki(key: i64) -> Key {
    Key::Int(key)
}

fn vals<const N: usize>(items: [(&str, Value); N]) -> Values {
    items.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

/// PHP `$array->addElement(new ConstantNode('a'), new ConstantNode('b')); addElement(new ConstantNode('b'))`
fn array_node() -> ArrayNode {
    let mut a = ArrayNode::new();
    a.add_element(c("a"), Some(c("b")));
    a.add_element(c("b"), None);
    a
}

fn list_array(items: &[&str]) -> ArrayNode {
    let mut a = ArrayNode::new();
    for i in items {
        a.add_element(c(*i), None);
    }
    a
}

fn no_functions() -> Functions {
    Functions::new()
}

fn compile(node: &Node, functions: &Functions) -> Result<String> {
    let mut compiler = Compiler::new(functions);
    compiler.compile(node).map(|_| ())?;
    Ok(compiler.source().to_owned())
}

fn eval_rows(rows: Vec<(Value, Node, Values)>, functions: &Functions) {
    let mut failures = Vec::new();
    for (i, (expected, node, values)) in rows.iter().enumerate() {
        match node.evaluate(functions, values) {
            Ok(v) if v == *expected => {}
            other => failures.push(format!(
                "evaluate row {i} ({}): expected {expected:?}, got {other:?}",
                node.dump()
            )),
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

fn compile_rows(rows: Vec<(&str, Node)>, functions: &Functions) {
    let mut failures = Vec::new();
    for (i, (expected, node)) in rows.iter().enumerate() {
        match compile(node, functions) {
            Ok(src) if src == *expected => {}
            other => failures.push(format!(
                "compile row {i} ({}):\n  expected {expected:?}\n  got      {other:?}",
                node.dump()
            )),
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

fn dump_rows(rows: Vec<(&str, Node)>) {
    let mut failures = Vec::new();
    for (i, (expected, node)) in rows.iter().enumerate() {
        let got = node.dump();
        if got != *expected {
            failures.push(format!(
                "dump row {i}:\n  expected {expected:?}\n  got      {got:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

fn err_of(r: Result<Value>) -> Error {
    match r {
        Err(e) => e,
        Ok(v) => panic!("expected an error, got {v:?}"),
    }
}

/// A PHP `\ArrayObject`: an object with `ArrayAccess`.
#[derive(Debug)]
struct ArrayObject(Array);

impl Object for ArrayObject {
    fn class_name(&self) -> String {
        "ArrayObject".into()
    }
    fn is_array_access(&self) -> bool {
        true
    }
    fn offset_get(&self, key: &Value) -> Result<Value> {
        let key = Key::from_value(key)?;
        Ok(self.0.get(&key).cloned().unwrap_or(Value::Null))
    }
}

/// The PHP test class `Obj { public $foo = 'bar'; function foo() { return 'baz'; } }`
fn obj() -> Value {
    DynObject::new("Obj")
        .property("foo", "bar")
        .method("foo", |_| Ok(Value::String("baz".into())))
        .into_value()
}

// ------------------------------------------------------------ ArrayNode

#[test]
fn array_node_evaluate() {
    eval_rows(
        vec![(
            Value::hash([(k("b"), s("a")), (ki(0), s("b"))]),
            Node::array(array_node()),
            Values::new(),
        )],
        &no_functions(),
    );
}

#[test]
fn array_node_compile() {
    compile_rows(
        vec![(r#"["b" => "a", 0 => "b"]"#, Node::array(array_node()))],
        &no_functions(),
    );
}

#[test]
fn array_node_dump() {
    let mut rows: Vec<(&str, Node)> = vec![(r#"{"b": "a", 0: "b"}"#, Node::array(array_node()))];

    let mut a = ArrayNode::new();
    a.add_element(c("c"), Some(c("a\"b")));
    a.add_element(c("d"), Some(c("a\\b")));
    rows.push((r#"{"a\"b": "c", "a\\b": "d"}"#, Node::array(a)));

    rows.push((r#"["c", "d"]"#, Node::array(list_array(&["c", "d"]))));

    let mut a = ArrayNode::new();
    a.add_element(c("first"), Some(n("key")));
    a.add_element(c("second"), Some(n("other")));
    rows.push((r#"{(key): "first", (other): "second"}"#, Node::array(a)));

    let mut a = ArrayNode::new();
    a.add_element(c("first"), Some(c("key")));
    a.add_element(c("second"), Some(c("key")));
    rows.push((r#"{"key": "first", "key": "second"}"#, Node::array(a)));

    let mut a = ArrayNode::new();
    a.add_element(c("value"), Some(c(true)));
    rows.push((r#"{(true): "value"}"#, Node::array(a)));

    let mut a = ArrayNode::new();
    a.add_element(c("value"), Some(c(-1)));
    rows.push((r#"{(-1): "value"}"#, Node::array(a)));

    let mut a = ArrayNode::new();
    a.add_element(c("value"), Some(c("-1")));
    rows.push((r#"{"-1": "value"}"#, Node::array(a)));

    rows.push(("[]", Node::array(ArrayNode::new())));
    dump_rows(rows);
}

// ---------------------------------------------------------- ArgumentsNode

/// `ArgumentsNode` compiles to the comma separated values of its elements.
#[test]
fn arguments_node_compile() {
    let mut functions = Functions::new();
    functions.insert(
        "args".into(),
        ExpressionFunction::new("args", |a| a.join(", "), |_, a| Ok(a[0].clone())),
    );
    compile_rows(
        vec![(r#""a", "b""#, Node::function("args", vec![c("a"), c("b")]))],
        &functions,
    );
}

// ------------------------------------------------------------- BinaryNode

fn bin(op: &str, l: Node, r: Node) -> Node {
    Node::binary(op, l, r)
}

#[test]
fn binary_node_evaluate() {
    let arr = || Node::array(list_array(&["a", "b"]));
    let b = Value::Bool;
    let i = Value::Int;
    let rows: Vec<(Value, Node)> = vec![
        (b(true), bin("or", c(true), c(false))),
        (b(true), bin("||", c(true), c(false))),
        (b(false), bin("xor", c(true), c(true))),
        (b(false), bin("and", c(true), c(false))),
        (b(false), bin("&&", c(true), c(false))),
        (i(0), bin("&", c(2), c(4))),
        (i(6), bin("|", c(2), c(4))),
        (i(6), bin("^", c(2), c(4))),
        (i(32), bin("<<", c(2), c(4))),
        (i(2), bin(">>", c(32), c(4))),
        (b(true), bin("<", c(1), c(2))),
        (b(true), bin("<=", c(1), c(2))),
        (b(true), bin("<=", c(1), c(1))),
        (b(false), bin(">", c(1), c(2))),
        (b(false), bin(">=", c(1), c(2))),
        (b(true), bin(">=", c(1), c(1))),
        (b(true), bin("===", c(true), c(true))),
        (b(false), bin("!==", c(true), c(true))),
        (b(false), bin("==", c(2), c(1))),
        (b(true), bin("!=", c(2), c(1))),
        (i(-1), bin("-", c(1), c(2))),
        (i(3), bin("+", c(1), c(2))),
        (i(4), bin("*", c(2), c(2))),
        (i(1), bin("/", c(2), c(2))),
        (i(1), bin("%", c(5), c(2))),
        (i(25), bin("**", c(5), c(2))),
        (s("ab"), bin("~", c("a"), c("b"))),
        (b(true), bin("in", c("a"), arr())),
        (b(false), bin("in", c("c"), arr())),
        (b(true), bin("not in", c("c"), arr())),
        (b(false), bin("not in", c("a"), arr())),
        (Value::list([i(1), i(2), i(3)]), bin("..", c(1), c(3))),
        (b(true), bin("starts with", c("abc"), c("a"))),
        (b(false), bin("starts with", c("abc"), c("b"))),
        (b(true), bin("ends with", c("abc"), c("c"))),
        (b(false), bin("ends with", c("abc"), c("b"))),
        (i(1), bin("matches", c("abc"), c("/^[a-z]+$/"))),
        (i(0), bin("matches", c(""), c("/^[a-z]+$/"))),
        (i(0), bin("matches", c(Value::Null), c("/^[a-z]+$/"))),
    ];
    eval_rows(
        rows.into_iter()
            .map(|(e, n)| (e, n, Values::new()))
            .collect(),
        &no_functions(),
    );
}

#[test]
fn binary_node_compile() {
    let arr = || Node::array(list_array(&["a", "b"]));
    let matches_src = r#"(static function ($regexp, $str) { set_error_handler(static fn ($t, $m) => throw new \Symfony\Component\ExpressionLanguage\SyntaxError(sprintf('Regexp "%s" passed to "matches" is not valid', $regexp).substr($m, 12))); try { return preg_match($regexp, (string) $str); } finally { restore_error_handler(); } })("/^[a-z]+\$/", "abc")"#;
    let rows: Vec<(&str, Node)> = vec![
        ("(true || false)", bin("or", c(true), c(false))),
        ("(true || false)", bin("||", c(true), c(false))),
        ("(true xor true)", bin("xor", c(true), c(true))),
        ("(true && false)", bin("and", c(true), c(false))),
        ("(true && false)", bin("&&", c(true), c(false))),
        ("(2 & 4)", bin("&", c(2), c(4))),
        ("(2 | 4)", bin("|", c(2), c(4))),
        ("(2 ^ 4)", bin("^", c(2), c(4))),
        ("(2 << 4)", bin("<<", c(2), c(4))),
        ("(32 >> 4)", bin(">>", c(32), c(4))),
        ("(1 < 2)", bin("<", c(1), c(2))),
        ("(1 <= 2)", bin("<=", c(1), c(2))),
        ("(1 <= 1)", bin("<=", c(1), c(1))),
        ("(1 > 2)", bin(">", c(1), c(2))),
        ("(1 >= 2)", bin(">=", c(1), c(2))),
        ("(1 >= 1)", bin(">=", c(1), c(1))),
        ("(true === true)", bin("===", c(true), c(true))),
        ("(true !== true)", bin("!==", c(true), c(true))),
        ("(2 == 1)", bin("==", c(2), c(1))),
        ("(2 != 1)", bin("!=", c(2), c(1))),
        ("(1 - 2)", bin("-", c(1), c(2))),
        ("(1 + 2)", bin("+", c(1), c(2))),
        ("(2 * 2)", bin("*", c(2), c(2))),
        ("(2 / 2)", bin("/", c(2), c(2))),
        ("(5 % 2)", bin("%", c(5), c(2))),
        ("pow(5, 2)", bin("**", c(5), c(2))),
        (r#"("a" . "b")"#, bin("~", c("a"), c("b"))),
        (
            r#"\in_array("a", [0 => "a", 1 => "b"], true)"#,
            bin("in", c("a"), arr()),
        ),
        (
            r#"\in_array("c", [0 => "a", 1 => "b"], true)"#,
            bin("in", c("c"), arr()),
        ),
        (
            r#"!\in_array("c", [0 => "a", 1 => "b"], true)"#,
            bin("not in", c("c"), arr()),
        ),
        (
            r#"!\in_array("a", [0 => "a", 1 => "b"], true)"#,
            bin("not in", c("a"), arr()),
        ),
        ("range(1, 3)", bin("..", c(1), c(3))),
        (matches_src, bin("matches", c("abc"), c("/^[a-z]+$/"))),
        (
            r#"str_starts_with("abc", "a")"#,
            bin("starts with", c("abc"), c("a")),
        ),
        (
            r#"str_ends_with("abc", "a")"#,
            bin("ends with", c("abc"), c("a")),
        ),
    ];
    compile_rows(rows, &no_functions());
}

#[test]
fn binary_node_dump() {
    let arr = || Node::array(list_array(&["a", "b"]));
    let rows: Vec<(&str, Node)> = vec![
        ("(true or false)", bin("or", c(true), c(false))),
        ("(true || false)", bin("||", c(true), c(false))),
        ("(true xor true)", bin("xor", c(true), c(true))),
        ("(true and false)", bin("and", c(true), c(false))),
        ("(true && false)", bin("&&", c(true), c(false))),
        ("(2 & 4)", bin("&", c(2), c(4))),
        ("(2 | 4)", bin("|", c(2), c(4))),
        ("(2 ^ 4)", bin("^", c(2), c(4))),
        ("(2 << 4)", bin("<<", c(2), c(4))),
        ("(32 >> 4)", bin(">>", c(32), c(4))),
        ("(1 < 2)", bin("<", c(1), c(2))),
        ("(1 <= 2)", bin("<=", c(1), c(2))),
        ("(1 <= 1)", bin("<=", c(1), c(1))),
        ("(1 > 2)", bin(">", c(1), c(2))),
        ("(1 >= 2)", bin(">=", c(1), c(2))),
        ("(1 >= 1)", bin(">=", c(1), c(1))),
        ("(true === true)", bin("===", c(true), c(true))),
        ("(true !== true)", bin("!==", c(true), c(true))),
        ("(2 == 1)", bin("==", c(2), c(1))),
        ("(2 != 1)", bin("!=", c(2), c(1))),
        ("(1 - 2)", bin("-", c(1), c(2))),
        ("(1 + 2)", bin("+", c(1), c(2))),
        ("(2 * 2)", bin("*", c(2), c(2))),
        ("(2 / 2)", bin("/", c(2), c(2))),
        ("(5 % 2)", bin("%", c(5), c(2))),
        ("(5 ** 2)", bin("**", c(5), c(2))),
        (r#"("a" ~ "b")"#, bin("~", c("a"), c("b"))),
        (r#"("a" in ["a", "b"])"#, bin("in", c("a"), arr())),
        (r#"("c" in ["a", "b"])"#, bin("in", c("c"), arr())),
        (r#"("c" not in ["a", "b"])"#, bin("not in", c("c"), arr())),
        (r#"("a" not in ["a", "b"])"#, bin("not in", c("a"), arr())),
        ("(1 .. 3)", bin("..", c(1), c(3))),
        (
            r#"("abc" matches "/^[a-z]+$/")"#,
            bin("matches", c("abc"), c("/^[a-z]+$/")),
        ),
    ];
    dump_rows(rows);
}

const BAD_REGEXP: &str = "Regexp \"this is not a regexp\" passed to \"matches\" is not valid: Delimiter must not be alphanumeric";

#[test]
fn binary_node_evaluate_matches_with_invalid_regexp() {
    let node = bin("matches", c("abc"), c("this is not a regexp"));
    let e = err_of(node.evaluate(&no_functions(), &Values::new()));
    assert_eq!(e.kind(), "SyntaxError");
    assert!(e.message().starts_with(BAD_REGEXP), "{}", e.message());
}

#[test]
fn binary_node_evaluate_matches_with_invalid_regexp_as_expression() {
    let node = bin("matches", c("abc"), n("regexp"));
    let values = vals([("regexp", s("this is not a regexp"))]);
    let e = err_of(node.evaluate(&no_functions(), &values));
    assert_eq!(e.kind(), "SyntaxError");
    assert!(e.message().starts_with(BAD_REGEXP), "{}", e.message());
}

#[test]
fn binary_node_compile_matches_with_invalid_regexp() {
    let node = bin("matches", c("abc"), c("this is not a regexp"));
    let e = compile(&node, &no_functions()).unwrap_err();
    assert_eq!(e.kind(), "SyntaxError");
    assert!(e.message().starts_with(BAD_REGEXP), "{}", e.message());
}

#[test]
fn binary_node_compile_matches_with_boolean_binary_node() {
    let node = bin("matches", c("abc"), bin("||", c(true), c(false)));
    let e = compile(&node, &no_functions()).unwrap_err();
    assert_eq!(e.kind(), "SyntaxError");
    assert!(
        e.message()
            .contains("The regex passed to \"matches\" must be a string"),
        "{}",
        e.message()
    );
}

#[test]
fn binary_node_compile_matches_with_string_binary_node() {
    let node = bin("matches", c("abc"), bin("~", c("a"), c("b")));
    compile(&node, &no_functions()).unwrap();
}

#[test]
fn binary_node_division_by_zero() {
    let node = bin("/", c(1), c(0));
    let e = err_of(node.evaluate(&no_functions(), &Values::new()));
    assert_eq!(e.kind(), "DivisionByZeroError");
    assert_eq!(e.message(), "Division by zero.");
}

#[test]
fn binary_node_modulo_by_zero() {
    let node = bin("%", c(1), c(0));
    let e = err_of(node.evaluate(&no_functions(), &Values::new()));
    assert_eq!(e.kind(), "DivisionByZeroError");
    assert_eq!(e.message(), "Modulo by zero.");
}

#[test]
fn binary_node_in_operator_strictness() {
    for needle in [Value::Int(1), s("true")] {
        let mut a = ArrayNode::new();
        a.add_element(c("1"), None);
        a.add_element(c(true), None);
        let node = bin("in", c(needle.clone()), Node::array(a));
        assert_eq!(
            node.evaluate(&no_functions(), &Values::new()).unwrap(),
            Value::Bool(false),
            "needle {needle:?}"
        );
    }
}

#[test]
fn binary_node_evaluate_unsupported_operator() {
    let node = bin("unsupported", c(1), c(2));
    let e = err_of(node.evaluate(&no_functions(), &Values::new()));
    assert_eq!(e.kind(), "LogicException");
    assert_eq!(
        e.message(),
        "\"Symfony\\Component\\ExpressionLanguage\\Node\\BinaryNode\" does not support the \"unsupported\" operator."
    );
}

// ---------------------------------------------------------- ConditionalNode

fn conditional_rows() -> Vec<Node> {
    vec![
        Node::conditional(c(true), Some(c(1)), c(2)),
        Node::conditional(c(false), Some(c(1)), c(2)),
        // `new ConditionalNode($node, $node, ...)`: `a ?: b`
        Node::conditional(c(3), None, c(2)),
    ]
}

#[test]
fn conditional_node_evaluate() {
    let nodes = conditional_rows();
    let expected = [Value::Int(1), Value::Int(2), Value::Int(3)];
    eval_rows(
        expected
            .into_iter()
            .zip(nodes)
            .map(|(e, n)| (e, n, Values::new()))
            .collect(),
        &no_functions(),
    );
}

#[test]
fn conditional_node_compile() {
    let nodes = conditional_rows();
    let expected = [
        "((true) ? (1) : (2))",
        "((false) ? (1) : (2))",
        "((3) ?: (2))",
    ];
    compile_rows(expected.into_iter().zip(nodes).collect(), &no_functions());
}

#[test]
fn conditional_node_dump() {
    let nodes = conditional_rows();
    let expected = ["(true ? 1 : 2)", "(false ? 1 : 2)", "(3 ?: 2)"];
    dump_rows(expected.into_iter().zip(nodes).collect());
}

// ------------------------------------------------------------- ConstantNode

#[test]
fn constant_node_evaluate() {
    let rows = vec![
        (Value::Bool(false), c(false)),
        (Value::Bool(true), c(true)),
        (Value::Null, c(Value::Null)),
        (Value::Int(3), c(3)),
        (Value::Float(3.3), c(3.3)),
        (s("foo"), c("foo")),
        (
            Value::hash([(ki(0), Value::Int(1)), (k("b"), s("a"))]),
            c(Value::hash([(ki(0), Value::Int(1)), (k("b"), s("a"))])),
        ),
    ];
    eval_rows(
        rows.into_iter()
            .map(|(e, n)| (e, n, Values::new()))
            .collect(),
        &no_functions(),
    );
}

#[test]
fn constant_node_compile() {
    let rows: Vec<(&str, Node)> = vec![
        ("false", c(false)),
        ("true", c(true)),
        ("null", c(Value::Null)),
        ("3", c(3)),
        ("-10", c(-10)),
        ("0", c(0)),
        ("3.3", c(3.3)),
        ("42.0", c(42.0)),
        ("-1.23", c(-1.23)),
        ("0.1", c(0.1)),
        ("1.0", c(1.0)),
        ("1.0E-6", c(1.0e-6)),
        ("1.23456789E+20", c(1.23456789e20)),
        ("3.3", c(3.2999999999999998)),
        ("0.30000000000000004", c(0.1 + 0.2)),
        ("INF", c(f64::INFINITY)),
        ("-INF", c(f64::NEG_INFINITY)),
        ("NAN", c(f64::NAN)),
        (r#""foo""#, c("foo")),
        (r#""""#, c("")),
        (r#""a\"b""#, c("a\"b")),
        (
            r#"[0 => 1, "b" => "a"]"#,
            c(Value::hash([(ki(0), Value::Int(1)), (k("b"), s("a"))])),
        ),
        ("[]", c(Value::list([]))),
    ];
    compile_rows(rows, &no_functions());
}

#[test]
fn constant_node_dump() {
    let rows: Vec<(&str, Node)> = vec![
        ("false", c(false)),
        ("true", c(true)),
        ("null", c(Value::Null)),
        ("3", c(3)),
        ("3.3", c(3.3)),
        ("3.0", c(3.0)),
        ("0.30000000000000004", c(0.1 + 0.2)),
        (r#""foo""#, c("foo")),
        (r#""a\tb\nc\rd\ve\ff""#, c("a\tb\nc\rd\x0be\x0cf")),
        (r#""0""#, c("0")),
        (r#""01""#, c("01")),
        (r#""1e3""#, c("1e3")),
        (r#""-1.5""#, c("-1.5")),
        (r#"" 42 ""#, c(" 42 ")),
        (r#"{"01": "1e3"}"#, c(Value::hash([(k("01"), s("1e3"))]))),
        (r#"["0", 0]"#, c(Value::list([s("0"), Value::Int(0)]))),
        ("foo", Node::identifier("foo", false)),
        (
            r#"{0: 1, "b": "a", 1: true}"#,
            c(Value::hash([
                (ki(0), Value::Int(1)),
                (k("b"), s("a")),
                (ki(1), Value::Bool(true)),
            ])),
        ),
        (
            r#"{"a\"b": "c", "a\\b": "d"}"#,
            c(Value::hash([(k("a\"b"), s("c")), (k("a\\b"), s("d"))])),
        ),
        (r#"["c", "d"]"#, c(Value::list([s("c"), s("d")]))),
        (
            r#"{"a": ["b"]}"#,
            c(Value::hash([(k("a"), Value::list([s("b")]))])),
        ),
        (
            r#"{(-1): "a", 1: "b"}"#,
            c(Value::hash([(ki(-1), s("a")), (ki(1), s("b"))])),
        ),
    ];
    dump_rows(rows);
}

// ------------------------------------------------------------- FunctionNode

fn foo_functions() -> Functions {
    let mut f = Functions::new();
    f.insert(
        "foo".into(),
        ExpressionFunction::new(
            "foo",
            |args| format!("foo({})", args[0]),
            |_vars, args| Ok(args[0].clone()),
        ),
    );
    f
}

#[test]
fn function_node_evaluate() {
    eval_rows(
        vec![(
            s("bar"),
            Node::function("foo", vec![c("bar")]),
            Values::new(),
        )],
        &foo_functions(),
    );
}

#[test]
fn function_node_compile() {
    compile_rows(
        vec![(r#"foo("bar")"#, Node::function("foo", vec![c("bar")]))],
        &foo_functions(),
    );
}

#[test]
fn function_node_dump() {
    dump_rows(vec![(
        r#"foo("bar")"#,
        Node::function("foo", vec![c("bar")]),
    )]);
}

// ------------------------------------------------------------- GetAttrNode

fn get_attr(node: Node, attr: Node, args: Vec<Node>, kind: GetAttrType, null_safe: bool) -> Node {
    Node::get_attr(node, attr, args, kind, null_safe)
}

/// PHP passes an `ArrayNode` as the arguments of non-null-safe nodes: it is a single array argument here.
fn arr_args() -> Vec<Node> {
    vec![Node::array(array_node())]
}

fn hash_ba() -> Value {
    Value::hash([(k("b"), s("a")), (ki(0), s("b"))])
}

#[test]
fn get_attr_node_evaluate() {
    use GetAttrType::*;
    let nested = get_attr(
        get_attr(n("foo"), c(0), vec![], Array, true),
        c(1),
        vec![],
        Array,
        true,
    );
    let rows: Vec<(Value, Node, Values)> = vec![
        (
            s("b"),
            get_attr(n("foo"), c(0), arr_args(), Array, false),
            vals([("foo", hash_ba())]),
        ),
        (
            s("a"),
            get_attr(n("foo"), c("b"), arr_args(), Array, false),
            vals([("foo", hash_ba())]),
        ),
        (
            s("bar"),
            get_attr(n("foo"), c("foo"), arr_args(), Property, false),
            vals([("foo", obj())]),
        ),
        (
            s("baz"),
            get_attr(n("foo"), c("foo"), arr_args(), Method, false),
            vals([("foo", obj())]),
        ),
        (
            s("a"),
            get_attr(n("foo"), n("index"), arr_args(), Array, false),
            vals([("foo", hash_ba()), ("index", s("b"))]),
        ),
        (
            Value::Null,
            get_attr(n("foo"), c(0), vec![], Array, true),
            vals([("foo", Value::Null)]),
        ),
        // null-safe array access against an \ArrayAccess receiver
        (
            s("v"),
            get_attr(n("foo"), c("k"), vec![], Array, true),
            vals([(
                "foo",
                Value::object(ArrayObject(expression_language::Array::from_iter([(
                    k("k"),
                    s("v"),
                )]))),
            )]),
        ),
        // nested null-safe array access on a present 2D structure
        (
            s("x"),
            nested,
            vals([("foo", Value::list([Value::list([s("a"), s("x")])]))]),
        ),
    ];
    eval_rows(rows, &no_functions());
}

#[test]
fn get_attr_node_evaluate_null_safe_array_on_non_array_throws() {
    let node = get_attr(n("foo"), c(0), vec![], GetAttrType::Array, true);
    let e = err_of(node.evaluate(&no_functions(), &vals([("foo", Value::Int(42))])));
    assert_eq!(e.kind(), "RuntimeException");
    assert_eq!(e.message(), "Unable to get an item of non-array \"foo\".");
}

#[test]
fn get_attr_node_compile() {
    use GetAttrType::*;
    let gca = r"\Symfony\Component\ExpressionLanguage\Node\GetAttrNode::convertToArrayAccess";
    let nested_expected =
        format!(r#"{gca}({gca}($foo, "foo")?->offsetGet(0), "foo?.[0]")?->offsetGet(1)"#);
    let nested = get_attr(
        get_attr(n("foo"), c(0), vec![], Array, true),
        c(1),
        vec![],
        Array,
        true,
    );
    let first_expected = format!(r#"{gca}($foo, "foo")?->offsetGet(0)"#);
    let rows: Vec<(&str, Node)> = vec![
        (
            "$foo[0]",
            get_attr(n("foo"), c(0), arr_args(), Array, false),
        ),
        (
            r#"$foo["b"]"#,
            get_attr(n("foo"), c("b"), arr_args(), Array, false),
        ),
        (
            "$foo->foo",
            get_attr(n("foo"), c("foo"), arr_args(), Property, false),
        ),
        (
            r#"$foo->foo(["b" => "a", 0 => "b"])"#,
            get_attr(n("foo"), c("foo"), arr_args(), Method, false),
        ),
        (
            "$foo[$index]",
            get_attr(n("foo"), n("index"), arr_args(), Array, false),
        ),
        (
            &first_expected,
            get_attr(n("foo"), c(0), vec![], Array, true),
        ),
        (&nested_expected, nested),
    ];
    compile_rows(rows, &no_functions());
}

#[test]
fn get_attr_node_dump() {
    use GetAttrType::*;
    let rows: Vec<(&str, Node)> = vec![
        ("foo[0]", get_attr(n("foo"), c(0), arr_args(), Array, false)),
        (
            r#"foo["b"]"#,
            get_attr(n("foo"), c("b"), arr_args(), Array, false),
        ),
        (
            "foo.foo",
            get_attr(n("foo"), n("foo"), arr_args(), Property, false),
        ),
        (
            r#"foo.foo({"b": "a", 0: "b"})"#,
            get_attr(n("foo"), n("foo"), arr_args(), Method, false),
        ),
        (
            "foo[index]",
            get_attr(n("foo"), n("index"), arr_args(), Array, false),
        ),
        (
            "foo?.foo()",
            get_attr(
                n("foo"),
                Node::identifier("foo", true),
                vec![],
                Method,
                false,
            ),
        ),
        ("foo?.[0]", get_attr(n("foo"), c(0), vec![], Array, true)),
        (
            "(null)?.foo",
            get_attr(
                c(Value::Null),
                Node::identifier("foo", true),
                vec![],
                Property,
                false,
            ),
        ),
        (
            r#"("foo")[0]"#,
            get_attr(c("foo"), c(0), vec![], Array, false),
        ),
        (
            r#"["a"][0]"#,
            get_attr(c(Value::list([s("a")])), c(0), vec![], Array, false),
        ),
    ];
    dump_rows(rows);
}

// Extra GetAttrNode behaviour (errors and null handling; the messages are the
// ones PHP produces, the scenarios come from the TS port's tests).

#[test]
fn get_attr_node_property_on_null_throws() {
    let node = get_attr(
        n("a"),
        Node::identifier("b", false),
        vec![],
        GetAttrType::Property,
        false,
    );
    let e = err_of(node.evaluate(&no_functions(), &vals([("a", Value::Null)])));
    assert_eq!(e.kind(), "RuntimeException");
    assert_eq!(
        e.message(),
        "Unable to get property \"b\" of non-object \"a\"."
    );
}

#[test]
fn get_attr_node_property_on_non_object_throws() {
    let node = get_attr(
        n("a"),
        Node::identifier("foo", false),
        vec![],
        GetAttrType::Property,
        false,
    );
    let e = err_of(node.evaluate(&no_functions(), &vals([("a", Value::Int(42))])));
    assert_eq!(
        e.message(),
        "Unable to get property \"foo\" of non-object \"a\"."
    );
}

#[test]
fn get_attr_node_method_on_null_throws() {
    let node = get_attr(
        n("a"),
        Node::identifier("b", false),
        vec![],
        GetAttrType::Method,
        false,
    );
    let e = err_of(node.evaluate(&no_functions(), &vals([("a", Value::Null)])));
    assert_eq!(e.kind(), "RuntimeException");
    assert_eq!(
        e.message(),
        "Unable to call method \"b\" of non-object \"a\"."
    );
}

#[test]
fn get_attr_node_method_on_non_object_throws() {
    let node = get_attr(c(42), c("fooMethod"), vec![], GetAttrType::Method, false);
    let e = err_of(node.evaluate(&no_functions(), &Values::new()));
    assert!(
        e.message().starts_with("Unable to call method"),
        "{}",
        e.message()
    );
}

#[test]
fn get_attr_node_missing_method_throws() {
    let node = get_attr(n("o"), c("nope"), vec![], GetAttrType::Method, false);
    let e = err_of(node.evaluate(&no_functions(), &vals([("o", obj())])));
    assert_eq!(e.kind(), "RuntimeException");
    assert_eq!(
        e.message(),
        "Unable to call method \"nope\" of object \"Obj\"."
    );
}

#[test]
fn get_attr_node_array_on_null_throws() {
    let node = get_attr(n("a"), c(0), vec![], GetAttrType::Array, false);
    let e = err_of(node.evaluate(&no_functions(), &vals([("a", Value::Null)])));
    assert_eq!(e.kind(), "RuntimeException");
    assert_eq!(e.message(), "Unable to get an item of non-array \"a\".");
}

#[test]
fn get_attr_node_array_on_non_array_throws() {
    let node = get_attr(c(42), c("foo"), vec![], GetAttrType::Array, false);
    let e = err_of(node.evaluate(&no_functions(), &Values::new()));
    assert!(
        e.message()
            .starts_with("Unable to get an item of non-array"),
        "{}",
        e.message()
    );
}

#[test]
fn get_attr_node_null_safe_property_on_null_returns_null() {
    let node = get_attr(
        c(Value::Null),
        Node::identifier("foo", true),
        vec![],
        GetAttrType::Property,
        false,
    );
    assert_eq!(
        node.evaluate(&no_functions(), &Values::new()).unwrap(),
        Value::Null
    );
}

#[test]
fn get_attr_node_null_safe_method_on_null_returns_null() {
    let node = get_attr(
        c(Value::Null),
        Node::identifier("fooMethod", true),
        vec![],
        GetAttrType::Method,
        false,
    );
    assert_eq!(
        node.evaluate(&no_functions(), &Values::new()).unwrap(),
        Value::Null
    );
}

fn short_circuited_chain() -> Node {
    // a?.b
    get_attr(
        n("a"),
        Node::identifier("b", true),
        vec![],
        GetAttrType::Property,
        false,
    )
}

#[test]
fn get_attr_node_short_circuit_propagates_through_the_chain() {
    let a_null = vals([("a", Value::Null)]);
    for (attr, kind) in [
        (c("foo"), GetAttrType::Property),
        (c("fooMethod"), GetAttrType::Method),
        (c("foo"), GetAttrType::Array),
    ] {
        let node = get_attr(short_circuited_chain(), attr, vec![], kind, false);
        assert_eq!(
            node.evaluate(&no_functions(), &a_null).unwrap(),
            Value::Null,
            "{kind:?}"
        );
    }
}

#[test]
fn get_attr_node_does_not_remember_a_short_circuit() {
    // a?.b.c
    let node = get_attr(
        short_circuited_chain(),
        Node::identifier("c", false),
        vec![],
        GetAttrType::Property,
        false,
    );
    let f = no_functions();
    assert_eq!(
        node.evaluate(&f, &vals([("a", Value::Null)])).unwrap(),
        Value::Null
    );
    let a_b_null = DynObject::new("A").property("b", Value::Null).into_value();
    let e = err_of(node.evaluate(&f, &vals([("a", a_b_null)])));
    assert_eq!(
        e.message(),
        "Unable to get property \"c\" of non-object \"a?.b\"."
    );
    let a = DynObject::new("A")
        .property("b", DynObject::new("B").property("c", "x").into_value())
        .into_value();
    assert_eq!(node.evaluate(&f, &vals([("a", a)])).unwrap(), s("x"));
}

#[test]
fn get_attr_node_null_coalesce_flag_never_throws() {
    let f = no_functions();
    let mk = |recv: Value, attr: Node, kind: GetAttrType| {
        let mut node = get_attr(c(recv), attr, vec![], kind, false);
        if let Node::GetAttr(g) = &mut node {
            g.is_null_coalesce = true;
        }
        node
    };
    // properties
    for recv in [Value::Null, Value::Int(42), Value::Bool(true), s("abc")] {
        let node = mk(recv.clone(), c("length"), GetAttrType::Property);
        assert_eq!(
            node.evaluate(&f, &Values::new()).unwrap(),
            Value::Null,
            "{recv:?}"
        );
    }
    // array access
    assert_eq!(
        mk(Value::Int(42), c(0), GetAttrType::Array)
            .evaluate(&f, &Values::new())
            .unwrap(),
        Value::Null
    );
    assert_eq!(
        mk(Value::Null, c(0), GetAttrType::Array)
            .evaluate(&f, &Values::new())
            .unwrap(),
        Value::Null
    );
    assert_eq!(
        mk(s("abc"), c(0), GetAttrType::Array)
            .evaluate(&f, &Values::new())
            .unwrap(),
        s("a")
    );
    assert_eq!(
        mk(
            Value::hash([(k("a"), Value::Int(1))]),
            c("missing"),
            GetAttrType::Array
        )
        .evaluate(&f, &Values::new())
        .unwrap(),
        Value::Null
    );
}

// ----------------------------------------------------------------- NameNode

#[test]
fn name_node_evaluate() {
    eval_rows(
        vec![(s("bar"), n("foo"), vals([("foo", s("bar"))]))],
        &no_functions(),
    );
}

#[test]
fn name_node_compile() {
    compile_rows(vec![("$foo", n("foo"))], &no_functions());
}

#[test]
fn name_node_dump() {
    dump_rows(vec![("foo", n("foo"))]);
}

// ------------------------------------------------------ NullCoalescedNameNode

#[test]
fn null_coalesced_name_node_evaluate() {
    eval_rows(
        vec![(
            Value::Null,
            Node::NullCoalescedName("foo".into()),
            Values::new(),
        )],
        &no_functions(),
    );
}

#[test]
fn null_coalesced_name_node_compile() {
    compile_rows(
        vec![("($foo ?? null)", Node::NullCoalescedName("foo".into()))],
        &no_functions(),
    );
}

#[test]
fn null_coalesced_name_node_dump() {
    dump_rows(vec![("foo ?? null", Node::NullCoalescedName("foo".into()))]);
}

// ----------------------------------------------------------- NullCoalesceNode
// (no PHP node test; scenarios from the TS port, expected values in PHP form)

#[test]
fn null_coalesce_node() {
    let nc = |a: Node, b: Node| Node::null_coalesce(a, b);
    eval_rows(
        vec![
            (
                s("default"),
                nc(c(Value::Null), c("default")),
                Values::new(),
            ),
            (s("bar"), nc(c("bar"), c("default")), Values::new()),
            (
                Value::Null,
                nc(c(Value::Null), c(Value::Null)),
                Values::new(),
            ),
        ],
        &no_functions(),
    );
    compile_rows(
        vec![
            (
                r#"((null) ?? ("default"))"#,
                nc(c(Value::Null), c("default")),
            ),
            (r#"(("bar") ?? ("default"))"#, nc(c("bar"), c("default"))),
        ],
        &no_functions(),
    );
    dump_rows(vec![
        (
            r#"((null) ?? ("default"))"#,
            nc(c(Value::Null), c("default")),
        ),
        (r#"(("bar") ?? ("default"))"#, nc(c("bar"), c("default"))),
    ]);
}

#[test]
fn null_coalesce_node_with_get_attr() {
    let node = Node::null_coalesce(
        get_attr(n("foo"), c("bar"), vec![], GetAttrType::Property, false),
        c("default"),
    );
    assert_eq!(
        compile(&node, &no_functions()).unwrap(),
        r#"(($foo->bar) ?? ("default"))"#
    );
    // `foo` is an array, not an object: property access must not throw under `??`
    let values = vals([("foo", Value::hash([(k("bar"), Value::Null)]))]);
    assert_eq!(
        node.evaluate(&no_functions(), &values).unwrap(),
        s("default")
    );
    // `foo` undefined
    assert_eq!(
        node.evaluate(&no_functions(), &Values::new()).unwrap(),
        s("default")
    );
    // the GetAttr child is flagged
    match &node {
        Node::NullCoalesce { expr1, .. } => match &**expr1 {
            Node::GetAttr(g) => assert!(g.is_null_coalesce),
            other => panic!("unexpected {other:?}"),
        },
        other => panic!("unexpected {other:?}"),
    }
}

// ----------------------------------------------------------------- UnaryNode

#[test]
fn unary_node_evaluate() {
    let u = |op: &str, v: Node| Node::unary(op, v);
    let rows = vec![
        (Value::Int(-1), u("-", c(1))),
        (Value::Int(3), u("+", c(3))),
        (Value::Int(3), u("+", c("3"))),
        (Value::Float(1.5), u("+", c("1.5"))),
        (Value::Bool(false), u("!", c(true))),
        (Value::Bool(false), u("not", c(true))),
        (Value::Int(-6), u("~", c(5))),
    ];
    eval_rows(
        rows.into_iter()
            .map(|(e, n)| (e, n, Values::new()))
            .collect(),
        &no_functions(),
    );
}

#[test]
fn unary_node_compile() {
    let u = |op: &str, v: Node| Node::unary(op, v);
    compile_rows(
        vec![
            ("(-1)", u("-", c(1))),
            ("(+3)", u("+", c(3))),
            ("(!true)", u("!", c(true))),
            ("(!true)", u("not", c(true))),
            ("(~5)", u("~", c(5))),
        ],
        &no_functions(),
    );
}

#[test]
fn unary_node_dump() {
    let u = |op: &str, v: Node| Node::unary(op, v);
    dump_rows(vec![
        ("(- 1)", u("-", c(1))),
        ("(+ 3)", u("+", c(3))),
        ("(! true)", u("!", c(true))),
        ("(not true)", u("not", c(true))),
        ("(~ 5)", u("~", c(5))),
    ]);
}
