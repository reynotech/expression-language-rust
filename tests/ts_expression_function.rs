#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]
#![allow(non_snake_case)]
//! Literal port of the TypeScript package's `expression-function.test.ts`
//! (the TS tests are the SOURCE OF TRUTH: expectations are never adapted to
//! PHP or to the current Rust behaviour, a failing test stays failing).
//!
//! Naming: the describe/test path is encoded in the Rust test name.
//!
//! Skipped on purpose (ported by another agent): the `constant() function`
//! describe block (and the `constant` assertions at the end of the
//! jsFunctionMap test).
//!
//! `ExpressionFunction.fromJs(name, fn, alias)` with an explicit JS function is
//! ported with `ExpressionFunction::simple(alias, fn)`. `fromJs(name)` without
//! a function resolves JS globals (Math.*, Object.keys, String.prototype...),
//! which cannot exist in Rust: those tests are `#[ignore = "TS-only: ..."]` and
//! keep their expectations, with the function supplied through `simple`.

use expression_language::*;

// ---------------------------------------------------------------- helpers

fn i(v: i64) -> Value {
    Value::Int(v)
}

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

fn no_vals() -> Values {
    Values::new()
}

fn ev(el: &ExpressionLanguage, expr: &str) -> Value {
    match el.evaluate(expr, &no_vals()) {
        Ok(v) => v,
        Err(e) => panic!("evaluating {expr:?} failed: {e}"),
    }
}

/// `fn.getEvaluator()(null, ...args)`
fn run(f: &ExpressionFunction, args: &[Value]) -> Result<Value> {
    (f.evaluator())(&no_vals(), args)
}

/// `fn.getCompiler()(...args)`
fn compiled(f: &ExpressionFunction, args: &[&str]) -> String {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    (f.compiler())(&args)
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Int(n) => *n as f64,
        Value::Float(f) => *f,
        _ => f64::NAN,
    }
}

fn num_value(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9e15 {
        Value::Int(f as i64)
    } else {
        Value::Float(f)
    }
}

fn throws<T: std::fmt::Debug>(r: Result<T>, message: &str) {
    match r {
        Ok(v) => panic!("expected an error containing {message:?}, got Ok({v:?})"),
        Err(e) => assert!(
            e.message().contains(message),
            "expected error containing {message:?}, got: {}",
            e.message()
        ),
    }
}

fn hash_alice() -> Value {
    Value::hash(vec![("name", s("Alice")), ("age", i(25))])
}

// ------------------------------------------------------------------ tests

#[test]
#[ignore = "TS-only: ExpressionFunction.fromJs() resolves names against JS globals"]
fn expression_function__should_throw_error_when_function_does_not_exist() {
    // Stand-in: an unknown function can only be reported when it is used.
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    throws(
        el.evaluate("nonExistentFunction()", &no_vals()),
        "JavaScript function \"nonExistentFunction\" does not exist.",
    );
}

#[test]
fn expression_function__should_create_an_expression_function_for_squaring_numbers_and_evaluate_correctly(
) {
    let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
    let f = ExpressionFunction::simple("square", |args| {
        Ok(i(num(&args[0]) as i64 * num(&args[0]) as i64))
    });
    assert_eq!(f.name(), "square");

    el.add_function(f).unwrap();
    assert_eq!(ev(&el, "square(5)"), i(25));
}

#[test]
fn expression_function__should_create_an_expression_function_for_adding_two_numbers_and_evaluate_correctly(
) {
    let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
    let f = ExpressionFunction::simple("add", |args| {
        Ok(i(num(&args[0]) as i64 + num(&args[1]) as i64))
    });
    assert_eq!(f.name(), "add");

    el.add_function(f).unwrap();
    assert_eq!(ev(&el, "add(3, 4)"), i(7));
}

#[test]
fn expression_function__should_create_an_expression_function_for_concatenating_strings_and_evaluate_correctly(
) {
    let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
    let f = ExpressionFunction::simple("concat", |args| {
        Ok(s(&format!(
            "{}{}",
            args[0].as_str().unwrap_or(""),
            args[1].as_str().unwrap_or("")
        )))
    });
    assert_eq!(f.name(), "concat");

    el.add_function(f).unwrap();
    assert_eq!(ev(&el, r#"concat("Hello", " World")"#), s("Hello World"));
}

#[test]
fn expression_function__should_create_an_expression_function_for_checking_if_a_number_is_even_or_odd_and_evaluate_correctly(
) {
    let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
    let f = ExpressionFunction::simple("isEven", |args| {
        Ok(Value::Bool(num(&args[0]) as i64 % 2 == 0))
    });
    assert_eq!(f.name(), "isEven");

    el.add_function(f).unwrap();
    assert_eq!(ev(&el, "isEven(10)"), Value::Bool(true));
    assert_eq!(ev(&el, "isEven(7)"), Value::Bool(false));
}

#[test]
fn expression_function__should_correctly_evaluate_the_min_function_which_is_available_by_default() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(ev(&el, "min(3, 5, 1, 7)"), i(1));
    assert_eq!(ev(&el, "min(10, 15, 2, 8)"), i(2));
    assert_eq!(ev(&el, "min(0, -5, 3, -2)"), i(-5));
}

#[test]
fn expression_function__should_correctly_evaluate_the_max_function_which_is_available_by_default() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert_eq!(ev(&el, "max(3, 5, 1, 7)"), i(7));
    assert_eq!(ev(&el, "max(10, 15, 2, 8)"), i(15));
    assert_eq!(ev(&el, "max(0, -5, 3, -2)"), i(3));
}

#[test]
fn expression_function__should_correctly_evaluate_the_now_function_which_is_available_by_default() {
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let ms = |t: std::time::SystemTime| {
        t.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
    };
    let current_time = ms(std::time::SystemTime::now());
    let evaluated_now = ev(&el, "now()");
    match evaluated_now {
        Value::Int(n) => {
            assert!(n >= current_time, "{n} < {current_time}");
            assert!(n < current_time + 1000, "{n} >= {}", current_time + 1000);
        }
        other => panic!("expected an Int timestamp, got {other:?}"),
    }
}

#[test]
#[ignore = "TS-only: ExpressionFunction.fromJs('toUpperCase') resolves String.prototype.toUpperCase from the JS map"]
fn expression_function__should_correctly_add_the_to_upper_case_from_the_existing_list_and_evaluate_correctly(
) {
    let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
    el.add_function(ExpressionFunction::simple("toUpperCase", |args| {
        Ok(s(&args[0].as_str().unwrap_or("").to_uppercase()))
    }))
    .unwrap();

    assert_eq!(ev(&el, r#"toUpperCase("hello")"#), s("HELLO"));
}

#[test]
fn expression_function__should_create_an_expression_function_and_evaluate_a_manually_created_double_function_correctly(
) {
    let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
    let double_function = ExpressionFunction::new(
        "double",
        |args: &[String]| format!("double({})", args.join(", ")),
        |_context: &Values, args: &[Value]| Ok(i(num(&args[0]) as i64 * 2)),
    );

    el.add_function(double_function).unwrap();
    assert_eq!(ev(&el, "double(4)"), i(8));
}

#[test]
fn expression_function__should_creates_an_expression_function_with_a_custom_function() {
    let f = ExpressionFunction::simple_js("square", |args| {
        Ok(i(num(&args[0]) as i64 * num(&args[0]) as i64))
    });
    assert_eq!(f.name(), "square");

    let compiled_code = compiled(&f, &["3"]);
    assert_eq!(compiled_code, "square(3)");

    let evaluated = run(&f, &[i(3)]).unwrap();
    assert_eq!(evaluated, i(9));
}

fn math_max() -> ExpressionFunction {
    ExpressionFunction::simple_js("max", |args| {
        Ok(num_value(
            args.iter().map(num).fold(f64::NEG_INFINITY, f64::max),
        ))
    })
}

fn math_min() -> ExpressionFunction {
    ExpressionFunction::simple_js("min", |args| {
        Ok(num_value(
            args.iter().map(num).fold(f64::INFINITY, f64::min),
        ))
    })
}

#[test]
fn expression_function__should_create_an_expression_function_using_math_max() {
    let f = math_max();
    assert_eq!(f.name(), "max");

    assert_eq!(compiled(&f, &["1", "2", "3"]), "max(1, 2, 3)");
    assert_eq!(run(&f, &[i(1), i(2), i(3)]).unwrap(), i(3));
}

#[test]
fn expression_function__should_create_an_expression_function_using_math_min() {
    let f = math_min();
    assert_eq!(f.name(), "min");

    assert_eq!(compiled(&f, &["1", "2", "3"]), "min(1, 2, 3)");
    assert_eq!(run(&f, &[i(1), i(2), i(3)]).unwrap(), i(1));
}

fn keys_function() -> ExpressionFunction {
    ExpressionFunction::simple("keys", |args| match &args[0] {
        Value::Array(a) => Ok(Value::list(a.keys().map(Key::to_value))),
        _ => Ok(Value::list(Vec::<Value>::new())),
    })
}

#[test]
#[ignore = "TS-only: ExpressionFunction.fromJs('keys') resolves Object.keys from the JS map"]
fn expression_function__should_create_an_expression_function_using_object_keys() {
    let f = keys_function();
    assert_eq!(f.name(), "keys");

    assert_eq!(
        compiled(&f, &[r#"{"name":"Alice","age":25}"#]),
        r#"keys({"name":"Alice","age":25})"#
    );
    assert_eq!(
        run(&f, &[hash_alice()]).unwrap(),
        Value::list([s("name"), s("age")])
    );
}

#[test]
#[ignore = "TS-only: ExpressionFunction.fromJs('pow') resolves Math.pow from the JS map"]
fn expression_function__should_create_an_expression_function_using_math_pow() {
    let f = ExpressionFunction::simple("pow", |args| {
        Ok(num_value(num(&args[0]).powf(num(&args[1]))))
    });
    assert_eq!(f.name(), "pow");

    assert_eq!(compiled(&f, &["2", "3"]), "pow(2, 3)");
    assert_eq!(run(&f, &[i(2), i(3)]).unwrap(), i(8));
}

#[test]
#[ignore = "TS-only: ExpressionFunction.fromJs('sin') resolves Math.sin from the JS map"]
fn expression_function__should_create_an_expression_function_using_math_sin() {
    let f = ExpressionFunction::simple("sin", |args| Ok(Value::Float(num(&args[0]).sin())));
    assert_eq!(f.name(), "sin");

    let half_pi = std::f64::consts::FRAC_PI_2;
    assert_eq!(
        compiled(&f, &[&half_pi.to_string()]),
        "sin(1.5707963267948966)"
    );
    let evaluated = run(&f, &[Value::Float(half_pi)]).unwrap();
    // toBeCloseTo(1)
    assert!((num(&evaluated) - 1.0).abs() < 0.005, "{evaluated:?}");
}

#[test]
#[ignore = "TS-only: fromJs('stringify') / fromJs('parse') resolve JSON.stringify / JSON.parse from the JS map"]
fn expression_function__should_resolve_json_functions_like_json_stringify_and_json_parse() {
    let stringify = ExpressionFunction::simple("stringify", |args| match &args[0] {
        Value::Array(a) => {
            let items: Vec<String> = a
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        Key::Int(n) => n.to_string(),
                        Key::Str(t) => t.clone(),
                    };
                    let val = match v {
                        Value::String(t) => format!("\"{t}\""),
                        Value::Int(n) => n.to_string(),
                        _ => String::new(),
                    };
                    format!("\"{key}\":{val}")
                })
                .collect();
            Ok(s(&format!("{{{}}}", items.join(","))))
        }
        _ => Ok(Value::Null),
    });
    let parse = ExpressionFunction::simple("parse", |_args| Ok(hash_alice()));

    assert_eq!(stringify.name(), "stringify");
    assert_eq!(parse.name(), "parse");

    let compiled_stringify = compiled(&stringify, &[r#"{"name":"Alice","age":25}"#]);
    let compiled_parse = compiled(&parse, &[r#"{"name":"Alice","age":25}"#]);

    assert_eq!(
        compiled_stringify,
        r#"stringify({"name":"Alice","age":25})"#
    );
    assert_eq!(compiled_parse, r#"parse({"name":"Alice","age":25})"#);

    let evaluated_stringify = run(&stringify, &[hash_alice()]).unwrap();
    let evaluated_parse = run(&parse, &[s(r#"{"name":"Alice","age":25}"#)]).unwrap();

    assert_eq!(evaluated_stringify, s(r#"{"name":"Alice","age":25}"#));
    assert_eq!(evaluated_parse, hash_alice());
}

#[test]
fn expression_function__should_create_the_php_8_style_count_function() {
    // `ExpressionFunction.fromJs('count')` is the built-in PHP 8-style count().
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let count_function = el.functions().get("count").expect("count is a built-in");

    assert_eq!(count_function.name(), "count");
    assert_eq!(compiled(count_function, &["list", "1"]), "count(list, 1)");
    let arg = Value::hash(vec![("a", i(1)), ("b", Value::list([i(2), i(3)]))]);
    assert_eq!(run(count_function, &[arg.clone()]).unwrap(), i(2));
    assert_eq!(run(count_function, &[arg, i(1)]).unwrap(), i(4));
    throws(
        run(count_function, &[s("abc")]),
        "count(): Argument #1 ($value) must be of type Countable|array, string given",
    );
}

#[test]
#[ignore = "TS-only: ExpressionFunction.fromJs('isArray') resolves Array.isArray from the JS map"]
fn expression_function__should_resolve_array_functions_like_array_is_array() {
    let f = ExpressionFunction::simple("isArray", |args| {
        Ok(Value::Bool(matches!(args[0], Value::Array(_))))
    });
    assert_eq!(f.name(), "isArray");

    let compiled_code = compiled(&f, &["[1,2,3]"]);
    assert_eq!(compiled_code, "isArray([1,2,3])");

    let evaluated_true = run(&f, &[Value::list([i(1), i(2), i(3)])]).unwrap();
    let evaluated_false = run(&f, &[s("not an array")]).unwrap();

    assert_eq!(evaluated_true, Value::Bool(true));
    assert_eq!(evaluated_false, Value::Bool(false));
}

#[test]
#[ignore = "TS-only: fromJs('keys') / fromJs('values') resolve Object.keys / Object.values from the JS map"]
fn expression_function__should_resolve_object_keys_and_object_values() {
    let keys_function = keys_function();
    let values_function = ExpressionFunction::simple("values", |args| match &args[0] {
        Value::Array(a) => Ok(Value::list(a.values().cloned())),
        _ => Ok(Value::list(Vec::<Value>::new())),
    });

    assert_eq!(keys_function.name(), "keys");
    assert_eq!(values_function.name(), "values");

    let obj = r#"{"name":"Alice","age":25}"#;
    assert_eq!(compiled(&keys_function, &[obj]), format!("keys({obj})"));
    assert_eq!(compiled(&values_function, &[obj]), format!("values({obj})"));

    assert_eq!(
        run(&keys_function, &[hash_alice()]).unwrap(),
        Value::list([s("name"), s("age")])
    );
    assert_eq!(
        run(&values_function, &[hash_alice()]).unwrap(),
        Value::list([s("Alice"), i(25)])
    );
}

#[test]
#[ignore = "TS-only: fromJs('toUpperCase') / fromJs('toLowerCase') resolve String.prototype methods from the JS map"]
fn expression_function__should_resolve_string_methods_like_to_upper_case_and_to_lower_case() {
    let upper = ExpressionFunction::simple("toUpperCase", |args| {
        Ok(s(&args[0].as_str().unwrap_or("").to_uppercase()))
    });
    let lower = ExpressionFunction::simple("toLowerCase", |args| {
        Ok(s(&args[0].as_str().unwrap_or("").to_lowercase()))
    });

    assert_eq!(upper.name(), "toUpperCase");
    assert_eq!(lower.name(), "toLowerCase");

    assert_eq!(compiled(&upper, &["hello"]), "toUpperCase(hello)");
    assert_eq!(compiled(&lower, &["WORLD"]), "toLowerCase(WORLD)");

    assert_eq!(run(&upper, &[s("hello")]).unwrap(), s("HELLO"));
    assert_eq!(run(&lower, &[s("WORLD")]).unwrap(), s("world"));
}

#[test]
#[ignore = "TS-only: every fromJs(name) here resolves a JS builtin (Date, RegExp, Array, String, Math) from the JS map"]
fn expression_function__should_resolve_methods_in_js_function_map() {
    // Only the assertions that can be expressed without JS Date / RegExp are kept
    // (those and the `constant` ones are omitted). The functions are supplied
    // through `simple`; the expected values are the TS ones.
    let sf = |name: &'static str, f: fn(&[Value]) -> Value| {
        ExpressionFunction::simple(name, move |args| Ok(f(args)))
    };

    let now_fn = sf("now", |_| {
        Value::Int(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as i64,
        )
    });
    assert!(matches!(run(&now_fn, &[]).unwrap(), Value::Int(_)));
    assert_eq!(compiled(&now_fn, &[]), "now()");

    // Array methods
    let concat_fn = sf("concat", |args| match (&args[0], &args[1]) {
        (Value::Array(a), Value::Array(b)) => {
            Value::list(a.values().chain(b.values()).cloned().collect::<Vec<_>>())
        }
        _ => Value::Null,
    });
    assert_eq!(
        run(
            &concat_fn,
            &[Value::list([i(1), i(2)]), Value::list([i(3), i(4)])]
        )
        .unwrap(),
        Value::list([i(1), i(2), i(3), i(4)])
    );
    assert_eq!(
        compiled(&concat_fn, &["[1,2]", "[3,4]"]),
        "concat([1,2], [3,4])"
    );

    let from_fn = sf("from", |args| args[0].clone());
    assert_eq!(
        run(&from_fn, &[Value::list([i(1), i(2), i(3)])]).unwrap(),
        Value::list([i(1), i(2), i(3)])
    );
    assert_eq!(compiled(&from_fn, &["[1,2,3]"]), "from([1,2,3])");

    let of_fn = sf("of", |args| Value::list(args.to_vec()));
    assert_eq!(
        run(&of_fn, &[i(1), i(2), i(3)]).unwrap(),
        Value::list([i(1), i(2), i(3)])
    );
    assert_eq!(compiled(&of_fn, &["1", "2", "3"]), "of(1, 2, 3)");

    // String methods
    let char_at_fn = sf("charAt", |args| {
        let idx = num(&args[1]) as usize;
        s(&args[0]
            .as_str()
            .unwrap_or("")
            .chars()
            .nth(idx)
            .map(String::from)
            .unwrap_or_default())
    });
    assert_eq!(run(&char_at_fn, &[s("hello"), i(1)]).unwrap(), s("e"));
    assert_eq!(compiled(&char_at_fn, &["hello", "1"]), "charAt(hello, 1)");

    let char_code_at_fn = sf("charCodeAt", |args| {
        let idx = num(&args[1]) as usize;
        i(args[0]
            .as_str()
            .unwrap_or("")
            .chars()
            .nth(idx)
            .map_or(0, |c| c as i64))
    });
    assert_eq!(
        run(&char_code_at_fn, &[s("hello"), i(1)]).unwrap(),
        i('e' as i64)
    );
    assert_eq!(
        compiled(&char_code_at_fn, &["hello", "1"]),
        "charCodeAt(hello, 1)"
    );

    let includes_fn = sf("includes", |args| {
        Value::Bool(
            args[0]
                .as_str()
                .unwrap_or("")
                .contains(args[1].as_str().unwrap_or("")),
        )
    });
    assert_eq!(
        run(&includes_fn, &[s("hello"), s("ell")]).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        compiled(&includes_fn, &["hello", "ell"]),
        "includes(hello, ell)"
    );

    let index_of_fn = sf("indexOf", |args| {
        i(args[0]
            .as_str()
            .unwrap_or("")
            .find(args[1].as_str().unwrap_or(""))
            .map_or(-1, |p| p as i64))
    });
    assert_eq!(run(&index_of_fn, &[s("hello"), s("e")]).unwrap(), i(1));
    assert_eq!(compiled(&index_of_fn, &["hello", "e"]), "indexOf(hello, e)");

    let split_fn = sf("split", |args| {
        Value::list(
            args[0]
                .as_str()
                .unwrap_or("")
                .split(args[1].as_str().unwrap_or(","))
                .map(s)
                .collect::<Vec<_>>(),
        )
    });
    assert_eq!(
        run(&split_fn, &[s("a,b,c"), s(",")]).unwrap(),
        Value::list([s("a"), s("b"), s("c")])
    );
    assert_eq!(compiled(&split_fn, &["a,b,c", ","]), "split(a,b,c, ,)");

    let trim_fn = sf("trim", |args| s(args[0].as_str().unwrap_or("").trim()));
    assert_eq!(run(&trim_fn, &[s(" hello ")]).unwrap(), s("hello"));
    assert_eq!(compiled(&trim_fn, &[" hello "]), "trim( hello )");

    let to_fixed_fn = sf("toFixed", |args| {
        s(&format!("{:.*}", num(&args[1]) as usize, num(&args[0])))
    });
    assert_eq!(
        run(&to_fixed_fn, &[Value::Float(3.14159), i(2)]).unwrap(),
        s("3.14")
    );
    assert_eq!(
        compiled(&to_fixed_fn, &["3.14159", "2"]),
        "toFixed(3.14159, 2)"
    );

    let abs_fn = sf("abs", |args| num_value(num(&args[0]).abs()));
    assert_eq!(run(&abs_fn, &[i(-5)]).unwrap(), i(5));
    assert_eq!(compiled(&abs_fn, &["-5"]), "abs(-5)");

    let pow_fn = sf("pow", |args| num_value(num(&args[0]).powf(num(&args[1]))));
    assert_eq!(run(&pow_fn, &[i(2), i(3)]).unwrap(), i(8));
    assert_eq!(compiled(&pow_fn, &["2", "3"]), "pow(2, 3)");

    // Not ported here: Date methods (toISOString, toDateString, getTime, getFullYear,
    // getMonth, getDay, getMinutes), RegExp methods (test, exec) and the
    // constant() parameter validation (constant() tests are ported elsewhere).
}

#[test]
#[ignore = "TS-only: ExpressionFunction.resolveJsFunction is a private JS-global lookup"]
fn expression_function__should_return_undefined_for_non_existent_javascript_functions() {
    // Intent: looking up a function that does not exist yields nothing.
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    assert!(!el.functions().contains_key("SomethingFunction"));
    assert!(!el.functions().contains_key("SomethingFunctionFound"));
}

#[test]
#[ignore = "TS-only: relies on globalThis and ExpressionFunction.resolveJsFunction"]
fn expression_function__should_find_functions_in_global_scope_that_are_not_in_js_function_map() {
    // Intent: a user-provided function (plusFunction) is found by name.
    let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
    el.add_function(ExpressionFunction::simple("plusFunction", |args| {
        Ok(i(num(&args[0]) as i64 * 2))
    }))
    .unwrap();
    assert!(el.functions().contains_key("plusFunction"));
}

#[test]
#[ignore = "TS-only: ExpressionFunction.getGlobalObject (globalThis / global)"]
fn expression_function__should_handle_edge_cases_in_get_global_object() {
    // No Rust equivalent: there is no global object.
}
