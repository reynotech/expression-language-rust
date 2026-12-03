# Cookbook: running untrusted rules

Runnable version: [`examples/untrusted_rules.rs`](../examples/untrusted_rules.rs). Read
[`SECURITY.md`](../SECURITY.md) too.

The default configuration is Symfony-compatible and **permissive**. For rules written by users, combine the
independent layers below.

| Layer | Question it answers | API |
|---|---|---|
| Dialect | Can a wrong type produce a silent answer? | `Dialect::Strict` |
| Limits | How much may an expression consume? | `ExecutionLimits` |
| Access policy | What may it touch? | `AccessPolicy` |
| Cancellation | Can I stop it from outside? | `CancellationToken` |
| Validation | Can I reject it before it is stored? | `lint`, `validate` |

## Recommended starting profile

```rust
use expression_language::{
    AccessPolicy, Dialect, Error, ExecutionLimits, ExpressionLanguage, Values,
};

let el = ExpressionLanguage::builder()
    .dialect(Dialect::Strict) // or Php, if the rules must stay Symfony-compatible
    .limits(ExecutionLimits::untrusted())
    .policy(
        AccessPolicy::deny_all()
            .allow_functions(["min", "max", "len"])
            .allow_properties(["user.name", "user.age"]),
    )
    .build()?;

assert!(el.evaluate("max(1, 2)", &Values::new()).is_ok());
assert!(matches!(
    el.evaluate("constant('PHP_OS')", &Values::new()),
    Err(Error::AccessDenied { .. })
));
# Ok::<(), Error>(())
```

## Limits

`ExecutionLimits::untrusted()` bounds expression length, tokens, tree depth and size, evaluation depth,
operations, calls, property reads, array/string/range sizes, cumulative value size, regular expressions,
deserialized payloads and the cache capacity (the table of values is in its rustdoc). Adjust one limit with its
`with_*` setter; `None` lifts it.

```rust
use expression_language::{Error, ExecutionLimits, ExpressionLanguage, LimitKind, Values};

let el = ExpressionLanguage::builder()
    .limits(ExecutionLimits::untrusted().with_max_operations(5))
    .build()?;

match el.evaluate("1 + 2 + 3 + 4", &Values::new()) {
    Err(Error::Limit(e)) => assert_eq!(e.limit, LimitKind::MaxOperations),
    other => panic!("{other:?}"),
}

// measure real rules to pick the numbers: the counts are deterministic
let (_, report) = el.evaluate_with_report("1 + 2", &Values::new());
assert_eq!(report.operations, 3);
# Ok::<(), Error>(())
```

## Access policy

Four rule sets (functions, constants, properties, methods), glob patterns with `*`, and **deny always wins**.
Prefer `deny_all()` plus allow lists to `allow_all()` plus deny lists.

* Function rules are also enforced while parsing, so `lint` reports them. Property and method rules are enforced
  at evaluation.
* A property or method pattern is matched against the member name *and* the static dotted path:
  `allow_property("name")` allows every `name`, `allow_property("user.name")` only that path.
* **Indexing a plain array is not checked**: `data['password']` is data access. Do not put secrets in the values;
  expose them through an `Object` or leave them out.
* Providers you register must also be allowed.
* Allowing `constant`/`enum` opens the whole constant registry; use a
  [`ConstantFunctionProvider`](guide-functions.md#constants) to narrow it.
* The policy has no say over `compile()` output: it is source code, and running it elsewhere bypasses the
  property and method rules. Never execute compiled untrusted expressions outside a sandbox.

## Cancellation and deadlines

There is no built-in timer (limits are deterministic, not clock-based). For a deadline, cancel a token from
another thread. The evaluator checks it every 64 operations and before every function and method call.

```rust
use expression_language::{CancellationToken, Error, ExpressionLanguage, Values};

let el = ExpressionLanguage::new();
let token = CancellationToken::new();

let stopper = token.clone();
std::thread::spawn(move || stopper.cancel()).join().unwrap();

assert_eq!(
    el.evaluate_with_cancellation("max(1, 2)", &Values::new(), &token),
    Err(Error::Cancelled)
);
# Ok::<(), Error>(())
```

`PreparedExpression` has `evaluate_with_cancellation` and `evaluate_many_parallel_with_cancellation`;
`ExecutionLimits::with_cancellation` attaches a token to every evaluation.

## What is not protected

* **Your functions, methods and `Object`s** run as ordinary Rust code. The engine can count calls, refuse them,
  check cancellation before them and measure what they return; it cannot interrupt them or stop them from
  allocating. A panic in them propagates to the caller.
* **Error messages** can contain names, class names and "did you mean" suggestions drawn from your variables and
  functions. Decide what you show to the rule author.
* The compiled-regex cache is shared by the whole process.

## Checklist

1. `lint` and `validate` against a closed `Schema` when the rule is saved ([validation](guide-validation.md)).
2. Evaluate with `untrusted()` limits and a deny-by-default policy.
3. Pass only the data the rule needs.
4. Keep host functions cheap, pure and bounded.
5. Treat every `Err` as "rule failed", and decide whether that means deny.
