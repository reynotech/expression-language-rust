#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]
#![allow(non_snake_case)]
//! Literal port of the TypeScript package's `expression-language.test.ts`
//! (the TS tests are the SOURCE OF TRUTH: expectations are never adapted to
//! PHP or to the current Rust behaviour, a failing test stays failing).
//!
//! Naming: the describe/test path is encoded in the Rust test name, e.g.
//! `expression_language__count_function__should_not_count_a_container_again...`.
//!
//! Skipped on purpose (ported by another agent): `enum()` / `constant()` tests.
//!
//! Number convention: integral JS numbers -> `Value::Int`; `'1.0'` (decimal
//! point in the input) -> `Value::Float`.
//!
//! Tests that cannot be expressed in Rust (JS-only APIs) are `#[ignore = "TS-only: ..."]`
//! and keep as much of the original intent as possible.

use expression_language::*;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------- helpers

fn vals(pairs: Vec<(&str, Value)>) -> Values {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn no_vals() -> Values {
    Values::new()
}

fn names(list: &[&str]) -> Vec<Name> {
    list.iter().map(|n| Name::new(*n)).collect()
}

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

fn i(v: i64) -> Value {
    Value::Int(v)
}

/// A JS plain object: properties readable with `.prop` and `["prop"]`, and
/// callable methods.
struct JsObj {
    props: Vec<(String, Value)>,
    methods: HashMap<String, Arc<dyn Fn(&[Value]) -> Result<Value> + Send + Sync>>,
}

impl fmt::Debug for JsObj {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JsObj")
            .field("props", &self.props)
            .finish_non_exhaustive()
    }
}

impl Object for JsObj {
    fn class_name(&self) -> String {
        "object".to_owned()
    }
    fn get_property(&self, name: &str) -> Option<Value> {
        self.props
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    }
    fn call_method(&self, name: &str, args: &[Value]) -> Option<Result<Value>> {
        self.methods.get(name).map(|m| m(args))
    }
    fn is_array_access(&self) -> bool {
        true
    }
    fn offset_get(&self, key: &Value) -> Result<Value> {
        Ok(match key {
            Value::String(k) => self.get_property(k).unwrap_or(Value::Null),
            _ => Value::Null,
        })
    }
}

fn js(props: Vec<(&str, Value)>) -> Value {
    js_with(props, vec![])
}

#[allow(clippy::type_complexity)]
fn js_with(
    props: Vec<(&str, Value)>,
    methods: Vec<(&str, Box<dyn Fn(&[Value]) -> Result<Value> + Send + Sync>)>,
) -> Value {
    Value::object(JsObj {
        props: props.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        methods: methods
            .into_iter()
            .map(|(k, f)| (k.to_owned(), Arc::from(f)))
            .collect(),
    })
}

fn ev(el: &ExpressionLanguage, expr: &str, v: Values) -> Result<Value> {
    el.evaluate(expr, &v)
}

fn check_eval(expr: &str, v: Values, expected: Value) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    match el.evaluate(expr, &v) {
        Ok(actual) => assert_eq!(actual, expected, "expression: {expr}"),
        Err(e) => panic!("expression: {expr}: expected {expected:?}, got error: {e}"),
    }
}

/// `expect(() => ...).toThrow(message)`: substring match on the message.
fn assert_throws<T: fmt::Debug>(r: Result<T>, message: &str) {
    match r {
        Ok(v) => panic!("expected an error containing {message:?}, got Ok({v:?})"),
        Err(e) => assert!(
            e.message().contains(message),
            "expected error containing {message:?}, got {:?}: {}",
            e.kind(),
            e.message()
        ),
    }
}

/// `expect(() => ...).toThrow(ErrorClass)` + `.toThrow(message)`.
fn assert_throws_kind<T: fmt::Debug>(r: Result<T>, kind: &str, message: &str) {
    match r {
        Ok(v) => panic!("expected {kind} containing {message:?}, got Ok({v:?})"),
        Err(e) => {
            assert_eq!(e.kind(), kind, "error class (message: {})", e.message());
            assert!(
                e.message().contains(message),
                "expected error containing {message:?}, got: {}",
                e.message()
            );
        }
    }
}

fn same_parse(a: &ParsedExpression, b: &ParsedExpression) -> bool {
    std::ptr::eq(a.nodes(), b.nodes())
}

struct FnProvider(Vec<ExpressionFunction>);

impl ExpressionFunctionProvider for FnProvider {
    fn functions(&self) -> Vec<ExpressionFunction> {
        self.0.clone()
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

// ------------------------------------------------------- getEvaluateData

fn get_evaluate_data() -> Vec<(&'static str, Values, Value)> {
    vec![
        // NOTE: JS `1.0` is the number 1; in Rust the literal `1.0` is a float.
        ("1.0", no_vals(), Value::Float(1.0)),
        ("1 + 1", no_vals(), i(2)),
        ("2 ** 3", no_vals(), i(8)),
        ("a > 0", vals(vec![("a", i(1))]), Value::Bool(true)),
        ("a >= 0", vals(vec![("a", i(1))]), Value::Bool(true)),
        ("a <= 0", vals(vec![("a", i(1))]), Value::Bool(false)),
        ("a != 0", vals(vec![("a", i(1))]), Value::Bool(true)),
        ("a == 1", vals(vec![("a", i(1))]), Value::Bool(true)),
        ("a === 1", vals(vec![("a", i(1))]), Value::Bool(true)),
        ("a !== 1", vals(vec![("a", i(1))]), Value::Bool(false)),
        (
            "foo.getFirst() + bar.getSecond()",
            vals(vec![
                (
                    "foo",
                    js_with(vec![], vec![("getFirst", Box::new(|_| Ok(i(7))))]),
                ),
                (
                    "bar",
                    js_with(vec![], vec![("getSecond", Box::new(|_| Ok(i(100))))]),
                ),
            ]),
            i(107),
        ),
        (
            "(foo.getFirst() + bar.getSecond()) / foo.second",
            vals(vec![
                (
                    "foo",
                    js_with(
                        vec![("second", i(4))],
                        vec![("getFirst", Box::new(|_| Ok(i(7))))],
                    ),
                ),
                (
                    "bar",
                    js_with(vec![], vec![("getSecond", Box::new(|_| Ok(i(9))))]),
                ),
            ]),
            i(4),
        ),
        (
            "foo.getFirst() + bar.getSecond() / foo.second",
            vals(vec![
                (
                    "foo",
                    js_with(
                        vec![("second", i(4))],
                        vec![("getFirst", Box::new(|_| Ok(i(7))))],
                    ),
                ),
                (
                    "bar",
                    js_with(vec![], vec![("getSecond", Box::new(|_| Ok(i(8))))]),
                ),
            ]),
            i(9),
        ),
        (
            "(foo.getFirst() + bar.getSecond() / foo.second) + bar.first[3]",
            vals(vec![
                (
                    "foo",
                    js_with(
                        vec![("second", i(4))],
                        vec![("getFirst", Box::new(|_| Ok(i(7))))],
                    ),
                ),
                (
                    "bar",
                    js_with(
                        vec![("first", Value::list([i(1), i(2), i(3), i(4), i(5)]))],
                        vec![("getSecond", Box::new(|_| Ok(i(8))))],
                    ),
                ),
            ]),
            i(13),
        ),
        (
            "b.myMethod(a[1])",
            vals(vec![
                ("a", Value::list([s("one"), s("two"), s("three")])),
                (
                    "b",
                    js_with(
                        vec![("myProperty", s("foo"))],
                        vec![(
                            "myMethod",
                            Box::new(|args| {
                                Ok(s(&format!("bar {}", args[0].as_str().unwrap_or(""))))
                            }),
                        )],
                    ),
                ),
            ]),
            s("bar two"),
        ),
        (
            r#"a[2] === "three" and b.myMethod(a[1]) === "bar two" and (b.myProperty == "foo" or b["myProperty"] == "foo") and b["property with spaces and &*()*%$##@% characters"] == "fun""#,
            vals(vec![
                ("a", Value::list([s("one"), s("two"), s("three")])),
                (
                    "b",
                    js_with(
                        vec![
                            ("myProperty", s("foo")),
                            ("property with spaces and &*()*%$##@% characters", s("fun")),
                        ],
                        vec![(
                            "myMethod",
                            Box::new(|args| {
                                Ok(s(&format!("bar {}", args[0].as_str().unwrap_or(""))))
                            }),
                        )],
                    ),
                ),
            ]),
            Value::Bool(true),
        ),
        (
            "a and !b",
            vals(vec![("a", Value::Bool(true)), ("b", Value::Bool(false))]),
            Value::Bool(true),
        ),
        (
            "a in b",
            vals(vec![
                ("a", s("Dogs")),
                ("b", Value::list([s("Cats"), s("Dogs")])),
            ]),
            Value::Bool(true),
        ),
        (
            r#"a in outputs["typesOfAnimalsAllowed"]"#,
            vals(vec![
                ("a", s("Dogs")),
                (
                    "outputs",
                    Value::hash(vec![(
                        "typesOfAnimalsAllowed",
                        Value::list([s("Dogs"), s("Other")]),
                    )]),
                ),
            ]),
            Value::Bool(true),
        ),
        (
            r#""Other" in inputs["typesOfAnimalsAllowed"]"#,
            vals(vec![(
                "inputs",
                Value::hash(vec![(
                    "typesOfAnimalsAllowed",
                    Value::list([s("Dogs"), s("Other")]),
                )]),
            )]),
            Value::Bool(true),
        ),
        (
            "a not in b",
            vals(vec![
                ("a", s("Dogs")),
                ("b", Value::list([s("Cats"), s("Bags")])),
            ]),
            Value::Bool(true),
        ),
    ]
}

// ------------------------------------------------------------------ tests

#[test]
fn expression_language__should_evaluate_short_circuit_expressions_correctly() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let object = || {
        js_with(
            vec![],
            vec![(
                "foo",
                Box::new(|_| {
                    Err(Error::Runtime(
                        "This method should not be called due to short circuiting.".into(),
                    ))
                }),
            )],
        )
    };
    let cases = [
        ("false && object.foo()", false),
        ("false and object.foo()", false),
        ("true || object.foo()", true),
        ("true or object.foo()", true),
    ];
    for (expression, expected) in cases {
        let result = ev(&el, expression, vals(vec![("object", object())])).unwrap();
        assert_eq!(result, Value::Bool(expected), "{expression}");
    }
}

#[test]
#[ignore = "TS-only: evaluates the compiled JS with `new Function(...)`"]
fn expression_language__should_compile_short_circuit_expressions_correctly() {
    // Intent: the compiled code gives the same short-circuit result. Rust can only
    // check that compilation succeeds (the output is PHP, not JS).
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    for expression in [
        "false && foo",
        "false and foo",
        "true || foo",
        "true or foo",
    ] {
        let compiled = el.compile(expression, &[Name::aliased("foo", "foo")]);
        assert!(compiled.is_ok(), "{expression}: {compiled:?}");
    }
}

#[test]
fn expression_language__should_cache_for_overridden_variable_names() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "a + b";
    ev(&el, expression, vals(vec![("a", i(1)), ("b", i(1))])).unwrap();
    let result = el
        .compile(expression, &[Name::new("a"), Name::aliased("B", "b")])
        .unwrap();
    assert_eq!(result, "(a + B)");
}

#[test]
fn expression_language__should_use_cache_when_parsing_the_same_expression_multiple_times() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "min(a, b)";
    let n = names(&["a", "b"]);
    let first = el.parse(expression, &n, 0).unwrap();
    assert_eq!(el.cache().len(), 1);
    let second = el.parse(expression, &n, 0).unwrap();
    assert!(same_parse(&first, &second));
    assert_eq!(el.cache().len(), 1);
}

#[test]
fn expression_language__should_not_use_cache_for_different_expressions() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let n = names(&["a", "b"]);
    let first = el.parse("min(a, b)", &n, 0).unwrap();
    let second = el.parse("max(a, b)", &n, 0).unwrap();
    assert!(!same_parse(&first, &second));
    assert_eq!(el.cache().len(), 2);
}

#[test]
fn expression_language__should_not_reuse_cached_parses_with_different_parser_flags() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "unknown + 1";

    assert!(el.parse(expression, &[], IGNORE_UNKNOWN_VARIABLES).is_ok());
    assert_throws(
        el.parse(expression, &[], 0),
        "Variable \"unknown\" is not valid",
    );
    assert_eq!(el.cache().len(), 1);
}

#[test]
fn expression_language__should_handle_strict_equality_expressions() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let result = el.compile("123 === a", &names(&["a"])).unwrap();
    assert_eq!(result, "(123 === a)");
}

#[test]
fn expression_language__should_throw_an_error_for_bad_callable_methods() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_throws(
        ev(&el, "foo.myfunction()", vals(vec![("foo", js(vec![]))])),
        "Unable to call method \"myfunction\" of object \"object\".",
    );
}

#[test]
fn expression_language__should_evaluate_null_safe_array_access() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        ev(&el, "foo?.[0]", vals(vec![("foo", Value::Null)])).unwrap(),
        Value::Null
    );
    assert_eq!(
        ev(
            &el,
            "foo?.[0]",
            vals(vec![("foo", Value::list([s("bar")]))])
        )
        .unwrap(),
        s("bar")
    );
    assert_eq!(
        ev(&el, "foo?.[0].bar", vals(vec![("foo", Value::Null)])).unwrap(),
        Value::Null
    );
}

#[test]
fn expression_language__should_compile_null_safe_array_access() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let result = el.compile("foo?.[0]", &names(&["foo"])).unwrap();
    assert_eq!(result, "foo?.[0]");
}

#[test]
fn expression_language__should_evaluate_valid_expressions() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let mut fails = Vec::new();
    for (expression, values, expected) in get_evaluate_data() {
        match el.evaluate(expression, &values) {
            Ok(actual) if actual == expected => {}
            Ok(actual) => fails.push(format!(
                "[{expression}] expected {expected:?}, got {actual:?}"
            )),
            Err(e) => fails.push(format!(
                "[{expression}] expected {expected:?}, got error: {e}"
            )),
        }
    }
    assert!(fails.is_empty(), "\n{}", fails.join("\n"));
}

#[test]
fn expression_language__should_evaluate_isset_correctly() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    // `isset` is a TS-only built-in; it does not exist in the Rust crate.
    assert_eq!(ev(&el, "isset()", no_vals()).unwrap(), Value::Bool(false));
    assert_eq!(
        ev(&el, "isset(val)", vals(vec![("val", s("hello"))])).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        ev(&el, "isset(val)", vals(vec![("val", i(0))])).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        ev(&el, "isset(val)", vals(vec![("val", Value::Bool(false))])).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        ev(&el, "isset(val)", vals(vec![("val", Value::Null)])).unwrap(),
        Value::Bool(false)
    );
    // `{ val: undefined }`: Rust has no undefined, Null is the closest value.
    assert_eq!(
        ev(&el, "isset(val)", vals(vec![("val", Value::Null)])).unwrap(),
        Value::Bool(false)
    );
}

#[test]
fn expression_language__should_evaluate_now_as_the_current_timestamp() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let before = now_ms();
    let result = ev(&el, "now()", no_vals());
    let after = now_ms();
    match result {
        Ok(Value::Int(n)) => assert!(before <= n && n <= after, "{n} not in [{before}, {after}]"),
        other => panic!("expected an Int timestamp between {before} and {after}, got {other:?}"),
    }
}

#[test]
fn expression_language__should_preserve_regular_expression_escapes_in_string_literals() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        ev(&el, r"'2026-07' matches '/^\d{4}-\d{2}$/'", no_vals()).unwrap(),
        Value::Bool(true)
    );
}

#[test]
fn expression_language__should_concatenate_values_as_strings_with_tilde() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(ev(&el, r#""foo" ~ "bar""#, no_vals()).unwrap(), s("foobar"));
    assert_eq!(ev(&el, "1 ~ 2", no_vals()).unwrap(), s("12"));
    assert_eq!(
        ev(
            &el,
            r#""v=" ~ value"#,
            vals(vec![("value", Value::Bool(true))])
        )
        .unwrap(),
        s("v=true")
    );
    assert_eq!(
        ev(
            &el,
            r#""v=" ~ value"#,
            vals(vec![("value", Value::Bool(false))])
        )
        .unwrap(),
        s("v=false")
    );
    assert_eq!(
        ev(&el, r#""v=" ~ value"#, vals(vec![("value", Value::Null)])).unwrap(),
        s("v=null")
    );
}

#[test]
fn expression_language__should_compile_isset_correctly() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(el.compile("isset()", &[]).unwrap(), "false");
    assert_eq!(
        el.compile("isset(val)", &names(&["val"])).unwrap(),
        "(val != null)"
    );
}

#[test]
fn expression_language__should_evaluate_isset_with_multiple_arguments() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        ev(&el, "isset(a, b)", vals(vec![("a", i(1)), ("b", i(2))])).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        ev(
            &el,
            "isset(a, b)",
            vals(vec![("a", i(1)), ("b", Value::Null)])
        )
        .unwrap(),
        Value::Bool(false)
    );
}

#[test]
fn expression_language__should_compile_isset_with_multiple_arguments() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        el.compile("isset(a, b)", &names(&["a", "b"])).unwrap(),
        "(a != null) && (b != null)"
    );
}

#[test]
fn expression_language__should_initialize_with_providers_and_register_their_functions() {
    // `ExpressionFunction.fromJs('CUSTOM_FN', fn, 'my_custom_fn')` -> a function named `my_custom_fn`.
    let provider = FnProvider(vec![ExpressionFunction::simple("my_custom_fn", |args| {
        Ok(args[0].clone())
    })]);
    let contained = {
        let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
        el.register_provider(&provider).unwrap();
        el
    };
    assert!(contained.functions().contains_key("my_custom_fn"));
}

#[test]
fn expression_language__should_ignore_unknown_variables_when_ignore_unknown_variables_flag_is_used()
{
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert!(el
        .lint("unknown_var + 1", &[], IGNORE_UNKNOWN_VARIABLES)
        .is_ok());
}

#[test]
fn expression_language__should_throw_error_when_registering_after_parser_is_created() {
    let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
    el.parse("1+1", &names(&["a"]), 0).unwrap();
    assert_throws(
        el.register(
            "foo",
            |args: &[String]| args[0].clone(),
            |_values: &Values, args: &[Value]| Ok(args[0].clone()),
        ),
        "Registering functions after calling evaluate(), compile() or parse() is not supported.",
    );
}

#[test]
#[ignore = "TS-only: getLexer()/getParser()/getCompiler() are private accessors checked with toBeInstanceOf"]
fn expression_language__should_get_lexer_parser_compiler() {
    // Intent: the lexer, parser and compiler can be obtained / built.
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let _lexer: Lexer = Lexer::with_dialect(Dialect::Js);
    let _parser: Parser = Parser::from_functions(el.functions(), deprecation::default_handler())
        .with_dialect(Dialect::Js);
    let _compiler: Compiler = Compiler::new(el.functions());
}

#[test]
fn expression_language__should_register_default_functions() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    for name in ["min", "max", "now"] {
        assert!(
            el.functions().contains_key(name),
            "default function {name:?} is not registered (keys: {:?})",
            el.functions().keys().collect::<Vec<_>>()
        );
    }
}

#[test]
fn expression_language__should_return_parsed_expression_instance_directly_from_parse() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let parsed = el.parse("1+1", &[], 0).unwrap();
    let again = el.parse(&parsed, &[], 0).unwrap();
    assert!(same_parse(&parsed, &again));
}

#[test]
fn expression_language__should_return_early_from_lint_if_expression_is_parsed_expression() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let parsed = el.parse("1+1", &[], 0).unwrap();
    assert!(el.lint(&parsed, &names(&["a"]), 0).is_ok());
}

#[test]
fn expression_language__should_use_cache_when_parsing_with_same_names_in_different_order() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "a + b + c";

    let first = el.parse(expression, &names(&["c", "a", "b"]), 0).unwrap();
    assert_eq!(el.cache().len(), 1);

    let second = el.parse(expression, &names(&["a", "b", "c"]), 0).unwrap();
    assert!(same_parse(&first, &second));
    assert_eq!(el.cache().len(), 1);

    let third = el.parse(expression, &names(&["b", "c", "a"]), 0).unwrap();
    assert!(same_parse(&first, &third));
    assert_eq!(el.cache().len(), 1);
}

#[test]
fn expression_language__should_use_cache_when_parsing_with_mixed_types_in_different_order() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "a + b + c";

    let first = el.parse(expression, &names(&["c", "a", "b"]), 0).unwrap();
    assert_eq!(el.cache().len(), 1);

    let second = el.parse(expression, &names(&["a", "b", "c"]), 0).unwrap();
    assert!(same_parse(&first, &second));
    assert_eq!(el.cache().len(), 1);

    let third = el.parse(expression, &names(&["b", "c", "a"]), 0).unwrap();
    assert!(same_parse(&first, &third));
    assert_eq!(el.cache().len(), 1);
}

#[test]
fn expression_language__should_sort_string_names_correctly_using_locale_compare_in_parse_method() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "10 + 2 + 1";
    let parsed = el.parse(expression, &names(&["10", "2", "1"]), 0).unwrap();
    assert_eq!(parsed.to_string(), expression);
    assert_eq!(el.cache().len(), 1);

    let parsed2 = el.parse(expression, &names(&["1", "10", "2"]), 0).unwrap();
    assert!(same_parse(&parsed, &parsed2));
    assert_eq!(el.cache().len(), 1);
}

#[test]
fn expression_language__should_handle_mixed_string_sorting_correctly_with_locale_compare() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "1 + 2 + 3";
    let parsed1 = el
        .parse(expression, &names(&["z", "10", "a", "2"]), 0)
        .unwrap();
    let parsed2 = el
        .parse(expression, &names(&["2", "a", "10", "z"]), 0)
        .unwrap();
    assert!(same_parse(&parsed1, &parsed2));
    assert_eq!(el.cache().len(), 1);
}

#[test]
fn expression_language__should_handle_special_string_characters_with_locale_compare() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "1 + 2 + 3";
    let parsed1 = el.parse(expression, &names(&["ä", "a", "ß"]), 0).unwrap();
    let parsed2 = el.parse(expression, &names(&["ß", "a", "ä"]), 0).unwrap();
    assert!(same_parse(&parsed1, &parsed2));
    assert_eq!(el.cache().len(), 1);
}

#[test]
fn expression_language__should_handle_object_names_with_non_string_values_in_locale_compare() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "ä + a + ß";
    // `{ ä: 1 }`, `{ a: true }`, `{ ß: null }`: compiled name = key, name = String(value).
    let alias = |compiled: &str, name: &str| Name::aliased(compiled, name);
    let names1 = vec![alias("ä", "1"), alias("a", "true"), alias("ß", "null")];
    let names2 = vec![alias("ß", "null"), alias("a", "true"), alias("ä", "1")];

    let parsed1 = el
        .parse(expression, &names1, IGNORE_UNKNOWN_VARIABLES)
        .unwrap();
    let parsed2 = el
        .parse(expression, &names2, IGNORE_UNKNOWN_VARIABLES)
        .unwrap();
    assert!(same_parse(&parsed1, &parsed2));
    assert_eq!(el.cache().len(), 1);
}

#[test]
fn expression_language__should_generate_consistent_cache_keys_for_expressions_containing_tilde_operator(
) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "first ~ last";
    ev(
        &el,
        expression,
        vals(vec![("first", s("John")), ("last", s("Doe"))]),
    )
    .unwrap();
    assert_eq!(el.cache().len(), 1);
    ev(
        &el,
        expression,
        vals(vec![("first", s("Jane")), ("last", s("Smith"))]),
    )
    .unwrap();
    assert_eq!(el.cache().len(), 1);
}

#[test]
fn expression_language__should_generate_distinct_cache_keys_for_different_expressions_with_special_characters(
) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    ev(&el, "a ~ b", vals(vec![("a", s("x")), ("b", s("y"))])).unwrap();
    ev(&el, "a ~ c", vals(vec![("a", s("x")), ("c", s("z"))])).unwrap();
    assert_eq!(el.cache().len(), 2);
}

#[test]
fn expression_language__should_generate_consistent_cache_keys_regardless_of_variable_name_order_when_expression_has_special_chars(
) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let expression = "x ~ y";
    let parsed1 = el.parse(expression, &names(&["x", "y"]), 0).unwrap();
    let parsed2 = el.parse(expression, &names(&["y", "x"]), 0).unwrap();
    assert!(same_parse(&parsed1, &parsed2));
}

// ----------------------------------------------------- describe('count() function')

#[test]
fn expression_language__count_function__should_evaluate_count_empty_list() {
    check_eval("count([])", no_vals(), i(0));
}

#[test]
fn expression_language__count_function__should_evaluate_count_list_of_three() {
    check_eval("count([1, 2, 3])", no_vals(), i(3));
}

#[test]
fn expression_language__count_function__should_evaluate_count_hash() {
    check_eval("count({a: 1, b: 2})", no_vals(), i(2));
}

#[test]
fn expression_language__count_function__should_evaluate_count_list_variable_null_prototype_object()
{
    // `Object.assign(Object.create(null), { a: 1 })` -> a hash with one key.
    check_eval(
        "count(list)",
        vals(vec![("list", Value::hash(vec![("a", i(1))]))]),
        i(1),
    );
}

#[test]
fn expression_language__count_function__should_evaluate_count_nested_non_recursive() {
    check_eval("count([[1, 2], {a: [3]}, 4])", no_vals(), i(3));
}

#[test]
fn expression_language__count_function__should_evaluate_count_nested_recursive() {
    check_eval("count([[1, 2], {a: [3]}, 4], 1)", no_vals(), i(7));
}

#[test]
fn expression_language__count_function__should_throw_like_php_8_for_count_null() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_throws_kind(
        ev(&el, "count(null)", no_vals()),
        "TypeError",
        "count(): Argument #1 ($value) must be of type Countable|array, null given",
    );
}

#[test]
fn expression_language__count_function__should_throw_like_php_8_for_count_1() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_throws_kind(
        ev(&el, "count(1)", no_vals()),
        "TypeError",
        "count(): Argument #1 ($value) must be of type Countable|array, number given",
    );
}

#[test]
fn expression_language__count_function__should_throw_like_php_8_for_count_abc() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_throws_kind(
        ev(&el, r#"count("abc")"#, no_vals()),
        "TypeError",
        "count(): Argument #1 ($value) must be of type Countable|array, string given",
    );
}

#[test]
fn expression_language__count_function__should_throw_like_php_8_for_count_date() {
    // JS `new Date()` modelled as an object whose class name is `Date`.
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_throws_kind(
        ev(
            &el,
            "count(date)",
            vals(vec![("date", DynObject::new("Date").into_value())]),
        ),
        "TypeError",
        "count(): Argument #1 ($value) must be of type Countable|array, Date given",
    );
}

#[test]
fn expression_language__count_function__should_throw_like_php_8_for_count_orphan() {
    // `Object.create(Object.create(null))` has no constructor name -> `object`.
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_throws_kind(
        ev(
            &el,
            "count(orphan)",
            vals(vec![("orphan", DynObject::new("object").into_value())]),
        ),
        "TypeError",
        "count(): Argument #1 ($value) must be of type Countable|array, object given",
    );
}

#[test]
#[ignore = "TS-only: a self-containing array (list.push(list)) cannot be built with owned Rust values"]
fn expression_language__count_function__should_not_count_a_container_again_inside_itself_like_php()
{
    // Stand-in for [1, 2, <list itself>]: a third element that is a container.
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let list = Value::list([i(1), i(2), Value::list(Vec::<Value>::new())]);
    assert_eq!(
        ev(&el, "count(list)", vals(vec![("list", list.clone())])).unwrap(),
        i(3)
    );
    assert_eq!(
        ev(&el, "count(list, 1)", vals(vec![("list", list)])).unwrap(),
        i(3)
    );
}

#[test]
fn expression_language__count_function__should_count_a_container_each_time_it_appears() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        ev(
            &el,
            "count([a, a], 1)",
            vals(vec![("a", Value::list([i(1), i(2)]))])
        )
        .unwrap(),
        i(6)
    );
}

#[test]
#[ignore = "TS-only: relies on a JS getter that throws when read"]
fn expression_language__count_function__should_not_read_the_values_when_counting_non_recursively() {
    // Stand-in: a plain hash with one entry.
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let hash = Value::hash(vec![("item", i(1))]);
    assert_eq!(
        ev(&el, "count(hash)", vals(vec![("hash", hash)])).unwrap(),
        i(1)
    );
}

#[test]
fn expression_language__count_function__should_compile_to_a_count_call() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        el.compile("count(list, 1)", &names(&["list"])).unwrap(),
        "count(list, 1)"
    );
}

#[test]
fn expression_language__count_function__should_be_overridden_by_a_provider() {
    let provider = FnProvider(vec![ExpressionFunction::new(
        "count",
        |_args: &[String]| "42".to_owned(),
        |_v: &Values, _a: &[Value]| Ok(i(42)),
    )]);
    let el = {
        let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
        el.register_provider(&provider).unwrap();
        el
    };
    assert_eq!(ev(&el, "count([1])", no_vals()).unwrap(), i(42));
}

// ------------------------- describe('null-coalescing an attribute of a scalar')

#[test]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_evaluate_foo_bar_default_on_number(
) {
    check_eval(
        r#"foo.bar ?? "default""#,
        vals(vec![("foo", i(5))]),
        s("default"),
    );
}

#[test]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_evaluate_foo_length_default_on_string(
) {
    check_eval(
        r#"foo.length ?? "default""#,
        vals(vec![("foo", s("abc"))]),
        i(3),
    );
}

#[test]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_evaluate_foo_bar_default_on_string(
) {
    check_eval(
        r#"foo.bar ?? "default""#,
        vals(vec![("foo", s("abc"))]),
        s("default"),
    );
}

#[test]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_evaluate_foo_bar_baz_default_with_scalar_bar(
) {
    check_eval(
        r#"foo.bar.baz ?? "default""#,
        vals(vec![("foo", js(vec![("bar", i(5))]))]),
        s("default"),
    );
}

#[test]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_evaluate_foo_0_default_on_number(
) {
    check_eval(
        r#"foo[0] ?? "default""#,
        vals(vec![("foo", i(5))]),
        s("default"),
    );
}

#[test]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_evaluate_foo_0_default_on_string(
) {
    check_eval(
        r#"foo[0] ?? "default""#,
        vals(vec![("foo", s("abc"))]),
        s("a"),
    );
}

/// Intent of the "compile to code that gives what evaluate() gives" rows: the
/// compiled JS is run with `new Function` in TS. In Rust we can only check that
/// both compile and evaluate succeed.
fn compile_and_evaluate_succeed(expression: &str, values: Vec<(&str, Value)>) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let n: Vec<&str> = values.iter().map(|(k, _)| *k).collect();
    let compiled = el.compile(expression, &names(&n));
    assert!(compiled.is_ok(), "compile {expression}: {compiled:?}");
    let evaluated = el.evaluate(expression, &vals(values));
    assert!(evaluated.is_ok(), "evaluate {expression}: {evaluated:?}");
}

#[test]
#[ignore = "TS-only: evaluates the compiled JS with `new Function(...)`"]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_compile_foo_bar_d_with_scalar_foo(
) {
    compile_and_evaluate_succeed(r#"foo.bar ?? "d""#, vec![("foo", i(5))]);
}

#[test]
#[ignore = "TS-only: evaluates the compiled JS with `new Function(...)`"]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_compile_foo_bar_baz_d_with_scalar_foo(
) {
    compile_and_evaluate_succeed(r#"foo.bar.baz ?? "d""#, vec![("foo", i(5))]);
}

#[test]
#[ignore = "TS-only: evaluates the compiled JS with `new Function(...)`"]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_compile_foo_bar_baz_d_with_empty_foo(
) {
    compile_and_evaluate_succeed(r#"foo.bar.baz ?? "d""#, vec![("foo", js(vec![]))]);
}

#[test]
#[ignore = "TS-only: evaluates the compiled JS with `new Function(...)`"]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_compile_foo_bar_baz_d_with_deep_foo(
) {
    compile_and_evaluate_succeed(
        r#"foo.bar.baz ?? "d""#,
        vec![("foo", js(vec![("bar", js(vec![("baz", s("x"))]))]))],
    );
}

#[test]
#[ignore = "TS-only: evaluates the compiled JS with `new Function(...)`"]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_compile_foo_length_0_with_string_foo(
) {
    compile_and_evaluate_succeed("foo.length ?? 0", vec![("foo", s("abc"))]);
}

#[test]
#[ignore = "TS-only: evaluates the compiled JS with `new Function(...)`"]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_compile_foo_0_d_with_undefined_foo(
) {
    // `{ foo: undefined }`: Null is the closest Rust value.
    compile_and_evaluate_succeed(r#"foo[0] ?? "d""#, vec![("foo", Value::Null)]);
}

#[test]
#[ignore = "TS-only: evaluates the compiled JS with `new Function(...)`"]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_compile_foo_0_1_d_with_empty_list_foo(
) {
    compile_and_evaluate_succeed(
        r#"foo[0][1] ?? "d""#,
        vec![("foo", Value::list(Vec::<Value>::new()))],
    );
}

#[test]
fn expression_language__null_coalescing_an_attribute_of_a_scalar__should_still_throw_without_null_coalescing(
) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_throws(
        ev(&el, "foo.bar", vals(vec![("foo", i(5))])),
        "Unable to get property \"bar\" of non-object \"foo\".",
    );
}

#[test]
fn expression_language__should_convert_the_operand_of_a_unary_plus_to_a_number_like_the_compiled_code(
) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(ev(&el, "+x", vals(vec![("x", s("5"))])).unwrap(), i(5));
}

#[test]
#[ignore = "TS-only: evaluates the compiled JS with `new Function(...)`"]
fn expression_language__should_convert_the_operand_of_a_unary_plus_to_a_number_like_the_compiled_code__compiled(
) {
    // Intent: compiled `+x` also gives 5 for "5". Only compilation can be checked.
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert!(el.compile("+x", &names(&["x"])).is_ok());
}

// ------------------------------------- describe('word operator boundary')

#[test]
fn expression_language__word_operator_boundary__should_evaluate_and_without_space_before_parenthesis(
) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        ev(&el, "true and(false)", no_vals()).unwrap(),
        Value::Bool(false)
    );
}

#[test]
fn expression_language__word_operator_boundary__should_evaluate_or_without_space_before_parenthesis(
) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        ev(&el, "false or(true)", no_vals()).unwrap(),
        Value::Bool(true)
    );
}

#[test]
fn expression_language__word_operator_boundary__should_evaluate_not_without_space_before_parenthesis(
) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(ev(&el, "not(true)", no_vals()).unwrap(), Value::Bool(false));
}

#[test]
fn expression_language__word_operator_boundary__should_not_treat_notable_as_not_operator() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        ev(&el, "notable", vals(vec![("notable", Value::Bool(true))])).unwrap(),
        Value::Bool(true)
    );
}

// ------------------------------------ describe('cached null-safe chains')

#[test]
fn expression_language__cached_null_safe_chains__should_not_carry_a_short_circuit_over_to_the_next_evaluation_of_the_same_expression(
) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        ev(&el, "foo?.bar.baz", vals(vec![("foo", Value::Null)])).unwrap(),
        Value::Null
    );
    assert_throws(
        ev(
            &el,
            "foo?.bar.baz",
            vals(vec![("foo", js(vec![("bar", Value::Null)]))]),
        ),
        "Unable to get property \"baz\" of non-object \"foo?.bar\".",
    );
    assert_eq!(
        ev(
            &el,
            "foo?.bar.baz",
            vals(vec![("foo", js(vec![("bar", js(vec![("baz", i(1))]))]))])
        )
        .unwrap(),
        i(1)
    );
    assert_eq!(
        ev(&el, "foo?.bar.baz", vals(vec![("foo", Value::Null)])).unwrap(),
        Value::Null
    );
}

fn null_safe_row(expression: &str, foo: Value, message: &str) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        ev(&el, expression, vals(vec![("foo", Value::Null)])).unwrap(),
        Value::Null
    );
    assert_throws(ev(&el, expression, vals(vec![("foo", foo)])), message);
}

#[test]
fn expression_language__cached_null_safe_chains__should_throw_for_foo_null_safe_bar_baz_when_a_later_link_is_null(
) {
    null_safe_row(
        "foo?.bar.baz",
        js(vec![("bar", Value::Null)]),
        "Unable to get property \"baz\" of non-object \"foo?.bar\".",
    );
}

#[test]
fn expression_language__cached_null_safe_chains__should_throw_for_foo_null_safe_bar_item_baz_when_a_later_link_is_null(
) {
    null_safe_row(
        r#"foo?.bar["baz"]"#,
        js(vec![("bar", Value::Null)]),
        "Unable to get an item of non-array \"foo?.bar\".",
    );
}

#[test]
fn expression_language__cached_null_safe_chains__should_throw_for_foo_null_safe_bar_item_baz_qux_quux_when_a_later_link_is_null(
) {
    null_safe_row(
        r#"foo?.bar["baz"].qux.quux"#,
        js(vec![("bar", js(vec![("baz", Value::Null)]))]),
        "Unable to get property \"qux\" of non-object \"foo?.bar[\"baz\"]\".",
    );
}

#[test]
fn expression_language__cached_null_safe_chains__should_throw_for_foo_null_safe_item_0_bar_when_a_later_link_is_null(
) {
    null_safe_row(
        "foo?.[0].bar",
        Value::list([Value::Null]),
        "Unable to get property \"bar\" of non-object \"foo?.[0]\".",
    );
}

#[test]
fn expression_language__cached_null_safe_chains__should_throw_for_foo_null_safe_bar_baz_call_when_a_later_link_is_null(
) {
    null_safe_row(
        "foo?.bar.baz()",
        js(vec![("bar", Value::Null)]),
        "Unable to call method \"baz\" of non-object \"foo?.bar\".",
    );
}

// ------------------------------------------------- describe('hash keys')

#[test]
#[ignore = "TS-only: JS prototype pollution check on the `__proto__` key"]
fn expression_language__hash_keys__should_keep_proto_as_an_ordinary_key() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let hash = ev(&el, r#"{"__proto__": {marker: 7}, safe: 1}"#, no_vals()).unwrap();
    let arr = hash.as_array().expect("a hash");
    let keys: Vec<&Key> = arr.keys().collect();
    assert_eq!(keys, vec![&Key::from("__proto__"), &Key::from("safe")]);
    assert_eq!(
        arr.get(&Key::from("__proto__")).cloned(),
        Some(Value::hash(vec![("marker", i(7))]))
    );
    assert!(arr.get(&Key::from("marker")).is_none());
}

#[test]
#[ignore = "TS-only: asserts the compiled JS object literal and evaluates it with `new Function`"]
fn expression_language__hash_keys__should_compile_proto_to_an_own_property_too() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let compiled = el
        .compile(r#"{"__proto__": {marker: 7}, safe: 1}"#, &[])
        .unwrap();
    assert_eq!(compiled, r#"{["__proto__"]: {"marker": 7}, "safe": 1}"#);
}

// -------------------------------------------- describe('min() and max()')

#[test]
fn expression_language__min_and_max__should_accept_an_array_of_values_like_php_min_list_literal() {
    check_eval(
        "min([3, 1, 2])",
        vals(vec![("list", Value::list([i(3), i(1), i(2)]))]),
        i(1),
    );
}

#[test]
fn expression_language__min_and_max__should_accept_an_array_of_values_like_php_max_list_literal() {
    check_eval(
        "max([3, 1, 2])",
        vals(vec![("list", Value::list([i(3), i(1), i(2)]))]),
        i(3),
    );
}

#[test]
fn expression_language__min_and_max__should_accept_an_array_of_values_like_php_min_varargs() {
    check_eval(
        "min(3, 1, 2)",
        vals(vec![("list", Value::list([i(3), i(1), i(2)]))]),
        i(1),
    );
}

#[test]
fn expression_language__min_and_max__should_accept_an_array_of_values_like_php_max_varargs() {
    check_eval(
        "max(3, 1, 2)",
        vals(vec![("list", Value::list([i(3), i(1), i(2)]))]),
        i(3),
    );
}

#[test]
fn expression_language__min_and_max__should_accept_an_array_of_values_like_php_min_list() {
    check_eval(
        "min(list)",
        vals(vec![("list", Value::list([i(3), i(1), i(2)]))]),
        i(1),
    );
}

#[test]
fn expression_language__min_and_max__should_accept_an_array_of_values_like_php_max_list() {
    check_eval(
        "max(list)",
        vals(vec![("list", Value::list([i(3), i(1), i(2)]))]),
        i(3),
    );
}

#[test]
fn expression_language__min_and_max__should_handle_arrays_too_large_to_spread_into_math_min_max() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(ev(&el, "min(1..200000)", no_vals()).unwrap(), i(1));
    assert_eq!(ev(&el, "max(1..200000)", no_vals()).unwrap(), i(200000));
}

fn reject_row(expression: &str, kind: &str, message: &str) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let v = || vals(vec![("list", Value::list(Vec::<Value>::new()))]);
    assert_throws_kind(ev(&el, expression, v()), kind, message);
}

#[test]
fn expression_language__min_and_max__should_reject_min_no_args_like_php_instead_of_returning_an_infinity(
) {
    reject_row(
        "min()",
        "TypeError",
        "min() expects at least 1 argument, 0 given",
    );
}

#[test]
fn expression_language__min_and_max__should_reject_max_no_args_like_php_instead_of_returning_an_infinity(
) {
    reject_row(
        "max()",
        "TypeError",
        "max() expects at least 1 argument, 0 given",
    );
}

#[test]
fn expression_language__min_and_max__should_reject_min_empty_literal_like_php_instead_of_returning_an_infinity(
) {
    reject_row(
        "min([])",
        "ValueError",
        "min(): Argument #1 ($value) must contain at least one element",
    );
}

#[test]
fn expression_language__min_and_max__should_reject_max_empty_literal_like_php_instead_of_returning_an_infinity(
) {
    reject_row(
        "max([])",
        "ValueError",
        "max(): Argument #1 ($value) must contain at least one element",
    );
}

#[test]
fn expression_language__min_and_max__should_reject_min_empty_list_like_php_instead_of_returning_an_infinity(
) {
    reject_row(
        "min(list)",
        "ValueError",
        "min(): Argument #1 ($value) must contain at least one element",
    );
}

// ------------------------------------ describe('range and in operators')

fn range_row(expression: &str, expected: Value) {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        ev(&el, expression, no_vals()).unwrap(),
        expected,
        "{expression}"
    );
}

#[test]
fn expression_language__range_and_in_operators__should_evaluate_1_to_3_like_php() {
    range_row("1..3", Value::list([i(1), i(2), i(3)]));
}

#[test]
fn expression_language__range_and_in_operators__should_evaluate_3_to_1_like_php() {
    range_row("3..1", Value::list([i(3), i(2), i(1)]));
}

#[test]
fn expression_language__range_and_in_operators__should_evaluate_string_1_to_string_3_like_php() {
    range_row(r#""1".."3""#, Value::list([i(1), i(2), i(3)]));
}

#[test]
fn expression_language__range_and_in_operators__should_evaluate_string_a_to_string_c_like_php() {
    range_row(r#""a".."c""#, Value::list([s("a"), s("b"), s("c")]));
}

#[test]
fn expression_language__range_and_in_operators__should_evaluate_1_in_hash_like_php() {
    range_row("1 in {a: 1}", Value::Bool(true));
}

#[test]
fn expression_language__range_and_in_operators__should_evaluate_2_not_in_hash_like_php() {
    range_row("2 not in {a: 1}", Value::Bool(true));
}

#[test]
fn expression_language__range_and_in_operators__should_evaluate_1_in_list_like_php() {
    range_row("1 in [1, 2]", Value::Bool(true));
}

#[test]
fn expression_language__should_not_reorder_the_names_array_given_to_parse() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let n = names(&["b", "a"]);
    el.parse("a + b", &n, 0).unwrap();
    assert_eq!(n, names(&["b", "a"]));
}

#[test]
fn expression_language__should_type_the_result_of_evaluate_as_the_evaluated_value() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let sum = ev(&el, "1 + 2", no_vals()).unwrap();
    let text = ev(&el, r#""a" ~ "b""#, no_vals()).unwrap();
    let flag = ev(&el, "a > 1", vals(vec![("a", i(2))])).unwrap();
    assert_eq!(sum, i(3));
    assert_eq!(text, s("ab"));
    assert_eq!(flag, Value::Bool(true));
}
