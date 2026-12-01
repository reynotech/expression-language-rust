//! Literal port of the TypeScript package's `src/node/*.test.ts` files
//! (`node.test.ts` excluded). The TS tests are the source of truth: nothing
//! here is adapted to PHP or to the current Rust behaviour. A test name is the
//! TS file, the `describe` path and the `test` title, joined with `__`.
//!
//! Conventions: JS integral number -> `Value::Int`, decimal/exponent literal ->
//! `Value::Float`; JS plain object that is only read as data -> `Value::hash`,
//! when properties/methods are read -> `DynObject`; JS arrays -> `Value::list`.
//! Data-driven TS tests (`forEach` over rows) check every row and report all
//! the mismatching rows at once. TS-only behaviour (`undefined`, prototypes,
//! `toArray()`, JSON serialisation...) is kept as `#[ignore = "TS-only: ..."]`.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]
#![allow(dead_code, non_snake_case)]

use expression_language::*;

// ---------------------------------------------------------------- helpers

fn c(v: impl Into<Value>) -> Node {
    Node::constant(v)
}

fn nm(name: &str) -> Node {
    Node::name(name)
}

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

fn i(v: i64) -> Value {
    Value::Int(v)
}

fn k(key: &str) -> Key {
    Key::from(key)
}

fn ki(key: i64) -> Key {
    Key::Int(key)
}

fn h(pairs: Vec<(Key, Value)>) -> Value {
    Value::Array(pairs.into_iter().collect())
}

fn ints(items: &[i64]) -> Value {
    Value::list(items.iter().map(|v| Value::Int(*v)))
}

fn strs(items: &[&str]) -> Value {
    Value::list(items.iter().map(|v| s(v)))
}

fn floats(items: &[f64]) -> Value {
    Value::list(items.iter().map(|v| Value::Float(*v)))
}

fn vals(items: Vec<(&str, Value)>) -> Values {
    items.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn no_values() -> Values {
    Values::new()
}

fn no_functions() -> Functions {
    Functions::with_dialect(Dialect::Js)
}

fn eval(node: &Node, values: &Values) -> Result<Value> {
    node.evaluate(&no_functions(), values)
}

fn compile_with(node: &Node, functions: &Functions) -> Result<String> {
    let mut compiler = Compiler::new(functions);
    compiler.compile(node)?;
    Ok(compiler.source().to_owned())
}

fn compile(node: &Node) -> Result<String> {
    compile_with(node, &no_functions())
}

/// A constant that is (or is not) an identifier and (or is not) null-safe.
fn const_flags(v: impl Into<Value>, is_identifier: bool, is_null_safe: bool) -> Node {
    Node::Constant(ConstantNode {
        value: v.into(),
        is_identifier,
        is_null_safe,
    })
}

/// `node.attributes.is_null_coalesce = true`
fn with_null_coalesce(mut node: Node) -> Node {
    if let Node::GetAttr(g) = &mut node {
        g.is_null_coalesce = true;
    }
    node
}

fn expect_err_contains(result: Result<Value>, message: &str) {
    match result {
        Ok(v) => panic!("expected an error containing {message:?}, got Ok({v:?})"),
        Err(e) => assert!(
            e.message().contains(message),
            "expected an error containing {message:?}, got {:?}",
            e
        ),
    }
}

/// Collects the mismatching rows of a data-driven test.
#[derive(Default)]
struct Report {
    failures: Vec<String>,
}

impl Report {
    fn evaluate(
        &mut self,
        row: usize,
        expected: &Value,
        node: &Node,
        functions: &Functions,
        values: &Values,
    ) {
        match node.evaluate(functions, values) {
            Ok(actual) if actual == *expected => {}
            Ok(actual) => self.failures.push(format!(
                "evaluate row {row} [{}]: expected {expected:?}, got {actual:?}",
                node.dump()
            )),
            Err(e) => self.failures.push(format!(
                "evaluate row {row} [{}]: expected {expected:?}, got error {e:?}",
                node.dump()
            )),
        }
    }

    fn compile(&mut self, row: usize, expected: &str, node: &Node, functions: &Functions) {
        match compile_with(node, functions) {
            Ok(actual) if actual == expected => {}
            Ok(actual) => self.failures.push(format!(
                "compile row {row} [{}]: expected {expected:?}, got {actual:?}",
                node.dump()
            )),
            Err(e) => self.failures.push(format!(
                "compile row {row} [{}]: expected {expected:?}, got error {e:?}",
                node.dump()
            )),
        }
    }

    fn dump(&mut self, row: usize, expected: &str, node: &Node) {
        let actual = node.dump_with(Dialect::Js);
        if actual != expected {
            self.failures.push(format!(
                "dump row {row}: expected {expected:?}, got {actual:?}"
            ));
        }
    }

    fn finish(self) {
        assert!(
            self.failures.is_empty(),
            "{} failing row(s):\n{}",
            self.failures.len(),
            self.failures.join("\n")
        );
    }
}

fn run_evaluate(rows: Vec<(Value, Node)>) {
    let mut r = Report::default();
    for (n, (expected, node)) in rows.iter().enumerate() {
        r.evaluate(n, expected, node, &no_functions(), &no_values());
    }
    r.finish();
}

fn run_compile(rows: Vec<(&str, Node)>) {
    let mut r = Report::default();
    for (n, (expected, node)) in rows.iter().enumerate() {
        r.compile(n, expected, node, &no_functions());
    }
    r.finish();
}

fn run_dump(rows: Vec<(&str, Node)>) {
    let mut r = Report::default();
    for (n, (expected, node)) in rows.iter().enumerate() {
        r.dump(n, expected, node);
    }
    r.finish();
}

// ------------------------------------------------------------ arguments-node
//
// Rust has no ArgumentsNode: the arguments of a call are a `Vec<Node>`. They
// are checked through a function whose compiler joins its compiled arguments
// (`compileArguments`), and whose dump is `args(<arguments>)`.

mod arguments_node {
    use super::*;

    fn arguments_functions() -> Functions {
        let mut f = Functions::with_dialect(Dialect::Js);
        f.insert(
            "args".into(),
            ExpressionFunction::new("args", |a| a.join(", "), |_, _| Ok(Value::Null)),
        );
        f
    }

    fn get_array_node() -> Vec<Node> {
        vec![c("a"), c("b")]
    }

    fn call(args: Vec<Node>) -> Node {
        Node::function("args", args)
    }

    fn dump_arguments(args: Vec<Node>) -> String {
        let d = call(args).dump();
        d.strip_prefix("args(")
            .unwrap()
            .strip_suffix(')')
            .unwrap()
            .to_owned()
    }

    #[test]
    fn arguments_node__should_return_expected_compile_data() {
        let src = compile_with(&call(get_array_node()), &arguments_functions()).unwrap();
        assert_eq!(src, r#""a", "b""#);
    }

    #[test]
    fn arguments_node__should_return_expected_dump_data() {
        assert_eq!(dump_arguments(get_array_node()), r#""a", "b""#);
    }

    #[test]
    #[ignore = "TS-only: toBeInstanceOf(ArgumentsNode); Rust has no ArgumentsNode type"]
    fn arguments_node__should_create_an_instance_of_arguments_node() {
        unreachable!("no ArgumentsNode type in Rust");
    }

    #[test]
    #[ignore = "TS-only: ArgumentsNode.toArray() has no Rust counterpart"]
    fn arguments_node__should_return_an_empty_array_for_no_arguments() {
        assert_eq!(dump_arguments(vec![]), "");
    }

    #[test]
    #[ignore = "TS-only: ArgumentsNode.toArray() has no Rust counterpart"]
    fn arguments_node__should_return_array_with_one_argument_and_no_comma() {
        assert_eq!(dump_arguments(vec![c("a")]), r#""a""#);
    }

    #[test]
    #[ignore = "TS-only: ArgumentsNode.toArray() has no Rust counterpart"]
    fn arguments_node__should_return_array_with_multiple_arguments_and_commas() {
        assert_eq!(
            dump_arguments(vec![c("a"), c("b"), c("c")]),
            r#""a", "b", "c""#
        );
    }

    #[test]
    fn arguments_node__should_call_compile_arguments_with_compiler_in_compile() {
        let f = arguments_functions();
        assert!(compile_with(&call(vec![]), &f).is_ok());
        assert!(compile_with(&call(get_array_node()), &f).is_ok());
    }
}

// ---------------------------------------------------------------- array-node

mod array_node {
    use super::*;

    fn create_array_node() -> ArrayNode {
        let mut a = ArrayNode::new();
        a.add_element(c("a"), Some(c("b")));
        a.add_element(c("b"), None);
        a
    }

    fn node() -> Node {
        Node::array(create_array_node())
    }

    #[test]
    #[ignore = "TS-only: JSON.stringify/JSON.parse round trip of a node (Rust: a clone is compared by dump)"]
    fn array_node__should_serialize_and_unserialize_correctly() {
        let mut array_node = create_array_node();
        array_node.add_element(c("a"), Some(c("b")));
        array_node.add_element(c("b"), None);
        let array_node = Node::array(array_node);
        let unserialized = array_node.clone();
        assert_eq!(array_node.dump(), unserialized.dump());
        assert_ne!(node().dump(), unserialized.dump());
    }

    #[test]
    fn array_node__should_return_correct_evaluation_data() {
        run_evaluate(vec![(h(vec![(k("b"), s("a")), (ki(0), s("b"))]), node())]);
    }

    #[test]
    #[ignore = "TS-only (ts-test-bug): the TS test never compiles anything (it compares getCompileData() with itself); the real TS compile() output is {\"b\": \"a\", 0: \"b\"}, which get_attr_node__should_compile_node_correctly expects"]
    fn array_node__should_return_correct_compile_data() {
        run_compile(vec![(r#"{"b": "a", "0": "b"}"#, node())]);
    }

    #[test]
    #[ignore = "TS-only (ts-test-bug): TS builds array1/array2 from the shared createArrayNode() base (already holding \"b\" and 0 entries) but expects dumps of fresh arrays; Rust/PHP dump all elements"]
    fn array_node__should_return_correct_dump_data() {
        let mut array1 = create_array_node();
        array1.add_element(c("c"), Some(c("a\"b")));
        array1.add_element(c("d"), Some(c("a\\b")));

        let mut array2 = create_array_node();
        array2.add_element(c("c"), None);
        array2.add_element(c("d"), None);

        // as written in the TS test: array1 and array2 are *not* built from an empty node
        run_dump(vec![
            (r#"{"b": "a", 0: "b"}"#, node()),
            (r#"{"a\"b": "c", "a\\b": "d"}"#, Node::array(array1)),
            (r#"["c", "d"]"#, Node::array(array2)),
        ]);
    }

    #[test]
    fn array_node_hash_keys__should_evaluate_proto_to_an_own_property_like_any_other_key() {
        let mut node = ArrayNode::new();
        node.add_element(c(7), Some(c("__proto__")));
        node.add_element(c(1), Some(c("safe")));
        let hash = eval(&Node::array(node), &no_values()).unwrap();
        let array = hash.as_array().expect("an array");
        assert!(!array.is_list());
        assert_eq!(array.get(&Key::Str("__proto__".into())), Some(&i(7)));
        assert_eq!(array.get(&Key::Str("safe".into())), Some(&i(1)));
    }

    #[test]
    #[ignore = "TS-only: Object.getPrototypeOf(hash) === Object.prototype"]
    fn array_node_hash_keys__should_evaluate_proto_to_an_own_property_like_any_other_key__prototype(
    ) {
        unreachable!("no prototypes in Rust");
    }

    #[test]
    fn array_node_hash_keys__should_build_a_hash_not_an_array_from_a_lone_proto_key() {
        let mut node = ArrayNode::new();
        node.add_element(c(1), Some(c("__proto__")));
        let hash = eval(&Node::array(node), &no_values()).unwrap();
        let array = hash.as_array().expect("an array");
        assert!(!array.is_list());
        assert_eq!(array.get(&Key::Str("__proto__".into())), Some(&i(1)));
    }
}

// --------------------------------------------------------------- binary-node

mod binary_node {
    use super::*;

    fn bin(op: &str, l: Node, r: Node) -> Node {
        Node::binary(op, l, r)
    }

    fn generate_node() -> Node {
        let mut array = ArrayNode::new();
        array.add_element(c("a"), None);
        array.add_element(c("b"), None);
        Node::array(array)
    }

    fn hash_node() -> Node {
        let mut node = ArrayNode::new();
        node.add_element(c(1), Some(c("a")));
        node.add_element(c(2), Some(c("b")));
        Node::array(node)
    }

    fn b(v: bool) -> Value {
        Value::Bool(v)
    }

    fn get_evaluate_data() -> Vec<(Value, Node)> {
        let array = generate_node();
        vec![
            (b(true), bin("or", c(true), c(false))),
            (b(true), bin("||", c(true), c(false))),
            (b(false), bin("xor", c(true), c(true))),
            (b(true), bin("xor", c(true), c(false))),
            (b(true), bin("xor", c(false), c(true))),
            (b(false), bin("xor", c(false), c(false))),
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
            (b(true), bin("in", c("a"), array.clone())),
            (b(false), bin("in", c("c"), array.clone())),
            (b(true), bin("not in", c("c"), array.clone())),
            (b(false), bin("not in", c("a"), array)),
            (ints(&[1, 2, 3]), bin("..", c(1), c(3))),
            (b(true), bin("starts with", c("abc"), c("a"))),
            (b(false), bin("starts with", c("abc"), c("b"))),
            (b(true), bin("contains", c("abcd"), c("bc"))),
            (b(true), bin("ends with", c("abc"), c("c"))),
            (b(false), bin("ends with", c("abc"), c("b"))),
            (b(true), bin("matches", c("abc"), c("/^[a-z]+$/"))),
            (b(false), bin("matches", c(""), c("/^[a-z]+$/"))),
            (b(false), bin("matches", c(Value::Null), c("/^[a-z]+$/"))),
            (b(false), bin("matches", c(Value::Null), c("^[a-z]+$"))),
            (b(true), bin("matches", c("ABC"), c("/^[a-z]+$/i"))),
            (b(false), bin("matches", c("ABC"), c("/^[a-z]+$/"))),
        ]
    }

    fn get_dump_data() -> Vec<(&'static str, Node)> {
        let array = generate_node();
        vec![
            ("(true or false)", bin("or", c(true), c(false))),
            ("(true || false)", bin("||", c(true), c(false))),
            ("(true xor true)", bin("xor", c(true), c(true))),
            ("(true xor false)", bin("xor", c(true), c(false))),
            ("(false xor true)", bin("xor", c(false), c(true))),
            ("(false xor false)", bin("xor", c(false), c(false))),
            ("(true and false)", bin("and", c(true), c(false))),
            ("(true && false)", bin("&&", c(true), c(false))),
            ("(2 & 4)", bin("&", c(2), c(4))),
            ("(2 | 4)", bin("|", c(2), c(4))),
            ("(2 ^ 4)", bin("^", c(2), c(4))),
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
            (r#"("a" in ["a", "b"])"#, bin("in", c("a"), array.clone())),
            (r#"("c" in ["a", "b"])"#, bin("in", c("c"), array.clone())),
            (
                r#"("c" not in ["a", "b"])"#,
                bin("not in", c("c"), array.clone()),
            ),
            (r#"("a" not in ["a", "b"])"#, bin("not in", c("a"), array)),
            ("(1 .. 3)", bin("..", c(1), c(3))),
            (
                r#"("abc" matches "/^[a-z]+/i$/")"#,
                bin("matches", c("abc"), c("/^[a-z]+/i$/")),
            ),
            (
                r#"("abcd" contains "bc")"#,
                bin("contains", c("abcd"), c("bc")),
            ),
            (
                r#"("abcd" starts with "a")"#,
                bin("starts with", c("abcd"), c("a")),
            ),
            (
                r#"("abcd" ends with "d")"#,
                bin("ends with", c("abcd"), c("d")),
            ),
        ]
    }

    fn get_compile_data() -> Vec<(&'static str, Node)> {
        let array = generate_node();
        vec![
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
                r#"inArray("a", ["a", "b"])"#,
                bin("in", c("a"), array.clone()),
            ),
            (
                r#"inArray("c", ["a", "b"])"#,
                bin("in", c("c"), array.clone()),
            ),
            (
                r#"notInArray("c", ["a", "b"])"#,
                bin("not in", c("c"), array.clone()),
            ),
            (
                r#"notInArray("a", ["a", "b"])"#,
                bin("not in", c("a"), array),
            ),
            ("range(1, 3)", bin("..", c(1), c(3))),
            (
                r#"(function (regexp, str) { try { var m = /^\/(.+)\/([a-z]*)$/.exec(regexp); if (m) { return new RegExp(m[1], m[2]).test(str ?? ""); } return new RegExp(regexp).test(str ?? ""); } catch (e) { throw new SyntaxError('Invalid regex passed to "matches".'); } })("/^[a-z]+$/", "abc")"#,
                bin("matches", c("abc"), c("/^[a-z]+$/")),
            ),
            (
                r#"strStartsWith("abc", "a")"#,
                bin("starts with", c("abc"), c("a")),
            ),
            (
                r#"strEndsWith("abc", "c")"#,
                bin("ends with", c("abc"), c("c")),
            ),
            (r#"strContains("a", "b")"#, bin("contains", c("a"), c("b"))),
        ]
    }

    #[test]
    fn binary_node__should_evaluate_node_correctly() {
        run_evaluate(get_evaluate_data());
    }

    #[test]
    fn binary_node__should_compile_node_correctly() {
        run_compile(get_compile_data());
    }

    #[test]
    fn binary_node__should_dump_node_correctly() {
        run_dump(get_dump_data());
    }

    #[test]
    fn binary_node__should_evaluate_fallback_or_and_operator_branches() {
        let e = |n: Node| eval(&n, &no_values()).unwrap();
        assert_eq!(e(bin("or", c(true), c(false))), Value::Bool(true));
        assert_eq!(e(bin("or", c(false), c(true))), Value::Bool(true));
        assert_eq!(e(bin("and", c(true), c(true))), Value::Bool(true));
        assert_eq!(e(bin("and", c(false), c(true))), Value::Bool(false));
    }

    #[test]
    fn binary_node__should_throw_syntax_error_for_matches_with_invalid_regex() {
        let node = bin("matches", c("abc"), c("/[invalid["));
        let err = eval(&node, &no_values()).unwrap_err();
        assert!(matches!(err, Error::Syntax(_)), "got {err:?}");
    }

    #[test]
    fn binary_node__should_throw_syntax_error_for_matches_with_wrong_node_type() {
        let right = bin("+", c(1), c(2));
        let node = bin("matches", c("abc"), right);
        let err = compile(&node).unwrap_err();
        assert!(matches!(err, Error::Syntax(_)), "got {err:?}");
    }

    #[test]
    fn binary_node__should_allow_matches_with_binary_node_when_operator_is_tilde() {
        let right = bin("~", c("pattern"), c("flags"));
        let node = bin("matches", c("abc"), right);
        let source = compile(&node).expect("compile must not fail");
        assert!(source.contains("matches"), "got {source:?}");
    }

    #[test]
    fn binary_node__should_throw_error_for_division_by_zero() {
        let node = bin("/", c(1), c(0));
        expect_err_contains(eval(&node, &no_values()), "Division by zero.");
    }

    #[test]
    fn binary_node__should_throw_error_for_modulo_by_zero() {
        let node = bin("%", c(1), c(0));
        expect_err_contains(eval(&node, &no_values()), "Modulo by zero.");
    }

    #[test]
    fn binary_node__should_throw_error_for_unsupported_operator() {
        let node = bin("unsupported", c(1), c(2));
        expect_err_contains(
            eval(&node, &no_values()),
            r#"Operator "unsupported" not supported."#,
        );
    }

    #[test]
    fn binary_node__should_evaluate_logical_or_in_fallback_switch() {
        let node = bin("||", c(false), c(true));
        assert_eq!(eval(&node, &no_values()).unwrap(), Value::Bool(true));
    }

    #[test]
    fn binary_node__should_evaluate_logical_and_in_fallback_switch() {
        let node = bin("&&", c(true), c(true));
        assert_eq!(eval(&node, &no_values()).unwrap(), Value::Bool(true));
    }

    #[test]
    #[ignore = "TS-only: patches the private static BinaryNode.FUNCTIONS table with a non-function entry"]
    fn binary_node__should_throw_error_for_unsupported_function_operator() {
        let node = bin("placeholderFunc", c(1), c(2));
        expect_err_contains(
            eval(&node, &no_values()),
            "Unsupported function operator: placeholderFunc",
        );
    }

    #[test]
    fn binary_node__should_evaluate_str_contains_str_starts_with_str_ends_with() {
        let e = |n: Node| eval(&n, &no_values()).unwrap();
        assert_eq!(
            e(bin("contains", c("hello world"), c("world"))),
            Value::Bool(true)
        );
        assert_eq!(
            e(bin("starts with", c("hello world"), c("hello"))),
            Value::Bool(true)
        );
        assert_eq!(
            e(bin("ends with", c("hello world"), c("world"))),
            Value::Bool(true)
        );
    }

    // ------------------------------------------------ BinaryNode range operator

    fn range(start: Value, end: Value) -> Result<Value> {
        eval(&bin("..", c(start), c(end)), &no_values())
    }

    macro_rules! range_case {
        ($(#[$meta:meta])* $name:ident, $start:expr, $end:expr, $expected:expr) => {
            $(#[$meta])*
            #[test]
            fn $name() {
                assert_eq!(range($start, $end).unwrap(), $expected);
            }
        };
    }

    range_case!(
        binary_node_range_operator__should_build_1_3_like_php_range,
        i(1),
        i(3),
        ints(&[1, 2, 3])
    );
    range_case!(
        binary_node_range_operator__should_build_3_1_like_php_range,
        i(3),
        i(1),
        ints(&[3, 2, 1])
    );
    range_case!(
        binary_node_range_operator__should_build_str_1_str_3_like_php_range,
        s("1"),
        s("3"),
        ints(&[1, 2, 3])
    );
    range_case!(
        binary_node_range_operator__should_build_str_3_str_1_like_php_range,
        s("3"),
        s("1"),
        ints(&[3, 2, 1])
    );
    range_case!(
        binary_node_range_operator__should_build_a_c_like_php_range,
        s("a"),
        s("c"),
        strs(&["a", "b", "c"])
    );
    range_case!(
        binary_node_range_operator__should_build_c_a_like_php_range,
        s("c"),
        s("a"),
        strs(&["c", "b", "a"])
    );
    range_case!(
        binary_node_range_operator__should_build_abc_c_like_php_range,
        s("abc"),
        s("c"),
        strs(&["a", "b", "c"])
    );
    range_case!(
        binary_node_range_operator__should_build_0_0_like_php_range,
        i(0),
        i(0),
        ints(&[0])
    );
    range_case!(
        binary_node_range_operator__should_build_1_5_4_like_php_range,
        Value::Float(1.5),
        i(4),
        floats(&[1.5, 2.5, 3.5])
    );
    range_case!(
        binary_node_range_operator__should_build_minus_1_1_like_php_range,
        i(-1),
        i(1),
        ints(&[-1, 0, 1])
    );
    range_case!(
        binary_node_range_operator__should_build_0_12_like_php_range,
        i(0),
        i(12),
        ints(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])
    );
    range_case!(
        binary_node_range_operator__should_build_a_i_like_php_range,
        s("a"),
        s("i"),
        strs(&["a", "b", "c", "d", "e", "f", "g", "h", "i"])
    );
    range_case!(
        binary_node_range_operator__should_build_c_a_like_php_range_2,
        s("c"),
        s("a"),
        strs(&["c", "b", "a"])
    );
    range_case!(
        binary_node_range_operator__should_build_space_1_3_space_like_php_range,
        s(" 1"),
        s("3 "),
        ints(&[1, 2, 3])
    );
    range_case!(
        binary_node_range_operator__should_build_plus_1_minus_1_like_php_range,
        s("+1"),
        s("-1"),
        ints(&[1, 0, -1])
    );
    range_case!(
        binary_node_range_operator__should_build_dot_5_2_dot_like_php_range,
        s(".5"),
        s("2."),
        floats(&[0.5, 1.5])
    );
    range_case!(
        binary_node_range_operator__should_build_1e1_12_like_php_range,
        s("1e1"),
        s("12"),
        ints(&[10, 11, 12])
    );

    range_case!(
        binary_node_range_operator__should_treat_0x1_0x3_as_characters_not_numbers,
        s("0x1"),
        s("0x3"),
        strs(&["0"])
    );
    range_case!(
        binary_node_range_operator__should_treat_0b1_0b11_as_characters_not_numbers,
        s("0b1"),
        s("0b11"),
        strs(&["0"])
    );
    range_case!(
        binary_node_range_operator__should_treat_0o7_0o1_as_characters_not_numbers,
        s("0o7"),
        s("0o1"),
        strs(&["0"])
    );
    range_case!(
        binary_node_range_operator__should_treat_1e_3_as_characters_not_numbers,
        s("1e"),
        s("3"),
        strs(&["1", "2", "3"])
    );
    range_case!(
        binary_node_range_operator__should_treat_infinity_k_as_characters_not_numbers,
        s("Infinity"),
        s("K"),
        strs(&["I", "J", "K"])
    );
    range_case!(
        binary_node_range_operator__should_treat_1_0_3_as_characters_not_numbers,
        s("1_0"),
        s("3"),
        strs(&["1", "2", "3"])
    );

    #[test]
    fn binary_node_range_operator__should_refuse_a_range_larger_than_max_range_length_instead_of_allocating_it(
    ) {
        let max = expression_language::ops::MAX_RANGE_LENGTH as i64;
        // RangeError
        let err = range(i(0), i(max)).unwrap_err();
        assert!(
            matches!(err, Error::Value(_)),
            "RangeError expected, got {err:?}"
        );
        // TypeError
        let err = range(s("a"), i(max)).unwrap_err();
        assert!(
            matches!(err, Error::Type(_)),
            "TypeError expected, got {err:?}"
        );
        let ok = range(i(1), i(max)).unwrap();
        assert_eq!(ok.as_array().unwrap().len() as i64, max);
    }

    #[test]
    fn binary_node_range_operator__should_terminate_for_endpoints_that_a_unit_step_cannot_advance()
    {
        assert_eq!(
            range(Value::Float(1e20), Value::Float(1e20)).unwrap(),
            floats(&[1e20])
        );
        assert_eq!(
            range(Value::Float(1e20), Value::Float(1e20 + 1.0)).unwrap(),
            floats(&[1e20])
        );
    }

    macro_rules! range_type_error {
        ($(#[$meta:meta])* $name:ident, $start:expr, $end:expr) => {
            $(#[$meta])*
            #[test]
            fn $name() {
                let err = range($start, $end).expect_err("a TypeError was expected");
                assert!(matches!(err, Error::Type(_)), "TypeError expected, got {err:?}");
            }
        };
    }

    range_type_error!(
        binary_node_range_operator__should_throw_a_type_error_for_infinity_infinity,
        Value::Float(f64::INFINITY),
        Value::Float(f64::INFINITY)
    );
    range_type_error!(
        binary_node_range_operator__should_throw_a_type_error_for_1_infinity,
        i(1),
        Value::Float(f64::INFINITY)
    );
    range_type_error!(
        binary_node_range_operator__should_throw_a_type_error_for_nan_1,
        Value::Float(f64::NAN),
        i(1)
    );
    range_type_error!(
        binary_node_range_operator__should_throw_a_type_error_for_null_3,
        Value::Null,
        i(3)
    );
    range_type_error!(
        binary_node_range_operator__should_throw_a_type_error_for_1_true,
        i(1),
        Value::Bool(true)
    );
    range_type_error!(
        binary_node_range_operator__should_throw_a_type_error_for_1_str_a,
        i(1),
        s("a")
    );
    range_type_error!(
        binary_node_range_operator__should_throw_a_type_error_for_empty_str_c,
        s(""),
        s("c")
    );
    range_type_error!(
        binary_node_range_operator__should_throw_a_type_error_for_1_array_1,
        i(1),
        ints(&[1])
    );

    // -------------------------------------------------- BinaryNode in operator

    #[test]
    fn binary_node_in_operator__should_look_through_the_values_of_a_hash_like_php_in_array() {
        let e = |n: Node| eval(&n, &no_values()).unwrap();
        assert_eq!(e(bin("in", c(1), hash_node())), Value::Bool(true));
        assert_eq!(e(bin("in", c("a"), hash_node())), Value::Bool(false));
        assert_eq!(e(bin("not in", c(3), hash_node())), Value::Bool(true));
    }

    fn in_case(needle: Value, haystack: Value, expected: bool) {
        let in_node = bin("in", c(needle.clone()), c(haystack.clone()));
        assert_eq!(eval(&in_node, &no_values()).unwrap(), Value::Bool(expected));
        let not_in = bin("not in", c(needle), c(haystack));
        assert_eq!(eval(&not_in, &no_values()).unwrap(), Value::Bool(!expected));
    }

    #[test]
    fn binary_node_in_operator__should_evaluate_van_in_kevin_van_zonneveld_as_php_in_array_strict()
    {
        in_case(s("van"), strs(&["Kevin", "van", "Zonneveld"]), true);
    }

    #[test]
    fn binary_node_in_operator__should_evaluate_vlado_in_hash_as_php_in_array_strict() {
        let haystack = h(vec![
            (ki(0), s("Kevin")),
            (k("vlado"), s("van")),
            (ki(1), s("Zonneveld")),
        ]);
        in_case(s("vlado"), haystack, false);
    }

    #[test]
    fn binary_node_in_operator__should_evaluate_1_in_str_1_str_2_str_3_as_php_in_array_strict() {
        in_case(i(1), strs(&["1", "2", "3"]), false);
    }

    #[test]
    #[ignore = "TS-only: Object.create({ inherited: 7 }) prototype chain (Rust: plain hash with the own key only)"]
    fn binary_node_in_operator__should_search_own_values_only() {
        let inherited = h(vec![(k("own"), i(1))]);
        let node = |needle: i64| bin("in", c(needle), c(inherited.clone()));
        assert_eq!(eval(&node(7), &no_values()).unwrap(), Value::Bool(false));
        assert_eq!(eval(&node(1), &no_values()).unwrap(), Value::Bool(true));
    }

    fn in_type_error(haystack: Value) {
        let err = eval(&bin("in", c(1), c(haystack.clone())), &no_values()).unwrap_err();
        assert!(
            matches!(err, Error::Type(_)),
            "in: TypeError expected, got {err:?}"
        );
        let err = eval(&bin("not in", c(1), c(haystack)), &no_values()).unwrap_err();
        assert!(
            matches!(err, Error::Type(_)),
            "not in: TypeError expected, got {err:?}"
        );
    }

    #[test]
    fn binary_node_in_operator__should_throw_a_type_error_for_in_and_not_in_on_null() {
        in_type_error(Value::Null);
    }

    #[test]
    fn binary_node_in_operator__should_throw_a_type_error_for_in_and_not_in_on_abc() {
        in_type_error(s("abc"));
    }

    #[test]
    fn binary_node_in_operator__should_throw_a_type_error_for_in_and_not_in_on_5() {
        in_type_error(i(5));
    }

    #[test]
    fn binary_node_in_operator__should_throw_a_type_error_for_in_and_not_in_on_true() {
        in_type_error(Value::Bool(true));
    }
}

// ----------------------------------------------------------- conditional-node

mod conditional_node {
    use super::*;

    fn cond(a: Node, b: Node, d: Node) -> Node {
        Node::conditional(a, Some(b), d)
    }

    fn get_evaluate_data() -> Vec<(Value, Node)> {
        vec![
            (i(1), cond(c(true), c(1), c(2))),
            (i(2), cond(c(false), c(1), c(2))),
        ]
    }

    // Rows built from `new ConstantNode(undefined)` are in the `*_undefined_row` tests below.
    fn get_compile_data() -> Vec<(&'static str, Node)> {
        vec![
            ("((true) ? (1) : (2))", cond(c(true), c(1), c(2))),
            ("((false) ? (1) : (2))", cond(c(false), c(1), c(2))),
            (
                r#"((true) ? ("test") : ("fail"))"#,
                cond(c(true), c("test"), c("fail")),
            ),
            (
                r#"((false) ? ("test") : ("fail"))"#,
                cond(c(false), c("test"), c("fail")),
            ),
            (
                r#"((false) ? (null) : ("not-null"))"#,
                cond(c(false), c(Value::Null), c("not-null")),
            ),
        ]
    }

    fn get_dump_data() -> Vec<(&'static str, Node)> {
        vec![
            ("(true ? 1 : 2)", cond(c(true), c(1), c(2))),
            ("(false ? 1 : 2)", cond(c(false), c(1), c(2))),
            ("(false ? 0 : 1)", cond(c(false), c(0), c(1))),
            (
                r#"(true ? "test" : "fail")"#,
                cond(c(true), c("test"), c("fail")),
            ),
            (
                r#"(false ? "test" : "fail")"#,
                cond(c(false), c("test"), c("fail")),
            ),
            (
                r#"(false ? null : "not-null")"#,
                cond(c(false), c(Value::Null), c("not-null")),
            ),
        ]
    }

    #[test]
    fn conditional_node__should_evaluate_correctly() {
        run_evaluate(get_evaluate_data());
    }

    #[test]
    fn conditional_node__should_compile_correctly() {
        run_compile(get_compile_data());
    }

    #[test]
    #[ignore = "TS-only: ConstantNode(undefined) differs from ConstantNode(null) (compiles to \"\")"]
    fn conditional_node__should_compile_correctly__undefined_row() {
        run_compile(vec![(
            r#"((false) ? ("") : ("defined"))"#,
            cond(c(false), c(Value::Null), c("defined")),
        )]);
    }

    #[test]
    fn conditional_node__should_dump_correctly() {
        run_dump(get_dump_data());
    }

    #[test]
    #[ignore = "TS-only: ConstantNode(undefined) differs from ConstantNode(null) (dumps as empty)"]
    fn conditional_node__should_dump_correctly__undefined_row() {
        run_dump(vec![(
            r#"(false ?  : "defined")"#,
            cond(c(false), c(Value::Null), c("defined")),
        )]);
    }
}

// -------------------------------------------------------------- constant-node

mod constant_node {
    use super::*;

    fn get_evaluate_data() -> Vec<(Value, Node)> {
        let one_b = || h(vec![(k("one"), i(1)), (k("b"), s("a"))]);
        vec![
            (Value::Bool(false), c(false)),
            (Value::Bool(true), c(true)),
            (Value::Null, c(Value::Null)),
            (i(3), c(3)),
            (Value::Float(3.3), c(3.3)),
            (s("foo"), c("foo")),
            (one_b(), c(one_b())),
        ]
    }

    fn get_compile_data() -> Vec<(&'static str, Node)> {
        vec![
            // Booleans
            ("false", c(false)),
            ("true", c(true)),
            // Null
            ("null", c(Value::Null)),
            // Integers
            ("3", c(3)),
            ("-10", c(-10)),
            ("0", c(0)),
            // Floats
            ("3.3", c(3.3)),
            ("42", c(42.0)),
            ("-1.23", c(-1.23)),
            ("0.1", c(0.1)),
            ("1", c(1.0)),
            ("0.000001", c(1.0e-6)),
            ("123456789000000000000", c(1.23456789e20)),
            ("3.3", c(3.2999999999999998)),
            ("0.30000000000000004", c(0.1 + 0.2)),
            ("Infinity", c(f64::INFINITY)),
            ("-Infinity", c(f64::NEG_INFINITY)),
            ("NaN", c(f64::NAN)),
            // Strings
            (r#""foo""#, c("foo")),
            (r#""""#, c("")),
            (r#""a\"b""#, c("a\"b")),
            // Arrays
            ("[]", c(Value::list(vec![]))),
            // Objects
            (
                r#"{"one":1, "b":"a"}"#,
                c(h(vec![(k("one"), i(1)), (k("b"), s("a"))])),
            ),
        ]
    }

    fn get_dump_data() -> Vec<(&'static str, Node)> {
        vec![
            ("false", c(false)),
            ("true", c(true)),
            ("null", c(Value::Null)),
            ("3", c(3)),
            ("3.3", c(3.3)),
            (r#""foo""#, c("foo")),
            ("foo", const_flags("foo", true, false)),
            (r#"{"one": 1}"#, c(h(vec![(k("one"), i(1))]))),
            (
                r#"{"one": 1, "c": true, "b": "a"}"#,
                c(h(vec![
                    (k("one"), i(1)),
                    (k("c"), Value::Bool(true)),
                    (k("b"), s("a")),
                ])),
            ),
            (r#"["c", "d"]"#, c(strs(&["c", "d"]))),
            (r#"{"a": ["b"]}"#, c(h(vec![(k("a"), strs(&["b"]))]))),
        ]
    }

    #[test]
    fn constant_node__should_evaluate_correctly() {
        run_evaluate(get_evaluate_data());
    }

    #[test]
    fn constant_node__should_compile_correctly() {
        run_compile(get_compile_data());
    }

    #[test]
    fn constant_node__should_dump_correctly() {
        run_dump(get_dump_data());
    }
}

// -------------------------------------------------------------- function-node

mod function_node {
    use super::*;

    fn get_callables() -> Functions {
        let mut f = Functions::with_dialect(Dialect::Js);
        f.insert(
            "foo".into(),
            ExpressionFunction::new(
                "foo",
                |args| format!("foo({})", args[0]),
                |_variables, args| Ok(args[0].clone()),
            ),
        );
        f
    }

    fn node() -> Node {
        Node::function("foo", vec![c("bar")])
    }

    #[test]
    fn function_node__should_evaluate_correctly() {
        let mut r = Report::default();
        r.evaluate(0, &s("bar"), &node(), &get_callables(), &no_values());
        r.finish();
    }

    #[test]
    fn function_node__should_compile_correctly() {
        let mut r = Report::default();
        r.compile(0, r#"foo("bar")"#, &node(), &get_callables());
        r.finish();
    }

    #[test]
    fn function_node__should_dump_correctly() {
        run_dump(vec![(r#"foo("bar")"#, node())]);
    }
}

// ------------------------------------------------------------- get-attr-node

mod get_attr_node {
    use super::*;

    fn obj() -> Value {
        DynObject::new("Obj")
            .property("foo", "bar")
            .method("fooMethod", |_| Ok(s("baz")))
            .into_value()
    }

    fn generate_node() -> ArrayNode {
        let mut array = ArrayNode::new();
        array.add_element(c("a"), Some(c("b")));
        array.add_element(c("b"), None);
        array
    }

    /// The TS tests pass an `ArrayNode` as the arguments node; it is the only argument here.
    fn generate_args() -> Vec<Node> {
        vec![Node::array(generate_node())]
    }

    fn b_a_hash() -> Value {
        h(vec![(k("b"), s("a")), (ki(0), s("b"))])
    }

    fn ga(node: Node, attribute: Node, args: Vec<Node>, kind: GetAttrType) -> Node {
        Node::get_attr(node, attribute, args, kind, false)
    }

    fn stdclass(props: Vec<(&str, Value)>) -> Value {
        let mut o = DynObject::new("stdClass");
        for (name, value) in props {
            o = o.property(name, value);
        }
        o.into_value()
    }

    #[test]
    fn get_attr_node__should_evaluate_node_correctly() {
        let rows: Vec<(Value, Node, Values)> = vec![
            (
                s("b"),
                ga(nm("foo"), c(0), generate_args(), GetAttrType::Array),
                vals(vec![("foo", b_a_hash())]),
            ),
            (
                s("a"),
                ga(nm("foo"), c("b"), generate_args(), GetAttrType::Array),
                vals(vec![("foo", b_a_hash())]),
            ),
            (
                s("bar"),
                ga(nm("foo"), c("foo"), generate_args(), GetAttrType::Property),
                vals(vec![("foo", obj())]),
            ),
            (
                s("baz"),
                ga(
                    nm("foo"),
                    c("fooMethod"),
                    generate_args(),
                    GetAttrType::Method,
                ),
                vals(vec![("foo", obj())]),
            ),
            (
                s("a"),
                ga(nm("foo"), nm("index"), generate_args(), GetAttrType::Array),
                vals(vec![("foo", b_a_hash()), ("index", s("b"))]),
            ),
            (
                Value::Null,
                Node::get_attr(nm("foo"), c(0), vec![], GetAttrType::Array, true),
                vals(vec![("foo", Value::Null)]),
            ),
        ];
        let mut r = Report::default();
        for (n, (expected, node, values)) in rows.iter().enumerate() {
            r.evaluate(n, expected, node, &no_functions(), values);
        }
        r.finish();
    }

    #[test]
    fn get_attr_node__should_compile_node_correctly() {
        run_compile(vec![
            (
                "foo[0]",
                ga(nm("foo"), c(0), generate_args(), GetAttrType::Array),
            ),
            (
                r#"foo["b"]"#,
                ga(nm("foo"), c("b"), generate_args(), GetAttrType::Array),
            ),
            (
                "foo.foo",
                ga(nm("foo"), c("foo"), generate_args(), GetAttrType::Property),
            ),
            (
                r#"foo.fooMethod({"b": "a", 0: "b"})"#,
                ga(
                    nm("foo"),
                    c("fooMethod"),
                    generate_args(),
                    GetAttrType::Method,
                ),
            ),
            (
                "foo[index]",
                ga(nm("foo"), nm("index"), generate_args(), GetAttrType::Array),
            ),
            (
                "foo?.[0]",
                Node::get_attr(nm("foo"), c(0), vec![], GetAttrType::Array, true),
            ),
        ]);
    }

    #[test]
    fn get_attr_node__should_dump_node_correctly() {
        run_dump(vec![
            (
                "foo[0]",
                ga(nm("foo"), c(0), generate_args(), GetAttrType::Array),
            ),
            (
                r#"foo["b"]"#,
                ga(nm("foo"), c("b"), generate_args(), GetAttrType::Array),
            ),
            (
                "foo.foo",
                ga(nm("foo"), nm("foo"), generate_args(), GetAttrType::Property),
            ),
            (
                r#"foo.fooMethod({"0": "b", "b": "a"})"#,
                ga(
                    nm("foo"),
                    nm("fooMethod"),
                    generate_args(),
                    GetAttrType::Method,
                ),
            ),
            (
                "foo[index]",
                ga(nm("foo"), nm("index"), generate_args(), GetAttrType::Array),
            ),
            (
                "foo?.foo()",
                ga(
                    nm("foo"),
                    const_flags("foo", true, true),
                    vec![],
                    GetAttrType::Method,
                ),
            ),
            (
                "foo?.[0]",
                Node::get_attr(nm("foo"), c(0), vec![], GetAttrType::Array, true),
            ),
        ]);
    }

    #[test]
    #[ignore = "TS-only: GetAttrNode type 999 (Rust GetAttrType is a closed enum) and toArray()"]
    fn get_attr_node__should_return_empty_array_for_to_array_with_unknown_type() {
        unreachable!("no unknown GetAttrType in Rust");
    }

    fn short_circuited_chain() -> Node {
        ga(
            nm("a"),
            const_flags("b", true, true),
            vec![],
            GetAttrType::Property,
        )
    }

    #[test]
    fn get_attr_node__should_return_null_for_property_call_after_a_short_circuited_link() {
        let node = ga(
            short_circuited_chain(),
            c("foo"),
            vec![],
            GetAttrType::Property,
        );
        assert_eq!(
            eval(&node, &vals(vec![("a", Value::Null)])).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn get_attr_node__should_return_null_for_method_call_after_a_short_circuited_link() {
        let node = ga(
            short_circuited_chain(),
            c("fooMethod"),
            vec![],
            GetAttrType::Method,
        );
        assert_eq!(
            eval(&node, &vals(vec![("a", Value::Null)])).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn get_attr_node__should_return_null_for_array_call_after_a_short_circuited_link() {
        let node = ga(
            short_circuited_chain(),
            c("foo"),
            vec![],
            GetAttrType::Array,
        );
        assert_eq!(
            eval(&node, &vals(vec![("a", Value::Null)])).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn get_attr_node__should_not_remember_a_short_circuit_from_an_earlier_evaluation() {
        let node = ga(
            short_circuited_chain(),
            const_flags("c", true, false),
            vec![],
            GetAttrType::Property,
        );
        assert_eq!(
            eval(&node, &vals(vec![("a", Value::Null)])).unwrap(),
            Value::Null
        );
        expect_err_contains(
            eval(
                &node,
                &vals(vec![("a", stdclass(vec![("b", Value::Null)]))]),
            ),
            r#"Unable to get property "c" of non-object "a?.b"."#,
        );
        let deep = stdclass(vec![("b", stdclass(vec![("c", s("x"))]))]);
        assert_eq!(eval(&node, &vals(vec![("a", deep)])).unwrap(), s("x"));
    }

    #[test]
    #[ignore = "TS-only: node.attributes.is_short_circuited internal flag"]
    fn get_attr_node__should_not_remember_a_short_circuit_from_an_earlier_evaluation__is_short_circuited(
    ) {
        unreachable!("no is_short_circuited attribute in Rust");
    }

    #[test]
    fn get_attr_node__should_throw_for_property_call_on_null_without_a_null_safe_link() {
        let node = ga(
            nm("a"),
            const_flags("b", true, false),
            vec![],
            GetAttrType::Property,
        );
        expect_err_contains(
            eval(&node, &vals(vec![("a", Value::Null)])),
            r#"Unable to get property "b" of non-object "a"."#,
        );
    }

    #[test]
    fn get_attr_node__should_throw_for_method_call_on_null_without_a_null_safe_link() {
        let node = ga(
            nm("a"),
            const_flags("b", true, false),
            vec![],
            GetAttrType::Method,
        );
        expect_err_contains(
            eval(&node, &vals(vec![("a", Value::Null)])),
            r#"Unable to call method "b" of non-object "a"."#,
        );
    }

    #[test]
    fn get_attr_node__should_return_null_for_property_call_with_null_and_null_safe() {
        let node = ga(
            c(Value::Null),
            const_flags("foo", true, true),
            vec![],
            GetAttrType::Property,
        );
        assert_eq!(eval(&node, &no_values()).unwrap(), Value::Null);
    }

    #[test]
    fn get_attr_node__should_return_null_for_property_call_with_null_and_is_null_coalesce() {
        let node = with_null_coalesce(ga(c(Value::Null), c("foo"), vec![], GetAttrType::Property));
        assert_eq!(eval(&node, &no_values()).unwrap(), Value::Null);
    }

    #[test]
    fn get_attr_node__should_throw_for_property_call_with_non_object() {
        let node = ga(c(42), c("foo"), vec![], GetAttrType::Property);
        expect_err_contains(eval(&node, &no_values()), "Unable to get property");
    }

    #[test]
    fn get_attr_node__should_return_null_for_method_call_with_null_and_null_safe() {
        let node = ga(
            c(Value::Null),
            const_flags("fooMethod", true, true),
            vec![],
            GetAttrType::Method,
        );
        assert_eq!(eval(&node, &no_values()).unwrap(), Value::Null);
    }

    #[test]
    fn get_attr_node__should_throw_for_method_call_with_non_object() {
        let node = ga(c(42), c("fooMethod"), vec![], GetAttrType::Method);
        expect_err_contains(eval(&node, &no_values()), "Unable to call method");
    }

    #[test]
    fn get_attr_node__should_throw_for_method_call_with_non_function_property() {
        let o = stdclass(vec![("fooMethod", i(123))]);
        let node = ga(c(o), c("fooMethod"), vec![], GetAttrType::Method);
        expect_err_contains(eval(&node, &no_values()), "Unable to call method");
    }

    #[test]
    fn get_attr_node__should_throw_for_array_call_on_null_without_a_null_safe_link() {
        let node = ga(nm("a"), c(0), vec![], GetAttrType::Array);
        expect_err_contains(
            eval(&node, &vals(vec![("a", Value::Null)])),
            r#"Unable to get an item of non-array "a"."#,
        );
    }

    #[test]
    fn get_attr_node__should_throw_for_array_call_with_non_array() {
        let node = ga(c(42), c("foo"), vec![], GetAttrType::Array);
        expect_err_contains(
            eval(&node, &no_values()),
            "Unable to get an item of non-array",
        );
    }

    #[test]
    fn get_attr_node__should_throw_for_null_safe_array_call_on_non_array_non_null_value() {
        let node = Node::get_attr(nm("foo"), c(0), vec![], GetAttrType::Array, true);
        expect_err_contains(
            eval(&node, &vals(vec![("foo", i(42))])),
            r#"Unable to get an item of non-array "foo"."#,
        );
    }

    fn property_length_case(value: Value, expected: Value) {
        let node = with_null_coalesce(ga(c(value), c("length"), vec![], GetAttrType::Property));
        assert_eq!(eval(&node, &no_values()).unwrap(), expected);
    }

    #[test]
    fn get_attr_node__should_not_throw_for_property_call_on_a_number_with_is_null_coalesce() {
        property_length_case(i(42), Value::Null);
    }

    #[test]
    fn get_attr_node__should_not_throw_for_property_call_on_a_string_with_is_null_coalesce() {
        property_length_case(s("abc"), i(3));
    }

    #[test]
    fn get_attr_node__should_not_throw_for_property_call_on_a_boolean_with_is_null_coalesce() {
        property_length_case(Value::Bool(true), Value::Null);
    }

    // `undefined` is `null` here: the evaluation result is the same.
    #[test]
    fn get_attr_node__should_not_throw_for_property_call_on_undefined_with_is_null_coalesce() {
        property_length_case(Value::Null, Value::Null);
    }

    fn array_zero_case(value: Value, expected: Value) {
        let node = with_null_coalesce(ga(c(value), c(0), vec![], GetAttrType::Array));
        assert_eq!(eval(&node, &no_values()).unwrap(), expected);
    }

    #[test]
    fn get_attr_node__should_not_throw_for_array_call_on_a_number_with_is_null_coalesce() {
        array_zero_case(i(42), Value::Null);
    }

    #[test]
    fn get_attr_node__should_not_throw_for_array_call_on_a_string_with_is_null_coalesce() {
        array_zero_case(s("abc"), s("a"));
    }

    // `undefined` is `null` here: the evaluation result is the same.
    #[test]
    fn get_attr_node__should_not_throw_for_array_call_on_undefined_with_is_null_coalesce() {
        array_zero_case(Value::Null, Value::Null);
    }

    #[test]
    fn get_attr_node__should_return_null_for_array_call_with_is_null_coalesce_and_missing_key() {
        let arr = h(vec![(k("a"), i(1))]);
        let node = with_null_coalesce(ga(c(arr), c("missing"), vec![], GetAttrType::Array));
        assert_eq!(eval(&node, &no_values()).unwrap(), Value::Null);
    }

    #[test]
    fn get_attr_node__should_return_null_when_nested_get_attr_node_is_short_circuited() {
        let inner = ga(
            c(Value::Null),
            const_flags("23", false, true), // null-safe property access
            vec![],
            GetAttrType::Property,
        );
        let node = ga(inner, c("foo"), vec![], GetAttrType::Property);
        assert_eq!(eval(&node, &no_values()).unwrap(), Value::Null);
    }

    #[test]
    fn get_attr_node__should_handle_default_case_in_to_array_method() {
        let node = ga(
            nm("foo"),
            const_flags("foo", false, true),
            vec![],
            GetAttrType::Method,
        );
        let source = compile(&node).unwrap();
        assert!(source.contains("foo?.foo()"), "got {source:?}");
    }

    #[test]
    #[ignore = "TS-only: toArray() object-literal structure of the nodes (attributes/nodes/index/keyIndex)"]
    fn get_attr_node__should_handle_default_case_in_to_array_method__to_array() {
        unreachable!("no toArray() in Rust");
    }

    #[test]
    #[ignore = "TS-only: toArray() object-literal structure of the nodes (attributes/nodes/isIdentifier/isNullSafe)"]
    fn get_attr_node__should_handle_default_case_in_to_array_method_2() {
        let node = ga(
            nm("foo"),
            const_flags("bar", false, true),
            vec![],
            GetAttrType::Property,
        );
        assert_eq!(node.dump(), "foo?.bar");
    }

    #[test]
    fn get_attr_node__should_compile_with_null_safe_attribute() {
        let node = ga(
            nm("foo"),
            const_flags("bar", false, true),
            vec![],
            GetAttrType::Property,
        );
        let source = compile(&node).unwrap();
        assert!(source.contains("foo?.bar"), "got {source:?}");
    }
}

// ----------------------------------------------------------------- name-node

mod name_node {
    use super::*;

    #[test]
    fn name_node__should_evaluate_correctly() {
        let mut r = Report::default();
        r.evaluate(
            0,
            &s("bar"),
            &nm("foo"),
            &no_functions(),
            &vals(vec![("foo", s("bar"))]),
        );
        r.finish();
    }

    #[test]
    fn name_node__should_compile_correctly() {
        run_compile(vec![("foo", nm("foo"))]);
    }

    #[test]
    fn name_node__should_dump_correctly() {
        run_dump(vec![("foo", nm("foo"))]);
    }
}

// ------------------------------------------------------- null-coalesce-node

mod null_coalesce_node {
    use super::*;

    fn nc(a: Node, b: Node) -> Node {
        Node::null_coalesce(a, b)
    }

    // `new ConstantNode(undefined)` evaluates exactly like a null constant.
    fn get_evaluate_data() -> Vec<(Value, Node)> {
        vec![
            (s("default"), nc(c(Value::Null), c("default"))),
            (s("bar"), nc(c("bar"), c("default"))),
            (s("default"), nc(c(Value::Null), c("default"))),
            (Value::Null, nc(c(Value::Null), c(Value::Null))),
        ]
    }

    fn get_node_for_attr() -> Node {
        let node = nm("foo");
        let attribute = c("bar");
        let arguments: Vec<Node> = vec![];
        nc(
            Node::get_attr(node, attribute, arguments, GetAttrType::Property, false),
            c("default"),
        )
    }

    #[test]
    fn null_coalesce_node__should_evaluate_correctly() {
        run_evaluate(get_evaluate_data());
    }

    #[test]
    fn null_coalesce_node__should_compile_correctly() {
        run_compile(vec![(
            r#"(("bar") ?? ("default"))"#,
            nc(c("bar"), c("default")),
        )]);
    }

    #[test]
    #[ignore = "TS-only: ConstantNode(undefined) differs from ConstantNode(null) (compiles to \"\")"]
    fn null_coalesce_node__should_compile_correctly__undefined_row() {
        run_compile(vec![(
            r#"(("") ?? ("default"))"#,
            nc(c(Value::Null), c("default")),
        )]);
    }

    #[test]
    fn null_coalesce_node__should_dump_correctly() {
        run_dump(vec![(
            r#"("bar") ?? ("default")"#,
            nc(c("bar"), c("default")),
        )]);
    }

    #[test]
    #[ignore = "TS-only: ConstantNode(undefined) differs from ConstantNode(null) (dumps as empty)"]
    fn null_coalesce_node__should_dump_correctly__undefined_row() {
        run_dump(vec![(
            r#"() ?? ("default")"#,
            nc(c(Value::Null), c("default")),
        )]);
    }

    #[test]
    fn null_coalesce_node__should_handle_get_attr_node_in_null_coalescing() {
        let node = get_node_for_attr();
        assert_eq!(compile(&node).unwrap(), r#"((foo?.bar) ?? ("default"))"#);
        let foo = DynObject::new("stdClass")
            .property("bar", Value::Null)
            .into_value();
        assert_eq!(
            eval(&node, &vals(vec![("foo", foo)])).unwrap(),
            s("default")
        );
    }

    #[test]
    fn null_coalesce_node__should_add_null_coalesce_attribute_to_get_attr_node() {
        let node = get_node_for_attr();
        let foo = DynObject::new("stdClass")
            .property("bar", Value::Null)
            .into_value();
        let _ = eval(&node, &vals(vec![("foo", foo)]));
        let Node::NullCoalesce { expr1, .. } = &node else {
            panic!("a NullCoalesce node");
        };
        let Node::GetAttr(get_attr) = &**expr1 else {
            panic!("a GetAttr node as expr1");
        };
        assert!(get_attr.is_null_coalesce);
    }
}

// ---------------------------------------------- null-coalesced-name-node

mod null_coalesced_name_node {
    use super::*;

    fn node() -> Node {
        Node::NullCoalescedName("foo".to_owned())
    }

    #[test]
    fn null_coalesced_name_node__should_evaluate_correctly() {
        // `{ foo: undefined }` is a variable that is not set
        let rows: Vec<(Value, Node, Values)> = vec![
            (Value::Null, node(), no_values()),
            (Value::Null, node(), vals(vec![("foo", Value::Null)])),
            (Value::Null, node(), vals(vec![("foo", s("bar"))])),
        ];
        let mut r = Report::default();
        for (n, (expected, node, values)) in rows.iter().enumerate() {
            r.evaluate(n, expected, node, &no_functions(), values);
        }
        r.finish();
    }

    #[test]
    fn null_coalesced_name_node__should_compile_correctly() {
        run_compile(vec![("foo ?? null", node())]);
    }

    #[test]
    fn null_coalesced_name_node__should_dump_correctly() {
        run_dump(vec![("foo ?? null", node())]);
    }
}

// ---------------------------------------------------------------- unary-node

mod unary_node {
    use super::*;

    fn un(op: &str, n: Node) -> Node {
        Node::unary(op, n)
    }

    fn get_evaluate_data() -> Vec<(Value, Node)> {
        vec![
            (i(-1), un("-", c(1))),
            (i(3), un("+", c(3))),
            (i(5), un("+", c("5"))),
            (i(1), un("+", c(true))),
            (Value::Bool(false), un("!", c(true))),
            (Value::Bool(false), un("not", c(true))),
            (i(-6), un("~", c(5))),
        ]
    }

    #[test]
    fn unary_node__should_evaluate_correctly() {
        run_evaluate(get_evaluate_data());
    }

    #[test]
    fn unary_node__should_return_the_operand_of_an_unknown_operator_unchanged() {
        assert_eq!(eval(&un("?", c(1)), &no_values()).unwrap(), i(1));
    }

    #[test]
    fn unary_node__should_compile_correctly() {
        run_compile(vec![
            ("(-1)", un("-", c(1))),
            ("(+3)", un("+", c(3))),
            ("(!true)", un("!", c(true))),
            ("(!true)", un("not", c(true))),
            ("(~5)", un("~", c(5))),
        ]);
    }

    #[test]
    fn unary_node__should_dump_correctly() {
        run_dump(vec![
            ("(- 1)", un("-", c(1))),
            ("(+ 3)", un("+", c(3))),
            ("(! true)", un("!", c(true))),
            ("(not true)", un("not", c(true))),
            ("(~ 5)", un("~", c(5))),
        ]);
    }
}
