//! The same expressions in the `Php`, `Js` and `Strict` dialects, side by side.
//!
//! ```text
//! cargo run --example dialects
//! ```

use expression_language::{Dialect, ExpressionLanguage, Name, Value, Values};

const DIALECTS: [Dialect; 3] = [Dialect::Php, Dialect::Js, Dialect::Strict];

fn show(result: Result<Value, expression_language::Error>) -> String {
    match result {
        Ok(Value::String(s)) => format!("{s:?}"),
        Ok(Value::Int(i)) => format!("int {i}"),
        Ok(Value::Float(f)) => format!("float {f:?}"),
        Ok(Value::Bool(b)) => b.to_string(),
        Ok(Value::Null) => "null".into(),
        Ok(other) => other.type_name(),
        // the PHP exception class the error corresponds to
        Err(e) => e.kind().to_owned(),
    }
}

fn main() {
    println!(
        "{:<30} {:<18} {:<18} {:<18}",
        "expression", "Php", "Js", "Strict"
    );
    let values = Values::from_iter([("user".to_owned(), Value::hash([("age", 36)]))]);
    for source in [
        "'5' + 3",
        "'abc' * 2",
        "'n=' ~ 1",
        "0 == false",
        "1 === 1.0",
        "'0' ? 'yes' : 'no'",
        "[] ? 'yes' : 'no'",
        "6 / 2",
        "9223372036854775807 + 1",
        "user['name']",
        "user['name'] ?? 'anonymous'",
        "'abc' matches '/b/'",
        "count([1, 2, 3])",
    ] {
        let cells: Vec<String> = DIALECTS
            .iter()
            .map(|d| show(ExpressionLanguage::with_dialect(*d).evaluate(source, &values)))
            .collect();
        println!(
            "{source:<30} {:<18} {:<18} {:<18}",
            cells[0], cells[1], cells[2]
        );
    }

    // `compile()` emits source for another runtime; Strict has no compiled form.
    let source = "a in [1, 2] and b starts with 'x'";
    let names = [Name::new("a"), Name::new("b")];
    println!("\ncompile({source:?})");
    for dialect in DIALECTS {
        match ExpressionLanguage::with_dialect(dialect).compile(source, &names) {
            Ok(code) => println!("  {dialect:?}: {code}"),
            Err(e) => println!("  {dialect:?}: {e}"),
        }
    }
}
