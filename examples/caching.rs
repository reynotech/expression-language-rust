//! Parsed expressions are cached. Share a cache between instances, or plug in
//! your own `ExpressionCache`; keys are namespaced so instances with different
//! rules never see each other's trees.
//!
//! ```text
//! cargo run --example caching
//! ```

use expression_language::{
    ArrayCache, Dialect, ExpressionCache, ExpressionLanguage, ParsedExpression, Result, Values,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// A cache that counts hits and misses around the built-in LRU.
struct CountingCache {
    entries: Mutex<ArrayCache<String, ParsedExpression>>,
    hits: AtomicUsize,
    misses: AtomicUsize,
}

impl ExpressionCache for CountingCache {
    fn get(&self, key: &str) -> Option<ParsedExpression> {
        // `key` is opaque: store it and compare it, never parse or build it
        // `Mutex<ArrayCache<..>>` already is an `ExpressionCache`; calling through
        // the trait avoids clashing with the methods of `Mutex` itself
        let hit = ExpressionCache::get(&self.entries, key);
        match hit {
            Some(_) => self.hits.fetch_add(1, Ordering::Relaxed),
            None => self.misses.fetch_add(1, Ordering::Relaxed),
        };
        hit
    }

    fn set(&self, key: &str, value: ParsedExpression) {
        ExpressionCache::set(&self.entries, key, value);
    }

    fn len(&self) -> usize {
        ExpressionCache::len(&self.entries)
    }
}

fn main() -> Result<()> {
    let cache = Arc::new(CountingCache {
        entries: Mutex::new(ArrayCache::with_max_items(100)?),
        hits: AtomicUsize::new(0),
        misses: AtomicUsize::new(0),
    });

    let php = ExpressionLanguage::builder().cache(cache.clone()).build()?;
    let js = ExpressionLanguage::builder()
        .dialect(Dialect::Js)
        .cache(cache.clone())
        .build()?;

    let none = Values::new();
    for _ in 0..3 {
        println!(
            "php {:?} / js {:?}",
            php.evaluate("'5' + 3", &none)?,
            js.evaluate("'5' + 3", &none)?
        );
    }

    // same source, two namespaces, two entries
    println!("php namespace: {}", php.cache_namespace());
    println!("js  namespace: {}", js.cache_namespace());
    println!(
        "entries {}, hits {}, misses {}",
        cache.len(),
        cache.hits.load(Ordering::Relaxed),
        cache.misses.load(Ordering::Relaxed)
    );
    assert_eq!(cache.len(), 2);
    Ok(())
}
