# Stability and versioning policy

## Versions

The crate follows [Semantic Versioning](https://semver.org/) as Cargo applies it to `0.x` releases:

* `0.MINOR.0` may contain breaking changes. Each one is listed in [`CHANGELOG.md`](CHANGELOG.md), marked
  "Breaking", with an upgrade note in [`MIGRATION.md`](MIGRATION.md).
* `0.MINOR.PATCH` is backwards compatible: fixes and additions only.
* Only the latest published minor version receives security fixes ([`SECURITY.md`](SECURITY.md)).

`1.0.0` will be released when the public API, including the experimental parts below and the open question of
which enums are `#[non_exhaustive]`, is settled.

## What is public API

Covered by the rules above:

* every item reachable from the crate root without `#[doc(hidden)]`, as documented on docs.rs;
* the cargo features (`serde`) and what each enables;
* evaluation behaviour: results, which expressions fail and with which `Error` variant (see "Behaviour");
* the diagnostic codes `EL001`-`EL010`: a code does not change meaning, new rules get new codes;
* the names and meanings of the limits in `ExecutionLimits`.

**Not** covered, may change in any release:

* private items, the `tests/`, `benches/`, `fuzz/`, `tools/` directories and the examples;
* the exact text of error messages that have no Symfony or TypeScript counterpart, of diagnostic messages, of
  deprecation notices, of `Display`/`Debug` output and of `Analysis::report()`;
* cache keys and `cache_namespace()`: opaque strings;
* operation and size accounting (how much an expression costs against a limit), and the values chosen by
  `ExecutionLimits::untrusted()`, which may be tightened or relaxed in a minor release (listed in the changelog);
* performance and allocation behaviour.

## Experimental areas

These work and are tested, but their API and results may change more freely in a minor release (still listed in
the changelog):

| Area | Items |
|---|---|
| Static analysis | `analysis`, `Analysis` and its result types, complexity estimate, JSON shape |
| Validation | `validate`, `schema`, `diagnostics`, function signatures and metadata; which findings are reported and their severity |
| Strict dialect | `Dialect::Strict` and [`docs/strict-dialect.md`](docs/strict-dialect.md) |

## `#[non_exhaustive]`

Types that are expected to grow are `#[non_exhaustive]`: `Error`, `Dialect`, `ExecutionLimits`, `LimitKind`,
`AccessKind`, `FunctionSignature` and `Parameter`. Adding a variant or field to them is not a breaking change: match
with a wildcard arm and build the structs with their constructors and `with_*` (or builder) methods.

Other public enums and structs, such as `Value` and `Node`, are exhaustive today. Adding to them is a breaking
change and happens only in a minor release. Whether they become non-exhaustive will be decided before 1.0.

## Behaviour compatibility

The references are:

| Dialect | Reference |
|---|---|
| `Php` | Symfony `symfony/expression-language`, at the revision pinned in `tools/regen-fixtures.sh`, on PHP 8.5 |
| `Js` | `typescript-expression-language` (test suite of 3.2.1) |
| `Strict` | [`docs/strict-dialect.md`](docs/strict-dialect.md) and `docs/strict-vectors.json` |

* A change that makes this crate **match its reference** is a bug fix and may ship in a patch release, even though
  results change. It is listed under "Fixed". [Test your stored rules](docs/guide-testing.md) before upgrading.
* Moving to a newer reference version that changes behaviour ships in a minor release and is listed.
* There is no promise of compatibility beyond what the tests compare. Documented differences are in the
  [README](README.md#compatibility).

## Persisted formats

| Format | Guarantee |
|---|---|
| Expression source text | the format to persist; compatibility follows "Behaviour compatibility" |
| Serialized node trees (`serde`) | none across minor versions; regenerate from the source after upgrading |
| JSON of `Analysis`, `Diagnostic`, `Schema`, `Type`, `FunctionSignature` | experimental; changes are listed in the changelog |
| `compile()` and `dump_compiled()` output | follows the reference implementation; may change when it does or when a mismatch is fixed |
| `Node::dump()` | a display format, not for round trips |
| Test fixtures | internal, no guarantee |

## Minimum supported Rust version

The MSRV is **1.85** (`rust-version` in `Cargo.toml`) and is checked with `cargo +1.85 check --all-features --all-targets`.

* Raising it happens only in a minor release, never in a patch release, and is listed in the changelog.
* It is raised when a dependency or a language feature justifies it, not on a schedule.
* The dependencies' own releases may require a newer compiler than ours; `Cargo.lock` in the repository pins
  versions that build on the MSRV. Applications on an older toolchain can use Cargo's MSRV-aware resolver.

## Deprecation

* Public items are first marked `#[deprecated]` with a note naming the replacement.
* A deprecated item stays for at least one minor release before it is removed in a later minor release.
* A security or soundness problem can justify removing or changing an API immediately; the changelog says so.

Deprecation of *expression-level* features (such as the built-in `constant()` and `enum()`) follows the reference
implementation and is reported through the deprecation handler.
