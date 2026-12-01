#![no_main]
//! The lexer, both dialects, with and without the strict token/length limits.
use expression_language::*;
use expression_language_fuzz::*;
use libfuzzer_sys::fuzz_target;
use std::time::Instant;

fuzz_target!(|data: &[u8]| {
    let (text, _) = split(data);
    for dialect in DIALECTS {
        let started = Instant::now();
        // no limits: only the length of the input bounds the work
        if let Ok(stream) = Lexer::with_dialect(dialect).tokenize(&text) {
            check_tokens(&stream, dialect, &text);
        }
        let limits = ExecutionLimits::untrusted();
        let strict = Lexer::with_dialect(dialect).limited_by(&limits);
        if let Ok(stream) = strict.tokenize(&text) {
            check_tokens(&stream, dialect, &text);
            assert!(stream.tokens().len() <= limits.max_tokens.unwrap() + 1);
            assert!(text.len() <= limits.max_expression_length.unwrap());
        }
        check_time(started, "lexing", dialect, &text);
    }
});
