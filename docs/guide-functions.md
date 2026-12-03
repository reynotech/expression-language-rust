# Custom functions, providers and constants

Runnable version: [`examples/custom_objects.rs`](../examples/custom_objects.rs).

## A custom function

A function has two halves: a **compiler**, which writes the call for `compile()` (PHP source, or JavaScript in
`Dialect::Js`), and an **evaluator**, which computes it. The evaluator receives all the variables and the
arguments.

```rust
use expression_language::{Error, ExpressionLanguage, Value, Values};

let mut el = ExpressionLanguage::new();
el.register(
    "clamp",
    |args| format!("clamp({})", args.join(", ")),
    |_variables, args| match args {
        [Value::Int(v), Value::Int(lo), Value::Int(hi)] if lo <= hi => {
            Ok(Value::Int((*v).clamp(*lo, *hi)))
        }
        _ => Err(Error::Type("clamp() expects (int, int, int) with min <= max".into())),
    },
)?;

assert_eq!(el.evaluate("clamp(120, 0, 100)", &Values::new())?, Value::Int(100));
assert!(el.evaluate("clamp(1)", &Values::new()).is_err());
# Ok::<(), Error>(())
```

Rules to keep in mind:

* **Check the arguments.** The engine does not check their number or kind: indexing `args[0]` panics when an
  expression calls the function without arguments.
* **Register before the first `evaluate`, `parse`, `compile` or `lint`.** Afterwards registration fails with
  `Error::Logic`.
* Registering a name that exists (a built-in, for instance) replaces it.
* Functions are **not sandboxed**: bound their cost yourself (see [untrusted rules](guide-untrusted-rules.md)).
* They must be `Send + Sync + 'static`, so share state through `Arc`, atomics or locks.

`ExpressionFunction::simple(name, |args| ...)` is the shorthand for a function that compiles to `\name(args)`
(Symfony's `fromPhp()`); `simple_js` compiles to `name(args)`. `new_fallible` takes a compiler that may fail.
`deprecate(message)` reports a notice when an expression using the function is parsed (replace the stderr default
with `set_deprecation_handler`).

## Providers

A provider is a group of functions registered together.

```rust
use expression_language::{
    Error, ExpressionFunction, ExpressionFunctionProvider, ExpressionLanguage, Value, Values,
};

struct Geometry;

impl ExpressionFunctionProvider for Geometry {
    fn functions(&self) -> Vec<ExpressionFunction> {
        vec![ExpressionFunction::simple("square", |args| match args {
            [n] => expression_language::ops::mul(n, n),
            _ => Err(Error::Type("square() expects one argument".into())),
        })]
    }
}

let mut el = ExpressionLanguage::new();
el.register_provider(&Geometry)?;
assert_eq!(el.evaluate("square(7)", &Values::new())?, Value::Int(49));
# Ok::<(), Error>(())
```

`expression_language::ops` exposes the PHP operators (`add`, `mul`, `loose_eq`, `to_php_string`...) so your
functions can coerce the way the PHP dialect does.

### Bundled providers

Nothing here is registered by default.

| Provider | Functions |
|---|---|
| `MathProvider` | `abs ceil floor round sqrt pow` |
| `StringProvider` | `strtolower strtoupper strlen trim ltrim rtrim ucfirst lcfirst ucwords strrev explode str_replace substr` |
| `ArrayProvider` | `count implode array_keys array_values array_merge array_reverse array_unique array_sum in_array array_intersect array_slice` |
| `DateProvider` | `checkdate date date_parse gmdate gmmktime mktime strtotime time` |

They follow PHP 8 behaviour (coercions and error messages) in every dialect, and compile to `name(args)`.
`DateProvider` has no time-zone database (see the README's known differences).

```rust
use expression_language::providers::{ArrayProvider, StringProvider};
use expression_language::{ExpressionLanguage, Value, Values};

let el = ExpressionLanguage::with_providers(&[&StringProvider, &ArrayProvider])?;
assert_eq!(
    el.evaluate("strtoupper(implode('-', ['a', 'b']))", &Values::new())?,
    Value::from("A-B")
);
# Ok::<(), expression_language::Error>(())
```

## Constants

`constant('NAME')` and `enum('NAME')` read from a `Constants` registry, not from your Rust program.
`Constants::new()` starts with the PHP core constants (`PHP_INT_MAX`, `M_PI`...), `Constants::empty()` with
nothing. The unrestricted built-in `constant()`/`enum()` are deprecated: register a
`ConstantFunctionProvider` with an allow-list instead.

```rust
use expression_language::{
    ConstClass, ConstantFunctionProvider, Constants, ExpressionLanguage, Value, Values,
};

let constants = Constants::empty();
constants.register("APP_NAME", "shop");
constants.register_class(ConstClass::new("Roles").constant("ADMIN", "admin").constant("ROOT", "root"));

let mut el = ExpressionLanguage::with_constants(constants.clone());
el.register_provider(&ConstantFunctionProvider::new(&["Roles::*"], constants)?)?;

assert_eq!(el.evaluate("constant('Roles::ADMIN')", &Values::new())?, Value::from("admin"));
assert!(el.evaluate("constant('APP_NAME')", &Values::new()).is_err()); // not listed
# Ok::<(), expression_language::Error>(())
```

In an allow-list entry, `*` matches one segment (anything but `.` and `:`). Use
`Constants::register_enum_case` for enum cases.

## Describing a function

Metadata does not change evaluation; it lets [validation](guide-validation.md) check calls and gives editors
something to show.

```rust
use expression_language::function::Parameter;
use expression_language::schema::Type;
use expression_language::{Error, ExpressionFunction, Value};

let function = ExpressionFunction::simple("greet", |args| match args {
    [Value::String(name)] => Ok(Value::from(format!("hi {name}"))),
    _ => Err(Error::Type("greet() expects a string".into())),
})
.describe("Greets someone.")
.param(Parameter::new("name", Type::String))
.returns(Type::String)
.example("greet(user.name)");

assert_eq!(function.signature().unwrap().parameters().len(), 1);
```
