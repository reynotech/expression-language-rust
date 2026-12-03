//! Expose host data and behaviour to expressions: an `Object` implementation,
//! `DynObject`, custom functions, a function provider, the bundled providers
//! and an allow-listed `constant()`.
//!
//! ```text
//! cargo run --example custom_objects
//! ```

use expression_language::providers::{ArrayProvider, MathProvider, StringProvider};
use expression_language::{
    ConstClass, ConstantFunctionProvider, Constants, DynObject, Error, ExpressionFunction,
    ExpressionFunctionProvider, ExpressionLanguage, Object, Result, Value, Values,
};

/// A host type. `Object` needs `Send + Sync + Debug`.
#[derive(Debug)]
struct Customer {
    name: String,
    orders: Vec<i64>,
}

impl Object for Customer {
    fn class_name(&self) -> String {
        "Customer".to_owned()
    }

    // Only what is listed here is visible: this is your allow-list.
    fn get_property(&self, name: &str) -> Option<Value> {
        match name {
            "name" => Some(Value::from(self.name.as_str())),
            "orders" => Some(Value::from(self.orders.clone())),
            _ => None,
        }
    }

    // `None` means "no such method".
    fn call_method(&self, name: &str, args: &[Value]) -> Option<Result<Value>> {
        match name {
            "spent_over" => Some(match args {
                [Value::Int(limit)] => Ok(Value::Bool(self.orders.iter().sum::<i64>() > *limit)),
                _ => Err(Error::Type("spent_over() expects one int".into())),
            }),
            _ => None,
        }
    }
}

/// A group of functions registered together.
struct TextFunctions;

impl ExpressionFunctionProvider for TextFunctions {
    fn functions(&self) -> Vec<ExpressionFunction> {
        vec![ExpressionFunction::new(
            "initials",
            // how `compile()` writes the call
            |args| format!("initials({})", args.join(", ")),
            // how the call is evaluated. Never index `args` blindly: the engine
            // does not check the number of arguments for you.
            |_variables, args| match args {
                [Value::String(s)] => Ok(Value::from(
                    s.split_whitespace()
                        .filter_map(|word| word.chars().next())
                        .collect::<String>(),
                )),
                _ => Err(Error::Type("initials() expects one string".into())),
            },
        )]
    }
}

fn main() -> Result<()> {
    // Constants live in a registry; the provider exposes only the allowed names.
    let constants = Constants::empty();
    constants.register_class(ConstClass::new("Tier").constant("GOLD", 1000));

    let mut el = ExpressionLanguage::with_constants(constants.clone());
    el.register_provider(&TextFunctions)?;
    el.register_provider(&StringProvider)?;
    el.register_provider(&MathProvider)?;
    el.register_provider(&ArrayProvider)?;
    el.register_provider(&ConstantFunctionProvider::new(&["Tier::*"], constants)?)?;
    // one-off function: compiles to `\twice(x)`
    el.add_function(ExpressionFunction::simple("twice", |args| match args {
        [value] => expression_language::ops::mul(value, &Value::Int(2)),
        _ => Err(Error::Type("twice() expects one argument".into())),
    }))?;

    let customer = Value::object(Customer {
        name: "Ada Lovelace".into(),
        orders: vec![700, 450],
    });
    let account = DynObject::new("Account")
        .property("active", true)
        .method("label", |_| Ok(Value::from("primary")))
        .into_value();
    let vars = Values::from_iter([
        ("customer".to_owned(), customer),
        ("account".to_owned(), account),
    ]);

    for source in [
        "initials(customer.name)",
        "strtoupper(customer.name)",
        "customer.spent_over(constant('Tier::GOLD'))",
        "twice(array_sum(customer.orders))",
        "account.active ? account.label() : 'closed'",
        "customer.unknown ?? 'n/a'",
    ] {
        println!("{source:<46} => {:?}", el.evaluate(source, &vars)?);
    }

    // a constant that is not on the list is refused
    let refused = el.evaluate("constant('PHP_INT_MAX')", &vars);
    println!("not allowed: {}", refused.unwrap_err());
    Ok(())
}
