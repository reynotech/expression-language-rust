//! `compile()` and `CompiledExpressionLanguage`: emit PHP source identical in
//! form to Symfony's, and pre-register expressions so they are not parsed again.
//!
//! ```text
//! cargo run --example compiled
//! ```

use expression_language::{
    CompiledExpressionLanguage, ExpressionLanguage, Name, Result, Value, Values,
};

fn main() -> Result<()> {
    let names = [Name::new("price"), Name::new("qty")];
    let el = ExpressionLanguage::new();
    println!("PHP: {}", el.compile("price * qty > 100", &names)?);
    // the name in the compiled code may differ from the name in the expression
    println!(
        "PHP: {}",
        el.compile("container.ready", &[Name::aliased("this", "container")])?
    );

    // Pre-register the expressions once (at startup, for instance) ...
    let sources = ["price * qty > 100", "price ~ ' x ' ~ qty"];
    let compiled = CompiledExpressionLanguage::new(ExpressionLanguage::new()).precompile(sources);
    println!("precompiled: {} expressions", compiled.len());
    // ... `php_code()` is the PHP file Symfony's `dumpCompiled()` generates.
    println!("PHP file: {} bytes", compiled.php_code().len());

    // ... then evaluate them from their parsed trees: no lexing, no parsing.
    let runtime = CompiledExpressionLanguage::with_compiled(ExpressionLanguage::new(), compiled);
    let values = Values::from_iter([
        ("price".to_owned(), Value::Int(30)),
        ("qty".to_owned(), Value::Int(4)),
    ]);
    for source in sources {
        println!("{source:<24} => {:?}", runtime.evaluate(source, &values)?);
    }
    Ok(())
}
