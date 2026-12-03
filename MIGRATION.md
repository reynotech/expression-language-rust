# Migrating

* [From Symfony ExpressionLanguage (PHP)](#from-symfony-expressionlanguage-php)
* [From typescript-expression-language](#from-typescript-expression-language)
* [Upgrading between versions of this crate](#upgrading-between-versions-of-this-crate)

This is an expression language, not a PHP or JavaScript runtime. Functions, constants and objects that your
expressions reached for free in the host language must be provided in Rust. Before switching, run your stored
expressions with representative data through both implementations and compare
(see [testing your rules](docs/guide-testing.md)). Known differences are listed in the
[README](README.md#compatibility).

## From Symfony ExpressionLanguage (PHP)

Use the default dialect, `Dialect::Php`.

### API

| Symfony | This crate |
|---|---|
| `new ExpressionLanguage()` | `ExpressionLanguage::new()` |
| `new ExpressionLanguage($cache)` | `ExpressionLanguage::with_cache(cache)` (an [`ExpressionCache`](docs/guide-caching.md), not PSR-6) |
| `new ExpressionLanguage(null, $providers)` | `ExpressionLanguage::with_providers(&[&provider])` or `ExpressionLanguage::builder()` |
| `->evaluate($expression, $values)` | `.evaluate(expression, &values)` returns `Result<Value>` |
| `->compile($expression, $names)` | `.compile(expression, &names)` returns `Result<String>` (PHP source, not executed) |
| `->parse($expression, $names, $flags)` | `.parse(expression, &names, flags)` returns `Result<ParsedExpression>` |
| `->lint($expression, $names, $flags)` | `.lint(expression, &names, flags)` returns `Result<()>` |
| `->register($name, $compiler, $evaluator)` | `.register(name, compiler, evaluator)?` |
| `->addFunction($function)` | `.add_function(function)?` |
| `->registerProvider($provider)` | `.register_provider(&provider)?` |
| `ExpressionFunction` | `ExpressionFunction::new(name, compiler, evaluator)` |
| `ExpressionFunction::fromPhp('strtoupper')` | `ExpressionFunction::simple("strtoupper", closure)`: you write the Rust body (or use `StringProvider`) |
| `ExpressionFunctionProviderInterface::getFunctions()` | `ExpressionFunctionProvider::functions()` |
| `Expression` | `Expression` (any `ExpressionSource`: `&str`, `String`, `Expression`, `ParsedExpression`) |
| `ParsedExpression::getNodes()` | `ParsedExpression::nodes()` |
| `SerializedParsedExpression` | `SerializedParsedExpression` ([`serde` feature](docs/guide-serialization.md); not `serialize()` format) |
| `Node::dump()` | `Node::dump()` |
| `Parser::IGNORE_UNKNOWN_VARIABLES` / `IGNORE_UNKNOWN_FUNCTIONS` | `IGNORE_UNKNOWN_VARIABLES` / `IGNORE_UNKNOWN_FUNCTIONS` |
| `lint($expression, null)` | `lint(expression, &[], IGNORE_UNKNOWN_VARIABLES)` |
| `ConstantFunctionProvider` | `ConstantFunctionProvider::new(&allowed, constants)` with a [`Constants`](docs/guide-functions.md#constants) registry |
| `CompiledExpressionLanguage`, `dumpCompiled()` | `CompiledExpressionLanguage`, `precompile` + `with_compiled`, `dump_compiled` ([guide](docs/guide-compiled.md)) |
| `SyntaxError`, `TypeError`, `RuntimeException`, ... | variants of `Error` (`Error::Syntax`, `Error::Type`, `Error::Runtime`, ...); `Error::kind()` gives the class name |

### Names

Symfony's `$names` maps a compiled name to an expression name when they differ (`['this' => 'container']`). Here
each entry is a `Name`:

```rust
use expression_language::{ExpressionLanguage, Name};

let el = ExpressionLanguage::new();
// PHP: $el->compile('container.ready and debug', ['this' => 'container', 'debug'])
let names = [Name::aliased("this", "container"), Name::new("debug")];
assert_eq!(el.compile("container.ready and debug", &names)?, "($this->ready && $debug)");
# Ok::<(), expression_language::Error>(())
```

`evaluate` takes the names from the keys of `values`, as Symfony does.

### Values, arrays and objects

| PHP | Rust |
|---|---|
| `null`, `bool`, `int`, `float`, `string` | `Value::Null`, `Bool`, `Int` (`i64`), `Float`, `String` |
| list `[1, 2]` | `Value::from(vec![1, 2])` or `Value::list(...)` |
| associative array `['a' => 1]` | `Value::hash([("a", 1)])` (ordered; numeric-string keys become integers, as in PHP) |
| object with public properties or methods | a type implementing `Object`, or `DynObject` ([guide](docs/guide-objects.md)) |
| `ArrayAccess` | `Object::is_array_access` + `offset_get` |
| `__toString()` | `Object::to_php_string` |
| global and class constants, enums | entries of a `Constants` registry |

As in PHP, `a.b` needs an object: for a hash use `a['b']`.

```rust
use expression_language::{DynObject, ExpressionLanguage, Value, Values};

let values = Values::from_iter([
    ("config".to_owned(), Value::hash([("debug", true)])),
    ("user".to_owned(), DynObject::new("User").property("name", "Ada").into_value()),
]);
let el = ExpressionLanguage::new();
assert_eq!(el.evaluate("config['debug'] ? user.name : ''", &values)?, Value::from("Ada"));
assert!(el.evaluate("config.debug", &values).is_err());
# Ok::<(), expression_language::Error>(())
```

### Registering a function

```rust
use expression_language::{Error, ExpressionLanguage, Value, Values};

// PHP:
// $el->register('lowercase',
//     fn ($str) => sprintf('(is_string(%1$s) ? strtolower(%1$s) : %1$s)', $str),
//     fn ($arguments, $str) => is_string($str) ? strtolower($str) : $str);
let mut el = ExpressionLanguage::new();
el.register(
    "lowercase",
    |args| format!("(is_string({0}) ? strtolower({0}) : {0})", args.join(", ")),
    |_arguments, args| match args {
        [Value::String(s)] => Ok(Value::from(s.to_ascii_lowercase())),
        [other] => Ok(other.clone()),
        _ => Err(Error::Type("lowercase() expects one argument".into())),
    },
)?;
assert_eq!(el.evaluate("lowercase('ABC')", &Values::new())?, Value::from("abc"));
# Ok::<(), Error>(())
```

PHP spreads the arguments and checks their number; here the evaluator receives a slice and must check it.
Evaluators and compilers must be `Send + Sync + 'static`.

### Behaviour to watch

* A missing array key or object property is `null` without a warning.
* `matches` uses Rust's `regex` crate: PCRE lookaround and backreferences are rejected.
* Strings are UTF-8. `a..b` is capped at 1,000,000 elements by default.
* Registration must happen before the first parse or evaluation.
* Deprecation notices go to a handler (stderr by default), not to `trigger_deprecation()`.

## From typescript-expression-language

Use `Dialect::Js`:

```rust
use expression_language::{Dialect, ExpressionLanguage, Value, Values};

let el = ExpressionLanguage::with_dialect(Dialect::Js);
assert_eq!(el.evaluate("'5' + 3", &Values::new())?, Value::from("53"));
# Ok::<(), expression_language::Error>(())
```

### API

| TypeScript package | This crate |
|---|---|
| `new ExpressionLanguage()` | `ExpressionLanguage::with_dialect(Dialect::Js)` |
| `new ExpressionLanguage(cache, providers)` | `ExpressionLanguage::builder().dialect(Dialect::Js).cache(c).provider(&p).build()?` |
| `evaluate(expression, values)` | `evaluate(expression, &values)` |
| `compile(expression, names)` | `compile(expression, &names)` |
| `parse(expression, names, flags)` | `parse(expression, &names, flags)` |
| `lint(expression, names, flags)` | `lint(expression, &names, flags)` |
| `register` / `addFunction` / `registerProvider` | `register` / `add_function` / `register_provider` |
| `ExpressionFunctionProvider.getFunctions()` | `ExpressionFunctionProvider::functions()` |
| `ExpressionFunction.fromJs(name, fn, alias)` | `ExpressionFunction::simple_js(name, closure)`: no lookup of JS globals, you write the body |
| `Parser.IGNORE_UNKNOWN_VARIABLES` | `IGNORE_UNKNOWN_VARIABLES` |
| `MathProvider`, `StringProvider`, `ArrayProvider`, `DateProvider` | same names in `expression_language::providers` |
| `ConstantFunctionProvider(allowedNames)` | `ConstantFunctionProvider::new(&allowed, constants)` |
| `ArrayCache` / `ExpressionCache` | `ArrayCache` / the `ExpressionCache` trait |

### Differences to plan for

* No `undefined`: only `Value::Null`.
* Plain JS objects become `Value::hash` (properties readable with `.` in this dialect) or an `Object`
  implementation when they have methods.
* JS globals are not reachable. `constant('Math.PI')` works only after you register `Math` yourself:

```rust
use expression_language::{ConstantFunctionProvider, Constants, Dialect, ExpressionLanguage, Value, Values};

let constants = Constants::empty();
constants.register("Math", Value::hash([("PI", std::f64::consts::PI)]));
let el = ExpressionLanguage::builder()
    .dialect(Dialect::Js)
    .constants(constants.clone())
    .provider(&ConstantFunctionProvider::new(&["Math.PI"], constants)?)
    .build()?;
assert_eq!(
    el.evaluate("constant('Math.PI')", &Values::new())?,
    Value::Float(std::f64::consts::PI)
);
# Ok::<(), expression_language::Error>(())
```

* The providers follow PHP 8 behaviour (the package's are built on Locutus): compare edge cases.
* `==` between two arrays is always `false`; `-0` is not preserved.
* Errors are `Error` values, not thrown exceptions.
* The cache and serialized formats are not interchangeable with the package's.
* The tests that cannot be reproduced in Rust are listed in [`TS_DIVERGENCES.md`](TS_DIVERGENCES.md).

## Upgrading between versions of this crate

Breaking changes are listed in [`CHANGELOG.md`](CHANGELOG.md); the policy is in [`STABILITY.md`](STABILITY.md).

### 0.1.0 to 0.2.0 (unreleased)

Evaluation without limits or a policy, and the existing constructors, keep behaving as in 0.1.0 for the `Php` and
`Js` dialects, apart from the fixes listed in the changelog. Check the following.

**1. `Error` is `#[non_exhaustive]`** and has three new variants: `Limit`, `Cancelled`, `AccessDenied`. Add a
wildcard arm:

```rust
use expression_language::Error;

fn describe(error: &Error) -> &'static str {
    match error {
        Error::Syntax(_) => "fix the expression",
        Error::Limit(_) | Error::Cancelled | Error::AccessDenied { .. } => "refused by the host",
        _ => "evaluation failed",
    }
}
# assert_eq!(describe(&Error::Cancelled), "refused by the host");
```

**2. `Dialect` is `#[non_exhaustive]`** and gained `Strict`. A `match` on it needs a wildcard arm (`_ => ...`).

**3. `ArrayCache<K, V>` requires `K: Clone`** (it is now an O(1) LRU). Add the bound to generic code that names
`ArrayCache`.

**4. Cache keys changed.** They start with `cache_namespace()` (crate version, dialect, registered functions,
parse-time limits and policy function rules) and are **no longer percent-encoded**.

* A persistent or shared cache starts cold after the upgrade; old entries are never read and can be flushed.
* An adapter that needs a restricted alphabet (PSR-6 style) must encode keys itself (`cache::rawurlencode` is
  public).
* Treat keys as [opaque](docs/guide-caching.md#why-keys-are-opaque). Reading `cache_namespace()` freezes function
  registration, like the first parse.

**5. Function compilers that panic.** `CompiledExpressionLanguage` no longer swaps the process panic hook to
detect them. A compiler that can fail must be declared with `ExpressionFunction::new_fallible` and return `Err`.

**6. WebAssembly.** On `wasm32-unknown-unknown`, time functions return an error until you install a clock with
`clock::set_time_source` (before, they panicked).

**7. Minimum supported Rust version** is now declared: 1.85.

**New, opt-in:**

| Need | API | Guide |
|---|---|---|
| Bound untrusted expressions | `ExpressionLanguage::builder()`, `ExecutionLimits`, `AccessPolicy`, `CancellationToken` | [untrusted rules](docs/guide-untrusted-rules.md) |
| Evaluate one expression often | `prepare`, `evaluate_many`, `evaluate_many_parallel` | [prepared](docs/guide-prepared.md) |
| Business rules without coercion | `Dialect::Strict` | [dialects](docs/guide-dialects.md) |
| Dependencies of an expression | `analyze`, `visitor`, spans | [analysis](docs/guide-analysis.md) |
| Check against a schema | `validate`, `Schema`, `Diagnostic`, function signatures | [validation](docs/guide-validation.md) |
| Fallible compilers | `ExpressionFunction::new_fallible`, `try_compile` | [functions](docs/guide-functions.md) |
