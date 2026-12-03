# Schema validation and diagnostics

Experimental, see [`STABILITY.md`](../STABILITY.md). Runnable version:
[`examples/form_builder.rs`](../examples/form_builder.rs).

`lint` says whether an expression is syntactically valid. `validate` also checks it against a `Schema` of the
variables, properties and functions you offer, **without evaluating anything**. Syntax errors are `Err`;
everything else is a list of `Diagnostic`s.

```rust
use expression_language::schema::{Object, Schema, Type};
use expression_language::{ExpressionLanguage, Severity};

let schema = Schema::new()
    .number("order.total")
    .enumeration("order.status", ["open", "closed"])
    .field("order.items[].price", Type::Number)
    .optional("user", Type::Object(Object::new().boolean("active")))
    .closed(); // undeclared variables and properties are errors

let el = ExpressionLanguage::new();
let source = "order.totl > 100";
let found = el.validate(source, &schema)?;

assert_eq!(found[0].code, "EL002");
assert_eq!(found[0].severity, Severity::Error);
assert_eq!(found[0].span.unwrap().slice(source), "totl");
assert_eq!(found[0].suggestion.as_deref(), Some("total"));
# Ok::<(), expression_language::Error>(())
```

## Gating on severity

Diagnostics are ordered `Hint < Warning < Error`. A usual form-builder policy: block on errors, show warnings.

```rust
use expression_language::schema::{Object, Schema, Type};
use expression_language::{ExpressionLanguage, Severity};

let schema = Schema::new()
    .optional("user", Type::Object(Object::new().boolean("active")))
    .closed();
let el = ExpressionLanguage::new();

let blocking = |source: &str| -> expression_language::Result<bool> {
    Ok(el.validate(source, &schema)?.iter().any(|d| d.severity >= Severity::Error))
};
assert!(!blocking("user.active")?); // a warning (EL009: may be null)
assert!(blocking("usr.active")?);
assert!(el.validate("user && user.active", &schema)?.is_empty()); // guarded
# Ok::<(), expression_language::Error>(())
```

Validation is not type safety: it reports provable failures as errors and uncertainty as warnings or hints, and
says nothing when it cannot tell (`Type::Any`, `Type::Unknown`, an open schema). It does not check the access
policy or the limits, and it does not check method calls beyond the receiver.

## Codes

| Code | Meaning |
|---|---|
| `EL001` | unknown variable (closed schema) |
| `EL002` | unknown property of an object that denies extra properties |
| `EL003` | unknown function |
| `EL004` | wrong number of arguments |
| `EL005` | argument type mismatch |
| `EL006` | operator applied to unsuitable or implicitly coerced types, division by a literal zero |
| `EL007` | deprecated function |
| `EL008` | comparison that is always true or false by type |
| `EL009` | access on a value that may be, or is, `null` |
| `EL010` | property, index or method access that the type does not support |

Match on `code`, not on the message. `diagnostics::explain(code)` returns the summary of a code.

## Functions

Calls are checked against the signature attached to the registered function
([describing a function](guide-functions.md#describing-a-function)) or declared with `Schema::function`. With the
`serde` feature, `Schema`, `Type`, `FunctionSignature` and `Diagnostic` are serializable, so a schema can travel
to an editor and diagnostics back; the JSON shapes are in the `schema` and `diagnostics` rustdoc.

`validate_parsed` accepts an already parsed expression (`prepared.parsed()`).
