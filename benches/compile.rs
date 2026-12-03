//! `compile()`: PHP vs JS source output.
//!
//! * `compiler`  : `Compiler::compile` on a pre-parsed tree (the generation only)
//! * `end_to_end`: `ExpressionLanguage::compile` (names, key, cache hit, generation)

mod common;

use common::{cases, DIALECTS};
use criterion::{criterion_group, criterion_main, Criterion, Throughput};
use expression_language::{Compiler, ExpressionLanguage};
use std::hint::black_box;

fn compile(c: &mut Criterion) {
    for (dname, dialect) in DIALECTS {
        let el = ExpressionLanguage::with_dialect(dialect);
        let mut group = c.benchmark_group(format!("compile/{dname}"));
        for case in cases() {
            let parsed = common::warm(&el, case);
            let names = case.names();
            let out_len = el.compile(case.expr.as_str(), &names).unwrap().len();
            group.throughput(Throughput::Bytes(out_len as u64));
            group.bench_function(format!("{}/compiler", case.id), |b| {
                b.iter(|| {
                    let mut compiler = Compiler::new(el.functions());
                    compiler.compile(black_box(parsed.nodes())).unwrap();
                    compiler.source().len()
                })
            });
            group.bench_function(format!("{}/end_to_end", case.id), |b| {
                b.iter(|| el.compile(black_box(case.expr.as_str()), &names).unwrap())
            });
        }
        group.finish();
    }
}

criterion_group! {
    name = benches;
    config = common::config();
    targets = compile
}
criterion_main!(benches);
