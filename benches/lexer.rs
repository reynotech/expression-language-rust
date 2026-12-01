//! Lexer throughput: bytes per second on small and large expressions, both dialects.
//! Only `Lexer::tokenize` is timed (the lexer is `Copy` and built outside).

mod common;

use common::{cases, DIALECTS};
use criterion::{criterion_group, criterion_main, Criterion, Throughput};
use expression_language::Lexer;
use std::hint::black_box;

fn lexer(c: &mut Criterion) {
    // every shared expression, PHP dialect
    let mut group = c.benchmark_group("lexer/php");
    let lexer = Lexer::new();
    for case in cases() {
        group.throughput(Throughput::Bytes(case.expr.len() as u64));
        group.bench_function(case.id.as_str(), |b| {
            b.iter(|| lexer.tokenize(black_box(case.expr.as_str())).unwrap())
        });
    }
    group.finish();

    // both dialects on the same input (the JS lexer counts UTF-16 cursors)
    let mut group = c.benchmark_group("lexer/dialects");
    for id in ["rule_complex", "large_sum"] {
        let case = common::case(id);
        group.throughput(Throughput::Bytes(case.expr.len() as u64));
        for (name, dialect) in DIALECTS {
            let lexer = Lexer::with_dialect(dialect);
            group.bench_function(format!("{id}/{name}"), |b| {
                b.iter(|| lexer.tokenize(black_box(case.expr.as_str())).unwrap())
            });
        }
    }
    group.finish();

    // scaling: the same term repeated, 16 B .. 64 KiB
    let mut group = c.benchmark_group("lexer/scaling");
    for terms in [4usize, 64, 1024, 8192] {
        let expr = vec!["(a + 1) * b"; terms].join(" - ");
        group.throughput(Throughput::Bytes(expr.len() as u64));
        group.bench_function(format!("{}B", expr.len()), |b| {
            b.iter(|| Lexer::new().tokenize(black_box(expr.as_str())).unwrap())
        });
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = common::config();
    targets = lexer
}
criterion_main!(benches);
