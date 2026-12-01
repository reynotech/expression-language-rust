//! Parsing: from tokens only, lex + parse, cold (fresh `ExpressionLanguage`),
//! and cached (`ExpressionLanguage::parse` on a warm cache).
//!
//! Separation of the costs (nothing of the setup is inside the timed closure):
//! * `runtime_init`  : `ExpressionLanguage::new()` alone (built-ins, `Constants`)
//! * `parse_tokens`  : `Parser::parse` on a cloned, pre-lexed `TokenStream`
//! * `lex_parse`     : `Lexer::tokenize` + `Parser::parse`, no cache, no key
//! * `cold`          : fresh `ExpressionLanguage` per iteration, then `parse`
//! * `cached`        : `ExpressionLanguage::parse` after a warm-up (hit)

mod common;

use common::{cases, DIALECTS};
use criterion::{criterion_group, criterion_main, BatchSize, Criterion, Throughput};
use expression_language::{Dialect, ExpressionLanguage, Lexer, Name, Parser};
use std::hint::black_box;

fn builtin_parser(dialect: Dialect) -> Parser {
    Parser::new(["constant", "enum", "min", "max", "count"]).with_dialect(dialect)
}

fn runtime_init(c: &mut Criterion) {
    let mut group = c.benchmark_group("parser/runtime_init");
    for (name, dialect) in DIALECTS {
        group.bench_function(format!("ExpressionLanguage::with_dialect/{name}"), |b| {
            b.iter(|| ExpressionLanguage::with_dialect(black_box(dialect)))
        });
    }
    group.bench_function("Parser::new", |b| b.iter(|| builtin_parser(Dialect::Php)));
    group.finish();
}

fn parse_tokens(c: &mut Criterion) {
    let mut group = c.benchmark_group("parser/parse_tokens");
    let parser = builtin_parser(Dialect::Php);
    let lexer = Lexer::new();
    for case in cases() {
        let names = case.names();
        let tokens = lexer.tokenize(&case.expr).unwrap();
        group.throughput(Throughput::Bytes(case.expr.len() as u64));
        group.bench_function(case.id.as_str(), |b| {
            b.iter_batched(
                || tokens.clone(),
                |t| parser.parse(t, &names, 0).unwrap(),
                BatchSize::SmallInput,
            )
        });
    }
    group.finish();
}

fn lex_parse(c: &mut Criterion) {
    let mut group = c.benchmark_group("parser/lex_parse");
    let lexer = Lexer::new();
    let parser = builtin_parser(Dialect::Php);
    for case in cases() {
        let names = case.names();
        group.throughput(Throughput::Bytes(case.expr.len() as u64));
        group.bench_function(case.id.as_str(), |b| {
            b.iter(|| {
                let tokens = lexer.tokenize(black_box(case.expr.as_str())).unwrap();
                parser.parse(tokens, &names, 0).unwrap()
            })
        });
    }
    group.finish();
}

fn cold(c: &mut Criterion) {
    let mut group = c.benchmark_group("parser/cold");
    for case in cases() {
        let names = case.names();
        group.throughput(Throughput::Bytes(case.expr.len() as u64));
        // the fresh runtime is built in the (untimed) setup of each batch
        group.bench_function(case.id.as_str(), |b| {
            b.iter_batched(
                ExpressionLanguage::new,
                |el| el.parse(black_box(case.expr.as_str()), &names, 0).unwrap(),
                BatchSize::SmallInput,
            )
        });
    }
    group.finish();
}

fn cached(c: &mut Criterion) {
    let mut group = c.benchmark_group("parser/cached");
    for (dname, dialect) in DIALECTS {
        let el = ExpressionLanguage::with_dialect(dialect);
        for case in cases() {
            let names = case.names();
            common::warm(&el, case);
            group.bench_function(format!("{}/{dname}", case.id), |b| {
                b.iter(|| el.parse(black_box(case.expr.as_str()), &names, 0).unwrap())
            });
        }
    }
    group.finish();

    // the cost of the key alone grows with the number of variables
    let mut group = c.benchmark_group("parser/cached_by_variable_count");
    let case = common::case("arith_small");
    for extra in [0usize, 5, 20, 100] {
        let el = ExpressionLanguage::new();
        let values = common::with_unused(&case.values, extra);
        let names: Vec<Name> = values.keys().map(|k| Name::new(k.as_str())).collect();
        el.parse(case.expr.as_str(), &names, 0).unwrap();
        group.bench_function(format!("{}_variables", values.len()), |b| {
            b.iter(|| el.parse(black_box(case.expr.as_str()), &names, 0).unwrap())
        });
    }
    group.finish();

    // a full cache (1024 entries, LRU `move_index` on every hit): cycle through all of them
    let mut group = c.benchmark_group("parser/cached_by_cache_size");
    for entries in [1usize, 64, 1024] {
        let el = ExpressionLanguage::new();
        let exprs: Vec<String> = (0..entries).map(|i| format!("a + {i}")).collect();
        let names = [Name::new("a")];
        for e in &exprs {
            el.parse(e.as_str(), &names, 0).unwrap();
        }
        let mut i = 0usize;
        group.bench_function(format!("{entries}_entries"), |b| {
            b.iter(|| {
                i = (i + 1) % entries;
                el.parse(black_box(exprs[i].as_str()), &names, 0).unwrap()
            })
        });
    }
    group.finish();
}

/// AUDIT.md M2, taken apart: the steps `ExpressionLanguage::parse` runs before a cache hit
/// returns, replicated with the public API (same code as `language.rs`) and timed one by one.
fn key_breakdown(c: &mut Criterion) {
    let mut group = c.benchmark_group("parser/key_breakdown");
    let el = ExpressionLanguage::new();
    for id in ["arith_small", "rule_complex", "large_sum"] {
        let case = common::case(id);
        let names = case.names();
        common::warm(&el, case);
        let namespace = el.cache_namespace().to_owned();

        // 1. the names Vec of `evaluate()`: one `String` per variable
        group.bench_function(format!("{id}/1_names_vec"), |b| {
            b.iter(|| {
                case.values
                    .keys()
                    .map(|k| Name::new(k.as_str()))
                    .collect::<Vec<Name>>()
            })
        });
        // 2. `names.to_vec()` + sort (PHP's asort)
        group.bench_function(format!("{id}/2_clone_sort"), |b| {
            b.iter(|| {
                let mut sorted: Vec<Name> = black_box(&names).to_vec();
                sorted.sort_by(|a, b| a.name.cmp(&b.name));
                sorted
            })
        });
        // 3. the key: `source//a|b|c`, then `namespace|key`
        group.bench_function(format!("{id}/3_format_key"), |b| {
            b.iter(|| {
                let key_items: Vec<String> = names.iter().map(|n| n.name.clone()).collect();
                let key = format!("{}//{}", black_box(case.expr.as_str()), key_items.join("|"));
                format!("{}|{}", namespace, key)
            })
        });
        // 4. `rawurlencode` of the whole key
        let raw = format!("{}|{}//{}", namespace, case.expr, {
            let mut n: Vec<&str> = names.iter().map(|n| n.name.as_str()).collect();
            n.sort();
            n.join("|")
        });
        group.bench_function(format!("{id}/4_rawurlencode"), |b| {
            b.iter(|| expression_language::cache::rawurlencode(black_box(&raw)))
        });
        // 5. the cache lookup itself (`Mutex<ArrayCache>::get`: lock, `key.to_owned()`, hash, LRU `move_index`, clone)
        let key = expression_language::cache::rawurlencode(&raw);
        let hit = el.cache().get(&key).is_some();
        assert!(hit, "{id}: replicated key does not match the real one");
        group.bench_function(format!("{id}/5_cache_get"), |b| {
            b.iter(|| el.cache().get(black_box(&key)).unwrap())
        });
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = common::config();
    targets = runtime_init, parse_tokens, lex_parse, cold, cached, key_breakdown
}
criterion_main!(benches);
