//! Store a parsed expression as JSON and load it back (cargo feature `serde`).
//! The payload must come from a trusted source; limits bound what loading costs.
//!
//! ```text
//! cargo run --example serialization --features serde
//! ```

use expression_language::{
    ExecutionLimits, ExpressionLanguage, Name, Result, SerializedParsedExpression, Value, Values,
};

fn main() -> Result<()> {
    let el = ExpressionLanguage::new();
    let source = "total > 100 and country == 'MX'";
    let names = [Name::new("total"), Name::new("country")];

    // write side: keep the text next to the serialized tree
    let nodes: String = el.parse(source, &names, 0)?.serialize()?;
    println!("{} bytes of JSON", nodes.len());

    // read side
    let stored =
        SerializedParsedExpression::new(source, nodes).with_limits(&ExecutionLimits::untrusted());
    stored.get_nodes()?; // surfaces a bad or oversized payload

    let values = Values::from_iter([
        ("total".to_owned(), Value::Int(250)),
        ("country".to_owned(), Value::from("MX")),
    ]);
    println!("{:?}", el.evaluate(&stored, &values)?);

    // `Analysis`, `Diagnostic` and `Schema` are serializable too
    let analysis = el.analyze(source)?;
    println!(
        "{}",
        serde_json::to_string(&analysis.variable_names()).expect("strings serialize")
    );
    Ok(())
}
