# TypeScript test-suite status

The tests in `tests/ts_*.rs` are literal ports of the test-suite of
[typescript-expression-language](https://github.com/andreasnicolaou/typescript-expression-language): same
`describe`/`test` structure, same inputs, same expectations. Expectations are never edited.

They run against **`Dialect::Js`** (`ExpressionLanguage::with_dialect(Dialect::Js)`), which reproduces the
TypeScript package: JavaScript value semantics and JavaScript `compile()` output. The default `Dialect::Php`
reproduces Symfony and is covered by the PHP-based tests and by the differential tests against real PHP.

Only tests that cannot be expressed in Rust are `#[ignore]`d, each with a `TS-only` reason:

| Reason | Tests |
|---|---|
| Runs the compiled JavaScript with `new Function(...)` | 9 |
| `ConstantNode(undefined)` (Rust has no `undefined`, only `Value::Null`) | 4 |
| `ArgumentsNode` / `toArray()` / `toBeInstanceOf` (no such Rust types) | 7 |
| JS globals, `Proxy`, prototype patching, throwing getters, private members (`fromJs`, `getLexer()`, `FUNCTIONS`, …) | ~10 |
| Internal flags (`is_short_circuited`) | 1 |
| Inconsistent TS tests (`ts-test-bug`): the TS test never exercises what it claims | 2 |

Run `cargo test -- --ignored` to list them.
