//! Port of Symfony's `ConstantFunctionProviderTest` and of the `constant()` /
//! `enum()` / deprecation tests of `ExpressionLanguageTest` (plus unit tests of
//! the [`Constants`] registry).
//!
//! The literal port of the TypeScript tests lives in `tests/ts_constants.rs`;
//! the TypeScript suite is the reference where both disagree:
//!
//! * `*` stands for `[^.:]*` (TypeScript), not PHP's `[^:]*`; PHP names never
//!   contain a `.`, so the PHP rows are unaffected,
//! * an entry naming a class or an object fails with `Error::Type` (TypeScript
//!   `TypeError`), not PHP's `InvalidArgumentException`,
//! * the deprecation text is the TypeScript one (no "Since symfony/... 8.2:"
//!   prefix, class name without namespace).
//!
//! Rust cannot `eval()` compiled PHP, so the "compiled" ways of the PHP tests
//! assert the generated source, and run the `getConstant()` / `getEnumCase()`
//! helpers the generated code calls.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::constant::{ConstClass, ConstantFunctionProvider, Constants, EnumCase};
use expression_language::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const NS: &str = "Symfony\\Component\\ExpressionLanguage\\Tests\\Fixtures";
const PROVIDER: &str = "Symfony\\Component\\ExpressionLanguage\\ConstantFunctionProvider";

fn foo_constants() -> String {
    format!("{NS}\\FooConstants")
}
fn foo_enum() -> String {
    format!("{NS}\\FooEnum")
}
fn foo_backed_enum() -> String {
    format!("{NS}\\FooBackedEnum")
}

/// The fixtures of the PHP tests, registered in a registry with the PHP core constants.
fn registry() -> Constants {
    let constants = Constants::new();
    constants.register(format!("{}::ROLE_ADMIN", foo_constants()), "admin");
    constants.register(format!("{}::SECRET", foo_constants()), "secret");
    // not an enum case, and not accepted as one either (see `enum_accepts_scalar_constants`)
    constants.register(
        format!("{}::LIST", foo_constants()),
        Value::list([Value::Int(1)]),
    );
    constants.register_enum_case(&foo_enum(), "Foo", None);
    constants.register_enum_case(&foo_backed_enum(), "Bar", Some("Foo".into()));
    constants.register_class(ConstClass::new("Countable"));
    constants
}

fn silent(mut el: ExpressionLanguage) -> ExpressionLanguage {
    el.set_deprecation_handler(Arc::new(|_| {})).unwrap();
    el
}

fn language(
    constants: &Constants,
    allowed: &[&str],
) -> (ExpressionLanguage, ConstantFunctionProvider) {
    let provider = ConstantFunctionProvider::new(allowed, constants.clone()).unwrap();
    let mut el = silent(ExpressionLanguage::with_constants(constants.clone()));
    el.register_provider(&provider).unwrap();
    (el, provider)
}

fn vals(pairs: Vec<(&str, Value)>) -> Values {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn names(list: &[&str]) -> Vec<Name> {
    list.iter().map(|n| Name::new(*n)).collect()
}

/// PHP's `addcslashes($s, $chars)` for the characters these tests need.
fn addcslashes(s: &str, chars: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if chars.contains(c) {
            match c {
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\0' => out.push_str("\\000"),
                c => {
                    out.push('\\');
                    out.push(c);
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// PHP's `var_export()` of a string without a NUL.
fn var_export(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn same(a: &Value, b: &Value) -> bool {
    a == b
}

// ------------------------------------------------- the "ways" of the tests

/// `calls()`: every way of running `function(name)` the PHP test goes through.
/// The compiled ways check the generated code, then run what it calls.
fn calls(
    el: &ExpressionLanguage,
    provider: &ConstantFunctionProvider,
    constants: &Constants,
    function: &str,
    name: &str,
) -> Vec<(&'static str, Result<Value>)> {
    let literal = format!("{}(\"{}\")", function, addcslashes(name, "\\\"\n"));
    let helper = if function == "constant" {
        "getConstant"
    } else {
        "getEnumCase"
    };
    let runtime = |name: &str| {
        if function == "constant" {
            ConstantFunctionProvider::get_constant(name, provider.regexp(), constants)
        } else {
            ConstantFunctionProvider::get_enum_case(name, provider.regexp(), constants)
        }
    };

    let mut ways = Vec::new();
    ways.push((
        "evaluated variable",
        el.evaluate(
            format!("{function}(name)").as_str(),
            &vals(vec![("name", name.into())]),
        ),
    ));

    let compiled = el
        .compile(format!("{function}(name)").as_str(), &names(&["name"]))
        .unwrap();
    assert_eq!(
        compiled,
        format!(
            "\\{PROVIDER}::{helper}($name, {})",
            var_export(provider.regexp())
        )
    );
    ways.push(("compiled variable", runtime(name)));

    ways.push((
        "evaluated literal",
        el.evaluate(literal.as_str(), &Values::new()),
    ));

    let compiled = el.compile(literal.as_str(), &[]).unwrap();
    let code_literal = format!("\"{}\"", addcslashes(name, "\0\t\"$\\"));
    let result = if provider.is_allowed(name) {
        let expected = if function == "constant" {
            format!("\\constant({code_literal})")
        } else {
            format!(
                "(\\constant({0}) instanceof \\UnitEnum ? \\constant({0}) : throw new \\Symfony\\Component\\ExpressionLanguage\\Exception\\TypeError({1}))",
                code_literal,
                var_export(&format!("The string \"{name}\" is not the name of a valid enum case."))
            )
        };
        assert_eq!(compiled, expected);
        // what `\constant(...)` does
        match constants.get(name) {
            Ok(v) if function == "enum" && !matches!(&v, Value::Object(o) if o.is_enum_case()) => {
                Err(Error::Type(format!(
                    "The string \"{name}\" is not the name of a valid enum case."
                )))
            }
            other => other,
        }
    } else {
        let kind = if function == "constant" {
            "Constant"
        } else {
            "Enum case"
        };
        let message = format!("{kind} \"{name}\" is not allowed.");
        assert_eq!(
            compiled,
            format!(
                "(throw new \\Symfony\\Component\\ExpressionLanguage\\Exception\\RuntimeException({}))",
                var_export(&message)
            )
        );
        Err(Error::Runtime(message))
    };
    ways.push(("compiled literal", result));
    ways
}

// ------------------------------------------------ ConstantFunctionProvider

#[test]
fn test_allowed_constant() {
    let fc = foo_constants();
    let fe = foo_enum();
    let rows: Vec<(&str, Vec<String>, String)> = vec![
        (
            "exact class constant",
            vec![format!("{fc}::ROLE_ADMIN")],
            format!("{fc}::ROLE_ADMIN"),
        ),
        (
            "constant name prefix",
            vec![format!("{fc}::ROLE_*")],
            format!("{fc}::ROLE_ADMIN"),
        ),
        (
            "all constants of a class",
            vec![format!("{fc}::*")],
            format!("{fc}::SECRET"),
        ),
        (
            "namespace prefix covers sub-namespaces",
            vec!["Symfony\\Component\\ExpressionLanguage\\Tests\\*::*".into()],
            format!("{fc}::SECRET"),
        ),
        (
            "leading backslash in the name",
            vec![format!("{fc}::ROLE_ADMIN")],
            format!("\\{fc}::ROLE_ADMIN"),
        ),
        (
            "leading backslash in the pattern",
            vec![format!("\\{fc}::ROLE_ADMIN")],
            format!("{fc}::ROLE_ADMIN"),
        ),
        (
            "exact global constant",
            vec!["PHP_VERSION".into()],
            "PHP_VERSION".into(),
        ),
        (
            "global constant prefix",
            vec!["PHP_*".into()],
            "PHP_EOL".into(),
        ),
        (
            "one of several patterns",
            vec!["E_ALL".into(), format!("{fc}::SECRET")],
            format!("{fc}::SECRET"),
        ),
        ("enum case", vec![format!("{fe}::*")], format!("{fe}::Foo")),
    ];

    for (row, allowed, name) in rows {
        let constants = registry();
        let allowed: Vec<&str> = allowed.iter().map(String::as_str).collect();
        let (el, provider) = language(&constants, &allowed);
        let expected = constants.get(&name).unwrap();
        for (way, result) in calls(&el, &provider, &constants, "constant", &name) {
            let value = result.unwrap_or_else(|e| panic!("{row} / {way}: {e:?}"));
            assert!(same(&expected, &value), "{row} / {way}: {value:?}");
        }
    }
    // the expected values are the ones PHP gives
    let constants = registry();
    assert_eq!(constants.get("PHP_VERSION").unwrap(), Value::from("8.5.0"));
    assert_eq!(constants.get("PHP_EOL").unwrap(), Value::from("\n"));
    assert_eq!(
        constants.get(&format!("{fc}::ROLE_ADMIN")).unwrap(),
        Value::from("admin")
    );
}

#[test]
fn test_denied_constant() {
    let fc = foo_constants();
    let ns = "Symfony\\Component\\ExpressionLanguage\\Tests";
    let rows: Vec<(&str, Vec<String>, String)> = vec![
        ("empty list", vec![], "PHP_VERSION".into()),
        (
            "global constant not listed",
            vec!["PHP_*".into()],
            "E_ALL".into(),
        ),
        (
            "other constant of the class",
            vec![format!("{fc}::ROLE_*")],
            format!("{fc}::SECRET"),
        ),
        (
            "class sharing the prefix",
            vec![format!("{fc}::*")],
            format!("{fc}X::SECRET"),
        ),
        (
            "class in another case",
            vec![format!("{fc}::*")],
            format!("{}::SECRET", fc.to_lowercase()),
        ),
        (
            "wildcard does not cross ::",
            vec![format!("{ns}\\Fixtures\\*")],
            format!("{fc}::SECRET"),
        ),
        (
            "namespaced constant with an allowed suffix",
            vec!["PHP_VERSION".into()],
            "Foo\\PHP_VERSION".into(),
        ),
        (
            "trailing newline",
            vec!["PHP_VERSION".into()],
            "PHP_VERSION\n".into(),
        ),
        (
            "two leading backslashes",
            vec!["PHP_VERSION".into()],
            "\\\\PHP_VERSION".into(),
        ),
        ("self", vec!["*::*".into()], "self::SECRET".into()),
        ("static", vec!["*::*".into()], "static::SECRET".into()),
        ("parent", vec!["*::*".into()], "parent::SECRET".into()),
        (
            "self with a leading backslash",
            vec!["*::*".into()],
            "\\self::SECRET".into(),
        ),
        (
            "self in another case",
            vec!["*::*".into()],
            "SELF::SECRET".into(),
        ),
    ];

    for (row, allowed, name) in rows {
        let constants = registry();
        let allowed: Vec<&str> = allowed.iter().map(String::as_str).collect();
        let (el, provider) = language(&constants, &allowed);
        let message = format!("Constant \"{name}\" is not allowed.");
        for (way, result) in calls(&el, &provider, &constants, "constant", &name) {
            match result {
                Err(Error::Runtime(m)) => assert_eq!(m, message, "{row} / {way}"),
                other => panic!("{row} / {way}: {other:?}"),
            }
        }
    }
}

#[test]
fn test_allowed_enum() {
    let constants = registry();
    let (el, provider) = language(
        &constants,
        &["Symfony\\Component\\ExpressionLanguage\\Tests\\Fixtures\\Foo*Enum::*"],
    );
    let name = format!("{}::Bar", foo_backed_enum());
    let expected = constants.get(&name).unwrap();
    for (way, result) in calls(&el, &provider, &constants, "enum", &name) {
        assert!(same(&expected, &result.unwrap()), "{way}");
    }
}

#[test]
fn test_denied_enum() {
    let constants = registry();
    let (el, provider) = language(&constants, &[&format!("{}::*", foo_enum())]);
    let name = format!("{}::Bar", foo_backed_enum());
    for (way, result) in calls(&el, &provider, &constants, "enum", &name) {
        match result {
            Err(Error::Runtime(m)) => {
                assert_eq!(m, format!("Enum case \"{name}\" is not allowed."), "{way}")
            }
            other => panic!("{way}: {other:?}"),
        }
    }
}

#[test]
fn test_allowed_constant_that_is_not_an_enum_case() {
    let constants = registry();
    let (el, provider) = language(&constants, &[&format!("{}::*", foo_constants())]);
    let name = format!("{}::LIST", foo_constants());
    for (way, result) in calls(&el, &provider, &constants, "enum", &name) {
        match result {
            Err(Error::Type(m)) => assert_eq!(
                m,
                format!("The string \"{name}\" is not the name of a valid enum case."),
                "{way}"
            ),
            other => panic!("{way}: {other:?}"),
        }
    }
}

#[test]
fn test_literal_names_are_checked_when_compiling() {
    let constants = registry();
    let (el, _) = language(&constants, &["PHP_VERSION"]);
    let compile = |e: &str| el.compile(e, &[]).unwrap();

    assert_eq!(
        compile("constant(\"PHP_VERSION\")"),
        "\\constant(\"PHP_VERSION\")"
    );
    assert_eq!(
        compile("enum(\"PHP_VERSION\")"),
        "(\\constant(\"PHP_VERSION\") instanceof \\UnitEnum ? \\constant(\"PHP_VERSION\") : throw new \\Symfony\\Component\\ExpressionLanguage\\Exception\\TypeError('The string \"PHP_VERSION\" is not the name of a valid enum case.'))"
    );
    assert_eq!(
        compile("constant(\"E_ALL\")"),
        "(throw new \\Symfony\\Component\\ExpressionLanguage\\Exception\\RuntimeException('Constant \"E_ALL\" is not allowed.'))"
    );
    assert_eq!(
        compile("enum(\"E_ALL\")"),
        "(throw new \\Symfony\\Component\\ExpressionLanguage\\Exception\\RuntimeException('Enum case \"E_ALL\" is not allowed.'))"
    );
    // `eval('return '.compile('true or constant("E_ALL")'))` is true: the throw is never reached
    assert_eq!(
        compile("true or constant(\"E_ALL\")"),
        "(true || (throw new \\Symfony\\Component\\ExpressionLanguage\\Exception\\RuntimeException('Constant \"E_ALL\" is not allowed.')))"
    );
    assert_eq!(
        el.evaluate("true or constant(\"E_ALL\")", &Values::new())
            .unwrap(),
        Value::Bool(true)
    );
}

#[test]
fn test_compiled_code_does_not_overwrite_variables() {
    let constants = registry();
    let fe_literal = foo_enum().replace('\\', "\\\\");
    let (el, provider) = language(
        &constants,
        &[
            &format!("{}::*", foo_constants()),
            &format!("{}::*", foo_enum()),
        ],
    );
    let values = vals(vec![
        ("name", format!("{}::SECRET", foo_constants()).into()),
        ("enumName", format!("{}::Foo", foo_enum()).into()),
        ("v", "!".into()),
    ]);
    let expressions = [
        "constant(name) ~ v".to_owned(),
        "enum(enumName).name ~ v".to_owned(),
        format!("enum(\"{fe_literal}::Foo\").name ~ v"),
    ];
    let expected = ["secret!", "Foo!", "Foo!"];
    let regexp = var_export(provider.regexp());
    let all_names = names(&["name", "enumName", "v"]);

    for (expression, expected) in expressions.iter().zip(expected) {
        assert_eq!(
            el.evaluate(expression.as_str(), &values).unwrap(),
            Value::from(expected),
            "{expression}"
        );
        let code = el.compile(expression.as_str(), &all_names).unwrap();
        assert!(code.ends_with(" . $v)"), "{expression}: {code}");
    }
    assert_eq!(
        el.compile(expressions[0].as_str(), &all_names).unwrap(),
        format!("(\\{PROVIDER}::getConstant($name, {regexp}) . $v)")
    );
    assert_eq!(
        el.compile(expressions[1].as_str(), &all_names).unwrap(),
        format!("(\\{PROVIDER}::getEnumCase($enumName, {regexp})->name . $v)")
    );
}

#[test]
fn test_class_name_without_constant_is_rejected() {
    for class in [foo_constants(), foo_enum(), "Countable".to_owned()] {
        let err = ConstantFunctionProvider::new(&[&class], registry()).unwrap_err();
        assert!(matches!(err, Error::Type(_)), "{err:?}");
        assert_eq!(
            err.message(),
            format!("\"{class}\" is a class name, use \"{class}::*\" to allow its constants.")
        );
    }
}

// ---------------------------------------------------- the regexp and getters

#[test]
fn the_regexp_is_the_php_one_with_the_typescript_wildcard() {
    let constants = Constants::new();
    let regexp = |allowed: &[&str]| {
        ConstantFunctionProvider::new(allowed, constants.clone())
            .unwrap()
            .regexp()
            .to_owned()
    };
    assert_eq!(regexp(&[]), "{(?!)}");
    assert_eq!(
        regexp(&["PHP_VERSION", "PHP_*", "Foo\\Bar::*", "\\Leading"]),
        "{^(?!\\\\?(?i:self|static|parent)::)\\\\?(?:PHP_VERSION|PHP_[^.:]*+|Foo\\\\Bar\\:\\:[^.:]*+|Leading)$}D"
    );
    // preg_quote()d metacharacters, and a wildcard that is not at the end
    assert_eq!(
        regexp(&["A.b+c=d!<>#-%/ x", "Foo\\*::*", "a*b"]),
        "{^(?!\\\\?(?i:self|static|parent)::)\\\\?(?:A\\.b\\+c\\=d\\!\\<\\>\\#\\-%/ x|Foo\\\\[^.:]*\\:\\:[^.:]*+|a[^.:]*b)$}D"
    );
    assert_eq!(regexp(&["a\0b"]).matches("a\\000b").count(), 1);
}

#[test]
fn regexp_metacharacters_in_allowed_names_are_literals() {
    let constants = Constants::new();
    let p =
        ConstantFunctionProvider::new(&["A.b+c=d!<>#-%/ x", "a\0b", "Q(1|2)"], constants).unwrap();
    assert!(p.is_allowed("A.b+c=d!<>#-%/ x"));
    assert!(p.is_allowed("a\0b"));
    assert!(p.is_allowed("Q(1|2)"));
    assert!(!p.is_allowed("AxbbbcXd"));
    assert!(!p.is_allowed("Q1"));
    assert!(!p.is_allowed("a\\000b"));
}

#[test]
fn get_constant_and_get_enum_case() {
    let constants = registry();
    let (_, provider) = language(
        &constants,
        &[
            &format!("{}::*", foo_constants()),
            &format!("{}::*", foo_enum()),
        ],
    );
    let regexp = provider.regexp();
    let secret = format!("{}::SECRET", foo_constants());
    let list = format!("{}::LIST", foo_constants());
    assert_eq!(
        ConstantFunctionProvider::get_constant(&secret, regexp, &constants).unwrap(),
        Value::from("secret")
    );
    let err = ConstantFunctionProvider::get_constant("E_ALL", regexp, &constants).unwrap_err();
    assert_eq!(
        err,
        Error::Runtime("Constant \"E_ALL\" is not allowed.".into())
    );
    let err = ConstantFunctionProvider::get_enum_case("E_ALL", regexp, &constants).unwrap_err();
    assert_eq!(
        err,
        Error::Runtime("Enum case \"E_ALL\" is not allowed.".into())
    );
    let err = ConstantFunctionProvider::get_enum_case(&list, regexp, &constants).unwrap_err();
    assert_eq!(
        err,
        Error::Type(format!(
            "The string \"{list}\" is not the name of a valid enum case."
        ))
    );
    let case = ConstantFunctionProvider::get_enum_case(
        &format!("{}::Foo", foo_enum()),
        regexp,
        &constants,
    )
    .unwrap();
    assert!(matches!(&case, Value::Object(o) if o.is_enum_case()));
    // a pattern in the "never" form allows nothing, another PCRE pattern is run as is
    assert!(ConstantFunctionProvider::get_constant("PHP_EOL", "{(?!)}", &constants).is_err());
    assert!(ConstantFunctionProvider::get_constant("PHP_EOL", "{^PHP_EOL$}D", &constants).is_ok());
}

// ------------------------------------------------- ExpressionLanguageTest

fn builtin_language(constants: Constants) -> ExpressionLanguage {
    silent(ExpressionLanguage::with_constants(constants))
}

const TYPE_ERROR_ENUM: &str = "(static fn ($v) => \\constant($v) instanceof \\UnitEnum ? \\constant($v) : throw new \\Symfony\\Component\\ExpressionLanguage\\Exception\\TypeError(\\sprintf('The string \"%s\" is not the name of a valid enum case.', $v)))";

#[test]
fn test_constant_function() {
    let el = builtin_language(registry());
    assert_eq!(
        el.evaluate("constant(\"PHP_VERSION\")", &Values::new())
            .unwrap(),
        Value::from("8.5.0")
    );
    assert_eq!(
        el.compile("constant(\"PHP_VERSION\")", &[]).unwrap(),
        "\\constant(\"PHP_VERSION\")"
    );
}

#[test]
fn test_enum_function_with_constant_throws() {
    let el = builtin_language(registry());
    let name = format!("{}::LIST", foo_constants());
    let err = el
        .evaluate(
            format!("enum(\"{}\")", name.replace('\\', "\\\\")).as_str(),
            &Values::new(),
        )
        .unwrap_err();
    assert_eq!(
        err,
        Error::Type(format!(
            "The string \"{name}\" is not the name of a valid enum case."
        ))
    );
}

/// Deviation from PHP, where `enum("PHP_VERSION")` throws: like the TypeScript
/// `enum()`, a constant that is a string, a number or a boolean is a valid
/// "enum case" (TypeScript enums are plain values).
#[test]
fn enum_accepts_scalar_constants() {
    let el = builtin_language(registry());
    assert_eq!(
        el.evaluate("enum(\"PHP_VERSION\")", &Values::new())
            .unwrap(),
        Value::from("8.5.0")
    );
    assert_eq!(
        el.evaluate("enum(\"PHP_INT_SIZE\")", &Values::new())
            .unwrap(),
        Value::Int(8)
    );
}

#[test]
fn test_compiled_enum_function_with_constant_throws() {
    let el = builtin_language(registry());
    assert_eq!(
        el.compile("enum(\"PHP_VERSION\")", &[]).unwrap(),
        format!("{TYPE_ERROR_ENUM}(\"PHP_VERSION\")")
    );
}

fn enum_expression(class: &str, case: &str) -> String {
    format!("enum(\"{}::{}\")", class.replace('\\', "\\\\"), case)
}

#[test]
fn test_enum_function() {
    let constants = registry();
    let el = builtin_language(constants.clone());
    let result = el
        .evaluate(enum_expression(&foo_enum(), "Foo").as_str(), &Values::new())
        .unwrap();
    assert!(same(
        &result,
        &constants.get(&format!("{}::Foo", foo_enum())).unwrap()
    ));
}

#[test]
fn test_compiled_enum_function() {
    let el = builtin_language(registry());
    let code = el
        .compile(enum_expression(&foo_enum(), "Foo").as_str(), &[])
        .unwrap();
    assert_eq!(
        code,
        format!(
            "{TYPE_ERROR_ENUM}(\"{}::Foo\")",
            foo_enum().replace('\\', "\\\\")
        )
    );
}

#[test]
fn test_backed_enum_function() {
    let constants = registry();
    let el = builtin_language(constants.clone());
    let result = el
        .evaluate(
            enum_expression(&foo_backed_enum(), "Bar").as_str(),
            &Values::new(),
        )
        .unwrap();
    assert!(same(
        &result,
        &constants
            .get(&format!("{}::Bar", foo_backed_enum()))
            .unwrap()
    ));
    assert_eq!(
        el.evaluate(
            format!("{}.value", enum_expression(&foo_backed_enum(), "Bar")).as_str(),
            &Values::new()
        )
        .unwrap(),
        Value::from("Foo")
    );
}

#[test]
fn test_compiled_enum_function_with_backed_enum() {
    let el = builtin_language(registry());
    let code = el
        .compile(enum_expression(&foo_backed_enum(), "Bar").as_str(), &[])
        .unwrap();
    assert_eq!(
        code,
        format!(
            "{TYPE_ERROR_ENUM}(\"{}::Bar\")",
            foo_backed_enum().replace('\\', "\\\\")
        )
    );
}

#[test]
fn test_linting_builtin_constant_functions_is_deprecated() {
    for function in ["constant", "enum"] {
        let reported = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = reported.clone();
        let mut el = ExpressionLanguage::new();
        el.set_deprecation_handler(Arc::new(move |m| sink.lock().unwrap().push(m.to_owned())))
            .unwrap();
        el.lint(format!("{function}(\"PHP_VERSION\")").as_str(), &[], 0)
            .unwrap();
        assert_eq!(
            *reported.lock().unwrap(),
            vec![format!(
                "Using the built-in \"{function}()\" expression function is deprecated, register a \"ConstantFunctionProvider\" listing the allowed constants instead."
            )]
        );
    }
}

#[test]
fn test_compiled_enum_function_inside_expression() {
    let el = builtin_language(registry());
    let enum_call = enum_expression(&foo_enum(), "Foo");
    let compiled_call = format!(
        "{TYPE_ERROR_ENUM}(\"{}::Foo\")",
        foo_enum().replace('\\', "\\\\")
    );
    let compile = |e: String| el.compile(e.as_str(), &names(&["foo", "v"])).unwrap();

    assert_eq!(
        compile(format!("{enum_call} == foo")),
        format!("({compiled_call} == $foo)")
    );
    assert_eq!(
        compile(format!("foo == {enum_call}")),
        format!("($foo == {compiled_call})")
    );
    assert_eq!(
        compile(format!("{enum_call}.name ~ v")),
        format!("({compiled_call}->name . $v)")
    );
    assert_eq!(
        compile(format!("[{enum_call}, v]")),
        format!("[0 => {compiled_call}, 1 => $v]")
    );

    let values = vals(vec![("foo", Value::Null), ("v", "bar".into())]);
    assert_eq!(
        el.evaluate(format!("{enum_call} == foo").as_str(), &values)
            .unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        el.evaluate(format!("foo == {enum_call}").as_str(), &values)
            .unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        el.evaluate(format!("{enum_call}.name ~ v").as_str(), &values)
            .unwrap(),
        Value::from("Foobar")
    );
    let list = el
        .evaluate(format!("[{enum_call}, v]").as_str(), &values)
        .unwrap();
    let list = list.as_array().unwrap();
    assert!(same(
        list.get(&Key::Int(0)).unwrap(),
        &registry_case(&el, &foo_enum(), "Foo")
    ));
    assert_eq!(list.get(&Key::Int(1)).unwrap(), &Value::from("bar"));
}

fn registry_case(el: &ExpressionLanguage, class: &str, case: &str) -> Value {
    el.constants().get(&format!("{class}::{case}")).unwrap()
}

#[test]
fn test_evaluate_throws_an_exception_of_the_component() {
    let constants = registry();
    let list = format!("{}::LIST", foo_constants());
    let (el, _) = language(&constants, &["PHP_VERSION", &list]);
    let not_an_enum_case = format!("enum(\"{}\")", list.replace('\\', "\\\\"));
    let rows: [(&str, fn(&Error) -> bool); 3] = [
        ("constant(\"E_ALL\")", |e| matches!(e, Error::Runtime(_))),
        ("enum(\"E_ALL\")", |e| matches!(e, Error::Runtime(_))),
        (&not_an_enum_case, |e| matches!(e, Error::Type(_))),
    ];
    for (expression, kind) in rows {
        let err = el.evaluate(expression, &Values::new()).unwrap_err();
        assert!(kind(&err), "{expression}: {err:?}");
    }
}

// ------------------------------------------- built-ins and deprecate()

#[test]
fn builtin_constant_and_enum_are_deprecated_and_registered_like_php() {
    let el = ExpressionLanguage::new();
    let order: Vec<&String> = el.functions().keys().collect();
    assert_eq!(order, ["constant", "min", "max", "count", "enum"]);
    for name in ["constant", "enum"] {
        assert_eq!(
            el.functions()[name].deprecation(),
            Some(
                format!(
                    "Using the built-in \"{name}()\" expression function is deprecated, register a \"ConstantFunctionProvider\" listing the allowed constants instead."
                )
                .as_str()
            )
        );
    }
    for name in ["min", "max", "count"] {
        assert_eq!(el.functions()[name].deprecation(), None, "{name}");
    }
}

#[test]
fn expression_function_deprecate_and_get_deprecation() {
    let f = ExpressionFunction::simple("answer", |_| Ok(Value::Int(42)));
    assert_eq!(f.deprecation(), None);
    let f = f.deprecate("answer() is deprecated");
    assert_eq!(f.deprecation(), Some("answer() is deprecated"));
    assert_eq!(f.name(), "answer");

    // parsing an expression that calls it reports the message, once per parse
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let (c, s) = (count.clone(), seen.clone());
    let mut el = ExpressionLanguage::new();
    el.add_function(f).unwrap();
    el.set_deprecation_handler(Arc::new(move |m| {
        c.fetch_add(1, Ordering::SeqCst);
        s.lock().unwrap().push(m.to_owned());
    }))
    .unwrap();
    assert_eq!(
        el.evaluate("answer()", &Values::new()).unwrap(),
        Value::Int(42)
    );
    assert_eq!(
        el.evaluate("answer() + 1", &Values::new()).unwrap(),
        Value::Int(43)
    );
    assert_eq!(el.evaluate("1 + 1", &Values::new()).unwrap(), Value::Int(2));
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(*seen.lock().unwrap(), vec!["answer() is deprecated"; 2]);
}

#[test]
fn the_unrestricted_functions_are_not_deprecated() {
    let constants = Constants::new();
    assert_eq!(
        ExpressionFunction::constant(constants.clone()).deprecation(),
        None
    );
    assert_eq!(ExpressionFunction::enum_case(constants).deprecation(), None);
}

// ----------------------------------------------------------- Constants

#[test]
fn constants_has_the_php_core_constants() {
    let c = Constants::new();
    assert_eq!(c.get("PHP_INT_MAX").unwrap(), Value::Int(i64::MAX));
    assert_eq!(c.get("PHP_INT_MIN").unwrap(), Value::Int(i64::MIN));
    assert_eq!(c.get("PHP_INT_SIZE").unwrap(), Value::Int(8));
    assert_eq!(
        c.get("PHP_FLOAT_EPSILON").unwrap(),
        Value::Float(f64::EPSILON)
    );
    assert_eq!(c.get("PHP_FLOAT_MAX").unwrap(), Value::Float(f64::MAX));
    assert_eq!(
        c.get("PHP_FLOAT_MIN").unwrap(),
        Value::Float(f64::MIN_POSITIVE)
    );
    assert_eq!(c.get("PHP_EOL").unwrap(), Value::from("\n"));
    assert_eq!(c.get("E_ALL").unwrap(), Value::Int(30719));
    assert_eq!(c.get("E_USER_DEPRECATED").unwrap(), Value::Int(16384));
    assert_eq!(c.get("M_PI").unwrap(), Value::Float(std::f64::consts::PI));
    assert_eq!(c.get("M_E").unwrap(), Value::Float(std::f64::consts::E));
    assert_eq!(c.get("JSON_PRETTY_PRINT").unwrap(), Value::Int(128));
    assert_eq!(c.get("SORT_STRING").unwrap(), Value::Int(2));
    assert!(matches!(c.get("INF").unwrap(), Value::Float(f) if f.is_infinite()));
    assert!(matches!(c.get("NAN").unwrap(), Value::Float(f) if f.is_nan()));
    // a leading backslash is allowed, like in PHP
    assert_eq!(c.get("\\PHP_INT_SIZE").unwrap(), Value::Int(8));
    // case-sensitive
    assert!(c.get("php_eol").is_err());
    assert!(Constants::empty().get("PHP_EOL").is_err());
}

#[test]
fn constants_register_get_and_share() {
    let c = Constants::empty();
    let clone = c.clone();
    c.register("MY_CONST", 5).register("Config.X", 1);
    assert_eq!(clone.get("MY_CONST").unwrap(), Value::Int(5));
    // a dotted root name is a plain name; it is not the path `Config` -> `X`
    assert_eq!(
        clone.get("Config.X").unwrap_err(),
        Error::Php("Constant 'Config.X' is not defined".into())
    );
    clone.register("MY_CONST", "other");
    assert_eq!(c.get("MY_CONST").unwrap(), Value::from("other"));
    assert!(c.unregister("MY_CONST"));
    assert!(!c.unregister("MY_CONST"));
    assert_eq!(
        c.get("MY_CONST").unwrap_err(),
        Error::Php("Constant 'MY_CONST' is not defined".into())
    );
}

#[test]
fn constants_classes_and_enum_cases() {
    let c = Constants::empty();
    c.register("App\\Roles::ROLE_ADMIN", "admin");
    c.register("App\\Roles::ROLE_USER", "user");
    assert_eq!(c.get("App\\Roles::ROLE_USER").unwrap(), Value::from("user"));
    assert_eq!(
        c.get("\\App\\Roles::ROLE_ADMIN").unwrap(),
        Value::from("admin")
    );
    assert!(c.is_class("App\\Roles"));
    assert!(c.is_class("\\App\\Roles"));
    assert!(!c.is_class("App\\Roles::ROLE_USER"));
    assert!(!c.is_class("App\\Missing"));
    assert_eq!(
        c.get("App\\Roles::NOPE").unwrap_err().message(),
        "Constant 'App\\Roles::NOPE' is not defined"
    );
    assert_eq!(
        c.get("Nope\\Roles::ROLE_USER").unwrap_err().message(),
        "Constant 'Nope\\Roles::ROLE_USER' is not defined"
    );

    let case = c.register_enum_case("App\\Suit", "Hearts", Some("H".into()));
    let Value::Object(o) = &case else { panic!() };
    assert!(o.is_enum_case());
    assert_eq!(o.class_name(), "App\\Suit");
    assert_eq!(o.get_property("name"), Some(Value::from("Hearts")));
    assert_eq!(o.get_property("value"), Some(Value::from("H")));
    assert_eq!(o.get_property("other"), None);
    assert!(same(&c.get("App\\Suit::Hearts").unwrap(), &case));

    let unit = EnumCase::new("App\\Unit", "A").into_value();
    let Value::Object(u) = &unit else { panic!() };
    assert_eq!(u.get_property("value"), None);

    // a class registered whole, and a class that is later extended
    c.register_class(ConstClass::new("Countable"));
    assert!(c.is_class("Countable"));
    c.register("Countable::COUNT_RECURSIVE", 1);
    assert_eq!(c.get("Countable::COUNT_RECURSIVE").unwrap(), Value::Int(1));
}

#[test]
fn constants_traverse_arrays_and_objects() {
    let c = Constants::empty();
    c.register(
        "Config",
        DynObject::new("Config")
            .property("LIST", Value::list([Value::Int(1), Value::Int(2)]))
            .property("MAP", Value::hash([("k", "v")]))
            .into_value(),
    );
    assert_eq!(c.get("Config.LIST.1").unwrap(), Value::Int(2));
    assert_eq!(c.get("Config.MAP.k").unwrap(), Value::from("v"));
    assert!(c.get("Config.LIST.2").is_err());
    assert!(c.get("Config.LIST.1.x").is_err());
    assert!(c.get("Config.MAP::k").is_ok());
    assert!(c.get("").is_err());
    assert!(c.get("::").is_err());
}

#[test]
fn language_constants_accessor_and_with_constants() {
    let constants = Constants::empty();
    constants.register("ANSWER", 42);
    let el = silent(ExpressionLanguage::with_constants(constants.clone()));
    assert_eq!(
        el.evaluate("constant(\"ANSWER\")", &Values::new()).unwrap(),
        Value::Int(42)
    );
    assert_eq!(
        el.evaluate("constant(\"PHP_EOL\")", &Values::new())
            .unwrap_err()
            .message(),
        "Constant 'PHP_EOL' is not defined"
    );
    // the registry is shared: later registrations are visible
    el.constants().register("LATER", "x");
    assert_eq!(
        el.evaluate("constant(\"LATER\")", &Values::new()).unwrap(),
        Value::from("x")
    );
    assert_eq!(constants.get("LATER").unwrap(), Value::from("x"));
    // new() starts with the PHP constants
    let el = silent(ExpressionLanguage::new());
    assert_eq!(
        el.evaluate("constant(\"PHP_INT_SIZE\")", &Values::new())
            .unwrap(),
        Value::Int(8)
    );
}
