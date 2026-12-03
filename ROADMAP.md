# Roadmap

Based on the findings in [`AUDIT.md`](AUDIT.md). Items are ordered by evidence, not by how attractive they are.
Nothing below is released until it has tests, documentation and (when it touches behaviour) a differential check.

## P0 — foundations (in progress)

| Item | State |
|---|---|
| Technical audit | ✅ `AUDIT.md` |
| CI: Linux/Windows/macOS, stable + MSRV 1.85, feature matrix, clippy, rustfmt, docs, `cargo package`, wasm build | ✅ `.github/workflows/ci.yml` |
| Differential fixtures: reproducible (`tools/regen-fixtures.sh [--check]`), missing fixtures fail CI | ✅ |
| Cache isolation (dialect, registry, flags, names) | ✅ `tests/cache_isolation.rs` |
| Execution limits, deterministic budget, cancellation, access policy | 🚧 |
| Remove global side effects (panic hook), `Error` `#[non_exhaustive]`, `forbid(unsafe_code)` | 🚧 |
| Injectable clock (WASM-safe) | ✅ |

## P1 — measure, then build on the base

- **Benchmarks** (Criterion): lexer throughput, cold/cached parse, evaluation, property access, custom functions,
  contention, memory. Compare with Symfony and the TypeScript port where methodologically valid. Record hardware
  and versions. *Optimisations (clone reduction, shared ASTs, interning, constant folding) only after numbers.*
- **`prepare()`** — a prepared expression that skips name collection, key building and cache lookups
  (`ParsedExpression` stays the representation; no parallel system), plus `evaluate_many` over a slice, with no
  async runtime requirement.
- **AST introspection and static analysis** (`analyze()`), a `Visitor` over `Node`, spans for every node.
- **Fuzzing** (`cargo-fuzz`: lexer, parser, evaluator, both dialects) and **property tests** (`proptest`:
  dump/parse round-trip, compile determinism, dialect invariants).

## P2 — only if P1 shows the need

- ✅ Schema-aware validation (`validate(expr, &schema)`), function metadata (arguments, purity, determinism).
- ✅ A `Strict` dialect (no implicit coercions) with its own written semantics and tests: `Dialect::Strict`,
  [`docs/strict-dialect.md`](docs/strict-dialect.md), 626 vectors in `tests/strict.rs`.
- Further bindings (PHP via ext-php-rs, Python via PyO3, C ABI), each versioned independently.
- ✅ Optimisations justified by benchmarks (shared arrays, borrowed operands, `x in a..b` without building the range).

## P3 — exploratory

- Bytecode/VM as a **separate** API (`compile()` keeps meaning "emit PHP/JS source"); only if benchmarks show a
  win and differential tests prove equivalence.
- Interactive playground (WASM).
- API stabilisation for 1.0.

## Not justified yet (deliberately deferred)

- A `ValueSemantics` trait with dynamic dispatch: the two dialects are branches in a handful of functions;
  a trait would add indirection without removing duplication. The third dialect (`Strict`) exists now and lives in its own
  module (`strictops`) behind a single dispatch point in the evaluator, still without a trait: revisit if a fourth appears.
- Splitting into a workspace before the WASM crate exists (the move is cheap later and breaking publish layout
  now has no benefit).
- **WebAssembly / npm package.** Removed from P1: it is worth building only when a concrete consumer exists (for
  instance a rules screen in a Quasar/Vue app that must evaluate the PHP dialect client-side). The core keeps the door
  open: it builds for `wasm32-unknown-unknown` (checked in CI) and the clock is injectable. When it is picked up it
  needs a defined `Value` ⇄ JS mapping (NaN, ±Infinity, -0, BigInt, `undefined`, integer precision) and a separate crate,
  because JS callbacks are not `Send + Sync` and the core must not be weakened for them.
- Tokio or any async runtime: cancellation is an `Arc<AtomicBool>` token.
