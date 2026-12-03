//! Allocation counting. A tiny counting `#[global_allocator]` (std `System` underneath)
//! prints allocations and bytes per call for the main paths. This is NOT a Criterion
//! bench (`harness = false`): `cargo bench --bench allocations` prints a table.
//!
//! The `unsafe impl GlobalAlloc` below is the only unsafe code of the repository and
//! lives in this bench target; the library keeps `#![forbid(unsafe_code)]`.

mod common;

use expression_language::{
    ExecutionLimits, ExpressionLanguage, Lexer, Name, Parser, Value, Values,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

struct Counting;

static ALLOCS: AtomicU64 = AtomicU64::new(0);
static REALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

// SAFETY: every method forwards to `System` unchanged and only adds counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        System.alloc_zeroed(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        REALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(new_size as u64, Relaxed);
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const RUNS: u64 = 1000;

struct Row {
    path: &'static str,
    case: String,
    allocs: f64,
    reallocs: f64,
    bytes: f64,
}

/// Average allocator events of `f` over `RUNS` calls (after one warm-up call).
fn measure(path: &'static str, case: &str, mut f: impl FnMut()) -> Row {
    f();
    let (a0, r0, b0) = (
        ALLOCS.load(Relaxed),
        REALLOCS.load(Relaxed),
        BYTES.load(Relaxed),
    );
    for _ in 0..RUNS {
        f();
    }
    let (a1, r1, b1) = (
        ALLOCS.load(Relaxed),
        REALLOCS.load(Relaxed),
        BYTES.load(Relaxed),
    );
    Row {
        path,
        case: case.to_owned(),
        allocs: (a1 - a0) as f64 / RUNS as f64,
        reallocs: (r1 - r0) as f64 / RUNS as f64,
        bytes: (b1 - b0) as f64 / RUNS as f64,
    }
}

fn main() {
    let mut rows: Vec<Row> = Vec::new();
    let el = ExpressionLanguage::new();
    let lexer = Lexer::new();
    let parser = Parser::new(["constant", "enum", "min", "max", "count"]);

    for id in [
        "tiny_literal",
        "arith_small",
        "ternary",
        "concat",
        "matches",
        "in_array",
        "hash_index",
        "rule_complex",
        "deep_nested",
        "large_sum",
    ] {
        let case = common::case(id);
        let names: Vec<Name> = case.names();
        let parsed = common::warm(&el, case);
        let tokens = lexer.tokenize(&case.expr).unwrap();

        rows.push(measure("lex", id, || {
            black_box(lexer.tokenize(black_box(&case.expr)).unwrap());
        }));
        rows.push(measure("parse tokens (incl. token clone)", id, || {
            // the token clone is counted too: subtract the `clone tokens` row
            black_box(parser.parse(tokens.clone(), &names, 0).unwrap());
        }));
        rows.push(measure("clone tokens", id, || {
            black_box(tokens.clone());
        }));
        rows.push(measure("cold parse (lex+parse, no cache)", id, || {
            let t = lexer.tokenize(&case.expr).unwrap();
            black_box(parser.parse(t, &names, 0).unwrap());
        }));
        rows.push(measure("parse, cache hit", id, || {
            black_box(el.parse(case.expr.as_str(), &names, 0).unwrap());
        }));
        rows.push(measure("Node::evaluate (prepared tree)", id, || {
            black_box(
                parsed
                    .nodes()
                    .evaluate(el.functions(), &case.values)
                    .unwrap(),
            );
        }));
        rows.push(measure("evaluate_nodes (prepared tree)", id, || {
            black_box(el.evaluate_nodes(parsed.nodes(), &case.values).unwrap());
        }));
        rows.push(measure("evaluate(&ParsedExpression)", id, || {
            black_box(el.evaluate(&parsed, &case.values).unwrap());
        }));
        rows.push(measure("evaluate(&str) end-to-end", id, || {
            black_box(el.evaluate(case.expr.as_str(), &case.values).unwrap());
        }));
        rows.push(measure("compile (PHP), cache hit", id, || {
            black_box(el.compile(case.expr.as_str(), &names).unwrap());
        }));
    }

    // variable-read clone cost
    let el = ExpressionLanguage::new();
    let mut values = Values::new();
    values.insert("big".into(), common::big_list(10_000));
    let names = [Name::new("big")];
    for (id, expr) in [
        ("count(big) x1", "count(big)"),
        (
            "count(big) x5",
            "count(big)+count(big)+count(big)+count(big)+count(big)",
        ),
        ("big[5000]", "big[5000]"),
        ("big[1..5]", "big[1] + big[2] + big[3] + big[4] + big[5]"),
        ("9999 in big", "9999 in big"),
    ] {
        let parsed = el.parse(expr, &names, 0).unwrap();
        rows.push(measure("10k-array variable, evaluate_nodes", id, || {
            black_box(el.evaluate_nodes(parsed.nodes(), &values).unwrap());
        }));
    }

    // `x in a..b`: is the range materialised?
    let mut values = Values::new();
    values.insert("n".into(), Value::Int(50));
    let names = [Name::new("n")];
    for expr in ["n in 1..100", "n in 1..1000", "n not in 1..100"] {
        let parsed = el.parse(expr, &names, 0).unwrap();
        rows.push(measure("x in a..b, evaluate_nodes", expr, || {
            black_box(el.evaluate_nodes(parsed.nodes(), &values).unwrap());
        }));
    }
    let untrusted = ExpressionLanguage::builder()
        .limits(ExecutionLimits::untrusted())
        .build()
        .unwrap();
    for expr in ["n in 1..100", "n in 1..1000"] {
        let parsed = untrusted.parse(expr, &names, 0).unwrap();
        rows.push(measure("x in a..b, untrusted", expr, || {
            black_box(untrusted.evaluate_nodes(parsed.nodes(), &values).unwrap());
        }));
    }

    // large values under the untrusted limits (size inspection)
    let mut values = Values::new();
    values.insert("big".into(), common::big_list(5_000));
    let names = [Name::new("big")];
    for expr in [
        "count(big)",
        "count(big) + count(big) + count(big) + count(big)",
    ] {
        let parsed = untrusted.parse(expr, &names, 0).unwrap();
        rows.push(measure("5k-array variable, untrusted", expr, || {
            black_box(untrusted.evaluate_nodes(parsed.nodes(), &values).unwrap());
        }));
    }

    // objects, functions
    let el = common::language_with_functions(expression_language::Dialect::Php);
    let mut values = Values::new();
    values.insert("user".into(), common::user_object());
    values.insert("a".into(), Value::Int(21));
    let names = [Name::new("user"), Name::new("a")];
    for expr in [
        "user.name",
        "user.address.city",
        "user.greet('x')",
        "double(a)",
        "double(double(double(a)))",
        "max(a, 1)",
    ] {
        let parsed = el.parse(expr, &names, 0).unwrap();
        rows.push(measure("objects/functions, evaluate_nodes", expr, || {
            black_box(el.evaluate_nodes(parsed.nodes(), &values).unwrap());
        }));
    }

    // limits: does the untrusted configuration allocate more?
    let el = ExpressionLanguage::builder()
        .limits(ExecutionLimits::untrusted())
        .build()
        .unwrap();
    let case = common::case("rule_complex");
    let parsed = common::warm(&el, case);
    rows.push(measure(
        "untrusted limits, evaluate_nodes",
        "rule_complex",
        || {
            black_box(el.evaluate_nodes(parsed.nodes(), &case.values).unwrap());
        },
    ));

    // runtime construction
    rows.push(measure("ExpressionLanguage::new()", "-", || {
        black_box(ExpressionLanguage::new());
    }));

    println!("allocator events per call, averaged over {RUNS} calls (release build)");
    println!("(`allocs` = alloc + alloc_zeroed, `reallocs` listed apart, `bytes` = requested bytes incl. realloc targets)\n");
    println!(
        "{:<44} {:<22} {:>9} {:>9} {:>11}",
        "path", "case", "allocs", "reallocs", "bytes"
    );
    for r in &rows {
        println!(
            "{:<44} {:<22} {:>9.1} {:>9.1} {:>11.0}",
            r.path, r.case, r.allocs, r.reallocs, r.bytes
        );
    }
    println!();
    println!("csv:path,case,allocs,reallocs,bytes");
    for r in &rows {
        println!(
            "csv:{},{},{:.2},{:.2},{:.0}",
            r.path, r.case, r.allocs, r.reallocs, r.bytes
        );
    }
}
