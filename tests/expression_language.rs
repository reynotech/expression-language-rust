//! Port of Symfony's ExpressionLanguageTest, ExpressionFunctionTest,
//! ExpressionTest and ParsedExpressionTest (plus a few cross-checks taken from
//! the TypeScript port). PHP is the source of truth.
//!
//! Not ported (PHP-runtime specific): PSR-6 cache tests, serialization tests,
//! `constant()` / `enum()` tests, `ConstantFunctionProvider`, Fiber test, and
//! everything that runs compiled code through `eval()` (for those we assert
//! the compiled *string* instead, or only that compilation succeeds).
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::*;
use std::fmt::Debug;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

// ---------------------------------------------------------------- helpers

fn vals(pairs: Vec<(&str, Value)>) -> Values {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn names(list: &[&str]) -> Vec<Name> {
    list.iter().map(|n| Name::new(*n)).collect()
}

/// `(object) ['k' => v, ...]`
fn std_obj(props: Vec<(&str, Value)>) -> Value {
    let mut o = DynObject::new("stdClass");
    for (k, v) in props {
        o = o.property(k, v);
    }
    o.into_value()
}

fn empty_list() -> Value {
    Value::list(Vec::<Value>::new())
}

/// An anonymous class whose `bar()` returns null.
fn obj_with_bar_method() -> Value {
    DynObject::new("class@anonymous")
        .method("bar", |_| Ok(Value::Null))
        .into_value()
}

/// Collects all the failing rows of a data provider instead of stopping at the first.
#[derive(Default)]
struct Fails(Vec<String>);

impl Fails {
    fn eq<T: PartialEq + Debug>(&mut self, ctx: &str, actual: T, expected: T) {
        if actual != expected {
            self.0
                .push(format!("[{ctx}] expected {expected:?}, got {actual:?}"));
        }
    }

    fn value(&mut self, ctx: &str, actual: Result<Value>, expected: Value) {
        match actual {
            Ok(v) => self.eq(ctx, v, expected),
            Err(e) => self.0.push(format!(
                "[{ctx}] expected {expected:?}, got error {}: {}",
                e.kind(),
                e.message()
            )),
        }
    }

    fn error(&mut self, ctx: &str, actual: Result<Value>, kind: &str, message: Option<&str>) {
        match actual {
            Ok(v) => self
                .0
                .push(format!("[{ctx}] expected {kind}, got Ok({v:?})")),
            Err(e) => {
                if e.kind() != kind {
                    self.0.push(format!(
                        "[{ctx}] expected {kind}, got {}: {}",
                        e.kind(),
                        e.message()
                    ));
                } else if let Some(m) = message {
                    if e.message() != m {
                        self.0.push(format!(
                            "[{ctx}] expected message {m:?}, got {:?}",
                            e.message()
                        ));
                    }
                }
            }
        }
    }

    fn ok<T: Debug>(&mut self, ctx: &str, actual: Result<T>) {
        if let Err(e) = actual {
            self.0.push(format!(
                "[{ctx}] unexpected error {}: {}",
                e.kind(),
                e.message()
            ));
        }
    }

    fn finish(self) {
        assert!(
            self.0.is_empty(),
            "{} failing row(s):\n{}",
            self.0.len(),
            self.0.join("\n")
        );
    }
}

/// Fixtures\TestProvider
struct TestProvider;

impl ExpressionFunctionProvider for TestProvider {
    fn functions(&self) -> Vec<ExpressionFunction> {
        vec![
            ExpressionFunction::new(
                "identity",
                |a: &[String]| a[0].clone(),
                |_: &Values, a: &[Value]| Ok(a[0].clone()),
            ),
            // ExpressionFunction::fromPhp('strtoupper')
            ExpressionFunction::simple("strtoupper", |a: &[Value]| {
                Ok(Value::String(a[0].as_str().unwrap().to_uppercase()))
            }),
            // ExpressionFunction::fromPhp('\strtolower')
            ExpressionFunction::simple("strtolower", |a: &[Value]| {
                Ok(Value::String(a[0].as_str().unwrap().to_lowercase()))
            }),
            // fromPhp('Symfony\Component\ExpressionLanguage\Tests\Fixtures\fn_namespaced', 'fn_namespaced')
            ExpressionFunction::new(
                "fn_namespaced",
                |a: &[String]| {
                    format!(
                        "\\Symfony\\Component\\ExpressionLanguage\\Tests\\Fixtures\\fn_namespaced({})",
                        a.join(", ")
                    )
                },
                |_: &Values, _: &[Value]| Ok(Value::Bool(true)),
            ),
        ]
    }
}

// ------------------------------------------------- basic php functions

#[test]
fn basic_php_function() {
    let rows: Vec<(&str, Value, &str)> = vec![
        ("min(1,2,3)", Value::Int(1), "\\min(1, 2, 3)"),
        ("max(1,2,3)", Value::Int(3), "\\max(1, 2, 3)"),
    ];
    let mut f = Fails::default();
    for (expr, expected, compiled) in rows {
        let el = ExpressionLanguage::new();
        f.value(expr, el.evaluate(expr, &Values::new()), expected);
        f.eq(expr, el.compile(expr, &[]).unwrap(), compiled.to_owned());
    }
    f.finish();
}

// ------------------------------------------------------------ providers

fn assert_provider_functions(el: &ExpressionLanguage) {
    let none = Values::new();
    assert_eq!(
        el.evaluate("identity(\"foo\")", &none).unwrap(),
        Value::String("foo".into())
    );
    assert_eq!(el.compile("identity(\"foo\")", &[]).unwrap(), "\"foo\"");
    assert_eq!(
        el.evaluate("strtoupper(\"foo\")", &none).unwrap(),
        Value::String("FOO".into())
    );
    assert_eq!(
        el.compile("strtoupper(\"foo\")", &[]).unwrap(),
        "\\strtoupper(\"foo\")"
    );
    assert_eq!(
        el.evaluate("strtolower(\"FOO\")", &none).unwrap(),
        Value::String("foo".into())
    );
    assert_eq!(
        el.compile("strtolower(\"FOO\")", &[]).unwrap(),
        "\\strtolower(\"FOO\")"
    );
    assert_eq!(
        el.evaluate("fn_namespaced()", &none).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        el.compile("fn_namespaced()", &[]).unwrap(),
        "\\Symfony\\Component\\ExpressionLanguage\\Tests\\Fixtures\\fn_namespaced()"
    );
}

#[test]
fn providers_via_constructor() {
    // yield 'array' => [[new TestProvider()]]
    let el = ExpressionLanguage::with_providers(&[&TestProvider]).unwrap();
    assert_provider_functions(&el);
}

#[test]
fn providers_via_register_provider() {
    // yield 'Traversable' (a generator yielding the provider): registered one by one
    let mut el = ExpressionLanguage::new();
    el.register_provider(&TestProvider).unwrap();
    assert_provider_functions(&el);
}

// ------------------------------------------------------- short circuit

#[test]
fn short_circuit_operators_evaluate() {
    let object = || {
        DynObject::new("class@anonymous")
            .method("foo", |_| {
                Err(Error::Runtime("fail() must not be called".into()))
            })
            .into_value()
    };
    let rows: Vec<(&str, bool)> = vec![
        ("false and object.foo()", false),
        ("false && object.foo()", false),
        ("true || object.foo()", true),
        ("true or object.foo()", true),
    ];
    let mut f = Fails::default();
    for (expr, expected) in rows {
        let el = ExpressionLanguage::new();
        f.value(
            expr,
            el.evaluate(expr, &vals(vec![("object", object())])),
            Value::Bool(expected),
        );
    }
    f.finish();
}

#[test]
fn short_circuit_operators_compile() {
    // PHP evals the compiled code; here we check the compiled string and evaluation.
    let rows: Vec<(&str, &str, bool)> = vec![
        ("false and foo", "(false && $foo)", false),
        ("false && foo", "(false && $foo)", false),
        ("true || foo", "(true || $foo)", true),
        ("true or foo", "(true || $foo)", true),
    ];
    let mut f = Fails::default();
    for (expr, compiled, expected) in rows {
        let el = ExpressionLanguage::new();
        f.eq(
            expr,
            el.compile(expr, &names(&["foo"])).unwrap(),
            compiled.to_owned(),
        );
        f.value(
            expr,
            el.evaluate(expr, &vals(vec![("foo", "foo".into())])),
            Value::Bool(expected),
        );
    }
    f.finish();
}

#[test]
fn short_ternary_uses_its_condition_once() {
    let calls = Arc::new(AtomicI64::new(0));
    let c = calls.clone();
    let counter = DynObject::new("class@anonymous")
        .property("calls", 0)
        .method("next", move |_| {
            Ok(Value::Int(c.fetch_add(1, Ordering::SeqCst) + 1))
        })
        .into_value();
    let expression = "((counter.next() ?: 0) ?: 0) ?: 0";
    let el = ExpressionLanguage::new();

    assert_eq!(
        el.evaluate(expression, &vals(vec![("counter", counter)]))
            .unwrap(),
        Value::Int(1)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // PHP evals the compiled code and expects a single call; assert the string:
    // the condition appears exactly once and each level is `(cond) ?: (else)`.
    let compiled = el.compile(expression, &names(&["counter"])).unwrap();
    assert_eq!(compiled.matches("next()").count(), 1);
    let inner = "(($counter->next()) ?: (0))";
    let middle = format!("(({inner}) ?: (0))");
    let outer = format!("(({middle}) ?: (0))");
    assert_eq!(compiled, outer);
}

// ----------------------------------------------------------- parse etc.

#[test]
fn parse_throws_instead_of_notice() {
    let el = ExpressionLanguage::new();
    let err = el.parse("node.", &names(&["node"]), 0).unwrap_err();
    assert_eq!(err.kind(), "SyntaxError");
    assert_eq!(
        err.message(),
        "Unexpected end of expression around position 6 for expression `node.`."
    );
}

#[test]
fn parse_returns_object_on_already_parsed_expression() {
    let el = ExpressionLanguage::new();
    let expression = el.parse("1 + 1", &[], 0).unwrap();
    let again = el.parse(&expression, &[], 0).unwrap();
    // assertSame: both share the very same node tree
    assert!(std::ptr::eq(expression.nodes(), again.nodes()));
    assert_eq!(expression.to_string(), again.to_string());
}

#[test]
fn parse_already_parsed_expression_returns_same_object() {
    let el = ExpressionLanguage::new();
    let parsed = el.parse("1 + 1", &[], 0).unwrap();
    let again = el.parse(&parsed, &[], 0).unwrap();
    assert!(std::ptr::eq(parsed.nodes(), again.nodes()));
}

#[test]
fn parse_caches_the_same_expression() {
    // PHP: second parse of the same expression returns the very same object.
    let el = ExpressionLanguage::new();
    let a = el.parse("1 + 1", &[], 0).unwrap();
    let b = el.parse("1 + 1", &[], 0).unwrap();
    assert!(std::ptr::eq(a.nodes(), b.nodes()));
}

#[test]
fn keeps_the_last_used_parsed_expressions_in_memory() {
    let el = ExpressionLanguage::new();
    let mut first = Vec::new();
    for i in 0..1024 {
        first.push(el.parse(i.to_string().as_str(), &[], 0).unwrap());
    }
    // touch "0" (becomes most recently used) and add "1024" (evicts the LRU one, "1")
    el.parse("0", &[], 0).unwrap();
    el.parse("1024", &[], 0).unwrap();

    let zero = el.parse("0", &[], 0).unwrap();
    assert!(
        std::ptr::eq(zero.nodes(), first[0].nodes()),
        "\"0\" should still be cached"
    );
    let one = el.parse("1", &[], 0).unwrap();
    assert!(
        !std::ptr::eq(one.nodes(), first[1].nodes()),
        "\"1\" should have been evicted"
    );
}

#[test]
fn caching_for_overridden_variable_names() {
    let el = ExpressionLanguage::new();
    let expression = "a + b";
    el.evaluate(expression, &vals(vec![("a", 1.into()), ("b", 1.into())]))
        .unwrap();
    let result = el
        .compile(expression, &[Name::new("a"), Name::aliased("B", "b")])
        .unwrap();
    assert_eq!(result, "($a + $B)");
}

#[test]
fn strict_equality() {
    let el = ExpressionLanguage::new();
    assert_eq!(
        el.compile("123 === a", &names(&["a"])).unwrap(),
        "(123 === $a)"
    );
}

#[test]
fn caching_with_different_names_order() {
    // PHP checks the PSR-6 cache key; here both orders must compile identically.
    let el = ExpressionLanguage::new();
    let one = el
        .compile("a + b", &[Name::new("a"), Name::aliased("B", "b")])
        .unwrap();
    let two = el
        .compile("a + b", &[Name::aliased("B", "b"), Name::new("a")])
        .unwrap();
    assert_eq!(one, "($a + $B)");
    assert_eq!(two, "($a + $B)");
    // and they share the same cached parse
    let p1 = el
        .parse("a + b", &[Name::new("a"), Name::aliased("B", "b")], 0)
        .unwrap();
    let p2 = el
        .parse("a + b", &[Name::aliased("B", "b"), Name::new("a")], 0)
        .unwrap();
    assert!(std::ptr::eq(p1.nodes(), p2.nodes()));
}

#[test]
fn operator_collisions() {
    let el = ExpressionLanguage::new();
    let expression = "foo.not in [bar]";
    let compiled = el.compile(expression, &names(&["foo", "bar"])).unwrap();
    assert_eq!(compiled, "\\in_array($foo->not, [0 => $bar], true)");

    let result = el
        .evaluate(
            expression,
            &vals(vec![
                ("foo", std_obj(vec![("not", "test".into())])),
                ("bar", "test".into()),
            ]),
        )
        .unwrap();
    assert_eq!(result, Value::Bool(true));
}

// ------------------------------------------------------ register after

type RegisterCallback = fn(&mut ExpressionLanguage) -> Result<()>;

fn register_callbacks() -> Vec<(&'static str, RegisterCallback)> {
    vec![
        ("register", |el| {
            el.register(
                "fn",
                |_: &[String]| String::new(),
                |_: &Values, _: &[Value]| Ok(Value::Null),
            )
        }),
        ("addFunction", |el| {
            el.add_function(ExpressionFunction::new(
                "fn",
                |_: &[String]| String::new(),
                |_: &Values, _: &[Value]| Ok(Value::Null),
            ))
        }),
        ("registerProvider", |el| el.register_provider(&TestProvider)),
    ]
}

fn assert_register_fails(ctx: &str, result: Result<()>) {
    match result {
        Ok(()) => panic!("[{ctx}] a LogicException should have been returned"),
        Err(e) => {
            assert_eq!(e.kind(), "LogicException", "[{ctx}]");
            assert_eq!(
                e.message(),
                "Registering functions after calling evaluate(), compile() or parse() is not supported.",
                "[{ctx}]"
            );
        }
    }
}

#[test]
fn register_after_parse() {
    for (ctx, cb) in register_callbacks() {
        let mut el = ExpressionLanguage::new();
        el.parse("1 + 1", &[], 0).unwrap();
        assert_register_fails(ctx, cb(&mut el));
    }
}

#[test]
fn register_after_eval() {
    for (ctx, cb) in register_callbacks() {
        let mut el = ExpressionLanguage::new();
        el.evaluate("1 + 1", &Values::new()).unwrap();
        assert_register_fails(ctx, cb(&mut el));
    }
}

#[test]
fn register_after_compile() {
    for (ctx, cb) in register_callbacks() {
        let mut el = ExpressionLanguage::new();
        el.compile("1 + 1", &[]).unwrap();
        assert_register_fails(ctx, cb(&mut el));
    }
}

#[test]
fn register_before_use_works() {
    let mut el = ExpressionLanguage::new();
    el.register(
        "double",
        |a: &[String]| format!("(2 * {})", a[0]),
        |_: &Values, a: &[Value]| ops::mul(&Value::Int(2), &a[0]),
    )
    .unwrap();
    assert_eq!(
        el.evaluate("double(4)", &Values::new()).unwrap(),
        Value::Int(8)
    );
    assert_eq!(el.compile("double(4)", &[]).unwrap(), "(2 * 4)");
}

// ----------------------------------------------------------- null safe

fn null_safe_rows() -> Vec<(&'static str, Value)> {
    let bar_null = || std_obj(vec![("bar", Value::Null)]);
    vec![
        ("foo?.bar", Value::Null),
        ("foo?.bar()", Value::Null),
        ("foo.bar?.baz", bar_null()),
        ("foo.bar?.baz()", bar_null()),
        ("foo[\"bar\"]?.baz", Value::hash([("bar", Value::Null)])),
        ("foo[\"bar\"]?.baz()", Value::hash([("bar", Value::Null)])),
        ("foo.bar()?.baz", obj_with_bar_method()),
        ("foo.bar()?.baz()", obj_with_bar_method()),
        ("foo?.[0]", Value::Null),
        ("foo?.[0].bar", Value::Null),
        ("foo?.bar.baz", Value::Null),
        ("foo?.bar[\"baz\"]", Value::Null),
        ("foo?.bar[\"baz\"][\"qux\"]", Value::Null),
        ("foo?.bar[\"baz\"][\"qux\"].quux", Value::Null),
        ("foo?.bar[\"baz\"][\"qux\"].quux()", Value::Null),
        ("foo?.bar().baz", Value::Null),
        ("foo?.bar()[\"baz\"]", Value::Null),
        ("foo?.bar()[\"baz\"][\"qux\"]", Value::Null),
        ("foo?.bar()[\"baz\"][\"qux\"].quux", Value::Null),
        ("foo?.bar()[\"baz\"][\"qux\"].quux()", Value::Null),
    ]
}

#[test]
fn null_safe_evaluate() {
    let mut f = Fails::default();
    for (expr, foo) in null_safe_rows() {
        let el = ExpressionLanguage::new();
        f.value(
            expr,
            el.evaluate(expr, &vals(vec![("foo", foo)])),
            Value::Null,
        );
    }
    f.finish();
}

#[test]
fn null_safe_compile() {
    // PHP evals the compiled code and expects null; we only check it compiles.
    let mut f = Fails::default();
    for (expr, _) in null_safe_rows() {
        let el = ExpressionLanguage::new();
        f.ok(expr, el.compile(expr, &names(&["foo"])));
    }
    f.finish();
}

fn invalid_null_safe_rows() -> Vec<(&'static str, Value, &'static str)> {
    vec![
        (
            "foo?.bar.baz",
            std_obj(vec![("bar", Value::Null)]),
            "Unable to get property \"baz\" of non-object \"foo?.bar\".",
        ),
        (
            "foo?.bar[\"baz\"]",
            std_obj(vec![("bar", Value::Null)]),
            "Unable to get an item of non-array \"foo?.bar\".",
        ),
        (
            "foo?.bar[\"baz\"].qux.quux",
            std_obj(vec![("bar", Value::hash([("baz", Value::Null)]))]),
            "Unable to get property \"qux\" of non-object \"foo?.bar[\"baz\"]\".",
        ),
        (
            "foo?.[0].bar",
            Value::list([Value::Null]),
            "Unable to get property \"bar\" of non-object \"foo?.[0]\".",
        ),
    ]
}

#[test]
fn null_safe_evaluate_fails() {
    let mut f = Fails::default();
    for (expr, foo, message) in invalid_null_safe_rows() {
        let el = ExpressionLanguage::new();
        f.error(
            expr,
            el.evaluate(expr, &vals(vec![("foo", foo)])),
            "RuntimeException",
            Some(message),
        );
    }
    f.finish();
}

#[test]
fn null_safe_evaluate_fails_with_reused_parsed_expression() {
    let el = ExpressionLanguage::new();
    let mut f = Fails::default();
    for (expr, foo, message) in invalid_null_safe_rows() {
        let parsed = el.parse(expr, &names(&["foo"]), 0).unwrap();
        f.value(
            expr,
            el.evaluate(&parsed, &vals(vec![("foo", Value::Null)])),
            Value::Null,
        );
        f.error(
            expr,
            el.evaluate(&parsed, &vals(vec![("foo", foo)])),
            "RuntimeException",
            Some(message),
        );
    }
    f.finish();
}

// ------------------------------------------------------ null coalescing

fn null_coalescing_rows() -> Vec<(&'static str, Value)> {
    let bar_null = || std_obj(vec![("bar", Value::Null)]);
    vec![
        ("bar ?? \"default\"", Value::Null),
        ("foo.bar ?? \"default\"", Value::Null),
        ("foo.bar.baz ?? \"default\"", bar_null()),
        ("foo.bar ?? foo.baz ?? \"default\"", Value::Null),
        ("foo[0] ?? \"default\"", empty_list()),
        (
            "foo[\"bar\"] ?? \"default\"",
            Value::hash([("bar", Value::Null)]),
        ),
        (
            "foo[\"baz\"] ?? \"default\"",
            Value::hash([("bar", Value::Null)]),
        ),
        (
            "foo[\"bar\"][\"baz\"] ?? \"default\"",
            Value::hash([("bar", Value::Null)]),
        ),
        (
            "foo[\"bar\"].baz ?? \"default\"",
            Value::hash([("bar", Value::Null)]),
        ),
        ("foo.bar().baz ?? \"default\"", obj_with_bar_method()),
        ("foo.bar.baz.bam ?? \"default\"", bar_null()),
        ("foo?.bar?.baz?.qux ?? \"default\"", bar_null()),
        (
            "foo[123][456][789] ?? \"default\"",
            Value::hash([(123i64, empty_list())]),
        ),
        ("foo.bar ?? \"default\"", "foo".into()),
        ("foo.bar ?? \"default\"", 123.into()),
        (
            "foo.bar.baz ?? \"default\"",
            std_obj(vec![("bar", "foo".into())]),
        ),
        ("foo[\"bar\"] ?? \"default\"", "foo".into()),
        ("foo[0] ?? \"default\"", 123.into()),
        (
            "foo[0][\"bar\"] ?? \"default\"",
            Value::list(["foo".into()]),
        ),
    ]
}

#[test]
fn null_coalescing_evaluate() {
    let mut f = Fails::default();
    for (i, (expr, foo)) in null_coalescing_rows().into_iter().enumerate() {
        let el = ExpressionLanguage::new();
        f.value(
            &format!("#{i} {expr}"),
            el.evaluate(expr, &vals(vec![("foo", foo)])),
            Value::String("default".into()),
        );
    }
    f.finish();
}

#[test]
fn null_coalescing_compile() {
    // PHP evals the compiled code and expects 'default'; we only check it compiles.
    let mut f = Fails::default();
    for (i, (expr, _)) in null_coalescing_rows().into_iter().enumerate() {
        let el = ExpressionLanguage::new();
        f.ok(&format!("#{i} {expr}"), el.compile(expr, &names(&["foo"])));
    }
    f.finish();
}

#[test]
fn null_coalescing_of_an_unknown_name_inside_an_operation() {
    let el = ExpressionLanguage::new();
    assert_eq!(
        el.evaluate("1 + bar ?? 2", &Values::new()).unwrap(),
        Value::Int(1)
    );
    // compiled form is PHP-eval only
    el.compile("1 + bar ?? 2", &[]).unwrap();
}

#[test]
fn null_coalescing_evaluate_fails_on_object_without_array_access() {
    let el = ExpressionLanguage::new();
    let err = el
        .evaluate(
            "foo[\"bar\"] ?? \"default\"",
            &vals(vec![("foo", std_obj(vec![]))]),
        )
        .unwrap_err();
    assert_eq!(err.kind(), "RuntimeException");
    assert_eq!(err.message(), "Unable to get an item of non-array \"foo\".");
}

// -------------------------------------------------------------- comments

#[test]
fn lint_allows_comments() {
    let rows = [
        "1 /* comment */ + 1",
        "1 /* /* comment with spaces */",
        "1 /** extra stars **/ + 1",
        "/* multi\nline */ 'foo'",
    ];
    let mut f = Fails::default();
    for expr in rows {
        let el = ExpressionLanguage::new();
        f.ok(expr, el.lint(expr, &[], 0));
    }
    f.finish();
}

#[test]
fn lint_throws_on_invalid_comments() {
    let rows = [
        "1 + no start */",
        "1 /* no closing",
        "1 /* double closing */ */",
    ];
    let mut f = Fails::default();
    for expr in rows {
        let el = ExpressionLanguage::new();
        match el.lint(expr, &[], 0) {
            Ok(()) => f.0.push(format!("[{expr}] expected SyntaxError, got Ok")),
            Err(e) => f.eq(expr, e.kind(), "SyntaxError"),
        }
    }
    f.finish();
}

#[test]
fn lint_doesnt_throw_on_valid_expression() {
    ExpressionLanguage::new().lint("1 + 1", &[], 0).unwrap();
}

#[test]
fn lint_throws_on_invalid_expression() {
    let err = ExpressionLanguage::new()
        .lint("node.", &names(&["node"]), 0)
        .unwrap_err();
    assert_eq!(err.kind(), "SyntaxError");
    assert_eq!(
        err.message(),
        "Unexpected end of expression around position 6 for expression `node.`."
    );
}

#[test]
fn lint_accepts_an_already_parsed_expression() {
    let el = ExpressionLanguage::new();
    let parsed = el.parse("1 + 1", &[], 0).unwrap();
    el.lint(&parsed, &[], 0).unwrap();
}

#[test]
fn lint_ignore_flags() {
    let el = ExpressionLanguage::new();
    assert!(el.lint("a + 1", &[], 0).is_err());
    el.lint("a + 1", &[], IGNORE_UNKNOWN_VARIABLES).unwrap();
    assert!(el.lint("unknown_fn(1)", &[], 0).is_err());
    el.lint("unknown_fn(1)", &[], IGNORE_UNKNOWN_FUNCTIONS)
        .unwrap();
}

#[test]
fn comments_ignored() {
    let el = ExpressionLanguage::new();
    assert_eq!(
        el.evaluate("1 /* foo */ + 2", &Values::new()).unwrap(),
        Value::Int(3)
    );
    assert_eq!(el.compile("1 /* foo */ + 2", &[]).unwrap(), "(1 + 2)");
}

// ------------------------------------------------------- flags and misc

#[test]
fn parse_does_not_reuse_an_expression_parsed_with_other_flags() {
    let el = ExpressionLanguage::new();
    el.parse("a + 1", &[], IGNORE_UNKNOWN_VARIABLES).unwrap();

    let err = el.parse("a + 1", &[], 0).unwrap_err();
    assert_eq!(err.kind(), "SyntaxError");
    assert_eq!(
        err.message(),
        "Variable \"a\" is not valid around position 1 for expression `a + 1`."
    );
}

#[test]
fn count_function() {
    let el = ExpressionLanguage::new();
    assert_eq!(
        el.evaluate("count([1, 2, 3])", &Values::new()).unwrap(),
        Value::Int(3)
    );
    assert_eq!(
        el.evaluate("count([])", &Values::new()).unwrap(),
        Value::Int(0)
    );
}

#[test]
fn evaluate_throws_an_exception_of_the_component() {
    // (constant / enum rows are not ported)
    let rows: Vec<(&str, Vec<(&str, Value)>, &str)> = vec![
        ("1 +", vec![], "SyntaxError"),
        ("foo", vec![], "SyntaxError"),
        (
            "\"a\" matches foo",
            vec![("foo", "not a regexp".into())],
            "SyntaxError",
        ),
        ("foo.bar", vec![("foo", Value::Null)], "RuntimeException"),
        ("foo.bar()", vec![("foo", Value::Null)], "RuntimeException"),
        (
            "foo.bar()",
            vec![("foo", std_obj(vec![]))],
            "RuntimeException",
        ),
        (
            "foo[\"bar\"]",
            vec![("foo", Value::Null)],
            "RuntimeException",
        ),
        ("1 / 0", vec![], "DivisionByZeroError"),
        ("1 % 0", vec![], "DivisionByZeroError"),
    ];
    let mut f = Fails::default();
    for (expr, values, kind) in rows {
        let el = ExpressionLanguage::new();
        f.error(expr, el.evaluate(expr, &vals(values)), kind, None);
    }
    f.finish();
}

#[test]
fn dumped_expression_evaluates_the_same() {
    let expressions = [
        "(m ?? a) ~ \"s\"",
        "(m ?? f) ? 1 : 2",
        "-(n ?? 3)",
        "(n ?? a) * 2 + b",
        "(n ?? obj).foo",
        "max(n ?? a, (n ?? b) * 2)",
        "n ?? a ?? b",
        "obj?.foo ?? n",
        "(null)?.foo ?? m",
        "a - (b - a) * -(a ** b ** 2)",
        "not (f or a > b) and a in [1, 2]",
        "(f ? a : b) ~ (f ?: m)",
        "{(m ~ \"k\"): [a, -b], \"x\": obj.foo}[\"vk\"][1]",
        "\"a\\tb\\nc\\rd\\ve\\ff\" ~ m",
        "0.30000000000000004 - 0.3",
        "1e3 === 1000",
    ];
    let make_values = || {
        vals(vec![
            ("a", 1.into()),
            ("b", 2.into()),
            ("m", "v".into()),
            ("n", Value::Null),
            ("f", false.into()),
            ("obj", std_obj(vec![("foo", "bar".into())])),
        ])
    };
    let keys = names(&["a", "b", "m", "n", "f", "obj"]);

    let mut f = Fails::default();
    for expr in expressions {
        let el = ExpressionLanguage::new();
        let values = make_values();
        let parsed = match el.parse(expr, &keys, 0) {
            Ok(p) => p,
            Err(e) => {
                f.0.push(format!("[{expr}] parse failed: {}", e.message()));
                continue;
            }
        };
        let dump = parsed.nodes().dump();
        let direct = el.evaluate(expr, &values);
        let dumped = el.evaluate(dump.as_str(), &values);
        match (direct, dumped) {
            (Ok(a), Ok(b)) => f.eq(&format!("{expr} (dump: {dump})"), b, a),
            (a, b) => f.0.push(format!(
                "[{expr}] evaluate failed: direct={a:?} dumped({dump})={b:?}"
            )),
        }
        match el.parse(dump.as_str(), &keys, 0) {
            Ok(p2) => f.eq(
                &format!("{expr} (re-dump)"),
                p2.nodes().dump(),
                dump.clone(),
            ),
            Err(e) => f.0.push(format!(
                "[{expr}] re-parse of dump `{dump}` failed: {}",
                e.message()
            )),
        }
    }
    f.finish();
}

// ---------------------------------------------------- ExpressionFunction

#[test]
fn expression_function_simple_is_from_php() {
    // PHP: fromPhp('strtoupper') compiles to `\strtoupper(args)`. The "function does
    // not exist" / "namespaced" InvalidArgumentException tests have no Rust
    // counterpart (there is no runtime lookup of PHP functions).
    let f = ExpressionFunction::simple("strtoupper", |a: &[Value]| Ok(a[0].clone()));
    assert_eq!(f.name(), "strtoupper");
    assert_eq!(
        (f.compiler())(&["\"a\"".to_owned(), "1".to_owned()]),
        "\\strtoupper(\"a\", 1)"
    );
    assert_eq!(
        (f.evaluator())(&Values::new(), &[Value::Int(5)]).unwrap(),
        Value::Int(5)
    );
}

#[test]
fn expression_function_custom_functions() {
    let mut el = ExpressionLanguage::new();
    el.add_function(ExpressionFunction::new(
        "double",
        |a: &[String]| format!("double({})", a.join(", ")),
        |_: &Values, a: &[Value]| ops::mul(&a[0], &Value::Int(2)),
    ))
    .unwrap();
    assert_eq!(
        el.evaluate("double(4)", &Values::new()).unwrap(),
        Value::Int(8)
    );
    assert_eq!(
        el.evaluate("double(1.5)", &Values::new()).unwrap(),
        Value::Float(3.0)
    );
    assert_eq!(el.compile("double(4, 5)", &[]).unwrap(), "double(4, 5)");
}

#[test]
fn evaluator_receives_the_variables() {
    let mut el = ExpressionLanguage::new();
    el.register(
        "get",
        |a: &[String]| format!("$values[{}]", a[0]),
        |values: &Values, a: &[Value]| {
            Ok(values
                .get(a[0].as_str().unwrap())
                .cloned()
                .unwrap_or(Value::Null))
        },
    )
    .unwrap();
    let v = vals(vec![("x", 42.into())]);
    assert_eq!(el.evaluate("get('x')", &v).unwrap(), Value::Int(42));
}

// -------------------------------------------- Expression / ParsedExpression

#[test]
fn expression_is_a_string_wrapper() {
    // PHP tests serialization only; here we check the string form and usage.
    let expression = Expression::new("kernel.boot()");
    assert_eq!(expression.to_string(), "kernel.boot()");
    assert_eq!(expression.clone(), expression);

    let el = ExpressionLanguage::new();
    assert_eq!(
        el.evaluate(&Expression::new("1 + 1"), &Values::new())
            .unwrap(),
        Value::Int(2)
    );
    assert_eq!(
        el.compile(&Expression::new("1 + 1"), &[]).unwrap(),
        "(1 + 1)"
    );
}

#[test]
fn parsed_expression_is_cloneable_and_evaluable() {
    let expression = ParsedExpression::new("25", Node::constant("25"));
    assert_eq!(expression.to_string(), "25");
    let cloned = expression.clone();
    assert_eq!(cloned.to_string(), "25");
    assert_eq!(expression.nodes().dump(), cloned.nodes().dump());

    let el = ExpressionLanguage::new();
    assert_eq!(
        el.evaluate(&expression, &Values::new()).unwrap(),
        Value::String("25".into())
    );
}

// ------------------------------------------- cross-checks from the TS port

#[test]
fn count_cross_checks() {
    let el = ExpressionLanguage::new();
    let none = Values::new();
    let mut f = Fails::default();
    for (expr, expected) in [
        ("count({a: 1, b: 2})", 2),
        ("count([[1, 2], {a: [3]}, 4])", 3),
        // PHP count($x, COUNT_RECURSIVE)
        ("count([[1, 2], {a: [3]}, 4], 1)", 7),
    ] {
        f.value(expr, el.evaluate(expr, &none), Value::Int(expected));
    }
    for (expr, ty) in [
        ("count(null)", "null"),
        ("count(1)", "int"),
        ("count(\"abc\")", "string"),
    ] {
        f.error(
            expr,
            el.evaluate(expr, &none),
            "TypeError",
            Some(&format!(
                "count(): Argument #1 ($value) must be of type Countable|array, {ty} given"
            )),
        );
    }
    f.finish();
}

#[test]
fn count_can_be_overridden_by_a_provider() {
    struct P;
    impl ExpressionFunctionProvider for P {
        fn functions(&self) -> Vec<ExpressionFunction> {
            vec![ExpressionFunction::new(
                "count",
                |_: &[String]| "42".to_owned(),
                |_: &Values, _: &[Value]| Ok(Value::Int(42)),
            )]
        }
    }
    let el = ExpressionLanguage::with_providers(&[&P]).unwrap();
    assert_eq!(
        el.evaluate("count([1])", &Values::new()).unwrap(),
        Value::Int(42)
    );
}

#[test]
fn min_max_cross_checks() {
    let el = ExpressionLanguage::new();
    let v = vals(vec![("list", Value::list([3.into(), 1.into(), 2.into()]))]);
    let mut f = Fails::default();
    for (expr, expected) in [
        ("min([3, 1, 2])", 1),
        ("max([3, 1, 2])", 3),
        ("min(3, 1, 2)", 1),
        ("max(3, 1, 2)", 3),
        ("min(list)", 1),
        ("max(list)", 3),
        ("min(1..200000)", 1),
        ("max(1..200000)", 200000),
    ] {
        f.value(expr, el.evaluate(expr, &v), Value::Int(expected));
    }
    for (expr, kind, msg) in [
        (
            "min()",
            "TypeError",
            "min() expects at least 1 argument, 0 given",
        ),
        (
            "max()",
            "TypeError",
            "max() expects at least 1 argument, 0 given",
        ),
        (
            "min([])",
            "ValueError",
            "min(): Argument #1 ($value) must contain at least one element",
        ),
        (
            "max([])",
            "ValueError",
            "max(): Argument #1 ($value) must contain at least one element",
        ),
    ] {
        f.error(expr, el.evaluate(expr, &v), kind, Some(msg));
    }
    f.finish();
}

#[test]
fn word_operator_boundary() {
    let el = ExpressionLanguage::new();
    let none = Values::new();
    let mut f = Fails::default();
    f.value(
        "true and(false)",
        el.evaluate("true and(false)", &none),
        Value::Bool(false),
    );
    f.value(
        "false or(true)",
        el.evaluate("false or(true)", &none),
        Value::Bool(true),
    );
    f.value(
        "not(true)",
        el.evaluate("not(true)", &none),
        Value::Bool(false),
    );
    f.value(
        "notable",
        el.evaluate("notable", &vals(vec![("notable", true.into())])),
        Value::Bool(true),
    );
    f.finish();
}

#[test]
fn unary_plus_converts_to_number() {
    let el = ExpressionLanguage::new();
    assert_eq!(
        el.evaluate("+x", &vals(vec![("x", "5".into())])).unwrap(),
        Value::Int(5)
    );
}

#[test]
fn null_safe_chain_is_not_carried_over_between_evaluations() {
    let el = ExpressionLanguage::new();
    let ev = |foo: Value| el.evaluate("foo?.bar.baz", &vals(vec![("foo", foo)]));
    assert_eq!(ev(Value::Null).unwrap(), Value::Null);
    let err = ev(std_obj(vec![("bar", Value::Null)])).unwrap_err();
    assert_eq!(
        err.message(),
        "Unable to get property \"baz\" of non-object \"foo?.bar\"."
    );
    assert_eq!(
        ev(std_obj(vec![("bar", std_obj(vec![("baz", 1.into())]))])).unwrap(),
        Value::Int(1)
    );
    assert_eq!(ev(Value::Null).unwrap(), Value::Null);

    // method call on a null link
    let err = el
        .evaluate(
            "foo?.bar.baz()",
            &vals(vec![("foo", std_obj(vec![("bar", Value::Null)]))]),
        )
        .unwrap_err();
    assert_eq!(err.kind(), "RuntimeException");
    assert_eq!(
        err.message(),
        "Unable to call method \"baz\" of non-object \"foo?.bar\"."
    );
}

#[test]
fn property_of_scalar_without_null_coalescing_throws() {
    let el = ExpressionLanguage::new();
    let err = el
        .evaluate("foo.bar", &vals(vec![("foo", 5.into())]))
        .unwrap_err();
    assert_eq!(err.kind(), "RuntimeException");
    assert_eq!(
        err.message(),
        "Unable to get property \"bar\" of non-object \"foo\"."
    );
}

#[test]
fn range_and_in_operators() {
    let el = ExpressionLanguage::new();
    let none = Values::new();
    let mut f = Fails::default();
    for (expr, expected) in [
        ("1..3", Value::list([1.into(), 2.into(), 3.into()])),
        ("3..1", Value::list([3.into(), 2.into(), 1.into()])),
        // PHP >= 8.3: two single-byte strings make a character range, even digits
        (
            "\"1\"..\"3\"",
            Value::list(["1".into(), "2".into(), "3".into()]),
        ),
        (
            "\"10\"..\"12\"",
            Value::list([10.into(), 11.into(), 12.into()]),
        ),
        (
            "\"a\"..\"c\"",
            Value::list(["a".into(), "b".into(), "c".into()]),
        ),
        ("1 in {a: 1}", Value::Bool(true)),
        ("2 not in {a: 1}", Value::Bool(true)),
        ("1 in [1, 2]", Value::Bool(true)),
    ] {
        f.value(expr, el.evaluate(expr, &none), expected);
    }
    f.finish();
}
