//! Writes serialized node trees (JSON) of a few dozen expressions into a directory, as seeds of the
//! `serialized` fuzz target:
//!
//! ```sh
//! cargo run --manifest-path fuzz/Cargo.toml --example make_serialized_seeds -- fuzz/corpus/serialized
//! ```
use expression_language::*;
use std::fs;
use std::path::Path;

const EXPRESSIONS: &[&str] = &[
    "1",
    "1.5 + 2",
    "'a' ~ 'b'",
    "a + b * c",
    "-a ** 2",
    "not (a and b) or c",
    "a ? b : c",
    "a ?: b",
    "a ?? 'x'",
    "[1, 2, 3]",
    "{a: 1, 'b': 2, (c): 3}",
    "o.p",
    "o?.p",
    "o.m(1, 2)",
    "o?.m()",
    "arr[0]",
    "h?.['k']",
    "min(1, 2, 3)",
    "max(arr)",
    "count([1, 2])",
    "1 .. 5",
    "'abc' matches '/b/'",
    "a in [1, 2]",
    "a not in [1, 2]",
    "'abc' starts with 'a'",
    "'abc' ends with 'c'",
    "'abc' contains 'b'",
    "a & b | c ^ d",
    "a << 2 >> 1",
    "[[1, [2]], {k: {z: [3]}}]",
    "strlen(s) + abs(-3)",
    "9223372036854775807 + 1",
    "1e3",
    "'é€😀'",
    "'a\\'b\"c\\\\d'",
];

fn main() {
    let out = std::env::args()
        .nth(1)
        .expect("usage: make_serialized_seeds <output directory>");
    let out = Path::new(&out);
    fs::create_dir_all(out).unwrap();
    let el = ExpressionLanguage::builder()
        .deprecation_handler(std::sync::Arc::new(|_| {}))
        .provider(&expression_language::providers::StringProvider)
        .provider(&expression_language::providers::MathProvider)
        .build()
        .unwrap();
    let names: Vec<Name> = ["a", "b", "c", "d", "arr", "h", "o", "s"]
        .iter()
        .map(|n| Name::new(*n))
        .collect();
    let mut written = 0;
    for (i, expr) in EXPRESSIONS.iter().enumerate() {
        let Ok(parsed) = el.parse(*expr, &names, 0) else {
            eprintln!("skipped (does not parse): {expr}");
            continue;
        };
        let json = parsed.serialize().unwrap();
        fs::write(out.join(format!("seed-json-{i:03}")), json).unwrap();
        written += 1;
    }
    println!("{written} serialized trees written to {}", out.display());
}
