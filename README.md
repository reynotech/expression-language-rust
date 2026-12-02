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
| `prepare()` / `PreparedExpression`: parse once, evaluate many times, `evaluate_many`, `evaluate_many_parallel` | ✅ |
| Parsed-expression cache (`ExpressionCache`, 1024-entry LRU `ArrayCache`; keys namespaced by dialect and function registry) | ✅ |
| Execution limits, deterministic budget, cancellation and access policy (`ExecutionLimits`, `AccessPolicy`, `ExpressionLanguage::builder()`) | ✅ |
| `CompiledExpressionLanguage` (`precompile`, `dump_compiled` → PHP file identical to Symfony's) | ✅ (see notes) |
| `SerializedParsedExpression` / `ParsedExpression::serialize` | ✅ behind the `serde` feature |
| Optional providers: `MathProvider`, `StringProvider`, `ArrayProvider`, `DateProvider` | ✅ |
| `Dialect::Js`: JavaScript semantics and JavaScript `compile()` output | ✅ |
| `Dialect::Strict`: no implicit conversions, checked integer arithmetic, explicit absence, no `compile()` (see "Strict dialect") | ✅ |
| Static analysis (`analyze`: variables, property paths, calls, definite vs potential dependencies, source spans), `Visitor`, `Node::map` | ✅ |
| Schema-aware validation (`validate(expr, &Schema)`: typos, arity, argument and operator types, `null` accesses, structured diagnostics with spans), function metadata | ✅ |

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

### Strict dialect

`Dialect::Strict` is for business rules: expressions stored in a database and evaluated against records, where a
wrong answer is worse than an error. It speaks the PHP syntax (same lexer, parser and precedence) but converts
nothing implicitly: a wrong kind is an error, never a silent result.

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

### Prepared expressions

`ExpressionLanguage::evaluate` rebuilds the variable names and the cache key and looks the parsed expression up on
every call. To run one expression against many records, prepare it once (about 14x faster on `a * b + c > 10`:
roughly 110 ns instead of 1.6 us per evaluation, close to calling `Node::evaluate` directly):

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
(where `evaluate` would fail at parse time). Custom functions and objects must be thread-safe for
`evaluate_many_parallel`. `CompiledExpressionLanguage::prepare` wraps the stored nodes of a pre-registered
expression. `cargo run --release --example prepared_bench` reproduces the numbers on your machine.

### Static analysis

`ExpressionLanguage::analyze` reports what an expression depends on **without evaluating it**: handy for computed
fields, dynamic forms, permission engines, dependency graphs, autocompletion and visual editors. It accepts any
variable and function, in the dialect of the instance:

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

An `Analysis` lists the variables (first-use order, and whether `??` guards every use), static property and index
paths (`items[0].price`, `rows[].id`), functions, methods (with their receiver), operators, literals, the accesses
that cannot be resolved statically (`items[i]`, `f(x).name`, as `dynamic_dependencies`), the depth and node count
of the tree and a documented complexity estimate. Dependencies are *definite* or *potential* following the
short-circuit rules of `and`/`or`, `?:`, `??` and `?.`. With the `serde` feature the result is serializable
(JSON shape in the `analysis` module docs), and `Display`/`report()` give a human summary.

To write your own analyses, `Node::accept` drives a `Visitor` (pre/post-order hooks per kind of node, with skip
and stop), `Node::walk` does the same with a closure, and `Node::map`/`Node::transform` build rewritten trees:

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

Nodes carry no positions; `Parser::parse_with_spans` (on a stream from `Lexer::tokenize_with_spans`) returns a
side table, `SpanMap`, indexed by the pre-order position of each node, and `Analysis::of_with_spans` uses it.

### Schema validation

`lint` only tells whether an expression is syntactically valid. `ExpressionLanguage::validate` checks it against a
`Schema` (the variables, object properties and functions you intend to offer) **without evaluating anything**, and
returns structured `Diagnostic`s: a severity, a stable code, a message, the span in the source (byte and UTF-16
offsets), the expected and actual `Type` and, for typos, a "did you mean" suggestion. Syntax errors are still `Err`.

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

PHP and JavaScript are not statically typed, and validation does not pretend they are. A schema is an opt-in
declaration; it uses the dialect of the instance to sort what it finds into three groups, and says nothing when it
cannot tell (`Type::Any` and `Type::Unknown` are valid everywhere, and an open schema accepts what it does not mention):

* **provable failures are errors**: an unknown function, a wrong argument count, `[1] + 1` or `'abc' * 2` in PHP,
  `x / 0`, a property read on a number or on a value that is always `null`;
* **sometimes-wrong is a warning**: a possibly-`null` access (`user.active` when `user` is optional), a union where one
  alternative fails. Short-circuits are followed: `user && user.active`, `user ? user.name : ''`,
  `user != null && ...`, `user?.name` and `user.name ?? ''` are fine;
* **implicit coercions are warnings or hints, never errors**: `'5' + 3` is `8` in PHP and `"53"` in JavaScript, and
  nothing throws on `+` in the JS dialect. An error inside a part that may not run (the right side of `&&`, a branch of
  `?:`) is reported as a warning.

| Code | Meaning |
|---|---|
| `EL001` | unknown variable (closed schema) |
| `EL002` | unknown property (object that denies extra properties, or any object of a closed schema) |
| `EL003` | unknown function |
| `EL004` | wrong number of arguments |
| `EL005` | argument type mismatch |
| `EL006` | operator applied to unsuitable or implicitly coerced types, division by a literal zero |
| `EL007` | deprecated function |
| `EL008` | comparison that is always true or false by type (`status == 'bogus'` for `'open' \| 'closed'`) |
| `EL009` | access on a value that may be, or always is, `null` |
| `EL010` | property, index or method access that the type does not support |

Schemas are built with dotted paths (`order.total`), `[]` for array elements (`items[].price`), nested `Object`s,
enumerations, unions, `optional` and string-keyed maps; `closed()` rejects what is not declared. Functions are checked
against the `FunctionSignature` attached to the registered `ExpressionFunction` (`describe`, `param`, `returns`,
`example`, and the `deterministic`, `pure` and `side_effects` flags, which are metadata only and do not change evaluation)
or declared with `Schema::function`; the built-ins (`min`, `max`, `count`, `constant`, `enum`, and `now`/`isset` in JS) and
the four providers carry theirs. `validate` also takes a `ParsedExpression` or a `PreparedExpression`
(`validate_parsed`). With the `serde` feature `Diagnostic`, `Schema`, `Type` and `FunctionSignature` are serializable;
the JSON shape is documented in the `diagnostics` and `schema` modules.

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
- Unknown properties, variables or array keys evaluate to `null` (PHP emits a warning); in the Strict dialect they are errors.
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
