//! Literal port of the TypeScript `compiler.test.ts` (the TS tests are the
//! source of truth). Test names encode the describe/test path.
//!
//! Translation notes:
//! * JS number `42` is `Value::Int(42)`, `[1, 2, 3]` is `Value::list`, the JS
//!   object `{ key: 'value' }` is `Value::hash`.
//! * TS `repr(value, isIdentifier)` has no second parameter in Rust.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]
#![allow(non_snake_case)]

use expression_language::{Compiler, Dialect, ExpressionFunction, Functions, Value};

#[test]
fn compiler__should_retrieve_the_correct_function() {
    let mut functions = Functions::with_dialect(Dialect::Js);
    functions.insert(
        "testFunction".to_string(),
        ExpressionFunction::new(
            "testFunction",
            |_| "test".to_string(),
            |_, _| Ok(Value::String("test".into())),
        ),
    );
    let fn_compiler = Compiler::new(&functions);
    // `toBe` is identity
    assert!(std::ptr::eq(
        fn_compiler.get_function("testFunction").unwrap(),
        functions.get("testFunction").unwrap()
    ));
}

#[test]
fn compiler__should_retrieve_the_current_source_code() {
    let functions = Functions::with_dialect(Dialect::Js);
    let mut compiler = Compiler::new(&functions);
    assert_eq!(compiler.source(), "");
    compiler.raw("some code");
    assert_eq!(compiler.source(), "some code");
}

#[test]
fn compiler__should_reset_the_current_source() {
    let functions = Functions::with_dialect(Dialect::Js);
    let mut compiler = Compiler::new(&functions);
    compiler.raw("some code");
    assert_eq!(compiler.source(), "some code");
    compiler.reset();
    assert_eq!(compiler.source(), "");
}

#[test]
fn compiler__raw_should_append_a_raw_string_to_the_source() {
    let functions = Functions::with_dialect(Dialect::Js);
    let mut compiler = Compiler::new(&functions);
    compiler.raw("code snippet");
    assert_eq!(compiler.source(), "code snippet");
}

#[test]
fn compiler__string_should_append_a_quoted_string_with_escaped_characters() {
    let functions = Functions::with_dialect(Dialect::Js);
    let mut compiler = Compiler::new(&functions);
    compiler.string("example \"text\"");
    assert_eq!(compiler.source(), "\"example \\\"text\\\"\"");
}

#[test]
fn compiler__repr_should_handle_various_value_types_correctly() {
    let functions = Functions::with_dialect(Dialect::Js);
    let mut compiler = Compiler::new(&functions);

    compiler.repr(&Value::Int(42));
    assert_eq!(compiler.source(), "42");

    compiler.reset().repr(&Value::Bool(true));
    assert_eq!(compiler.source(), "true");

    compiler.reset().repr(&Value::Null);
    assert_eq!(compiler.source(), "null");

    compiler.reset().repr(&Value::String("text".into()));
    assert_eq!(compiler.source(), "\"text\"");

    compiler
        .reset()
        .repr(&Value::list([Value::Int(1), Value::Int(2), Value::Int(3)]));
    assert_eq!(compiler.source(), "[1, 2, 3]");

    compiler
        .reset()
        .repr(&Value::hash([("key", Value::String("value".into()))]));
    assert_eq!(compiler.source(), "{\"key\":\"value\"}");
}

#[test]
fn compiler__repr_should_output_raw_value_when_isidentifier_is_true() {
    // `repr(value, true)`: the `isIdentifier` flag is `repr_with`'s second argument.
    let functions = Functions::with_dialect(Dialect::Js);
    let mut compiler = Compiler::new(&functions);
    compiler.repr_with(&Value::String("foo".into()), true);
    assert_eq!(compiler.source(), "foo");
    compiler
        .reset()
        .repr_with(&Value::String("bar".into()), true);
    assert_eq!(compiler.source(), "bar");
    compiler.reset().repr_with(&Value::Int(123), true);
    assert_eq!(compiler.source(), "123");
}
