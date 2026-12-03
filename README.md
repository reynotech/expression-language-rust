# expression-language

[![crates.io](https://img.shields.io/crates/v/expression-language.svg)](https://crates.io/crates/expression-language)
[![docs.rs](https://docs.rs/expression-language/badge.svg)](https://docs.rs/expression-language)
[![CI](https://github.com/reynotech/expression-language-rust/actions/workflows/ci.yml/badge.svg)](https://github.com/reynotech/expression-language-rust/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/reynotech/expression-language-rust/blob/main/LICENSE)
[![MSRV 1.85](https://img.shields.io/badge/MSRV-1.85-informational.svg)](https://github.com/reynotech/expression-language-rust/blob/main/STABILITY.md#minimum-supported-rust-version)

A Rust port of the [Symfony ExpressionLanguage](https://symfony.com/doc/current/components/expression_language.html)
component: small, safe-to-embed expressions such as `order.total > 100 and customer.country in ['MX', 'US']`,
for business rules, filters, computed fields and conditional forms.

The default dialect follows `symfony/expression-language` (8.2-dev): the same lexer, precedence-climbing parser
and node tree, PHP 8 value semantics and Symfony's error messages, checked against the real component. Opt-in
dialects follow the TypeScript port (`Js`) or forbid implicit conversions (`Strict`).

**What it is not.** This is an expression language, not a PHP or JavaScript runtime: no statements, loops,
assignments or access to a standard library beyond the functions you register. A dialect selects the *value
semantics* of the same kind of expression. `compile()` translates an expression into **source code for another
runtime**; Rust never executes that output.

> Status: pre-1.0. This README describes the development tree; [`CHANGELOG.md`](CHANGELOG.md) lists under
> "Unreleased" what is newer than the latest release, and [`STABILITY.md`](STABILITY.md) what may change.

## Contents

[Installation](#installation) · [Quick start](#quick-start) · [Features](#features) · [Usage](#usage) ·
[Compatibility](#compatibility) · [Security](#security) · [Performance](#performance) ·
[Documentation](#documentation)

## Installation

```toml
[dependencies]
expression-language = "0.1"
# JSON serialization of parsed expressions, analyses, schemas and diagnostics:
# expression-language = { version = "0.1", features = ["serde"] }
```

Minimum supported Rust version: **1.85**. The crate forbids `unsafe`, has two runtime dependencies (`indexmap`,
`regex`; `serde` and `serde_json` with the `serde` feature) and builds for `wasm32-unknown-unknown` (install a
clock with `clock::set_time_source`, since that target has none).

## Quick start

```rust
use expression_language::{ExpressionLanguage, Value, Values};

let el = ExpressionLanguage::new();

let mut vars = Values::new();
vars.insert("price".into(), Value::Int(120));

assert_eq!(
    el.evaluate("price > 100 ? 'big' : 'small'", &vars)?,
    Value::String("big".into())
);
# Ok::<(), expression_language::Error>(())
```

## Features

| Capability | `Php` (default) | `Js` | `Strict` |
|---|:-:|:-:|:-:|
| `evaluate`, `parse`, `lint` | yes | yes | yes |
| Value semantics | PHP 8 | JavaScript (as the TS port) | no implicit conversions |
| `compile()` | PHP source | TS-port format | no |
| Custom functions, providers, `Object` types | yes | yes | yes |
| Built-in `constant()` / `enum()` (deprecated) | yes | yes | no |
| Other built-ins | `min max count` | `min max count now isset` | `min max count len str int float intdiv floor ceil round` |
| `prepare`, `evaluate_many`, `evaluate_many_parallel` | yes | yes | yes |
| Parsed-expression cache (namespaced, replaceable) | yes | yes | yes |
| Execution limits, cancellation, access policy | yes | yes | yes |
| `analyze`, `Visitor`, source spans (experimental) | yes | yes | yes |
| Schema validation and diagnostics (experimental) | yes | yes | yes |
| `CompiledExpressionLanguage` | yes | yes (emits PHP) | evaluates, never precompiles |
| Serialization of parsed trees (`serde` feature) | yes | yes | yes |

Optional function providers (not registered by default): `MathProvider`, `StringProvider`, `ArrayProvider`,
`DateProvider`, and `ConstantFunctionProvider` for an allow-list of constants. The first four keep PHP behaviour
in every dialect.

The language itself: literals, arrays `[1, 2]`, hashes `{a: 1}`, `/* comments */`, numbers like `1_000` and
`1e3`, property, method and `[]` access, and the operators
`+ - * / % ** ~ .. & | ^ << >> == === != !== < > <= >= && || ! and or xor not in "not in" contains "starts with"
"ends with" matches ?: ?? ?.`.

## Usage

### Variables, objects and functions

```rust
use expression_language::*;

let mut el = ExpressionLanguage::new();

// custom function: the first closure compiles (to PHP), the second evaluates.
// The engine does not check the argument count: never index `args` blindly.
el.register(
    "double",
    |args| format!("(2 * {})", args.join(", ")),
    |_values, args| match args {
        [n] => expression_language::ops::mul(n, &Value::Int(2)),
        _ => Err(Error::Type("double() expects one argument".into())),
    },
)?;

let user = DynObject::new("User")
    .property("name", "Ada")
    .method("greet", |a| {
        Ok(Value::String(format!("hi {}", a.first().and_then(Value::as_str).unwrap_or(""))))
    })
    .into_value();

let mut vars = Values::new();
vars.insert("user".into(), user);

el.evaluate("user.greet(user.name) ~ '!'", &vars)?;   // "hi Ada!"
el.evaluate("double(21)", &Values::new())?;           // 42
el.evaluate("user?.missing ?? 'n/a'", &vars)?;        // "n/a"
# Ok::<(), Error>(())
```

Implement `Object` for your own types (`get_property`, `call_method`, `is_array_access` / `offset_get`, ...). Guides:
[functions](docs/guide-functions.md), [objects](docs/guide-objects.md).

### Providers and constants

```rust
use expression_language::providers::*;
use expression_language::*;

let el = ExpressionLanguage::with_providers(&[&MathProvider, &StringProvider, &ArrayProvider, &DateProvider])?;
el.evaluate("strtoupper(implode('-', array_reverse(['a', 'b'])))", &Values::new())?; // "B-A"

// constant() / enum() restricted to an allow-list
let constants = Constants::new();               // ~330 PHP core constants (PHP_INT_MAX, M_PI, …)
let mut el = ExpressionLanguage::with_constants(constants.clone());
el.register_provider(&ConstantFunctionProvider::new(&["PHP_INT_*"], constants)?)?;
# Ok::<(), Error>(())
```

### Compiling, linting and errors

```rust
use expression_language::*;

let el = ExpressionLanguage::new();
el.compile("a + 1", &["a".into()])?;                  // "($a + 1)"
el.lint("a +", &["a".into()], 0).unwrap_err();        // SyntaxError with position and suggestion
el.lint("x + 1", &[], IGNORE_UNKNOWN_VARIABLES)?;
# Ok::<(), expression_language::Error>(())
```

`compile()` output is meant for another runtime (see [compiled expressions](docs/guide-compiled.md)). Errors are
variants of [`Error`](https://docs.rs/expression-language/latest/expression_language/enum.Error.html) (`Syntax`,
`Runtime`, `DivisionByZero`, `Type`, `Value`, `Arithmetic`, `Logic`, `Limit`, `Cancelled`, `AccessDenied`, ...;
the enum is `#[non_exhaustive]`). In the PHP dialect the messages are Symfony's
(``Variable "a" is not valid around position 1 for expression `a + 1`. Did you mean "b"?``).

### JavaScript dialect

`Dialect::Js` follows [typescript-expression-language](https://github.com/andreasnicolaou/typescript-expression-language)
(JavaScript operators and truthiness, `~` stringifying with JS rules, `matches` returning a boolean, UTF-16 token
cursors, the extra `isset()` and `now()` built-ins). Its `compile()` output mirrors that package, which is not
always runnable JavaScript (`~` is written as `.`, and several operators become helper calls).

```rust
use expression_language::*;

let el = ExpressionLanguage::with_dialect(Dialect::Js);
assert_eq!(el.evaluate("'5' + 3", &Values::new())?, Value::String("53".into()));
assert_eq!(el.evaluate("true ~ '!'", &Values::new())?, Value::String("true!".into()));
assert_eq!(el.compile("a + 1", &["a".into()])?, "(a + 1)");
# Ok::<(), Error>(())
```

The JS operators are checked against Node.js (`tools/js-oracle`), the PHP ones against PHP (`tools/php-oracle`).

### Strict dialect

`Dialect::Strict` is for business rules: expressions stored in a database and evaluated against records, where a
wrong answer is worse than an error. It speaks the PHP syntax (same lexer, parser and precedence) but converts
nothing implicitly: a wrong kind is an error, never a silent result. See
[choosing a dialect](docs/guide-dialects.md).

```rust
use expression_language::*;

let el = ExpressionLanguage::with_dialect(Dialect::Strict);
let none = Values::new();

// no coercions: PHP says 8, JavaScript says "53", Strict says no
assert!(matches!(el.evaluate("'5' + 3", &none), Err(Error::Type(_))));
assert_eq!(el.evaluate("0 == false", &none)?, Value::Bool(false));   // equality is total and false across kinds
assert!(el.evaluate("'0' ? 1 : 2", &none).is_err());                 // only a bool is a condition

// checked arithmetic, a stable result kind
assert!(matches!(el.evaluate("9223372036854775807 + 1", &none), Err(Error::Arithmetic(_))));
assert_eq!(el.evaluate("6 / 2", &none)?, Value::Float(3.0));         // `/` is always a float
assert_eq!(el.evaluate("intdiv(7, 2)", &none)?, Value::Int(3));

// explicit conversions and explicit absence
assert_eq!(el.evaluate("'n=' ~ str(1)", &none)?, Value::from("n=1"));
assert_eq!(el.evaluate("int('42') + 1", &none)?, Value::Int(43));
assert_eq!(el.evaluate("user?.name ?? 'anonymous'", &Values::from_iter([("user".to_owned(), Value::Null)]))?, Value::from("anonymous"));
assert!(el.evaluate("{a: 1}['b']", &none).is_err());                // a missing key is an error, not null

// the rest of the machinery is shared: limits, policy, prepare, analyze, lint, validate
let rule = el.prepare("price * qty > 100", &[Name::new("price"), Name::new("qty")])?;
let record = Values::from_iter([("price".to_owned(), Value::Int(30)), ("qty".to_owned(), Value::Int(4))]);
assert_eq!(rule.evaluate(&record)?, Value::Bool(true));
# Ok::<(), Error>(())
```

What differs from `Php`/`Js`, in short (the full specification, with the open questions and how they were decided, is
[`docs/strict-dialect.md`](docs/strict-dialect.md), and its 626 vectors, [`docs/strict-vectors.json`](docs/strict-vectors.json),
run in `tests/strict.rs`):

- `+ - * / % ** ~ & | ^ << >> < > <= >= .. matches contains` take exactly the kinds they name; `~` joins strings
  only (`'a' ~ str(1)`); `in` needs an array; `a..b` takes integers and is empty when `a > b`.
- `int` overflow, a negative integer exponent and shift counts outside `0..63` are `ArithmeticError`; no `NaN` or
  infinity can result; integer literals out of the 64-bit range and `?:` are syntax errors.
- Undefined variables, missing keys and unknown properties are errors; `??` and `?.` are the only way through `null`.
  `===`/`!==` are aliases of `==`/`!=` (`1 === 1.0` is `true`).
- Built-ins: `min`, `max`, `count`, `len` (code points), `str`, `int`, `float`, `intdiv`, `floor`, `ceil`, `round`.
  The function providers are host code and keep their PHP-like coercions: allow-list them with an `AccessPolicy`.
- `compile()` is not supported (`Error::Logic`) and `precompile` leaves Strict expressions out: the PHP source of
  `a + b` would coerce, which is exactly what this dialect exists to avoid.

### Untrusted expressions: limits, policy, cancellation

The default configuration is Symfony-compatible and permissive. For rules written by users, opt in to bounds and
an allow-list (see the [cookbook](docs/guide-untrusted-rules.md)):

```rust
use expression_language::*;

let el = ExpressionLanguage::builder()
    .dialect(Dialect::Php)
    .limits(ExecutionLimits::untrusted().with_max_operations(1_000))
    .policy(AccessPolicy::allow_all().deny_property("*.password"))
    .build()?;

// an expression that tries to allocate 50 million values is refused, deterministically
let bomb = format!("[{}]", vec!["1..999999"; 50].join(","));
assert!(matches!(el.evaluate(bomb.as_str(), &Values::new()), Err(Error::Limit(_))));
# Ok::<(), Error>(())
```

Limits cover expression length, tokens, AST depth and size, evaluation depth, operations, calls, array and string
sizes, ranges, regex size, cumulative value size and deserialized input; `CancellationToken` lets another thread
stop an evaluation (no async runtime needed). Host functions and `Object` implementations you register are **not**
sandboxed.

### Prepared expressions

`ExpressionLanguage::evaluate` collects the variable names, builds the cache key and looks the parsed expression
up on every call. To run one expression against many records, prepare it once:

```rust
use expression_language::*;

let el = ExpressionLanguage::builder()
    .limits(ExecutionLimits::untrusted())
    .build()?;
let rule = el.prepare("price * quantity > 100", &[Name::new("price"), Name::new("quantity")])?;

let records: Vec<Values> = (1..=4)
    .map(|n| Values::from_iter([("price".to_owned(), Value::Int(30)), ("quantity".to_owned(), Value::Int(n))]))
    .collect();
assert_eq!(rule.evaluate(&records[3])?, Value::Bool(true));

// one result per record, in order, a failing record does not stop the batch; each record has its own budget
let results = rule.evaluate_many(&records);
assert_eq!(results.len(), 4);
// the same on scoped threads (std only; 0 = available parallelism), same results in the same order
assert_eq!(rule.evaluate_many_parallel(&records, 4), results);
# Ok::<(), Error>(())
```

A `PreparedExpression` is `Clone` (one `Arc`) and `Send + Sync`, and keeps a snapshot of the functions, limits,
access policy and dialect of the instance that made it. Variable names are declared and validated when preparing:
an unknown variable is a syntax error then, and a declared variable that is missing from the values reads as `null`
(undefined, so an error, in `Strict`), where `evaluate` would fail at parse time. Custom functions and objects are
called from several threads by `evaluate_many_parallel`. See [prepared expressions](docs/guide-prepared.md) and
[caching](docs/guide-caching.md).

### Static analysis

`ExpressionLanguage::analyze` reports what an expression depends on **without evaluating it**: computed fields,
dynamic forms, permission engines, dependency graphs, editors. It accepts any variable and function, in the
dialect of the instance:

```rust
use expression_language::analysis::Certainty;
use expression_language::ExpressionLanguage;

let el = ExpressionLanguage::new();
let analysis = el.analyze("order.total > threshold && user.active")?;

assert_eq!(analysis.variable_names(), ["order", "threshold", "user"]);
assert_eq!(analysis.property_paths(), ["order.total", "user.active"]);
assert_eq!(analysis.operator_names(), ["&&", ">"]);

// `user.active` sits on the right of `&&`: it is only a *potential* dependency
assert_eq!(analysis.definite_property_paths(), ["order.total"]);
assert_eq!(analysis.properties[1].certainty, Certainty::Potential);

// where `user.active` is in the source (byte and UTF-16 offsets)
let span = analysis.properties[1].occurrences[0].span.unwrap();
assert_eq!(span.slice("order.total > threshold && user.active"), "user.active");
assert_eq!((span.start, span.end), (27, 38));
# Ok::<(), expression_language::Error>(())
```

An `Analysis` lists variables, static property and index paths (`items[0].price`, `rows[].id`), functions,
methods, operators, literals, the accesses that cannot be resolved statically (`dynamic_dependencies`) and size
metrics, each *definite* or *potential* following the short-circuit rules. To write your own analyses,
`Node::accept` drives a `Visitor`, `Node::walk` does the same with a closure, and `Node::map` /
`Node::transform` build rewritten trees ([guide](docs/guide-analysis.md)):

```rust
use expression_language::visitor::{Flow, NodeContext, Visitor};
use expression_language::{ConstantNode, ExpressionLanguage, Value};

#[derive(Default)]
struct Strings(Vec<String>);

impl Visitor for Strings {
    fn visit_constant(&mut self, node: &ConstantNode, _cx: &NodeContext) -> Flow {
        if let (Value::String(s), false) = (&node.value, node.is_identifier) {
            self.0.push(s.clone());
        }
        Flow::Continue
    }
}

let parsed = ExpressionLanguage::new().parse("role in ['admin', 'staff']", &[], 3)?;
let mut strings = Strings::default();
parsed.nodes().accept(&mut strings);
assert_eq!(strings.0, ["admin", "staff"]);
# Ok::<(), expression_language::Error>(())
```

Nodes carry no positions; `Parser::parse_with_spans` returns a side table (`SpanMap`) indexed by the pre-order
position of each node.

### Schema validation

`lint` only tells whether an expression is syntactically valid. `ExpressionLanguage::validate` checks it against a
`Schema` (the variables, object properties and functions you intend to offer) **without evaluating anything**, and
returns `Diagnostic`s with a severity, a stable code (`EL001`-`EL010`), a message, the source span, the expected
and actual types and "did you mean" suggestions. Syntax errors are still `Err`.

```rust
use expression_language::schema::{Object, Schema, Type};
use expression_language::{ExpressionLanguage, Severity};

let schema = Schema::new()
    .number("order.total")
    .enumeration("order.status", ["open", "closed"])
    .field("order.items[].price", Type::Number)
    .optional("user", Type::Object(Object::new().boolean("active").string("name")))
    .closed(); // undeclared variables and properties are errors

let el = ExpressionLanguage::new();

let source = "order.totl > 100";
let found = el.validate(source, &schema)?;
assert_eq!(found[0].code, "EL002");
assert_eq!(found[0].severity, Severity::Error);
assert_eq!(found[0].span.unwrap().slice(source), "totl");
assert_eq!(found[0].suggestion.as_deref(), Some("total"));

// `user` may be null: a warning, unless the expression checks it first
assert_eq!(el.validate("user.active", &schema)?[0].code, "EL009");
assert!(el.validate("user && user.active", &schema)?.is_empty());
assert!(el.validate("user?.active ?? false", &schema)?.is_empty());

// decided by the types
assert_eq!(el.validate("order.status == 'bogus'", &schema)?[0].code, "EL008");
# Ok::<(), expression_language::Error>(())
```

It is not static typing: provable failures are errors, possibly-failing code and implicit coercions are warnings
or hints, and it stays silent when it cannot tell. The codes and schema builders are described in the
[validation guide](docs/guide-validation.md).

## Compatibility

Compatibility means: what the tests compare is equal; anything else may differ. Report a difference you find.

### With Symfony ExpressionLanguage (`Dialect::Php`)

Checked against the real component on PHP 8.5, at the revision pinned in `tools/regen-fixtures.sh`
(`tests/differential.rs`: about 22,000 evaluation cases and 670 syntax cases) and with ported Symfony tests:

* results and value semantics (loose comparisons, numeric strings, integer overflow to float);
* error class and message (`ArgumentCountError` is reported as `TypeError`, and PHP's `, called in ...` suffix is
  dropped);
* `compile()` output and node dumps; `dump_compiled()` generates Symfony's PHP file.

Deliberately or necessarily different:

| Topic | Symfony | This crate |
|---|---|---|
| Compiled code | executed by PHP | emitted only; Rust cannot run it |
| `matches` | PCRE | the `regex` crate: delimiters and flags `imsxUuA`; no lookaround or backreferences |
| `a..b` size | PHP's `range()` limit | 1,000,000 elements by default |
| Strings | byte strings | UTF-8; invalid results (`substr` cutting a character) become U+FFFD |
| Missing array key or object property | `null` with a PHP warning | `null`, no warning |
| Host objects | any PHP object | types implementing `Object` |
| `constant()` / `enum()` | PHP's constants | a `Constants` registry you fill (PHP core constants preloaded) |
| Cache | PSR-6 pool | the `ExpressionCache` trait; opaque, namespaced keys |
| `CompiledExpressionLanguage` | `require`s the generated file | keeps `CompiledExpressions` in memory |
| Errors | exceptions | the `Error` enum |

Additions with no Symfony counterpart: limits, access policy, cancellation, prepared expressions, analysis,
validation, the `Strict` dialect and the optional providers (modelled on the TypeScript port).

### With typescript-expression-language (`Dialect::Js`)

Its test suite (version 3.2.1) is ported to `tests/ts_*.rs` with the same inputs and expectations, and the
JavaScript operators are compared with Node.js (`tests/differential_js.rs`: about 13,000 applications over 26
values). [`TS_DIVERGENCES.md`](TS_DIVERGENCES.md) records which tests cannot be expressed in Rust.

Same: syntax, operators and truthiness, built-ins, `compile()` output format, provider names.

Different:

* there is no `undefined` (only `null`) and no `-0`;
* arrays are values, so `==` between two arrays is always `false`;
* no JavaScript globals, prototypes or `new Function`: functions and objects are written in Rust
  (`ExpressionFunction::simple_js` is the counterpart of `fromJs` for the compiled form);
* the providers follow PHP 8 behaviour, whereas the package's are built on Locutus: compare edge cases;
* `matches` uses the Rust `regex` crate (no lookaround or backreferences);
* the API, errors and serialized form are this crate's, not the package's.

### Known differences and limitations (all dialects)

* An unknown variable is a syntax error. A variable that was declared when parsing or preparing but is missing
  from the values reads as `null` (`Strict`: an error).
* A missing array key or object property is `null` in `Php` and `Js`, and an error in `Strict`; reading a property
  of a non-object is an error in all three.
* `DateProvider` has no time-zone database: `UTC`, offsets and abbreviations work; `strtotime` returns `false` for
  names such as `Europe/Paris`.
* Debug builds use much more stack than release builds near the 256-level nesting limit
  ([`AUDIT.md`](AUDIT.md), M3).

## Security

Evaluating expressions written by other people is a security decision. [`SECURITY.md`](SECURITY.md) has the
threat model and how to report a vulnerability. In short:

* the engine has no `unsafe`, no `eval` and no I/O of its own, bounds parser nesting, and uses a linear-time
  regex engine;
* the **default profile is permissive**: use `ExecutionLimits::untrusted()`, a deny-by-default `AccessPolicy` and
  a cancellation token ([cookbook](docs/guide-untrusted-rules.md));
* functions, methods and `Object` implementations you register are **not sandboxed**;
* indexing a plain array is data access and is not covered by the policy: pass only what a rule may see;
* never execute `compile()` output of untrusted expressions without a sandbox; load serialized trees only from
  trusted sources.

## Performance

Headline figures from [`benchmarks/RESULTS.md`](benchmarks/RESULTS.md), measured on an Apple M2 Max laptop under
load (treat absolute values as roughly +-20%; method and raw data are there):

| Measure (`a * 2 + b - 3` unless noted) | Time |
|---|--:|
| Evaluating a parsed tree (`Node::evaluate`) | 113 ns, no allocation |
| `PreparedExpression::evaluate` (`a * b + c > 10`) | 111 ns |
| `parse` on a warm cache | 352 ns |
| Lex and parse, no cache (Symfony on PHP 8.5: 14.3 µs) | 1.41 µs |
| Evaluating the tree, Symfony on PHP 8.5 | 1.52 µs (Rust: 113 ns) |

The cross-language rows compare single stages, not whole applications; for `evaluate()` end to end the gap is much
smaller (Symfony caches well), so check the tables before drawing conclusions. If one expression runs often, use
`prepare`. `cargo run --release --example prepared_bench` measures your machine.

## How fidelity is checked

* **Symfony's PHP tests**, ported: lexer, parser, nodes, `ExpressionLanguage`, `ConstantFunctionProvider`,
  `CompiledExpressionLanguage` (`tests/{lexer,parser,nodes,expression_language,constants,compiled,...}.rs`).
* **The TypeScript tests** (`tests/ts_*.rs`), run in `Dialect::Js`; the few with no Rust equivalent are
  `#[ignore]`d with a reason.
* **Differential tests** against the real Symfony component and Node.js; the fixtures are regenerated or verified
  with `tools/regen-fixtures.sh [--check]` (they live in the repository, not in the published crate).
* **Strict dialect**: 626 vectors in [`docs/strict-vectors.json`](docs/strict-vectors.json) (`tests/strict.rs`).
* Property tests and fuzz targets for robustness.

## Documentation

Guides:

* [Custom functions, providers and constants](docs/guide-functions.md)
* [Custom objects](docs/guide-objects.md)
* [Running untrusted rules: limits, policy, cancellation](docs/guide-untrusted-rules.md)
* [Prepared expressions and batches](docs/guide-prepared.md)
* [Caching](docs/guide-caching.md)
* [Static analysis and the visitor](docs/guide-analysis.md)
* [Schema validation and diagnostics](docs/guide-validation.md)
* [Choosing a dialect](docs/guide-dialects.md) and the [Strict specification](docs/strict-dialect.md)
* [Compiled expressions](docs/guide-compiled.md)
* [Serialization](docs/guide-serialization.md)
* [Testing your rules](docs/guide-testing.md)

Runnable examples (`cargo run --example <name>`):

| Example | Shows |
|---|---|
| [`basic`](examples/basic.rs) | evaluate, variables, errors, lint, compile |
| [`rules_engine`](examples/rules_engine.rs) | prepared rules over a batch, in parallel |
| [`untrusted_rules`](examples/untrusted_rules.rs) | Strict, limits, policy, validation, deadline |
| [`custom_objects`](examples/custom_objects.rs) | objects, functions, providers, constants |
| [`form_builder`](examples/form_builder.rs) | analysis, validation, visitor, rewriting |
| [`dialects`](examples/dialects.rs) | the same expressions in `Php`, `Js` and `Strict` |
| [`caching`](examples/caching.rs) | a custom, shared `ExpressionCache` |
| [`compiled`](examples/compiled.rs) | `compile()` and `CompiledExpressionLanguage` |
| [`serialization`](examples/serialization.rs) | stored parsed trees (`--features serde`) |
| [`testing_rules`](examples/testing_rules.rs) | testing rules like code |
| [`prepared_bench`](examples/prepared_bench.rs) | timing the ways to evaluate (`--release`) |

Project: [`API docs`](https://docs.rs/expression-language) · [`MIGRATION.md`](MIGRATION.md) ·
[`STABILITY.md`](STABILITY.md) · [`CHANGELOG.md`](CHANGELOG.md) · [`SECURITY.md`](SECURITY.md) ·
[`CONTRIBUTING.md`](CONTRIBUTING.md) · [`ROADMAP.md`](ROADMAP.md) · [`AUDIT.md`](AUDIT.md) ·
[`TS_DIVERGENCES.md`](TS_DIVERGENCES.md)

## License

MIT (see `LICENSE`). Original work © Fabien Potencier / Symfony. The providers and part of the test-suite are based on
[typescript-expression-language](https://github.com/andreasnicolaou/typescript-expression-language)
(MIT, © Andreas Nicolaou).
