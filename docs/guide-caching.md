# Caching parsed expressions

Runnable version: [`examples/caching.rs`](../examples/caching.rs).

`parse`, and therefore `evaluate` and `compile`, store parsed trees in an `ExpressionCache`. The default is an
O(1) LRU of 1024 entries (`ExecutionLimits::cache_capacity` changes the capacity of the cache the builder
creates; the `untrusted()` profile uses 256).

## Sharing a cache

```rust
use expression_language::{ArrayCache, Dialect, ExpressionCache, ExpressionLanguage, Values};
use std::sync::{Arc, Mutex};

let cache = Arc::new(Mutex::new(ArrayCache::with_max_items(500)?));
let php = ExpressionLanguage::builder().cache(cache.clone()).build()?;
let js = ExpressionLanguage::builder().dialect(Dialect::Js).cache(cache.clone()).build()?;

php.evaluate("1 + 1", &Values::new())?;
js.evaluate("1 + 1", &Values::new())?;
assert_eq!(ExpressionCache::len(&*cache), 2); // one entry per namespace
assert_ne!(php.cache_namespace(), js.cache_namespace());
# Ok::<(), expression_language::Error>(())
```

## Namespaces

Every key starts with `cache_namespace()`: crate version, dialect, and a hash of the registered function names
and deprecations, the parse-time limits and the function rules of the access policy. Instances that could parse
the same text differently never share an entry; an upgrade of the crate starts from an empty namespace.

Function *implementations* are not part of the key, and need not be: the cache holds trees, and each instance
evaluates them with its own functions.

## Writing a cache

Implement `get`, `set` and `len`. The cache is shared by threads, so use interior mutability.

```rust
use expression_language::{ExpressionCache, ExpressionLanguage, ParsedExpression, Values};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

#[derive(Default)]
struct Unbounded(RwLock<HashMap<String, ParsedExpression>>);

impl ExpressionCache for Unbounded {
    fn get(&self, key: &str) -> Option<ParsedExpression> {
        self.0.read().unwrap().get(key).cloned()
    }
    fn set(&self, key: &str, value: ParsedExpression) {
        self.0.write().unwrap().insert(key.to_owned(), value);
    }
    fn len(&self) -> usize {
        self.0.read().unwrap().len()
    }
}

let cache = Arc::new(Unbounded::default());
let el = ExpressionLanguage::with_cache(cache.clone());
el.evaluate("2 * 21", &Values::new())?;
assert_eq!(cache.len(), 1);
# Ok::<(), expression_language::Error>(())
```

(Do not use an unbounded cache when the expression text comes from users.)

## Why keys are opaque

A key is an arbitrary string containing the namespace, the source text, the variable names and the flags. Its
format may change in any release: store it and compare it, never parse it or build one yourself. A key built by
hand can serve a tree parsed under other rules. If your backend restricts the alphabet or length (PSR-6, for
instance), encode or hash the key in the adapter (`cache::rawurlencode` is public).

An external cache must rebuild a `ParsedExpression` from stored data: see
[serialization](guide-serialization.md), and treat what you load as trusted input only.

A cache hit does not parse, so deprecation notices are not repeated for it.
