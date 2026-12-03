#![no_main]
//! Deserialization of node trees (serde feature): arbitrary bytes as a payload, and a valid payload
//! with byte edits. Whatever loads must dump, evaluate and compile without panicking, within the
//! limits.
use expression_language::*;
use expression_language_fuzz::*;
use libfuzzer_sys::fuzz_target;
use std::time::Instant;

fn exercise(dialect: Dialect, expression: &str, payload: String, values: &Values) {
    let limits = ExecutionLimits::untrusted();
    let payload = SerializedParsedExpression::new(expression, payload).with_limits(&limits);
    let el = untrusted(dialect);
    if let Ok(nodes) = payload.get_nodes() {
        let _ = nodes.dump_with(dialect);
        let _ = nodes.tree();
        let _ = el.evaluate_nodes(&nodes, values);
        let mut compiler = Compiler::new(el.functions());
        let _ = compiler.compile(&nodes);
    }
    let _ = el.evaluate(&payload, values);
}

fuzz_target!(|data: &[u8]| {
    let (text, rest) = split(data);
    let values = values_from(&[]);
    let names = names_of(&values);
    for dialect in DIALECTS {
        let started = Instant::now();
        // 1. the whole input is the payload
        exercise(dialect, "1", text.clone(), &values);
        // 2. the text is an expression: serialize its tree, then damage the payload with
        //    (position, byte) pairs taken from the rest of the input
        if let Ok(parsed) = untrusted(dialect).parse(text.as_str(), &names, 0) {
            if let Ok(json) = parsed.serialize() {
                let mut bytes = json.into_bytes();
                for edit in rest.chunks(2) {
                    if bytes.is_empty() {
                        break;
                    }
                    let at = usize::from(edit[0]) * 7 % bytes.len();
                    match edit.get(1) {
                        Some(b) if b % 3 == 0 => {
                            bytes.remove(at);
                        }
                        Some(b) if b % 3 == 1 => bytes.insert(at, *b),
                        Some(b) => bytes[at] = *b,
                        None => bytes.truncate(at),
                    }
                }
                exercise(
                    dialect,
                    &text,
                    String::from_utf8_lossy(&bytes).into_owned(),
                    &values,
                );
            }
        }
        check_time(started, "deserialization", dialect, &text);
    }
});
