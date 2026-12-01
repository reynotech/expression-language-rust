//! Literal port of the TypeScript package's `providers.test.ts`.
//!
//! JavaScript has a single `number` type, so `toBe(5)` / `toEqual(...)` are
//! compared numerically (`Int(5)` == `Float(5.0)`); everything else follows the
//! TypeScript expectations value for value.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::providers::{ArrayProvider, DateProvider, MathProvider, StringProvider};
use expression_language::*;

/// `expect(actual).toEqual(expected)` with JavaScript semantics.
fn js_equal(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::Int(a), Value::Float(b)) | (Value::Float(b), Value::Int(a)) => *a as f64 == *b,
        (Value::Float(a), Value::Float(b)) => a == b,
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len()
                && b.iter()
                    .all(|(k, v)| a.get(k).is_some_and(|x| js_equal(x, v)))
        }
        (a, b) => a == b,
    }
}

fn assert_to_equal(actual: &Value, expected: &Value) {
    assert!(
        js_equal(actual, expected),
        "expected {expected:?}, got {actual:?}"
    );
}

fn providers() -> Vec<Box<dyn ExpressionFunctionProvider>> {
    vec![
        Box::new(MathProvider),
        Box::new(StringProvider),
        Box::new(ArrayProvider),
        Box::new(DateProvider),
    ]
}

fn invoke(provider: &dyn ExpressionFunctionProvider, name: &str, args: Vec<Value>) -> Value {
    let function = provider
        .functions()
        .into_iter()
        .find(|f| f.name() == name)
        .unwrap_or_else(|| panic!("Provider does not expose {name}()."));
    (function.evaluator())(&Values::new(), &args).unwrap_or_else(|e| panic!("{name}() failed: {e}"))
}

fn s(v: &str) -> Value {
    Value::String(v.into())
}
fn i(v: i64) -> Value {
    Value::Int(v)
}
fn f(v: f64) -> Value {
    Value::Float(v)
}
fn list(items: Vec<Value>) -> Value {
    Value::list(items)
}
fn obj(pairs: Vec<(&str, Value)>) -> Value {
    Value::hash(pairs)
}
fn int_obj(pairs: Vec<(i64, Value)>) -> Value {
    Value::hash(pairs.into_iter().map(|(k, v)| (Key::Int(k), v)))
}

fn el() -> ExpressionLanguage {
    el_with(Dialect::Js)
}

fn el_with(dialect: Dialect) -> ExpressionLanguage {
    let mut el = ExpressionLanguage::with_dialect(dialect);
    for provider in [
        &MathProvider as &dyn ExpressionFunctionProvider,
        &StringProvider,
        &ArrayProvider,
        &DateProvider,
    ] {
        el.register_provider(provider).unwrap();
    }
    el
}

mod providers {
    use super::*;

    #[test]
    fn expose_the_documented_locutus_function_sets() {
        let names: Vec<Vec<String>> = providers()
            .iter()
            .map(|p| p.functions().iter().map(|f| f.name().to_owned()).collect())
            .collect();
        let expected: Vec<Vec<&str>> = vec![
            vec!["abs", "ceil", "floor", "round", "sqrt", "pow"],
            vec![
                "strtolower",
                "strtoupper",
                "strlen",
                "trim",
                "ltrim",
                "rtrim",
                "ucfirst",
                "lcfirst",
                "ucwords",
                "strrev",
                "explode",
                "str_replace",
                "substr",
            ],
            vec![
                "count",
                "implode",
                "array_keys",
                "array_values",
                "array_merge",
                "array_reverse",
                "array_unique",
                "array_sum",
                "in_array",
                "array_intersect",
                "array_slice",
            ],
            vec![
                "checkdate",
                "date",
                "date_parse",
                "gmdate",
                "gmmktime",
                "mktime",
                "strtotime",
                "time",
            ],
        ];
        assert_eq!(names, expected);
    }

    #[test]
    fn register_evaluate_and_compile_through_expression_language() {
        let el = el();
        let none = Values::new();
        assert_to_equal(&el.evaluate("round(-1.5)", &none).unwrap(), &i(-2));
        assert_eq!(
            el.evaluate(
                r#"strtoupper(implode("", array_reverse(["a", "b"])))"#,
                &none
            )
            .unwrap(),
            s("BA")
        );
        assert_to_equal(
            &el.evaluate(r#"array_unique([1, "1", 2])"#, &none).unwrap(),
            &int_obj(vec![(0, i(1)), (2, i(2))]),
        );
        assert_eq!(el.evaluate(r#"gmdate("Y", 0)"#, &none).unwrap(), s("1970"));
    }

    /// The literal TypeScript assertion. `compile()` emits PHP source here
    /// (`round($value)`), never JavaScript identifiers, and the original then
    /// evaluates the output with `new Function('round', 'value', ...)`.
    #[test]
    fn register_evaluate_and_compile_through_expression_language_js_compile() {
        let el = el();
        let compiled = el.compile("round(value)", &["value".into()]).unwrap();
        assert_eq!(compiled, "round(value)");
    }

    /// Same intent as the JavaScript run of the compiled code: the compiled
    /// call is `round(<compiled argument>)` and evaluating it gives -2.
    #[test]
    fn register_evaluate_and_compile_through_expression_language_php_compile() {
        let el = el_with(Dialect::Php);
        let compiled = el.compile("round(value)", &["value".into()]).unwrap();
        assert_eq!(compiled, "round($value)");
        let mut values = Values::new();
        values.insert("value".into(), f(-1.5));
        assert_to_equal(&el.evaluate("round(value)", &values).unwrap(), &i(-2));
    }
}

mod provider_forwarding_contracts {
    use super::*;

    #[test]
    fn every_registered_compiler_emits_its_function_call() {
        for provider in providers() {
            for function in provider.functions() {
                let name = function.name();
                assert_eq!(
                    (function.compiler())(&["value".to_owned()]),
                    format!("{name}(value)")
                );
            }
        }
    }

    #[test]
    fn every_math_provider_evaluator_delegates_to_locutus() {
        let cases: Vec<(&str, Vec<Value>, Value)> = vec![
            ("abs", vec![i(-5)], i(5)),
            ("ceil", vec![f(3.2)], i(4)),
            ("floor", vec![f(3.8)], i(3)),
            ("round", vec![f(-1.5)], i(-2)),
            ("sqrt", vec![i(9)], i(3)),
            ("pow", vec![i(2), i(10)], i(1024)),
        ];
        let providers = providers();
        for (name, args, expected) in cases {
            assert_to_equal(&invoke(providers[0].as_ref(), name, args), &expected);
        }
    }

    #[test]
    fn every_string_provider_evaluator_delegates_to_locutus() {
        let cases: Vec<(&str, Vec<Value>, Value)> = vec![
            ("strtolower", vec![s("HELLO")], s("hello")),
            ("strtoupper", vec![s("hello")], s("HELLO")),
            ("strlen", vec![s("hello")], i(5)),
            ("trim", vec![s("  hi  ")], s("hi")),
            ("ltrim", vec![s("  hi")], s("hi")),
            ("rtrim", vec![s("hi  ")], s("hi")),
            ("ucfirst", vec![s("hello")], s("Hello")),
            ("lcfirst", vec![s("HELLO")], s("hELLO")),
            ("ucwords", vec![s("hello world")], s("Hello World")),
            ("strrev", vec![s("abc")], s("cba")),
            (
                "explode",
                vec![s(","), s("a,b")],
                list(vec![s("a"), s("b")]),
            ),
            ("str_replace", vec![s("o"), s("0"), s("foo")], s("f00")),
            ("substr", vec![s("hello"), i(1), i(-1)], s("ell")),
        ];
        let providers = providers();
        for (name, args, expected) in cases {
            assert_to_equal(&invoke(providers[1].as_ref(), name, args), &expected);
        }
    }

    #[test]
    fn every_array_provider_evaluator_delegates_to_locutus() {
        let cases: Vec<(&str, Vec<Value>, Value)> = vec![
            ("count", vec![list(vec![i(1), i(2), i(3)])], i(3)),
            (
                "implode",
                vec![s("-"), list(vec![i(1), i(2), i(3)])],
                s("1-2-3"),
            ),
            (
                "array_keys",
                vec![obj(vec![("a", i(1)), ("b", i(2))])],
                list(vec![s("a"), s("b")]),
            ),
            (
                "array_values",
                vec![obj(vec![("a", i(1)), ("b", i(2))])],
                list(vec![i(1), i(2)]),
            ),
            (
                "array_merge",
                vec![obj(vec![("a", i(1))]), obj(vec![("b", i(2))])],
                obj(vec![("a", i(1)), ("b", i(2))]),
            ),
            (
                "array_reverse",
                vec![list(vec![i(1), i(2), i(3)])],
                list(vec![i(3), i(2), i(1)]),
            ),
            (
                "array_unique",
                vec![list(vec![i(1), s("1"), i(2)])],
                int_obj(vec![(0, i(1)), (2, i(2))]),
            ),
            ("array_sum", vec![list(vec![i(1), i(2), i(3)])], i(6)),
            (
                "in_array",
                vec![i(1), list(vec![s("1")])],
                Value::Bool(true),
            ),
            (
                "array_intersect",
                vec![list(vec![i(1), i(2), i(3)]), list(vec![i(2), i(3)])],
                int_obj(vec![(1, i(2)), (2, i(3))]),
            ),
            (
                "array_slice",
                vec![list(vec![i(1), i(2), i(3)]), i(1)],
                list(vec![i(2), i(3)]),
            ),
        ];
        let providers = providers();
        for (name, args, expected) in cases {
            assert_to_equal(&invoke(providers[2].as_ref(), name, args), &expected);
        }
    }

    #[test]
    fn every_date_provider_evaluator_delegates_to_locutus() {
        let providers = providers();
        let date = providers[3].as_ref();
        assert_eq!(
            invoke(date, "checkdate", vec![i(2), i(29), i(2024)]),
            Value::Bool(true)
        );
        assert_eq!(invoke(date, "date", vec![s("Y"), i(0)]), s("1970"));

        // toMatchObject({ year: 2026, month: 7, day: 21 })
        let parsed = invoke(date, "date_parse", vec![s("2026-07-21")]);
        let parsed = parsed.as_array().expect("date_parse returns an array");
        assert_eq!(parsed.get(&Key::from("year")), Some(&i(2026)));
        assert_eq!(parsed.get(&Key::from("month")), Some(&i(7)));
        assert_eq!(parsed.get(&Key::from("day")), Some(&i(21)));

        assert_eq!(invoke(date, "gmdate", vec![s("Y"), i(0)]), s("1970"));
        assert_eq!(
            invoke(
                date,
                "gmmktime",
                vec![i(0), i(0), i(0), i(1), i(1), i(1970)]
            ),
            i(0)
        );
        // typeof ... === 'number'
        let is_number = |v: Value| matches!(v, Value::Int(_) | Value::Float(_));
        assert!(is_number(invoke(
            date,
            "mktime",
            vec![i(0), i(0), i(0), i(1), i(1), i(1970)]
        )));
        assert!(is_number(invoke(
            date,
            "strtotime",
            vec![s("2026-07-21T00:00:00")]
        )));
        assert!(is_number(invoke(date, "time", vec![])));
    }
}
