#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]
use expression_language::*;

fn ev(expr: &str) -> Result<Value> {
    ExpressionLanguage::new().evaluate(expr, &Values::new())
}

#[test]
fn basics() {
    assert_eq!(ev("1 + 2 * 3").unwrap(), Value::Int(7));
    assert_eq!(ev("2 ** 3 ** 2").unwrap(), Value::Int(512));
    assert_eq!(ev("7 / 2").unwrap(), Value::Float(3.5));
    assert_eq!(ev("'a' ~ 'b'").unwrap(), Value::String("ab".into()));
    assert_eq!(ev("[1, 2, 3][1]").unwrap(), Value::Int(2));
    assert_eq!(ev("{a: 1}.a").unwrap_err().kind(), "RuntimeException");
    assert_eq!(ev("1 in [1, 2]").unwrap(), Value::Bool(true));
    assert_eq!(ev("'abc' matches '/^a/'").unwrap(), Value::Int(1));
    assert_eq!(
        ev("1..3").unwrap(),
        Value::list([1.into(), 2.into(), 3.into()])
    );
    assert_eq!(ev("min(3, 1, 2)").unwrap(), Value::Int(1));
    assert_eq!(ev("null ?? 5").unwrap(), Value::Int(5));
    assert_eq!(ev("1 ?: 2").unwrap(), Value::Int(1));
}

#[test]
fn compile_and_errors() {
    let el = ExpressionLanguage::new();
    assert_eq!(el.compile("a + 1", &["a".into()]).unwrap(), "($a + 1)");
    let e = el.evaluate("a + 1", &Values::new()).unwrap_err();
    assert_eq!(
        e.message(),
        "Variable \"a\" is not valid around position 1 for expression `a + 1`."
    );
    assert_eq!(ev("1 / 0").unwrap_err().message(), "Division by zero.");
}

#[test]
fn objects() {
    let el = ExpressionLanguage::new();
    let mut v = Values::new();
    v.insert(
        "o".into(),
        DynObject::new("Foo")
            .property("bar", 3)
            .method("add", |a| Ok(Value::Int(a[0].as_int().unwrap() + 1)))
            .into_value(),
    );
    assert_eq!(el.evaluate("o.bar", &v).unwrap(), Value::Int(3));
    assert_eq!(el.evaluate("o.add(4)", &v).unwrap(), Value::Int(5));
    assert_eq!(el.evaluate("o?.bar", &v).unwrap(), Value::Int(3));
    assert_eq!(
        el.evaluate("o.missing ?? 'x'", &v).unwrap(),
        Value::String("x".into())
    );
}
