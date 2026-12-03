//! Caches for parsed expressions.

use crate::error::{Error, Result};
use crate::expression::ParsedExpression;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Mutex;

/// A bounded cache evicting the least recently used entry.
///
/// Lookups, insertions and evictions are O(1): a hash map points into a slab
/// of entries linked in recency order.
#[derive(Debug, Clone)]
pub struct ArrayCache<K: Hash + Eq + Clone, V> {
    map: HashMap<K, usize>,
    slab: Vec<Option<Entry<K, V>>>,
    free: Vec<usize>,
    /// Most recently used.
    head: usize,
    /// Least recently used.
    tail: usize,
    max_items: usize,
}

#[derive(Debug, Clone)]
struct Entry<K, V> {
    key: K,
    value: V,
    prev: usize,
    next: usize,
}

const NIL: usize = usize::MAX;

impl<K: Hash + Eq + Clone, V> Default for ArrayCache<K, V> {
    fn default() -> Self {
        Self::with_capacity_unchecked(1024)
    }
}

impl<K: Hash + Eq + Clone, V> ArrayCache<K, V> {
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
        Ok(Self::with_capacity_unchecked(max_items))
    }

    fn with_capacity_unchecked(max_items: usize) -> Self {
        ArrayCache {
            map: HashMap::new(),
            slab: Vec::new(),
            free: Vec::new(),
            head: NIL,
            tail: NIL,
            max_items,
        }
    }

    fn entry(&self, index: usize) -> &Entry<K, V> {
        self.slab[index].as_ref().expect("live slab entry")
    }

    fn entry_mut(&mut self, index: usize) -> &mut Entry<K, V> {
        self.slab[index].as_mut().expect("live slab entry")
    }

    /// Unlinks an entry from the recency list.
    fn detach(&mut self, index: usize) {
        let (prev, next) = {
            let e = self.entry(index);
            (e.prev, e.next)
        };
        if prev == NIL {
            self.head = next;
        } else {
            self.entry_mut(prev).next = next;
        }
        if next == NIL {
            self.tail = prev;
        } else {
            self.entry_mut(next).prev = prev;
        }
    }

    /// Links an entry as the most recently used.
    fn attach_front(&mut self, index: usize) {
        let old_head = self.head;
        {
            let e = self.entry_mut(index);
            e.prev = NIL;
            e.next = old_head;
        }
        if old_head == NIL {
            self.tail = index;
        } else {
            self.entry_mut(old_head).prev = index;
        }
        self.head = index;
    }

    /// Reads an item and marks it as the most recently used.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        let index = *self.map.get(key)?;
        if self.head != index {
            self.detach(index);
            self.attach_front(index);
        }
        Some(&self.entry(index).value)
    }

    /// Stores an item (as the most recently used), evicting the least
    /// recently used ones when full.
    pub fn set(&mut self, key: K, value: V) {
        if let Some(&index) = self.map.get(&key) {
            self.entry_mut(index).value = value;
            if self.head != index {
                self.detach(index);
                self.attach_front(index);
            }
            return;
        }
        while self.map.len() >= self.max_items && self.tail != NIL {
            let lru = self.tail;
            self.detach(lru);
            if let Some(evicted) = self.slab[lru].take() {
                self.map.remove(&evicted.key);
            }
            self.free.push(lru);
        }
        let entry = Entry {
            key: key.clone(),
            value,
            prev: NIL,
            next: NIL,
        };
        let index = match self.free.pop() {
            Some(i) => {
                self.slab[i] = Some(entry);
                i
            }
            None => {
                self.slab.push(Some(entry));
                self.slab.len() - 1
            }
        };
        self.map.insert(key, index);
        self.attach_front(index);
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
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
