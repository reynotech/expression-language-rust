# Contributing

Thanks for helping. A few rules keep the project trustworthy:

- **Behaviour is defined by the references**: Symfony ExpressionLanguage (PHP dialect) and
  `typescript-expression-language` (JS dialect). A change that alters evaluation or compilation must be checked
  against them. Never edit the expectation of a ported test to make an implementation pass; if a ported test
  cannot be expressed in Rust, `#[ignore]` it with a reason and list it in `TS_DIVERGENCES.md`.
- **Everything in English**: code, comments, docs, test names, commit messages.
- **No new dependency without a reason**; optional features stay opt-in.
- **No `unsafe`** (the crate forbids it).

## Workflow

There is no hosted CI for now: run these checks before merging.

```sh
cargo fmt --all
cargo clippy --all-targets --all-features -- -D warnings
EXPRESSION_LANGUAGE_REQUIRE_FIXTURES=1 cargo test --all-features
cargo test --no-default-features
cargo check --target wasm32-unknown-unknown
cargo +1.85 check --all-features --all-targets
cargo bench --all-features --benches -- --test   # each benchmark once, without measuring
```

The differential fixtures (`tests/fixtures/`) are produced by the real implementations. Regenerate or verify them
with `tools/regen-fixtures.sh [--check]` (needs PHP ≥ 8.3, Node ≥ 20, python3 and git).

MSRV is **1.85**; raising it is a notable change and goes in the changelog.

## Robustness: property tests and fuzzing

Arbitrary input must never panic, loop forever or use disproportionate memory, and the engine's invariants
(idempotent `dump()`, deterministic evaluation and compilation, cache namespaces, monotonic limits, serde round
trips, PHP/JS agreement on integer arithmetic) must hold for generated expressions.

- `cargo test --test property` (add `--features serde` for the serialization properties) runs the `proptest`
  suite in a few seconds; `PROPTEST_CASES=5000 cargo test --test property` digs deeper. A failing case is shrunk and
  saved in `tests/property.proptest-regressions`: commit that file together with the fix.
- `fuzz/` holds the cargo-fuzz targets (nightly): see [`fuzz/README.md`](fuzz/README.md).
  Run the one matching your change for a minute before sending a lexer, parser,
  evaluator, compiler or serialization change.
- A crash, hang or property failure becomes a test in `tests/regressions.rs` with the smallest input; while the
  bug is open it is `#[ignore = "known bug: <ID>"]` (`cargo test --test regressions -- --ignored` lists them).
