//! Equivalence tests of the evaluator optimisations of `benchmarks/RESULTS.md` ("Optimisations"):
//!
//! 1. arrays are copy-on-write, so reading a variable, passing it to a function or comparing it
//!    does not copy it;
//! 2. `x in a..b` does not build the range when it is a run of integers;
//! 3. the size inspection of the `untrusted()` profile does not allocate.
//!
//! Every test compares the optimised crate with a *naive oracle written here* from the public API:
//! a model of PHP arrays, deep copies, `ops::range` + `ops::in_array_strict`, the documented size
//! formula. The charging of the budget (operations, sizes, the `Error::Limit` raised) is compared
//! with the unoptimised evaluation by unit tests inside the crate (`src/evaluate.rs`, `src/limits.rs`),
//! which can switch the optimisation off.
//!
//! The allocation tests use a counting allocator that counts per thread, so they can run in parallel.
#![allow(clippy::approx_constant)]

use expression_language::ops;
use expression_language::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------------------
// counting allocator (per thread)
// ---------------------------------------------------------------------------

struct Counting;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
    static BYTES: Cell<u64> = const { Cell::new(0) };
}

fn count(bytes: usize) {
    // `try_with`: the allocator also runs while a thread starts and ends
    let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
    let _ = BYTES.try_with(|c| c.set(c.get() + bytes as u64));
}

// SAFETY: every method forwards to `System` unchanged and only adds counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        System.alloc_zeroed(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size);
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// `(allocations, bytes)` of the current thread while `f` runs.
fn allocations<R>(f: impl FnOnce() -> R) -> (R, u64, u64) {
    let (a0, b0) = (ALLOCS.with(Cell::get), BYTES.with(Cell::get));
    let result = f();
    let (a1, b1) = (ALLOCS.with(Cell::get), BYTES.with(Cell::get));
    (result, a1 - a0, b1 - b0)
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const DIALECTS: [Dialect; 2] = [Dialect::Php, Dialect::Js];

fn engine(dialect: Dialect, limits: ExecutionLimits) -> ExpressionLanguage {
    ExpressionLanguage::builder()
        .dialect(dialect)
        .limits(limits)
        .deprecation_handler(Arc::new(|_| {}))
        .build()
        .unwrap()
}

fn eval(el: &ExpressionLanguage, expression: &str, values: &Values) -> Result<Value> {
    let names: Vec<Name> = values.keys().map(|k| Name::new(k.as_str())).collect();
    let parsed = el.parse(expression, &names, 0)?;
    el.evaluate_nodes(parsed.nodes(), values)
}

fn vars(pairs: &[(&str, Value)]) -> Values {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

/// A copy that shares nothing with `value`.
fn deep_copy(value: &Value) -> Value {
    match value {
        Value::Array(a) => {
            let mut copy = Array::new();
            for (k, v) in a.iter() {
                copy.insert(k.clone(), deep_copy(v));
            }
            Value::Array(copy)
        }
        Value::String(s) => Value::String(String::from(s.as_str())),
        other => other.clone(),
    }
}

fn random_scalar(rng: &mut Rng) -> Value {
    match rng.below(10) {
        0 => Value::Null,
        1 => Value::Bool(rng.below(2) == 0),
        2..=5 => Value::Int(rng.below(20) as i64 - 5),
        6 => Value::Float(rng.below(20) as f64 / 2.0),
        _ => Value::String(["", "a", "5", "abc", "m"][rng.below(5) as usize].to_owned()),
    }
}

fn random_array(rng: &mut Rng, depth: u32) -> Array {
    let mut a = Array::new();
    for _ in 0..rng.below(8) {
        let value = if depth > 0 && rng.below(4) == 0 {
            Value::Array(random_array(rng, depth - 1))
        } else {
            random_scalar(rng)
        };
        match rng.below(3) {
            0 => a.insert(
                Key::from(["x", "y", "z", "7", "w"][rng.below(5) as usize]),
                value,
            ),
            1 => a.insert(Key::Int(rng.below(12) as i64), value),
            _ => a.push(value),
        }
    }
    a
}

// ---------------------------------------------------------------------------
// 1. copy-on-write arrays
// ---------------------------------------------------------------------------

#[test]
fn a_clone_of_an_array_is_independent_of_its_origin() {
    let mut a = Array::from_list((0..100).map(Value::Int));
    let snapshot = a.clone();
    let mut other = a.clone();
    a.push(Value::Int(100));
    a.insert(Key::Int(3), Value::String("three".into()));
    other.insert(Key::from("k"), Value::Null);
    assert_eq!(snapshot.len(), 100);
    assert_eq!(snapshot.get(&Key::Int(3)), Some(&Value::Int(3)));
    assert_eq!(a.len(), 101);
    assert_eq!(a.get(&Key::Int(3)), Some(&Value::String("three".into())));
    assert_eq!(other.len(), 101);
    assert_eq!(
        other.get(&Key::Int(100)),
        None,
        "the push of `a` is not in `other`"
    );
    assert_eq!(other.get(&Key::from("k")), Some(&Value::Null));
    // the next free integer key travels with the clone
    let mut again = snapshot.clone();
    again.push(Value::Bool(true));
    assert_eq!(again.get(&Key::Int(100)), Some(&Value::Bool(true)));
}

/// A model of an `Array`: a list of pairs and PHP's next free key. Cloning it copies it all.
#[derive(Clone, Default)]
struct Model {
    pairs: Vec<(Key, Value)>,
    next_free: i64,
}

impl Model {
    fn insert(&mut self, key: Key, value: Value) {
        if let Key::Int(i) = key {
            if i >= self.next_free {
                self.next_free = i + 1;
            }
        }
        match self.pairs.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.pairs.push((key, value)),
        }
    }
    fn push(&mut self, value: Value) {
        let key = Key::Int(self.next_free);
        self.insert(key, value);
    }
    fn check(&self, array: &Array) {
        assert_eq!(array.len(), self.pairs.len());
        for ((mk, mv), (ak, av)) in self.pairs.iter().zip(array.iter()) {
            assert_eq!(mk, ak);
            assert_eq!(mv, av);
            assert_eq!(array.get(mk), Some(mv));
        }
    }
}

#[test]
fn random_mutations_of_clones_match_a_model_and_never_leak_into_other_clones() {
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    for _ in 0..300 {
        // several arrays derived from each other, each with a model that copies everything
        let mut arrays = vec![Array::new()];
        let mut models = vec![Model::default()];
        for _ in 0..60 {
            let at = rng.below(arrays.len() as u64) as usize;
            match rng.below(6) {
                0 => {
                    let (a, m) = (arrays[at].clone(), models[at].clone());
                    arrays.push(a);
                    models.push(m);
                }
                1 | 2 => {
                    let v = random_scalar(&mut rng);
                    arrays[at].push(v.clone());
                    models[at].push(v);
                }
                3 | 4 => {
                    let key = if rng.below(2) == 0 {
                        Key::Int(rng.below(10) as i64 - 2)
                    } else {
                        Key::from(["a", "b", "c"][rng.below(3) as usize])
                    };
                    let v = random_scalar(&mut rng);
                    arrays[at].insert(key.clone(), v.clone());
                    models[at].insert(key, v);
                }
                _ => {
                    // nest a clone of another array
                    let other = rng.below(arrays.len() as u64) as usize;
                    let (v, m) = (Value::Array(arrays[other].clone()), models[other].clone());
                    arrays[at].push(v);
                    let mut nested = Array::new();
                    for (k, v) in m.pairs.iter() {
                        nested.insert(k.clone(), v.clone());
                    }
                    models[at].push(Value::Array(nested));
                }
            }
            for (array, model) in arrays.iter().zip(&models) {
                model.check(array);
            }
        }
    }
}

#[test]
fn cloning_a_big_array_copies_nothing() {
    let big = Value::list((0..10_000).map(Value::Int));
    let (copy, allocs, bytes) = allocations(|| big.clone());
    assert_eq!((allocs, bytes), (0, 0));
    assert_eq!(copy, big);
    // the first write copies it, once
    let Value::Array(mut array) = copy else {
        unreachable!()
    };
    let ((), allocs, bytes) = allocations(|| {
        array.push(Value::Int(1));
        array.push(Value::Int(2));
    });
    assert!(
        allocs <= 8 && bytes > 100_000,
        "{allocs} allocations, {bytes} bytes"
    );
    assert_eq!(array.len(), 10_002);
    assert_eq!(big.as_array().unwrap().len(), 10_000);
}

/// Reading a big variable (as an argument, an operand, an element) must not copy it. Before the change
/// `count(big)` on 10,000 integers allocated 1.75 MB.
#[test]
fn reading_a_big_variable_does_not_copy_it() {
    let big = Value::list((0..10_000).map(Value::Int));
    let values = vars(&[("big", big.clone()), ("n", Value::Int(9_999))]);
    for dialect in DIALECTS {
        let el = engine(dialect, ExecutionLimits::default());
        for (expression, expected) in [
            ("count(big)", Value::Int(10_000)),
            ("count(big) + count(big) + count(big)", Value::Int(30_000)),
            ("n in big", Value::Bool(true)),
            ("big[5000]", Value::Int(5_000)),
            ("big === big", Value::Bool(dialect == Dialect::Php)),
        ] {
            let parsed = el
                .parse(expression, &[Name::new("big"), Name::new("n")], 0)
                .unwrap();
            // a first run warms nothing relevant, but keeps one-off allocations out of the count
            el.evaluate_nodes(parsed.nodes(), &values).unwrap();
            let (result, allocs, bytes) =
                allocations(|| el.evaluate_nodes(parsed.nodes(), &values).unwrap());
            assert_eq!(result, expected, "{dialect:?} {expression}");
            assert!(
                bytes < 4_096,
                "{dialect:?} `{expression}` allocated {allocs} times, {bytes} bytes"
            );
        }
        // `min` and `max` collect references to the elements (80 KB): the array itself is not copied (1.75 MB)
        for (expression, expected) in [("max(big)", 9_999), ("min(big)", 0)] {
            let parsed = el.parse(expression, &[Name::new("big")], 0).unwrap();
            let (result, _, bytes) =
                allocations(|| el.evaluate_nodes(parsed.nodes(), &values).unwrap());
            assert_eq!(result, Value::Int(expected));
            assert!(
                bytes < 200_000,
                "{dialect:?} `{expression}` allocated {bytes} bytes"
            );
        }
    }
}

/// Evaluate over random arrays and compare with the same operation on deep copies.
#[test]
fn array_expressions_match_an_oracle_on_deep_copies() {
    let mut rng = Rng(0xA11C_E5ED_0000_0001);
    for dialect in DIALECTS {
        let el = engine(dialect, ExecutionLimits::default());
        for round in 0..1_500 {
            let a = Value::Array(random_array(&mut rng, 2));
            let b = Value::Array(random_array(&mut rng, 2));
            let needle = random_scalar(&mut rng);
            // `a` and `b` are clones of the same arrays on some rounds, to share storage
            let b = if round % 5 == 0 { a.clone() } else { b };
            let values = vars(&[("a", a.clone()), ("b", b.clone()), ("n", needle.clone())]);
            let (oa, ob) = (deep_copy(&a), deep_copy(&b));

            // `in`
            let expected = match dialect {
                Dialect::Php => ops::in_array_strict(&needle, &oa).unwrap(),
                _ => ops::js_in_array(&needle, &oa).unwrap(),
            };
            assert_eq!(eval(&el, "n in a", &values).unwrap(), Value::Bool(expected));
            assert_eq!(
                eval(&el, "n not in a", &values).unwrap(),
                Value::Bool(!expected)
            );

            // `count`
            let count = oa.as_array().unwrap().len() as i64;
            assert_eq!(eval(&el, "count(a)", &values).unwrap(), Value::Int(count));
            assert_eq!(
                eval(&el, "count(a) + count(b)", &values).unwrap(),
                Value::Int(count + ob.as_array().unwrap().len() as i64)
            );

            // identity
            let expected = match dialect {
                Dialect::Php => ops::strict_eq(&oa, &ob),
                _ => ops::js_strict_eq(&oa, &ob),
            };
            assert_eq!(
                eval(&el, "a === b", &values).unwrap(),
                Value::Bool(expected)
            );

            // the result is the variable, as a value of its own
            assert_eq!(eval(&el, "a", &values).unwrap(), oa);
            assert_eq!(
                eval(&el, "[a, b]", &values).unwrap(),
                Value::list([oa.clone(), ob.clone()])
            );

            // PHP's `+` of arrays: the left one with the missing keys of the right one
            if dialect == Dialect::Php {
                let expected = ops::add(&oa, &ob).unwrap();
                assert_eq!(eval(&el, "a + b", &values).unwrap(), expected);
            }

            // reading, combining and passing never changed the variables
            assert_eq!(values["a"], oa);
            assert_eq!(values["b"], ob);
        }
    }
}

/// The result of an expression that contains an array can be changed without touching the variable.
#[test]
fn the_value_returned_for_a_variable_is_a_copy_in_every_observable_way() {
    let values = vars(&[("a", Value::list([Value::Int(1), Value::Int(2)]))]);
    let el = engine(Dialect::Php, ExecutionLimits::default());
    let Value::Array(mut result) = eval(&el, "a", &values).unwrap() else {
        panic!("an array")
    };
    result.push(Value::Int(3));
    result.insert(Key::Int(0), Value::Null);
    assert_eq!(values["a"], Value::list([Value::Int(1), Value::Int(2)]));
    // and the array built by `+` leaves both operands alone
    let values = vars(&[
        ("a", Value::list([Value::Int(1)])),
        ("b", Value::list([Value::Int(7), Value::Int(8)])),
    ]);
    assert_eq!(
        eval(&el, "a + b", &values).unwrap(),
        Value::list([Value::Int(1), Value::Int(8)])
    );
    assert_eq!(values["a"], Value::list([Value::Int(1)]));
    assert_eq!(values["b"], Value::list([Value::Int(7), Value::Int(8)]));
}

#[test]
fn arrays_stay_send_and_sync_and_shared_reads_work_across_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Array>();
    assert_send_sync::<Value>();
    let big = Value::list((0..1_000).map(Value::Int));
    let values = Arc::new(vars(&[("big", big)]));
    let el = Arc::new(engine(Dialect::Php, ExecutionLimits::default()));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (el, values) = (el.clone(), values.clone());
            std::thread::spawn(move || {
                for _ in 0..200 {
                    assert_eq!(
                        eval(&el, "count(big) + max(big)", &values).unwrap(),
                        Value::Int(1_999)
                    );
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
}

// ---------------------------------------------------------------------------
// 2. `x in a..b`
// ---------------------------------------------------------------------------

fn random_bound(rng: &mut Rng) -> Value {
    match rng.below(24) {
        0..=7 => Value::Int(rng.below(30) as i64 - 10),
        8 => Value::Int(0),
        9 => Value::Int(1),
        10 => Value::Int(i64::MAX),
        11 => Value::Int(i64::MIN),
        12 => Value::Int(-1),
        13 => Value::Int(2),
        14 => Value::Float(rng.below(40) as f64 / 4.0 - 3.0),
        15 => Value::Float(3.0),
        16 => Value::Float(f64::NAN),
        17 => Value::Float(f64::INFINITY),
        18 => Value::String(
            ["a", "z", "m", "A", "5", "10", "1.5", "abc", "", " 7", "1e2"][rng.below(11) as usize]
                .to_owned(),
        ),
        19 => Value::Bool(rng.below(2) == 0),
        20 => Value::Null,
        21 => Value::Array(Array::new()),
        22 => Value::Float(9_007_199_254_740_992.0),
        _ => Value::Int(rng.below(120) as i64),
    }
}

/// The range, then the search in it, with nothing but the public API of the evaluator and `ops`.
fn naive_in(
    el: &ExpressionLanguage,
    values: &Values,
    needle: &Value,
    negate: bool,
) -> Result<Value> {
    // the range is evaluated on its own: it is built and checked like any other expression
    let range = eval(el, "a..b", values)?;
    let found = match el.functions().dialect() {
        Dialect::Php => ops::in_array_strict(needle, &range),
        _ => ops::js_in_array(needle, &range),
    }?;
    Ok(Value::Bool(found != negate))
}

fn assert_same_outcome(what: &str, expected: &Result<Value>, actual: &Result<Value>) {
    match (expected, actual) {
        (Ok(e), Ok(a)) => assert!(
            e == a && std::mem::discriminant(e) == std::mem::discriminant(a),
            "{what}: expected {e:?}, got {a:?}"
        ),
        (Err(e), Err(a)) => assert_eq!(e, a, "{what}"),
        (e, a) => panic!("{what}: expected {e:?}, got {a:?}"),
    }
}

#[test]
fn in_range_gives_the_answer_of_searching_the_built_range() {
    let mut rng = Rng(0xBADC_0FFE_E0DD_F00D);
    let profiles = [
        ("default", ExecutionLimits::default()),
        ("untrusted", ExecutionLimits::untrusted()),
        ("unlimited", ExecutionLimits::unlimited()),
        (
            "tiny range cap",
            ExecutionLimits::default().with_max_range_length(7),
        ),
        (
            "array cap",
            ExecutionLimits::default().with_max_array_size(12),
        ),
    ];
    let (mut oks, mut errs) = (0, 0);
    for dialect in DIALECTS {
        for (profile, limits) in &profiles {
            let el = engine(dialect, limits.clone());
            for _ in 0..1_000 {
                let (a, b) = (random_bound(&mut rng), random_bound(&mut rng));
                let needle = if rng.below(3) == 0 {
                    random_bound(&mut rng)
                } else {
                    Value::Int(rng.below(30) as i64 - 5)
                };
                let values = vars(&[("a", a.clone()), ("b", b.clone()), ("n", needle.clone())]);
                for (expression, negate) in [("n in a..b", false), ("n not in a..b", true)] {
                    let expected = naive_in(&el, &values, &needle, negate);
                    let actual = eval(&el, expression, &values);
                    assert_same_outcome(
                        &format!("{dialect:?}/{profile} {expression} a={a:?} b={b:?} n={needle:?}"),
                        &expected,
                        &actual,
                    );
                    if expected.is_ok() {
                        oks += 1
                    } else {
                        errs += 1
                    }
                }
            }
        }
    }
    assert!(oks > 5_000 && errs > 2_000, "{oks} answers, {errs} errors");
}

/// The ends of the caps: exactly at them, one over, with the bounds of `i64`.
#[test]
fn in_range_keeps_the_errors_of_huge_ranges() {
    let cases: [(&str, i64, i64); 9] = [
        ("1", 1, 1_000_000),
        ("1", 0, 999_999),
        ("1", 1, 1_000_001),
        ("1", 1_000_001, 1),
        ("0", i64::MIN, i64::MAX),
        ("0", i64::MIN, 0),
        ("5", 1, 2_000_000_000),
        ("5", 1, 1_073_741_825),
        ("5", -1_073_741_825, 0),
    ];
    for dialect in DIALECTS {
        for (profile, limits) in [
            ("default", ExecutionLimits::default()),
            ("unlimited", ExecutionLimits::unlimited()),
            (
                "range cap 5000",
                ExecutionLimits::default().with_max_range_length(5_000),
            ),
            ("untrusted", ExecutionLimits::untrusted()),
            (
                "array 100",
                ExecutionLimits::default().with_max_array_size(100),
            ),
        ] {
            let el = engine(dialect, limits);
            for (needle, a, b) in cases {
                let values = vars(&[
                    ("a", Value::Int(a)),
                    ("b", Value::Int(b)),
                    ("n", Value::Int(needle.parse().unwrap())),
                ]);
                // a range of two billion elements is not built by the oracle: its error is the range's own
                let expected = eval(&el, "a..b", &values).and_then(|range| {
                    match dialect {
                        Dialect::Php => ops::in_array_strict(&values["n"], &range),
                        _ => ops::js_in_array(&values["n"], &range),
                    }
                    .map(Value::Bool)
                });
                let actual = eval(&el, "n in a..b", &values);
                assert_same_outcome(
                    &format!("{dialect:?}/{profile} {needle} in {a}..{b}"),
                    &expected,
                    &actual,
                );
            }
        }
    }
}

#[test]
fn in_range_forms() {
    for dialect in DIALECTS {
        let el = engine(dialect, ExecutionLimits::default());
        let values = vars(&[
            ("n", Value::Int(5)),
            ("lo", Value::Int(1)),
            ("hi", Value::Int(9)),
            ("s", Value::String("m".into())),
        ]);
        let t = Value::Bool(true);
        let f = Value::Bool(false);
        for (expression, expected) in [
            ("5 in 1..9", &t),
            ("n in lo..hi", &t),
            ("n in hi..lo", &t),
            ("0 in lo..hi", &f),
            ("10 in lo..hi", &f),
            ("1 in 1..9", &t),
            ("9 in 1..9", &t),
            ("n in 5..5", &t),
            ("n not in 5..5", &f),
            ("n in -3..-1", &f),
            ("-2 in -3..-1", &t),
            ("n in 1..(hi - 5)", &f),
            ("n in 1..hi - 5", &f),
            ("n in (lo + 4)..hi", &t),
            ("(n in 1..9) and (n not in 6..9)", &t),
            ("n in 1..9 ? 'yes' : 'no'", &Value::String("yes".into())),
            ("s in 'a'..'z'", &t),
            ("'M' in 'a'..'z'", &f),
            ("s in lo..hi", &f),
            ("5.0 in 1..9", &Value::Bool(dialect == Dialect::Js)),
            ("n in 1.5..9", &f),
            ("2.5 in 1.5..9", &t),
            ("n in [1..9]", &f),
            ("'5' in 1..9", &f),
            ("true in 1..9", &f),
            ("null in 0..9", &f),
        ] {
            let result = eval(&el, expression, &values)
                .unwrap_or_else(|e| panic!("{dialect:?} {expression}: {e}"));
            assert_eq!(&result, expected, "{dialect:?} {expression}");
        }
        // the operands of the range are still checked
        for expression in ["n in 1..[2]", "n in [1]..2", "n in 'a'..5", "n in 1..hi/0"] {
            let expected = eval(&el, &expression.replace("n in ", ""), &values).map(|_| ());
            let actual = eval(&el, expression, &values).map(|_| ());
            assert_eq!(expected, actual, "{dialect:?} {expression}");
        }
    }
}

/// Evaluation order and short-circuiting are those of the evaluation that builds the range.
#[test]
fn in_range_evaluates_its_operands_in_order_and_only_when_reached() {
    for dialect in DIALECTS {
        let calls = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let mut el = engine(dialect, ExecutionLimits::default());
        for (name, result) in [("needle", 5), ("low", 1), ("high", 9)] {
            let calls = calls.clone();
            el.register(
                name,
                move |_| format!("{name}()"),
                move |_, _| {
                    calls.lock().unwrap().push(name);
                    Ok(Value::Int(result))
                },
            )
            .unwrap();
        }
        let none = Values::new();
        assert_eq!(
            eval(&el, "needle() in low()..high()", &none).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(*calls.lock().unwrap(), ["needle", "low", "high"]);
        calls.lock().unwrap().clear();
        assert_eq!(
            eval(&el, "false and (needle() in low()..high())", &none).unwrap(),
            Value::Bool(false)
        );
        assert_eq!(
            eval(&el, "true or (needle() in low()..high())", &none).unwrap(),
            Value::Bool(true)
        );
        assert!(calls.lock().unwrap().is_empty());
        assert_eq!(
            eval(&el, "needle() in low()..high() ? low() : high()", &none).unwrap(),
            Value::Int(1)
        );
        assert_eq!(*calls.lock().unwrap(), ["needle", "low", "high", "low"]);
        // an error in the first operand of the range: the second one is not evaluated
        calls.lock().unwrap().clear();
        assert!(eval(&el, "needle() in [low()]..high()", &none).is_err());
        assert_eq!(*calls.lock().unwrap(), ["needle", "low", "high"]);
    }
}

#[test]
fn in_range_builds_nothing() {
    let values = vars(&[("n", Value::Int(500))]);
    for dialect in DIALECTS {
        for limits in [ExecutionLimits::default(), ExecutionLimits::untrusted()] {
            let el = engine(dialect, limits);
            let parsed = el.parse("n in 1..1000", &[Name::new("n")], 0).unwrap();
            el.evaluate_nodes(parsed.nodes(), &values).unwrap();
            let (result, allocs, bytes) =
                allocations(|| el.evaluate_nodes(parsed.nodes(), &values).unwrap());
            assert_eq!(result, Value::Bool(true));
            // before: 11 allocations and 437,868 bytes (a 1000-element IndexMap)
            assert!(
                allocs <= 1 && bytes < 1_024,
                "{dialect:?}: {allocs} allocations, {bytes} bytes"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 3. value sizes under the untrusted profile
// ---------------------------------------------------------------------------

/// `Value::approx_size`, as documented, written recursively.
fn documented_size(value: &Value) -> usize {
    match value {
        Value::String(s) => 16 + s.len(),
        Value::Array(a) => {
            16 + a
                .iter()
                .map(|(k, v)| {
                    16 + match k {
                        Key::Int(_) => 16,
                        Key::Str(s) => 16 + s.len(),
                    } + documented_size(v)
                })
                .sum::<usize>()
        }
        _ => 16,
    }
}

#[test]
fn approx_size_is_the_documented_formula() {
    let mut rng = Rng(0x5151_5151_7777_0003);
    for _ in 0..2_000 {
        let value = Value::Array(random_array(&mut rng, 3));
        assert_eq!(value.approx_size(), documented_size(&value), "{value:?}");
        let scalar = random_scalar(&mut rng);
        assert_eq!(scalar.approx_size(), documented_size(&scalar));
    }
    assert_eq!(Value::Int(1).approx_size(), 16);
    assert_eq!(Value::from("abcd").approx_size(), 20);
    assert_eq!(Value::list([Value::Int(1)]).approx_size(), 64);
}

#[test]
fn measuring_a_value_does_not_allocate() {
    let flat = Value::list((0..10_000).map(Value::Int));
    let text = Value::String("x".repeat(100_000));
    for value in [
        &flat,
        &text,
        &Value::Int(1),
        &Value::Null,
        &Value::list([Value::list([Value::Int(1)])]),
    ] {
        let (size, allocs, _) = allocations(|| value.approx_size());
        assert_eq!(size, documented_size(value));
        assert_eq!(allocs, 0, "{size} units");
    }
    // many arrays side by side wait in a stack that starts on the heap after 8 of them: once, not per read
    let wide = Value::list((0..50).map(|i| Value::list((0..20).map(|j| Value::Int(i * 20 + j)))));
    let (size, allocs, _) = allocations(|| wide.approx_size());
    assert_eq!(size, documented_size(&wide));
    assert!(allocs <= 6, "{allocs} allocations");
    // an array that was measured is not walked again (and so allocates nothing), until it changes
    let (again, allocs, _) = allocations(|| wide.approx_size());
    assert_eq!((again, allocs), (size, 0));
    let Value::Array(mut changed) = wide.clone() else {
        unreachable!()
    };
    changed.push(Value::Int(1));
    assert_eq!(Value::Array(changed).approx_size(), size + 48);
    assert_eq!(wide.approx_size(), size);
}

/// Before, every value the untrusted profile inspected cost one allocation (the stack of the size walk).
#[test]
fn the_untrusted_profile_allocates_no_more_than_the_default_one() {
    for dialect in DIALECTS {
        let default = engine(dialect, ExecutionLimits::default());
        let untrusted = engine(dialect, ExecutionLimits::untrusted());
        let values = vars(&[
            ("a", Value::Int(3)),
            ("b", Value::Int(4)),
            ("s", Value::String("abc".into())),
        ]);
        for expression in [
            "1 + 2 * 3 - 4",
            "a * 2 + b - 3",
            "a > 2 and b < 10 or s == 'x'",
            "a > 2 ? b : a",
            "[a, b, a + b]",
            "{x: a, y: [b]}",
            "s ~ '-' ~ s",
            "max(a, b)",
        ] {
            let names = [Name::new("a"), Name::new("b"), Name::new("s")];
            let p1 = default.parse(expression, &names, 0).unwrap();
            let p2 = untrusted.parse(expression, &names, 0).unwrap();
            default.evaluate_nodes(p1.nodes(), &values).unwrap();
            untrusted.evaluate_nodes(p2.nodes(), &values).unwrap();
            let (r1, a1, _) = allocations(|| default.evaluate_nodes(p1.nodes(), &values).unwrap());
            let (r2, a2, _) =
                allocations(|| untrusted.evaluate_nodes(p2.nodes(), &values).unwrap());
            assert_eq!(r1, r2, "{dialect:?} {expression}");
            assert_eq!(
                a1, a2,
                "{dialect:?} `{expression}`: {a1} allocations by default, {a2} untrusted"
            );
        }
    }
}

#[test]
fn the_untrusted_profile_reads_big_variables_without_copying_them() {
    let values = vars(&[("big", Value::list((0..5_000).map(Value::Int)))]);
    for dialect in DIALECTS {
        let el = engine(dialect, ExecutionLimits::untrusted());
        let parsed = el
            .parse(
                "count(big) + count(big) + count(big)",
                &[Name::new("big")],
                0,
            )
            .unwrap();
        el.evaluate_nodes(parsed.nodes(), &values).unwrap();
        let (result, allocs, bytes) =
            allocations(|| el.evaluate_nodes(parsed.nodes(), &values).unwrap());
        assert_eq!(result, Value::Int(15_000));
        // before: 876,648 bytes per read
        assert!(bytes < 4_096, "{allocs} allocations, {bytes} bytes");
    }
}

/// The size limits still see what they saw: every read of a variable is charged, and the limit trips at the same read.
#[test]
fn the_total_size_limit_still_counts_every_read_of_a_variable() {
    let big = Value::list((0..1_000).map(Value::Int));
    // 16 (header) + 1000 * 48
    assert_eq!(big.approx_size(), 48_016);
    let values = vars(&[("big", big)]);
    // three reads, three results, two sums: 144,128 units. The limit leaves room for three reads, not four.
    let limits = ExecutionLimits::unlimited().with_max_total_size(3 * 48_016 + 10 * 16);
    for dialect in DIALECTS {
        let el = engine(dialect, limits.clone());
        assert_eq!(
            eval(&el, "count(big) + count(big) + count(big)", &values).unwrap(),
            Value::Int(3_000)
        );
        let four = "count(big) + count(big) + count(big) + count(big)";
        match eval(&el, four, &values).unwrap_err() {
            Error::Limit(e) => assert_eq!(e.limit, LimitKind::MaxTotalSize),
            other => panic!("{other:?}"),
        }
    }
}
