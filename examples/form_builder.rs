//! A form builder: users write "show this field when ..." expressions. Find out
//! what each one depends on, check it against the form's schema and rewrite it,
//! all without evaluating anything.
//!
//! ```text
//! cargo run --example form_builder
//! ```

use expression_language::schema::{Schema, Type};
use expression_language::visitor::{Flow, NodeContext, Visitor};
use expression_language::{ExpressionLanguage, Node, Result, Severity};
use std::collections::BTreeSet;

/// Collects the string literals compared in a condition, using a visitor.
#[derive(Default)]
struct Options(BTreeSet<String>);

impl Visitor for Options {
    fn enter_binary(
        &mut self,
        operator: &str,
        _left: &Node,
        right: &Node,
        _cx: &NodeContext,
    ) -> Flow {
        if operator == "==" {
            if let Node::Constant(constant) = right {
                if let Some(text) = constant.value.as_str() {
                    self.0.insert(text.to_owned());
                }
            }
        }
        Flow::Continue
    }
}

fn main() -> Result<()> {
    let el = ExpressionLanguage::new();

    // the fields of the form
    let schema = Schema::new()
        .enumeration("country", ["MX", "US", "ES"])
        .integer("age")
        .optional("company", Type::String)
        .closed();

    // field -> visibility condition
    let conditions = [
        ("rfc", "country == 'MX' and age >= 18"),
        ("vat_id", "country == 'ES' and company != null"),
        ("guardian", "age < 18"),
        ("broken", "countri == 'MX' or country == 'FR'"),
    ];

    for (field, source) in conditions {
        println!("{field}: {source}");

        // 1. dependencies: which inputs must re-render this field?
        let analysis = el.analyze(source)?;
        println!(
            "  depends on {:?} (always read: {:?})",
            analysis.variable_names(),
            analysis.definite_variables()
        );

        // 2. diagnostics with spans, ready to underline in an editor
        for d in el.validate(source, &schema)? {
            let span = d.span.map(|s| s.slice(source)).unwrap_or("");
            let hint = d
                .suggestion
                .map(|s| format!(" (try `{s}`)"))
                .unwrap_or_default();
            println!(
                "  {} {} at `{span}`: {}{hint}",
                d.severity, d.code, d.message
            );
        }

        // 3. walk the tree
        let parsed = el.parse(source, &[], 3)?;
        let mut options = Options::default();
        parsed.nodes().accept(&mut options);
        if !options.0.is_empty() {
            println!("  compares against {:?}", options.0);
        }
    }

    // 4. rewrite: namespace every variable, e.g. before handing it elsewhere
    let parsed = el.parse("age >= 18 and country == 'MX'", &[], 3)?;
    let renamed = parsed.nodes().map(&mut |node| match node {
        Node::Name(name) => Node::name(format!("form_{name}")),
        other => other,
    });
    println!("rewritten: {}", renamed.dump());

    assert!(el
        .validate("age + 1 > 18", &schema)?
        .iter()
        .all(|d| d.severity < Severity::Error));
    Ok(())
}
