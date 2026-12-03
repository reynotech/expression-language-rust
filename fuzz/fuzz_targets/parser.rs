#![no_main]
//! Parsing and linting, both dialects, strict profile and a deeper one.
use expression_language::*;
use expression_language_fuzz::*;
use libfuzzer_sys::fuzz_target;
use std::time::Instant;

fuzz_target!(|data: &[u8]| {
    let (text, rest) = split(data);
    let names = names_of(&values_from(rest));
    let lenient = IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS;
    for dialect in DIALECTS {
        let started = Instant::now();
        for el in [untrusted(dialect), deep_parser(dialect)] {
            let _ = el.parse(text.as_str(), &names, 0);
            let _ = el.parse(text.as_str(), &[], lenient);
            let _ = el.lint(text.as_str(), &names, 0);
            let _ = el.lint(text.as_str(), &[], lenient);
        }
        check_time(started, "parsing", dialect, &text);
    }
});
