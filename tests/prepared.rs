//! `PreparedExpression`: equivalence with `ExpressionLanguage::evaluate`,
//! limits and policy, batches, threads and cancellation.

use expression_language::compiled::CompiledExpressionLanguage;
use expression_language::policy::AccessPolicy;
use expression_language::providers::{ArrayProvider, StringProvider};
use expression_language::*;
use std::sync::atomic::{AtomicUsize, Ordering};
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

fn vars(pairs: &[(&str, Value)]) -> Values {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

fn names_of(values: &Values) -> Vec<Name> {
    values.keys().map(|k| Name::new(k.as_str())).collect()
}

/// `Value`'s `PartialEq` is PHP identity (`NaN != NaN`): compare renderings.
fn show(result: &Result<Value>) -> String {
    format!("{result:?}")
}

fn none() -> Values {
    Values::new()
}

fn is_send_sync<T: Send + Sync>() {}

// ---------------------------------------------------------------------------
// equivalence
// ---------------------------------------------------------------------------

fn corpus() -> Vec<(&'static str, Values)> {
    let abc = vars(&[
        ("a", Value::Int(3)),
        ("b", Value::Int(4)),
        ("c", Value::Int(1)),
    ]);
    let rec = vars(&[
        ("name", Value::from("Ann")),
        ("age", Value::Int(31)),
        ("tags", Value::list([Value::from("x"), Value::from("y")])),
        ("zero", Value::Int(0)),
        ("nothing", Value::Null),
        ("price", Value::Float(9.5)),
    ]);
    vec![
        ("a * b + c > 10", abc.clone()),
        ("a * b + c > 10", none()),
        ("a + z", abc.clone()),
        ("a ?? 1", abc.clone()),
        ("z ?? 'dflt'", abc.clone()),
        ("a > 1 and b < 5 or c == 0", abc.clone()),
        ("a ? b : c", abc.clone()),
        ("a / 0", abc.clone()),
        ("a % 0", abc.clone()),
        ("a intdiv 2", abc.clone()),
        ("[a, b, c][1]", abc.clone()),
        ("{a: b}['a']", abc.clone()),
        ("a in [1, 2, 3]", abc.clone()),
        ("a not in [1, 2, 3]", abc.clone()),
        ("a .. 6", abc.clone()),
        ("count(1..100)", none()),
        ("min(a, b, c) + max(a, b, c)", abc.clone()),
        ("nope(1)", none()),
        ("1 +", none()),
        ("'unterminated", none()),
        ("a b", abc.clone()),
        ("name ~ ' is ' ~ age", rec.clone()),
        ("name matches '/^A/'", rec.clone()),
        ("name matches '/(/'", rec.clone()),
        ("tags[0] ~ tags[1]", rec.clone()),
        ("tags[5]", rec.clone()),
        ("nothing ?? 'n'", rec.clone()),
        ("nothing.foo", rec.clone()),
        ("name.length", rec.clone()),
        ("age / zero", rec.clone()),
        ("price * 2", rec.clone()),
        ("'1' + 2", none()),
        ("'abc' < 5", none()),
        ("1 << -1", none()),
        ("null + 1", none()),
        ("[] + 1", none()),
        ("constant('PHP_INT_MAX')", none()),
        ("1.0 == 1", none()),
        ("0.1 + 0.2 == 0.3", none()),
        ("!true or ~5 == -6", none()),
        ("2 ** 10 ** 2 > 1", none()),
        ("strtoupper(name)", rec.clone()),
        ("array_sum([1, 2, 3])", none()),
        ("age > 18 ? name : 'minor'", rec.clone()),
        ("nope", none()),
    ]
}

fn dialects() -> [Dialect; 2] {
    [Dialect::Php, Dialect::Js]
}

#[test]
fn prepared_matches_evaluate_on_a_corpus_in_both_dialects() {
    let mut compared = 0;
    for dialect in dialects() {
        let el = build(dialect, ExecutionLimits::default());
        for (source, values) in corpus() {
            let expected = el.evaluate(source, &values);
            let names = names_of(&values);
            let got = match el.prepare(source, &names) {
                Ok(prepared) => {
                    let got = prepared.evaluate(&values);
                    // the report is the same too, success or failure
                    let (_, report) = prepared.evaluate_with_report(&values);
                    let (_, expected_report) = el.evaluate_with_report(source, &values);
                    assert_eq!(report, expected_report, "{dialect:?}: {source}");
                    // and so is the cancellable path, with a live token
                    assert_eq!(
                        show(
                            &prepared
                                .evaluate_with_cancellation(&values, &CancellationToken::new())
                        ),
                        show(&expected),
                        "{dialect:?}: {source}"
                    );
                    got
                }
                // an expression that does not parse fails when preparing
                Err(e) => Err(e),
            };
            assert_eq!(show(&got), show(&expected), "{dialect:?}: {source}");
            compared += 1;
        }
    }
    assert_eq!(compared, corpus().len() * 2);
}

#[test]
fn dialects_really_differ() {
    // guards the corpus against comparing two identical code paths
    let php = ExpressionLanguage::with_dialect(Dialect::Php)
        .prepare("'1' + 2", &[])
        .unwrap();
    let js = ExpressionLanguage::with_dialect(Dialect::Js)
        .prepare("'1' + 2", &[])
        .unwrap();
    assert_eq!(php.evaluate(&none()).unwrap(), Value::Int(3));
    assert_eq!(js.evaluate(&none()).unwrap(), Value::from("12"));
    assert_eq!(php.dialect(), Dialect::Php);
    assert_eq!(js.dialect(), Dialect::Js);
}

#[test]
fn accessors_describe_the_expression() {
    let el = ExpressionLanguage::new();
    let names = [Name::new("a"), Name::aliased("this", "container")];
    let prepared = el.prepare("a + 1", &names[..1]).unwrap();
    assert_eq!(prepared.source(), "a + 1");
    assert_eq!(prepared.names(), &names[..1]);
    assert_eq!(prepared.to_string(), "a + 1");
    assert_eq!(prepared.nodes().to_string(), "(a + 1)");
    assert_eq!(
        prepared.parsed().nodes().to_string(),
        prepared.nodes().to_string()
    );
    assert!(format!("{prepared:?}").contains("a + 1"));

    // it is an expression source: the language can evaluate it directly
    let values = vars(&[("a", Value::Int(1))]);
    assert_eq!(el.evaluate(&prepared, &values).unwrap(), Value::Int(2));
}

#[test]
fn the_cache_is_not_touched_when_evaluating() {
    let cache = Arc::new(std::sync::Mutex::new(ArrayCache::new()));
    let el = ExpressionLanguage::with_cache(cache.clone());
    let prepared = el.prepare("a + 1", &[Name::new("a")]).unwrap();
    // preparing parses once, through the cache
    let after_prepare = format!("{:?}", cache.lock().unwrap().len());
    for i in 0..100 {
        let values = vars(&[("a", Value::Int(i))]);
        assert_eq!(prepared.evaluate(&values).unwrap(), Value::Int(i + 1));
    }
    assert_eq!(format!("{:?}", cache.lock().unwrap().len()), after_prepare);
    assert_eq!(cache.lock().unwrap().len(), 1);
}

// ---------------------------------------------------------------------------
// variables
// ---------------------------------------------------------------------------

#[test]
fn an_undeclared_variable_fails_when_preparing() {
    let el = ExpressionLanguage::new();
    let prepare = el.prepare("a + z", &[Name::new("a")]);
    let evaluate = el.evaluate("a + z", &vars(&[("a", Value::Int(1))]));
    match (&prepare, &evaluate) {
        (Err(Error::Syntax(p)), Err(Error::Syntax(e))) => {
            assert!(p.contains("Variable \"z\" is not valid"), "{p}");
            assert_eq!(p, e);
        }
        other => panic!("{other:?}"),
    }
    // `??` guards the read
    let guarded = el.prepare("z ?? 5", &[Name::new("a")]).unwrap();
    assert_eq!(guarded.evaluate(&none()).unwrap(), Value::Int(5));
    // and so do the flags
    let lax = el
        .prepare_with_flags("z + 1", &[], IGNORE_UNKNOWN_VARIABLES)
        .unwrap();
    assert_eq!(
        lax.evaluate(&vars(&[("z", Value::Int(1))])).unwrap(),
        Value::Int(2)
    );
    assert!(el
        .prepare_with_flags("nope(1)", &[], IGNORE_UNKNOWN_FUNCTIONS)
        .is_ok());
}

#[test]
fn a_declared_variable_missing_from_the_values_reads_as_null() {
    let el = ExpressionLanguage::new();
    let names = [Name::new("a"), Name::new("b")];
    let prepared = el.prepare("a + b", &names).unwrap();
    let only_a = vars(&[("a", Value::Int(1))]);
    // documented difference: `evaluate` rejects the expression at parse time
    // because `b` is not among the keys of the values...
    assert!(matches!(
        el.evaluate("a + b", &only_a),
        Err(Error::Syntax(_))
    ));
    // ...the prepared expression reads `b` as null, as `evaluate_nodes` does
    assert_eq!(prepared.evaluate(&only_a).unwrap(), Value::Int(1));
    let parsed = el.parse("a + b", &names, 0).unwrap();
    assert_eq!(
        el.evaluate_nodes(parsed.nodes(), &only_a).unwrap(),
        Value::Int(1)
    );
    // `??` gives the same answer either way
    let coalesce = el.prepare("b ?? 'fallback'", &names).unwrap();
    assert_eq!(coalesce.evaluate(&only_a).unwrap(), Value::from("fallback"));
    assert_eq!(
        el.evaluate("b ?? 'fallback'", &only_a).unwrap(),
        Value::from("fallback")
    );
    // extra values are ignored
    let extra = vars(&[
        ("a", Value::Int(1)),
        ("b", Value::Int(2)),
        ("c", Value::Int(100)),
    ]);
    assert_eq!(prepared.evaluate(&extra).unwrap(), Value::Int(3));
}

#[test]
fn a_name_read_with_coalesce_must_be_declared() {
    // not declared: `z ?? 1` is resolved to the fallback at prepare time,
    // exactly like `parse` with the same names
    let el = ExpressionLanguage::new();
    let prepared = el.prepare("z ?? 1", &[]).unwrap();
    let values = vars(&[("z", Value::Int(9))]);
    assert_eq!(prepared.evaluate(&values).unwrap(), Value::Int(1));
    let declared = el.prepare("z ?? 1", &[Name::new("z")]).unwrap();
    assert_eq!(declared.evaluate(&values).unwrap(), Value::Int(9));
}

// ---------------------------------------------------------------------------
// limits and policy
// ---------------------------------------------------------------------------

#[test]
fn limits_of_the_instance_apply() {
    let el = ExpressionLanguage::builder()
        .limits(ExecutionLimits::default().with_max_operations(5))
        .build()
        .unwrap();
    let prepared = el.prepare("1 + 2 + 3 + 4", &[]).unwrap();
    let expected = el.evaluate("1 + 2 + 3 + 4", &none());
    let got = prepared.evaluate(&none());
    assert_eq!(show(&got), show(&expected));
    match got {
        Err(Error::Limit(e)) => assert_eq!(e.limit, LimitKind::MaxOperations),
        other => panic!("{other:?}"),
    }
    let (_, report) = prepared.evaluate_with_report(&none());
    assert_eq!(report.operations, 6);
    assert_eq!(prepared.limits().max_operations, el.limits().max_operations);
}

#[test]
fn the_adversarial_range_bomb_is_stopped() {
    // 50 ranges of a million elements: ~50M values if nothing stopped it
    let expr = format!("[{}]", vec!["1..999999"; 50].join(", "));
    for dialect in dialects() {
        // untrusted: the evaluation limits stop it
        let el = build(dialect, ExecutionLimits::untrusted());
        let prepared = el.prepare(&*expr, &[]).unwrap();
        let start = Instant::now();
        let got = prepared.evaluate(&none());
        assert!(start.elapsed() < Duration::from_secs(2), "{dialect:?}");
        assert!(matches!(got, Err(Error::Limit(_))), "{dialect:?}: {got:?}");
        assert_eq!(show(&got), show(&el.evaluate(&*expr, &none())));

        // with the parse-time limits lifted, the evaluation limits stop it
        let el = build(
            dialect,
            ExecutionLimits::untrusted()
                .with_max_expression_length(None)
                .with_max_tokens(None)
                .with_max_ast_nodes(None),
        );
        let prepared = el.prepare(&*expr, &[]).unwrap();
        let start = Instant::now();
        let got = prepared.evaluate(&none());
        assert!(start.elapsed() < Duration::from_secs(2), "{dialect:?}");
        match &got {
            Err(Error::Limit(e)) => assert_eq!(e.limit, LimitKind::MaxRangeLength),
            other => panic!("{dialect:?}: {other:?}"),
        }
        assert_eq!(show(&got), show(&el.evaluate(&*expr, &none())));

        // each record of a batch is stopped on its own, in parallel too
        let records = vec![none(); 8];
        for result in prepared.evaluate_many_parallel(&records, 4) {
            assert_eq!(show(&result), show(&got));
        }
    }
}

#[test]
fn the_budget_is_fresh_for_every_record() {
    let el = ExpressionLanguage::builder()
        .limits(ExecutionLimits::default().with_max_operations(5))
        .build()
        .unwrap();
    // 3 operations per record: 300 of them would blow a shared budget of 5
    let prepared = el.prepare("n + 1", &[Name::new("n")]).unwrap();
    let records: Vec<Values> = (0..300).map(|n| vars(&[("n", Value::Int(n))])).collect();
    for results in [
        prepared.evaluate_many(&records),
        prepared.evaluate_many_parallel(&records, 4),
    ] {
        assert_eq!(results.len(), 300);
        for (n, result) in results.into_iter().enumerate() {
            assert_eq!(result.unwrap(), Value::Int(n as i64 + 1));
        }
    }
}

#[test]
fn the_access_policy_applies() {
    let policy = AccessPolicy::allow_all()
        .deny_function("max")
        .deny_property("*.password");
    let el = ExpressionLanguage::builder()
        .policy(policy)
        .build()
        .unwrap();

    // a denied function is refused when preparing, like when parsing
    let prepare = el.prepare("max(1, 2)", &[]);
    assert!(matches!(prepare, Err(Error::AccessDenied { .. })));
    assert_eq!(
        show(&prepare.map(|p| p.evaluate(&none()).unwrap())),
        show(&el.evaluate("max(1, 2)", &none()))
    );

    // a property is refused when evaluating
    let user = Value::Object(Arc::new(
        DynObject::new("User")
            .property("name", "ann")
            .property("password", "secret"),
    ));
    let values = vars(&[("user", user)]);
    let names = names_of(&values);
    let name = el.prepare("user.name", &names).unwrap();
    assert_eq!(name.evaluate(&values).unwrap(), Value::from("ann"));
    let password = el.prepare("user.password", &names).unwrap();
    let got = password.evaluate(&values);
    assert!(matches!(got, Err(Error::AccessDenied { .. })), "{got:?}");
    assert_eq!(show(&got), show(&el.evaluate("user.password", &values)));
    assert!(!password.policy().is_function_allowed("max"));
}

#[test]
fn deny_all_policy_with_an_allow_list() {
    let el = ExpressionLanguage::builder()
        .limits(ExecutionLimits::untrusted())
        .policy(AccessPolicy::deny_all().allow_functions(["min", "max"]))
        .build()
        .unwrap();
    assert!(el.prepare("max(1, 2)", &[]).is_ok());
    assert!(matches!(
        el.prepare("count([1])", &[]),
        Err(Error::AccessDenied { .. })
    ));
}

#[test]
fn a_prepared_expression_is_a_snapshot() {
    let mut el = ExpressionLanguage::new();
    el.register("answer", |_| "42".to_owned(), |_, _| Ok(Value::Int(42)))
        .unwrap();
    let prepared = el.prepare("answer() + 1", &[]).unwrap();
    // the instance goes away, the prepared expression keeps what it needs
    drop(el);
    assert_eq!(prepared.evaluate(&none()).unwrap(), Value::Int(43));
}

// ---------------------------------------------------------------------------
// batches and threads
// ---------------------------------------------------------------------------

fn numbered(count: usize) -> Vec<Values> {
    (0..count)
        .map(|n| vars(&[("n", Value::Int(n as i64))]))
        .collect()
}

#[test]
fn evaluate_many_keeps_order_and_errors() {
    let el = ExpressionLanguage::new();
    let prepared = el.prepare("100 / (n - 3)", &[Name::new("n")]).unwrap();
    let records = numbered(10);
    let results = prepared.evaluate_many(&records);
    assert_eq!(results.len(), 10);
    for (n, result) in results.iter().enumerate() {
        let expected = el.evaluate("100 / (n - 3)", &records[n]);
        assert_eq!(show(result), show(&expected), "record {n}");
    }
    // record 3 is a division by zero, the others went on
    assert!(matches!(results[3], Err(Error::DivisionByZero(_))));
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 9);
    assert!(prepared.evaluate_many(&[]).is_empty());
}

#[test]
fn parallel_equals_sequential_for_any_thread_count_and_size() {
    for dialect in dialects() {
        let el = build(dialect, ExecutionLimits::default());
        // every 7th record fails, every 5th is a float, to mix the outcomes
        let prepared = el
            .prepare("n % 5 == 0 ? n / 2.0 : 100 / (n % 7)", &[Name::new("n")])
            .unwrap();
        for count in [0, 1, 2, 3, 17, 64, 1000, 5000] {
            let records = numbered(count);
            let expected: Vec<String> = prepared.evaluate_many(&records).iter().map(show).collect();
            for threads in [0, 1, 2, 3, 4, 8, 64] {
                let got: Vec<String> = prepared
                    .evaluate_many_parallel(&records, threads)
                    .iter()
                    .map(show)
                    .collect();
                assert_eq!(
                    got, expected,
                    "{dialect:?}, {count} records, {threads} threads"
                );
            }
        }
    }
}

#[test]
fn parallel_results_are_in_record_order() {
    let prepared = ExpressionLanguage::new()
        .prepare("n", &[Name::new("n")])
        .unwrap();
    let records = numbered(20_000);
    let results = prepared.evaluate_many_parallel(&records, 8);
    assert_eq!(results.len(), records.len());
    for (n, result) in results.into_iter().enumerate() {
        assert_eq!(result.unwrap(), Value::Int(n as i64));
    }
}

#[test]
fn threads_zero_uses_the_available_parallelism() {
    let prepared = ExpressionLanguage::new()
        .prepare("n * 3", &[Name::new("n")])
        .unwrap();
    let records = numbered(3000);
    assert_eq!(
        prepared.evaluate_many_parallel(&records, 0),
        prepared.evaluate_many(&records)
    );
}

#[test]
fn custom_functions_are_called_once_per_record_across_threads() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let mut el = ExpressionLanguage::new();
    el.register(
        "tick",
        |_| "0".to_owned(),
        move |_, args| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(args[0].clone())
        },
    )
    .unwrap();
    let prepared = el.prepare("tick(n) + 1", &[Name::new("n")]).unwrap();
    let records = numbered(10_000);
    let results = prepared.evaluate_many_parallel(&records, 6);
    assert_eq!(calls.load(Ordering::SeqCst), 10_000);
    for (n, result) in results.into_iter().enumerate() {
        assert_eq!(result.unwrap(), Value::Int(n as i64 + 1));
    }
}

#[test]
fn a_prepared_expression_can_be_shared_between_threads() {
    is_send_sync::<PreparedExpression>();
    is_send_sync::<Arc<PreparedExpression>>();

    let prepared = ExpressionLanguage::new()
        .prepare("n * n", &[Name::new("n")])
        .unwrap();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|t| {
                let prepared = prepared.clone();
                scope.spawn(move || {
                    for n in 0..500 {
                        let values = vars(&[("n", Value::Int(n + t))]);
                        assert_eq!(
                            prepared.evaluate(&values).unwrap(),
                            Value::Int((n + t) * (n + t))
                        );
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
    });
}

// ---------------------------------------------------------------------------
// cancellation
// ---------------------------------------------------------------------------

#[test]
fn a_cancelled_token_stops_a_single_evaluation() {
    let prepared = ExpressionLanguage::new().prepare("1 + 1", &[]).unwrap();
    let token = CancellationToken::new();
    assert_eq!(
        prepared
            .evaluate_with_cancellation(&none(), &token)
            .unwrap(),
        Value::Int(2)
    );
    token.cancel();
    assert_eq!(
        prepared.evaluate_with_cancellation(&none(), &token),
        Err(Error::Cancelled)
    );
    // the plain evaluation is unaffected: the token is not stored anywhere
    assert_eq!(prepared.evaluate(&none()).unwrap(), Value::Int(2));
}

#[test]
fn cancelling_from_another_thread_stops_a_long_evaluation() {
    // a function that spins until the token is cancelled by the main thread
    let token = CancellationToken::new();
    let mut el = ExpressionLanguage::new();
    let started = Arc::new(AtomicUsize::new(0));
    let flag = started.clone();
    el.register(
        "started",
        |_| "0".to_owned(),
        move |_, _| {
            flag.fetch_add(1, Ordering::SeqCst);
            Ok(Value::Int(1))
        },
    )
    .unwrap();
    // many operations after the call: only the cancellation can end it early
    let expr = format!("started() + count([{}])", vec!["1"; 3000].join(", "));
    let prepared = el.prepare(&*expr, &[]).unwrap();

    let worker = {
        let token = token.clone();
        let prepared = prepared.clone();
        std::thread::spawn(move || {
            let mut results = Vec::new();
            for _ in 0..100_000 {
                let r = prepared.evaluate_with_cancellation(&Values::new(), &token);
                let stop = r.is_err();
                results.push(r);
                if stop {
                    break;
                }
            }
            results
        })
    };
    while started.load(Ordering::SeqCst) == 0 {
        std::thread::yield_now();
    }
    token.cancel();
    let results = worker.join().unwrap();
    assert_eq!(results.last().unwrap(), &Err(Error::Cancelled));
}

#[test]
fn cancellation_stops_a_parallel_batch() {
    let token = CancellationToken::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let (counter, cancel) = (calls.clone(), token.clone());
    let mut el = ExpressionLanguage::new();
    el.register(
        "tick",
        |_| "0".to_owned(),
        move |_, _| {
            if counter.fetch_add(1, Ordering::SeqCst) == 100 {
                cancel.cancel();
            }
            Ok(Value::Int(1))
        },
    )
    .unwrap();
    let prepared = el.prepare("tick() + tick()", &[]).unwrap();
    let records = vec![Values::new(); 4000];
    let results = prepared.evaluate_many_parallel_with_cancellation(&records, 4, &token);

    assert_eq!(results.len(), records.len(), "one result per record");
    let ok = results.iter().filter(|r| r.is_ok()).count();
    let cancelled = results
        .iter()
        .filter(|r| **r == Err(Error::Cancelled))
        .count();
    assert_eq!(ok + cancelled, records.len(), "nothing else can happen");
    assert!(ok >= 50, "the batch ran until the token fired: {ok}");
    assert!(cancelled > 0, "the batch was stopped");
    // the call that fires is the 101st: afterwards nothing new starts
    assert!(calls.load(Ordering::SeqCst) < 4000 * 2);
    // the last records were never run
    assert_eq!(results.last().unwrap(), &Err(Error::Cancelled));
}

#[test]
fn a_pre_cancelled_batch_fails_every_record() {
    let prepared = ExpressionLanguage::new().prepare("1", &[]).unwrap();
    let token = CancellationToken::new();
    token.cancel();
    let records = vec![Values::new(); 100];
    for threads in [1, 4] {
        let results = prepared.evaluate_many_parallel_with_cancellation(&records, threads, &token);
        assert_eq!(results.len(), 100);
        assert!(results.iter().all(|r| *r == Err(Error::Cancelled)));
    }
}

// ---------------------------------------------------------------------------
// the builder, the compiled language, a deterministic mini property test
// ---------------------------------------------------------------------------

#[test]
fn works_through_the_builder() {
    let el = ExpressionLanguage::builder()
        .dialect(Dialect::Js)
        .limits(ExecutionLimits::untrusted())
        .provider(&StringProvider)
        .function(ExpressionFunction::simple("answer", |_| Ok(Value::Int(42))))
        .build()
        .unwrap();
    let prepared = el
        .prepare("strtoupper(s) ~ answer()", &[Name::new("s")])
        .unwrap();
    assert_eq!(prepared.dialect(), Dialect::Js);
    let values = vars(&[("s", Value::from("ab"))]);
    assert_eq!(prepared.evaluate(&values).unwrap(), Value::from("AB42"));
    assert_eq!(
        show(&prepared.evaluate(&values)),
        show(&el.evaluate("strtoupper(s) ~ answer()", &values))
    );
}

#[test]
fn a_precompiled_expression_is_prepared_from_its_stored_nodes() {
    let precompiler = CompiledExpressionLanguage::new(ExpressionLanguage::new());
    let compiled = precompiler.precompile(["a + b", "a ?? 7"]);
    let el = CompiledExpressionLanguage::with_compiled(ExpressionLanguage::new(), compiled);

    let names = [Name::new("a"), Name::new("b")];
    let prepared = el.prepare("a + b", &names).unwrap();
    let values = vars(&[("a", Value::Int(1)), ("b", Value::Int(2))]);
    assert_eq!(prepared.evaluate(&values).unwrap(), Value::Int(3));
    assert_eq!(
        show(&prepared.evaluate(&values)),
        show(&el.evaluate("a + b", &values))
    );

    // the same error as `lint` for an undeclared variable
    let missing = el.prepare("a + b", &names[..1]);
    let linted = el.lint("a + b", &names[..1], 0);
    assert!(matches!(missing, Err(Error::Syntax(_))));
    assert_eq!(missing.map(|_| ()), linted);

    // an expression that was not precompiled is prepared the usual way
    let other = el.prepare("a * 2", &names[..1]).unwrap();
    assert_eq!(other.evaluate(&values).unwrap(), Value::Int(2));

    // `a ?? 7` was stored without knowing the names: `a` is read from the values
    let coalesce = el.prepare("a ?? 7", &[]).unwrap();
    assert_eq!(coalesce.evaluate(&values).unwrap(), Value::Int(1));
    assert_eq!(coalesce.evaluate(&none()).unwrap(), Value::Int(7));
}

/// A tiny deterministic generator (no dependency): xorshift64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn random_records_give_identical_results_everywhere() {
    let sources = [
        "a * b + c > 10",
        "a % (b + 1) == 0 ? a ~ '-' ~ b : c",
        "(a + b) / (c - 2)",
        "a in [1, 2, 3] or b not in [4, 5]",
        "a ?? b ?? c",
        "a < b ? a : b",
        "[a, b, c][a % 3]",
        "a ** 2 - b * c",
    ];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let pick = |rng: &mut Rng| match rng.next() % 6 {
        0 => Value::Null,
        1 => Value::Float((rng.next() % 1000) as f64 / 8.0),
        2 => Value::from(format!("s{}", rng.next() % 10)),
        3 => Value::Bool(rng.next() % 2 == 0),
        _ => Value::Int((rng.next() % 21) as i64 - 10),
    };
    let records: Vec<Values> = (0..400)
        .map(|_| {
            vars(&[
                ("a", pick(&mut rng)),
                ("b", pick(&mut rng)),
                ("c", pick(&mut rng)),
            ])
        })
        .collect();
    let names = [Name::new("a"), Name::new("b"), Name::new("c")];
    for dialect in dialects() {
        let el = build(dialect, ExecutionLimits::default());
        for source in sources {
            let prepared = el.prepare(source, &names).unwrap();
            let sequential = prepared.evaluate_many(&records);
            let parallel = prepared.evaluate_many_parallel(&records, 3);
            for (i, record) in records.iter().enumerate() {
                let expected = show(&el.evaluate(source, record));
                assert_eq!(show(&sequential[i]), expected, "{dialect:?} {source} #{i}");
                assert_eq!(show(&parallel[i]), expected, "{dialect:?} {source} #{i}");
            }
        }
    }
}
