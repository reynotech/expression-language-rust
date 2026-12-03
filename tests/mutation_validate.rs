//! The validator against the evaluator: with one variable of each static kind,
//! an `Error` diagnostic and a failing evaluation must go together (survivors
//! and uncovered branches of the operand checks in `src/validate.rs`).

use expression_language::schema::{Schema, Type};
use expression_language::Severity;
use expression_language::*;

const NAMES: [&str; 6] = ["nil", "flag", "int", "dec", "text", "list"];

fn schema() -> Schema {
    Schema::new()
        .field("nil", Type::Null)
        .boolean("flag")
        .integer("int")
        .float("dec")
        .string("text")
        .array("list", Type::Integer)
        .closed()
}

fn values() -> Values {
    let mut values = Values::new();
    values.insert("nil".into(), Value::Null);
    values.insert("flag".into(), Value::Bool(true));
    values.insert("int".into(), Value::Int(3));
    values.insert("dec".into(), Value::Float(2.5));
    values.insert("text".into(), Value::from("ab"));
    values.insert("list".into(), Value::list([Value::Int(1), Value::Int(2)]));
    values
}

fn expressions() -> Vec<String> {
    let mut all = Vec::new();
    for a in NAMES {
        for op in ["not", "-", "+", "~"] {
            all.push(format!("{op} {a}"));
        }
        for b in NAMES {
            for op in [
                "+",
                "-",
                "*",
                "/",
                "%",
                "**",
                "~",
                "&",
                "|",
                "^",
                "<<",
                ">>",
                "and",
                "or",
                "xor",
                "<",
                "<=",
                ">",
                ">=",
                "==",
                "!=",
                "in",
                "not in",
                "contains",
                "starts with",
                "ends with",
                "matches",
                "..",
            ] {
                all.push(format!("{a} {op} {b}"));
            }
        }
    }
    all
}

fn instance(dialect: Dialect) -> ExpressionLanguage {
    let mut el = ExpressionLanguage::new();
    el.set_dialect(dialect).unwrap();
    el
}

fn operator(source: &str) -> &str {
    let words: Vec<&str> = source.split(' ').collect();
    match words.as_slice() {
        [op, _] => op,
        [_, op, _] => op,
        [_, first, second, _] => &source[words[0].len() + 1..][..first.len() + 1 + second.len()],
        _ => unreachable!("{source}"),
    }
}

/// An `Error` is only for a provable failure: it never appears on an
/// expression that evaluates.
#[test]
fn errors_are_only_reported_for_expressions_that_fail() {
    for dialect in [Dialect::Php, Dialect::Js, Dialect::Strict] {
        let el = instance(dialect);
        for source in expressions() {
            let found = el.validate(&source, &schema()).unwrap();
            if found.iter().any(|d| d.severity == Severity::Error) {
                assert!(
                    el.evaluate(&source, &values()).is_err(),
                    "{dialect:?} {source}: {found:?}"
                );
            }
        }
    }
}

/// `docs/strict-dialect.md` 19.4: the operand kinds these operators reject are
/// reported as errors.
#[test]
fn strict_operand_kinds_are_errors() {
    const CHECKED: [&str; 15] = [
        "+",
        "-",
        "*",
        "/",
        "%",
        "**",
        "~",
        "&",
        "|",
        "^",
        "<<",
        ">>",
        "matches",
        "contains",
        "starts with",
    ];
    let el = instance(Dialect::Strict);
    for source in expressions() {
        let op = operator(&source);
        // `not` is a documented gap; a pattern is only checked at run time
        if !(CHECKED.contains(&op) || op == "ends with") || source == "text matches text" {
            continue;
        }
        if el.evaluate(&source, &values()).is_err() {
            let found = el.validate(&source, &schema()).unwrap();
            assert!(
                found.iter().any(|d| d.severity == Severity::Error),
                "{source}: {found:?}"
            );
        }
    }
}

/// In the other dialects a failing expression gets at least a diagnostic.
/// Ranges and regular expressions are documented as unchecked; the PHP bit
/// operators say nothing about a string that may not be numeric.
#[test]
fn failing_operands_are_not_passed_over_in_silence() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = instance(dialect);
        for source in expressions() {
            let op = operator(&source);
            if matches!(op, ".." | "matches")
                || (matches!(op, "&" | "|" | "^" | "<<" | ">>") && source.contains("text"))
            {
                continue;
            }
            if el.evaluate(&source, &values()).is_err() {
                let found = el.validate(&source, &schema()).unwrap();
                assert!(!found.is_empty(), "{dialect:?} {source}");
            }
        }
    }
}
