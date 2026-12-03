//! Survivors of `cargo mutants --file src/strictops.rs`. Expected results are
//! those of `docs/strict-dialect.md`.

use expression_language::*;

fn strict() -> ExpressionLanguage {
    let mut el = ExpressionLanguage::new();
    el.set_dialect(Dialect::Strict).unwrap();
    el
}

fn values() -> Values {
    let mut values = Values::new();
    values.insert("inf".into(), Value::Float(f64::INFINITY));
    values.insert("nan".into(), Value::Float(f64::NAN));
    values
}

/// A non-finite float operand is an error for the unary signs too.
#[test]
fn unary_signs_refuse_non_finite_floats() {
    for expression in ["-inf", "-nan", "+inf", "+nan"] {
        let error = strict().evaluate(expression, &values()).unwrap_err();
        assert!(
            error.message().starts_with("Float operand must be finite"),
            "{expression}: {error}"
        );
    }
}

/// Only a `..` on the right of `in` is a range: any other operator there must
/// still produce an array.
#[test]
fn only_a_range_is_treated_as_a_range() {
    for expression in ["2 in 1 + 5", "2 not in 5 - 1", "'a' in 'a' ~ 'b'"] {
        assert!(
            strict().evaluate(expression, &values()).is_err(),
            "{expression}"
        );
    }
}

/// `0`, `1` and `-1` have an exact power whatever the size of the exponent.
#[test]
fn powers_of_the_units_never_overflow() {
    for (expression, want) in [
        ("0 ** 0", 1),
        ("0 ** 4294967296", 0),
        ("1 ** 4294967296", 1),
        ("(-1) ** 4294967296", 1),
        ("(-1) ** 4294967297", -1),
    ] {
        let got = strict().evaluate(expression, &values()).expect(expression);
        assert_eq!(got, Value::Int(want), "{expression}");
    }
}

/// Section 15: `{A}` is the type of the first value, `{B}` the first one that
/// does not match it (the second, when the first can not be compared).
#[test]
fn min_and_max_name_the_first_mismatching_kind() {
    for (expression, kinds) in [
        ("min(1, 2, 'a')", "int and string given"),
        ("max('a', 'b', 2.5)", "string and float given"),
        ("min(null, 1)", "null and int given"),
        ("max([1, true, 2])", "int and bool given"),
    ] {
        let error = strict().evaluate(expression, &values()).unwrap_err();
        assert!(error.message().ends_with(kinds), "{expression}: {error}");
    }
}

/// Section 15: a non-finite operand of `floor`/`ceil`/`round` is refused as an
/// operand, not as a result that does not fit.
#[test]
fn rounding_refuses_non_finite_operands() {
    for expression in ["floor(inf)", "ceil(-inf)", "round(nan)"] {
        let error = strict().evaluate(expression, &values()).unwrap_err();
        assert!(
            error.message().starts_with("Float operand must be finite"),
            "{expression}: {error}"
        );
    }
}
