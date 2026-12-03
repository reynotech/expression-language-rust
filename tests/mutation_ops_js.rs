//! Survivors of `cargo mutants --file src/ops.rs` in the JavaScript helpers and
//! in the range size checks. JavaScript results recorded from Node 24.

use expression_language::ops::{js_matches, js_number_to_string, js_to_string};
use expression_language::*;

fn instance(dialect: Dialect) -> ExpressionLanguage {
    let mut el = ExpressionLanguage::new();
    el.set_dialect(dialect).unwrap();
    el
}

#[test]
fn number_to_string_switches_notation_where_javascript_does() {
    let cases = [
        (0.5, "0.5"),
        (1e-7, "1e-7"),
        (1e-6, "0.000001"),
        (1.5e-7, "1.5e-7"),
        (1e21, "1e+21"),
        (1e20, "100000000000000000000"),
        (123.456, "123.456"),
        (-0.000001, "-0.000001"),
        (5e-324, "5e-324"),
        (100.0, "100"),
    ];
    for (n, want) in cases {
        assert_eq!(js_number_to_string(n), want, "{n:e}");
    }
}

#[test]
fn template_conversion_of_arrays_hashes_and_large_integers() {
    let list = Value::list([
        Value::Int(1),
        Value::list([Value::Int(2), Value::Null]),
        Value::Int(3),
    ]);
    assert_eq!(js_to_string(&list), "1,2,,3");
    let el = instance(Dialect::Js);
    let hash = el.evaluate("{a: 1}", &Values::new()).unwrap();
    assert_eq!(js_to_string(&hash), "[object Object]");
    assert_eq!(
        js_to_string(&Value::Int(9_007_199_254_740_992)),
        "9007199254740992"
    );
    assert_eq!(
        js_to_string(&Value::Int(-9_007_199_254_740_994)),
        "-9007199254740994"
    );
}

#[test]
fn infinity_spellings_and_same_value_zero() {
    let el = instance(Dialect::Js);
    let mut values = Values::new();
    values.insert("nan".into(), Value::Float(f64::NAN));
    values.insert("inf".into(), Value::Float(f64::INFINITY));
    for expression in [
        "'Infinity' * 1 == inf",
        "' +Infinity ' * 1 == inf",
        "'-Infinity' * 1 == -inf",
        "nan in [nan]",
        "1 in [1.0]",
    ] {
        let got = el.evaluate(expression, &values).unwrap();
        assert_eq!(got, Value::Bool(true), "{expression}");
    }
    let got = el.evaluate("'inf' * 1", &values).unwrap();
    assert!(matches!(got, Value::Float(f) if f.is_nan()), "{got:?}");
}

#[test]
fn public_js_matches() {
    assert!(js_matches("/^a+$/i", "AA").unwrap());
    assert!(!js_matches("/b/", "a").unwrap());
    assert!(js_matches("/(/", "a").is_err());
    // `u` and `v` are each valid, together they are not
    assert!(js_matches("/a/u", "a").unwrap());
    assert!(js_matches("/a/v", "a").unwrap());
    for pattern in ["/a/uv", "/a/gg", "/a/x"] {
        assert!(js_matches(pattern, "a").is_err(), "{pattern}");
    }
}

fn unlimited(dialect: Dialect) -> ExpressionLanguage {
    let mut el = instance(dialect);
    el.set_limits(ExecutionLimits::unlimited()).unwrap();
    el
}

/// A range of exactly 2^30 elements is PHP's maximum, not above it: with the
/// limits lifted `in` answers without building it.
#[test]
fn a_range_of_the_maximum_size_is_accepted_when_limits_are_lifted() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = unlimited(dialect);
        let found = el
            .evaluate("5 in 1..1073741824", &Values::new())
            .unwrap_or_else(|e| panic!("{dialect:?}: {e}"));
        assert_eq!(found, Value::Bool(true), "{dialect:?}");
        assert!(el.evaluate("5 in 1..1073741825", &Values::new()).is_err());
    }
}

/// Under the default cap the same range is reported as too long for this
/// implementation, not as exceeding PHP's maximum.
#[test]
fn the_error_for_a_range_of_the_maximum_size_names_the_local_cap() {
    let el = ExpressionLanguage::new();
    let error = el.evaluate("1..1073741824", &Values::new()).unwrap_err();
    assert!(
        error
            .message()
            .starts_with("The range has 1073741824 elements"),
        "{error}"
    );
}
