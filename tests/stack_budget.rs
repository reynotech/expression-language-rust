//! Stack use of the recursive-descent parser (audit M3).
//!
//! * `deepest_inputs_lint_on_a_small_stack` is the regression test: the
//!   deepest accepted input of every kind must lint on a thread with
//!   [`BUDGET`] bytes of stack.
//! * `measure_stack_per_level` (ignored) prints the minimal thread stack and
//!   the bytes per nesting level of every kind, for parsing and evaluating:
//!
//! ```text
//! cargo test --test stack_budget -- --ignored --nocapture measure
//! cargo test --release --test stack_budget -- --ignored --nocapture measure
//! ```
//!
//! A stack overflow aborts the process, so the measurement runs every probe in
//! a child process (this test binary again, running `probe_child`).

use expression_language::{ExpressionLanguage, Lexer, Parser, Value, Values};
use std::process::{Command, Stdio};

/// The stack the deepest accepted inputs must fit in.
const BUDGET: usize = 512 * 1024;

/// (kind, prefix, core, suffix): the input of depth `n` is
/// `prefix * n + core + suffix * n`.
const KINDS: &[(&str, &str, &str, &str)] = &[
    ("parentheses", "(", "a", ")"),
    ("unary", "!", "a", ""),
    ("arrays", "[", "a", "]"),
    ("hashes", "{k:", "a", "}"),
    ("hash keys", "{(", "a", "):1}"),
    ("ternary", "a ? ", "a", " : a"),
    ("short ternary", "a ?: ", "a", ""),
    ("coalesce", "a ?? ", "a", ""),
    ("power", "a ** ", "a", ""),
    ("calls", "f(", "a", ")"),
    ("method args", "a.m(", "a", ")"),
    ("index", "a[", "a", "]"),
    ("member chain", "", "a", ".b"),
    ("binary chain", "", "a", " + a"),
];

fn source(kind: &str, n: usize) -> String {
    let (_, prefix, core, suffix) = KINDS.iter().find(|k| k.0 == kind).expect("kind");
    format!("{}{}{}", prefix.repeat(n), core, suffix.repeat(n))
}

fn lint(source: &str) -> bool {
    let flags = expression_language::IGNORE_UNKNOWN_VARIABLES
        | expression_language::IGNORE_UNKNOWN_FUNCTIONS;
    let tokens = Lexer::new().tokenize(source).expect("lexes");
    Parser::default().lint(tokens, &[], flags).is_ok()
}

fn on_stack<T: Send + 'static>(bytes: usize, f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(bytes)
        .spawn(f)
        .expect("spawns")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// The largest depth of `kind` the parser accepts.
fn max_depth(kind: &'static str) -> usize {
    on_stack(64 << 20, move || {
        let (mut low, mut high) = (1, 600);
        assert!(lint(&source(kind, low)), "{kind}: depth 1 must parse");
        assert!(!lint(&source(kind, high)), "{kind}: must have a limit");
        while high - low > 1 {
            let mid = (low + high) / 2;
            if lint(&source(kind, mid)) {
                low = mid;
            } else {
                high = mid;
            }
        }
        low
    })
}

#[test]
fn deepest_inputs_lint_on_a_small_stack() {
    for &(kind, ..) in KINDS {
        let depth = max_depth(kind);
        assert!(depth >= 120, "{kind}: only {depth} levels accepted");
        // accepted at the limit, and rejected (not overflowing) beyond it
        let (deepest, too_deep) = (source(kind, depth), source(kind, depth + 300));
        on_stack(BUDGET, move || {
            assert!(lint(&deepest), "{kind}");
            assert!(!lint(&too_deep), "{kind}");
        });
    }
}

const PROBE: &str = "STACK_PROBE";

/// Child side of the measurement: `STACK_PROBE=mode:kind:depth:bytes`.
#[test]
#[ignore = "helper of measure_stack_per_level"]
fn probe_child() {
    let Ok(spec) = std::env::var(PROBE) else {
        return;
    };
    let mut parts = spec.split(':');
    let mode = parts.next().unwrap().to_owned();
    let kind = parts.next().unwrap();
    let depth: usize = parts.next().unwrap().parse().unwrap();
    let bytes: usize = parts.next().unwrap().parse().unwrap();
    let source = source(kind, depth);
    match mode.as_str() {
        "lint" => on_stack(bytes, move || assert!(lint(&source))),
        "eval" => {
            // parse (and drop the tree) on a big stack, evaluate on the probed one
            on_stack(64 << 20, move || {
                let language = ExpressionLanguage::new();
                let flags = expression_language::IGNORE_UNKNOWN_VARIABLES
                    | expression_language::IGNORE_UNKNOWN_FUNCTIONS;
                let parsed = language.parse(source.as_str(), &[], flags).expect("parses");
                let values = Values::from([("a".to_owned(), Value::Int(1))]);
                std::thread::scope(|scope| {
                    std::thread::Builder::new()
                        .stack_size(bytes)
                        .spawn_scoped(scope, || {
                            // an error result (wrong types) is fine, an overflow is not
                            let _ = language.evaluate_nodes(parsed.nodes(), &values);
                        })
                        .expect("spawns");
                });
            })
        }
        other => panic!("unknown mode {other}"),
    }
}

fn survives(mode: &str, kind: &str, depth: usize, bytes: usize) -> bool {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "probe_child", "--ignored", "--test-threads=1"])
        .env(PROBE, format!("{mode}:{kind}:{depth}:{bytes}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("runs the probe")
        .success()
}

/// The minimal thread stack, to 4 KiB.
fn minimal_stack(mode: &str, kind: &str, depth: usize) -> usize {
    const STEP: usize = 4 * 1024;
    let (mut low, mut high) = (0, (32 << 20) / STEP);
    assert!(survives(mode, kind, depth, high * STEP), "{mode} {kind}");
    while high - low > 1 {
        let mid = (low + high) / 2;
        if survives(mode, kind, depth, mid * STEP) {
            high = mid;
        } else {
            low = mid;
        }
    }
    high * STEP
}

#[test]
#[ignore = "measurement, run with --nocapture"]
fn measure_stack_per_level() {
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    println!("profile: {profile}");
    println!("mode  kind            depth  min stack KiB  bytes/level");
    for mode in ["lint", "eval"] {
        for &(kind, ..) in KINDS {
            let depth = max_depth(kind);
            let half = depth / 2;
            let (full, part) = (
                minimal_stack(mode, kind, depth),
                minimal_stack(mode, kind, half),
            );
            let per_level = full.saturating_sub(part) / (depth - half);
            println!(
                "{mode:<5} {kind:<15} {depth:>5}  {:>13}  {per_level:>11}",
                full / 1024
            );
        }
    }
}
