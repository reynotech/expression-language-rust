//! The five things most programs need: evaluate, pass variables, handle errors,
//! lint without evaluating, and compile to source for another runtime.
//!
//! ```text
//! cargo run --example basic
//! ```

use expression_language::{Error, ExpressionLanguage, Name, Result, Value, Values};

fn main() -> Result<()> {
    let el = ExpressionLanguage::new();

    // Literals and operators need no variables.
    println!(
        "1 + 2 * 3 = {:?}",
        el.evaluate("1 + 2 * 3", &Values::new())?
    );

    // Variables are a `HashMap<String, Value>`; arrays and hashes are values too.
    let vars = Values::from_iter([
        ("price".to_owned(), Value::Int(120)),
        ("tags".to_owned(), Value::from(vec!["new", "sale"])),
        (
            "customer".to_owned(),
            Value::hash([("country", Value::from("MX"))]),
        ),
    ]);
    for source in [
        "price > 100 ? 'big' : 'small'",
        "'sale' in tags",
        "customer['country'] ~ '-' ~ price",
    ] {
        println!("{source:<36} => {:?}", el.evaluate(source, &vars)?);
    }

    // Errors carry Symfony's messages, including the "did you mean" hint.
    match el.evaluate("prise * 2", &vars) {
        Err(Error::Syntax(message)) => println!("syntax error: {message}"),
        other => panic!("expected a syntax error, got {other:?}"),
    }

    // `lint` checks the syntax (and the names) without evaluating anything.
    let names = [Name::new("price")];
    assert!(el.lint("price * 2", &names, 0).is_ok());
    assert!(el.lint("price *", &names, 0).is_err());

    // `compile` emits PHP source (JavaScript in `Dialect::Js`). Rust does not run it.
    println!("compiled: {}", el.compile("price * 2 > 100", &names)?);

    Ok(())
}
