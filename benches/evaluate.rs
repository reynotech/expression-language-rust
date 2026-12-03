//! Evaluation. Every group keeps the setup (runtime, parse, variables, objects)
//! outside the timed closure.
//!
//! The first group exposes AUDIT.md finding M2, four ways to run the same tree:
//! * `node`      : `Node::evaluate` on a pre-parsed tree (default budget, no limits)
//! * `nodes`     : `ExpressionLanguage::evaluate_nodes` (budget from the instance limits)
//! * `parsed`    : `evaluate(&ParsedExpression)`, which skips the cache key but still
//!   builds the names `Vec`
//! * `str`       : `evaluate(&str)`, the end-to-end path (names, key, rawurlencode, cache hit)

mod common;

use common::{big_list, case, cases, DIALECTS};
use criterion::{criterion_group, criterion_main, Criterion};
use expression_language::{ExecutionLimits, ExpressionLanguage, Value, Values};
use std::hint::black_box;

/// M2: the layers around the evaluation, per shared expression.
fn layers(c: &mut Criterion) {
    for (dname, dialect) in DIALECTS {
        let mut group = c.benchmark_group(format!("evaluate/layers/{dname}"));
        let el = ExpressionLanguage::with_dialect(dialect);
        for case in cases() {
            let parsed = common::warm(&el, case);
            let values = &case.values;
            group.bench_function(format!("{}/node", case.id), |b| {
                b.iter(|| {
                    parsed
                        .nodes()
                        .evaluate(el.functions(), black_box(values))
                        .unwrap()
                })
            });
            group.bench_function(format!("{}/nodes", case.id), |b| {
                b.iter(|| {
                    el.evaluate_nodes(parsed.nodes(), black_box(values))
                        .unwrap()
                })
            });
            group.bench_function(format!("{}/parsed", case.id), |b| {
                b.iter(|| el.evaluate(&parsed, black_box(values)).unwrap())
            });
            group.bench_function(format!("{}/str", case.id), |b| {
                b.iter(|| {
                    el.evaluate(black_box(case.expr.as_str()), black_box(values))
                        .unwrap()
                })
            });
        }
        group.finish();
    }
}

/// The end-to-end overhead grows with the number of variables passed in.
fn by_variable_count(c: &mut Criterion) {
    let mut group = c.benchmark_group("evaluate/by_variable_count");
    let case = case("arith_small");
    let el = ExpressionLanguage::new();
    let parsed = common::warm(&el, case);
    for extra in [0usize, 5, 20, 100] {
        let values = common::with_unused(&case.values, extra);
        let n = values.len();
        group.bench_function(format!("{n}_vars/node"), |b| {
            b.iter(|| {
                el.evaluate_nodes(parsed.nodes(), black_box(&values))
                    .unwrap()
            })
        });
        // a fresh cache entry per variable set: warm it first
        let names: Vec<_> = values
            .keys()
            .map(|k| expression_language::Name::new(k.as_str()))
            .collect();
        el.parse(case.expr.as_str(), &names, 0).unwrap();
        group.bench_function(format!("{n}_vars/str"), |b| {
            b.iter(|| {
                el.evaluate(black_box(case.expr.as_str()), black_box(&values))
                    .unwrap()
            })
        });
    }
    group.finish();
}

/// Execution limits: default (counts operations only) vs untrusted (tracks depth, measures values).
fn limits(c: &mut Criterion) {
    let mut group = c.benchmark_group("evaluate/limits");
    for id in ["arith_mixed", "rule_complex", "concat", "array_literal"] {
        let case = case(id);
        for (lname, limits) in [
            ("default", ExecutionLimits::default()),
            ("untrusted", ExecutionLimits::untrusted()),
            ("unlimited", ExecutionLimits::unlimited()),
        ] {
            let el = ExpressionLanguage::builder()
                .limits(limits)
                .build()
                .unwrap();
            let parsed = common::warm(&el, case);
            group.bench_function(format!("{id}/{lname}"), |b| {
                b.iter(|| {
                    el.evaluate_nodes(parsed.nodes(), black_box(&case.values))
                        .unwrap()
                })
            });
        }
    }
    group.finish();
}

/// Array-heavy operations that do not fit the small shared cases.
fn arrays(c: &mut Criterion) {
    let mut group = c.benchmark_group("evaluate/arrays");
    let el = ExpressionLanguage::new();
    let mut values = Values::new();
    values.insert("needle".into(), Value::Int(900));
    values.insert("hay".into(), big_list(1000));
    for (name, expr) in [
        ("range_1_1000", "1..1000"),
        ("range_count", "count(1..1000)"),
        ("in_array_1000", "needle in hay"),
        ("in_range_1000", "needle in 1..1000"),
        ("literal_10", "[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]"),
        ("literal_nested", "[[1, 2], [3, 4], {a: [5, 6]}]"),
        ("index_1000", "hay[999]"),
        ("max_1000", "max(hay)"),
    ] {
        let parsed = el
            .parse(
                expr,
                &[
                    expression_language::Name::new("hay"),
                    expression_language::Name::new("needle"),
                ],
                0,
            )
            .unwrap();
        group.bench_function(name, |b| {
            b.iter(|| {
                el.evaluate_nodes(parsed.nodes(), black_box(&values))
                    .unwrap()
            })
        });
    }
    group.finish();
}

/// Property access and method calls on a `DynObject`.
fn objects(c: &mut Criterion) {
    let mut group = c.benchmark_group("evaluate/objects");
    let mut values = Values::new();
    values.insert("user".into(), common::user_object());
    for (dname, dialect) in DIALECTS {
        let el = ExpressionLanguage::with_dialect(dialect);
        for (name, expr) in [
            ("property", "user.name"),
            ("property_chain", "user.address.city"),
            ("property_arith", "user.age + 1"),
            ("null_safe", "user?.name"),
            ("method_0", "user.id()"),
            ("method_1", "user.greet('x')"),
            ("method_3", "user.add(1, 2, 3)"),
            ("method_then_concat", "user.greet(user.name) ~ '!'"),
            ("array_property", "user.tags[1]"),
        ] {
            let parsed = el
                .parse(expr, &[expression_language::Name::new("user")], 0)
                .unwrap();
            group.bench_function(format!("{name}/{dname}"), |b| {
                b.iter(|| {
                    el.evaluate_nodes(parsed.nodes(), black_box(&values))
                        .unwrap()
                })
            });
        }
    }
    group.finish();
}

/// Custom functions vs the built-in `max`.
fn functions(c: &mut Criterion) {
    let mut group = c.benchmark_group("evaluate/functions");
    let mut values = Values::new();
    values.insert("a".into(), Value::Int(21));
    let names = [expression_language::Name::new("a")];
    for (dname, dialect) in DIALECTS {
        let el = common::language_with_functions(dialect);
        for (name, expr) in [
            ("builtin_max", "max(a, 1)"),
            ("custom_1_arg", "double(a)"),
            ("custom_3_args", "add3(a, 1, 2)"),
            ("custom_nested_3", "double(double(double(a)))"),
            ("custom_in_expression", "double(a) + add3(a, a, a) * 2"),
        ] {
            let parsed = el.parse(expr, &names, 0).unwrap();
            group.bench_function(format!("{name}/{dname}"), |b| {
                b.iter(|| {
                    el.evaluate_nodes(parsed.nodes(), black_box(&values))
                        .unwrap()
                })
            });
        }
    }
    group.finish();
}

/// Variable reads clone the value: a 10k-element array read once vs five times.
fn variable_clone(c: &mut Criterion) {
    let mut group = c.benchmark_group("evaluate/variable_clone");
    let big = big_list(10_000);
    let mut values = Values::new();
    values.insert("big".into(), big);
    values.insert("small".into(), big_list(10));
    let names = [
        expression_language::Name::new("big"),
        expression_language::Name::new("small"),
    ];
    let el = ExpressionLanguage::new();
    for (name, expr) in [
        // the whole value is an argument: it must be cloned
        ("count_big_x1", "count(big)"),
        (
            "count_big_x5",
            "count(big) + count(big) + count(big) + count(big) + count(big)",
        ),
        ("count_small_x1", "count(small)"),
        (
            "count_small_x5",
            "count(small) + count(small) + count(small) + count(small) + count(small)",
        ),
        // an index chain: does it borrow, or clone the array first?
        ("index_big_x1", "big[5000]"),
        ("index_big_x5", "big[1] + big[2] + big[3] + big[4] + big[5]"),
        // `in` takes the array by reference or by value?
        ("in_big", "9999 in big"),
        ("bare_big", "big"),
        // other functions that take the whole array
        ("max_big", "max(big)"),
        ("count_big_in_arith", "count(big) * 2 + count(big)"),
    ] {
        let parsed = el.parse(expr, &names, 0).unwrap();
        group.bench_function(name, |b| {
            b.iter(|| {
                el.evaluate_nodes(parsed.nodes(), black_box(&values))
                    .unwrap()
            })
        });
    }
    // strings: a 64 KiB text read by `contains` and by `~`
    let mut values = Values::new();
    values.insert("text".into(), Value::String("lorem ipsum ".repeat(5_500)));
    let names = [expression_language::Name::new("text")];
    for (name, expr) in [
        ("text_contains", "text contains 'zzz'"),
        ("text_contains_x5", "text contains 'a' or text contains 'b' or text contains 'c' or text contains 'd' or text contains 'zzz'"),
        ("text_concat", "text ~ '!'"),
    ] {
        let parsed = el.parse(expr, &names, 0).unwrap();
        group.bench_function(name, |b| {
            b.iter(|| el.evaluate_nodes(parsed.nodes(), black_box(&values)).unwrap())
        });
    }
    group.finish();
}

/// `x in a..b` with a range on the right: it used to build the whole array to search it.
fn in_range(c: &mut Criterion) {
    let mut values = Values::new();
    values.insert("n".into(), Value::Int(50));
    values.insert("miss".into(), Value::Int(100_000));
    values.insert("lo".into(), Value::Int(1));
    values.insert("hi".into(), Value::Int(100));
    values.insert("c".into(), Value::String("m".into()));
    let names: Vec<_> = ["n", "miss", "lo", "hi", "c"]
        .into_iter()
        .map(expression_language::Name::new)
        .collect();
    for (dname, dialect) in DIALECTS {
        let mut group = c.benchmark_group(format!("evaluate/in_range/{dname}"));
        let el = ExpressionLanguage::with_dialect(dialect);
        let untrusted = ExpressionLanguage::builder()
            .dialect(dialect)
            .limits(ExecutionLimits::untrusted())
            .build()
            .unwrap();
        for (name, expr) in [
            ("hit_100", "n in 1..100"),
            ("miss_100", "miss in 1..100"),
            ("not_in_100", "n not in 1..100"),
            ("hit_1000", "n in 1..1000"),
            ("miss_5000", "miss in 1..5000"),
            ("bounds_from_vars", "n in lo..hi"),
            ("chars", "c in 'a'..'z'"),
            ("in_condition", "n in 1..100 ? 'yes' : 'no'"),
        ] {
            let parsed = el.parse(expr, &names, 0).unwrap();
            group.bench_function(name, |b| {
                b.iter(|| {
                    el.evaluate_nodes(parsed.nodes(), black_box(&values))
                        .unwrap()
                })
            });
            let parsed = untrusted.parse(expr, &names, 0).unwrap();
            group.bench_function(format!("{name}/untrusted"), |b| {
                b.iter(|| {
                    untrusted
                        .evaluate_nodes(parsed.nodes(), black_box(&values))
                        .unwrap()
                })
            });
        }
        group.finish();
    }
}

/// Value-size inspection under `untrusted()` with large and nested values.
fn limits_values(c: &mut Criterion) {
    let mut group = c.benchmark_group("evaluate/limits_values");
    let mut values = Values::new();
    values.insert("big".into(), common::big_list(5_000));
    values.insert("small".into(), common::big_list(10));
    values.insert("text".into(), Value::String("lorem ipsum ".repeat(1_000)));
    values.insert(
        "nested".into(),
        Value::list((0..50).map(|i| Value::list((0..20).map(|j| Value::Int(i * 20 + j))))),
    );
    let names: Vec<_> = ["big", "small", "text", "nested"]
        .into_iter()
        .map(expression_language::Name::new)
        .collect();
    for (lname, limits) in [
        ("default", ExecutionLimits::default()),
        ("untrusted", ExecutionLimits::untrusted()),
    ] {
        let el = ExpressionLanguage::builder()
            .limits(limits)
            .build()
            .unwrap();
        for (name, expr) in [
            ("scalar_arith", "1 + 2 * 3 - 4 + 5"),
            ("count_small", "count(small)"),
            ("count_big", "count(big)"),
            (
                "count_big_x4",
                "count(big) + count(big) + count(big) + count(big)",
            ),
            ("count_nested", "count(nested, 1)"),
            ("text_contains", "text contains 'zzz'"),
            ("index_big", "big[4000] + big[10]"),
            ("array_literal_nested", "[[1, 2], [3, 4], {a: [5, 6]}]"),
        ] {
            let parsed = el.parse(expr, &names, 0).unwrap();
            group.bench_function(format!("{name}/{lname}"), |b| {
                b.iter(|| {
                    el.evaluate_nodes(parsed.nodes(), black_box(&values))
                        .unwrap()
                })
            });
        }
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = common::config();
    targets = layers, by_variable_count, limits, arrays, objects, functions, variable_clone, in_range, limits_values
}
criterion_main!(benches);
