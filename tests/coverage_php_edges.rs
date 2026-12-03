//! PHP dialect at the edges of the operators: integers beyond 64 bits written as
//! strings, `NaN` against strings, large powers (found by running ~98,000
//! operand pairs through PHP 8.5) and string offsets under `??`. All of these
//! are known differences.

use expression_language::*;

fn eval(expression: &str, a: Value, b: Value) -> Value {
    let mut values = Values::new();
    values.insert("a".into(), a);
    values.insert("b".into(), b);
    ExpressionLanguage::new()
        .evaluate(expression, &values)
        .unwrap_or_else(|e| panic!("{expression}: {e}"))
}

fn s(text: &str) -> Value {
    Value::String(text.into())
}

/// PHP saturates a numeric string that does not fit an integer.
#[test]
fn integer_operators_saturate_oversized_numeric_strings() {
    let max = Value::Int(i64::MAX);
    assert_eq!(eval("a & b", Value::Int(-1), s("9223372036854775808")), max);
    assert_eq!(
        eval("a & b", Value::Int(-1), s("-1e100")),
        Value::Int(i64::MIN)
    );
    assert_eq!(eval("a % b", Value::Int(1), s("1e100")), Value::Int(1));
    assert_eq!(eval("a << b", Value::Int(1), s("1e100")), Value::Int(0));
}

/// `zend_compare()` returns "greater" for `NaN` against a string, both ways.
#[test]
fn nan_compared_with_a_string_is_never_true() {
    for expression in ["a < b", "a <= b", "a > b", "a >= b", "a == b"] {
        for text in ["abd", "NAN"] {
            let got = eval(expression, Value::Float(f64::NAN), s(text));
            assert_eq!(got, Value::Bool(false), "NaN, {text:?}: {expression}");
        }
    }
}

#[test]
fn oversized_numeric_strings_are_not_compared_as_floats() {
    let (a, b) = ("9223372036854775807", "9223372036854775808");
    assert_eq!(eval("a == b", s(a), s(b)), Value::Bool(false));
    assert_eq!(eval("a < b", s(a), s(b)), Value::Bool(true));
}

/// PHP multiplies repeatedly, which differs from `powf` in the last digits and
/// keeps the sign of an odd exponent too large for a float.
#[test]
fn integer_powers_round_like_php() {
    assert_eq!(
        eval("a ** b", Value::Int(65), Value::Int(63)),
        Value::Float(1.6350892697658986e114)
    );
    assert_eq!(
        eval("a ** b", Value::Int(-64), Value::Int(i64::MAX)),
        Value::Float(f64::NEG_INFINITY)
    );
}

/// Symfony evaluates `$value[$key] ?? null`, and PHP accepts numeric strings,
/// booleans, floats and `null` as string offsets there.
#[test]
fn coalesced_string_offsets_take_the_keys_php_takes() {
    let text = s("abc");
    for (key, want) in [
        ("'1'", "b"),
        ("'-1'", "c"),
        ("true", "b"),
        ("1.0", "b"),
        ("null", "a"),
    ] {
        let expression = format!("a[{key}] ?? 'x'");
        assert_eq!(
            eval(&expression, text.clone(), Value::Null),
            s(want),
            "{expression}"
        );
    }
}
