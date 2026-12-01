#![no_main]
//! `dump()` of a parsed tree must parse again to a tree with the same `dump()`.
//!
//! The JS dump has documented gaps (see `tests/regressions.rs`, ids JS-DUMP-*): it follows the
//! TypeScript port, which prints hashes in JS object order, drops the parentheses of `??` and of
//! literal receivers... A JS dump is therefore only checked when it holds none of those shapes.
//! The PHP one is checked unconditionally, except for the non-finite floats (`INF`, `NAN`), which
//! have no literal syntax (DUMP-1).
//!
//! Only the declared variables are accepted, and a dump holding an undefined variable guarded by
//! `??` is skipped: `q ?? 1` is dumped as `q ?? null`, which grows every time it is parsed again
//! (DUMP-2). A variable named like an operator word (`in*t`) cannot be dumped back either (DUMP-3).
use expression_language::*;
use expression_language_fuzz::*;
use libfuzzer_sys::fuzz_target;
use std::time::Instant;

/// `1.p`, `1[0]`, `"a".p`, `null.p()`: a member access or index right after a scalar literal.
fn has_literal_receiver(dump: &str) -> bool {
    let chars: Vec<char> = dump.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if i == 0 || !(c == '.' || c == '[') {
            continue;
        }
        let previous = chars[i - 1];
        if previous == '"' || previous == '\'' {
            // the closing quote of a string literal (a quote inside a string is escaped, so this
            // errs on the side of skipping)
            return true;
        }
        let mut start = i;
        while start > 0 && (chars[start - 1].is_ascii_alphanumeric() || chars[start - 1] == '_') {
            start -= 1;
        }
        let word: String = chars[start..i].iter().collect();
        if word.is_empty() {
            continue;
        }
        let float_fraction = c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit);
        if word.chars().all(|d| d.is_ascii_digit()) && !float_fraction {
            return true;
        }
        if matches!(word.as_str(), "null" | "true" | "false") {
            return true;
        }
    }
    false
}

fn js_dump_is_checkable(dump: &str) -> bool {
    !(dump.contains('{') // hash literals: key order, repeated and computed keys
        || dump.contains("??") // no outer parentheses
        || dump.contains("\\0") // NUL escape
        || dump.contains("Infinity")
        || dump.contains("NaN")
        || has_literal_receiver(dump))
}

fuzz_target!(|data: &[u8]| {
    let (text, rest) = split(data);
    let names = names_of(&values_from(rest));
    for dialect in DIALECTS {
        let started = Instant::now();
        let el = deep_parser(dialect);
        let Ok(parsed) = el.parse(text.as_str(), &names, 0) else {
            continue;
        };
        let dump1 = parsed.nodes().dump_with(dialect);
        let _ = parsed.nodes().tree();
        // DUMP-2: an undefined variable guarded by `??` is dumped as `q ?? null` (a literal
        // `a ?? null` is dumped as `((a) ?? (null))`)
        let guarded_name = dump1.contains(" ?? null");
        let skip = guarded_name
            || match dialect {
                Dialect::Php => dump1.contains("INF") || dump1.contains("NAN"),
                Dialect::Js => !js_dump_is_checkable(&dump1),
            };
        if !skip {
            match el.parse(dump1.as_str(), &names, 0) {
                Ok(again) => {
                    let dump2 = again.nodes().dump_with(dialect);
                    assert_eq!(
                        dump1, dump2,
                        "{dialect:?}: dump not idempotent for {text:?}"
                    );
                }
                // the dump may be a little deeper than the source, and hit the depth limit
                Err(Error::Limit(_)) => {}
                Err(e) => panic!("{dialect:?}: the dump {dump1:?} of {text:?} does not parse: {e}"),
            }
        }
        check_time(started, "round trip", dialect, &text);
    }
});
