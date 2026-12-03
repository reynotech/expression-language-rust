//! Test your rules like code: a table of cases per rule, a schema check, and a
//! cost budget, so a change to a rule cannot silently alter an answer.
//!
//! ```text
//! cargo run --example testing_rules
//! ```

use expression_language::schema::Schema;
use expression_language::{
    Dialect, Error, ExecutionLimits, ExpressionLanguage, Name, Result, Severity, Value, Values,
};

const DISCOUNT: &str = "member and total >= 100 ? 10 : 0";

struct Case {
    member: bool,
    total: i64,
    expected: i64,
}

fn values(member: bool, total: i64) -> Values {
    Values::from_iter([
        ("member".to_owned(), Value::Bool(member)),
        ("total".to_owned(), Value::Int(total)),
    ])
}

fn main() -> Result<()> {
    let el = ExpressionLanguage::builder()
        .dialect(Dialect::Strict)
        .limits(ExecutionLimits::untrusted())
        .build()?;

    // 1. the rule type-checks against the data it will see
    let schema = Schema::new().boolean("member").integer("total").closed();
    let findings = el.validate(DISCOUNT, &schema)?;
    assert!(findings.iter().all(|d| d.severity < Severity::Warning));

    // 2. the rule gives the expected answers, including at the boundaries
    let rule = el.prepare(DISCOUNT, &[Name::new("member"), Name::new("total")])?;
    let cases = [
        Case {
            member: true,
            total: 99,
            expected: 0,
        },
        Case {
            member: true,
            total: 100,
            expected: 10,
        },
        Case {
            member: false,
            total: 100,
            expected: 0,
        },
    ];
    for case in &cases {
        let got = rule.evaluate(&values(case.member, case.total))?;
        assert_eq!(got, Value::Int(case.expected), "total={}", case.total);
    }

    // 3. bad data is an error in the Strict dialect, not a quiet `false`
    let bad = Values::from_iter([
        ("member".to_owned(), Value::from("yes")),
        ("total".to_owned(), Value::Int(100)),
    ]);
    assert!(matches!(rule.evaluate(&bad), Err(Error::Type(_))));

    // 4. it stays cheap: the operation count is deterministic
    let (_, report) = rule.evaluate_with_report(&values(true, 100));
    assert!(report.operations <= 10, "{report:?}");

    println!(
        "{} cases ok, {} operations per evaluation",
        cases.len(),
        report.operations
    );
    Ok(())
}
