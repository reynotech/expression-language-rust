# Serialization (`serde` feature)

Runnable version: [`examples/serialization.rs`](../examples/serialization.rs).

```toml
expression-language = { version = "0.2", features = ["serde"] }
```

The feature makes `Node` (and the values in it), `Analysis`, `Diagnostic`, `Schema`, `Type` and
`FunctionSignature` serializable, and adds `ParsedExpression::serialize`.

```rust
# #[cfg(feature = "serde")]
# {
use expression_language::{
    ExecutionLimits, ExpressionLanguage, Name, SerializedParsedExpression, Value, Values,
};

let el = ExpressionLanguage::new();
let source = "total > 100";
let nodes = el.parse(source, &[Name::new("total")], 0)?.serialize()?;

let stored = SerializedParsedExpression::new(source, nodes)
    .with_limits(&ExecutionLimits::untrusted());
stored.get_nodes()?; // check the payload explicitly

let values = Values::from_iter([("total".to_owned(), Value::Int(250))]);
assert_eq!(el.evaluate(&stored, &values)?, Value::Bool(true));
# }
# Ok::<(), expression_language::Error>(())
```

Rules:

* The payload is JSON of this crate's node tree. It is **not** PHP's `serialize()` format, and it is not a stable
  interchange format between versions ([`STABILITY.md`](../STABILITY.md)). Keep the source text as the record of
  truth and regenerate payloads after an upgrade.
* Load only **trusted** payloads, as with PHP. `with_limits` bounds the size and shape of what is decoded.
* If a payload cannot be loaded, `evaluate` and friends silently parse the source text instead. Call
  `get_nodes()` if you need to know.
* The payload does not record the dialect: store it alongside, and load with an instance of the same dialect.
* A tree holding an `Object` value cannot be serialized.
