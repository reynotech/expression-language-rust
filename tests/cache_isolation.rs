//! A cache shared between instances must never return a tree that was built
//! under different parsing rules (dialect, registered functions, flags,
//! allowed variable names).
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::*;
use std::sync::{Arc, Mutex};

fn shared() -> Arc<dyn ExpressionCache> {
    Arc::new(Mutex::new(ArrayCache::new()))
}

fn js(cache: &Arc<dyn ExpressionCache>) -> ExpressionLanguage {
    let mut el = ExpressionLanguage::with_cache(cache.clone());
    el.set_dialect(Dialect::Js).unwrap();
    el
}

#[test]
fn dialects_do_not_share_parsed_expressions() {
    let cache = shared();
    let php = ExpressionLanguage::with_cache(cache.clone());
    let js = js(&cache);
    // PHP's lexer strips the backslash of `\d`, the JS one keeps it.
    let expr = r"'a\d'";
    assert_eq!(
        php.evaluate(expr, &Values::new()).unwrap(),
        Value::String("ad".into())
    );
    assert_eq!(
        js.evaluate(expr, &Values::new()).unwrap(),
        Value::String("a\\d".into())
    );
    assert_eq!(cache.len(), 2);
}

#[test]
fn dialect_order_does_not_matter() {
    let cache = shared();
    let js = js(&cache);
    let php = ExpressionLanguage::with_cache(cache.clone());
    let expr = r"'a\d'";
    assert_eq!(
        js.evaluate(expr, &Values::new()).unwrap(),
        Value::String("a\\d".into())
    );
    assert_eq!(
        php.evaluate(expr, &Values::new()).unwrap(),
        Value::String("ad".into())
    );
}

#[test]
fn function_registries_do_not_share_parsed_expressions() {
    let cache = shared();
    let mut with_foo = ExpressionLanguage::with_cache(cache.clone());
    with_foo
        .register(
            "foo",
            |a| format!("foo({})", a.join(", ")),
            |_, _| Ok(Value::Int(1)),
        )
        .unwrap();
    let without_foo = ExpressionLanguage::with_cache(cache.clone());

    assert_eq!(
        with_foo.evaluate("foo()", &Values::new()).unwrap(),
        Value::Int(1)
    );
    let err = without_foo.evaluate("foo()", &Values::new()).unwrap_err();
    assert!(
        err.message()
            .contains("The function \"foo\" does not exist"),
        "{err}"
    );
}

#[test]
fn deprecation_of_a_function_is_part_of_the_namespace() {
    let cache = shared();
    let plain = ExpressionLanguage::with_cache(cache.clone());
    let mut deprecated = ExpressionLanguage::with_cache(cache.clone());
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = seen.clone();
    deprecated
        .set_deprecation_handler(Arc::new(move |m: &str| {
            sink.lock().unwrap().push(m.to_owned())
        }))
        .unwrap();
    deprecated
        .add_function(
            ExpressionFunction::simple("old", |_| Ok(Value::Int(1)))
                .deprecate("old() is deprecated"),
        )
        .unwrap();
    let mut plain = plain;
    plain
        .add_function(ExpressionFunction::simple("old", |_| Ok(Value::Int(1))))
        .unwrap();

    plain.evaluate("old()", &Values::new()).unwrap();
    deprecated.evaluate("old()", &Values::new()).unwrap();
    assert_eq!(seen.lock().unwrap().as_slice(), ["old() is deprecated"]);
}

#[test]
fn flags_and_names_are_part_of_the_key() {
    let el = ExpressionLanguage::new();
    el.parse("a + 1", &["a".into()], 0).unwrap();
    // the same text with other names must be validated again
    assert!(el.parse("a + 1", &[], 0).is_err());
    assert!(el.parse("a + 1", &[], IGNORE_UNKNOWN_VARIABLES).is_ok());
    assert!(el.parse("a + 1", &[], 0).is_err());
}

#[test]
fn identical_configuration_still_shares_the_cache() {
    let cache = shared();
    let a = ExpressionLanguage::with_cache(cache.clone());
    let b = ExpressionLanguage::with_cache(cache.clone());
    a.evaluate("1 + 2", &Values::new()).unwrap();
    b.evaluate("1 + 2", &Values::new()).unwrap();
    assert_eq!(cache.len(), 1);
    assert_eq!(a.cache_namespace(), b.cache_namespace());
}
