//! Differential tests for `Dialect::Js` operators: every case was run through
//! the real JavaScript operators (Node, `tools/js-oracle/gen.js`) on a pool of
//! JS values; the Rust evaluation must produce the same result.
//!
//! Known, documented differences (the comparison is numeric for numbers):
//! * `-0` has no `Value` representation: results are `Int(0)`, so an expected
//!   `-0` matches any zero. Every other number must come back as `Int` when
//!   integral and within +-2^53, as `Float` otherwise.
//! * arrays and objects are only equal to themselves in JS. The fixture gives
//!   each side a fresh value, so those comparisons are always `false`.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::*;
use serde_json::Value as J;

fn parse_number(s: &str) -> f64 {
    match s {
        "NaN" => f64::NAN,
        "Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        "-0" => -0.0,
        s => s.parse().unwrap(),
    }
}

fn decode(j: &J) -> Value {
    match j["t"].as_str().unwrap() {
        "null" => Value::Null,
        "bool" => Value::Bool(j["v"].as_bool().unwrap()),
        "num" => {
            let n = parse_number(j["v"].as_str().unwrap());
            if n == 0.0 && n.is_sign_negative() {
                Value::Float(-0.0)
            } else {
                ops::js_number_value(n)
            }
        }
        "string" => Value::String(j["v"].as_str().unwrap().to_owned()),
        "array" => Value::list(j["v"].as_array().unwrap().iter().map(decode)),
        "object" => DynObject::new("Object").into_value(),
        other => panic!("unknown tag {other}"),
    }
}

fn same(expected: &J, actual: &Value) -> bool {
    match (expected["t"].as_str().unwrap(), actual) {
        ("bool", Value::Bool(b)) => expected["v"].as_bool().unwrap() == *b,
        ("string", Value::String(s)) => expected["v"].as_str().unwrap() == s,
        ("num", Value::Int(i)) => {
            let e = parse_number(expected["v"].as_str().unwrap());
            e == *i as f64 && i.unsigned_abs() <= 1 << 53
        }
        ("num", Value::Float(f)) => {
            let e = parse_number(expected["v"].as_str().unwrap());
            let must_be_int =
                e.is_finite() && e.fract() == 0.0 && e.abs() <= 9_007_199_254_740_992.0;
            !must_be_int && ((e.is_nan() && f.is_nan()) || e == *f)
        }
        _ => false,
    }
}

#[test]
fn js_operators_match_node() {
    let path = format!(
        "{}/tests/fixtures/js_ops.expected.json",
        env!("CARGO_MANIFEST_DIR")
    );
    // The fixture is not shipped in the published crate, so a standalone
    // `cargo test` of the package skips this test. CI sets
    // EXPRESSION_LANGUAGE_REQUIRE_FIXTURES=1, which turns a missing fixture
    // into a failure.
    let Ok(text) = std::fs::read_to_string(&path) else {
        let required = std::env::var("EXPRESSION_LANGUAGE_REQUIRE_FIXTURES")
            .is_ok_and(|v| !v.is_empty() && v != "0");
        if required {
            panic!("fixture {path} is missing; run tools/regen-fixtures.sh");
        }
        eprintln!("skipping: {path} not found (run `node tools/js-oracle/gen.js`)");
        return;
    };
    let fixture: J = serde_json::from_str(&text).unwrap();
    let tagged = fixture["pool"].as_array().unwrap();
    let el = ExpressionLanguage::with_dialect(Dialect::Js);

    let mut failures = Vec::new();
    let cases = fixture["cases"].as_array().unwrap();
    for case in cases {
        let expression = case[0].as_str().unwrap();
        let mut values = Values::new();
        let a = case[1].as_u64().unwrap() as usize;
        // decoded afresh per case: two objects never share identity
        values.insert("a".into(), decode(&tagged[a]));
        let mut label = format!("{expression} [a={}", tagged[a]);
        if let Some(b) = case[2].as_u64() {
            values.insert("b".into(), decode(&tagged[b as usize]));
            label.push_str(&format!(", b={}", tagged[b as usize]));
        }
        label.push(']');

        let outcome = &case[3];
        match (el.evaluate(expression, &values), outcome.get("ok")) {
            (Ok(actual), Some(expected)) if same(expected, &actual) => {}
            (Err(e), None) if e.message() == outcome["error"].as_str().unwrap() => {}
            (actual, _) => failures.push(format!("{label}: expected {outcome}, got {actual:?}")),
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from Node:\n{}",
        failures.len(),
        cases.len(),
        failures
            .iter()
            .take(60)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
