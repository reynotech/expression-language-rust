//! Reproducers of the problems found by `tests/property.rs` and the fuzz targets (`fuzz/`).
//!
//! A test marked `#[ignore = "known limitation, faithful to the reference: <id>"]` fails today: it states the behaviour the engine should have,
//! with the smallest input that shows the problem. Remove the attribute when the bug is fixed (the test then
//! guards against its return). Ids are referenced from `tests/property.rs` (the generators steer clear of the
//! shapes listed there) and from `fuzz/fuzz_targets/roundtrip.rs`.
//!
//! Run the known failures with `cargo test --test regressions -- --ignored`.
#![allow(clippy::approx_constant)]

use expression_language::*;
use std::sync::Arc;

fn engine(dialect: Dialect) -> ExpressionLanguage {
    ExpressionLanguage::builder()
        .dialect(dialect)
        .deprecation_handler(Arc::new(|_| {}))
        .build()
        .unwrap()
}

/// `dump()` must read back: it parses again, to a tree with the same dump and the same value.
fn assert_dump_reads_back(dialect: Dialect, source: &str, variables: &[(&str, Value)]) {
    let el = engine(dialect);
    let mut values = Values::new();
    for (name, value) in variables {
        values.insert((*name).to_owned(), value.clone());
    }
    let names: Vec<Name> = values.keys().map(|k| Name::new(k.as_str())).collect();
    let parsed = el.parse(source, &names, 0).unwrap();
    let dump = parsed.nodes().dump_with(dialect);
    let again = el
        .parse(dump.as_str(), &names, 0)
        .unwrap_or_else(|e| panic!("the dump {dump:?} of {source:?} does not parse: {e}"));
    assert_eq!(
        again.nodes().dump_with(dialect),
        dump,
        "the dump of {source:?} is not idempotent"
    );
    let canonical = |r: Result<Value>| match r {
        // JS numbers are doubles: 1000 and 1000.0 are one value
        Ok(v) => format!("{v:?}").replace(".0)", ")").replace("Float", "Int"),
        Err(e) => e.kind().to_owned(),
    };
    assert_eq!(
        canonical(el.evaluate_nodes(parsed.nodes(), &values)),
        canonical(el.evaluate_nodes(again.nodes(), &values)),
        "the dump {dump:?} of {source:?} evaluates differently"
    );
}

// ---------------------------------------------------------------------------
// dump() of the PHP dialect
// ---------------------------------------------------------------------------

/// DUMP-1. A literal too large for a float (`1e999`) is `INF`, which `dump()` prints as the name `INF`: it
/// cannot be parsed again (an unknown variable). Symfony prints `INF` as well, so this is a limitation shared
/// with the reference rather than a divergence.
#[test]
#[ignore = "known limitation, faithful to the reference: DUMP-1"]
fn dump_of_an_infinite_float_reads_back() {
    assert_dump_reads_back(Dialect::Php, "1e999", &[]);
    assert_dump_reads_back(Dialect::Js, "1e999", &[]);
}

/// DUMP-2. An undefined variable guarded by `??` is a `NullCoalescedName`, dumped as `q ?? null`. Parsed again
/// that is `q ?? null` guarding `q`, whose dump is `(q ?? null) ?? (null)`: every round trip makes the dump longer
/// (Symfony's `NullCoalescedNameNode::dump()` does the same).
#[test]
#[ignore = "known limitation, faithful to the reference: DUMP-2"]
fn dump_of_a_guarded_undefined_variable_is_idempotent() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = engine(dialect);
        let first = el
            .parse("q ?? 1", &[], 0)
            .unwrap()
            .nodes()
            .dump_with(dialect);
        let second = el
            .parse(first.as_str(), &[], 0)
            .unwrap()
            .nodes()
            .dump_with(dialect);
        assert_eq!(first, second, "{dialect:?}");
    }
}

/// DUMP-3. A variable may be named like an operator word when it is glued to symbols (`in*t` is the variable `in`
/// times `t`), but its dump `(in * t)` has the word followed by a space, which is the operator.
#[test]
#[ignore = "known limitation, faithful to the reference: DUMP-3"]
fn dump_of_a_variable_named_like_an_operator_reads_back() {
    for dialect in [Dialect::Php, Dialect::Js] {
        assert_dump_reads_back(
            dialect,
            "in*t",
            &[("in", Value::Int(2)), ("t", Value::Int(3))],
        );
    }
}

// ---------------------------------------------------------------------------
// dump() of the JS dialect (the dump follows the TypeScript port, whose output is not meant to be parsed
// again: these are the places where it cannot be)
// ---------------------------------------------------------------------------

/// JS-DUMP-1. A member access on a scalar literal is dumped without the parentheses the PHP dump adds:
/// `(0).p()` becomes `0.p()`, which does not parse.
#[test]
#[ignore = "known limitation, faithful to the reference: JS-DUMP-1"]
fn js_dump_of_a_member_access_on_a_literal_reads_back() {
    assert_dump_reads_back(Dialect::Js, "(0).p()", &[]);
    assert_dump_reads_back(Dialect::Js, "('a').length", &[]);
    assert_dump_reads_back(Dialect::Js, "(1)[0]", &[]);
}

/// JS-DUMP-2. A NUL in a string is dumped as `\000`; the JS lexer keeps escapes other than `\\`, `\'` and
/// `\"` verbatim, so the string read back is four characters long and its dump escapes the backslash.
#[test]
#[ignore = "known limitation, faithful to the reference: JS-DUMP-2"]
fn js_dump_of_a_string_with_nul_reads_back() {
    assert_dump_reads_back(Dialect::Js, "'a\0b'", &[]);
}

/// JS-DUMP-3. `a ?? b` is dumped without outer parentheses, so inside another operator the dump binds
/// differently when it is parsed again: `0 or (0 ?? 1)` becomes `(0 or (0) ?? (1))`, read back as
/// `(0 or 0) ?? 1`.
#[test]
#[ignore = "known limitation, faithful to the reference: JS-DUMP-3"]
fn js_dump_of_a_null_coalescing_inside_an_operator_reads_back() {
    assert_dump_reads_back(Dialect::Js, "0 or (null ?? 1)", &[]);
    assert_dump_reads_back(
        Dialect::Js,
        "(a ?? b) ?: 1",
        &[("a", Value::Null), ("b", Value::Int(2))],
    );
}

/// JS-DUMP-4. A computed hash key is dumped as the JavaScript string of its constant value, which for any
/// expression that is not a literal is `"undefined"`: `{(not 0): 0}` becomes `{"undefined": 0}`.
#[test]
#[ignore = "known limitation, faithful to the reference: JS-DUMP-4"]
fn js_dump_of_a_computed_hash_key_reads_back() {
    assert_dump_reads_back(Dialect::Js, "{(not 0): 0}", &[]);
    assert_dump_reads_back(Dialect::Js, "{(a): 0}", &[("a", Value::from("k"))]);
}

/// JS-DUMP-5. The JS dump lists the keys of a hash the way a JavaScript object does (integer keys first, a
/// repeated key once), while the evaluator keeps the insertion order and evaluates every value: the dump of
/// `{'': 2, 0: 3}` is `{"0": 3, "": 2}`, which evaluates to the elements in the other order.
#[test]
#[ignore = "known limitation, faithful to the reference: JS-DUMP-5"]
fn js_dump_of_a_hash_keeps_the_element_order() {
    let el = engine(Dialect::Js);
    let source = "implode({'': 2, 0: 3})";
    let el = {
        let mut el = el;
        el.register_provider(&expression_language::providers::ArrayProvider)
            .unwrap();
        el
    };
    let parsed = el.parse(source, &[], 0).unwrap();
    let dump = parsed.nodes().dump_with(Dialect::Js);
    let again = el.parse(dump.as_str(), &[], 0).unwrap();
    assert_eq!(
        el.evaluate_nodes(parsed.nodes(), &Values::new()),
        el.evaluate_nodes(again.nodes(), &Values::new()),
        "{dump}"
    );
}

// ---------------------------------------------------------------------------
// limits
// ---------------------------------------------------------------------------

/// RANGE-1. A range above PHP's own cap of 2^30 elements reports PHP's `ValueError` even when the host set
/// `max_range_length`, where every smaller range over the limit reports `Error::Limit` with
/// `LimitKind::MaxRangeLength`. A host matching on the limit error misses the largest ranges.
#[test]
fn a_huge_range_over_a_custom_limit_is_a_limit_error() {
    let el = ExpressionLanguage::builder()
        .limits(ExecutionLimits::untrusted().with_max_range_length(100))
        .build()
        .unwrap();
    for source in [
        "1 .. 1000",
        "1 .. 2000000000",
        "(-5000000000) .. 5000000000",
    ] {
        match el.evaluate(source, &Values::new()) {
            Err(Error::Limit(l)) => assert_eq!(l.limit, LimitKind::MaxRangeLength, "{source}"),
            other => panic!("{source}: expected a limit error, got {other:?}"),
        }
    }
}

/// RANGE-2. With every limit lifted, the JS dialect used to try to allocate a range of 9e18 elements.
/// An absolute cap of 2^30 elements now applies in both dialects.
#[test]
fn an_unlimited_js_range_is_still_capped() {
    let mut el = ExpressionLanguage::builder()
        .dialect(Dialect::Js)
        .limits(ExecutionLimits::unlimited())
        .build()
        .unwrap();
    let _ = &mut el;
    let err = el
        .evaluate("(0 - 9223372036854775807 - 1) .. 0", &Values::new())
        .unwrap_err();
    assert!(
        matches!(err, Error::Value(_)),
        "expected a range error, got {err:?}"
    );
}
