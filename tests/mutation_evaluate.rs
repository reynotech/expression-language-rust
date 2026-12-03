//! Survivors of `cargo mutants --file src/evaluate.rs`. JavaScript results
//! recorded from Node 24, PHP results from PHP 8.5.

use expression_language::policy::AccessPolicy;
use expression_language::*;

fn instance(dialect: Dialect) -> ExpressionLanguage {
    let mut el = ExpressionLanguage::new();
    el.set_dialect(dialect).unwrap();
    el
}

fn values() -> Values {
    let mut values = Values::new();
    values.insert("s".into(), Value::from("abc"));
    values.insert("emoji".into(), Value::from("\u{1F600}"));
    values.insert(
        "list".into(),
        Value::list([Value::Int(1), Value::Int(2), Value::Int(3)]),
    );
    values
}

fn check(dialect: Dialect, cases: &[(&str, Value)]) {
    let el = instance(dialect);
    for (expression, want) in cases {
        let got = el
            .evaluate(*expression, &values())
            .unwrap_or_else(|e| panic!("{dialect:?} {expression}: {e}"));
        assert_eq!(&got, want, "{dialect:?} {expression}");
    }
}

/// `||` and `&&` return an operand in JavaScript, `xor` a boolean.
#[test]
fn javascript_logical_operators_return_operands() {
    let s = |t: &str| Value::from(t);
    check(
        Dialect::Js,
        &[
            ("'a' || 'b'", s("a")),
            ("0 || 'b'", s("b")),
            ("'a' or 'b'", s("a")),
            ("'a' && 'b'", s("b")),
            ("0 && 'b'", Value::Int(0)),
            ("'a' and 'b'", s("b")),
            // an array is truthy in JavaScript and falsy in PHP when empty
            ("[] xor 0", Value::Bool(true)),
            ("'0' xor 0", Value::Bool(true)),
        ],
    );
}

#[test]
fn only_in_takes_the_range_shortcut() {
    check(
        Dialect::Php,
        &[
            ("[1, 2] == 1..2", Value::Bool(true)),
            ("[1, 2] != 1..2", Value::Bool(false)),
            ("[1, 2] === 1..2", Value::Bool(true)),
        ],
    );
}

#[test]
fn coalesced_string_offsets_per_dialect() {
    let s = |t: &str| Value::from(t);
    check(
        Dialect::Php,
        &[
            ("s[0] ?? 'x'", s("a")),
            ("s[2] ?? 'x'", s("c")),
            ("s[3] ?? 'x'", s("x")),
            ("s[-1] ?? 'x'", s("c")),
            ("s[-3] ?? 'x'", s("a")),
            ("s[-4] ?? 'x'", s("x")),
        ],
    );
    check(
        Dialect::Js,
        &[
            ("s[1] ?? 'x'", s("b")),
            ("s['1'] ?? 'x'", s("b")),
            ("s['01'] ?? 'x'", s("x")),
            ("s[1.0] ?? 'x'", s("b")),
            ("s[1.5] ?? 'x'", s("x")),
            ("s[-1] ?? 'x'", s("x")),
            ("s[3] ?? 'x'", s("x")),
            ("s['y'] ?? 'x'", s("x")),
            ("s['length'] ?? 'x'", Value::Int(3)),
        ],
    );
}

#[test]
fn javascript_properties_of_strings_and_arrays() {
    let s = |t: &str| Value::from(t);
    check(
        Dialect::Js,
        &[
            ("s.length ?? 'x'", Value::Int(3)),
            ("emoji.length ?? 'x'", Value::Int(2)),
            ("s.y ?? 'x'", s("x")),
            ("list.length", Value::Int(3)),
            ("list.y ?? 'x'", s("x")),
            ("{a: 1}.length ?? 'x'", s("x")),
            ("{a: 1}.a", Value::Int(1)),
            ("{length: 7}.length", Value::Int(7)),
        ],
    );
}

/// A rule on a dotted path sees through nested properties and constant keys.
#[test]
fn policy_paths_cross_properties_and_constant_keys() {
    let secret = DynObject::new("Profile")
        .property("secret", "s")
        .property("name", "n")
        .into_value();
    let user = DynObject::new("User")
        .property("profile", secret.clone())
        .into_value();
    let mut values = Values::new();
    values.insert("user".into(), user);
    values.insert("users".into(), Value::list([secret]));
    for (pattern, expression) in [
        ("user.profile.secret", "user.profile.secret"),
        ("users.0.secret", "users[0].secret"),
    ] {
        let policy = AccessPolicy::allow_all().deny_property(pattern);
        let el = ExpressionLanguage::builder()
            .policy(policy)
            .build()
            .unwrap();
        let error = el.evaluate(expression, &values).unwrap_err();
        assert!(
            matches!(&error, Error::AccessDenied { name, .. } if name == pattern),
            "{expression}: {error:?}"
        );
    }
}

fn smallest_total_size(expression: &str, values: &Values) -> usize {
    let (mut low, mut high) = (0, 1 << 20);
    while low < high {
        let middle = (low + high) / 2;
        let mut limits = ExecutionLimits::unlimited();
        limits.max_total_size = Some(middle);
        let mut el = ExpressionLanguage::new();
        el.set_limits(limits).unwrap();
        if el.evaluate(expression, values).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

/// `?:` and `??` hand on a value their operand already paid for: it is not
/// counted a second time.
#[test]
fn values_passed_through_are_measured_once() {
    let mut values = Values::new();
    values.insert("big".into(), Value::from("x".repeat(1000)));
    values.insert("yes".into(), Value::Bool(true));
    values.insert("nil".into(), Value::Null);
    let big = smallest_total_size("big", &values);
    assert!(big >= 1000);
    for (expression, condition) in [("yes ? big : 0", "yes"), ("nil ?? big", "nil")] {
        assert_eq!(
            smallest_total_size(expression, &values),
            big + smallest_total_size(condition, &values),
            "{expression}"
        );
    }
}
