//! A quick wall-clock comparison of the ways to evaluate an expression many
//! times (the Criterion benchmarks in `benches/` are the rigorous ones):
//!
//! ```text
//! cargo run --release --example prepared_bench
//! ```
//!
//! It times 1,000,000 evaluations of `a * b + c > 10` through
//! `ExpressionLanguage::evaluate`, `PreparedExpression::evaluate` and
//! `Node::evaluate`, then `PreparedExpression::evaluate_many_parallel` on
//! 1,000,000 records with 1, 2, 4 and 8 threads.

use expression_language::{ExpressionLanguage, Name, Value, Values};
use std::hint::black_box;
use std::time::{Duration, Instant};

const SOURCE: &str = "a * b + c > 10";
const N: usize = 1_000_000;

fn record(i: usize) -> Values {
    let i = i as i64;
    Values::from_iter([
        ("a".to_owned(), Value::Int(i % 7)),
        ("b".to_owned(), Value::Int(i % 5)),
        ("c".to_owned(), Value::Int(i % 3)),
    ])
}

fn report(label: &str, took: Duration, count: usize) {
    println!(
        "{label:<44} {:>9.1} ms  {:>7.0} ns/eval  {:>6.2} M eval/s",
        took.as_secs_f64() * 1e3,
        took.as_secs_f64() * 1e9 / count as f64,
        count as f64 / took.as_secs_f64() / 1e6
    );
}

fn main() {
    let el = ExpressionLanguage::new();
    let values = record(5);
    let names: Vec<Name> = values.keys().map(|k| Name::new(k.as_str())).collect();
    let prepared = el.prepare(SOURCE, &names).unwrap();

    println!("{SOURCE}  (release build: {} evaluations)\n", N);

    let start = Instant::now();
    for _ in 0..N {
        black_box(el.evaluate(black_box(SOURCE), black_box(&values)).unwrap());
    }
    report("ExpressionLanguage::evaluate", start.elapsed(), N);

    let start = Instant::now();
    for _ in 0..N {
        black_box(prepared.evaluate(black_box(&values)).unwrap());
    }
    report("PreparedExpression::evaluate", start.elapsed(), N);

    let nodes = prepared.nodes();
    let functions = el.functions();
    let start = Instant::now();
    for _ in 0..N {
        black_box(nodes.evaluate(functions, black_box(&values)).unwrap());
    }
    report("Node::evaluate (direct)", start.elapsed(), N);

    println!("\nevaluate_many over {N} distinct records");
    let records: Vec<Values> = (0..N).map(record).collect();
    let start = Instant::now();
    black_box(prepared.evaluate_many(&records));
    let sequential = start.elapsed();
    report("evaluate_many (sequential)", sequential, N);
    for threads in [1, 2, 4, 8] {
        let start = Instant::now();
        black_box(prepared.evaluate_many_parallel(&records, threads));
        let took = start.elapsed();
        report(
            &format!(
                "evaluate_many_parallel, {threads} thread{} (x{:.2})",
                if threads == 1 { "" } else { "s" },
                sequential.as_secs_f64() / took.as_secs_f64()
            ),
            took,
            N,
        );
    }
    println!(
        "\navailable parallelism: {}",
        std::thread::available_parallelism().map_or(1, |n| n.get())
    );
}
