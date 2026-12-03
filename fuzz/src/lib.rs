//! Shared helpers of the fuzz targets.
//!
//! Input layout used by every target: the expression text, then optionally a
//! `0xFF` byte (never part of valid UTF-8, so it cannot occur in a text that
//! round-trips) followed by bytes that describe the variables, see
//! [`values_from`].

use expression_language::providers::{ArrayProvider, DateProvider, MathProvider, StringProvider};
use expression_language::*;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub const DIALECTS: [Dialect; 3] = [Dialect::Php, Dialect::Js, Dialect::Strict];

/// The position of `dialect` in [`DIALECTS`].
fn index(dialect: Dialect) -> usize {
    DIALECTS.iter().position(|d| *d == dialect).unwrap_or(0)
}

/// An evaluation under `untrusted()` finishes in milliseconds; this only has to
/// catch a hang (libFuzzer's own `-timeout` is the second net).
pub const TIME_CEILING: Duration = Duration::from_secs(5);

/// Expression text and variable bytes of one input.
pub fn split(data: &[u8]) -> (String, &[u8]) {
    match data.iter().position(|&b| b == 0xFF) {
        Some(i) => (
            String::from_utf8_lossy(&data[..i]).into_owned(),
            &data[i + 1..],
        ),
        None => (String::from_utf8_lossy(data).into_owned(), &[]),
    }
}

/// A few variables built from `bytes`: with no bytes the fixed set the test
/// fixtures use (`a`..`e` are the integers 1..5 plus a string, a list, a hash
/// and an object); otherwise each byte pair picks a name (`a`..`h`), a kind and
/// a payload.
pub fn values_from(bytes: &[u8]) -> Values {
    let mut values = Values::new();
    if bytes.is_empty() {
        for (name, n) in [("a", 1), ("b", 2), ("c", 3), ("d", 4), ("e", 5)] {
            values.insert(name.into(), Value::Int(n));
        }
        values.insert("s".into(), Value::from("héllo"));
        values.insert(
            "arr".into(),
            Value::list([Value::Int(1), Value::Int(2), Value::from("x")]),
        );
        values.insert("h".into(), Value::hash([("k", Value::Int(1))]));
        values.insert(
            "o".into(),
            DynObject::new("O")
                .property("p", 1)
                .method("m", |args| Ok(Value::Int(args.len() as i64)))
                .into_value(),
        );
        return values;
    }
    let mut i = 0;
    while i < bytes.len() && values.len() < 8 {
        let name = (b'a' + bytes[i] % 8) as char;
        let kind = bytes[i] / 8 % 8;
        let payload = &bytes[(i + 1).min(bytes.len())..bytes.len().min(i + 9)];
        let int = payload.iter().fold(0i64, |acc, b| {
            acc.wrapping_mul(257).wrapping_add(i64::from(*b))
        });
        let value = match kind {
            0 => Value::Null,
            1 => Value::Bool(int % 2 == 0),
            2 => Value::Int(int),
            3 => Value::Float(f64::from_bits(int as u64)),
            4 => Value::String(String::from_utf8_lossy(payload).into_owned()),
            5 => Value::list(payload.iter().map(|b| Value::Int(i64::from(*b)))),
            6 => Value::hash(
                payload
                    .iter()
                    .map(|b| (format!("k{}", b % 4), Value::Int(i64::from(*b)))),
            ),
            _ => DynObject::new("O")
                .property("p", int)
                .method("m", |args| Ok(Value::Int(args.len() as i64)))
                .into_value(),
        };
        values.insert(name.to_string(), value);
        i += 1 + payload.len();
    }
    values
}

pub fn names_of(values: &Values) -> Vec<Name> {
    values.keys().map(|k| Name::new(k.as_str())).collect()
}

fn quiet() -> DeprecationHandler {
    Arc::new(|_| {})
}

/// The shared engines: strict limits, every provider.
pub fn untrusted(dialect: Dialect) -> &'static ExpressionLanguage {
    static ENGINES: OnceLock<[ExpressionLanguage; 3]> = OnceLock::new();
    let engines = ENGINES.get_or_init(|| DIALECTS.map(|d| build(d, ExecutionLimits::untrusted())));
    &engines[index(dialect)]
}

/// Engines for the parser: the strict profile except for the syntax-tree depth, which is
/// raised towards the parser's own cap (a debug or sanitizer build overflows the stack
/// before 256 levels, so not all the way).
pub fn deep_parser(dialect: Dialect) -> &'static ExpressionLanguage {
    static ENGINES: OnceLock<[ExpressionLanguage; 3]> = OnceLock::new();
    let engines = ENGINES.get_or_init(|| {
        DIALECTS.map(|d| {
            build(
                d,
                ExecutionLimits::untrusted()
                    .with_max_ast_depth(96)
                    .with_max_expression_length(None)
                    .with_max_tokens(None)
                    .with_max_ast_nodes(None),
            )
        })
    });
    &engines[index(dialect)]
}

fn build(dialect: Dialect, limits: ExecutionLimits) -> ExpressionLanguage {
    ExpressionLanguage::builder()
        .dialect(dialect)
        .limits(limits)
        .deprecation_handler(quiet())
        .provider(&MathProvider)
        .provider(&StringProvider)
        .provider(&ArrayProvider)
        .provider(&DateProvider)
        .build()
        .expect("the fuzz engine builds")
}

/// Fails (the fuzzer records a crash) when `started` is older than [`TIME_CEILING`].
pub fn check_time(started: Instant, what: &str, dialect: Dialect, input: &str) {
    let elapsed = started.elapsed();
    assert!(
        elapsed < TIME_CEILING,
        "SLOW: {what} took {elapsed:?} ({dialect:?}) for input {input:?}"
    );
}

/// Token cursors never go backwards and stay inside the text; the stream ends with EOF.
pub fn check_tokens(stream: &TokenStream, dialect: Dialect, text: &str) {
    let tokens = stream.tokens();
    assert_eq!(tokens.last().map(|t| t.kind), Some(TokenType::Eof));
    let limit = match dialect {
        Dialect::Js => text.encode_utf16().count(),
        _ => text.len(),
    } + 1;
    let mut previous = 0;
    for token in tokens {
        assert!(token.cursor >= previous, "cursors go backwards in {text:?}");
        assert!(token.cursor <= limit, "cursor past the end in {text:?}");
        previous = token.cursor;
    }
}
