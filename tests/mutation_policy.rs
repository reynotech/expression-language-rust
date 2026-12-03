//! Every rule set of `AccessPolicy`, one builder at a time (coverage gaps and
//! survivors of `cargo mutants --file src/policy.rs`).

use expression_language::*;
use std::sync::{Arc, Mutex};

fn allowed(policy: &AccessPolicy, kind: AccessKind, name: &str) -> bool {
    match kind {
        AccessKind::Function => policy.is_function_allowed(name),
        AccessKind::Constant => policy.is_constant_allowed(name),
        AccessKind::Property => policy.is_property_allowed(name, None),
        AccessKind::Method => policy.is_method_allowed(name, None),
        _ => unreachable!("new access kind"),
    }
}

const KINDS: [AccessKind; 4] = [
    AccessKind::Function,
    AccessKind::Constant,
    AccessKind::Property,
    AccessKind::Method,
];

#[test]
fn kinds_are_named() {
    let names: Vec<String> = KINDS.iter().map(ToString::to_string).collect();
    assert_eq!(names, ["function", "constant", "property", "method"]);
}

/// Each plural builder and default setter affects its own rule set only.
#[test]
fn plural_builders_and_defaults_touch_their_own_rule_set() {
    type Build = fn() -> AccessPolicy;
    let denies: [(AccessKind, Build, Build); 4] = [
        (
            AccessKind::Function,
            || AccessPolicy::allow_all().deny_functions(["a", "b*"]),
            || AccessPolicy::allow_all().default_functions(false),
        ),
        (
            AccessKind::Constant,
            || AccessPolicy::allow_all().deny_constants(["a", "b*"]),
            || AccessPolicy::allow_all().default_constants(false),
        ),
        (
            AccessKind::Property,
            || AccessPolicy::allow_all().deny_properties(["a", "b*"]),
            || AccessPolicy::allow_all().default_properties(false),
        ),
        (
            AccessKind::Method,
            || AccessPolicy::allow_all().deny_methods(["a", "b*"]),
            || AccessPolicy::allow_all().default_methods(false),
        ),
    ];
    for (kind, deny, closed) in denies {
        for other in KINDS {
            let own = kind == other;
            assert_eq!(allowed(&deny(), other, "a"), !own, "{kind}/{other}");
            assert_eq!(allowed(&deny(), other, "bee"), !own, "{kind}/{other}");
            assert!(allowed(&deny(), other, "c"), "{kind}/{other}");
            assert_eq!(allowed(&closed(), other, "c"), !own, "{kind}/{other}");
        }
        assert!(!deny().is_unrestricted(), "{kind}");
        assert!(!closed().is_unrestricted(), "{kind}");
    }
    assert!(AccessPolicy::allow_all().is_unrestricted());
    assert!(AccessPolicy::allow_all()
        .allow_function("x")
        .is_unrestricted());
    assert!(!AccessPolicy::deny_all().is_unrestricted());
}

#[test]
fn deny_all_is_opened_by_the_plural_allows() {
    let policy = AccessPolicy::deny_all()
        .allow_functions(["f"])
        .allow_constants(["C"])
        .allow_properties(["p"])
        .allow_methods(["m"]);
    for (kind, name) in KINDS.into_iter().zip(["f", "C", "p", "m"]) {
        assert!(allowed(&policy, kind, name), "{kind}");
        assert!(!allowed(&policy, kind, "other"), "{kind}");
    }
}

/// A policy restricting a single kind is still enforced by the evaluator.
#[test]
fn the_evaluator_enforces_a_policy_that_restricts_one_kind_only() {
    let object = DynObject::new("User")
        .property("name", "ann")
        .method("hello", |_| Ok(Value::from("hi")))
        .into_value();
    let mut values = Values::new();
    values.insert("u".into(), object);
    let cases = [
        (
            AccessPolicy::allow_all().deny_function("max"),
            "max(1, 2)",
            AccessKind::Function,
        ),
        (
            AccessPolicy::allow_all().deny_constant("PHP_INT_MAX"),
            "constant('PHP_INT_MAX')",
            AccessKind::Constant,
        ),
        (
            AccessPolicy::allow_all().deny_property("name"),
            "u.name",
            AccessKind::Property,
        ),
        (
            AccessPolicy::allow_all().deny_method("hello"),
            "u.hello()",
            AccessKind::Method,
        ),
    ];
    for (policy, expression, kind) in cases {
        let el = ExpressionLanguage::builder()
            .policy(policy)
            .build()
            .unwrap();
        match el.evaluate(expression, &values) {
            Err(Error::AccessDenied { kind: got, .. }) => assert_eq!(got, kind, "{expression}"),
            other => panic!("{expression}: {other:?}"),
        }
    }
}

/// A trailing `*` also matches the empty run.
#[test]
fn a_trailing_star_matches_nothing_too() {
    let policy = AccessPolicy::deny_all().allow_function("max**");
    assert!(policy.is_function_allowed("max"));
    assert!(policy.is_function_allowed("maximum"));
    assert!(!policy.is_function_allowed("ma"));
}

/// The function rules change what parsing accepts, so instances with different
/// rules must not share parsed trees.
#[test]
fn function_rules_namespace_the_shared_parse_cache() {
    let cache: Arc<dyn ExpressionCache> = Arc::new(Mutex::new(ArrayCache::new()));
    let build = |policy: AccessPolicy| {
        ExpressionLanguage::builder()
            .cache(cache.clone())
            .policy(policy)
            .build()
            .unwrap()
    };
    let open = build(AccessPolicy::allow_all());
    let closed = build(AccessPolicy::allow_all().deny_function("max"));
    open.parse("max(1, 2)", &[], 0).unwrap();
    assert!(matches!(
        closed.parse("max(1, 2)", &[], 0),
        Err(Error::AccessDenied {
            kind: AccessKind::Function,
            ..
        })
    ));
}

/// JavaScript dialect: an object is equal to itself and to nothing else.
#[test]
fn js_objects_are_equal_only_to_themselves() {
    let mut el = ExpressionLanguage::new();
    el.set_dialect(Dialect::Js).unwrap();
    let object = DynObject::new("User").into_value();
    let mut values = Values::new();
    values.insert("a".into(), object.clone());
    values.insert("same".into(), object);
    values.insert("other".into(), DynObject::new("User").into_value());
    for (expression, want) in [
        ("a == a", true),
        ("a == same", true),
        ("a != same", false),
        ("a == other", false),
    ] {
        let got = el.evaluate(expression, &values).unwrap();
        assert_eq!(got, Value::Bool(want), "{expression}");
    }
}
