//! Shared helpers of the benchmarks: the expression list, value conversion and
//! the fixtures that are built OUTSIDE the timed sections.
#![allow(dead_code)]

use expression_language::{
    Array, Dialect, DynObject, ExpressionLanguage, Key, Name, ParsedExpression, Value, Values,
};
use std::sync::OnceLock;
use std::time::Duration;

/// Short-but-stable Criterion settings (override with `--warm-up-time`, `--measurement-time`, `--sample-size`).
pub fn config() -> criterion::Criterion {
    criterion::Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_millis(1500))
        .sample_size(50)
}

/// One entry of `benchmarks/expressions.json`.
pub struct Case {
    pub id: String,
    pub group: String,
    pub expr: String,
    pub values: Values,
}

impl Case {
    /// The variable names, as the evaluator passes them to the parser.
    pub fn names(&self) -> Vec<Name> {
        self.values.keys().map(|k| Name::new(k.as_str())).collect()
    }
}

pub fn json_to_value(v: &serde_json::Value) -> Value {
    use serde_json::Value as J;
    match v {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap()),
        },
        J::String(s) => Value::String(s.clone()),
        J::Array(items) => Value::list(items.iter().map(json_to_value)),
        J::Object(map) => {
            let mut a = Array::new();
            for (k, v) in map {
                a.insert(Key::from(k.as_str()), json_to_value(v));
            }
            Value::Array(a)
        }
    }
}

/// The shared expression list (the PHP and Node harnesses read the same file).
pub fn cases() -> &'static [Case] {
    static CASES: OnceLock<Vec<Case>> = OnceLock::new();
    CASES.get_or_init(|| {
        let raw = include_str!("../../benchmarks/expressions.json");
        let doc: serde_json::Value = serde_json::from_str(raw).expect("expressions.json");
        doc["expressions"]
            .as_array()
            .expect("expressions array")
            .iter()
            .map(|e| {
                let mut values = Values::new();
                for (k, v) in e["vars"].as_object().unwrap() {
                    values.insert(k.clone(), json_to_value(v));
                }
                Case {
                    id: e["id"].as_str().unwrap().to_owned(),
                    group: e["group"].as_str().unwrap().to_owned(),
                    expr: e["expr"].as_str().unwrap().to_owned(),
                    values,
                }
            })
            .collect()
    })
}

pub fn case(id: &str) -> &'static Case {
    cases()
        .iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no case {id}"))
}

pub const DIALECTS: [(&str, Dialect); 2] = [("php", Dialect::Php), ("js", Dialect::Js)];

/// A fresh runtime with the cache warmed for `case`.
pub fn warm(el: &ExpressionLanguage, case: &Case) -> ParsedExpression {
    el.parse(case.expr.as_str(), &case.names(), 0)
        .unwrap_or_else(|e| panic!("{}: {e}", case.id))
}

/// A list variable of `n` integers.
pub fn big_list(n: usize) -> Value {
    Value::list((0..n as i64).map(Value::Int))
}

/// `values` plus `extra` unused variables (`unused0`, `unused1`...).
pub fn with_unused(values: &Values, extra: usize) -> Values {
    let mut v = values.clone();
    for i in 0..extra {
        v.insert(format!("unused{i}"), Value::Int(i as i64));
    }
    v
}

/// A user object with properties and methods, built once.
pub fn user_object() -> Value {
    let address = DynObject::new("Address")
        .property("city", "Reynosa")
        .property("zip", 88500)
        .into_value();
    DynObject::new("User")
        .property("name", "Ada")
        .property("age", 36)
        .property("address", address)
        .property("tags", Value::list(["a".into(), "b".into()]))
        .method("greet", |a| {
            Ok(Value::String(format!(
                "hi {}",
                a.first().and_then(|v| v.as_str()).unwrap_or("")
            )))
        })
        .method("add", |a| {
            Ok(Value::Int(a.iter().filter_map(|v| v.as_int()).sum::<i64>()))
        })
        .method("id", |_| Ok(Value::Int(42)))
        .into_value()
}

/// An instance with two custom functions registered (`double`, `add3`).
pub fn language_with_functions(dialect: Dialect) -> ExpressionLanguage {
    let mut el = ExpressionLanguage::with_dialect(dialect);
    el.register(
        "double",
        |args| format!("(2 * {})", args[0]),
        |_values, args| expression_language::ops::mul(&args[0], &Value::Int(2)),
    )
    .unwrap();
    el.register(
        "add3",
        |args| format!("({} + {} + {})", args[0], args[1], args[2]),
        |_values, args| {
            let ab = expression_language::ops::add(&args[0], &args[1])?;
            expression_language::ops::add(&ab, &args[2])
        },
    )
    .unwrap();
    el
}
