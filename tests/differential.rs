//! Differential tests: every case was run through the real Symfony
//! ExpressionLanguage (PHP 8.5) by `tools/php-oracle`; we must produce the
//! same result, error class/message, compiled PHP code and dump.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::*;
use serde_json::Value as J;
use std::collections::BTreeMap;

fn decode(j: &J) -> Value {
    match j["t"].as_str().unwrap() {
        "null" => Value::Null,
        "bool" => Value::Bool(j["v"].as_bool().unwrap()),
        "int" => Value::Int(j["v"].as_i64().unwrap()),
        "float" => Value::Float(j["v"].as_f64().unwrap()),
        "string" => Value::String(j["v"].as_str().unwrap().to_owned()),
        "array" => {
            let mut a = Array::new();
            for pair in j["v"].as_array().unwrap() {
                let k = Key::from_value(&decode(&pair[0])).unwrap();
                a.insert(k, decode(&pair[1]));
            }
            Value::Array(a)
        }
        other => panic!("unknown tag {other}"),
    }
}

fn parse_php_float(s: &str) -> f64 {
    match s {
        "NAN" => f64::NAN,
        "INF" => f64::INFINITY,
        "-INF" => f64::NEG_INFINITY,
        s => s.parse().unwrap(),
    }
}

/// Compares an actual value against the tagged expectation.
fn same(expected: &J, actual: &Value) -> bool {
    match (expected["t"].as_str().unwrap(), actual) {
        ("null", Value::Null) => true,
        ("bool", Value::Bool(b)) => expected["v"].as_bool().unwrap() == *b,
        ("int", Value::Int(i)) => expected["v"].as_i64().unwrap() == *i,
        ("float", Value::Float(f)) => {
            let e = parse_php_float(expected["v"].as_str().unwrap());
            (e.is_nan() && f.is_nan()) || e.to_bits() == f.to_bits()
        }
        ("string", Value::String(s)) => expected["v"].as_str().unwrap() == s,
        ("array", Value::Array(a)) => {
            let pairs = expected["v"].as_array().unwrap();
            pairs.len() == a.len()
                && pairs.iter().zip(a.iter()).all(|(p, (k, v))| {
                    let ek = decode(&p[0]);
                    let kv = k.to_value();
                    ek == kv && same(&p[1], v)
                })
        }
        _ => false,
    }
}

fn strip_called_in(m: &str) -> &str {
    m.split(", called in ").next().unwrap()
}

fn require_fixtures() -> bool {
    std::env::var("EXPRESSION_LANGUAGE_REQUIRE_FIXTURES").is_ok_and(|v| !v.is_empty() && v != "0")
}

fn norm(class: &str) -> &str {
    if class == "ArgumentCountError" {
        "TypeError"
    } else {
        class
    }
}

fn show(v: &Value) -> String {
    format!("{:?}", v)
}

fn run(file: &str) -> (usize, Vec<String>) {
    let path = format!("{}/tests/fixtures/{}", env!("CARGO_MANIFEST_DIR"), file);
    // The fixtures are not shipped in the published crate, so a standalone
    // `cargo test` of the package skips these tests. CI sets
    // EXPRESSION_LANGUAGE_REQUIRE_FIXTURES=1, which turns a missing fixture
    // into a failure.
    let Ok(text) = std::fs::read_to_string(&path) else {
        if require_fixtures() {
            panic!("fixture {path} is missing; run tools/regen-fixtures.sh");
        }
        eprintln!("skipping: {path} not found");
        return (0, Vec::new());
    };
    let cases: Vec<J> = serde_json::from_str(&text).unwrap();
    let el = ExpressionLanguage::new();
    let mut failures = Vec::new();
    for case in &cases {
        let expr = case["expr"].as_str().unwrap();
        let mut values = Values::new();
        if let Some(obj) = case["values"].as_object() {
            for (k, v) in obj {
                values.insert(k.clone(), decode(v));
            }
        }
        let names: Vec<Name> = case["values"]
            .as_object()
            .map(|o| o.keys().map(|k| Name::new(k.as_str())).collect())
            .unwrap_or_default();
        let label = format!(
            "`{}` {}",
            expr,
            serde_json::to_string(&case["values"]).unwrap_or_default()
        );

        // evaluate
        match (
            case.get("result"),
            case.get("error"),
            el.evaluate(expr, &values),
        ) {
            (Some(exp), _, Ok(actual)) => {
                if !same(exp, &actual) {
                    failures.push(format!(
                        "EVAL {label}\n   expected {exp}\n   actual   {}",
                        show(&actual)
                    ));
                }
            }
            (Some(exp), _, Err(e)) => failures.push(format!(
                "EVAL {label}\n   expected {exp}\n   actual   {}: {}",
                e.kind(),
                e.message()
            )),
            (None, Some(exp), Ok(actual)) => failures.push(format!(
                "EVAL {label}\n   expected {}: {}\n   actual   {}",
                exp["class"],
                exp["message"],
                show(&actual)
            )),
            (None, Some(exp), Err(e)) => {
                if norm(exp["class"].as_str().unwrap()) != e.kind()
                    || strip_called_in(exp["message"].as_str().unwrap()) != e.message()
                {
                    failures.push(format!(
                        "EVAL {label}\n   expected {}: {}\n   actual   {}: {}",
                        exp["class"],
                        exp["message"],
                        e.kind(),
                        e.message()
                    ));
                }
            }
            _ => unreachable!(),
        }

        if case.get("compiled").is_none() && case.get("compile_error").is_none() {
            continue; // evaluation-only case
        }

        // compile + dump
        let compiled = el.compile(expr, &names);
        match (case.get("compiled"), case.get("compile_error"), &compiled) {
            (Some(exp), _, Ok(actual)) => {
                if exp.as_str().unwrap() != actual {
                    failures.push(format!(
                        "COMPILE {label}\n   expected {exp}\n   actual   {actual:?}"
                    ));
                }
            }
            (Some(exp), _, Err(e)) => failures.push(format!(
                "COMPILE {label}\n   expected {exp}\n   actual   {}: {}",
                e.kind(),
                e.message()
            )),
            (None, Some(exp), Ok(actual)) => failures.push(format!(
                "COMPILE {label}\n   expected {}: {}\n   actual   {actual:?}",
                exp["class"], exp["message"]
            )),
            (None, Some(exp), Err(e)) => {
                if norm(exp["class"].as_str().unwrap()) != e.kind()
                    || strip_called_in(exp["message"].as_str().unwrap()) != e.message()
                {
                    failures.push(format!(
                        "COMPILE {label}\n   expected {}: {}\n   actual   {}: {}",
                        exp["class"],
                        exp["message"],
                        e.kind(),
                        e.message()
                    ));
                }
            }
            _ => unreachable!(),
        }
        if let Some(exp) = case.get("dump") {
            match el.parse(expr, &names, 0) {
                Ok(p) => {
                    if exp.as_str().unwrap() != p.nodes().dump() {
                        failures.push(format!(
                            "DUMP {label}\n   expected {exp}\n   actual   {:?}",
                            p.nodes().dump()
                        ));
                    }
                }
                Err(e) => failures.push(format!(
                    "DUMP {label}\n   expected {exp}\n   actual   error {}",
                    e.message()
                )),
            }
        }
    }
    (cases.len(), failures)
}

fn report(file: &str) {
    let (total, failures) = run(file);
    if !failures.is_empty() {
        // group by the first token of the expression kind for a readable summary
        let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
        for f in &failures {
            *by_kind.entry(f.split(' ').next().unwrap()).or_default() += 1;
        }
        let limit: usize = std::env::var("DIFF_LIMIT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(40);
        panic!(
            "{} of {} cases differ from PHP ({:?}). First {}:\n{}",
            failures.len(),
            total,
            by_kind,
            limit.min(failures.len()),
            failures
                .iter()
                .take(limit)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

#[test]
fn syntax_matches_symfony() {
    report("syntax.expected.json");
}

#[test]
fn operators_match_php() {
    report("eval.expected.json");
}
