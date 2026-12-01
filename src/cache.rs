//! Caches for parsed expressions.

use crate::error::{Error, Result};
use crate::expression::ParsedExpression;
use indexmap::IndexMap;
use std::hash::Hash;
use std::sync::Mutex;

/// A bounded cache evicting the least recently used entry.
#[derive(Debug, Clone)]
pub struct ArrayCache<K: Hash + Eq, V> {
    values: IndexMap<K, V>,
    max_items: usize,
}

impl<K: Hash + Eq, V> Default for ArrayCache<K, V> {
    fn default() -> Self {
        ArrayCache {
            values: IndexMap::new(),
            max_items: 1024,
        }
    }
}

impl<K: Hash + Eq, V> ArrayCache<K, V> {
    /// A cache keeping the last 1024 items.
    pub fn new() -> Self {
        Self::default()
    }

    /// A cache keeping at most `max_items` items (must be positive).
    pub fn with_max_items(max_items: usize) -> Result<Self> {
        if max_items == 0 {
            return Err(Error::InvalidArgument(
                "The maximum number of cache items must be a positive integer.".into(),
            ));
        }
        Ok(ArrayCache {
            values: IndexMap::new(),
            max_items,
        })
    }

    /// Reads an item and marks it as the most recently used.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        let index = self.values.get_index_of(key)?;
        let last = self.values.len() - 1;
        self.values.move_index(index, last);
        self.values.get_index(last).map(|(_, v)| v)
    }

    /// Stores an item, evicting the least recently used ones when full.
    pub fn set(&mut self, key: K, value: V) {
        self.values.shift_remove(&key);
        while self.values.len() >= self.max_items {
            self.values.shift_remove_index(0);
        }
        self.values.insert(key, value);
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// Where an [`ExpressionLanguage`](crate::ExpressionLanguage) keeps parsed expressions.
pub trait ExpressionCache: Send + Sync {
    fn get(&self, key: &str) -> Option<ParsedExpression>;
    fn set(&self, key: &str, value: ParsedExpression);
    /// Number of cached items.
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl ExpressionCache for Mutex<ArrayCache<String, ParsedExpression>> {
    fn get(&self, key: &str) -> Option<ParsedExpression> {
        self.lock().unwrap().get(&key.to_owned()).cloned()
    }
    fn set(&self, key: &str, value: ParsedExpression) {
        self.lock().unwrap().set(key.to_owned(), value);
    }
    fn len(&self) -> usize {
        self.lock().unwrap().len()
    }
}

/// PHP's `rawurlencode()`.
pub fn rawurlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}
