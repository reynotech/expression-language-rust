# Technical audit

Audit of `expression-language` 0.1.0 (commit `main` at publication), run against the repository as it was
published. Everything below was **measured or reproduced**, not assumed. Status is kept up to date as fixes land.

## Method

- Read of the whole crate (about 11,500 lines): lexer, parser, AST, evaluators (PHP and JS dialects), compilers,
  providers, cache, precompilation, serialization.
- Baseline: `cargo fmt`, `clippy --all-targets`, full test-suite (default, `--no-default-features`,
  `--features serde`), release build, `wasm32-unknown-unknown` build, MSRV probing.
- Fuzz-style smoke runs (release build): 300,000 random token-soup expressions evaluated **and** compiled in both
  dialects, 200,000 random calls to the provider functions (`strtotime`, `date_parse`, `mktime`, `substr`, …),
  and a set of adversarial resource tests (huge ranges, deep nesting, long chains, regex bombs, big hashes).
- Cross-instance cache experiment (shared `ExpressionCache` between dialects, function registries, flags).

Result summary: **no panics and no stack overflows** were found in 500,000 random inputs (nesting is bounded by the
parser at 256 levels); the real problems are cache isolation, resource exhaustion, global state and portability.

## Findings

Severity = how bad if it happens. Impact = who is affected. Effort: S (hours), M (days), L (weeks).

| ID | Severity | Finding | Impact | Effort | Status |
|---|---|---|---|---|---|
| H1 | High | **Cache aliasing across dialects / registries.** The cache key was `source//names//flags`. Two instances sharing an `ExpressionCache` with different dialects (or function registries, or deprecations) returned each other's trees. Reproduced: PHP-first then JS on a shared cache evaluated `'a\d'` to `"ad"` instead of `"a\\d"`. | Anyone sharing a cache | S | **Fixed**: keys are namespaced by crate version, dialect and a stable hash of the function registry (`ExpressionLanguage::cache_namespace()`); `tests/cache_isolation.rs`. |
| H2 | High | **Resource exhaustion.** Only each range was capped (1M). `[1..999999, … ×50]` allocates 50M values (4.7 s, gigabytes). No operation budget, no cumulative size accounting, no cancellation, nothing limits array/string growth through `~`, hashes or provider functions. | Untrusted expressions | M | In progress: `ExecutionLimits`, deterministic budget, cancellation, access policy. |
| H3 | High | **Process-global side effects in library code.** `CompiledExpressionLanguage` swaps the global panic hook (`panic::set_hook`) around `catch_unwind` to detect "throwing" function compilers; it can silence unrelated panics from other threads. The default deprecation handler prints to stderr. | Multi-threaded hosts | S | Planned: fallible compiler API instead of panic detection; stderr handler documented/opt-out. |
| M1 | Medium | **`wasm32-unknown-unknown` runtime panic.** The crate compiles for wasm, but `time()`, `mktime()`, `strtotime('now')` and JS `now()` called `SystemTime::now()`, which panics there. | WASM users | S | **Fixed** for the providers (`clock` module with an injectable time source); the JS `now()` built-in follows with the limits work. |
| M2 | Medium | **Hot-path allocations.** Every `evaluate()` builds a names `Vec`, a cache-key `String` and percent-encodes it, even on cache hits. Variable reads deep-clone arrays/strings (`Value::Array` owns an `IndexMap`). | Throughput | M | Planned: `prepare()`; measure first (P1 benchmarks). |
| M3 | Medium | **Debug-build stack use.** 256 nesting levels need more than the 2 MiB default test-thread stack in debug builds. Release is fine. | Tests, debug runs | S | Mitigated by configurable depth limits; documented. |
| M4 | Medium | **`Send + Sync` everywhere.** `Object`, function closures and caches require `Send + Sync`, which JS callbacks in WASM (`JsValue`) cannot satisfy. | WASM bindings | M | Design item for the WASM crate (single-threaded wrapper kept out of the core). |
| M5 | Medium | **Regex memory.** `regex` is linear-time (no ReDoS), but pattern/automaton size is only limited by the crate default (10 MB) and the compiled-regex cache is cleared at 4096 entries regardless of size. | Untrusted `matches` patterns | S | In progress with the limits work. |
| M6 | Medium | **Differential fixtures could be skipped silently** and contained a machine-specific path in a PHP error message (not reproducible). | Test integrity | S | **Fixed**: `EXPRESSION_LANGUAGE_REQUIRE_FIXTURES`, paths normalised, `tools/regen-fixtures.sh [--check]` pinned to a Symfony revision. |
| L1 | Low | **Public enums are exhaustive** (`Error`, `Value`, `Dialect`, `Node`). Adding a variant is a breaking change. | API evolution | S | `Error` becomes `#[non_exhaustive]` with the limits work; the others to be decided before 1.0. |
| L2 | Low | **`unwrap()`/`expect()`/`unreachable!()` in library code** (about 75 sites: 31 in `strtotime`, 14 in `constant`, mutex locks). The 500,000-input smoke run triggered none; most are invariants. | Robustness | S | Tracked; cargo-fuzz targets will keep them honest. |
| L3 | Low | **`Value`'s `PartialEq` is PHP strict identity** (`NaN != NaN`, arrays order-sensitive). Surprising for `assert_eq!` users. Documented. | Ergonomics | S | Kept (decision below). |
| L4 | Low | JS-dialect error text for invalid regexps has an unusual trailing format. | Cosmetic | S | Tracked. |
| L5 | Info | No `unsafe` anywhere in the crate. | — | — | `#![forbid(unsafe_code)]` to be added. |

## Decisions to keep

- **PHP is the default dialect; JS is opt-in** and carried by `Functions` so `Node::evaluate`/`Compiler` need no
  extra parameter. Keeps the Symfony-compatible API intact.
- **`ParsedExpression` is `Arc`-backed**: cloning from a cache is O(1).
- **Immutable, shareable `Parser`** with per-parse context; no hidden mutable state.
- **`compile()` emits PHP (or JS) source and is independent of evaluation**; any future bytecode must be a separate API.
- **Differential testing against the real implementations** (PHP 8.5 and Node 24) is the correctness backbone.
- **`regex` crate for `matches`**: linear-time guarantee outweighs PCRE feature parity.
- **Opt-in for everything that changes semantics** (dialects, `serde`, providers).

## Dependency and portability notes

- Runtime dependencies: `indexmap`, `regex` (and `serde`/`serde_json` behind the `serde` feature). Minimum
  supported Rust version: **1.85** (set by `indexmap`/`hashbrown`, edition 2024).
- WASM: builds on `wasm32-unknown-unknown`; the clock must be injected (see M1).
- No `unsafe`; no async runtime dependency.
