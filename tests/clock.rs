//! The wall clock is injectable (needed on `wasm32-unknown-unknown`, which
//! has no system clock). The source can be set once per process, so this
//! file holds a single test.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::providers::DateProvider;
use expression_language::*;

#[test]
fn injected_time_source_drives_time_functions() {
    clock::set_time_source(|| 1_700_000_000_123.0).unwrap();
    assert!(
        clock::set_time_source(|| 0.0).is_err(),
        "can only be set once"
    );

    assert_eq!(clock::now_millis().unwrap(), 1_700_000_000_123);
    assert_eq!(clock::now_seconds().unwrap(), 1_700_000_000);

    let el = ExpressionLanguage::with_providers(&[&DateProvider]).unwrap();
    let none = Values::new();
    assert_eq!(
        el.evaluate("time()", &none).unwrap(),
        Value::Int(1_700_000_000)
    );
    // 2023-11-14 22:13:20 UTC
    assert_eq!(
        el.evaluate("date('Y-m-d H:i:s')", &none).unwrap(),
        Value::String("2023-11-14 22:13:20".into())
    );
    assert_eq!(
        el.evaluate("strtotime('+1 day')", &none).unwrap(),
        Value::Int(1_700_000_000 + 86_400)
    );

    let js = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(
        js.evaluate("now()", &none).unwrap(),
        Value::Int(1_700_000_000_123)
    );
}
