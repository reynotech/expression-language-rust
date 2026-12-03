//! `Dialect::Strict` paths the normative vectors do not reach
//! (`docs/strict-dialect.md`, sections 8, 11.3 and 15).

use expression_language::*;

fn strict() -> ExpressionLanguage {
    ExpressionLanguage::with_dialect(Dialect::Strict)
}

fn eval(expression: &str) -> Result<Value> {
    strict().evaluate(expression, &Values::new())
}

#[track_caller]
fn expect(rows: &[(&str, Value)]) {
    for (expression, want) in rows {
        let got = eval(expression).unwrap_or_else(|e| panic!("{expression}: {e}"));
        // `==` on values is identity: kind and value
        assert_eq!(&got, want, "{expression}");
    }
}

/// Section 15: `min`/`max` return the smallest/largest value as is.
#[test]
fn min_and_max_order_floats_and_mixed_numbers_exactly() {
    expect(&[
        ("min(2.5, 1.5)", Value::Float(1.5)),
        ("min(1.5, 2.5)", Value::Float(1.5)),
        ("max(2.5, 1.5)", Value::Float(2.5)),
        ("max(1.5, 2.5)", Value::Float(2.5)),
        ("min(2, 1.5)", Value::Float(1.5)),
        ("min(1, 1.5)", Value::Int(1)),
        ("max(2, 1.5)", Value::Int(2)),
        ("max(1, 1.5)", Value::Float(1.5)),
        ("min(1.5, 2)", Value::Float(1.5)),
        ("min(1.5, 1)", Value::Int(1)),
        ("max(1.5, 2)", Value::Int(2)),
        ("max(1.5, 1)", Value::Float(1.5)),
        // exact: as floats these two would be equal
        (
            "max(9007199254740992.0, 9007199254740993)",
            Value::Int(9_007_199_254_740_993),
        ),
        (
            "min(9007199254740993, 9007199254740992.0)",
            Value::Float(9_007_199_254_740_992.0),
        ),
        ("min('b', 'a', 'c')", Value::from("a")),
        ("max('b', 'c', 'a')", Value::from("c")),
    ]);
}

/// Section 11.3: `float()` takes `^[+-]?[0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?$`.
#[test]
fn float_conversion_accepts_exactly_the_documented_form() {
    expect(&[
        ("float('1e+3')", Value::Float(1000.0)),
        ("float('1E-3')", Value::Float(0.001)),
        ("float('-2.5e2')", Value::Float(-250.0)),
        ("float('+7')", Value::Float(7.0)),
        ("float('007.50')", Value::Float(7.5)),
    ]);
    for text in [
        "", "+", "-", ".5", "5.", "1e", "1e+", "1.e3", "e3", "1x", " 1", "1 ", "0x1", "inf", "NaN",
        "1e999", "1_0", "--1", "1.2.3",
    ] {
        let result = eval(&format!("float('{text}')"));
        assert!(
            matches!(result, Err(Error::Value(_))),
            "{text:?}: {result:?}"
        );
    }
}
