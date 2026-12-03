//! A small rules engine: prepare each rule once, run it over many records,
//! sequentially or on scoped threads, with one result per record.
//!
//! ```text
//! cargo run --release --example rules_engine
//! ```

use expression_language::{
    CancellationToken, Error, ExecutionLimits, ExpressionLanguage, Name, PreparedExpression,
    Result, Value, Values,
};

/// The rules as they would come out of a database: `(id, source)`.
const RULES: &[(&str, &str)] = &[
    ("free-shipping", "total >= 100 and country in ['MX', 'US']"),
    ("review", "total > 5000 or (total > 1000 and age_days < 7)"),
    ("unit-price", "total / items > 50"),
];

fn record(i: i64) -> Values {
    Values::from_iter([
        ("total".to_owned(), Value::Int((i * 37) % 6000)),
        (
            "country".to_owned(),
            Value::from(if i % 3 == 0 { "MX" } else { "ES" }),
        ),
        ("age_days".to_owned(), Value::Int(i % 30)),
        // every 97th record has no items: `unit-price` fails for it only
        ("items".to_owned(), Value::Int(i % 97)),
    ])
}

fn main() -> Result<()> {
    let el = ExpressionLanguage::builder()
        .limits(ExecutionLimits::untrusted())
        .build()?;
    let names: Vec<Name> = ["total", "country", "age_days", "items"]
        .into_iter()
        .map(Name::new)
        .collect();

    // Parse once. A typo in a stored rule is reported here, not per record.
    let rules: Vec<(&str, PreparedExpression)> = RULES
        .iter()
        .map(|(id, source)| Ok((*id, el.prepare(*source, &names)?)))
        .collect::<Result<_>>()?;

    let records: Vec<Values> = (1..=10_000).map(record).collect();

    for (id, rule) in &rules {
        // 0 threads = the available parallelism; results keep the input order
        let results = rule.evaluate_many_parallel(&records, 0);
        assert_eq!(results, rule.evaluate_many(&records));

        let matched = results
            .iter()
            .filter(|r| matches!(r, Ok(Value::Bool(true))))
            .count();
        let failed = results.iter().filter(|r| r.is_err()).count();
        println!("{id:<14} matched {matched:>5}  failed {failed:>4}");
    }

    // What one evaluation costs (deterministic, no clocks involved).
    let (result, report) = rules[0].1.evaluate_with_report(&records[2]);
    println!(
        "one evaluation: {result:?} in {} operations",
        report.operations
    );

    // A batch can be cancelled from another thread; here it already is.
    let token = CancellationToken::new();
    token.cancel();
    let cancelled = rules[0]
        .1
        .evaluate_many_parallel_with_cancellation(&records[..10], 2, &token);
    assert!(cancelled.iter().all(|r| r == &Err(Error::Cancelled)));
    println!("cancelled batch: {} x Cancelled", cancelled.len());
    Ok(())
}
