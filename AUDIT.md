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
| H2 | High | **Resource exhaustion.** Only each range was capped (1M). `[1..999999, … ×50]` allocates 50M values (4.7 s, gigabytes). No operation budget, no cumulative size accounting, no cancellation, nothing limits array/string growth through `~`, hashes or provider functions. | Untrusted expressions | M | **Fixed**: `ExecutionLimits` (compatible `default()`, strict `untrusted()`, `unlimited()`), deterministic budget, `CancellationToken`, `AccessPolicy`, `ExpressionLanguage::builder()`; the 50-range bomb is refused in under 2 s by `untrusted()` (`tests/limits.rs`). |
| H3 | High | **Process-global side effects in library code.** `CompiledExpressionLanguage` swaps the global panic hook (`panic::set_hook`) around `catch_unwind` to detect "throwing" function compilers; it can silence unrelated panics from other threads. The default deprecation handler prints to stderr. | Multi-threaded hosts | S | **Fixed**: `ExpressionFunction::new_fallible` replaces the panic hook; the default deprecation handler (stderr, once per message) is documented and replaceable. |
| M1 | Medium | **`wasm32-unknown-unknown` runtime panic.** The crate compiles for wasm, but `time()`, `mktime()`, `strtotime('now')` and JS `now()` called `SystemTime::now()`, which panics there. | WASM users | S | **Fixed**: `clock` module with an injectable time source, used by the providers and JS `now()` (`tests/clock.rs`). |
| M2 | Medium | **Hot-path allocations.** Every `evaluate()` builds a names `Vec`, a cache-key `String` and percent-encodes it, even on cache hits. Variable reads deep-clone arrays/strings (`Value::Array` owns an `IndexMap`). | Throughput | M | **Fixed for repeated evaluation**: `PreparedExpression` skips names, key and cache (1,605 ns → 111 ns for `a * b + c > 10`, ~14× against the cache hit of that time, about 5× since cache hits became faster; 51 M evaluations/s with 8 threads in `evaluate_many_parallel`). Variable-read clones removed by copy-on-write array storage: `count(big)` on 10k elements 109 µs → ~1 µs, `x in 1..1000` 45 µs → 48 ns, cache hits 1.28 µs → 0.35 µs (see `benchmarks/RESULTS.md`). |
| M3 | Medium | **Debug-build stack use.** 256 nesting levels needed more than the 2 MiB default test-thread stack in debug builds. | Tests, debug runs | S | **Fixed for parsing**, evaluation still open (numbers below). The recursive parser functions hold no `Node`, `Error` or `Token`: nodes go on a stack owned by the parse, the error of a recursive step is boxed and the non-recursive work is in separate functions. `tests/stack_budget.rs` parses the deepest accepted input of 14 shapes on a 512 KiB thread (debug and release) and, as an ignored test, measures the figures. |
| M4 | Medium | **`Send + Sync` everywhere.** `Object`, function closures and caches require `Send + Sync`, which JS callbacks in WASM (`JsValue`) cannot satisfy. | WASM bindings | M | Design item for the WASM crate (single-threaded wrapper kept out of the core). |
| M5 | Medium | **Regex memory.** `regex` is linear-time (no ReDoS), but pattern/automaton size is only limited by the crate default (10 MB) and the compiled-regex cache is cleared at 4096 entries regardless of size. | Untrusted `matches` patterns | S | **Fixed**: `max_regex_*` limits, compiled-regex cache bounded by entries and keyed by the size limit it was built under. |
| M6 | Medium | **Differential fixtures could be skipped silently** and contained a machine-specific path in a PHP error message (not reproducible). | Test integrity | S | **Fixed**: `EXPRESSION_LANGUAGE_REQUIRE_FIXTURES`, paths normalised, `tools/regen-fixtures.sh [--check]` pinned to a Symfony revision. |
| L1 | Low | **Public enums are exhaustive** (`Error`, `Value`, `Dialect`, `Node`). Adding a variant is a breaking change. | API evolution | S | `Error` is now `#[non_exhaustive]`; `Value`, `Dialect` and `Node` to be decided before 1.0. |
| L2 | Low | **`unwrap()`/`expect()`/`unreachable!()` in library code** (about 75 sites: 31 in `strtotime`, 14 in `constant`, mutex locks). The 500,000-input smoke run triggered none; most are invariants. | Robustness | S | Tracked; cargo-fuzz targets will keep them honest. |
| L3 | Low | **`Value`'s `PartialEq` is PHP strict identity** (`NaN != NaN`, arrays order-sensitive). Surprising for `assert_eq!` users. Documented. | Ergonomics | S | Kept (decision below). |
| L4 | Low | JS-dialect error text for invalid regexps has an unusual trailing format. | Cosmetic | S | Tracked. |
| L5 | Info | No `unsafe` anywhere in the crate. | — | — | **Done**: `#![forbid(unsafe_code)]`. |

### M3: measured stack use

Minimal thread stack for the deepest accepted input of each shape (aarch64 macOS, stable; 16 KiB pages, so small
figures are coarse). "Steps" is how many times the shape repeats at the 256-level limit; a ternary, `??`, `**`, call,
index or `(`-key step takes two levels. "Evaluate" was not changed by the fix.

| Shape | Steps | Parse, debug (KiB) before → after | Parse, release (KiB) before → after | Evaluate, debug / release (KiB) |
|---|---|---|---|---|
| `((a))` | 255 | 932 → 132 | 308 → 132 | none / none |
| `!!a` | 255 | 932 → 132 | 308 → 132 | 420 / 84 |
| `[[a]]` | 255 | 2020 → 212 | 308 → 132 | 756 / 100 |
| `{k:{k:a}}` | 255 | 2388 → 212 | 308 → 132 | 756 / 100 |
| `{({(a):1}):1}` | 127 | 1652 → 180 | 308 → 132 | 372 / 52 |
| `a ? a ? a : a : a`, `?:`, `??` | 127 | 644 → 68 | 100 → 116 | 212 / 36 (`? :` only) |
| `a ** a ** a` | 127 | 228 → 20 | 36 → 52 | 1348 / 116 |
| `f(f(a))` | 127 | 980 → 84 | 180 → 68 | 372 / 20 |
| `a.m(a.m(a))` | 127 | 1444 → 116 | 244 → 68 | not reached |
| `a[a[a]]` | 127 | 1316 → 100 | 212 → 52 | not reached |
| `a.b.b` | 255 | 20 → 20 | 4 → 4 | 1540 / 180 |
| `a + a + a` | 254 | 20 → 20 | 4 → 4 | 2708 / 260 |

Per step, parsing went from at most 13.0 KiB to 1.5 KiB in debug (hash keys; 1 KiB or less for every other shape)
and from at most 2.5 KiB to 1.25 KiB in release. Evaluation recurses once per tree level and a debug build needs up to
2.6 MiB for a long operator chain: more than a Windows main thread (1 MiB) or a default Rust thread (2 MiB). Run such
trees on a bigger thread, lower `max_ast_depth`, or use a release build. This is the remaining part of M3.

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

## Findings added by fuzzing and property tests (P1)

Tooling: `cargo-fuzz` 0.13 (ASAN, nightly) targets `lexer`, `parser`, `evaluate`, `compile`, `roundtrip`, `serialized`
(each drives both dialects; 170k–920k executions per target in a 60 s run) and 19 `proptest` properties
(`tests/property.rs`). No panic, hang, runaway allocation or stack overflow was found in the engine itself. They did
find:

| ID | Finding | Status |
|---|---|---|
| RANGE-1 | A range above 2^30 elements returned PHP's `ValueError` even when the host had set `max_range_length` (smaller ranges returned `Error::Limit`). | **Fixed** (`tests/regressions.rs`) |
| RANGE-2 | JS dialect with `ExecutionLimits::unlimited()`: `(-9223372036854775807 - 1) .. 0` tried to allocate ~9e18 elements. | **Fixed**: an absolute 2^30 cap applies in both dialects |
| DUMP-1/2/3 | `dump()` is not always re-parseable: infinite floats (`INF`), `q ?? 1` with undefined `q` (`((q ?? null) ?? (1))`), a variable named like an operator (`in * t`). | **Faithful to Symfony** (it dumps identically); kept as documented limitations, `#[ignore]`d regression tests |
| JS-DUMP-1…5 | The JS dump follows the TypeScript port: no parentheses around scalar literals before member access, `\000` escapes, JS object key order, `{"undefined": 0}` for computed keys. | **Faithful to the TypeScript port**; documented, `#[ignore]`d |

`dump()` is a debugging/display format, not a serialization format: use the `serde` feature for round-tripping trees.
