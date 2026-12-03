//! The published values of the limit profiles and the names of the limits
//! (survivors of `cargo mutants --file src/limits.rs`).

use expression_language::*;

/// The table in the documentation of `ExecutionLimits::untrusted`.
#[test]
fn the_untrusted_profile_has_the_documented_values() {
    let l = ExecutionLimits::untrusted();
    assert_eq!(l.max_expression_length, Some(8192));
    assert_eq!(l.max_tokens, Some(2048));
    assert_eq!(l.max_ast_depth, Some(32));
    assert_eq!(l.max_ast_nodes, Some(4096));
    assert_eq!(l.max_eval_depth, Some(64));
    assert_eq!(l.max_operations, Some(10_000));
    assert_eq!(l.max_function_calls, Some(100));
    assert_eq!(l.max_property_accesses, Some(1000));
    assert_eq!(l.max_method_calls, Some(100));
    assert_eq!(l.max_array_size, Some(10_000));
    assert_eq!(l.max_string_length, Some(65_536));
    assert_eq!(l.max_range_length, Some(10_000));
    assert_eq!(l.max_total_size, Some(4_194_304));
    assert_eq!(l.max_regex_pattern_length, Some(256));
    assert_eq!(l.max_regex_compiled_size, Some(262_144));
    assert_eq!(l.max_regex_dfa_size, Some(1_048_576));
    assert_eq!(l.max_regex_cache_entries, Some(256));
    assert_eq!(l.max_deserialized_size, Some(65_536));
    assert_eq!(l.max_deserialized_nodes, Some(4096));
    assert_eq!(l.cache_capacity, Some(256));
    assert!(l.cancellation.is_none());
}

#[test]
fn every_limit_kind_is_named_after_its_field() {
    use LimitKind::*;
    let names = [
        (MaxExpressionLength, "max_expression_length"),
        (MaxTokens, "max_tokens"),
        (MaxAstDepth, "max_ast_depth"),
        (MaxAstNodes, "max_ast_nodes"),
        (MaxEvalDepth, "max_eval_depth"),
        (MaxOperations, "max_operations"),
        (MaxFunctionCalls, "max_function_calls"),
        (MaxPropertyAccesses, "max_property_accesses"),
        (MaxMethodCalls, "max_method_calls"),
        (MaxArraySize, "max_array_size"),
        (MaxStringLength, "max_string_length"),
        (MaxRangeLength, "max_range_length"),
        (MaxTotalSize, "max_total_size"),
        (MaxRegexPatternLength, "max_regex_pattern_length"),
        (MaxRegexCompiledSize, "max_regex_compiled_size"),
        (MaxDeserializedSize, "max_deserialized_size"),
        (MaxDeserializedNodes, "max_deserialized_nodes"),
    ];
    for (kind, name) in names {
        assert_eq!(kind.as_str(), name);
        assert_eq!(kind.to_string(), name);
    }
}

#[test]
fn the_report_counts_function_calls() {
    let el = ExpressionLanguage::new();
    for (expression, calls) in [("1 + 2", 0), ("max(1, 2) + max(3, 4)", 2)] {
        let (result, report) = el.evaluate_with_report(expression, &Values::new());
        result.unwrap();
        assert_eq!(report.function_calls, calls, "{expression}");
    }
}

/// `max_ast_depth` can only lower the parser's own cap of 256: setting it to the
/// cap itself changes nothing.
#[test]
fn a_depth_limit_equal_to_the_parser_cap_changes_nothing() {
    let deep = format!("{}1{}", "(".repeat(400), ")".repeat(400));
    let error = |limits: ExecutionLimits| {
        let el = ExpressionLanguage::builder()
            .limits(limits)
            .build()
            .unwrap();
        let deep = deep.clone();
        // the parser recurses: give it room in debug builds
        std::thread::Builder::new()
            .stack_size(32 << 20)
            .spawn(move || el.evaluate(deep, &Values::new()).unwrap_err())
            .unwrap()
            .join()
            .unwrap()
    };
    let default = error(ExecutionLimits::default());
    assert!(!matches!(default, Error::Limit(_)), "{default:?}");
    assert_eq!(
        error(ExecutionLimits::default().with_max_ast_depth(256)),
        default
    );
    assert!(matches!(
        error(ExecutionLimits::default().with_max_ast_depth(255)),
        Error::Limit(e) if e.limit == LimitKind::MaxAstDepth && e.max == 255
    ));
}

fn built(limits: ExecutionLimits) -> ExpressionLanguage {
    ExpressionLanguage::builder()
        .limits(limits)
        .build()
        .unwrap()
}

#[test]
fn the_eval_depth_limit_is_inclusive() {
    // one node, no children
    let el = built(ExecutionLimits::default().with_max_eval_depth(1));
    assert_eq!(el.evaluate("[]", &Values::new()).unwrap(), Value::list([]));

    // depth 3: the observed value is the first depth over the limit
    let el = built(ExecutionLimits::default().with_max_eval_depth(2));
    match el.evaluate("1 + (2 + 3)", &Values::new()) {
        Err(Error::Limit(e)) => assert_eq!(
            (e.limit, e.max, e.observed),
            (LimitKind::MaxEvalDepth, 2, Some(3))
        ),
        other => panic!("{other:?}"),
    }
}

/// Leaving a node gives its depth back: siblings do not add up.
#[test]
fn the_eval_depth_counts_nesting_not_nodes() {
    let el = built(ExecutionLimits::default().with_max_eval_depth(4));
    let wide = format!("[{}]", vec!["1 + 1"; 20].join(", "));
    el.evaluate(wide, &Values::new()).unwrap();
}

/// A token cancelled while evaluating is noticed at the next multiple of 64
/// operations plus one, when there is no function or method call before that.
#[test]
fn cancellation_is_polled_every_64_operations() {
    // (additions evaluated before `stop()`, operation at which it is seen)
    for (before, seen_at) in [(0, 65), (40, 129), (100, 257)] {
        let token = CancellationToken::new();
        let stopper = token.clone();
        let mut el = ExpressionLanguage::builder()
            .limits(ExecutionLimits::default().with_cancellation(token))
            .build()
            .unwrap();
        el.register(
            "stop",
            |_| String::new(),
            move |_, _| {
                stopper.cancel();
                Ok(Value::Int(0))
            },
        )
        .unwrap();
        // a list is evaluated element by element, so `stop()` runs in the middle
        let items: Vec<&str> = std::iter::repeat_n("1", before)
            .chain(["stop()"])
            .chain(std::iter::repeat_n("1", 200))
            .collect();
        let (result, report) =
            el.evaluate_with_report(format!("[{}]", items.join(", ")), &Values::new());
        assert_eq!(result, Err(Error::Cancelled), "{before}");
        assert_eq!(report.operations, seen_at, "{before}");
    }
}

/// The operation limit is still exact when a token makes the budget poll.
#[test]
fn the_operation_limit_is_inclusive_with_a_cancellation_token() {
    // 65 operations: the list and 64 elements (each element has a key node too)
    let limits = |max| {
        ExecutionLimits::default()
            .with_cancellation(CancellationToken::new())
            .with_max_operations(max)
    };
    for count in [1, 31, 32, 63, 64, 65, 128, 129] {
        let expression = format!("[{}]", vec!["1"; count].join(", "));
        let (result, report) =
            built(limits(10_000)).evaluate_with_report(expression.as_str(), &Values::new());
        result.unwrap();
        let used = report.operations;
        built(limits(used))
            .evaluate(expression.as_str(), &Values::new())
            .unwrap();
        match built(limits(used - 1)).evaluate(expression.as_str(), &Values::new()) {
            Err(Error::Limit(e)) => assert_eq!(
                (e.limit, e.observed),
                (LimitKind::MaxOperations, Some(used))
            ),
            other => panic!("{count}: {other:?}"),
        }
    }
}

/// `max_total_size` is inclusive for every way a value is produced: a run that
/// uses exactly `n` units passes with `n` and fails with `n - 1`.
#[test]
fn the_total_size_limit_is_inclusive() {
    let mut values = Values::new();
    values.insert("s".into(), Value::from("abc"));
    values.insert("a".into(), Value::list([Value::Int(1), Value::from("xy")]));
    for expression in [
        "s",
        "a",
        "s ~ s ~ s",
        "[s, a]",
        "{k: a}",
        "1..50",
        "3 in 1..50",
        "s ~ 12",
        "a == a",
    ] {
        for dialect in [Dialect::Php, Dialect::Js, Dialect::Strict] {
            if dialect == Dialect::Strict && expression == "s ~ 12" {
                continue;
            }
            let run = |max: usize| {
                let mut el = built(ExecutionLimits::default().with_max_total_size(max));
                el.set_dialect(dialect).unwrap();
                el.evaluate_with_report(expression, &values)
            };
            let (result, report) = run(1_000_000);
            result.unwrap_or_else(|e| panic!("{dialect:?} {expression}: {e}"));
            let used = report.total_size;
            assert!(used > 0, "{dialect:?} {expression}");
            run(used)
                .0
                .unwrap_or_else(|e| panic!("{dialect:?} {expression}: {e}"));
            match run(used - 1).0 {
                Err(Error::Limit(e)) => assert_eq!(e.limit, LimitKind::MaxTotalSize),
                other => panic!("{dialect:?} {expression}: {other:?}"),
            }
        }
    }
}

/// The depth of an already parsed tree: one level per node, and the arguments of
/// a call one wrapper level deeper (as in Symfony's tree). The parser, which
/// also counts its own recursion, is never more lenient.
#[test]
fn parsed_trees_are_measured_by_tree_depth() {
    let names: Vec<Name> = ["a", "x"].into_iter().map(Name::new).collect();
    let plain = ExpressionLanguage::new();
    for (expression, depth) in [
        ("1 + 2 * 3", 3),
        ("max(1, max(2, 3))", 5),
        ("a.m(1)", 3),
        ("a.m(x.m(1))", 5),
        ("a.m(x.m(x.m(1)))", 7),
    ] {
        let parsed = plain.parse(expression, &names, 0).unwrap();
        let el = built(ExecutionLimits::default().with_max_ast_depth(depth));
        el.parse(&parsed, &names, 0)
            .unwrap_or_else(|e| panic!("{expression}: {e}"));
        let el = built(ExecutionLimits::default().with_max_ast_depth(depth - 1));
        match el.parse(&parsed, &names, 0) {
            Err(Error::Limit(e)) => assert_eq!(
                (e.limit, e.observed),
                (LimitKind::MaxAstDepth, Some(depth)),
                "{expression}"
            ),
            other => panic!("{expression}: {other:?}"),
        }
        assert!(el.parse(expression, &names, 0).is_err(), "{expression}");
    }
}

#[test]
fn the_node_limit_is_inclusive_for_parsed_trees() {
    // the sum and its two operands
    let parsed = ExpressionLanguage::new().parse("1 + 2", &[], 0).unwrap();
    let el = built(ExecutionLimits::default().with_max_ast_nodes(3));
    el.parse(&parsed, &[], 0).unwrap();
    let el = built(ExecutionLimits::default().with_max_ast_nodes(2));
    match el.parse(&parsed, &[], 0) {
        Err(Error::Limit(e)) => assert_eq!(
            (e.limit, e.max, e.observed),
            (LimitKind::MaxAstNodes, 2, Some(3))
        ),
        other => panic!("{other:?}"),
    }
}
