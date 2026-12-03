//! Cache contention: N threads sharing one `ExpressionLanguage` (one
//! `Mutex<ArrayCache>`) against N threads with their own instance.
//!
//! Each reported iteration is one parallel round of N evaluations; the
//! throughput line is evaluations per second across all threads. Perfect
//! scaling keeps the time per round constant as N grows.
//! Threads are created inside `iter_custom` but a barrier starts the clock
//! once they are all running.

mod common;

use criterion::{criterion_group, criterion_main, Criterion, Throughput};
use expression_language::{ExpressionLanguage, Name, ParsedExpression, Value, Values};
use std::hint::black_box;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

const THREADS: [usize; 4] = [1, 2, 4, 8];

fn timed<F>(threads: usize, iters: u64, work: F) -> Duration
where
    F: Fn(usize, u64) + Sync,
{
    let start_gate = Barrier::new(threads + 1);
    let done_gate = Barrier::new(threads + 1);
    let mut elapsed = Duration::ZERO;
    std::thread::scope(|s| {
        for t in 0..threads {
            let (start_gate, done_gate, work) = (&start_gate, &done_gate, &work);
            s.spawn(move || {
                start_gate.wait();
                work(t, iters);
                done_gate.wait();
            });
        }
        start_gate.wait();
        let start = Instant::now();
        done_gate.wait();
        elapsed = start.elapsed();
    });
    elapsed
}

fn contention(c: &mut Criterion) {
    let case = common::case("rule_complex");
    let names: Vec<Name> = case.names();

    let mut group = c.benchmark_group("concurrency/evaluate_str");
    for n in THREADS {
        group.throughput(Throughput::Elements(n as u64));

        // one shared instance, every thread hits the same cache key
        let shared = Arc::new(ExpressionLanguage::new());
        common::warm(&shared, case);
        group.bench_function(format!("shared_same_key/{n}_threads"), |b| {
            b.iter_custom(|iters| {
                timed(n, iters, |_, iters| {
                    for _ in 0..iters {
                        black_box(shared.evaluate(case.expr.as_str(), &case.values).unwrap());
                    }
                })
            })
        });

        // one shared instance, a different cache key per thread
        let exprs: Vec<String> = (0..n)
            .map(|t| format!("{} or {t} > 100", case.expr))
            .collect();
        let shared = Arc::new(ExpressionLanguage::new());
        for e in &exprs {
            shared.parse(e.as_str(), &names, 0).unwrap();
        }
        group.bench_function(format!("shared_distinct_keys/{n}_threads"), |b| {
            b.iter_custom(|iters| {
                timed(n, iters, |t, iters| {
                    for _ in 0..iters {
                        let _ = black_box(shared.evaluate(exprs[t].as_str(), &case.values));
                    }
                })
            })
        });

        // no sharing at all: the baseline the first two are compared to
        let own: Vec<ExpressionLanguage> = (0..n).map(|_| ExpressionLanguage::new()).collect();
        for el in &own {
            common::warm(el, case);
        }
        group.bench_function(format!("own_instance/{n}_threads"), |b| {
            b.iter_custom(|iters| {
                timed(n, iters, |t, iters| {
                    for _ in 0..iters {
                        black_box(own[t].evaluate(case.expr.as_str(), &case.values).unwrap());
                    }
                })
            })
        });

        // shared instance, pre-parsed tree: no cache involved, only the names Vec and the evaluation
        let shared = Arc::new(ExpressionLanguage::new());
        let parsed: ParsedExpression = common::warm(&shared, case);
        group.bench_function(format!("shared_parsed_no_cache/{n}_threads"), |b| {
            b.iter_custom(|iters| {
                timed(n, iters, |_, iters| {
                    for _ in 0..iters {
                        black_box(shared.evaluate(&parsed, &case.values).unwrap());
                    }
                })
            })
        });
    }
    group.finish();

    // cold parses all land on the same mutex-protected cache (`set` takes the lock too)
    let mut group = c.benchmark_group("concurrency/cold_parse");
    for n in THREADS {
        group.throughput(Throughput::Elements(n as u64));
        let shared = Arc::new(ExpressionLanguage::new());
        let mut vars = Values::new();
        vars.insert("a".into(), Value::Int(1));
        let names = [Name::new("a")];
        let counter = std::sync::atomic::AtomicU64::new(0);
        group.bench_function(format!("shared_unique_expressions/{n}_threads"), |b| {
            b.iter_custom(|iters| {
                timed(n, iters, |_, iters| {
                    for _ in 0..iters {
                        let i = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let e = format!("a + {i}");
                        black_box(shared.parse(e.as_str(), &names, 0).unwrap());
                    }
                })
            })
        });
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = common::config();
    targets = contention
}
criterion_main!(benches);
