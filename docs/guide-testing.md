# Testing your own rules

Runnable version: [`examples/testing_rules.rs`](../examples/testing_rules.rs).

Treat stored rules as code: test them in CI, and again before upgrading this crate.

## A table of cases

```rust
use expression_language::{Dialect, ExpressionLanguage, Name, Value, Values};

let el = ExpressionLanguage::with_dialect(Dialect::Strict);
let rule = el.prepare("member and total >= 100", &[Name::new("member"), Name::new("total")])?;

for (member, total, expected) in [(true, 99, false), (true, 100, true), (false, 100, false)] {
    let values = Values::from_iter([
        ("member".to_owned(), Value::Bool(member)),
        ("total".to_owned(), Value::Int(total)),
    ]);
    assert_eq!(rule.evaluate(&values)?, Value::Bool(expected), "member={member} total={total}");
}
# Ok::<(), expression_language::Error>(())
```

Cover the boundaries, a missing value, `null` and a wrong type. `Value`'s `==` is PHP identity (`===`): `1` and
`1.0` are not equal.

## Every stored rule still parses and type-checks

```rust
use expression_language::schema::Schema;
use expression_language::{ExpressionLanguage, Severity};

let schema = Schema::new().boolean("member").integer("total").closed();
let el = ExpressionLanguage::new();
let stored_rules = ["total > 100", "member and total > 0"]; // load yours here

for source in stored_rules {
    let findings = el.validate(source, &schema)?;
    assert!(
        findings.iter().all(|d| d.severity < Severity::Error),
        "{source}: {findings:?}"
    );
}
# Ok::<(), expression_language::Error>(())
```

## Cost budgets

Operation counts are deterministic, so they make stable assertions.

```rust
use expression_language::{ExpressionLanguage, Value, Values};

let values = Values::from_iter([("n".to_owned(), Value::Int(1))]);
let (result, report) = ExpressionLanguage::new().evaluate_with_report("n + 1", &values);
assert_eq!(result?, Value::Int(2));
assert!(report.operations <= 3);
# Ok::<(), expression_language::Error>(())
```

## Time

Rules using `now()` or the date functions depend on the clock. `clock::set_time_source` installs a fixed one
(milliseconds since the Unix epoch); it can be set **once per process**, so keep such tests in their own test
binary.

```rust
use expression_language::{Dialect, ExpressionLanguage, Value, Values};

expression_language::clock::set_time_source(|| 1_000.0)?;
let el = ExpressionLanguage::with_dialect(Dialect::Js);
assert_eq!(el.evaluate("now()", &Values::new())?, Value::Int(1_000));
# Ok::<(), expression_language::Error>(())
```
