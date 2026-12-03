# Choosing a dialect

Runnable version: [`examples/dialects.rs`](../examples/dialects.rs).

| Your situation | Dialect |
|---|---|
| Rules already written for Symfony ExpressionLanguage, or shared with a PHP service | `Php` (default) |
| Rules written for `typescript-expression-language`, or shared with a JavaScript front-end | `Js` |
| New business rules, where a wrong answer is worse than an error | `Strict` |

| | `Php` | `Js` | `Strict` |
|---|---|---|---|
| Reference | Symfony on PHP 8 | the TypeScript port | [this crate's specification](strict-dialect.md) |
| `'5' + 3` | `8` | `"53"` | `TypeError` |
| `0 == false` | `true` | `true` | `false` |
| `1 === 1.0` | `false` | `true` | `true` |
| `'0' ? 'yes' : 'no'` | `'no'` | `'yes'` | `TypeError` |
| `[] ? 'yes' : 'no'` | `'no'` | `'yes'` | `TypeError` |
| `6 / 2` | `int` | number, integral | `float` |
| integer overflow | becomes `float` | becomes `float` | `ArithmeticError` |
| missing array key | `null` | `null` | error |
| `data.name` on a hash | error | the value | error |
| `'abc' matches '/b/'` | `1` | `true` | `true` |
| `compile()` | PHP source | JavaScript-like source | not supported |
| extra built-ins | | `now`, `isset` | `len str int float intdiv floor ceil round` |

```rust
use expression_language::{Dialect, ExpressionLanguage, Value, Values};

let none = Values::new();
let run = |dialect| ExpressionLanguage::with_dialect(dialect).evaluate("'5' + 3", &none);

assert_eq!(run(Dialect::Php)?, Value::Int(8));
assert_eq!(run(Dialect::Js)?, Value::from("53"));
assert!(run(Dialect::Strict).is_err());
# Ok::<(), expression_language::Error>(())
```

Notes:

* The dialect belongs to the instance and is part of the cache namespace. Store it next to each saved rule:
  changing the dialect of existing rules can change their answers.
* `Value::hash` normalises numeric-string keys the PHP way (`"12"` becomes the integer `12`). `Strict` does not,
  so there `data['12']` misses such a key: build string keys with `Key::Str` if you need them.
* `Dialect` is `#[non_exhaustive]`: add a wildcard arm when you match on it.
* The [function providers](guide-functions.md#bundled-providers) keep PHP behaviour in every dialect. In
  `Strict`, register them only if you accept their coercions.
* `Strict` reuses the PHP syntax, with some constructs rejected (`?:` is a syntax error). The details are in
  [`strict-dialect.md`](strict-dialect.md).
* `Js` follows the TypeScript package, not the JavaScript language: it is not a JavaScript runtime.
