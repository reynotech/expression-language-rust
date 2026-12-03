//! Running rules written by users: Strict dialect, execution limits, a
//! deny-by-default access policy, a schema check before storing a rule and a
//! cancellation watchdog.
//!
//! ```text
//! cargo run --example untrusted_rules
//! ```

use expression_language::schema::Schema;
use expression_language::{
    AccessPolicy, CancellationToken, Dialect, DynObject, Error, ExecutionLimits,
    ExpressionLanguage, Result, Severity, Value, Values,
};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// The recommended starting profile for rules you did not write.
fn sandbox() -> Result<ExpressionLanguage> {
    ExpressionLanguage::builder()
        // no implicit coercions: a wrong kind is an error, never a silent answer
        .dialect(Dialect::Strict)
        // bounds on length, depth, operations, calls and value sizes
        .limits(ExecutionLimits::untrusted())
        // nothing is reachable until it is listed
        .policy(
            AccessPolicy::deny_all()
                .allow_functions(["min", "max", "len", "intdiv"])
                .allow_properties(["user.name", "user.age"]),
        )
        .build()
}

/// Reject a rule when it is submitted rather than when it runs.
fn check(el: &ExpressionLanguage, source: &str) -> Result<Vec<String>> {
    let schema = Schema::new()
        .string("user.name")
        .integer("user.age")
        .integer("total")
        .closed();
    // the policy rules on functions are enforced here too
    el.lint(source, &["user".into(), "total".into()], 0)?;
    Ok(el
        .validate(source, &schema)?
        .into_iter()
        .filter(|d| d.severity >= Severity::Warning)
        .map(|d| d.to_string())
        .collect())
}

/// Evaluates on the current thread while a watchdog cancels after `deadline`.
/// Cancellation is checked every 64 operations and before every call; it cannot
/// interrupt a host function that is already running.
fn evaluate_with_deadline(
    el: &ExpressionLanguage,
    source: &str,
    values: &Values,
    deadline: Duration,
) -> Result<Value> {
    let token = CancellationToken::new();
    let watchdog_token = token.clone();
    let (done, finished) = mpsc::channel::<()>();
    let watchdog = thread::spawn(move || {
        if finished.recv_timeout(deadline) == Err(mpsc::RecvTimeoutError::Timeout) {
            watchdog_token.cancel();
        }
    });
    let result = el.evaluate_with_cancellation(source, values, &token);
    drop(done);
    watchdog.join().expect("watchdog thread");
    result
}

fn main() -> Result<()> {
    let el = sandbox()?;
    let user = DynObject::new("User")
        .property("name", "Ada")
        .property("age", 36)
        .property("password", "hunter2")
        .into_value();
    let values = Values::from_iter([
        ("user".to_owned(), user),
        ("total".to_owned(), Value::Int(250)),
    ]);

    let good = "user.age >= 18 and total > 100";
    assert!(check(&el, good)?.is_empty());
    let answer = evaluate_with_deadline(&el, good, &values, Duration::from_millis(100))?;
    println!("allowed   {good:<40} => {answer:?}");

    // each of these is stopped by a different layer
    let bomb = format!("max({}) > 0", vec!["max(1..9999)"; 60].join(", "));
    let attacks = [
        ("secret property", "user.password"),
        ("unlisted function", "constant('PHP_OS')"),
        ("coercion", "total + '1'"),
        ("overflow", "9223372036854775807 + total"),
        ("huge range", "len('a') in 1..1000000000"),
        ("allocation bomb", bomb.as_str()),
    ];
    for (what, source) in attacks {
        let error = el
            .evaluate(source, &values)
            .expect_err("the sandbox must refuse this");
        println!("refused   {what:<18} {error}");
        assert!(matches!(
            error,
            Error::AccessDenied { .. } | Error::Type(_) | Error::Arithmetic(_) | Error::Limit(_)
        ));
    }

    // validation catches mistakes before the rule is saved
    for finding in check(&el, "user.agee > 18")? {
        println!("rejected  {finding}");
    }
    Ok(())
}
