# Prepared expressions and batch evaluation

Runnable version: [`examples/rules_engine.rs`](../examples/rules_engine.rs).

`ExpressionLanguage::evaluate` collects the variable names, builds a cache key and looks the parsed expression
up on every call. `prepare` does that once.

```rust
use expression_language::{ExpressionLanguage, Name, Value, Values};

let el = ExpressionLanguage::new();
let rule = el.prepare("price * qty > 100", &[Name::new("price"), Name::new("qty")])?;

let record = Values::from_iter([("price".to_owned(), Value::Int(30)), ("qty".to_owned(), Value::Int(4))]);
assert_eq!(rule.evaluate(&record)?, Value::Bool(true));

// a mistake in the expression is reported here, not for every record
assert!(el.prepare("prise > 1", &[Name::new("price")]).is_err());
# Ok::<(), expression_language::Error>(())
```

A `PreparedExpression`:

* is cheap to `Clone` (one `Arc`) and is `Send + Sync`;
* keeps a **snapshot** of the functions, limits, policy and dialect of the instance that made it;
* reads a declared variable that is missing from the values as `null` (in `Dialect::Strict` it is an error unless
  guarded by `??`), where `evaluate` would reject the expression at parse time;
* ignores extra values.

## Batches

`evaluate_many` runs a slice of records in order; `evaluate_many_parallel` spreads them over scoped threads
(standard library only; `0` means the available parallelism). Both return one `Result` per record, in input
order, and a failing record does not stop the others. Limits apply per record, not to the batch.

```rust
use expression_language::{Error, ExpressionLanguage, Name, Value, Values};

let el = ExpressionLanguage::new();
let rule = el.prepare("10 / n", &[Name::new("n")])?;
let records: Vec<Values> = [2, 0, 5]
    .into_iter()
    .map(|n| Values::from_iter([("n".to_owned(), Value::Int(n))]))
    .collect();

let results = rule.evaluate_many_parallel(&records, 0);
assert_eq!(results[0], Ok(Value::Int(5)));
assert!(matches!(results[1], Err(Error::DivisionByZero(_))));
assert_eq!(results[2], Ok(Value::Int(2)));
assert_eq!(results, rule.evaluate_many(&records));
# Ok::<(), Error>(())
```

Custom functions and objects are called from several threads at once in the parallel variant. A function that
panics propagates the panic once the threads have stopped. Parallelism pays off for large batches; measure with
your own rules (`cargo run --release --example prepared_bench`).

`CompiledExpressionLanguage::prepare` does the same from a [precompiled](guide-compiled.md) expression.
