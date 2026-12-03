//! `Dialect::Strict`: the normative vectors of `docs/strict-vectors.json`, and
//! targeted tests of what the vectors cannot say (limits, cancellation,
//! prepared expressions, cache isolation, the builder, `set_dialect`, the
//! agreement with `Php` where `Php` does not coerce).
//!
//! The vector file is not shipped in the published crate, so a standalone
//! `cargo test` of the package skips the vector tests. CI sets
//! `EXPRESSION_LANGUAGE_REQUIRE_FIXTURES=1`, which turns a missing file into a
//! failure.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::policy::AccessPolicy;
use expression_language::*;
use serde_json::Value as J;
use std::result::Result;
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------------------
// The vectors
// ---------------------------------------------------------------------------

fn parse_float(text: &str) -> f64 {
    match text {
        "NaN" => f64::NAN,
        "Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        other => other
            .parse()
            .unwrap_or_else(|_| panic!("bad float {other}")),
    }
}

fn key_of(j: &J) -> Key {
    match j {
        J::Number(n) => Key::Int(n.as_i64().unwrap()),
        J::String(s) => Key::Str(s.clone()),
        other => panic!("bad key {other}"),
    }
}

/// Decodes the value encoding of the file header. Every call builds new objects.
fn decode(j: &J) -> Value {
    match j {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => Value::Int(n.as_i64().expect("an integer")),
        J::String(s) => Value::String(s.clone()),
        J::Array(items) => Value::list(items.iter().map(decode)),
        J::Object(map) => {
            if let Some(f) = map.get("float") {
                Value::Float(parse_float(f.as_str().unwrap()))
            } else if let Some(i) = map.get("int") {
                Value::Int(i.as_str().unwrap().parse().unwrap())
            } else if let Some(pairs) = map.get("hash") {
                let mut array = Array::new();
                for pair in pairs.as_array().unwrap() {
                    array.insert(key_of(&pair[0]), decode(&pair[1]));
                }
                Value::Array(array)
            } else if let Some(object) = map.get("object") {
                let mut o = DynObject::new(object["class"].as_str().unwrap());
                for (name, value) in object["properties"].as_object().unwrap() {
                    o = o.property(name.clone(), decode(value));
                }
                for (name, value) in object["methods"].as_object().unwrap() {
                    let returned = decode(value);
                    o = o.method(name.clone(), move |_| Ok(returned.clone()));
                }
                o.into_value()
            } else {
                panic!("unknown encoding {j}")
            }
        }
    }
}

/// Same kind and same value: `3` and `3.0` differ, `NaN` equals `NaN`, `-0.0` is not `0.0`.
fn same(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::Float(a), Value::Float(b)) => {
            a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
        }
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|((ka, va), (kb, vb))| ka == kb && same(va, vb))
        }
        _ => false,
    }
}

fn names_of(j: &J) -> Vec<Name> {
    j.as_array()
        .unwrap()
        .iter()
        .map(|n| Name::new(n.as_str().unwrap()))
        .collect()
}

fn load() -> Option<J> {
    let path = format!("{}/docs/strict-vectors.json", env!("CARGO_MANIFEST_DIR"));
    match std::fs::read_to_string(&path) {
        Ok(text) => Some(serde_json::from_str(&text).unwrap()),
        Err(_) => {
            let required = std::env::var("EXPRESSION_LANGUAGE_REQUIRE_FIXTURES")
                .is_ok_and(|v| !v.is_empty() && v != "0");
            if required {
                panic!("{path} is missing: the Strict vectors are required");
            }
            eprintln!("skipping: {path} not found");
            None
        }
    }
}

/// Checks an outcome against the `ok` / `error` fields of a vector.
fn check(vector: &J, outcome: Result<Value, Error>) -> Result<(), String> {
    match (vector.get("ok"), vector.get("error"), outcome) {
        (Some(expected), _, Ok(actual)) => {
            if same(&decode(expected), &actual) {
                Ok(())
            } else {
                Err(format!("expected {expected}, got {actual:?}"))
            }
        }
        (_, Some(expected), Err(error)) => {
            let kind = expected["kind"].as_str().unwrap();
            if error.kind() != kind {
                return Err(format!("expected {kind}, got {error:?}"));
            }
            match (expected.get("message"), expected.get("message_prefix")) {
                (Some(m), _) if error.message() == m.as_str().unwrap() => Ok(()),
                (Some(m), _) => Err(format!("expected message {m}, got {:?}", error.message())),
                (None, Some(p)) if error.message().starts_with(p.as_str().unwrap()) => Ok(()),
                (None, Some(p)) => Err(format!("expected prefix {p}, got {:?}", error.message())),
                (None, None) => Ok(()),
            }
        }
        (expected, error, got) => Err(format!(
            "expected {:?} / {:?}, got {got:?}",
            expected, error
        )),
    }
}

fn run_vector(el: &ExpressionLanguage, vector: &J) -> Result<(), String> {
    let expression = vector["expr"].as_str().unwrap();
    let decode_vars = || {
        let mut values = Values::new();
        if let Some(vars) = vector.get("vars") {
            for (name, value) in vars.as_object().unwrap() {
                values.insert(name.clone(), decode(value));
            }
        }
        values
    };
    let values = decode_vars();
    match vector.get("api").and_then(J::as_str) {
        Some("dump") => {
            let names = names_of(&vector["names"]);
            let parsed = el
                .parse(expression, &names, 0)
                .map_err(|e| format!("{e:?}"))?;
            let dump = parsed.nodes().dump();
            let expected = vector["dump"].as_str().unwrap();
            if dump == expected {
                // the round trip: the dump parses to a tree that dumps the same
                let again = el
                    .parse(dump.as_str(), &names, 0)
                    .map_err(|e| format!("re-parse of {dump}: {e:?}"))?;
                if again.nodes().dump() == dump {
                    Ok(())
                } else {
                    Err(format!("{dump} does not round-trip"))
                }
            } else {
                Err(format!("expected dump {expected}, got {dump}"))
            }
        }
        Some("compile") => check(
            vector,
            el.compile(expression, &names_of(&vector["names"]))
                .map(Value::from),
        ),
        Some("lint") => check(
            vector,
            el.lint(expression, &names_of(&vector["names"]), 0)
                .map(|()| Value::Bool(true)),
        ),
        Some(other) => Err(format!("unknown api {other}")),
        None => {
            let first = match vector.get("declare") {
                Some(declared) => el
                    .prepare(expression, &names_of(declared))
                    .and_then(|prepared| prepared.evaluate(&values)),
                None => el.evaluate(expression, &values),
            };
            // a prepared expression with the names of the values gives the same outcome
            if vector.get("declare").is_none() {
                let names: Vec<Name> = values.keys().map(|k| Name::new(k.as_str())).collect();
                let second = el
                    .prepare(expression, &names)
                    .and_then(|prepared| prepared.evaluate(&decode_vars()));
                let consistent = match (&first, &second) {
                    (Ok(a), Ok(b)) => same(a, b),
                    (Err(a), Err(b)) => a == b,
                    _ => false,
                };
                if !consistent {
                    return Err(format!("evaluate {first:?} but prepare {second:?}"));
                }
            }
            check(vector, first)
        }
    }
}

#[test]
fn the_normative_vectors_pass() {
    let Some(file) = load() else { return };
    let el = ExpressionLanguage::with_dialect(Dialect::Strict);
    let vectors = file["vectors"].as_array().unwrap();
    assert_eq!(file["format"], 1);
    let mut failures = Vec::new();
    for vector in vectors {
        if let Err(why) = run_vector(&el, vector) {
            failures.push(format!(
                "{} `{}`: {}",
                vector["id"].as_str().unwrap(),
                vector["expr"].as_str().unwrap(),
                why
            ));
        }
    }
    println!(
        "{}/{} vectors pass",
        vectors.len() - failures.len(),
        vectors.len()
    );
    assert!(
        failures.is_empty(),
        "{} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert_eq!(vectors.len(), 626);
}

/// The vector file's own claims about itself.
#[test]
fn the_vectors_are_well_formed() {
    let Some(file) = load() else { return };
    let vectors = file["vectors"].as_array().unwrap();
    let mut ids = std::collections::HashSet::new();
    for vector in vectors {
        assert!(ids.insert(vector["id"].as_str().unwrap()), "duplicate id");
        if vector.get("api").and_then(J::as_str) == Some("dump") {
            assert!(vector.get("dump").is_some(), "{}: a dump", vector["id"]);
        } else {
            assert!(
                vector.get("ok").is_some() ^ vector.get("error").is_some(),
                "{}: exactly one of ok / error",
                vector["id"]
            );
        }
        assert!(file["groups"]
            .get(vector["group"].as_str().unwrap())
            .is_some());
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn strict() -> ExpressionLanguage {
    ExpressionLanguage::with_dialect(Dialect::Strict)
}

fn eval(source: &str) -> Result<Value, Error> {
    strict().evaluate(source, &Values::new())
}

fn eval_with(source: &str, vars: &[(&str, Value)]) -> Result<Value, Error> {
    let values: Values = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    strict().evaluate(source, &values)
}

// ---------------------------------------------------------------------------
// Dialect plumbing
// ---------------------------------------------------------------------------

#[test]
fn the_strict_built_ins_replace_the_others() {
    let el = strict();
    let names: Vec<&str> = el.functions().keys().map(String::as_str).collect();
    assert_eq!(
        names,
        ["min", "max", "count", "len", "str", "int", "float", "intdiv", "floor", "ceil", "round"]
    );
    // every built-in documents what it accepts
    for function in el.functions().values() {
        assert!(
            function.signature().unwrap().has_parameters(),
            "{}",
            function.name()
        );
    }
    // `constant()` / `enum()` are not registered; the parser says so
    assert!(el
        .evaluate("constant('PHP_INT_MAX')", &Values::new())
        .is_err());
}

#[test]
fn set_dialect_swaps_the_built_ins_both_ways() {
    let mut el = ExpressionLanguage::new();
    el.set_dialect(Dialect::Strict).unwrap();
    assert!(el.functions().contains_key("len"));
    assert!(!el.functions().contains_key("constant"));
    assert!(!el.functions().contains_key("enum"));
    assert_eq!(el.evaluate("len('ab')", &Values::new()), Ok(Value::Int(2)));

    let mut back = ExpressionLanguage::with_dialect(Dialect::Strict);
    back.set_dialect(Dialect::Php).unwrap();
    let names: Vec<&str> = back.functions().keys().map(String::as_str).collect();
    assert_eq!(names, ["constant", "min", "max", "count", "enum"]);
    assert_eq!(back.evaluate("'5' + 3", &Values::new()), Ok(Value::Int(8)));

    let mut js = ExpressionLanguage::with_dialect(Dialect::Strict);
    js.set_dialect(Dialect::Js).unwrap();
    assert!(js.functions().contains_key("now") && js.functions().contains_key("isset"));
    assert!(!js.functions().contains_key("len"));
    js.set_dialect(Dialect::Strict).unwrap();
    assert!(!js.functions().contains_key("now") && js.functions().contains_key("len"));

    // after the first parse the dialect is frozen, as for the other ones
    let mut frozen = ExpressionLanguage::new();
    frozen.evaluate("1", &Values::new()).unwrap();
    assert!(matches!(
        frozen.set_dialect(Dialect::Strict),
        Err(Error::Logic(_))
    ));
}

#[test]
fn the_php_and_js_registries_are_unchanged() {
    let php: Vec<String> = ExpressionLanguage::new()
        .functions()
        .keys()
        .cloned()
        .collect();
    assert_eq!(php, ["constant", "min", "max", "count", "enum"]);
    let js: Vec<String> = ExpressionLanguage::with_dialect(Dialect::Js)
        .functions()
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        js,
        ["constant", "min", "max", "now", "count", "isset", "enum"]
    );
    // switching there and back leaves the PHP registry as it was
    let mut el = ExpressionLanguage::new();
    el.set_dialect(Dialect::Js).unwrap();
    el.set_dialect(Dialect::Strict).unwrap();
    el.set_dialect(Dialect::Php).unwrap();
    let again: Vec<String> = el.functions().keys().cloned().collect();
    assert_eq!(again, php);
}

#[test]
fn the_builder_speaks_strict_and_keeps_host_functions() {
    let el = ExpressionLanguage::builder()
        .dialect(Dialect::Strict)
        .limits(ExecutionLimits::untrusted())
        .function(ExpressionFunction::simple("answer", |_| Ok(Value::Int(42))))
        .build()
        .unwrap();
    assert_eq!(el.dialect(), Dialect::Strict);
    assert_eq!(
        el.evaluate("answer() + len('ab')", &Values::new()),
        Ok(Value::Int(44))
    );
    assert!(el.evaluate("'1' + 1", &Values::new()).is_err());

    // a host function can replace a built-in, as in the other dialects
    let overridden = ExpressionLanguage::builder()
        .dialect(Dialect::Strict)
        .function(ExpressionFunction::simple("len", |_| Ok(Value::Int(-1))))
        .build()
        .unwrap();
    assert_eq!(
        overridden.evaluate("len('abc')", &Values::new()),
        Ok(Value::Int(-1))
    );
}

#[test]
fn constants_and_dialect_constructor() {
    let el = ExpressionLanguage::with_constants_and_dialect(Constants::new(), Dialect::Strict);
    assert_eq!(el.dialect(), Dialect::Strict);
    assert_eq!(
        el.evaluate("intdiv(7, 2)", &Values::new()),
        Ok(Value::Int(3))
    );
}

// ---------------------------------------------------------------------------
// Cache isolation
// ---------------------------------------------------------------------------

fn shared() -> Arc<dyn ExpressionCache> {
    Arc::new(Mutex::new(ArrayCache::new()))
}

fn with_dialect_and_cache(
    dialect: Dialect,
    cache: &Arc<dyn ExpressionCache>,
) -> ExpressionLanguage {
    let mut el = ExpressionLanguage::with_cache(cache.clone());
    el.set_dialect(dialect).unwrap();
    el
}

#[test]
fn the_namespace_of_each_dialect_is_its_own() {
    let namespaces: Vec<String> = [Dialect::Php, Dialect::Js, Dialect::Strict]
        .into_iter()
        .map(|d| {
            ExpressionLanguage::with_dialect(d)
                .cache_namespace()
                .to_owned()
        })
        .collect();
    assert!(namespaces[2].contains("Strict"));
    assert_ne!(namespaces[0], namespaces[1]);
    assert_ne!(namespaces[0], namespaces[2]);
    assert_ne!(namespaces[1], namespaces[2]);
}

#[test]
fn php_js_and_strict_never_share_cache_entries() {
    // `a ?: 1` and an integer literal out of range parse differently in Strict
    for source in ["a ?: 1", "9223372036854775808", "'5' + 3"] {
        for order in [
            [Dialect::Php, Dialect::Strict, Dialect::Js],
            [Dialect::Strict, Dialect::Php, Dialect::Js],
            [Dialect::Js, Dialect::Strict, Dialect::Php],
        ] {
            let cache = shared();
            let mut outcomes = Vec::new();
            for dialect in order {
                let el = with_dialect_and_cache(dialect, &cache);
                let mut values = Values::new();
                values.insert("a".into(), Value::Int(5));
                outcomes.push((dialect, el.evaluate(source, &values)));
            }
            // a source that does not parse is not cached
            let parsing = [Dialect::Php, Dialect::Js, Dialect::Strict]
                .into_iter()
                .filter(|d| {
                    let el = ExpressionLanguage::with_dialect(*d);
                    el.parse(source, &[Name::new("a")], 0).is_ok()
                })
                .count();
            assert_eq!(
                cache.len(),
                parsing,
                "{source}: one entry per dialect that parses it"
            );
            for (dialect, outcome) in outcomes {
                let fresh = ExpressionLanguage::with_dialect(dialect);
                let mut values = Values::new();
                values.insert("a".into(), Value::Int(5));
                assert_eq!(
                    outcome,
                    fresh.evaluate(source, &values),
                    "{source} under {dialect:?}"
                );
            }
        }
    }
    let cache = shared();
    let php = with_dialect_and_cache(Dialect::Php, &cache);
    let strict = with_dialect_and_cache(Dialect::Strict, &cache);
    let mut values = Values::new();
    values.insert("a".into(), Value::Int(5));
    assert_eq!(php.evaluate("a ?: 1", &values), Ok(Value::Int(5)));
    assert!(matches!(
        strict.evaluate("a ?: 1", &values),
        Err(Error::Syntax(_))
    ));
}

// ---------------------------------------------------------------------------
// Parse-time rules
// ---------------------------------------------------------------------------

#[test]
fn literals_and_elvis_are_checked_when_parsing() {
    let el = strict();
    for (source, message) in [
        ("a ?: 1", "The \"?:\" operator is not available in the Strict dialect around position 3 for expression `a ?: 1`."),
        ("9223372036854775808", "The integer literal \"9223372036854775808\" is out of the 64-bit range around position 1 for expression `9223372036854775808`."),
        ("1 + 9_223_372_036_854_775_808", "The integer literal \"9_223_372_036_854_775_808\" is out of the 64-bit range around position 5 for expression `1 + 9_223_372_036_854_775_808`."),
        ("[1e999]", "The float literal \"1e999\" is out of range around position 2 for expression `[1e999]`."),
        ("{9223372036854775808: 1}", "The integer literal \"9223372036854775808\" is out of the 64-bit range around position 2 for expression `{9223372036854775808: 1}`."),
        ("+9223372036854775808", "The integer literal \"9223372036854775808\" is out of the 64-bit range around position 2 for expression `+9223372036854775808`."),
        ("-9223372036854775809", "The integer literal \"9223372036854775809\" is out of the 64-bit range around position 2 for expression `-9223372036854775809`."),
    ] {
        let error = el.lint(source, &[Name::new("a")], 0).unwrap_err();
        assert_eq!(error, Error::Syntax(message.into()), "{source}");
        assert_eq!(el.parse(source, &[Name::new("a")], 0).unwrap_err(), error);
        assert!(el.analyze(source).is_err(), "{source}");
    }
    // what stays valid
    assert_eq!(eval("-9223372036854775808"), Ok(Value::Int(i64::MIN)));
    assert_eq!(eval("- 9223372036854775808"), Ok(Value::Int(i64::MIN)));
    assert_eq!(eval("-9_223_372_036_854_775_808"), Ok(Value::Int(i64::MIN)));
    assert_eq!(eval("9223372036854775807"), Ok(Value::Int(i64::MAX)));
    assert_eq!(eval("1e3"), Ok(Value::Float(1000.0)));
    assert_eq!(eval("1_000"), Ok(Value::Int(1000)));
    assert_eq!(eval("true ? 1"), Ok(Value::Int(1)));
    assert_eq!(
        eval("-9223372036854775808 + 1"),
        Ok(Value::Int(i64::MIN + 1))
    );
    assert!(matches!(
        eval("-9223372036854775808 - 1"),
        Err(Error::Arithmetic(_))
    ));
}

#[test]
fn dump_round_trips_the_smallest_integer() {
    let el = strict();
    let parsed = el.parse("-9223372036854775808", &[], 0).unwrap();
    assert!(matches!(parsed.nodes(), Node::Constant(c) if matches!(c.value, Value::Int(i64::MIN))));
    assert_eq!(parsed.nodes().dump(), "-9223372036854775808");
    let again = el.parse(parsed.nodes().dump().as_str(), &[], 0).unwrap();
    assert_eq!(again.nodes().dump(), "-9223372036854775808");
    // the other dialects are not touched: a float
    let php = ExpressionLanguage::new()
        .parse("-9223372036854775808", &[], 0)
        .unwrap();
    assert_eq!(php.nodes().dump(), "(- 9.223372036854776E+18)");
}

#[test]
fn analyze_and_lint_work_in_strict() {
    let el = strict();
    let analysis = el.analyze("user?.age ?? limit").unwrap();
    let php = ExpressionLanguage::new()
        .analyze("user?.age ?? limit")
        .unwrap();
    assert_eq!(analysis, php);
    assert!(el.analyze("a ?: b").is_err());
    el.lint("a + 1", &[Name::new("a")], 0).unwrap();
    assert!(el.lint("a + 1", &[], 0).is_err());
    // the spans of the folded literal are consistent
    let analysis = el.analyze("x + -9223372036854775808").unwrap();
    assert_eq!(analysis.variables.len(), 1);
}

// ---------------------------------------------------------------------------
// compile, precompile
// ---------------------------------------------------------------------------

#[test]
fn compile_is_not_supported() {
    let el = strict();
    let expected = Error::Logic("The Strict dialect does not support compile().".into());
    assert_eq!(el.compile("1 + 2", &[]), Err(expected.clone()));
    assert_eq!(el.compile("a ?: 1", &[]), Err(expected.clone()));
    let parsed = el.parse("1 + 2", &[], 0).unwrap();
    let mut compiler = Compiler::new(el.functions());
    assert_eq!(compiler.compile(parsed.nodes()).err(), Some(expected));
    // parse and lint keep working
    assert!(el.lint("1 + 2", &[], 0).is_ok());
}

#[test]
fn precompile_leaves_strict_expressions_out() {
    let compiled = CompiledExpressionLanguage::new(strict());
    let set = compiled.precompile(["1 + 2", "a ?: 1", "a > 1"]);
    assert!(set.is_empty());
    assert_eq!(compiled.dump_compiled(["1 + 2"]), "<?php\n\nreturn [];\n");
    // the decorated instance still evaluates (and still applies the Strict parse checks)
    assert_eq!(
        compiled.evaluate("1 + 2", &Values::new()),
        Ok(Value::Int(3))
    );
    let mut values = Values::new();
    values.insert("a".into(), Value::Int(1));
    assert!(matches!(
        compiled.evaluate("a ?: 1", &values),
        Err(Error::Syntax(_))
    ));
}

// ---------------------------------------------------------------------------
// prepare, many, parallel
// ---------------------------------------------------------------------------

fn record(price: i64, qty: i64) -> Values {
    let mut values = Values::new();
    values.insert("price".into(), Value::Int(price));
    values.insert("qty".into(), Value::Int(qty));
    values
}

#[test]
fn prepared_expressions_follow_the_dialect() {
    let el = strict();
    let rule = el
        .prepare("price * qty > 100", &[Name::new("price"), Name::new("qty")])
        .unwrap();
    assert_eq!(rule.dialect(), Dialect::Strict);
    assert_eq!(rule.evaluate(&record(30, 4)), Ok(Value::Bool(true)));
    let mut text = record(30, 4);
    text.insert("qty".into(), Value::from("4"));
    assert_eq!(
        rule.evaluate(&text),
        Err(Error::Type(
            "Unsupported operand types: int * string".into()
        ))
    );

    let records: Vec<Values> = (0..300).map(|i| record(i, 3)).collect();
    let many = rule.evaluate_many(&records);
    assert_eq!(many.len(), 300);
    assert_eq!(many[10], Ok(Value::Bool(false)));
    assert_eq!(many[100], Ok(Value::Bool(true)));
    assert_eq!(rule.evaluate_many_parallel(&records, 4), many);
    // each record keeps its own error
    let mut mixed = records.clone();
    mixed[7].insert("qty".into(), Value::Null);
    let out = rule.evaluate_many_parallel(&mixed, 3);
    assert!(out[7].is_err() && out[6].is_ok() && out[8].is_ok());
    assert_eq!(out, rule.evaluate_many(&mixed));
}

#[test]
fn a_declared_variable_that_is_missing_is_undefined_not_null() {
    let el = strict();
    let rule = el.prepare("x + 1", &[Name::new("x")]).unwrap();
    assert_eq!(
        rule.evaluate(&Values::new()),
        Err(Error::Runtime("Undefined variable \"x\".".into()))
    );
    let coalesced = el.prepare("x ?? 1", &[Name::new("x")]).unwrap();
    assert_eq!(coalesced.evaluate(&Values::new()), Ok(Value::Int(1)));
    // the same through the cheaper operand paths and under limits that measure values
    let measured = ExpressionLanguage::builder()
        .dialect(Dialect::Strict)
        .limits(ExecutionLimits::untrusted())
        .build()
        .unwrap();
    for source in [
        "x",
        "x + 1",
        "x == 1",
        "[x]",
        "x.y",
        "x[0]",
        "x?.y",
        "len(x)",
        "x ? 1 : 2",
    ] {
        let rule = measured.prepare(source, &[Name::new("x")]).unwrap();
        assert_eq!(
            rule.evaluate(&Values::new()),
            Err(Error::Runtime("Undefined variable \"x\".".into())),
            "{source}"
        );
    }
    for source in [
        "x ?? 1",
        "x.y ?? 1",
        "x[0] ?? 1",
        "x.y.z ?? 1",
        "x[0][1] ?? 1",
    ] {
        let rule = measured.prepare(source, &[Name::new("x")]).unwrap();
        assert_eq!(rule.evaluate(&Values::new()), Ok(Value::Int(1)), "{source}");
    }
}

#[test]
fn a_tree_parsed_by_php_is_evaluated_by_the_strict_rules() {
    let php = ExpressionLanguage::new();
    let parsed = php.parse("a ?: 'b'", &[Name::new("a")], 0).unwrap();
    let el = strict();
    let mut values = Values::new();
    values.insert("a".into(), Value::Bool(true));
    // 6.3: an elvis node needs a bool on the left
    assert_eq!(
        el.evaluate_nodes(parsed.nodes(), &values),
        Ok(Value::Bool(true))
    );
    values.insert("a".into(), Value::Bool(false));
    assert_eq!(
        el.evaluate_nodes(parsed.nodes(), &values),
        Ok(Value::from("b"))
    );
    values.insert("a".into(), Value::from("x"));
    assert_eq!(
        el.evaluate_nodes(parsed.nodes(), &values),
        Err(Error::Type(
            "Operator \"?:\" expects a bool operand, string given".into()
        ))
    );
    // a float constant stays a float
    let tree = php.parse("9223372036854775808", &[], 0).unwrap();
    assert!(matches!(
        el.evaluate_nodes(tree.nodes(), &Values::new()),
        Ok(Value::Float(_))
    ));
}

// ---------------------------------------------------------------------------
// Limits, budget, cancellation, policy
// ---------------------------------------------------------------------------

fn limited(limits: ExecutionLimits) -> ExpressionLanguage {
    ExpressionLanguage::builder()
        .dialect(Dialect::Strict)
        .limits(limits)
        .build()
        .unwrap()
}

fn limit_of(result: Result<Value, Error>) -> LimitKind {
    match result {
        Err(Error::Limit(e)) => e.limit,
        other => panic!("expected a limit, got {other:?}"),
    }
}

#[test]
fn the_budget_counts_the_same_operations_as_php() {
    for source in [
        "1 + 2 * 3",
        "a * b + c > 10",
        "[1, 2, 3][1] + len('ab')",
        "a > 1 and b < 5 or c == 3",
        "true ? a : b",
        "a ?? 1",
        "1 in 1..10",
        "x in 1..3",
        "max(a, b, c)",
        "a.b",
    ] {
        let mut values = Values::new();
        for (k, v) in [("a", 2), ("b", 3), ("c", 4), ("x", 2)] {
            values.insert(k.into(), Value::Int(v));
        }
        values.insert("a".into(), Value::Int(2));
        let object = DynObject::new("O").property("b", 1).into_value();
        let mut with_object = values.clone();
        if source == "a.b" {
            with_object.insert("a".into(), object);
        }
        // `len` and `intdiv`-style functions exist in Strict only: use the common subset
        let text = source.replace("len('ab')", "count([1, 2])");
        let (strict_result, strict_report) =
            strict().evaluate_with_report(text.as_str(), &with_object);
        let (php_result, php_report) =
            ExpressionLanguage::new().evaluate_with_report(text.as_str(), &with_object);
        assert!(strict_result.is_ok(), "{source}: {strict_result:?}");
        assert!(php_result.is_ok(), "{source}: {php_result:?}");
        assert_eq!(strict_report, php_report, "{source}");
    }
}

#[test]
fn operations_are_limited() {
    let el = limited(ExecutionLimits::unlimited().with_max_operations(5));
    assert!(el.evaluate("1 + 2 + 3", &Values::new()).is_ok());
    assert_eq!(
        limit_of(el.evaluate("1 + 2 + 3 + 4", &Values::new())),
        LimitKind::MaxOperations
    );
    // a short-circuited operand is not charged
    let el = limited(ExecutionLimits::unlimited().with_max_operations(3));
    assert_eq!(
        el.evaluate("false and (1 + 2 + 3 > 0)", &Values::new()),
        Ok(Value::Bool(false))
    );
}

#[test]
fn sizes_depth_and_calls_are_limited() {
    let el = limited(ExecutionLimits::unlimited().with_max_string_length(5));
    assert_eq!(
        el.evaluate("'abc' ~ 'de'", &Values::new()),
        Ok(Value::from("abcde"))
    );
    assert_eq!(
        limit_of(el.evaluate("'abc' ~ 'def'", &Values::new())),
        LimitKind::MaxStringLength
    );

    let el = limited(ExecutionLimits::unlimited().with_max_array_size(3));
    assert!(el.evaluate("[1, 2, 3]", &Values::new()).is_ok());
    assert_eq!(
        limit_of(el.evaluate("[1, 2, 3, 4]", &Values::new())),
        LimitKind::MaxArraySize
    );
    assert_eq!(
        limit_of(el.evaluate("1..4", &Values::new())),
        LimitKind::MaxArraySize
    );

    let el = limited(ExecutionLimits::unlimited().with_max_range_length(10));
    assert_eq!(
        el.evaluate("count(1..10)", &Values::new()),
        Ok(Value::Int(10))
    );
    assert_eq!(
        limit_of(el.evaluate("1..11", &Values::new())),
        LimitKind::MaxRangeLength
    );
    assert_eq!(
        limit_of(el.evaluate("5 in 1..11", &Values::new())),
        LimitKind::MaxRangeLength
    );
    // an empty range costs nothing
    assert_eq!(
        el.evaluate("count(11..1)", &Values::new()),
        Ok(Value::Int(0))
    );

    let el = limited(ExecutionLimits::unlimited().with_max_total_size(100));
    assert_eq!(
        limit_of(el.evaluate("1..100", &Values::new())),
        LimitKind::MaxTotalSize
    );
    assert_eq!(
        limit_of(el.evaluate("50 in 1..100", &Values::new())),
        LimitKind::MaxTotalSize
    );

    let el = limited(ExecutionLimits::unlimited().with_max_function_calls(2));
    assert!(el.evaluate("max(1, 2) + min(3, 4)", &Values::new()).is_ok());
    assert_eq!(
        limit_of(el.evaluate("max(1, 2) + min(3, 4) + count([])", &Values::new())),
        LimitKind::MaxFunctionCalls
    );

    let el = limited(ExecutionLimits::unlimited().with_max_eval_depth(3));
    assert!(el.evaluate("1 + 2", &Values::new()).is_ok());
    assert_eq!(
        limit_of(el.evaluate("1 + (2 + (3 + (4 + 5)))", &Values::new())),
        LimitKind::MaxEvalDepth
    );

    let object = DynObject::new("O")
        .property("p", 1)
        .method("m", |_| Ok(Value::Int(2)))
        .into_value();
    let mut values = Values::new();
    values.insert("o".into(), object);
    let el = limited(ExecutionLimits::unlimited().with_max_property_accesses(1));
    assert!(el.evaluate("o.p", &values).is_ok());
    assert_eq!(
        limit_of(el.evaluate("o.p + o.p", &values)),
        LimitKind::MaxPropertyAccesses
    );
    let el = limited(ExecutionLimits::unlimited().with_max_method_calls(1));
    assert!(el.evaluate("o.m()", &values).is_ok());
    assert_eq!(
        limit_of(el.evaluate("o.m() + o.m()", &values)),
        LimitKind::MaxMethodCalls
    );
}

#[test]
fn the_untrusted_profile_applies() {
    let el = limited(ExecutionLimits::untrusted());
    assert_eq!(el.evaluate("1 + 2", &Values::new()), Ok(Value::Int(3)));
    assert!(matches!(
        el.evaluate("1..2000000", &Values::new()),
        Err(Error::Limit(_)) | Err(Error::Value(_))
    ));
    // regex limits apply to `matches`
    let tight = limited(ExecutionLimits::unlimited().with_max_regex_pattern_length(4));
    assert_eq!(
        tight.evaluate("'abc' matches '/b/'", &Values::new()),
        Ok(Value::Bool(true))
    );
    assert!(matches!(
        tight.evaluate("'abc' matches '/abcdefgh/'", &Values::new()),
        Err(Error::Limit(_))
    ));
}

#[test]
fn cancellation_stops_a_strict_evaluation() {
    let el = strict();
    let token = CancellationToken::new();
    assert_eq!(
        el.evaluate_with_cancellation("1 + 1", &Values::new(), &token),
        Ok(Value::Int(2))
    );
    token.cancel();
    assert_eq!(
        el.evaluate_with_cancellation("1 + 1", &Values::new(), &token),
        Err(Error::Cancelled)
    );
    assert_eq!(
        el.evaluate_with_cancellation("max(1, 2)", &Values::new(), &token),
        Err(Error::Cancelled)
    );
    // a long evaluation is stopped while it runs
    let rule = el.prepare("count(1..1000)", &[]).unwrap();
    let records: Vec<Values> = (0..8).map(|_| Values::new()).collect();
    let out = rule.evaluate_many_parallel_with_cancellation(&records, 2, &token);
    assert!(out.iter().all(|r| *r == Err(Error::Cancelled)));
    assert_eq!(
        rule.evaluate_with_cancellation(&Values::new(), &token),
        Err(Error::Cancelled)
    );
}

#[test]
fn the_access_policy_applies_before_existence() {
    let object = DynObject::new("User")
        .property("name", "Ada")
        .method("greet", |_| Ok(Value::from("hi")))
        .into_value();
    let mut values = Values::new();
    values.insert("u".into(), object);
    let el = ExpressionLanguage::builder()
        .dialect(Dialect::Strict)
        .policy(
            AccessPolicy::allow_all()
                .deny_function("count")
                .deny_property("u.secret")
                .deny_method("u.greet"),
        )
        .build()
        .unwrap();
    assert_eq!(el.evaluate("u.name", &values), Ok(Value::from("Ada")));
    // AccessDenied wins over "unknown property"
    assert!(matches!(
        el.evaluate("u.secret", &values),
        Err(Error::AccessDenied { .. })
    ));
    assert!(matches!(
        el.evaluate("u.greet()", &values),
        Err(Error::AccessDenied { .. })
    ));
    assert!(matches!(
        el.evaluate("count([1])", &Values::new()),
        Err(Error::AccessDenied { .. })
    ));
    assert!(matches!(
        el.evaluate("u.missing", &values),
        Err(Error::Runtime(_))
    ));
}

#[test]
fn array_access_objects_take_int_and_string_keys() {
    #[derive(Debug)]
    struct Bag;
    impl Object for Bag {
        fn class_name(&self) -> String {
            "Bag".into()
        }
        fn is_array_access(&self) -> bool {
            true
        }
        fn offset_get(&self, key: &Value) -> Result<Value, Error> {
            Ok(match key {
                Value::Int(i) => Value::Int(i * 2),
                _ => Value::Null,
            })
        }
    }
    let bag = Value::object(Bag);
    assert_eq!(
        eval_with("b[21]", &[("b", bag.clone())]),
        Ok(Value::Int(42))
    );
    assert_eq!(eval_with("b['x']", &[("b", bag.clone())]), Ok(Value::Null));
    assert_eq!(
        eval_with("b[1.5]", &[("b", bag.clone())]),
        Err(Error::Type(
            "Cannot access offset of type float on Bag".into()
        ))
    );
    assert_eq!(eval_with("b?.[2]", &[("b", bag)]), Ok(Value::Int(4)));
}

// ---------------------------------------------------------------------------
// Kind matrix (21.2): no accidental coercion path
// ---------------------------------------------------------------------------

fn sample(kind: &str) -> Value {
    match kind {
        "null" => Value::Null,
        "bool" => Value::Bool(true),
        "int" => Value::Int(1),
        "float" => Value::Float(1.5),
        "string" => Value::from("a"),
        "array" => Value::list([Value::Int(1)]),
        "object" => DynObject::new("O").into_value(),
        other => panic!("{other}"),
    }
}

const KINDS: [&str; 7] = ["null", "bool", "int", "float", "string", "array", "object"];

/// The kind pairs a binary operator accepts (and nothing else may succeed).
fn accepted(op: &str, l: &str, r: &str) -> bool {
    let number = |k: &str| matches!(k, "int" | "float");
    match op {
        "+" | "-" | "*" | "/" | "<" | ">" | "<=" | ">=" => {
            (number(l) && number(r))
                || (matches!(op, "<" | ">" | "<=" | ">=") && l == "string" && r == "string")
        }
        // `1 ** 1.5` is fine, and so is a negative exponent with a float; the sample
        // exponent 1 is not negative
        "**" => number(l) && number(r),
        "%" | "&" | "|" | "^" => l == "int" && r == "int",
        "<<" | ">>" => l == "int" && r == "int",
        "~" | "contains" | "starts with" | "ends with" | "matches" => {
            l == "string" && r == "string"
        }
        ".." => l == "int" && r == "int",
        "and" | "or" | "xor" | "&&" | "||" => l == "bool" && r == "bool",
        "in" | "not in" => r == "array",
        "==" | "!=" | "===" | "!==" => true,
        other => panic!("{other}"),
    }
}

#[test]
fn the_binary_kind_matrix_has_no_coercion_path() {
    let el = strict();
    let operators = [
        "+",
        "-",
        "*",
        "/",
        "%",
        "**",
        "~",
        "&",
        "|",
        "^",
        "<<",
        ">>",
        "<",
        ">",
        "<=",
        ">=",
        "==",
        "!=",
        "===",
        "!==",
        "in",
        "not in",
        "contains",
        "starts with",
        "ends with",
        "matches",
        "..",
        "and",
        "or",
        "xor",
        "&&",
        "||",
    ];
    let mut checked = 0;
    for op in operators {
        for l in KINDS {
            for r in KINDS {
                let mut values = Values::new();
                values.insert("a".into(), sample(l));
                values.insert("b".into(), sample(r));
                // `/` by the sample 1.5 and `matches` with the sample 'a' are fine
                let outcome = el.evaluate(format!("a {op} b").as_str(), &values);
                let ok = accepted(op, l, r);
                match (&outcome, ok) {
                    (Ok(_), true) | (Err(Error::Type(_)), false) => {}
                    // the sample pattern `a` is not a valid regular expression
                    (Err(Error::Syntax(_)), true) if op == "matches" => {}
                    // `and`/`or` short-circuit past a bad right operand
                    (Ok(Value::Bool(_)), false)
                        if matches!(op, "and" | "&&" | "or" | "||") && l == "bool" => {}
                    other => panic!("a {op} b with {l} and {r}: {other:?}"),
                }
                if let Err(Error::Type(message)) = &outcome {
                    assert!(
                        message.contains(&format!(
                            "{} {} {}",
                            sample(l).type_name(),
                            op,
                            sample(r).type_name()
                        )) || message.contains("bool operand")
                            || message.contains("must be of type"),
                        "{message}"
                    );
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, operators.len() * 49);
}

#[test]
fn the_unary_kind_matrix_has_no_coercion_path() {
    let el = strict();
    for op in ["-", "+", "~", "not ", "!"] {
        for kind in KINDS {
            let mut values = Values::new();
            values.insert("a".into(), sample(kind));
            let outcome = el.evaluate(format!("{op}a").as_str(), &values);
            let ok = match op {
                "-" | "+" => matches!(kind, "int" | "float"),
                "~" => kind == "int",
                _ => kind == "bool",
            };
            assert_eq!(outcome.is_ok(), ok, "{op}{kind}: {outcome:?}");
            if !ok {
                assert!(matches!(outcome, Err(Error::Type(_))), "{op}{kind}");
            }
        }
    }
    // a condition is a bool, and only a bool
    for kind in KINDS {
        let mut values = Values::new();
        values.insert("a".into(), sample(kind));
        let outcome = el.evaluate("a ? 1 : 2", &values);
        assert_eq!(outcome.is_ok(), kind == "bool", "{kind}");
    }
}

#[test]
fn the_functions_take_only_their_kinds() {
    let el = strict();
    let accepts = |function: &str, kind: &str| match function {
        "count" => kind == "array",
        "len" => kind == "string",
        "str" => matches!(kind, "string" | "int" | "float" | "bool"),
        // 'a' is not a number: the string sample fails with a ValueError, not a TypeError
        "int" | "float" => matches!(kind, "int" | "float" | "string"),
        "floor" | "ceil" | "round" => matches!(kind, "int" | "float"),
        _ => unreachable!(),
    };
    for function in [
        "count", "len", "str", "int", "float", "floor", "ceil", "round",
    ] {
        for kind in KINDS {
            let mut values = Values::new();
            values.insert("a".into(), sample(kind));
            let outcome = el.evaluate(format!("{function}(a)").as_str(), &values);
            if accepts(function, kind) {
                assert!(
                    !matches!(outcome, Err(Error::Type(_))),
                    "{function}({kind}): {outcome:?}"
                );
            } else {
                assert!(
                    matches!(outcome, Err(Error::Type(_))),
                    "{function}({kind}): {outcome:?}"
                );
            }
        }
    }
    for kind in KINDS {
        let mut values = Values::new();
        values.insert("a".into(), sample(kind));
        let outcome = el.evaluate("intdiv(a, 1)", &values);
        assert_eq!(
            outcome.is_ok(),
            kind == "int",
            "intdiv({kind}): {outcome:?}"
        );
        // min / max over a single value that is not an array
        assert!(matches!(
            el.evaluate("max(a)", &values),
            Err(Error::Type(_)) | Ok(_)
        ));
    }
}

// ---------------------------------------------------------------------------
// Spot checks of the rules the vectors state
// ---------------------------------------------------------------------------

#[test]
fn exact_comparison_of_integers_and_floats() {
    assert_eq!(
        eval("9007199254740993 == 9007199254740992.0"),
        Ok(Value::Bool(false))
    );
    assert_eq!(
        eval("9007199254740992 == 9007199254740992.0"),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval("9007199254740993 > 9007199254740992.0"),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval("-9223372036854775808 == -9223372036854775808.0"),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval("9223372036854775807 < 9223372036854775808.0"),
        Ok(Value::Bool(true))
    );
    assert_eq!(
        eval("1 < 1.5 and 2 > 1.5 and -1 > -1.5"),
        Ok(Value::Bool(true))
    );
    assert_eq!(eval("5 in 1..9"), Ok(Value::Bool(true)));
    assert_eq!(eval("5.0 in 1..9"), Ok(Value::Bool(true)));
    assert_eq!(eval("5.5 in 1..9"), Ok(Value::Bool(false)));
    assert_eq!(eval("10 in 1..9"), Ok(Value::Bool(false)));
    assert_eq!(eval("'5' in 1..9"), Ok(Value::Bool(false)));
    assert_eq!(eval("5 not in 1..9"), Ok(Value::Bool(false)));
    assert_eq!(eval("5 in 9..1"), Ok(Value::Bool(false)));
    assert!(matches!(eval("1 in 'a'..'c'"), Err(Error::Type(_))));
    assert!(matches!(eval("1 in 1..2.5"), Err(Error::Type(_))));
}

#[test]
fn the_error_that_wins_is_the_one_the_spec_orders() {
    // operands first (left to right), then kinds, then non-finite operands, zero divisors, overflow
    assert_eq!(
        eval("'a' / 0"),
        Err(Error::Type(
            "Unsupported operand types: string / int".into()
        ))
    );
    assert_eq!(
        eval("1 / 0"),
        Err(Error::DivisionByZero("Division by zero.".into()))
    );
    let nan = Value::Float(f64::NAN);
    assert!(matches!(
        eval_with("x + 'a'", &[("x", nan.clone())]),
        Err(Error::Type(_))
    ));
    assert!(matches!(
        eval_with("x / 0", &[("x", nan)]),
        Err(Error::Value(_))
    ));
    assert!(matches!(eval("1e308 * 10"), Err(Error::Arithmetic(_))));
}

#[test]
fn hash_keys_are_never_normalised() {
    assert_eq!(eval("count({1: 'a', '1': 'b'})"), Ok(Value::Int(2)));
    assert_eq!(eval("{'12': 'x'}['12']"), Ok(Value::from("x")));
    assert!(matches!(eval("{'12': 'x'}[12]"), Err(Error::Runtime(_))));
    assert_eq!(
        eval("{(1.5): 'x'}"),
        Err(Error::Type(
            "Cannot access offset of type float on array".into()
        ))
    );
    assert_eq!(eval("{(1 + 1): 'x'}[2]"), Ok(Value::from("x")));
    assert_eq!(eval("{('a' ~ 'b'): 1}['ab']"), Ok(Value::Int(1)));
    assert_eq!(
        eval(r#"{'a"b\\': 1}['x']"#),
        Err(Error::Runtime(r#"Undefined array key "x"."#.into()))
    );
    assert_eq!(
        eval(r#"{'a': 1}['a"b']"#),
        Err(Error::Runtime(r#"Undefined array key "a\"b"."#.into()))
    );
}

// ---------------------------------------------------------------------------
// Properties: where Strict and Php agree, and what Strict never does
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

fn int_corpus(rng: &mut Rng) -> i64 {
    *rng.pick(&[
        0,
        1,
        -1,
        2,
        7,
        -7,
        100,
        1 << 40,
        i64::MAX,
        i64::MIN,
        i64::MAX - 1,
        i64::MIN + 1,
        3037000499,
    ])
}

fn string_corpus(rng: &mut Rng) -> String {
    rng.pick(&[
        "", "a", "abc", "ABC", "é", "日本", "😀x", "ab c", "Zebra", "apple", "b",
    ])
    .to_string()
}

/// Strict and Php return the same value, of the same kind, or fail the same way,
/// wherever Php does not coerce and the dialects do not differ by design.
#[test]
fn strict_and_php_agree_where_php_does_not_coerce() {
    let strict = ExpressionLanguage::with_dialect(Dialect::Strict);
    let php = ExpressionLanguage::new();
    let mut rng = Rng(0x5eed_cafe_f00d_1234);
    let int_ops = [
        "+", "-", "*", "<", ">", "<=", ">=", "==", "!=", "%", "&", "|", "^",
    ];
    let string_ops = ["~", "==", "!=", "contains", "starts with", "ends with"];
    let bool_ops = ["and", "or", "xor", "&&", "||", "==", "!="];
    let mut compared = 0;
    for _ in 0..6000 {
        let mut values = Values::new();
        let source: String = match rng.below(5) {
            0 => {
                values.insert("a".into(), Value::Int(int_corpus(&mut rng)));
                values.insert("b".into(), Value::Int(int_corpus(&mut rng)));
                let op = *rng.pick(&int_ops);
                format!("a {op} b")
            }
            1 => {
                values.insert("a".into(), Value::String(string_corpus(&mut rng)));
                values.insert("b".into(), Value::String(string_corpus(&mut rng)));
                let op = *rng.pick(&string_ops);
                format!("a {op} b")
            }
            2 => {
                values.insert("a".into(), Value::Bool(rng.below(2) == 0));
                values.insert("b".into(), Value::Bool(rng.below(2) == 0));
                let op = *rng.pick(&bool_ops);
                format!("a {op} b")
            }
            3 => {
                let list: Vec<Value> = (0..rng.below(4))
                    .map(|_| Value::Int(rng.below(5) as i64))
                    .collect();
                values.insert("a".into(), Value::Int(rng.below(5) as i64));
                values.insert("b".into(), Value::list(list));
                let op = *rng.pick(&["in", "not in"]);
                format!("a {op} b")
            }
            _ => {
                values.insert("a".into(), Value::Int(int_corpus(&mut rng) % 1000));
                values.insert("b".into(), Value::Int(int_corpus(&mut rng) % 1000));
                values.insert("c".into(), Value::Bool(rng.below(2) == 0));
                (*rng.pick(&[
                    "c ? a : b",
                    "not c or a > b",
                    "(a + b) * 2 - a",
                    "[a, b][1]",
                    "max(a, b)",
                    "min([a, b])",
                    "count([a, b])",
                ]))
                .to_owned()
            }
        };
        let s = strict.evaluate(source.as_str(), &values);
        let p = php.evaluate(source.as_str(), &values);
        // Php's `<` on strings is numeric when both are numeric-looking: the corpus has none.
        match (&s, &p) {
            (Ok(a), Ok(b)) => assert!(
                same(a, b) || {
                    // `%` and bit operations of Php truncate floats: the corpus has no floats
                    false
                },
                "{source} with {values:?}: strict {a:?}, php {b:?}"
            ),
            (Err(a), Err(b)) => assert_eq!(
                a.kind(),
                b.kind(),
                "{source} with {values:?}: {a:?} vs {b:?}"
            ),
            // Php wraps to a float on overflow, Strict says so; Strict never accepts more kinds
            (Err(Error::Arithmetic(_)), Ok(Value::Float(_))) => {}
            (Ok(a), Err(b)) => panic!("{source} with {values:?}: strict {a:?}, php {b:?}"),
            (Err(a), Ok(b)) => panic!("{source} with {values:?}: strict {a:?}, php {b:?}"),
        }
        compared += 1;
    }
    assert_eq!(compared, 6000);
}

/// Equality is total, an equivalence on a corpus, and the aliases are the same operator.
#[test]
fn equality_is_total_and_an_equivalence() {
    let corpus = [
        Value::Null,
        Value::Bool(true),
        Value::Bool(false),
        Value::Int(0),
        Value::Int(1),
        Value::Int(-1),
        Value::Int(9007199254740993),
        Value::Float(0.0),
        Value::Float(-0.0),
        Value::Float(1.0),
        Value::Float(1.5),
        Value::Float(9007199254740992.0),
        Value::from(""),
        Value::from("0"),
        Value::from("1"),
        Value::from("a"),
        Value::list([]),
        Value::list([Value::Int(1)]),
        Value::list([Value::Float(1.0)]),
        Value::list([Value::from("1")]),
        DynObject::new("O").into_value(),
    ];
    let el = strict();
    let eq = |a: &Value, b: &Value, op: &str| {
        let mut values = Values::new();
        values.insert("a".into(), a.clone());
        values.insert("b".into(), b.clone());
        match el.evaluate(format!("a {op} b").as_str(), &values) {
            Ok(Value::Bool(b)) => b,
            other => panic!("{a:?} {op} {b:?}: {other:?}"),
        }
    };
    for a in &corpus {
        assert!(eq(a, a, "=="), "{a:?}");
        for b in &corpus {
            let forward = eq(a, b, "==");
            assert_eq!(forward, eq(b, a, "=="), "{a:?} {b:?}");
            assert_eq!(!forward, eq(a, b, "!="));
            assert_eq!(forward, eq(a, b, "==="));
            assert_eq!(!forward, eq(a, b, "!=="));
            for c in &corpus {
                if forward && eq(b, c, "==") {
                    assert!(eq(a, c, "=="), "{a:?} {b:?} {c:?}");
                }
            }
        }
    }
}

/// Checked integer arithmetic: `Ok` exactly when the exact result fits.
#[test]
fn integer_arithmetic_is_checked() {
    let el = strict();
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for _ in 0..4000 {
        let (a, b) = (int_corpus(&mut rng), int_corpus(&mut rng));
        let mut values = Values::new();
        values.insert("a".into(), Value::Int(a));
        values.insert("b".into(), Value::Int(b));
        for (op, expected) in [
            ("+", a.checked_add(b)),
            ("-", a.checked_sub(b)),
            ("*", a.checked_mul(b)),
        ] {
            let got = el.evaluate(format!("a {op} b").as_str(), &values);
            match expected {
                Some(n) => assert_eq!(got, Ok(Value::Int(n)), "{a} {op} {b}"),
                None => assert_eq!(
                    got,
                    Err(Error::Arithmetic(format!("Integer overflow: {a} {op} {b}")))
                ),
            }
        }
        let got = el.evaluate("-a", &values);
        match a.checked_neg() {
            Some(n) => assert_eq!(got, Ok(Value::Int(n))),
            None => assert!(matches!(got, Err(Error::Arithmetic(_)))),
        }
        let got = el.evaluate("a % b", &values);
        if b == 0 {
            assert_eq!(got, Err(Error::DivisionByZero("Modulo by zero.".into())));
        } else {
            assert_eq!(got, Ok(Value::Int(a.checked_rem(b).unwrap_or(0))));
        }
        let got = el.evaluate("intdiv(a, b)", &values);
        match (b, a.checked_div(b)) {
            (0, _) => assert!(matches!(got, Err(Error::DivisionByZero(_)))),
            (_, Some(n)) => assert_eq!(got, Ok(Value::Int(n))),
            (_, None) => assert!(matches!(got, Err(Error::Arithmetic(_)))),
        }
        // `/` is always a float, whatever the values
        if b != 0 {
            assert!(matches!(el.evaluate("a / b", &values), Ok(Value::Float(f)) if f.is_finite()));
        }
        let exponent = rng.below(70) as i64;
        values.insert("n".into(), Value::Int(exponent));
        let got = el.evaluate("a ** n", &values);
        match u32::try_from(exponent).ok().and_then(|e| a.checked_pow(e)) {
            Some(n) => assert_eq!(got, Ok(Value::Int(n)), "{a} ** {exponent}"),
            None => assert!(
                matches!(got, Err(Error::Arithmetic(_))),
                "{a} ** {exponent}: {got:?}"
            ),
        }
    }
}

/// Ordering is total on strings (code points) and on numbers, and agrees with `==`.
#[test]
fn ordering_is_total_on_strings_and_numbers() {
    let el = strict();
    let mut rng = Rng(0xfeed_beef_0bad_f00d);
    for _ in 0..3000 {
        let (a, b) = (string_corpus(&mut rng), string_corpus(&mut rng));
        let mut values = Values::new();
        values.insert("a".into(), Value::String(a.clone()));
        values.insert("b".into(), Value::String(b.clone()));
        let get =
            |op: &str| el.evaluate(format!("a {op} b").as_str(), &values) == Ok(Value::Bool(true));
        assert_eq!(get("<"), a.chars().cmp(b.chars()).is_lt(), "{a:?} < {b:?}");
        assert_eq!(get("<"), a.as_bytes() < b.as_bytes());
        assert_eq!(get("<="), get("<") || get("=="));
        assert_eq!(get(">="), get(">") || get("=="));
        assert_eq!(
            [get("<"), get("=="), get(">")]
                .iter()
                .filter(|x| **x)
                .count(),
            1
        );
    }
    let numbers = [
        Value::Int(0),
        Value::Int(-3),
        Value::Int(7),
        Value::Int(9007199254740993),
        Value::Int(i64::MAX),
        Value::Int(i64::MIN),
        Value::Float(-0.0),
        Value::Float(0.5),
        Value::Float(7.0),
        Value::Float(9007199254740992.0),
        Value::Float(9223372036854775808.0),
        Value::Float(-9223372036854775808.0),
        Value::Float(-1e300),
    ];
    for a in &numbers {
        for b in &numbers {
            let mut values = Values::new();
            values.insert("a".into(), a.clone());
            values.insert("b".into(), b.clone());
            let get = |op: &str| {
                el.evaluate(format!("a {op} b").as_str(), &values) == Ok(Value::Bool(true))
            };
            assert_eq!(
                [get("<"), get("=="), get(">")]
                    .iter()
                    .filter(|x| **x)
                    .count(),
                1,
                "{a:?} {b:?}"
            );
            assert_eq!(get("<="), get("<") || get("=="));
        }
    }
}

/// No successful evaluation yields a non-finite float.
#[test]
fn floats_stay_finite() {
    let el = strict();
    let mut rng = Rng(0xabad_1dea_5eed_0001);
    let floats = [
        0.0, -0.0, 1.5, -2.5, 1e308, -1e308, 1e-308, 5e-324, 3.0, 0.1, 1e154, 1e155,
    ];
    for _ in 0..4000 {
        let (a, b) = (*rng.pick(&floats), *rng.pick(&floats));
        let mut values = Values::new();
        values.insert("a".into(), Value::Float(a));
        values.insert("b".into(), Value::Float(b));
        values.insert("i".into(), Value::Int(int_corpus(&mut rng)));
        for source in [
            "a + b", "a - b", "a * b", "a / b", "a ** b", "a * i", "i / b", "a ** i", "-a", "a + i",
        ] {
            if let Ok(Value::Float(f)) = el.evaluate(source, &values) {
                assert!(f.is_finite(), "{source} with {a} {b}");
            }
        }
    }
}

/// A conversion round trip.
#[test]
fn conversions_round_trip() {
    let el = strict();
    let mut rng = Rng(0x00c0_ffee_cafe_0002);
    for _ in 0..2000 {
        let n = int_corpus(&mut rng);
        let s = string_corpus(&mut rng);
        let t = string_corpus(&mut rng);
        let mut values = Values::new();
        values.insert("n".into(), Value::Int(n));
        values.insert("s".into(), Value::String(s.clone()));
        values.insert("t".into(), Value::String(t.clone()));
        assert_eq!(
            el.evaluate("int(str(n)) == n", &values),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            el.evaluate("len(s ~ t) == len(s) + len(t)", &values),
            Ok(Value::Bool(true))
        );
        let f = (rng.next() as i64 as f64) / 1024.0;
        if f.is_finite() {
            values.insert("f".into(), Value::Float(f));
            assert_eq!(
                el.evaluate("float(str(f)) == f", &values),
                Ok(Value::Bool(true)),
                "{f}"
            );
        }
        assert_eq!(
            el.evaluate("str(int(str(n))) == str(n)", &values),
            Ok(Value::Bool(true))
        );
    }
}

/// `??` is exactly absence, and `?.` guards `null` only.
#[test]
fn coalesce_is_exactly_absence() {
    let user = DynObject::new("User")
        .property("name", "Ada")
        .property("email", Value::Null)
        .into_value();
    let list = Value::list([Value::Int(1)]);
    let hash = {
        let mut a = Array::new();
        a.insert(Key::Str("k".into()), Value::Null);
        Value::Array(a)
    };
    let vars = |extra: &[(&str, Value)]| {
        let mut values = Values::new();
        values.insert("u".into(), user.clone());
        values.insert("l".into(), list.clone());
        values.insert("h".into(), hash.clone());
        values.insert("n".into(), Value::Null);
        values.insert("i".into(), Value::Int(1));
        values.insert("s".into(), Value::from("abc"));
        for (k, v) in extra {
            values.insert((*k).to_owned(), v.clone());
        }
        values
    };
    let el = strict();
    let d = Value::from("d");
    for absent in [
        "n ?? 'd'",
        "n.x ?? 'd'",
        "n[0] ?? 'd'",
        "n.x.y ?? 'd'",
        "u.email ?? 'd'",
        "u.nope ?? 'd'",
        "l[5] ?? 'd'",
        "h['k'] ?? 'd'",
        "h['zz'] ?? 'd'",
        "n?.x ?? 'd'",
        "u.nope.deeper ?? 'd'",
    ] {
        let got = el.evaluate(absent, &vars(&[]));
        // `u.nope.deeper`: the property is absent, so `.deeper` has a null receiver
        assert_eq!(got, Ok(d.clone()), "{absent}");
    }
    for present in ["u.name ?? 'd'", "l[0] ?? 'd'", "i ?? 'd'", "s ?? 'd'"] {
        let got = el.evaluate(present, &vars(&[]));
        assert!(matches!(got, Ok(ref v) if *v != d), "{present}: {got:?}");
    }
    for wrong_kind in [
        "i.x ?? 'd'",
        "s[0] ?? 'd'",
        "i[0] ?? 'd'",
        "s.length ?? 'd'",
        "l.x ?? 'd'",
        "u[0] ?? 'd'",
    ] {
        assert!(
            matches!(el.evaluate(wrong_kind, &vars(&[])), Err(Error::Runtime(_))),
            "{wrong_kind}"
        );
    }
    // errors inside the left operand propagate
    assert!(matches!(
        el.evaluate("(1 / 0) ?? 'd'", &vars(&[])),
        Err(Error::DivisionByZero(_))
    ));
    assert!(matches!(
        el.evaluate("(1 + 'a') ?? 'd'", &vars(&[])),
        Err(Error::Type(_))
    ));
    // `?.` guards null and nothing else
    assert!(matches!(
        el.evaluate("u?.nope", &vars(&[])),
        Err(Error::Runtime(_))
    ));
    assert_eq!(el.evaluate("n?.a.b.c", &vars(&[])), Ok(Value::Null));
    assert_eq!(el.evaluate("n?.a[0].b()", &vars(&[])), Ok(Value::Null));
}

/// `false and E` and `true or E` do not evaluate `E`; `null ?? E` does.
#[test]
fn short_circuit_does_not_evaluate_the_right_side() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let mut el = strict();
    let counter = calls.clone();
    el.register(
        "probe",
        |_| String::new(),
        move |_, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(Value::Bool(true))
        },
    )
    .unwrap();
    let run = |source: &str| el.evaluate(source, &Values::new());
    assert_eq!(run("false and probe()"), Ok(Value::Bool(false)));
    assert_eq!(run("true or probe()"), Ok(Value::Bool(true)));
    assert_eq!(run("false && probe()"), Ok(Value::Bool(false)));
    assert_eq!(run("1 ?? probe()"), Ok(Value::Int(1)));
    assert_eq!(run("true ? 1 : probe()"), Ok(Value::Int(1)));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(run("null ?? probe()"), Ok(Value::Bool(true)));
    assert_eq!(run("true and probe()"), Ok(Value::Bool(true)));
    assert_eq!(run("true xor probe()"), Ok(Value::Bool(false)));
    assert_eq!(run("false xor probe()"), Ok(Value::Bool(true)));
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

/// Two evaluations give the same result and the same counters.
#[test]
fn evaluation_is_deterministic() {
    let el = strict();
    let mut values = Values::new();
    values.insert("a".into(), Value::Int(7));
    for source in [
        "a * 2 + 1 > 10",
        "[a, a + 1][1]",
        "count(1..a)",
        "a ?? 3",
        "'x' ~ str(a)",
    ] {
        let first = el.evaluate_with_report(source, &values);
        let second = el.evaluate_with_report(source, &values);
        assert_eq!(first, second, "{source}");
    }
}

#[test]
fn evaluate_nodes_and_node_evaluate_follow_the_dialect() {
    let el = strict();
    let parsed = el.parse("1 + 2", &[], 0).unwrap();
    assert_eq!(
        parsed.nodes().evaluate(el.functions(), &Values::new()),
        Ok(Value::Int(3))
    );
    let parsed = el.parse("'1' + 2", &[], 0).unwrap();
    assert!(parsed
        .nodes()
        .evaluate(el.functions(), &Values::new())
        .is_err());
    assert!(el.evaluate_nodes(parsed.nodes(), &Values::new()).is_err());
}

#[test]
fn schema_validation_knows_the_strict_rules() {
    use expression_language::schema::Schema;
    let el = strict();
    let schema = Schema::new()
        .string("name")
        .number("n")
        .boolean("flag")
        .closed();
    // arithmetic on a string is a definite error in Strict (a warning in Php)
    let found = el.validate("name * 2", &schema).unwrap();
    assert_eq!(found[0].severity, Severity::Error);
    assert_eq!(found[0].code, "EL006");
    let php = ExpressionLanguage::new()
        .validate("name * 2", &schema)
        .unwrap();
    assert_ne!(php[0].severity, Severity::Error);
    // valid Strict expressions raise nothing
    for source in [
        "n * 2 + 1 > 10",
        "n / 2",
        "len(name) > 3 and flag",
        "name ~ str(n)",
        "name matches '/^a/' and flag",
        "flag ? n : 0",
        "n in 1..10",
        "intdiv(7, 2) % 3 == 0",
        "round(n / 3) == 2",
        "name == 'x' or name != 'y'",
        "[1, 2, 3][0] + max(1, 2)",
        "name ?? 'anonymous'",
    ] {
        let found = el.validate(source, &schema).unwrap();
        assert!(found.is_empty(), "{source}: {found:?}");
    }
    // a concatenation of a number, a division by a zero literal
    assert_eq!(
        el.validate("name ~ n", &schema).unwrap()[0].severity,
        Severity::Error
    );
    assert_eq!(
        el.validate("n / 0", &schema).unwrap()[0].severity,
        Severity::Error
    );
}

/// Spec 18.2: `Strict` dumps like `Php`, so a literal receiver keeps its parentheses and the dump
/// parses again (found by the `roundtrip` fuzz target with `(1).f`).
#[test]
fn dump_of_a_literal_receiver_parses_again() {
    let mut el = expression_language::ExpressionLanguage::new();
    el.set_dialect(expression_language::Dialect::Strict)
        .unwrap();
    for source in [
        "(1).f",
        "(1.5).f",
        "(\"a\").f",
        "(null).f",
        "(true)[0]",
        "(1).f()",
    ] {
        let parsed = el.parse(source, &[], 0).expect(source);
        let dump = parsed
            .nodes()
            .dump_with(expression_language::Dialect::Strict);
        assert_eq!(dump, parsed.nodes().dump(), "{source}");
        let again = el.parse(dump.as_str(), &[], 0).expect(&dump);
        assert_eq!(again.nodes().dump(), parsed.nodes().dump(), "{source}");
    }
}
