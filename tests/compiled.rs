//! Port of Symfony's `Tests/CompiledExpressionLanguageTest.php`.
//!
//! Deviations (see `expression_language::compiled`):
//!  - the compiled PHP file is an in-memory `CompiledExpressions` value
//!    (`precompile`); `dump_compiled` returns the PHP text, checked against
//!    the output of real PHP below.
//!  - a pre-registered expression is evaluated from its parsed nodes with the
//!    registered evaluators, so the `twice` evaluator really doubles (in PHP
//!    it throws because the compiled code never calls it).
//!  - "errors of the compiled code are not caught twice" / deprecation tests:
//!    there is no generated code that could fail differently from the nodes.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::compiled::{CompiledExpressionLanguage, CompiledExpressions};
use expression_language::*;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

fn vals<const N: usize>(items: [(&str, Value); N]) -> Values {
    items.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn names(items: &[&str]) -> Vec<Name> {
    items.iter().map(|n| Name::new(*n)).collect()
}

fn expression_language() -> ExpressionLanguage {
    let mut el = ExpressionLanguage::new();
    el.add_function(ExpressionFunction::new(
        "twice",
        |args| format!("({} * 2)", args[0]),
        |_, args| match &args[0] {
            Value::Int(i) => Ok(Value::Int(i * 2)),
            other => panic!("twice() expects an int, got {:?}", other),
        },
    ))
    .unwrap();
    el.add_function(ExpressionFunction::new_fallible(
        "evaluated",
        |_| Err(Error::Runtime("Cannot be compiled.".into())),
        |_, _| Ok(s("evaluated")),
    ))
    .unwrap();
    el.add_function(ExpressionFunction::new(
        "self",
        |_| "$this".to_owned(),
        |_, _| Ok(s("evaluated")),
    ))
    .unwrap();
    el.add_function(ExpressionFunction::new_fallible(
        "arg",
        |_| Err(Error::Runtime("Cannot be compiled.".into())),
        |values, args| {
            Ok(values
                .get(args[0].as_str().unwrap())
                .cloned()
                .unwrap_or(Value::Null))
        },
    ))
    .unwrap();
    el.add_function(ExpressionFunction::new(
        "lower",
        |args| format!("\\strtolower({})", args.join(", ")),
        |_, args| {
            Ok(match &args[0] {
                Value::String(v) => s(&v.to_lowercase()),
                _ => s(""),
            })
        },
    ))
    .unwrap();
    el
}

fn precompile(expressions: &[&str]) -> CompiledExpressions {
    CompiledExpressionLanguage::new(expression_language()).precompile(expressions.iter().copied())
}

fn create_language(compiled: Option<CompiledExpressions>) -> CompiledExpressionLanguage {
    match compiled {
        Some(c) => CompiledExpressionLanguage::with_compiled(expression_language(), c),
        None => CompiledExpressionLanguage::new(expression_language()),
    }
}

fn object() -> Value {
    DynObject::new("class@anonymous")
        .property("count", 3)
        .method("add", |args| Ok(Value::Int(3 + args[0].as_int().unwrap())))
        .into_value()
}

#[test]
fn evaluate_compiled_expression() {
    let cases: Vec<(&str, Values, Value)> = vec![
        (
            "twice(a) + b",
            vals([("a", 1.into()), ("b", 2.into())]),
            4.into(),
        ),
        ("twice(this.count)", vals([("this", object())]), 6.into()),
        ("twice(this.add(1))", vals([("this", object())]), 8.into()),
        ("twice(missing ?? 4)", vals([]), 8.into()),
        (
            "twice(list[1])",
            vals([("list", Value::list([1.into(), 5.into()]))]),
            10.into(),
        ),
        (
            "twice(foo?.count ?? 1)",
            vals([("foo", Value::Null)]),
            2.into(),
        ),
        (
            "twice(count(list))",
            vals([("list", Value::list([1.into(), 5.into()]))]),
            4.into(),
        ),
        (
            "twice(a) ~ values",
            vals([("a", 1.into()), ("values", s("c"))]),
            s("2c"),
        ),
        ("twice(1) ~ evaluated()", vals([]), s("2evaluated")),
        (
            "twice(arg(\"a\")) ~ values ~ functions",
            vals([("a", 2.into()), ("values", s("b")), ("functions", s("c"))]),
            s("4bc"),
        ),
    ];
    for (expression, values, expected) in cases {
        let language = create_language(Some(precompile(&[expression])));
        assert!(language.compiled().contains(expression), "{}", expression);
        assert_eq!(
            language.evaluate(expression, &values).unwrap(),
            expected,
            "{}",
            expression
        );
    }
}

#[test]
fn evaluate_compiled_expression_fails_like_the_evaluated_one() {
    let language = create_language(Some(precompile(&["not foo.locked", "foo[\"locked\"]"])));
    let values = vals([("foo", Value::Null)]);

    let error = language.evaluate("not foo.locked", &values).unwrap_err();
    assert!(matches!(error, Error::Runtime(_)));
    assert_eq!(
        error.message(),
        "Unable to get property \"locked\" of non-object \"foo\"."
    );

    let error = language.evaluate("foo[\"locked\"]", &values).unwrap_err();
    assert!(matches!(error, Error::Runtime(_)));
    assert_eq!(
        error.message(),
        "Unable to get an item of non-array \"foo\"."
    );
}

#[test]
fn evaluate_compiled_expression_does_not_call_methods_and_functions_twice() {
    let expressions = ["counter.tick() * 2", "arg(\"counter\").tick() * 2"];
    let language = create_language(Some(precompile(&expressions)));
    for expression in expressions {
        let calls = Arc::new(AtomicI64::new(0));
        let counter = {
            let calls = calls.clone();
            DynObject::new("class@anonymous")
                .method("tick", move |_| {
                    Ok(if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                        s("a")
                    } else {
                        Value::Int(3)
                    })
                })
                .into_value()
        };
        let error = language
            .evaluate(expression, &vals([("counter", counter)]))
            .unwrap_err();
        assert!(matches!(error, Error::Type(_)), "{}", expression);
        assert_eq!(error.message(), "Unsupported operand types: string * int");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "{}", expression);
    }
}

#[test]
fn evaluate_compiled_expression_with_null_argument() {
    // PHP also checks that strtolower(null) reports a deprecation without throwing
    let language = create_language(Some(precompile(&["lower(foo)"])));
    assert_eq!(
        language
            .evaluate("lower(foo)", &vals([("foo", Value::Null)]))
            .unwrap(),
        s("")
    );
}

#[test]
fn evaluate_compiled_expression_does_not_catch_errors_of_the_code() {
    let language = create_language(Some(precompile(&["foo.lock()"])));
    let calls = Arc::new(AtomicI64::new(0));
    let foo = {
        let calls = calls.clone();
        DynObject::new("class@anonymous")
            .method("lock", move |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                Err(Error::Logic("Already locked.".into()))
            })
            .into_value()
    };
    let error = language
        .evaluate("foo.lock()", &vals([("foo", foo)]))
        .unwrap_err();
    assert_eq!(error, Error::Logic("Already locked.".into()));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn evaluate_compiled_expression_with_missing_variable() {
    let language = create_language(Some(precompile(&["twice(a)"])));
    let error = language
        .evaluate("twice(a)", &vals([("b", 1.into())]))
        .unwrap_err();
    assert!(matches!(error, Error::Syntax(_)));
    assert_eq!(
        error.message(),
        "Variable \"a\" is not valid around position 7 for expression `twice(a)`. Did you mean \"b\"?"
    );
}

#[test]
fn lint_compiled_expression() {
    let cases: Vec<(&str, Vec<&str>, u32)> = vec![
        ("a + b", vec!["a", "b"], 0),
        ("a + b", vec!["a"], 0),
        ("b + a + b", vec![], 0),
        ("a ?? 1", vec![], 0),
        ("a ?? b", vec!["c"], 0),
        ("a ?? 1 + a", vec![], 0),
        ("a ?? b + a", vec![], 0),
        ("a ?? b + a", vec!["b"], 0),
        ("a.b ?? 1", vec![], 0),
        ("a + b", vec![], IGNORE_UNKNOWN_VARIABLES),
        ("twice(a)", vec!["a"], IGNORE_UNKNOWN_FUNCTIONS),
        ("this.count", vec!["this"], 0),
        ("this.count", vec!["thus"], 0),
        ("a", vec!["a"], 0),
        // "Did you mean" proposals
        ("foo + bar", vec!["fo", "bar"], 0),
        ("foo", vec!["completely_different"], 0),
    ];
    let plain = create_language(None);
    for (expression, variables, flags) in cases {
        let names = names(&variables);
        let compiled = create_language(Some(precompile(&[expression])));
        assert!(compiled.compiled().contains(expression));
        let expected = plain.lint(expression, &names, flags);
        let actual = compiled.lint(expression, &names, flags);
        assert_eq!(expected, actual, "{} {:?} {}", expression, variables, flags);
    }
}

#[test]
fn lint_reports_the_variable_first_read_without_null_coalescing() {
    let language = create_language(Some(precompile(&["foo + bar", "a ?? b + a"])));
    assert_eq!(
        language.lint("foo + bar", &names(&["fo"]), 0).unwrap_err().message(),
        "Variable \"foo\" is not valid around position 1 for expression `foo + bar`. Did you mean \"fo\"?"
    );
    assert_eq!(
        language
            .lint("a ?? b + a", &names(&[]), 0)
            .unwrap_err()
            .message(),
        "Variable \"b\" is not valid around position 6 for expression `a ?? b + a`."
    );
}

#[test]
fn lint_does_not_parse_compiled_expressions() {
    let compiled = precompile(&["twice(a)"]);
    CompiledExpressionLanguage::with_compiled(ExpressionLanguage::new(), compiled)
        .lint("twice(a)", &names(&["a"]), 0)
        .unwrap();

    let error = ExpressionLanguage::new()
        .lint("twice(a)", &names(&["a"]), 0)
        .unwrap_err();
    assert!(matches!(error, Error::Syntax(_)));
    assert_eq!(
        error.message(),
        "The function \"twice\" does not exist around position 1 for expression `twice(a)`."
    );
}

#[test]
fn lint_of_a_parsed_expression_uses_the_decorated_language() {
    let language = create_language(Some(precompile(&["a + b"])));
    let parsed = language.parse("a + b", &names(&["a", "b"]), 0).unwrap();
    language.lint(&parsed, &names(&[]), 0).unwrap();
}

#[test]
fn dump_compiled_skips_expressions_that_cannot_be_compiled() {
    let compiled = precompile(&["twice(", "evaluated()", "self()", "twice(1)"]);
    let code = compiled.php_code();

    assert!(code.contains("'evaluated()'"));
    assert!(!code.contains("'self()'"));
    assert!(code.contains("'twice(1)'"));

    let language = create_language(Some(compiled));
    assert_eq!(
        language.evaluate("evaluated()", &vals([])).unwrap(),
        s("evaluated")
    );
    assert_eq!(
        language.evaluate("self()", &vals([])).unwrap(),
        s("evaluated")
    );
    assert_eq!(language.evaluate("twice(1)", &vals([])).unwrap(), 2.into());
    assert!(matches!(
        language.evaluate("twice(", &vals([])),
        Err(Error::Syntax(_))
    ));
}

#[test]
fn compiled_expressions_can_be_used_twice() {
    let compiled = precompile(&["twice(2)"]);
    for _ in 0..2 {
        let language = create_language(Some(compiled.clone()));
        assert_eq!(language.evaluate("twice(2)", &vals([])).unwrap(), 4.into());
    }
}

#[test]
fn compiled_expressions_of_another_dump_fail_like_the_evaluated_one() {
    let compiled = precompile(&["not bar.locked"]);
    let other = precompile(&["not bar.locked"]);

    let bar = DynObject::new("class@anonymous")
        .property("locked", true)
        .into_value();
    assert_eq!(
        create_language(Some(compiled))
            .evaluate("not bar.locked", &vals([("bar", bar)]))
            .unwrap(),
        Value::Bool(false)
    );

    let error = create_language(Some(other))
        .evaluate("not bar.locked", &vals([("bar", Value::Null)]))
        .unwrap_err();
    assert!(matches!(error, Error::Runtime(_)));
    assert_eq!(
        error.message(),
        "Unable to get property \"locked\" of non-object \"bar\"."
    );
}

#[test]
fn missing_compiled_expressions() {
    // PHP: a missing compiled expressions file
    let language = CompiledExpressionLanguage::new(ExpressionLanguage::new());
    assert_eq!(language.evaluate("1 + 1", &vals([])).unwrap(), 2.into());
}

#[test]
fn evaluate_does_not_initialize_the_decorated_expression_language() {
    let language = create_language(Some(precompile(&["a + 1"])));
    assert_eq!(
        language
            .evaluate("a + 1", &vals([("a", 2.into())]))
            .unwrap(),
        3.into()
    );
    // the expression was not parsed by the decorated language
    assert_eq!(language.inner().cache().len(), 0);

    // while an expression that was not pre-registered is
    language
        .evaluate("a + 2", &vals([("a", 2.into())]))
        .unwrap();
    assert_eq!(language.inner().cache().len(), 1);
}

#[test]
fn delegates_to_the_decorated_expression_language() {
    let mut language = CompiledExpressionLanguage::new(ExpressionLanguage::new());
    language
        .add_function(ExpressionFunction::new(
            "triple",
            |args| format!("({} * 3)", args[0]),
            |_, args| Ok(Value::Int(args[0].as_int().unwrap() * 3)),
        ))
        .unwrap();
    language
        .register(
            "quad",
            |args| format!("({} * 4)", args[0]),
            |_, args| Ok(Value::Int(args[0].as_int().unwrap() * 4)),
        )
        .unwrap();

    assert_eq!(language.evaluate("triple(2)", &vals([])).unwrap(), 6.into());
    assert_eq!(language.evaluate("quad(2)", &vals([])).unwrap(), 8.into());
    assert_eq!(language.compile("triple(2)", &[]).unwrap(), "(2 * 3)");

    let parsed = language.parse("triple(a)", &names(&["a"]), 0).unwrap();
    let expected = language
        .inner()
        .parse("triple(a)", &names(&["a"]), 0)
        .unwrap();
    assert_eq!(parsed.nodes().tree(), expected.nodes().tree());
    assert_eq!(parsed.to_string(), "triple(a)");
}

#[test]
fn register_provider_is_delegated() {
    struct Provider;
    impl ExpressionFunctionProvider for Provider {
        fn functions(&self) -> Vec<ExpressionFunction> {
            vec![ExpressionFunction::new(
                "five",
                |_| "5".to_owned(),
                |_, _| Ok(Value::Int(5)),
            )]
        }
    }
    let mut language = CompiledExpressionLanguage::new(ExpressionLanguage::new());
    language.register_provider(&Provider).unwrap();
    assert_eq!(language.evaluate("five()", &vals([])).unwrap(), 5.into());
}

// ----------------------------------------------------------------------
// dump_compiled: the output of Symfony's dumpCompiled() on real PHP 8.5
// ----------------------------------------------------------------------

fn dump(expressions: &[&str]) -> String {
    CompiledExpressionLanguage::new(expression_language())
        .dump_compiled(expressions.iter().copied())
}

#[test]
fn dump_compiled_matches_symfony() {
    assert_eq!(
        dump(&["twice(a) + b"]),
        "<?php

// This file has been auto-generated by the Symfony ExpressionLanguage component.

namespace ExpressionLanguage6c2d36dfb074e162;

if (!\\class_exists(CompiledExpressions::class, false)) {
    final class CompiledExpressions
    {
        public static function e0(array $values): mixed
        {
            $a = $values['a'] ?? null;
            $b = $values['b'] ?? null;

            return (($a * 2) + $b);
        }
    }
}

return [
    'twice(a) + b' => ['ExpressionLanguage6c2d36dfb074e162\\\\CompiledExpressions::e0', ['a' => 7, 'b' => 12], false, true],
];
"
    );
}

#[test]
fn dump_compiled_of_nothing_is_an_empty_array() {
    assert_eq!(dump(&[]), "<?php\n\nreturn [];\n");
    assert_eq!(dump(&["twice("]), "<?php\n\nreturn [];\n");
    assert!(precompile(&[]).is_empty());
}

#[test]
fn dump_compiled_renames_this_and_functions_placeholders() {
    // `this` cannot be a PHP parameter: renamed to `this_` (or `this__`...)
    let code = dump(&["this ~ this_"]);
    assert!(
        code.contains("$this__ = $values['this'] ?? null;"),
        "{}",
        code
    );
    assert!(
        code.contains("$this_ = $values['this_'] ?? null;"),
        "{}",
        code
    );
    assert!(
        code.contains("['this' => 1, 'this_' => 8], false, false],"),
        "{}",
        code
    );

    // a function whose compiler panics is called through its evaluator
    let code = dump(&["twice(arg(\"a\")) ~ values ~ functions"]);
    assert!(
        code.contains("public static function e0(array $values_, array $functions_): mixed"),
        "{}",
        code
    );
    assert!(
        code.contains("return ((($functions_['arg']['evaluator']($values_, \"a\") * 2) . $values) . $functions);"),
        "{}",
        code
    );
    assert!(
        code.contains("['values' => 19, 'functions' => 28], true, true],"),
        "{}",
        code
    );

    // `$this` in a compiled function: left out
    assert!(!dump(&["self()"]).contains("self()"));
}

#[test]
fn dump_compiled_integer_like_expressions_are_integer_keys() {
    let code = dump(&["1", "12"]);
    assert!(code.contains("\n    1 => ["), "{}", code);
    assert!(code.contains("\n    12 => ["), "{}", code);
}

#[test]
fn dump_compiled_skips_duplicates_and_records_variables_sorted() {
    let compiled = precompile(&["b + a", "b + a", "a ?? c + d"]);
    assert_eq!(compiled.len(), 2);
    assert_eq!(
        compiled.expressions().collect::<Vec<_>>(),
        ["b + a", "a ?? c + d"]
    );
    let entry = compiled.get("b + a").unwrap();
    assert_eq!(
        entry
            .variables()
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect::<Vec<_>>(),
        [("b", Some(1)), ("a", Some(5))]
    );
    assert!(!entry.has_calls());
    assert!(!entry.uses_functions());
    let entry = compiled.get("a ?? c + d").unwrap();
    // sorted by position, the variables guarded by "??" last
    assert_eq!(
        entry
            .variables()
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect::<Vec<_>>(),
        [("c", Some(6)), ("d", Some(10)), ("a", None)]
    );
    assert!(entry.method().ends_with("\\CompiledExpressions::e1"));
}
