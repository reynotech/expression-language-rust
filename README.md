# expression-language

A Rust port of the [Symfony ExpressionLanguage](https://symfony.com/doc/current/components/expression_language.html)
component (`symfony/expression-language` 8.2-dev): the same lexer, the same precedence-climbing parser, the same
node tree, the same error messages and PHP 8 value semantics (`==`, `<=>`, numeric strings, integer overflow to
float, `TypeError`s…). An opt-in JavaScript dialect follows the
[typescript-expression-language](https://github.com/andreasnicolaou/typescript-expression-language) port instead.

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

| Area | Status |
|---|---|
| Literals, arrays `[1, 2]`, hashes `{a: 1}`, `/* comments */`, numbers like `1_000` and `1e3` | ✅ |
| Operators: `+ - * / % ** ~ .. & \| ^ << >> == === != !== < > <= >= and or xor not in "not in" contains "starts with" "ends with" matches ?: ?? ?.` | ✅ |
| Property, method and `[]` access on your own types (`Object` trait, `DynObject` helper) | ✅ |
| `evaluate`, `parse`, `lint`, `compile` (PHP source identical to Symfony's) | ✅ |
| Custom functions (`ExpressionFunction`, `ExpressionFunctionProvider`); built-ins `min`, `max`, `count` | ✅ |
| `constant()` / `enum()` and `ConstantFunctionProvider` (with a `Constants` registry) | ✅ |
| Function deprecations (`ExpressionFunction::deprecate`, configurable handler) | ✅ |
| Parsed-expression cache (`ExpressionCache`, 1024-entry LRU `ArrayCache`; keys namespaced by dialect and function registry) | ✅ |
| Execution limits, deterministic budget, cancellation and access policy (`ExecutionLimits`, `AccessPolicy`, `ExpressionLanguage::builder()`) | ✅ |
| `CompiledExpressionLanguage` (`precompile`, `dump_compiled` → PHP file identical to Symfony's) | ✅ (see notes) |
| `SerializedParsedExpression` / `ParsedExpression::serialize` | ✅ behind the `serde` feature |
| Optional providers: `MathProvider`, `StringProvider`, `ArrayProvider`, `DateProvider` | ✅ |
| `Dialect::Js`: JavaScript semantics and JavaScript `compile()` output | ✅ |

## Usage

### Variables, objects and functions

```rust
use expression_language::*;

let mut el = ExpressionLanguage::new();

// custom function: the first closure compiles (to PHP), the second evaluates
el.register(
    "double",
    |args| format!("(2 * {})", args[0]),
    |_values, args| expression_language::ops::mul(&args[0], &Value::Int(2)),
)?;

let user = DynObject::new("User")
    .property("name", "Ada")
    .method("greet", |a| Ok(Value::String(format!("hi {}", a[0].as_str().unwrap_or("")))))
    .into_value();

let mut vars = Values::new();
vars.insert("user".into(), user);

el.evaluate("user.greet(user.name) ~ '!'", &vars)?;   // "hi Ada!"
el.evaluate("double(21)", &Values::new())?;           // 42
el.evaluate("user?.missing ?? 'n/a'", &vars)?;        // "n/a"
# Ok::<(), Error>(())
```

Implement `Object` for your own types (`get_property`, `call_method`, `is_array_access` / `offset_get`, …).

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

Errors are `Error::{Syntax, Runtime, DivisionByZero, Type, Value, Arithmetic, Logic, …}` with the same messages as
Symfony (``Variable "a" is not valid around position 1 for expression `a + 1`. Did you mean "b"?``).

### JavaScript dialect

By default the crate speaks Symfony's PHP dialect. `Dialect::Js` follows the TypeScript port instead
(JavaScript operators and truthiness, `~` stringifying with JS rules, `matches` returning a boolean,
`compile()` emitting JavaScript, UTF-16 token cursors, the extra `isset()` and `now()` built-ins):

```rust
use expression_language::*;

let el = ExpressionLanguage::with_dialect(Dialect::Js);
assert_eq!(el.evaluate("'5' + 3", &Values::new())?, Value::String("53".into()));
assert_eq!(el.evaluate("true ~ '!'", &Values::new())?, Value::String("true!".into()));
assert_eq!(el.compile("a + 1", &["a".into()])?, "(a + 1)");
# Ok::<(), Error>(())
```

The JS operators are verified against Node.js (`tools/js-oracle`), the PHP ones against PHP
(`tools/php-oracle`).

### Untrusted expressions: limits, policy, cancellation

The default configuration is Symfony-compatible and permissive. For rules written by users, opt in to bounds and
an allow-list (see [`SECURITY.md`](SECURITY.md) for what the engine does and does not protect):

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

### Cargo features

- `serde` (off by default): JSON serialization of `Node` / `ParsedExpression`, and `SerializedParsedExpression`.

## How fidelity is checked

- **Symfony's PHP tests**, ported: lexer, parser, nodes, `ExpressionLanguage`, `ConstantFunctionProvider`,
  `CompiledExpressionLanguage` → `tests/{lexer,parser,nodes,expression_language,constants,compiled,…}.rs`.
- **The TypeScript tests, verbatim** (`tests/ts_*.rs`): every `describe`/`test` of the
  [typescript-expression-language](https://github.com/andreasnicolaou/typescript-expression-language) package with
  the same inputs and expectations, run in `Dialect::Js`. Expectations are never edited; the few tests with no Rust
  equivalent (prototype pollution, `new Function`, …) are `#[ignore]`d with a reason (see `TS_DIVERGENCES.md`).
- **JS differential tests** (`tests/differential_js.rs`): ~13,000 operator applications over 26 JS values compared with
  Node.js.
- **Differential tests** (`tests/differential.rs`): ~22,000 expressions (every binary operator × 26 PHP values,
  unary operators, ternaries, functions, ~670 syntax cases) run against **the real Symfony component on PHP 8.5**;
  results, error class and message, compiled code and dumps must match. The providers were compared with PHP over
  ~85,000 generated calls. Regenerate the fixtures with `tools/php-oracle/regen.sh <symfony checkout>` (the fixtures
  and the tool live in the repository, not in the published crate).

## Known differences from Symfony/PHP

- `compile()` generates **PHP** (or JS in the JS dialect); Rust cannot execute it. It is useful for debugging,
  caching or handing expressions to another runtime.
- `matches` uses the `regex` crate: delimiters and the flags `imsxUuA` work, but there is no lookaround or
  backreferences.
- Ranges (`a..b`) are capped at 1,000,000 elements (PHP: 2³⁰).
- Strings are UTF-8; PHP byte strings that are not valid UTF-8 are converted lossily (`strrev` / `substr` cutting a
  multibyte character return U+FFFD).
- Unknown properties, variables or array keys evaluate to `null` (PHP emits a warning).
- `CompiledExpressionLanguage`: precompiled data lives in memory (`CompiledExpressions`) instead of a `require`d
  file; `dump_compiled()` does generate the same PHP file as Symfony.
- `DateProvider` has no time-zone database: only `UTC`, offsets and abbreviations work; `strtotime` returns
  `false` for names such as `Europe/Paris`.
- Minimum supported Rust version: 1.85. The crate forbids `unsafe` and builds for `wasm32-unknown-unknown` (install a clock with `clock::set_time_source`, since that target has none).
- In debug builds the 2 MiB stack of test threads can overflow near the 256-level nesting limit; release builds are fine.

## More documentation

[`AUDIT.md`](AUDIT.md) (technical audit) · [`ROADMAP.md`](ROADMAP.md) · [`SECURITY.md`](SECURITY.md) · [`CHANGELOG.md`](CHANGELOG.md) · [`CONTRIBUTING.md`](CONTRIBUTING.md) · [`TS_DIVERGENCES.md`](TS_DIVERGENCES.md)

## License

MIT (see `LICENSE`). Original work © Fabien Potencier / Symfony. The providers and part of the test-suite are based on
[typescript-expression-language](https://github.com/andreasnicolaou/typescript-expression-language)
(MIT, © Andreas Nicolaou).
