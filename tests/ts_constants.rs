//! Literal port of the TypeScript tests for `constant()` / `enum()`:
//! `constant-function-provider.test.ts`, and the constant/enum/deprecation parts
//! of `expression-function.test.ts` and `expression-language.test.ts`.
//!
//! Test names, inputs and expected values/messages are the TypeScript ones; the
//! only changes are the ones the language forces:
//!
//! * `globalThis` is the [`Constants`] registry, JS objects are `DynObject`s,
//!   JS classes / functions with static members are `ConstClass`es.
//! * `toThrow('x')` is a substring match on the error message.
//!
//! Not expressible in Rust, so not ported (every one is JS-specific):
//!
//! * `ConstantFunctionProvider > compile()` (all 6 tests) and `enum() function >
//!   should compile enum expressions correctly`: they assert the generated
//!   JavaScript source (`constant("Math.PI")`, `(function(v){...})`) and run it
//!   with `new Function(...)`. This crate compiles to PHP source, like Symfony;
//!   the PHP equivalents are in `tests/constants.rs`.
//! * `should reject a single string instead of a list`, and the
//!   `[1 as any]` half of `should reject an allowed constant that is not a
//!   non-empty string`: the Rust type system rules them out.
//! * `built-in constant() and enum() deprecation > should fall back to
//!   console.warn without process.emitWarning` / `should not fail without
//!   process.emitWarning nor console`: they swap Node.js globals. (The
//!   process-wide "reported once" behaviour is ported with a child process.)
//!
//! Extra, not in the TypeScript suite: `should_report_the_message_to_the_deprecation_handler`.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::constant::{ConstClass, ConstantFunctionProvider, Constants};
use expression_language::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------- helpers

fn obj(class: &str, props: Vec<(&str, Value)>) -> Value {
    let mut o = DynObject::new(class);
    for (k, v) in props {
        o = o.property(k, v);
    }
    o.into_value()
}

fn vals(pairs: Vec<(&str, Value)>) -> Values {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn silent(mut el: ExpressionLanguage) -> ExpressionLanguage {
    el.set_deprecation_handler(Arc::new(|_| {})).unwrap();
    el
}

#[track_caller]
fn assert_throws<T: std::fmt::Debug>(result: Result<T>, message: &str) {
    match result {
        Ok(v) => panic!("expected an error containing {message:?}, got Ok({v:?})"),
        Err(e) => assert!(
            e.message().contains(message),
            "expected an error containing {message:?}, got {e:?}"
        ),
    }
}

fn math() -> Value {
    obj(
        "Math",
        vec![
            ("PI", Value::Float(std::f64::consts::PI)),
            ("E", Value::Float(std::f64::consts::E)),
        ],
    )
}

fn status() -> Value {
    obj(
        "Object",
        vec![
            (
                "ACTIVE",
                obj(
                    "Object",
                    vec![("name", "ACTIVE".into()), ("code", 1.into())],
                ),
            ),
            (
                "INACTIVE",
                obj(
                    "Object",
                    vec![("name", "INACTIVE".into()), ("code", 0.into())],
                ),
            ),
        ],
    )
}

fn config(extra: Vec<(&str, Value)>) -> Value {
    let mut props = vec![
        ("API_URL", Value::from("https://example.test")),
        ("SECRET", Value::from("s3cr3t")),
    ];
    props.extend(extra);
    obj("Object", props)
}

fn roles() -> ConstClass {
    ConstClass::new("Roles")
        .constant("ROLE_ADMIN", "admin")
        .constant("ROLE_USER", "user")
        .constant("OTHER", "other")
}

/// The `beforeEach` of the provider tests: Math, Status, Config and Roles are globals.
fn globals() -> Constants {
    let constants = Constants::empty();
    constants.register("Math", math());
    constants.register("Status", status());
    constants.register("Config", config(vec![]));
    constants.register_class(roles());
    constants
}

fn language(constants: &Constants, allowed: &[&str]) -> ExpressionLanguage {
    let provider = ConstantFunctionProvider::new(allowed, constants.clone()).unwrap();
    let mut el = silent(ExpressionLanguage::with_constants(constants.clone()));
    el.register_provider(&provider).unwrap();
    el
}

fn default_language() -> (ExpressionLanguage, Constants) {
    let constants = globals();
    (
        language(
            &constants,
            &["Math.PI", "Config.API_URL", "Status.*", "Roles::ROLE_*"],
        ),
        constants,
    )
}

fn eval(el: &ExpressionLanguage, expression: &str) -> Result<Value> {
    el.evaluate(expression, &Values::new())
}

// ------------------------------------------------- ConstantFunctionProvider

mod constant_function_provider {
    use super::*;

    #[test]
    fn should_evaluate_the_allowed_constant_in() {
        let (el, _) = default_language();
        let rows: Vec<(&str, Value)> = vec![
            ("constant(\"Math.PI\")", Value::Float(std::f64::consts::PI)),
            (
                "constant(\"Config.API_URL\")",
                "https://example.test".into(),
            ),
            ("constant(\"Status.ACTIVE\").code", 1.into()),
            ("constant(\"Roles::ROLE_ADMIN\")", "admin".into()),
            ("enum(\"Status.INACTIVE\").name", "INACTIVE".into()),
        ];
        for (expression, expected) in rows {
            assert_eq!(eval(&el, expression).unwrap(), expected, "{expression}");
        }
    }

    #[test]
    fn should_refuse_the_constant_in() {
        let (el, _) = default_language();
        let rows = [
            (
                "constant(\"process.env.HOME\")",
                "Constant \"process.env.HOME\" is not allowed.",
            ),
            (
                "constant(\"Config.SECRET\")",
                "Constant \"Config.SECRET\" is not allowed.",
            ),
            (
                "constant(\"Config\")",
                "Constant \"Config\" is not allowed.",
            ),
            (
                "constant(\"Roles::OTHER\")",
                "Constant \"Roles::OTHER\" is not allowed.",
            ),
            (
                "constant(\"Status.ACTIVE.code\")",
                "Constant \"Status.ACTIVE.code\" is not allowed.",
            ),
            (
                "constant(\"Status\")",
                "Constant \"Status\" is not allowed.",
            ),
            (
                "constant(\"math.PI\")",
                "Constant \"math.PI\" is not allowed.",
            ),
            (
                "constant(\"Math.PIE\")",
                "Constant \"Math.PIE\" is not allowed.",
            ),
            (
                "constant(\"MathXPI\")",
                "Constant \"MathXPI\" is not allowed.",
            ),
            (
                "enum(\"Config.SECRET\")",
                "Enum case \"Config.SECRET\" is not allowed.",
            ),
        ];
        for (expression, message) in rows {
            assert_throws(eval(&el, expression), message);
        }
    }

    #[test]
    fn should_not_let_star_match_across_double_colon() {
        let constants = globals();
        let el = language(&constants, &["Ro*"]);
        assert_throws(
            eval(&el, "constant(\"Roles::ROLE_ADMIN\")"),
            "Constant \"Roles::ROLE_ADMIN\" is not allowed.",
        );
    }

    #[test]
    fn should_match_one_segment_per_star() {
        let constants = globals();
        let el = language(&constants, &["Status.*.*", "*.API_URL"]);
        assert_eq!(
            eval(&el, "constant(\"Status.ACTIVE.code\")").unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            eval(&el, "constant(\"Config.API_URL\")").unwrap(),
            Value::from("https://example.test")
        );
        assert_throws(
            eval(&el, "constant(\"Status.ACTIVE\")"),
            "Constant \"Status.ACTIVE\" is not allowed.",
        );
        assert_throws(
            eval(&el, "constant(\"process.env.API_URL\")"),
            "Constant \"process.env.API_URL\" is not allowed.",
        );
    }

    #[test]
    fn should_never_allow_a_prototype_segment_as_in() {
        let constants = globals();
        let el = language(&constants, &["Status.*", "Roles::*", "Config.*.*"]);
        let rows = [
            (
                "constant",
                "Status.constructor",
                "Constant \"Status.constructor\" is not allowed.",
            ),
            (
                "constant",
                "Status.__proto__",
                "Constant \"Status.__proto__\" is not allowed.",
            ),
            (
                "constant",
                "Roles::prototype",
                "Constant \"Roles::prototype\" is not allowed.",
            ),
            (
                "constant",
                "Config.constructor.name",
                "Constant \"Config.constructor.name\" is not allowed.",
            ),
            (
                "enum",
                "Status.constructor",
                "Enum case \"Status.constructor\" is not allowed.",
            ),
        ];
        for (function, name, message) in rows {
            assert_throws(eval(&el, &format!("{function}(\"{name}\")")), message);
            assert_throws(
                el.evaluate(
                    &format!("{function}(name)"),
                    &vals(vec![("name", name.into())]),
                ),
                message,
            );
        }
    }

    #[test]
    fn should_refuse_every_constant_when_none_is_allowed() {
        let constants = globals();
        let el = language(&constants, &[]);
        assert_throws(
            eval(&el, "constant(\"Math.PI\")"),
            "Constant \"Math.PI\" is not allowed.",
        );
    }

    #[test]
    fn should_check_a_name_computed_at_runtime() {
        let (el, _) = default_language();
        assert_eq!(
            el.evaluate(
                "constant(prefix ~ \"PI\")",
                &vals(vec![("prefix", "Math.".into())])
            )
            .unwrap(),
            Value::Float(std::f64::consts::PI)
        );
        assert_throws(
            el.evaluate(
                "constant(prefix ~ \"HOME\")",
                &vals(vec![("prefix", "process.env.".into())]),
            ),
            "Constant \"process.env.HOME\" is not allowed.",
        );
    }

    #[test]
    fn should_keep_the_errors_of_the_unrestricted_functions_for_an_allowed_name() {
        let constants = globals();
        constants.register(
            "Config",
            config(vec![("LIST", Value::list([1.into(), 2.into()]))]),
        );
        let el = language(&constants, &["Missing.*", "Config.LIST"]);
        assert_throws(
            eval(&el, "constant(\"Missing.VALUE\")"),
            "Constant 'Missing.VALUE' is not defined",
        );
        assert_throws(
            eval(&el, "enum(\"Config.LIST\")"),
            "The string \"Config.LIST\" is not the name of a valid enum case.",
        );
        assert_throws(
            eval(&el, "constant(1)"),
            "constant() expects parameter 1 to be string",
        );
        assert_throws(
            eval(&el, "enum(1)"),
            "enum() expects parameter 1 to be string",
        );
    }

    #[test]
    fn should_reject_an_allowed_constant_that_is_not_a_non_empty_string() {
        let err = ConstantFunctionProvider::new(&[""], Constants::empty()).unwrap_err();
        assert!(matches!(err, Error::Type(_)), "{err:?}");
        assert_eq!(
            err.message(),
            "An allowed constant must be a non-empty string."
        );
        // (`[1 as any]` cannot be written in Rust.)
    }

    #[test]
    fn should_reject_which_names_an_object_rather_than_a_constant() {
        let constants = globals();
        constants.register(
            "globalThis",
            obj(
                "Object",
                vec![
                    (
                        "process",
                        obj("process", vec![("env", obj("Object", vec![]))]),
                    ),
                    ("Date", ConstClass::new("Date").into_value()),
                ],
            ),
        );
        let rows = [
            (
                "Config",
                "\"Config\" is an object, use \"Config.*\" to allow its properties.",
            ),
            (
                "Math",
                "\"Math\" is an object, use \"Math.*\" to allow its properties.",
            ),
            (
                "Roles",
                "\"Roles\" is a class name, use \"Roles::*\" to allow its constants.",
            ),
            (
                "globalThis::process",
                "\"globalThis::process\" is an object, use \"globalThis.process.*\" to allow its properties.",
            ),
            (
                "globalThis::Date",
                "\"globalThis::Date\" is a class name, use \"globalThis.Date::*\" to allow its constants.",
            ),
        ];
        for (constant, message) in rows {
            let err = ConstantFunctionProvider::new(&[constant], constants.clone()).unwrap_err();
            assert!(matches!(err, Error::Type(_)), "{constant}: {err:?}");
            assert!(err.message().contains(message), "{constant}: {err:?}");
        }
    }

    #[test]
    fn should_accept_an_enum_case_an_array_a_name_not_defined_yet_and_the_constants_of_a_class() {
        let constants = globals();
        constants.register(
            "Config",
            config(vec![("LIST", Value::list([1.into(), 2.into()]))]),
        );
        let el = language(
            &constants,
            &[
                "Status.ACTIVE",
                "Status::INACTIVE",
                "Config.LIST",
                "Later.VALUE",
                "Roles::*",
                "Roles::ROLE_ADMIN",
                "Config.*",
            ],
        );
        constants.register("Later", obj("Object", vec![("VALUE", "later".into())]));

        assert_eq!(
            eval(&el, "enum(\"Status.ACTIVE\").code").unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            eval(&el, "enum(\"Status::INACTIVE\").code").unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            eval(&el, "constant(\"Config.LIST\")").unwrap(),
            Value::list([1.into(), 2.into()])
        );
        assert_eq!(
            eval(&el, "constant(\"Later.VALUE\")").unwrap(),
            Value::from("later")
        );
    }

    #[test]
    fn should_escape_regular_expression_characters_in_the_allowed_names() {
        let constants = globals();
        let el = language(&constants, &["Config.(API_URL|SECRET)"]);
        assert_throws(
            eval(&el, "constant(\"Config.SECRET\")"),
            "Constant \"Config.SECRET\" is not allowed.",
        );
    }
}

// ----------------------------- built-in constant() and enum() deprecation

mod built_in_constant_and_enum_deprecation {
    use super::*;

    fn message(name: &str) -> String {
        format!(
            "Using the built-in \"{name}()\" expression function is deprecated, register a \"ConstantFunctionProvider\" listing the allowed constants instead."
        )
    }

    /// Runs only inside the child process spawned by
    /// `should_report_the_built_in_function_as_deprecated_once`: the default
    /// handler reports once per message *per process*, like the TypeScript
    /// module-level `triggered` set that `jest.resetModules()` resets.
    #[test]
    fn child_process_for_the_once_test() {
        let Ok(name) = std::env::var("TS_CONSTANTS_DEPRECATION_CHILD") else {
            return;
        };
        let el = ExpressionLanguage::with_dialect(Dialect::Js);
        el.lint(format!("{name}(\"Math.PI\")").as_str(), &[], 0)
            .unwrap();
        el.lint(format!("{name}(\"Math.E\")").as_str(), &[], 0)
            .unwrap();
    }

    #[test]
    fn should_report_the_built_in_function_as_deprecated_once() {
        for name in ["constant", "enum"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "built_in_constant_and_enum_deprecation::child_process_for_the_once_test",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("TS_CONSTANTS_DEPRECATION_CHILD", name)
                .output()
                .unwrap();
            assert!(output.status.success(), "{name}: child failed");
            let stderr = String::from_utf8_lossy(&output.stderr);
            let reported: Vec<&str> = stderr
                .lines()
                .filter(|l| l.contains("is deprecated, register a"))
                .collect();
            assert_eq!(
                reported,
                vec![format!("Deprecated: {}", message(name))],
                "{name}"
            );
        }
    }

    #[test]
    fn should_report_the_message_to_the_deprecation_handler() {
        for name in ["constant", "enum"] {
            let reported = Arc::new(Mutex::new(Vec::<String>::new()));
            let sink = reported.clone();
            let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
            el.set_deprecation_handler(Arc::new(move |m| sink.lock().unwrap().push(m.to_owned())))
                .unwrap();
            el.lint(format!("{name}(\"Math.PI\")").as_str(), &[], 0)
                .unwrap();
            assert_eq!(*reported.lock().unwrap(), vec![message(name)]);
        }
    }

    #[test]
    fn should_not_report_the_functions_of_a_constant_function_provider() {
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        let constants = globals();
        let provider = ConstantFunctionProvider::new(&["Math.PI"], constants.clone()).unwrap();
        let mut el = ExpressionLanguage::with_constants(constants);
        el.set_deprecation_handler(Arc::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        }))
        .unwrap();
        el.register_provider(&provider).unwrap();
        assert_eq!(
            eval(&el, "constant(\"Math.PI\")").unwrap(),
            Value::Float(std::f64::consts::PI)
        );
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn should_not_report_a_function_that_is_not_called() {
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
        el.set_deprecation_handler(Arc::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        }))
        .unwrap();
        eval(&el, "max(1, 2)").unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }
}

// ------------------------------------------------- expression-function.test

mod expression_function {
    use super::*;

    fn call(function: &ExpressionFunction, arg: Value) -> Result<Value> {
        (function.evaluator())(&Values::new(), &[arg])
    }

    #[test]
    fn should_resolve_methods_in_js_function_map() {
        // only the `constant` assertions of this test: the other functions are JS built-ins
        let constant_func = ExpressionFunction::constant(Constants::new());
        assert_throws(
            call(&constant_func, 123.into()),
            "constant() expects parameter 1 to be string",
        );
        assert_throws(
            call(&constant_func, Value::Null),
            "constant() expects parameter 1 to be string",
        );
        // `undefined`
        assert_throws(
            (constant_func.evaluator())(&Values::new(), &[]),
            "constant() expects parameter 1 to be string",
        );
    }

    fn constant_globals() -> Constants {
        let constants = Constants::empty();
        constants.register("SIMPLE_GLOBAL", "global_value");
        constants.register(
            "TestClass",
            obj(
                "Object",
                vec![
                    ("CONSTANT_VALUE", "test_constant".into()),
                    ("NUMERIC_CONSTANT", 42.into()),
                    (
                        "Class",
                        obj("Object", vec![("CONSTANT_VALUE", "nested_constant".into())]),
                    ),
                ],
            ),
        );
        constants
    }

    mod constant_function {
        use super::*;

        #[test]
        fn should_handle_php_style_class_constants_with_double_colon_notation() {
            let f = ExpressionFunction::constant(constant_globals());
            assert_eq!(
                call(&f, "TestClass::CONSTANT_VALUE".into()).unwrap(),
                Value::from("test_constant")
            );
            assert_eq!(
                call(&f, "TestClass::NUMERIC_CONSTANT".into()).unwrap(),
                Value::Int(42)
            );
        }

        #[test]
        fn should_throw_error_for_non_existent_class_constants_with_double_colon_notation() {
            let f = ExpressionFunction::constant(constant_globals());
            assert_throws(
                call(&f, "NonExistentClass::CONSTANT".into()),
                "Constant 'NonExistentClass::CONSTANT' is not defined",
            );
            assert_throws(
                call(&f, "TestClass::MISSING_CONSTANT".into()),
                "Constant 'TestClass::MISSING_CONSTANT' is not defined",
            );
        }

        #[test]
        fn should_handle_nested_class_constants_with_double_colon_notation() {
            let f = ExpressionFunction::constant(constant_globals());
            assert_eq!(
                call(&f, "TestClass.Class::CONSTANT_VALUE".into()).unwrap(),
                Value::from("nested_constant")
            );
        }

        #[test]
        fn should_handle_simple_global_property_lookup_fallback() {
            let f = ExpressionFunction::constant(constant_globals());
            assert_eq!(
                call(&f, "SIMPLE_GLOBAL".into()).unwrap(),
                Value::from("global_value")
            );
        }

        #[test]
        fn should_handle_edge_cases_in_traverse_path_function() {
            let f = ExpressionFunction::constant(constant_globals());
            assert_throws(
                call(&f, "TestClass.MissingPath.CONSTANT".into()),
                "Constant 'TestClass.MissingPath.CONSTANT' is not defined",
            );
            assert_throws(
                call(&f, "TestClass.Class.InvalidProperty".into()),
                "Constant 'TestClass.Class.InvalidProperty' is not defined",
            );
        }

        #[test]
        fn should_handle_function_type_objects_in_traverse_path() {
            let constants = constant_globals();
            let f = ExpressionFunction::constant(constants.clone());
            constants.register_class(
                ConstClass::new("TestFunction")
                    .constant("FUNC_CONSTANT", "function_constant")
                    .constant(
                        "Nested",
                        obj("Object", vec![("VALUE", "nested_function_constant".into())]),
                    ),
            );
            assert_eq!(
                call(&f, "TestFunction::FUNC_CONSTANT".into()).unwrap(),
                Value::from("function_constant")
            );
            assert_eq!(
                call(&f, "TestFunction.Nested.VALUE".into()).unwrap(),
                Value::from("nested_function_constant")
            );
            constants.unregister("TestFunction");
        }
    }
}

// ---------------------------------------------- expression-language.test

mod expression_language_ts {
    use super::*;

    mod enum_function {
        use super::*;

        fn setup() -> ExpressionLanguage {
            let constants = Constants::empty();
            constants.register(
                "GenericEnum",
                obj(
                    "Object",
                    vec![
                        (
                            "VALUE",
                            obj(
                                "Object",
                                vec![("name", "VALUE".into()), ("number", 10.into())],
                            ),
                        ),
                        ("NULL_VALUE", Value::Null),
                        ("UNDEFINED_VALUE", Value::Null),
                        (
                            "INVALID_OBJECT",
                            obj(
                                "Object",
                                vec![("value", "something".into()), ("data", "test".into())],
                            ),
                        ),
                        (
                            "COMPLEX_OBJECT",
                            obj(
                                "Object",
                                vec![
                                    ("foo", "bar".into()),
                                    ("nested", obj("Object", vec![("deep", "value".into())])),
                                ],
                            ),
                        ),
                    ],
                ),
            );
            constants.register(
                "InputTypes",
                obj(
                    "Object",
                    vec![
                        ("TEXT", "text".into()),
                        ("NUM", 1.into()),
                        ("DEV", true.into()),
                        ("PROD", false.into()),
                    ],
                ),
            );
            silent(ExpressionLanguage::with_constants(constants))
        }

        #[test]
        fn should_throw_error_for_invalid_enum_name() {
            assert_throws(
                eval(&setup(), "enum(\"GenericEnum.CASE\")"),
                "The string \"GenericEnum.CASE\" is not the name of a valid enum case.",
            );
        }

        #[test]
        fn should_throw_error_for_malformed_enum_string() {
            assert_throws(
                eval(&setup(), "enum(\"NOT_AN_ENUM\")"),
                "The string \"NOT_AN_ENUM\" is not the name of a valid enum case.",
            );
        }

        #[test]
        fn should_throw_error_for_non_existent_enum_values() {
            assert_throws(
                eval(&setup(), "enum(\"NON_EXISTENT_ENUM.VALUE\")"),
                "The string \"NON_EXISTENT_ENUM.VALUE\" is not the name of a valid enum case.",
            );
        }

        #[test]
        fn should_work_in_complex_expressions() {
            assert_eq!(
                eval(&setup(), "enum(\"GenericEnum.VALUE\").number + 5").unwrap(),
                Value::Int(15)
            );
        }

        #[test]
        fn should_support_type_script_style_enums_string_number_boolean() {
            let el = setup();
            assert_eq!(
                eval(&el, "enum(\"InputTypes.TEXT\")").unwrap(),
                Value::from("text")
            );
            assert_eq!(
                eval(&el, "enum(\"InputTypes.NUM\")").unwrap(),
                Value::Int(1)
            );
            assert_eq!(
                eval(&el, "enum(\"InputTypes.DEV\")").unwrap(),
                Value::Bool(true)
            );
            assert_eq!(
                eval(&el, "enum(\"InputTypes.PROD\")").unwrap(),
                Value::Bool(false)
            );
        }

        #[test]
        fn should_cover_actual_enum_function_parameter_validation() {
            let el = setup();
            let evaluator = el.functions().get("enum").unwrap().evaluator().clone();
            for arg in [Value::Int(123), Value::Null, Value::from("")] {
                assert_throws(
                    evaluator(&Values::new(), &[arg]),
                    "enum() expects parameter 1 to be string",
                );
            }
        }

        #[test]
        fn should_throw_error_for_null_undefined_enum_values() {
            let el = setup();
            assert_throws(
                eval(&el, "enum(\"GenericEnum.NULL_VALUE\")"),
                "The string \"GenericEnum.NULL_VALUE\" is not the name of a valid enum case.",
            );
            assert_throws(
                eval(&el, "enum(\"GenericEnum.UNDEFINED_VALUE\")"),
                "The string \"GenericEnum.UNDEFINED_VALUE\" is not the name of a valid enum case.",
            );
        }

        #[test]
        fn should_throw_error_for_invalid_object_enums_without_name_property() {
            let el = setup();
            assert_throws(
                eval(&el, "enum(\"GenericEnum.INVALID_OBJECT\")"),
                "The string \"GenericEnum.INVALID_OBJECT\" is not the name of a valid enum case.",
            );
            assert_throws(
                eval(&el, "enum(\"GenericEnum.COMPLEX_OBJECT\")"),
                "The string \"GenericEnum.COMPLEX_OBJECT\" is not the name of a valid enum case.",
            );
        }
    }
}
