#![no_main]
//! `compile()` (PHP and JS source generation) under the strict profile: no panic, deterministic.
use expression_language_fuzz::*;
use libfuzzer_sys::fuzz_target;
use std::time::Instant;

fuzz_target!(|data: &[u8]| {
    let (text, rest) = split(data);
    let names = names_of(&values_from(rest));
    for dialect in DIALECTS {
        let started = Instant::now();
        let el = untrusted(dialect);
        let first = el.compile(text.as_str(), &names);
        let second = el.compile(text.as_str(), &names);
        assert_eq!(first, second, "{dialect:?}: {text:?}");
        check_time(started, "compiling", dialect, &text);
    }
});
