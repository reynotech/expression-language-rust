#![no_main]
//! Evaluation under `ExecutionLimits::untrusted()`: no panic, the operation budget is honoured,
//! the same input gives the same answer twice, and `parse` + `evaluate_nodes` agrees with
//! `evaluate`.
use expression_language::*;
use expression_language_fuzz::*;
use libfuzzer_sys::fuzz_target;
use std::time::Instant;

fn show(result: &Result<Value>) -> String {
    match result {
        Ok(v) => format!("ok {v:?}"),
        Err(e) => format!("err {}: {e}", e.kind()),
    }
}

fuzz_target!(|data: &[u8]| {
    let (text, rest) = split(data);
    let values = values_from(rest);
    let names = names_of(&values);
    for dialect in DIALECTS {
        let started = Instant::now();
        let el = untrusted(dialect);
        let (first, report) = el.evaluate_with_report(text.as_str(), &values);
        // Strict never produces a NaN or an infinity from finite operands (a host float can be
        // either, and reading a variable returns it as it is)
        let finite_inputs = values
            .values()
            .all(|v| !matches!(v, Value::Float(f) if !f.is_finite()));
        if dialect == Dialect::Strict && finite_inputs {
            if let Ok(Value::Float(f)) = &first {
                assert!(f.is_finite(), "{dialect:?}: non-finite result for {text:?}");
            }
        }
        assert!(
            report.operations <= el.limits().max_operations.unwrap() + 1,
            "{} operations charged ({dialect:?}) for {text:?}",
            report.operations
        );
        // `time()`/`now()` are the only impure functions
        let pure = !text.contains("time") && !text.contains("now") && !text.contains("date");
        if pure {
            let second = el.evaluate(text.as_str(), &values);
            assert_eq!(show(&first), show(&second), "{dialect:?}: {text:?}");
            if let Ok(parsed) = el.parse(text.as_str(), &names, 0) {
                let via_nodes = el.evaluate_nodes(parsed.nodes(), &values);
                assert_eq!(show(&first), show(&via_nodes), "{dialect:?}: {text:?}");
            }
        }
        check_time(started, "evaluation", dialect, &text);
    }
});
