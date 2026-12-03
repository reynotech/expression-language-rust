//! `ArrayCache` against a naive LRU model, and the helpers of `cache` that no
//! other test observed (survivors of `cargo mutants --file src/cache.rs`).

use expression_language::cache::rawurlencode;
use expression_language::*;
use std::sync::Mutex;

#[test]
fn rawurlencode_matches_php() {
    // rawurlencode() of the 128 ASCII bytes followed by "é€", PHP 8.5
    let input: String = (0u8..128).map(char::from).chain("é€".chars()).collect();
    let expected = concat!(
        "%00%01%02%03%04%05%06%07%08%09%0A%0B%0C%0D%0E%0F%10%11%12%13%14%15%16%17%18%19%1A%1B",
        "%1C%1D%1E%1F%20%21%22%23%24%25%26%27%28%29%2A%2B%2C-.%2F0123456789%3A%3B%3C%3D%3E%3F",
        "%40ABCDEFGHIJKLMNOPQRSTUVWXYZ%5B%5C%5D%5E_%60abcdefghijklmnopqrstuvwxyz%7B%7C%7D~%7F",
        "%C3%A9%E2%82%AC",
    );
    assert_eq!(rawurlencode(&input), expected);
}

#[test]
fn is_empty_follows_len() {
    let mut cache: ArrayCache<u8, u8> = ArrayCache::new();
    assert!(cache.is_empty());
    assert_eq!(cache.len(), 0);
    cache.set(1, 1);
    assert!(!cache.is_empty());
    assert_eq!(cache.len(), 1);

    let shared = Mutex::new(ArrayCache::<String, ParsedExpression>::new());
    assert!(ExpressionCache::is_empty(&shared));
    let el = ExpressionLanguage::new();
    let parsed = el.parse("1", &[], 0).unwrap();
    ExpressionCache::set(&shared, "k", parsed);
    assert!(!ExpressionCache::is_empty(&shared));
    assert_eq!(ExpressionCache::len(&shared), 1);
}

/// The reference model: most recently used first.
struct Model {
    items: Vec<(u32, u32)>,
    max: usize,
}

impl Model {
    fn get(&mut self, key: u32) -> Option<u32> {
        let at = self.items.iter().position(|(k, _)| *k == key)?;
        let item = self.items.remove(at);
        self.items.insert(0, item);
        Some(item.1)
    }

    fn set(&mut self, key: u32, value: u32) {
        match self.items.iter().position(|(k, _)| *k == key) {
            Some(at) => {
                self.items.remove(at);
            }
            None => self.items.truncate(self.max - 1),
        }
        self.items.insert(0, (key, value));
    }
}

#[test]
fn eviction_order_matches_a_naive_lru() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut random = move |bound: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % bound
    };
    for capacity in 1..=6 {
        let mut cache = ArrayCache::with_max_items(capacity).unwrap();
        let mut model = Model {
            items: Vec::new(),
            max: capacity,
        };
        for step in 0..3000u32 {
            let key = random(9) as u32;
            if random(2) == 0 {
                cache.set(key, step);
                model.set(key, step);
            } else {
                assert_eq!(cache.get(&key).copied(), model.get(key), "step {step}");
            }
            assert_eq!(cache.len(), model.items.len(), "step {step}");
        }
    }
}

#[test]
fn a_zero_capacity_is_refused() {
    let error = ArrayCache::<u8, u8>::with_max_items(0).unwrap_err();
    assert_eq!(
        error.message(),
        "The maximum number of cache items must be a positive integer."
    );
}
