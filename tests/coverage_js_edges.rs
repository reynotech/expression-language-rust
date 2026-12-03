//! JavaScript dialect edge found by running ~98,000 operand pairs through Node 24:
//! U+0085 (NEL) is Unicode white space but not ECMAScript white space.

use expression_language::*;

/// Node: `Number("\u00851")` is `NaN`, so `a - 0` is `NaN`.
#[test]
fn next_line_is_not_trimmed_when_converting_to_a_number() {
    let mut el = ExpressionLanguage::new();
    el.set_dialect(Dialect::Js).unwrap();
    let mut values = Values::new();
    values.insert("a".into(), Value::String("\u{85}1".into()));
    match el.evaluate("a - 0", &values).unwrap() {
        Value::Float(f) => assert!(f.is_nan(), "{f}"),
        other => panic!("expected NaN, got {other:?}"),
    }
}

/// The other characters ECMAScript trims (or does not) agree with Node.
#[test]
fn the_other_white_space_characters_follow_ecmascript() {
    let mut el = ExpressionLanguage::new();
    el.set_dialect(Dialect::Js).unwrap();
    for (text, number) in [
        ("\n1\t", Some(1)),
        ("\u{a0}1\u{2028}", Some(1)),
        ("\u{feff}1", Some(1)),
        ("\u{180e}1", None),
    ] {
        let mut values = Values::new();
        values.insert("a".into(), Value::String(text.into()));
        match (el.evaluate("a - 0", &values).unwrap(), number) {
            (Value::Int(i), Some(n)) => assert_eq!(i, n, "{text:?}"),
            (Value::Float(f), None) => assert!(f.is_nan(), "{text:?}: {f}"),
            (got, _) => panic!("{text:?}: {got:?}"),
        }
    }
}
