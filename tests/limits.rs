//! Resource limits, budgets, cancellation and access policies.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::policy::{AccessKind, AccessPolicy};
use expression_language::providers::{ArrayProvider, StringProvider};
use expression_language::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn build(dialect: Dialect, limits: ExecutionLimits) -> ExpressionLanguage {
    ExpressionLanguage::builder()
        .dialect(dialect)
        .limits(limits)
        .provider(&StringProvider)
        .provider(&ArrayProvider)
        .build()
        .unwrap()
}

fn php(limits: ExecutionLimits) -> ExpressionLanguage {
    build(Dialect::Php, limits)
}

fn js(limits: ExecutionLimits) -> ExpressionLanguage {
    build(Dialect::Js, limits)
}

fn none() -> Values {
    Values::new()
}

/// The limit an expression ran into.
fn exceeded(result: Result<Value>) -> LimitExceeded {
    match result {
        Err(Error::Limit(e)) => e,
        other => panic!("expected a limit error, got {other:?}"),
    }
}

fn kind_of(result: Result<Value>) -> LimitKind {
    exceeded(result).limit
}

fn user() -> Value {
    DynObject::new("User")
        .property("name", "ann")
        .property("password", "secret")
        .property("age", 31)
        .method("greet", |_| Ok(Value::from("hi")))
        .method("delete", |_| Ok(Value::Bool(true)))
        .into_value()
}

fn vars(pairs: &[(&str, Value)]) -> Values {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

// ---------------------------------------------------------------------------
// the error types
// ---------------------------------------------------------------------------

#[test]
fn limit_error_formatting() {
    let e = Error::Limit(LimitExceeded {
        limit: LimitKind::MaxOperations,
        max: 10_000,
        observed: None,
    });
    assert_eq!(
        e.to_string(),
        "Execution limit exceeded: max_operations (10000)"
    );
    assert_eq!(e.kind(), "LimitExceeded");
    assert_eq!(e.message(), "Execution limit exceeded.");
    assert_eq!(LimitKind::MaxTotalSize.to_string(), "max_total_size");
}

#[test]
fn cancelled_and_access_denied_formatting() {
    assert_eq!(Error::Cancelled.kind(), "Cancelled");
    assert_eq!(Error::Cancelled.to_string(), "Evaluation cancelled.");
    let e = Error::AccessDenied {
        kind: AccessKind::Property,
        name: "user.password".into(),
    };
    assert_eq!(e.kind(), "AccessDenied");
    assert_eq!(e.message(), "Access denied.");
    assert_eq!(
        e.to_string(),
        "Access to the property \"user.password\" is denied."
    );
}

#[test]
fn the_limit_carries_what_was_observed() {
    let e = exceeded(
        php(ExecutionLimits::default().with_max_array_size(2)).evaluate("[1, 2, 3]", &none()),
    );
    assert_eq!(e.limit, LimitKind::MaxArraySize);
    assert_eq!(e.max, 2);
    assert_eq!(e.observed, Some(3));
}

// ---------------------------------------------------------------------------
// profiles and defaults
// ---------------------------------------------------------------------------

#[test]
fn the_default_profile_is_todays_behaviour() {
    let l = ExecutionLimits::default();
    assert_eq!(l.max_range_length, Some(1_000_000));
    // nothing else is limited
    assert_eq!(l.max_expression_length, None);
    assert_eq!(l.max_tokens, None);
    assert_eq!(l.max_ast_depth, None);
    assert_eq!(l.max_ast_nodes, None);
    assert_eq!(l.max_eval_depth, None);
    assert_eq!(l.max_operations, None);
    assert_eq!(l.max_function_calls, None);
    assert_eq!(l.max_property_accesses, None);
    assert_eq!(l.max_method_calls, None);
    assert_eq!(l.max_array_size, None);
    assert_eq!(l.max_string_length, None);
    assert_eq!(l.max_total_size, None);
    assert_eq!(l.max_regex_pattern_length, None);
    assert_eq!(l.max_regex_compiled_size, None);
    assert_eq!(l.max_regex_dfa_size, None);
    assert_eq!(l.max_regex_cache_entries, None);
    assert_eq!(l.max_deserialized_size, None);
    assert_eq!(l.max_deserialized_nodes, None);
    assert_eq!(l.cache_capacity, None);
    assert!(l.cancellation.is_none());
}

#[test]
fn unlimited_has_no_limit_at_all() {
    let l = ExecutionLimits::unlimited();
    assert_eq!(l.max_range_length, None);
    assert_eq!(l.max_operations, None);
    // 1,000,001 elements: over the default cap
    let el = php(l);
    assert_eq!(
        el.evaluate("count(1..1000001)", &none()).unwrap(),
        Value::Int(1_000_001)
    );
}

#[test]
fn untrusted_sets_every_limit() {
    let l = ExecutionLimits::untrusted();
    assert!(l.max_expression_length.is_some());
    assert!(l.max_tokens.is_some());
    assert!(l.max_ast_depth.is_some());
    assert!(l.max_ast_nodes.is_some());
    assert!(l.max_eval_depth.is_some());
    assert!(l.max_operations.is_some());
    assert!(l.max_function_calls.is_some());
    assert!(l.max_property_accesses.is_some());
    assert!(l.max_method_calls.is_some());
    assert!(l.max_array_size.is_some());
    assert!(l.max_string_length.is_some());
    assert!(l.max_range_length.is_some());
    assert!(l.max_total_size.is_some());
    assert!(l.max_regex_pattern_length.is_some());
    assert!(l.max_regex_compiled_size.is_some());
    assert!(l.max_regex_dfa_size.is_some());
    assert!(l.max_regex_cache_entries.is_some());
    assert!(l.max_deserialized_size.is_some());
    assert!(l.max_deserialized_nodes.is_some());
    assert!(l.cache_capacity.is_some());
}

#[test]
fn setters_take_a_value_or_an_option() {
    let l = ExecutionLimits::untrusted()
        .with_max_operations(5)
        .with_max_string_length(None);
    assert_eq!(l.max_operations, Some(5));
    assert_eq!(l.max_string_length, None);
}

#[test]
fn the_default_limits_keep_the_nesting_cap_of_256() {
    for el in [
        php(ExecutionLimits::default()),
        js(ExecutionLimits::default()),
    ] {
        let deep = format!("{}1{}", "(".repeat(300), ")".repeat(300));
        match el.evaluate(deep, &none()).unwrap_err() {
            Error::Syntax(m) => assert!(m.contains("nested too deeply"), "{m}"),
            other => panic!("{other:?}"),
        }
        // and unlimited() keeps it
        let el = ExpressionLanguage::builder()
            .limits(ExecutionLimits::unlimited())
            .build()
            .unwrap();
        let deep = format!("{}1{}", "(".repeat(300), ")".repeat(300));
        assert!(matches!(el.evaluate(deep, &none()), Err(Error::Syntax(_))));
    }
}

#[test]
fn the_default_limits_keep_the_range_cap_and_its_error() {
    let php_err = php(ExecutionLimits::default())
        .evaluate("1..1000001", &none())
        .unwrap_err();
    assert_eq!(
        php_err,
        Error::Value(
            "The range has 1000001 elements, more than the 1000000 this implementation allows"
                .into()
        )
    );
    let js_err = js(ExecutionLimits::default())
        .evaluate("1..1000001", &none())
        .unwrap_err();
    assert!(matches!(js_err, Error::Value(m) if m.contains("the maximum is 1000000")));
    // 1,000,000 elements are fine
    assert_eq!(
        php(ExecutionLimits::default())
            .evaluate("count(1..1000000)", &none())
            .unwrap(),
        Value::Int(1_000_000)
    );
}

// ---------------------------------------------------------------------------
// parse-time limits, both dialects
// ---------------------------------------------------------------------------

#[test]
fn max_expression_length() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(
            dialect,
            ExecutionLimits::default().with_max_expression_length(10),
        );
        assert!(el.evaluate("1 + 2", &none()).is_ok());
        let e = exceeded(el.evaluate("1 + 2 + 3 + 4", &none()));
        assert_eq!(e.limit, LimitKind::MaxExpressionLength);
        assert_eq!((e.max, e.observed), (10, Some(13)));
        // lint, parse and compile too
        assert!(matches!(
            el.lint("1 + 2 + 3 + 4", &[], 0),
            Err(Error::Limit(_))
        ));
        assert!(matches!(
            el.parse("1 + 2 + 3 + 4", &[], 0),
            Err(Error::Limit(_))
        ));
        assert!(matches!(
            el.compile("1 + 2 + 3 + 4", &[]),
            Err(Error::Limit(_))
        ));
    }
}

#[test]
fn max_tokens() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::default().with_max_tokens(5));
        assert!(el.evaluate("1 + 2 + 3", &none()).is_ok());
        assert_eq!(
            kind_of(el.evaluate("1 + 2 + 3 + 4", &none())),
            LimitKind::MaxTokens
        );
    }
}

#[test]
fn max_ast_depth() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::default().with_max_ast_depth(8));
        assert!(el.evaluate("1 + 2 + 3", &none()).is_ok());
        let nested = format!("{}1", "-".repeat(20));
        assert_eq!(
            kind_of(el.evaluate(nested, &none())),
            LimitKind::MaxAstDepth
        );
        let parens = format!("{}1{}", "(".repeat(20), ")".repeat(20));
        assert_eq!(
            kind_of(el.evaluate(parens, &none())),
            LimitKind::MaxAstDepth
        );
        // a limit above the parser's own cap changes nothing
        let el = build(
            dialect,
            ExecutionLimits::default().with_max_ast_depth(10_000),
        );
        let deep = format!("{}1{}", "(".repeat(300), ")".repeat(300));
        assert!(matches!(el.evaluate(deep, &none()), Err(Error::Syntax(_))));
    }
}

#[test]
fn max_ast_nodes() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::default().with_max_ast_nodes(5));
        assert!(el.evaluate("1 + 2 + 3", &none()).is_ok()); // 5 nodes
        assert_eq!(
            kind_of(el.evaluate("1 + 2 + 3 + 4", &none())),
            LimitKind::MaxAstNodes
        );
    }
}

#[test]
fn parse_limits_apply_to_the_standalone_lexer_and_parser() {
    let limits = ExecutionLimits::default().with_max_tokens(2);
    assert!(Lexer::with_limits(&limits).tokenize("1 + 2").is_err());
    assert!(Lexer::with_dialect(Dialect::Js)
        .limited_by(&limits)
        .tokenize("1 + 2")
        .is_err());
    let parser = Parser::new(Vec::<String>::new())
        .with_limits(&ExecutionLimits::default().with_max_ast_depth(2));
    let tokens = Lexer::new().tokenize("-(-(-1))").unwrap();
    assert!(matches!(parser.parse(tokens, &[], 0), Err(Error::Limit(_))));
}

#[test]
fn parse_limits_are_part_of_the_cache_namespace() {
    let cache: Arc<dyn ExpressionCache> = Arc::new(std::sync::Mutex::new(ArrayCache::new()));
    let strict = ExpressionLanguage::builder()
        .cache(cache.clone())
        .limits(ExecutionLimits::default().with_max_tokens(3))
        .build()
        .unwrap();
    let lax = ExpressionLanguage::builder()
        .cache(cache.clone())
        .build()
        .unwrap();
    assert_ne!(strict.cache_namespace(), lax.cache_namespace());
    // the lax instance caches the long expression; the strict one must not see it
    assert!(lax.evaluate("1 + 2 + 3 + 4", &none()).is_ok());
    assert!(strict.evaluate("1 + 2 + 3 + 4", &none()).is_err());
    // evaluation-only limits do not change the namespace
    let busy = ExpressionLanguage::builder()
        .cache(cache)
        .limits(ExecutionLimits::default().with_max_operations(7))
        .build()
        .unwrap();
    assert_eq!(busy.cache_namespace(), lax.cache_namespace());
}

#[test]
fn trees_that_were_not_parsed_here_are_checked_too() {
    let big = ExpressionLanguage::new()
        .parse("1 + 2 + 3 + 4", &[], 0)
        .unwrap();
    let el = php(ExecutionLimits::default().with_max_ast_nodes(5));
    assert_eq!(kind_of(el.evaluate(big, &none())), LimitKind::MaxAstNodes);
}

// ---------------------------------------------------------------------------
// evaluation limits
// ---------------------------------------------------------------------------

#[test]
fn max_operations() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::default().with_max_operations(5));
        assert!(el.evaluate("1 + 2 * 3", &none()).is_ok()); // 5 nodes
        let e = exceeded(
            el.evaluate("1 + 2 + 3", &none())
                .and_then(|_| el.evaluate("1 + 2 * 3 + 4", &none())),
        );
        assert_eq!(e.limit, LimitKind::MaxOperations);
        assert_eq!(e.max, 5);
    }
}

#[test]
fn max_eval_depth() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::default().with_max_eval_depth(4));
        assert!(el.evaluate("-(-1)", &none()).is_ok());
        assert_eq!(
            kind_of(el.evaluate("-(-(-(-(-(-1)))))", &none())),
            LimitKind::MaxEvalDepth
        );
    }
}

#[test]
fn max_eval_depth_bounds_hand_built_trees() {
    let mut node = Node::constant(1);
    for _ in 0..200 {
        node = Node::unary("-", node);
    }
    let el = ExpressionLanguage::new();
    let limits = ExecutionLimits::default().with_max_eval_depth(50);
    let budget = Budget::new(&limits);
    let values = none();
    let policy = AccessPolicy::allow_all();
    let ctx = EvalContext::new(el.functions(), &values, &budget, &policy);
    assert_eq!(kind_of(node.evaluate_with(&ctx)), LimitKind::MaxEvalDepth);
}

#[test]
fn max_function_calls() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(
            dialect,
            ExecutionLimits::default().with_max_function_calls(2),
        );
        assert!(el.evaluate("max(1, 2) + min(3, 4)", &none()).is_ok());
        assert_eq!(
            kind_of(el.evaluate("max(1, 2) + min(3, 4) + max(5, 6)", &none())),
            LimitKind::MaxFunctionCalls
        );
    }
}

#[test]
fn max_property_accesses() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(
            dialect,
            ExecutionLimits::default().with_max_property_accesses(2),
        );
        let v = vars(&[("u", user())]);
        assert!(el.evaluate("u.age + u.age", &v).is_ok());
        assert_eq!(
            kind_of(el.evaluate("u.age + u.age + u.age", &v)),
            LimitKind::MaxPropertyAccesses
        );
    }
}

#[test]
fn max_method_calls() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::default().with_max_method_calls(1));
        let v = vars(&[("u", user())]);
        assert!(el.evaluate("u.greet()", &v).is_ok());
        assert_eq!(
            kind_of(el.evaluate("u.greet() ~ u.greet()", &v)),
            LimitKind::MaxMethodCalls
        );
    }
}

#[test]
fn max_array_size() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::default().with_max_array_size(3));
        assert!(el.evaluate("[1, 2, 3]", &none()).is_ok());
        assert_eq!(
            kind_of(el.evaluate("[1, 2, 3, 4]", &none())),
            LimitKind::MaxArraySize
        );
        assert_eq!(
            kind_of(el.evaluate("{a: 1, b: 2, c: 3, d: 4}", &none())),
            LimitKind::MaxArraySize
        );
        assert_eq!(
            kind_of(el.evaluate("1..4", &none())),
            LimitKind::MaxArraySize
        );
        assert!(el.evaluate("1..3", &none()).is_ok());
    }
}

#[test]
fn max_array_size_checks_the_variables_read() {
    let el = php(ExecutionLimits::default().with_max_array_size(3));
    let v = vars(&[("big", Value::list((0..10).map(Value::Int)))]);
    assert_eq!(
        kind_of(el.evaluate("count(big)", &v)),
        LimitKind::MaxArraySize
    );
    // indexing borrows the array instead of copying it
    assert_eq!(el.evaluate("big[4]", &v).unwrap(), Value::Int(4));
}

#[test]
fn max_string_length() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(
            dialect,
            ExecutionLimits::default().with_max_string_length(10),
        );
        assert_eq!(
            el.evaluate("'abc' ~ 'def'", &none()).unwrap(),
            Value::from("abcdef")
        );
        let e = exceeded(el.evaluate("'abcdef' ~ 'ghijkl'", &none()));
        assert_eq!(e.limit, LimitKind::MaxStringLength);
        assert_eq!(e.observed, Some(12));
        // a variable bigger than the limit
        let v = vars(&[("s", Value::from("x".repeat(11)))]);
        assert_eq!(kind_of(el.evaluate("s", &v)), LimitKind::MaxStringLength);
    }
    let el = js(ExecutionLimits::default().with_max_string_length(10));
    assert_eq!(
        kind_of(el.evaluate("'abcdef' + 'ghijkl'", &none())),
        LimitKind::MaxStringLength
    );
}

#[test]
fn max_range_length() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(
            dialect,
            ExecutionLimits::default().with_max_range_length(10),
        );
        assert!(el.evaluate("1..10", &none()).is_ok());
        let e = exceeded(el.evaluate("1..11", &none()));
        assert_eq!(e.limit, LimitKind::MaxRangeLength);
        assert_eq!((e.max, e.observed), (10, Some(11)));
        assert_eq!(
            kind_of(el.evaluate("1..20000000", &none())),
            LimitKind::MaxRangeLength
        );
    }
    // floats
    let el = php(ExecutionLimits::default().with_max_range_length(10));
    assert_eq!(
        kind_of(el.evaluate("1.5..40.5", &none())),
        LimitKind::MaxRangeLength
    );
}

#[test]
fn max_total_size() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(
            dialect,
            ExecutionLimits::default().with_max_total_size(100_000),
        );
        assert!(el.evaluate("[1..500]", &none()).is_ok());
        assert_eq!(
            kind_of(el.evaluate("[1..999, 1..999, 1..999]", &none())),
            LimitKind::MaxTotalSize
        );
        // many small values add up too
        let s = vars(&[("s", Value::from("x".repeat(5000)))]);
        let chain = vec!["s"; 30].join(" ~ ");
        assert_eq!(kind_of(el.evaluate(chain, &s)), LimitKind::MaxTotalSize);
    }
}

#[test]
fn the_total_size_is_reported() {
    let el = php(ExecutionLimits::default().with_max_total_size(1_000_000));
    let (result, report) = el.evaluate_with_report("'abc'", &none());
    assert!(result.is_ok());
    assert_eq!(report.total_size, Value::from("abc").approx_size());
    assert_eq!(Value::Int(1).approx_size(), 16);
    assert_eq!(Value::from("abc").approx_size(), 19);
}

#[test]
fn max_regex_pattern_length() {
    for (dialect, pattern) in [(Dialect::Php, "'/a+/'"), (Dialect::Js, "'/a+/'")] {
        let el = build(
            dialect,
            ExecutionLimits::default().with_max_regex_pattern_length(5),
        );
        assert!(el
            .evaluate(format!("'aaa' matches {pattern}"), &none())
            .is_ok());
        let e = exceeded(el.evaluate("'aaa' matches '/a+b+c+/'", &none()));
        assert_eq!(e.limit, LimitKind::MaxRegexPatternLength);
        assert_eq!(e.observed, Some(8));
    }
}

#[test]
fn max_regex_compiled_size() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(
            dialect,
            ExecutionLimits::default().with_max_regex_compiled_size(2_000),
        );
        assert!(el.evaluate("'abc' matches '/a+/'", &none()).is_ok());
        assert_eq!(
            kind_of(el.evaluate(r"'abc' matches '/(?:[a-z]{20}){20}/'", &none())),
            LimitKind::MaxRegexCompiledSize
        );
        // and without the limit it is accepted, even right after: the cache
        // does not let a looser compilation through
        let lax = build(dialect, ExecutionLimits::default());
        assert!(lax
            .evaluate(r"'abc' matches '/(?:[a-z]{20}){20}/'", &none())
            .is_ok());
        assert_eq!(
            kind_of(el.evaluate(r"'abc' matches '/(?:[a-z]{20}){20}/'", &none())),
            LimitKind::MaxRegexCompiledSize
        );
    }
}

#[test]
fn an_invalid_regex_is_still_a_syntax_error_under_limits() {
    let el = php(ExecutionLimits::untrusted());
    assert!(matches!(
        el.evaluate("'a' matches '/(/'", &none()),
        Err(Error::Syntax(_))
    ));
}

#[test]
fn the_regex_cache_limit_is_applied() {
    let el = php(ExecutionLimits::default()
        .with_max_regex_cache_entries(2)
        .with_max_regex_pattern_length(64));
    for i in 0..20 {
        let expr = format!("'abc' matches '/a{{0,{i}}}/'");
        assert_eq!(el.evaluate(expr, &none()).unwrap(), Value::Int(1));
    }
}

#[test]
fn cache_capacity_sizes_the_default_cache() {
    let el = ExpressionLanguage::builder()
        .limits(ExecutionLimits::default().with_cache_capacity(3))
        .build()
        .unwrap();
    for i in 0..10 {
        el.evaluate(format!("{i} + 1"), &none()).unwrap();
    }
    assert_eq!(el.cache().len(), 3);

    assert!(ExpressionLanguage::builder()
        .limits(ExecutionLimits::default().with_cache_capacity(0))
        .build()
        .is_err());
}

#[cfg(feature = "serde")]
#[test]
fn deserialization_limits() {
    let el = ExpressionLanguage::new();
    let parsed = el.parse("1 + 2 + 3 + 4", &[], 0).unwrap();
    let payload = parsed.serialize().unwrap();

    let ok = SerializedParsedExpression::new("1 + 2 + 3 + 4", payload.clone());
    assert!(ok.get_nodes().is_ok());

    let small = SerializedParsedExpression::new("1 + 2 + 3 + 4", payload.clone())
        .with_limits(&ExecutionLimits::default().with_max_deserialized_size(payload.len() - 1));
    assert_eq!(
        small.get_nodes().unwrap_err(),
        Error::Limit(LimitExceeded {
            limit: LimitKind::MaxDeserializedSize,
            max: payload.len() - 1,
            observed: Some(payload.len())
        })
    );

    let few = SerializedParsedExpression::new("1 + 2 + 3 + 4", payload.clone())
        .with_limits(&ExecutionLimits::default().with_max_deserialized_nodes(4));
    match few.get_nodes().unwrap_err() {
        Error::Limit(e) => assert_eq!(e.limit, LimitKind::MaxDeserializedNodes),
        other => panic!("{other:?}"),
    }

    // an exact limit passes
    let exact = SerializedParsedExpression::new("1 + 2 + 3 + 4", payload.clone()).with_limits(
        &ExecutionLimits::default()
            .with_max_deserialized_size(payload.len())
            .with_max_deserialized_nodes(7),
    );
    assert!(exact.get_nodes().is_ok());
}

// ---------------------------------------------------------------------------
// the adversarial cases of the audit
// ---------------------------------------------------------------------------

/// Evaluates under `untrusted()` and checks that it is refused, fast.
fn assert_blocked(el: &ExpressionLanguage, expr: &str, values: &Values) -> Error {
    let start = Instant::now();
    let err = el.evaluate(expr, values).expect_err("must be refused");
    let took = start.elapsed();
    assert!(
        took < Duration::from_secs(2),
        "took {took:?} to refuse {:.40}",
        expr
    );
    err
}

#[test]
fn untrusted_blocks_fifty_big_ranges() {
    let expr = format!("[{}]", vec!["1..999999"; 50].join(", "));
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::untrusted());
        assert!(matches!(
            assert_blocked(&el, &expr, &none()),
            Error::Limit(_)
        ));
        // with the parse-time limits lifted, the evaluation limits stop it
        let el = build(
            dialect,
            ExecutionLimits::untrusted()
                .with_max_expression_length(None)
                .with_max_tokens(None)
                .with_max_ast_nodes(None),
        );
        assert_eq!(
            exceeded(el.evaluate(&expr, &none())).limit,
            LimitKind::MaxRangeLength
        );
        // and with the range cap lifted too, the size budget does
        let el = build(
            dialect,
            ExecutionLimits::untrusted()
                .with_max_expression_length(None)
                .with_max_tokens(None)
                .with_max_ast_nodes(None)
                .with_max_range_length(None)
                .with_max_array_size(None),
        );
        let start = Instant::now();
        let k = kind_of(el.evaluate(&expr, &none()));
        assert_eq!(k, LimitKind::MaxTotalSize);
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    // the same expression under the default limits is the audit finding: it
    // does not belong in a test (50M values, seconds), but one range is fine
    assert!(php(ExecutionLimits::default())
        .evaluate("count(1..999999)", &none())
        .is_ok());
}

#[test]
fn untrusted_blocks_a_long_concatenation_chain() {
    let s = vars(&[("s", Value::from("x".repeat(1000)))]);
    let chain = vec!["s"; 2000].join(" ~ ");
    for dialect in [Dialect::Php, Dialect::Js] {
        // 2000 terms: refused while parsing
        let el = build(dialect, ExecutionLimits::untrusted());
        assert!(matches!(assert_blocked(&el, &chain, &s), Error::Limit(_)));

        // 100 terms of a 10 KB string, parse-time limits lifted: the string
        // length stops it after a handful of terms
        let big = vars(&[("s", Value::from("x".repeat(10_000)))]);
        let chain = vec!["s"; 100].join(" ~ ");
        let el = build(
            dialect,
            ExecutionLimits::untrusted()
                .with_max_ast_depth(None)
                .with_max_eval_depth(None),
        );
        let (result, report) = el.evaluate_with_report(&chain, &big);
        assert_eq!(kind_of(result), LimitKind::MaxStringLength);
        // 100 nodes are entered on the way down to the first term
        assert!(report.operations < 130, "{report:?}");
    }
}

#[test]
fn untrusted_blocks_a_huge_hash() {
    let hash: String = format!(
        "{{{}}}",
        (0..100_000)
            .map(|i| format!("k{i}: {i}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::untrusted());
        assert_eq!(
            exceeded(Err(assert_blocked(&el, &hash, &none()))).limit,
            LimitKind::MaxExpressionLength
        );
        // parse-time limits lifted: the array limit refuses it before it is built
        let el = build(
            dialect,
            ExecutionLimits::untrusted()
                .with_max_expression_length(None)
                .with_max_tokens(None)
                .with_max_ast_nodes(None),
        );
        let start = Instant::now();
        assert_eq!(
            kind_of(el.evaluate(&hash, &none())),
            LimitKind::MaxArraySize
        );
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

#[test]
fn untrusted_blocks_a_deep_unary_chain() {
    let chain = format!("{}1", "-".repeat(10_000));
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::untrusted());
        assert!(matches!(
            assert_blocked(&el, &chain, &none()),
            Error::Limit(_)
        ));
        // the parser's own cap stops it when the limits are lifted
        let el = build(dialect, ExecutionLimits::unlimited());
        assert!(matches!(
            assert_blocked(&el, &chain, &none()),
            Error::Syntax(_)
        ));
    }
}

#[test]
fn untrusted_blocks_a_ten_megabyte_expression() {
    let huge = format!("1{}", " + 1".repeat(2_500_000));
    assert!(huge.len() >= 10_000_000);
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(dialect, ExecutionLimits::untrusted());
        let e = assert_blocked(&el, &huge, &none());
        match e {
            Error::Limit(e) => assert_eq!(e.limit, LimitKind::MaxExpressionLength),
            other => panic!("{other:?}"),
        }
        // lint is as cheap
        assert!(el.lint(&huge, &[], 0).is_err());
    }
}

#[test]
fn untrusted_still_runs_ordinary_rules() {
    let el = php(ExecutionLimits::untrusted());
    let v = vars(&[
        ("user", user()),
        ("tags", Value::list([Value::from("a"), Value::from("b")])),
    ]);
    assert_eq!(
        el.evaluate(
            "user.age >= 18 and 'a' in tags and strtoupper(user.name) == 'ANN'",
            &v
        )
        .unwrap(),
        Value::Bool(true)
    );
}

// ---------------------------------------------------------------------------
// the budget
// ---------------------------------------------------------------------------

#[test]
fn operations_are_counted_per_node() {
    let el = php(ExecutionLimits::default());
    let count = |expr: &str, v: &Values| el.evaluate_with_report(expr, v).1.operations;
    assert_eq!(count("1", &none()), 1);
    assert_eq!(count("1 + 2 * 3", &none()), 5);
    assert_eq!(count("min(1, 2)", &none()), 3);
    assert_eq!(count("[1, 2]", &none()), 5); // the array and its 2 keys and 2 values... see below
    let v = vars(&[("u", user()), ("a", Value::list([Value::Int(1)]))]);
    assert_eq!(count("u.name", &v), 2); // the property and its variable
    assert_eq!(count("a[0]", &v), 3); // the access, the variable and the key
}

#[test]
fn calls_are_counted_separately() {
    let el = php(ExecutionLimits::default());
    let v = vars(&[("u", user())]);
    let (result, report) = el.evaluate_with_report("max(1, 2) + u.age + u.greet().__toString", &v);
    drop(result);
    assert_eq!(report.function_calls, 1);
    let (_, report) = el.evaluate_with_report("u.age + u.age", &v);
    assert_eq!(report.property_accesses, 2);
    let (_, report) = el.evaluate_with_report("u.greet() ~ u.greet()", &v);
    assert_eq!(report.method_calls, 2);
}

#[test]
fn the_budget_is_deterministic() {
    let expr = "[1..50, 'abc' ~ 'def', max(1, 2), u.age ?? 0, true ? 1 : 2]";
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = build(
            dialect,
            ExecutionLimits::default().with_max_total_size(1 << 30),
        );
        let v = vars(&[("u", user())]);
        let first = el.evaluate_with_report(expr, &v);
        assert!(first.0.is_ok(), "{:?}", first.0);
        for _ in 0..5 {
            // a cache hit, a rebuilt Values map, another instance...
            let again = el.evaluate_with_report(expr, &v.clone());
            assert_eq!(again.1, first.1);
            assert_eq!(again.0, first.0);
            let other = build(
                dialect,
                ExecutionLimits::default().with_max_total_size(1 << 30),
            );
            assert_eq!(other.evaluate_with_report(expr, &v).1, first.1);
        }
        assert!(first.1.operations > 10);
        assert!(first.1.total_size > 0);
    }
}

#[test]
fn the_budget_counts_the_same_through_evaluate_with() {
    let el = ExpressionLanguage::new();
    let parsed = el.parse("1 + 2 * 3 - 4", &[], 0).unwrap();
    let (values, policy) = (none(), AccessPolicy::allow_all());
    let mut seen = Vec::new();
    for _ in 0..3 {
        let limits = ExecutionLimits::default();
        let budget = Budget::new(&limits);
        let ctx = EvalContext::new(el.functions(), &values, &budget, &policy);
        assert_eq!(parsed.nodes().evaluate_with(&ctx).unwrap(), Value::Int(3));
        seen.push(budget.operations());
        assert_eq!(budget.report().operations, budget.operations());
    }
    assert_eq!(seen, vec![7, 7, 7]);
    // Node::evaluate is the same evaluation under the defaults
    assert_eq!(
        parsed.nodes().evaluate(el.functions(), &values).unwrap(),
        Value::Int(3)
    );
}

#[test]
fn a_failed_evaluation_reports_what_it_spent() {
    let el = php(ExecutionLimits::default().with_max_operations(4));
    let (result, report) = el.evaluate_with_report("1 + 2 + 3 + 4", &none());
    assert_eq!(kind_of(result), LimitKind::MaxOperations);
    assert_eq!(report.operations, 5);
}

// ---------------------------------------------------------------------------
// cancellation
// ---------------------------------------------------------------------------

#[test]
fn a_cancelled_token_stops_the_evaluation() {
    let el = ExpressionLanguage::new();
    let token = CancellationToken::new();
    assert!(!token.is_cancelled());
    assert!(el
        .evaluate_with_cancellation("1 + 1", &none(), &token)
        .is_ok());
    let clone = token.clone();
    clone.cancel();
    assert!(token.is_cancelled());
    assert_eq!(
        el.evaluate_with_cancellation("1 + 1", &none(), &token),
        Err(Error::Cancelled)
    );
    // plain evaluate is not affected
    assert!(el.evaluate("1 + 1", &none()).is_ok());
}

#[test]
fn the_token_can_come_with_the_limits() {
    let token = CancellationToken::new();
    let el = php(ExecutionLimits::default().with_cancellation(token.clone()));
    assert!(el.evaluate("1 + 1", &none()).is_ok());
    token.cancel();
    assert_eq!(el.evaluate("1 + 1", &none()), Err(Error::Cancelled));
}

#[test]
fn cancellation_is_seen_between_operations() {
    // `stop()` cancels the token while the evaluation is running; no other
    // call follows, so only the periodic check can notice it
    let token = CancellationToken::new();
    let stopper = token.clone();
    let mut el = ExpressionLanguage::new();
    el.register(
        "stop",
        |_| "stop()".into(),
        move |_, _| {
            stopper.cancel();
            Ok(Value::Int(0))
        },
    )
    .unwrap();
    el.set_limits(ExecutionLimits::default().with_cancellation(token))
        .unwrap();
    let expr = format!("stop() + [{}]", vec!["1"; 300].join(", "));
    let (result, report) = el.evaluate_with_report(&expr, &none());
    assert_eq!(result, Err(Error::Cancelled));
    // it noticed at the next multiple of 64 operations, not at the end
    assert!(report.operations < 300, "{report:?}");
    assert!(report.operations > 1);
}

#[test]
fn another_thread_can_cancel_a_running_evaluation() {
    let mut el = ExpressionLanguage::new();
    el.register(
        "slow",
        |_| "slow()".into(),
        |_, _| {
            std::thread::sleep(Duration::from_millis(10));
            Ok(Value::Int(1))
        },
    )
    .unwrap();
    // 100 calls of 10 ms: a second, if nobody stops it
    let expr = vec!["slow()"; 100].join(" + ");
    let el = Arc::new(el);
    let token = CancellationToken::new();

    let started = Instant::now();
    let handle = {
        let (el, token) = (el.clone(), token.clone());
        std::thread::spawn(move || el.evaluate_with_cancellation(&expr, &none(), &token))
    };
    std::thread::sleep(Duration::from_millis(60));
    token.cancel();
    let result = handle.join().unwrap();
    assert_eq!(result, Err(Error::Cancelled));
    assert!(
        started.elapsed() < Duration::from_millis(800),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn cancellation_is_checked_before_method_calls() {
    let token = CancellationToken::new();
    let el = php(ExecutionLimits::default().with_cancellation(token.clone()));
    let stopper = token.clone();
    let obj = DynObject::new("Thing")
        .method("first", move |_| {
            stopper.cancel();
            Ok(Value::Int(1))
        })
        .method("second", |_| Ok(Value::Int(2)))
        .into_value();
    let v = vars(&[("o", obj)]);
    // the first call cancels; the second call must not run
    assert_eq!(
        el.evaluate("[o.first(), o.second()]", &v),
        Err(Error::Cancelled)
    );
}

// ---------------------------------------------------------------------------
// the access policy
// ---------------------------------------------------------------------------

fn with_policy(policy: AccessPolicy) -> ExpressionLanguage {
    ExpressionLanguage::builder()
        .policy(policy)
        .provider(&StringProvider)
        .provider(&ArrayProvider)
        .build()
        .unwrap()
}

fn denied(result: Result<Value>) -> (AccessKind, String) {
    match result {
        Err(Error::AccessDenied { kind, name }) => (kind, name),
        other => panic!("expected AccessDenied, got {other:?}"),
    }
}

#[test]
fn the_default_policy_allows_everything() {
    assert!(AccessPolicy::default().is_unrestricted());
    assert!(AccessPolicy::allow_all().is_unrestricted());
    assert!(!AccessPolicy::deny_all().is_unrestricted());
    let el = with_policy(AccessPolicy::allow_all());
    let v = vars(&[("u", user())]);
    assert!(el
        .evaluate("strtoupper(u.name) ~ u.greet() ~ u.password", &v)
        .is_ok());
}

#[test]
fn function_policy() {
    let el = with_policy(AccessPolicy::deny_all().allow_functions(["min", "max", "str*"]));
    assert!(el.evaluate("max(1, 2)", &none()).is_ok());
    assert!(el.evaluate("strtoupper('a')", &none()).is_ok());
    assert_eq!(
        denied(el.evaluate("count([1])", &none())),
        (AccessKind::Function, "count".into())
    );

    // a deny beats an allow
    let el = with_policy(
        AccessPolicy::allow_all()
            .deny_function("str*")
            .allow_function("strlen"),
    );
    assert!(el.evaluate("max(1, 2)", &none()).is_ok());
    assert!(el.evaluate("strlen('a')", &none()).is_err());
}

#[test]
fn function_policy_is_applied_at_parse_time_and_by_lint() {
    let el = with_policy(AccessPolicy::allow_all().deny_function("exec"));
    // not even registered: the policy answers first
    assert_eq!(
        denied(
            el.lint("exec('ls')", &[], IGNORE_UNKNOWN_FUNCTIONS)
                .map(|_| Value::Null)
        ),
        (AccessKind::Function, "exec".into())
    );
    assert!(el.lint("max(1, 2)", &[], 0).is_ok());
    assert!(matches!(
        el.parse("exec('ls')", &[], IGNORE_UNKNOWN_FUNCTIONS),
        Err(Error::AccessDenied { .. })
    ));
}

#[test]
fn function_policy_is_applied_to_trees_built_by_hand() {
    let el = ExpressionLanguage::new();
    let node = Node::function("max", vec![Node::constant(1), Node::constant(2)]);
    let limits = ExecutionLimits::default();
    let budget = Budget::new(&limits);
    let (values, policy) = (none(), AccessPolicy::allow_all().deny_function("max"));
    let ctx = EvalContext::new(el.functions(), &values, &budget, &policy);
    assert_eq!(
        denied(node.evaluate_with(&ctx)),
        (AccessKind::Function, "max".into())
    );
}

#[test]
fn policies_do_not_share_parsed_expressions() {
    let cache: Arc<dyn ExpressionCache> = Arc::new(std::sync::Mutex::new(ArrayCache::new()));
    let open = ExpressionLanguage::builder()
        .cache(cache.clone())
        .build()
        .unwrap();
    let closed = ExpressionLanguage::builder()
        .cache(cache)
        .policy(AccessPolicy::allow_all().deny_function("max"))
        .build()
        .unwrap();
    assert!(open.evaluate("max(1, 2)", &none()).is_ok());
    assert!(matches!(
        closed.evaluate("max(1, 2)", &none()),
        Err(Error::AccessDenied { .. })
    ));
}

#[test]
fn property_policy_by_name_and_by_path() {
    let u = || vars(&[("user", user()), ("other", user())]);

    // a name, wherever it is
    let el = with_policy(AccessPolicy::allow_all().deny_property("password"));
    assert!(el.evaluate("user.name", &u()).is_ok());
    assert_eq!(
        denied(el.evaluate("user.password", &u())),
        (AccessKind::Property, "user.password".into())
    );

    // a glob over the dotted path
    let el = with_policy(AccessPolicy::allow_all().deny_property("*.password"));
    assert!(el.evaluate("user.name", &u()).is_ok());
    assert!(el.evaluate("user.password", &u()).is_err());
    assert!(el.evaluate("other.password", &u()).is_err());

    // an exact path
    let el = with_policy(AccessPolicy::allow_all().deny_property("user.password"));
    assert!(el.evaluate("other.password", &u()).is_ok());
    assert!(el.evaluate("user.password", &u()).is_err());

    // deny_all with allowed paths
    let el = with_policy(
        AccessPolicy::deny_all()
            .allow_property("user.name")
            .allow_property("age"),
    );
    assert!(el.evaluate("user.name", &u()).is_ok());
    assert!(el.evaluate("other.age", &u()).is_ok()); // by name
    assert!(el.evaluate("other.name", &u()).is_err()); // neither
}

#[test]
fn property_paths_go_through_arrays_and_nested_objects() {
    let nested = DynObject::new("Account")
        .property("owner", user())
        .into_value();
    let accounts = Value::list([nested.clone()]);
    let v = vars(&[("account", nested), ("accounts", accounts)]);
    let el = with_policy(AccessPolicy::allow_all().deny_property("*.password"));
    assert!(el.evaluate("account.owner.name", &v).is_ok());
    assert!(el.evaluate("account.owner.password", &v).is_err());
    // constant keys are part of the path, computed ones cannot hide it
    assert!(el.evaluate("accounts[0].owner.password", &v).is_err());
    assert!(el.evaluate("accounts[1 - 1].owner.password", &v).is_err());
    assert!(el
        .evaluate("max([account])[0] ?? account.owner.password", &v)
        .is_err());
    // `?.` still reads
    assert!(el.evaluate("account?.owner?.password", &v).is_err());
    // a method result is not a known path, but the glob still matches it
    let o = DynObject::new("Repo")
        .method("find", |_| Ok(user()))
        .into_value();
    assert!(el
        .evaluate("repo.find().password", &vars(&[("repo", o)]))
        .is_err());
}

#[test]
fn property_policy_in_the_js_dialect() {
    let el = ExpressionLanguage::builder()
        .dialect(Dialect::Js)
        .policy(AccessPolicy::allow_all().deny_property("*.password"))
        .build()
        .unwrap();
    let hash = Value::hash([("name", Value::from("ann")), ("password", Value::from("x"))]);
    let v = vars(&[("user", user()), ("data", hash)]);
    assert!(el.evaluate("user.name", &v).is_ok());
    assert!(el.evaluate("user.password", &v).is_err());
    assert!(el.evaluate("data.name", &v).is_ok());
    assert!(el.evaluate("data.password", &v).is_err());
}

#[test]
fn array_access_on_objects_is_checked_as_a_property() {
    #[derive(Debug)]
    struct Bag;
    impl Object for Bag {
        fn is_array_access(&self) -> bool {
            true
        }
        fn offset_get(&self, key: &Value) -> Result<Value> {
            Ok(key.clone())
        }
    }
    let el = with_policy(AccessPolicy::allow_all().deny_property("*.secret"));
    let v = vars(&[("bag", Value::object(Bag))]);
    assert_eq!(el.evaluate("bag['open']", &v).unwrap(), Value::from("open"));
    assert!(el.evaluate("bag['secret']", &v).is_err());
}

#[test]
fn method_policy() {
    let v = vars(&[("user", user())]);
    let el = with_policy(AccessPolicy::allow_all().deny_method("*.delete"));
    assert!(el.evaluate("user.greet()", &v).is_ok());
    assert_eq!(
        denied(el.evaluate("user.delete()", &v)),
        (AccessKind::Method, "user.delete".into())
    );
    let el = with_policy(AccessPolicy::deny_all().allow_method("greet"));
    assert!(el.evaluate("user.greet()", &v).is_ok());
    assert!(el.evaluate("user.delete()", &v).is_err());
    // properties are a different rule set
    assert!(el.evaluate("user.name", &v).is_err());
}

#[test]
fn constant_policy_with_a_constant_function_provider() {
    let provider = ConstantFunctionProvider::new(&["PHP_INT_*"], Constants::new()).unwrap();
    let build = |policy| {
        ExpressionLanguage::builder()
            .provider(&provider)
            .policy(policy)
            .build()
            .unwrap()
    };
    let el = build(AccessPolicy::allow_all());
    assert!(el.evaluate("constant('PHP_INT_MAX')", &none()).is_ok());
    assert!(el.evaluate("constant('PHP_INT_SIZE')", &none()).is_ok());

    // the policy narrows what the provider allows
    let el = build(AccessPolicy::allow_all().deny_constant("PHP_INT_MAX"));
    assert_eq!(
        denied(el.evaluate("constant('PHP_INT_MAX')", &none())),
        (AccessKind::Constant, "PHP_INT_MAX".into())
    );
    assert!(el.evaluate("constant('PHP_INT_SIZE')", &none()).is_ok());

    // an allow list of constants
    let el = build(
        AccessPolicy::allow_all()
            .default_constants(false)
            .allow_constant("PHP_INT_S*"),
    );
    assert!(el.evaluate("constant('PHP_INT_SIZE')", &none()).is_ok());
    assert!(el.evaluate("constant('PHP_INT_MAX')", &none()).is_err());
}

#[test]
fn the_policy_and_the_limits_are_independent() {
    let el = ExpressionLanguage::builder()
        .limits(ExecutionLimits::default().with_max_operations(3))
        .policy(AccessPolicy::allow_all().deny_function("max"))
        .build()
        .unwrap();
    // a denied function is a policy error, an expensive one a limit error
    assert!(matches!(
        el.evaluate("max(1, 2)", &none()),
        Err(Error::AccessDenied { .. })
    ));
    assert_eq!(
        kind_of(el.evaluate("1 + 2 + 3", &none())),
        LimitKind::MaxOperations
    );
}

// ---------------------------------------------------------------------------
// the builder and the instance setters
// ---------------------------------------------------------------------------

#[test]
fn the_builder_assembles_everything() {
    let provider = ConstantFunctionProvider::new(&["PHP_EOL"], Constants::new()).unwrap();
    let handled = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = handled.clone();
    let el = ExpressionLanguage::builder()
        .dialect(Dialect::Js)
        .limits(ExecutionLimits::untrusted())
        .policy(AccessPolicy::allow_all())
        .constants(Constants::new())
        .provider(&provider)
        .provider(&StringProvider)
        .function(ExpressionFunction::simple("answer", |_| Ok(Value::Int(42))).deprecate("old"))
        .deprecation_handler(Arc::new(move |m: &str| {
            sink.lock().unwrap().push(m.to_owned())
        }))
        .build()
        .unwrap();
    assert_eq!(el.dialect(), Dialect::Js);
    assert_eq!(
        el.limits().max_operations,
        ExecutionLimits::untrusted().max_operations
    );
    assert_eq!(
        el.evaluate("answer() + 1", &none()).unwrap(),
        Value::Int(43)
    );
    assert_eq!(handled.lock().unwrap().as_slice(), ["old".to_owned()]);
    assert_eq!(
        el.evaluate("strtoupper('a')", &none()).unwrap(),
        Value::from("A")
    );
}

#[test]
fn every_existing_constructor_still_works() {
    let a = ExpressionLanguage::new();
    let b = ExpressionLanguage::with_dialect(Dialect::Js);
    let c = ExpressionLanguage::with_constants(Constants::new());
    let d = ExpressionLanguage::with_providers(&[&StringProvider]).unwrap();
    for el in [&a, &b, &c, &d] {
        assert_eq!(el.evaluate("1 + 1", &none()).unwrap(), Value::Int(2));
        assert_eq!(el.limits().max_range_length, Some(1_000_000));
        assert!(el.policy().is_unrestricted());
    }
}

#[test]
fn limits_and_policy_cannot_change_after_the_first_parse() {
    let mut el = ExpressionLanguage::new();
    assert!(el.set_limits(ExecutionLimits::untrusted()).is_ok());
    assert!(el.set_policy(AccessPolicy::deny_all()).is_ok());
    el.parse("1", &[], 0).unwrap();
    assert!(matches!(
        el.set_limits(ExecutionLimits::default()),
        Err(Error::Logic(_))
    ));
    assert!(matches!(
        el.set_policy(AccessPolicy::allow_all()),
        Err(Error::Logic(_))
    ));
}

// ---------------------------------------------------------------------------
// throughput (not a test of correctness: run with --ignored --nocapture)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "a micro-benchmark: cargo test --release --test limits -- --ignored --nocapture"]
fn throughput_with_the_default_limits() {
    let el = ExpressionLanguage::new();
    let values = vars(&[
        ("a", Value::Int(3)),
        ("b", Value::Int(4)),
        ("c", Value::Int(5)),
    ]);
    let names: Vec<Name> = values.keys().map(|k| Name::new(k.as_str())).collect();
    let parsed = el.parse("a * b + c > 10", &names, 0).unwrap();

    let best = |f: &dyn Fn()| {
        (0..5)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed()
            })
            .min()
            .unwrap()
    };
    let node = best(&|| {
        for _ in 0..1_000_000 {
            assert_eq!(
                parsed.nodes().evaluate(el.functions(), &values).unwrap(),
                Value::Bool(true)
            );
        }
    });
    let full = best(&|| {
        for _ in 0..1_000_000 {
            assert_eq!(
                el.evaluate("a * b + c > 10", &values).unwrap(),
                Value::Bool(true)
            );
        }
    });
    println!("1M x Node::evaluate           : {node:?}");
    println!("1M x ExpressionLanguage::evaluate: {full:?}");
}
