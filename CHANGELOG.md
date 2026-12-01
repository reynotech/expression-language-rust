# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project adheres to
[Semantic Versioning](https://semver.org/) (0.x: minor versions may contain breaking changes, always listed here).

## Unreleased

### Fixed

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

### Added

* `#![forbid(unsafe_code)]`, minimum supported Rust version **1.85** (`rust-version`).
* CI (Linux, Windows, macOS; stable and MSRV; default / no-default / all features; debug and release; clippy,
  rustfmt, docs, `cargo package`, wasm32), a differential-fixtures workflow, and a scheduled quality workflow
  (coverage, mutation testing, `cargo-audit`, `cargo-deny`, Miri).
* `AUDIT.md`, `ROADMAP.md`, `SECURITY.md`, `CONTRIBUTING.md`.
* `ExpressionFunction::new_fallible`, `ExpressionFunction::try_compile`.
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
