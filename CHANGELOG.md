# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project adheres to
[Semantic Versioning](https://semver.org/) (0.x: minor versions may contain breaking changes, always listed here).

## Unreleased

### Fixed

* **PHP operators at the edges** (compared with PHP 8.5 on 90,609 cases): numeric strings beyond 64 bits saturate in
  `%`, `&`, `|`, `^`, `<<` and `>>`; two such strings that look equal as floats compare as strings
  (`"9223372036854775807" == "9223372036854775808"` is now false); `NaN` is uncomparable with any string; `**` of two
  integers rounds like PHP; `"abc"[key] ?? x` takes every key PHP takes (numeric strings, booleans, floats, `null`) and
  rejects arrays and objects.
* **JavaScript dialect** (compared with Node 24): the `y` flag of `matches` only matches at the start; U+0085 is not
  white space when converting a string to a number.

* **`strtotime()` and `date_parse()` follow PHP in many more inputs** (compared with PHP 8.5 on generated inputs, UTC
  only; named zones such as `Europe/Paris` remain unsupported): milliseconds and microseconds carry into seconds;
  `back of` / `front of` with `am`/`pm`; the full table of zone abbreviations (`ut`, `gmt0` and `j` are now rejected,
  as in PHP); `gmt+05` in lower case is not a correction; plural day names (`fridays` was read as `friday` plus the zone
  `s`); `tues`, `thur`, `thurs` and `wednes` are not day names; a trailing `/` needs a two digit month and day; `@1.`
  is an error; the zone of the log format (`04/Mar/2020:12:30:00 +0100`) can be replaced by a later one.

* **Cache isolation (audit H1).** Parsed expressions cached in a cache shared between instances could be returned
  to an instance with a different dialect, function registry or deprecations (a PHP-parsed `'a\d'` was served to a
  JS instance). Keys are now prefixed by `ExpressionLanguage::cache_namespace()`: crate version, dialect and a
  stable hash of the registered functions (plus parse-time limits and policy function rules, see below).
* **No process-global side effects (audit H3).** `CompiledExpressionLanguage` no longer swaps the global panic hook.
  Functions whose compiler can fail use `ExpressionFunction::new_fallible`; `compile()` propagates that error and
  `dump_compiled()` falls back to the evaluator, as Symfony does when a compiler throws.
* **WebAssembly (audit M1).** `time()`, `mktime()`, `strtotime('now')` and the JS `now()` no longer panic on
  `wasm32-unknown-unknown`: they read the new injectable clock (`clock::set_time_source`) and return a runtime error
  when no clock is available.
* Differential fixtures: reproducible (`tools/regen-fixtures.sh [--check]`, pinned Symfony revision), a missing
  fixture is a failure when `EXPRESSION_LANGUAGE_REQUIRE_FIXTURES=1` (set in CI), and a machine-specific path no longer
  leaks into the PHP fixtures.

### Changed

* **The parser uses far less stack** (audit M3). Parsing the deepest accepted input needs at most 212 KiB of thread
  stack in a debug build (it was 2.3 MiB for nested hashes) and 132 KiB in release (was 308 KiB). Trees, errors,
  cursors, the nesting limit and the public API are unchanged. Evaluating deep trees is unchanged.
* **Breaking (intentional, pre-1.0): `Dialect` is `#[non_exhaustive]`.** It gained the `Strict` variant (see "Added"), and
  new dialects may appear in minor versions, so an exhaustive `match` on `Dialect` in downstream code needs a wildcard
  arm (`_ => ...`). Nothing else about `Php` and `Js` changes: their results, errors, cache namespaces and fixtures are
  byte-identical (the differential suites run unmodified).
* **Faster cache hits (benchmarks: 1.28 µs → 0.35 µs for `a * 2 + b - 3`).** The parsed-expression cache key is no
  longer percent-encoded (it dominated 60-80% of a cache-hit `evaluate()`), and `ArrayCache` is an O(1) LRU
  (it was O(n) per hit). `ArrayCache<K, V>` now requires `K: Clone`. Cache keys are opaque strings: an
  `ExpressionCache` adapter that needs a restricted alphabet (PSR-6) must encode them itself (`cache::rawurlencode`
  is public).
* **Cheaper reads of large values** (`benchmarks/RESULTS.md`, "Optimisations"; results, errors and the budget charged are
  unchanged, checked against naive oracles in `tests/optimizations.rs`):
  * `Array` is copy-on-write: its storage is shared by clones and copied by the first write, so **`Array::clone` is O(1)**
    and `Value` is 24 bytes instead of 80. Reading a variable, passing it to a function or comparing it no longer copies
    it: `count(big)` on 10,000 integers 109 µs → 12 µs (the rest is `count()` walking the elements), `big` 92 µs → 19 ns,
    `9999 in big` 121 → 21 µs, `max(big)` 134 → 22 µs. The public API of `Array` and `Value` is unchanged
    (including `Debug`); arrays of a literal or a range are built in one go (`1..1000` 77 → 25 µs, `[1, 2, ...]` 2x).
    Variables used as operands (`text contains 'x'`, `a ~ b`, `a == b`) are borrowed instead of cloned
    (`text ~ '!'` on 64 KiB 4.2 → 1.3 µs).
  * `x in a..b` / `x not in a..b` does not build the range when it is a run of integers (every PHP integer range, JS
    ranges of integral numbers): `n in 1..100` 4.7 µs → 47 ns, `n in 1..1000` 45 µs → 48 ns, 0 allocations. The range is
    still validated first, so the range cap, array and size limits, `Error::Limit` figures and every error are the same, and
    the size of the array that would have been built is still charged to `max_total_size`. Float and character ranges are
    built as before.
  * The size inspection of `ExecutionLimits::untrusted()` no longer allocates (it used a heap stack for every value): the
    profile costs 1.2x the default one on `rule_complex` instead of 1.6x, with the same allocations (11 instead of 26), and
    the size of an array is remembered until it changes, so reading a big variable again is not walked again.

### Documentation

* Guides under `docs/guide-*.md`, `MIGRATION.md` (from Symfony, from the TypeScript package, from 0.1.0) and
  `STABILITY.md`; the README was reorganised, with compatibility, security and performance summaries.
* Runnable examples: `basic`, `rules_engine`, `untrusted_rules`, `custom_objects`, `form_builder`, `dialects`,
  `caching`, `compiled`, `serialization` (needs `serde`) and `testing_rules`.
* README corrections: an unknown variable is a syntax error (it does not read as `null`), and the speed-up of
  `prepare` is about 5x since cache hits became faster (not 14x).

### Added

* **`Dialect::Strict`: a dialect for business rules** (specification: `docs/strict-dialect.md`; 626 normative test vectors:
  `docs/strict-vectors.json`, run by `tests/strict.rs`). It reuses the `Php` lexer, parser and precedence, and replaces the
  value semantics (new module `strictops`, one dispatch point in the evaluator; the `Php` and `Js` paths are untouched):
  * no implicit conversion between kinds: `'5' + 3`, `'a' ~ 1`, `null + 1`, `5 & '3'`, `123 contains 2` and `1 matches '/1/'`
    are `TypeError`s; only `int` widens to `float`; `==`/`!=` (and `===`/`!==`, which are aliases) are total and `false`
    across kinds (`0 == false`, `'1' == 1`), with `int`/`float` compared exactly; `<`, `>` need two numbers or two
    strings (strings by code point);
  * only a `bool` is a condition (`!`, `and`, `or`, `xor`, `? :` raise `TypeError` otherwise) and these operators return a `bool`;
  * checked integer arithmetic (`ArithmeticError` on overflow, a negative integer exponent and shift counts outside
    `0..63`), `/` always returns a `float` (`intdiv()` for integer division), `%` takes integers, no `NaN` or infinity
    can result, and a non-finite float coming from the host is a `ValueError` when an operator consumes it;
  * absence is explicit: an undefined variable, a missing array key and an unknown property are errors; `??` and `?.` are
    the only ways to look through `null`; hash keys are never normalised (`'12'` stays a string key); `3..1` is empty and
    ranges take integers only; `matches` returns a `bool`;
  * `?:` is a syntax error, an integer literal outside the 64-bit range and a non-finite float literal are syntax errors
    (`-9223372036854775808` is folded to the smallest `int`);
  * built-ins `min`, `max`, `count`, `len` (code points), `str`, `int`, `float`, `intdiv`, `floor`, `ceil`, `round`
    (no `constant()`/`enum()`; the providers are host code and keep coercing like PHP);
  * `compile()` returns `Error::Logic("The Strict dialect does not support compile().")` and `precompile` leaves every
    Strict expression out; `parse`, `lint`, `analyze`, `prepare`, `evaluate_many*`, limits, budget, cancellation and the
    access policy work as in the other dialects, and the cache namespace includes the dialect;
  * `validate` reports what Strict rejects as `EL006` errors (arithmetic, `~`, bitwise and string operators on kinds
    they do not accept) and types `/` as `float` and `matches` as `boolean`.
  New API: `Dialect::Strict`, `Key::strict_from_value`. `set_dialect`, `with_dialect`, `builder().dialect()` swap the
  built-ins both ways. The fuzz targets run all three dialects.
* **Schema-aware validation** (opt-in, nothing is evaluated):
  * `ExpressionLanguage::validate(expr, &Schema) -> Result<Vec<Diagnostic>>` (syntax errors stay `Err`, like `lint`) and
    `validate_parsed` for `ParsedExpression` / `PreparedExpression::parsed()`. It uses the dialect of the instance to
    separate provable failures (errors) from implicit coercions and uncertainty (warnings and hints), follows the
    short-circuits (`a && a.b`, `?:`, `??`, `?.`, `isset` in JS) and says nothing when types are `Any` or unknown.
  * `schema` module: `Schema` builder (dotted paths, `[]` elements, nested `Object`s, enumerations, unions, optionals,
    maps, `closed()`, declared functions) and the `Type` model (`Any`, `Unknown`, `Null`, `Boolean`, `Integer`, `Float`,
    `Number`, `String`, `Array`, `Object`, `Enum`, `Optional`, `Union`).
  * `diagnostics` module: `Diagnostic { severity, code, message, span, expected, actual, suggestion }` with stable codes
    `EL001`-`EL010` (`CODES`, `explain`), "did you mean" suggestions from the crate's Levenshtein distance, `Display`, and
    `Serialize`/`Deserialize` behind `serde` (JSON shape documented).
  * Function metadata: `FunctionSignature` and `Parameter` (name, type, optional, variadic, default, return type, examples,
    description) attached with `ExpressionFunction::{describe, param, no_params, returns, example, deterministic, pure,
    side_effects, with_signature}` / read with `ExpressionFunction::signature()`. The `deterministic`, `pure` and
    `side_effects` flags are metadata for later constant folding and do not change evaluation. The built-ins and the
    math, string, array and date providers carry metadata. The `serde` feature now also enables `indexmap/serde`.
* **Static analysis and AST introspection** (work without evaluating):
  * `ExpressionLanguage::analyze(expr) -> Analysis` and `Analysis::of(&Node)`: variables (first-use order, `??` guard),
    static property and index paths (`order.total`, `items[0].price`, `rows[].id`, null-safe forms), functions, methods
    (with receiver), operators, literals, `constant()`/`enum()` references, dynamic accesses (`dynamic_dependencies`),
    tree depth and node count, a documented complexity estimate, and source spans (byte and UTF-16 offsets). Every
    finding is *definite* or *potential* following the short-circuit semantics of `and`/`or`/`&&`/`||`, `?:`, `??` and
    `?.` (both dialects). `Serialize`/`Deserialize` behind the `serde` feature, `Display` and `report()`.
  * `visitor` module: the `Visitor` trait (pre/post-order hooks per node kind, `Flow::{Continue, Skip, Stop}`),
    `Node::accept`, `Node::walk`, `Node::pre_order`, `Node::node_count`, `Node::depth`, and the rewriting helpers
    `Node::map`, `Node::transform` and `Node::map_children`.
  * `span` module (`Span`, `SpanMap`), `Lexer::tokenize_with_spans`, `TokenStream::token_ranges`,
    `Parser::parse_with_spans` and `Parser::parse_with_variables_and_spans`: a side table with the source span of every
    node, keyed by pre-order index. `Node` and the existing `parse` functions are unchanged.
* `#![forbid(unsafe_code)]`, minimum supported Rust version **1.85** (`rust-version`).
* CI (Linux, Windows, macOS; stable and MSRV; default / no-default / all features; debug and release; clippy,
  rustfmt, docs, `cargo package`, wasm32), a differential-fixtures workflow, and a scheduled quality workflow
  (coverage, mutation testing, `cargo-audit`, `cargo-deny`, Miri).
* `AUDIT.md`, `ROADMAP.md`, `SECURITY.md`, `CONTRIBUTING.md`.
* `ExpressionFunction::new_fallible`, `ExpressionFunction::try_compile`.
* Criterion benchmarks, allocation counting and PHP/Node comparison harness (`benches/`, `benchmarks/`).
* `proptest` property tests, `cargo-fuzz` targets (`fuzz/`) and a weekly fuzz workflow.
* **Prepared expressions (audit M2).** `ExpressionLanguage::prepare` / `prepare_with_flags` return a
  `PreparedExpression` (`prepared` module; cheap `Clone`, `Send + Sync`): the parsed expression, its declared variable
  names and a snapshot of the functions, limits, access policy and dialect of the instance. `evaluate`,
  `evaluate_with_report` and `evaluate_with_cancellation` skip the names `Vec`, the cache key and the cache lookup
  (about 14x faster than `ExpressionLanguage::evaluate` on `a * b + c > 10`); `evaluate_many` and
  `evaluate_many_parallel` (scoped threads, no new dependency) evaluate a batch of records with one result per
  record, in order, each with its own budget. `CompiledExpressionLanguage::prepare` wraps the stored nodes of a
  pre-registered expression. Names are validated at prepare time; a declared variable missing from the values reads
  as `null`. `ExpressionLanguage` now keeps its functions, limits and policy behind `Arc`s (copy on write; no public
  API change). Example: `cargo run --release --example prepared_bench`.
### Resource limits, cancellation and access policy (audit H2)

Expressions can now be bounded. Nothing changes unless you opt in: the default
profile is exactly the previous behaviour (parser nesting of 256, `..` capped at
1,000,000 elements, nothing else limited), and the existing constructors and
`Node::evaluate(&Functions, &Values)` behave as before.

#### New API

* `ExecutionLimits` (`limits` module): optional ceilings on the expression
  length, tokens, tree depth and size, evaluation depth, operations, function /
  property / method calls, the size of any array or string, range length, the
  cumulative size of all intermediate values (`max_total_size`, measured with
  `Value::approx_size`), regular expression pattern length and compiled size,
  the regular expression cache, the size of deserialized trees and the capacity
  of the default parsed expression cache. Profiles: `default()` (compatible),
  `untrusted()` (strict, documented in rustdoc) and `unlimited()` (dangerous).
  Built with chainable `with_*` setters; the struct is `#[non_exhaustive]`.
* `Budget` / `EvalContext` / `ExecutionReport`: the deterministic per-evaluation
  counters. `Node::evaluate_with(&EvalContext)` is the new entry point;
  `ExpressionLanguage::evaluate_with_report` returns what an evaluation cost.
* `CancellationToken` (an `Arc<AtomicBool>`): checked every 64 operations and
  before every function and method call. `ExpressionLanguage::evaluate_with_cancellation`
  or `ExecutionLimits::with_cancellation`.
* `AccessPolicy` (`policy` module): allow / deny lists with `*` globs for
  functions, constants, properties and methods (matched on the member name and
  on the statically known dotted path, e.g. `deny_property("*.password")`).
  Distinct from the resource limits: limits bound *how much*, the policy bounds
  *what*. Functions are also checked at parse time (and by `lint`).
* `ExpressionLanguage::builder()` / `ExpressionLanguageBuilder`, plus
  `set_limits`, `set_policy`, `limits()`, `policy()` and `evaluate_nodes`.
* `Lexer::with_limits`, `Lexer::limited_by`, `Parser::with_limits`,
  `Parser::with_policy`, `SerializedParsedExpression::with_limits`.
* `Value::approx_size`.

#### Breaking changes (intentional, pre-1.0)

* `Error` is now `#[non_exhaustive]`, and has three new variants:
  `Error::Limit(LimitExceeded)`, `Error::Cancelled` and
  `Error::AccessDenied { kind, name }`. Exhaustive `match`es on `Error` need a
  wildcard arm. `Error::kind()` returns `"LimitExceeded"`, `"Cancelled"` and
  `"AccessDenied"` for them; `Error::message()` returns a constant summary for
  these three and `Display` has the details
  (`Execution limit exceeded: max_operations (10000)`).
* The parsed expression cache namespace (`cache_namespace()`) now includes the
  parse-time limits and the function rules of the access policy. Evaluation-only
  limits are not part of it.

#### Notes

* Host-provided functions, `Object` implementations and method bodies are not
  sandboxed by the engine. They can only be bounded by the cancellation points
  around the calls, the access policy and the size checks on what they return.
* Variables at the base of `a.b` / `a[b]` chains are now borrowed instead of
  cloned, so indexing a large array does not copy it.
* `CompiledExpressionLanguage` evaluates pre-registered expressions through
  `ExpressionLanguage::evaluate_nodes`, so limits and the access policy apply to them too.

## 0.1.0

Initial release: Symfony ExpressionLanguage port (PHP dialect), JavaScript dialect, providers, constant provider,
compiled expression language, optional serde support.
