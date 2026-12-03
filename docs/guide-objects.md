# Custom objects

Runnable version: [`examples/custom_objects.rs`](../examples/custom_objects.rs).

Plain data does not need objects: `Value` has `Null`, `Bool`, `Int`, `Float`, `String`, `Array` (an ordered map,
like a PHP array) and `From` conversions from Rust scalars, `Vec`, `HashMap`, `IndexMap` and `Option`. Use an
object when you want properties and methods (`user.name`, `user.can('edit')`) or to control what is reachable.

## Implementing `Object`

Every method of the trait has a default, so implement only what you expose.

```rust
use expression_language::{Error, ExpressionLanguage, Object, Result, Value, Values};

#[derive(Debug)]
struct Matrix {
    rows: Vec<Vec<i64>>,
}

impl Object for Matrix {
    // used in error messages
    fn class_name(&self) -> String {
        "Matrix".into()
    }

    // `m.size`; `None` means "no such property"
    fn get_property(&self, name: &str) -> Option<Value> {
        (name == "size").then(|| Value::from(self.rows.len()))
    }

    // `m.cell(0, 1)`; `None` means "no such method"
    fn call_method(&self, name: &str, args: &[Value]) -> Option<Result<Value>> {
        (name == "cell").then(|| match args {
            [Value::Int(r), Value::Int(c)] => Ok(self
                .rows
                .get(*r as usize)
                .and_then(|row| row.get(*c as usize))
                .map_or(Value::Null, |v| Value::Int(*v))),
            _ => Err(Error::Type("cell() expects two ints".into())),
        })
    }

    // `m[0]`, like PHP's ArrayAccess
    fn is_array_access(&self) -> bool {
        true
    }

    fn offset_get(&self, key: &Value) -> Result<Value> {
        Ok(key
            .as_int()
            .and_then(|i| self.rows.get(i as usize))
            .map_or(Value::Null, |row| Value::from(row.clone())))
    }

    // `__toString`, used by `~`
    fn to_php_string(&self) -> Option<String> {
        Some(format!("Matrix({})", self.rows.len()))
    }
}

let m = Value::object(Matrix { rows: vec![vec![1, 2], vec![3, 4]] });
let values = Values::from_iter([("m".to_owned(), m)]);
let el = ExpressionLanguage::new();

assert_eq!(el.evaluate("m.size", &values)?, Value::Int(2));
assert_eq!(el.evaluate("m.cell(1, 0)", &values)?, Value::Int(3));
assert_eq!(el.evaluate("m[0][1]", &values)?, Value::Int(2));
assert_eq!(el.evaluate("m ~ '!'", &values)?, Value::from("Matrix(2)!"));
assert_eq!(el.evaluate("m.nope", &values)?, Value::Null); // an error in Dialect::Strict
assert!(el.evaluate("m.nope()", &values).is_err());
# Ok::<(), Error>(())
```

Notes:

* Objects must be `Send + Sync + Debug`.
* `get_property` returns an owned `Value`. `Array` clones are O(1) (copy on write); strings are copied.
* The methods and getters are your code: the engine does not sandbox them. An
  [`AccessPolicy`](guide-untrusted-rules.md) can decide which ones are reachable.
* Expose the smallest surface you can. Anything `get_property` answers is readable by every expression.
* Expressions holding objects cannot be [serialized](guide-serialization.md).

## `DynObject`

For ad-hoc data and tests, build an object from closures:

```rust
use expression_language::{DynObject, Error, ExpressionLanguage, Value, Values};

let user = DynObject::new("User")
    .property("name", "Ada")
    .method("greet", |args| match args {
        [Value::String(greeting)] => Ok(Value::from(format!("{greeting}, Ada"))),
        _ => Err(Error::Type("greet() expects a string".into())),
    })
    .into_value();

let values = Values::from_iter([("user".to_owned(), user)]);
let el = ExpressionLanguage::new();
assert_eq!(el.evaluate("user.greet('hi')", &values)?, Value::from("hi, Ada"));
assert_eq!(el.evaluate("user?.name ?? 'anonymous'", &values)?, Value::from("Ada"));
# Ok::<(), Error>(())
```
