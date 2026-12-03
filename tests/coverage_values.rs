//! Host-facing value conversions, the defaults of the `Object` trait, and the
//! rarely taken argument forms of `implode` / `array_unique` (results and
//! messages recorded from PHP 8.5).

use expression_language::providers::ArrayProvider;
use expression_language::*;
use indexmap::IndexMap;
use std::collections::HashMap;

#[test]
fn host_types_convert_to_values() {
    assert_eq!(Value::from(7u64), Value::Int(7));
    assert_eq!(Value::from(7usize), Value::Int(7));
    // beyond i64: a float, like PHP's integer overflow
    assert_eq!(Value::from(u64::MAX), Value::Float(u64::MAX as f64));
    assert_eq!(Value::from(usize::MAX), Value::Float(usize::MAX as f64));
    assert_eq!(Value::from(-3i8), Value::Int(-3));
    assert_eq!(Value::from(1.5f32), Value::Float(1.5));
    assert_eq!(Value::from(String::from("s")), Value::String("s".into()));
    assert_eq!(Value::from(None::<i64>), Value::Null);
    assert_eq!(Value::from(Some(2)), Value::Int(2));
    let list = Value::list([Value::Int(1), Value::Int(2)]);
    assert_eq!(Value::from(vec![1, 2]), list);
    let array: Array = [Value::Int(1), Value::Int(2)].into_iter().collect();
    assert_eq!(Value::from(array), list);

    let mut hash = HashMap::new();
    hash.insert("a".to_owned(), 1);
    let mut ordered = IndexMap::new();
    ordered.insert("a".to_owned(), 1);
    let expected = Value::hash([("a", 1)]);
    assert_eq!(Value::from(hash), expected);
    assert_eq!(Value::from(ordered), expected);
}

#[test]
fn accessors_return_only_their_own_type() {
    let values = [
        Value::Bool(true),
        Value::Int(1),
        Value::Float(2.0),
        Value::String("x".into()),
        Value::list([]),
        Value::Null,
    ];
    for (i, v) in values.iter().enumerate() {
        assert_eq!(v.as_bool(), (i == 0).then_some(true), "{v:?}");
        assert_eq!(v.as_int(), (i == 1).then_some(1), "{v:?}");
        assert_eq!(v.as_float(), (i == 2).then_some(2.0), "{v:?}");
        assert_eq!(v.as_str(), (i == 3).then_some("x"), "{v:?}");
        assert_eq!(v.as_array().is_some(), i == 4, "{v:?}");
        assert_eq!(v.is_null(), i == 5, "{v:?}");
    }
}

#[derive(Debug)]
struct Bare;
impl Object for Bare {}

#[test]
fn an_object_without_overrides_exposes_nothing() {
    let bare = Bare;
    assert_eq!(bare.class_name(), "object");
    assert_eq!(bare.get_property("x"), None);
    assert!(bare.call_method("x", &[]).is_none());
    assert!(!bare.is_array_access());
    assert_eq!(bare.offset_get(&Value::Int(0)).unwrap(), Value::Null);
    assert!(!bare.is_enum_case());
    assert_eq!(bare.to_php_string(), None);

    let el = ExpressionLanguage::new();
    let mut values = Values::new();
    values.insert("o".into(), Value::object(Bare));
    assert_eq!(el.evaluate("o.anything", &values).unwrap(), Value::Null);
    assert!(el.evaluate("o.anything()", &values).is_err());
    assert!(el.evaluate("o[0]", &values).is_err());
    assert!(el.evaluate("o ~ ''", &values).is_err());
}

fn eval(expression: &str) -> Result<Value> {
    let mut el = ExpressionLanguage::new();
    el.register_provider(&ArrayProvider).unwrap();
    el.evaluate(expression, &Values::new())
}

#[test]
fn implode_argument_forms() {
    assert_eq!(eval("implode([1, 2], null)").unwrap(), Value::from("12"));
    assert_eq!(eval("implode([1, 2])").unwrap(), Value::from("12"));
    let null_pieces = "implode(): If argument #1 ($separator) is of type string, argument #2 ($array) must be of type array, null given";
    let cases = [
        ("implode(',', null)", null_pieces),
        ("implode('x')", null_pieces),
        (
            "implode(',', 5)",
            "implode(): Argument #2 ($array) must be of type ?array, int given",
        ),
        (
            "implode([1], [2])",
            "implode(): Argument #1 ($separator) must be of type string, array given",
        ),
        (
            "implode([1], ',')",
            "implode(): Argument #2 ($array) must be of type ?array, string given",
        ),
    ];
    for (expression, message) in cases {
        assert_eq!(eval(expression).unwrap_err().message(), message);
    }
}

fn keys(value: Value) -> Vec<Key> {
    value.as_array().unwrap().keys().cloned().collect()
}

#[test]
fn array_unique_flags_match_php() {
    let mixed = "[null, 0, false, '0', 1, true, '1', 1.0, 2.5, '2.5x', [], [1]]";
    let words = "['a', null, 'b', 'a', '']";
    let numbers = "[3, '3 apples', 3.0, 'abc', 0]";
    // (array, flags, surviving keys)
    #[rustfmt::skip]
    let cases: &[(&str, i64, &[i64])] = &[
        (mixed, 0, &[0, 3, 4, 8, 9, 10, 11]),
        (mixed, 1, &[0, 4, 8]),
        (mixed, 2, &[0, 1, 4, 8, 9, 10]),
        (mixed, 5, &[0, 1, 4, 8, 9, 10]),
        (words, 0, &[0, 1, 2]),
        (words, 1, &[0]),
        (words, 2, &[0, 1, 2]),
        (numbers, 0, &[0, 1, 3, 4]),
        (numbers, 1, &[0, 3]),
        (numbers, 2, &[0, 1, 3, 4]),
    ];
    for (array, flags, survivors) in cases {
        let got = keys(eval(&format!("array_unique({array}, {flags})")).unwrap());
        let want: Vec<Key> = survivors.iter().map(|&i| Key::Int(i)).collect();
        assert_eq!(got, want, "array_unique({array}, {flags})");
    }
}
