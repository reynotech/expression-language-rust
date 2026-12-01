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

```sh
cargo fmt --all
cargo clippy --all-targets --all-features -- -D warnings
EXPRESSION_LANGUAGE_REQUIRE_FIXTURES=1 cargo test --all-features
cargo test --no-default-features
cargo check --target wasm32-unknown-unknown
```

The differential fixtures (`tests/fixtures/`) are produced by the real implementations. Regenerate or verify them
with `tools/regen-fixtures.sh [--check]` (needs PHP ≥ 8.3, Node ≥ 20, python3 and git).

MSRV is **1.85**; raising it is a notable change and goes in the changelog.
