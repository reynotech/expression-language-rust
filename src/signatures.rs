//! Metadata of the built-in functions and of the function providers.
//!
//! The signatures describe what the implementations accept (PHP 8 weak-mode
//! coercion included, which is why most parameters take any scalar); they do
//! not change how a function runs. `deterministic` and `pure` are set for the
//! functions whose result depends on their arguments only.

use crate::function::{Dialect, FunctionSignature, Parameter};
use crate::schema::Type;

fn req(name: &str, ty: Type) -> Parameter {
    Parameter::new(name, ty)
}

fn opt(name: &str, ty: Type, default: &str) -> Parameter {
    Parameter::new(name, ty).default_value(default)
}

fn strings() -> Type {
    Type::union([Type::String, Type::array(Type::String)])
}

fn nullable(ty: Type) -> Type {
    Type::optional(ty)
}

fn pure(sig: FunctionSignature, example: &str) -> FunctionSignature {
    sig.deterministic(true).pure(true).example(example)
}

/// `count()`, shared by the built-ins and the array provider. The JavaScript
/// built-in ignores a `mode` that is not `1`, so it takes any value.
fn count(mode: Type) -> FunctionSignature {
    pure(
        FunctionSignature::new()
            .describe("The number of elements of an array.")
            .param(req("value", Type::array(Type::Any)))
            .param(opt("mode", mode, "0"))
            .returns(Type::Integer),
        "count([1, 2, 3])",
    )
}

/// The signatures of the built-ins of the Strict dialect: what they accept is
/// exactly what the parameters say (there is no weak-mode coercion).
fn strict_builtin(name: &str) -> Option<FunctionSignature> {
    let rounding = |describe: &str, example: &str| {
        pure(
            FunctionSignature::new()
                .describe(describe)
                .param(req("num", Type::Number))
                .returns(Type::Integer),
            example,
        )
    };
    Some(match name {
        "min" | "max" => pure(
            FunctionSignature::new()
                .describe(if name == "min" {
                    "The smallest of several numbers or strings, or of the values of an array (all numbers or all strings)."
                } else {
                    "The largest of several numbers or strings, or of the values of an array (all numbers or all strings)."
                })
                .param(req("value", Type::Any))
                .param(req("values", Type::Any).variadic())
                .returns(Type::Any),
            if name == "min" {
                "min(1, 2, 3)"
            } else {
                "max([1, 2, 3])"
            },
        ),
        "count" => pure(
            FunctionSignature::new()
                .describe("The number of elements of an array.")
                .param(req("value", Type::array(Type::Any)))
                .returns(Type::Integer),
            "count([1, 2, 3])",
        ),
        "len" => pure(
            FunctionSignature::new()
                .describe("The number of Unicode code points of a string.")
                .param(req("value", Type::String))
                .returns(Type::Integer),
            "len('héllo')",
        ),
        "str" => pure(
            FunctionSignature::new()
                .describe("A string, boolean or number as a string (floats in plain notation, always with a fractional digit).")
                .param(req(
                    "value",
                    Type::union([Type::String, Type::Number, Type::Boolean]),
                ))
                .returns(Type::String),
            "str(1.5)",
        ),
        "int" => pure(
            FunctionSignature::new()
                .describe("An integer from an integer, an integral float or a decimal integer string.")
                .param(req("value", Type::union([Type::String, Type::Number])))
                .returns(Type::Integer),
            "int('42')",
        ),
        "float" => pure(
            FunctionSignature::new()
                .describe("A float from a number or a decimal number string.")
                .param(req("value", Type::union([Type::String, Type::Number])))
                .returns(Type::Float),
            "float('1.5')",
        ),
        "intdiv" => pure(
            FunctionSignature::new()
                .describe("The integer division of two integers, truncated toward zero.")
                .param(req("num1", Type::Integer))
                .param(req("num2", Type::Integer))
                .returns(Type::Integer),
            "intdiv(7, 2)",
        ),
        "floor" => rounding("A number rounded toward negative infinity, as an integer.", "floor(2.7)"),
        "ceil" => rounding("A number rounded toward positive infinity, as an integer.", "ceil(2.1)"),
        "round" => rounding("A number rounded half away from zero, as an integer.", "round(2.5)"),
        _ => return None,
    })
}

/// The signature of a built-in function of `dialect`.
pub(crate) fn builtin(name: &str, dialect: Dialect) -> Option<FunctionSignature> {
    if dialect == Dialect::Strict {
        return strict_builtin(name);
    }
    Some(match name {
        "min" | "max" => pure(
            FunctionSignature::new()
                .describe(if name == "min" {
                    "The smallest of several values, or of the values of an array."
                } else {
                    "The largest of several values, or of the values of an array."
                })
                .param(req("value", Type::Any))
                .param(req("values", Type::Any).variadic())
                .returns(Type::Any),
            if name == "min" {
                "min(1, 2, 3)"
            } else {
                "max([1, 2, 3])"
            },
        ),
        "count" => count(if dialect == Dialect::Js {
            Type::Any
        } else {
            Type::Integer
        }),
        "constant" => FunctionSignature::new()
            .describe("The value of a PHP constant, resolved in the registered constants.")
            .param(req("name", Type::String))
            .returns(Type::Any)
            .deterministic(true)
            .example("constant('PHP_VERSION')"),
        "enum" => FunctionSignature::new()
            .describe("An enum case, resolved in the registered constants.")
            .param(req("name", Type::String))
            .returns(Type::Any)
            .deterministic(true)
            .example("enum('App\\Status::Active')"),
        "isset" if dialect == Dialect::Js => pure(
            FunctionSignature::new()
                .describe("Whether every argument is defined and not null.")
                .param(req("values", Type::Any).variadic())
                .returns(Type::Boolean),
            "isset(user, user.name)",
        ),
        "now" if dialect == Dialect::Js => FunctionSignature::new()
            .describe("The current time in milliseconds since the Unix epoch.")
            .no_params()
            .returns(Type::Integer)
            .example("now()"),
        _ => return None,
    })
}

/// The signature of a function of one of the providers (`None` for any other name).
pub(crate) fn provider(name: &str) -> Option<FunctionSignature> {
    let number = || req("num", Type::Number);
    let string = || req("string", Type::String);
    let array = || req("array", Type::array(Type::Any));
    let any_list = || Type::array(Type::Any);
    let trim = |describe: &str| {
        pure(
            FunctionSignature::new()
                .describe(describe)
                .param(string())
                .param(opt("characters", Type::String, "\" \\n\\r\\t\\v\\0\""))
                .returns(Type::String),
            "trim('  a ')",
        )
    };
    let unary_string = |describe: &str, example: &str| {
        pure(
            FunctionSignature::new()
                .describe(describe)
                .param(string())
                .returns(Type::String),
            example,
        )
    };
    let calendar = |describe: &str, example: &str| {
        FunctionSignature::new()
            .describe(describe)
            .param(req("format", Type::String))
            .param(opt("timestamp", nullable(Type::Integer), "null"))
            .returns(Type::String)
            .example(example)
    };
    let mktime = |describe: &str, example: &str| {
        let part = |name: &str| opt(name, nullable(Type::Integer), "null");
        FunctionSignature::new()
            .describe(describe)
            .param(req("hour", Type::Integer))
            .param(part("minute"))
            .param(part("second"))
            .param(part("month"))
            .param(part("day"))
            .param(part("year"))
            .returns(Type::Integer)
            .example(example)
    };
    Some(match name {
        // math
        "abs" => pure(
            FunctionSignature::new()
                .describe("The absolute value.")
                .param(number())
                .returns(Type::Number),
            "abs(-3)",
        ),
        "ceil" => pure(
            FunctionSignature::new()
                .describe("Rounds up.")
                .param(number())
                .returns(Type::Float),
            "ceil(1.2)",
        ),
        "floor" => pure(
            FunctionSignature::new()
                .describe("Rounds down.")
                .param(number())
                .returns(Type::Float),
            "floor(1.8)",
        ),
        "round" => pure(
            FunctionSignature::new()
                .describe("Rounds to a precision.")
                .param(number())
                .param(opt("precision", Type::Integer, "0"))
                .param(opt("mode", Type::Integer, "1"))
                .returns(Type::Float),
            "round(3.14159, 2)",
        ),
        "sqrt" => pure(
            FunctionSignature::new()
                .describe("The square root.")
                .param(number())
                .returns(Type::Float),
            "sqrt(16)",
        ),
        "pow" => pure(
            FunctionSignature::new()
                .describe("Raises a number to a power.")
                .param(req("num", Type::Number))
                .param(req("exponent", Type::Number))
                .returns(Type::Number),
            "pow(2, 8)",
        ),
        // strings
        "strtolower" => unary_string("Lowercases a string.", "strtolower('AB')"),
        "strtoupper" => unary_string("Uppercases a string.", "strtoupper('ab')"),
        "ucfirst" => unary_string("Uppercases the first character.", "ucfirst('ab')"),
        "lcfirst" => unary_string("Lowercases the first character.", "lcfirst('AB')"),
        "strrev" => unary_string("Reverses a string.", "strrev('ab')"),
        "strlen" => pure(
            FunctionSignature::new()
                .describe("The length of a string, in bytes.")
                .param(string())
                .returns(Type::Integer),
            "strlen('abc')",
        ),
        "trim" => trim("Strips characters from both ends of a string."),
        "ltrim" => trim("Strips characters from the start of a string."),
        "rtrim" => trim("Strips characters from the end of a string."),
        "ucwords" => pure(
            FunctionSignature::new()
                .describe("Uppercases the first character of each word.")
                .param(string())
                .param(opt("separators", Type::String, "\" \\t\\r\\n\\f\\v\""))
                .returns(Type::String),
            "ucwords('hello world')",
        ),
        "explode" => pure(
            FunctionSignature::new()
                .describe("Splits a string by a separator.")
                .param(req("separator", Type::String))
                .param(string())
                .param(opt("limit", Type::Integer, "PHP_INT_MAX"))
                .returns(Type::array(Type::String)),
            "explode(',', 'a,b')",
        ),
        "str_replace" => pure(
            FunctionSignature::new()
                .describe("Replaces every occurrence of a search string.")
                .param(req("search", strings()))
                .param(req("replace", strings()))
                .param(req("subject", strings()))
                .param(opt("count", Type::Integer, "null"))
                .returns(strings()),
            "str_replace('a', 'b', 'banana')",
        ),
        "substr" => pure(
            FunctionSignature::new()
                .describe("Part of a string.")
                .param(string())
                .param(req("offset", Type::Integer))
                .param(opt("length", nullable(Type::Integer), "null"))
                .returns(Type::String),
            "substr('hello', 1, 3)",
        ),
        // arrays
        "count" => count(Type::Integer),
        "implode" => pure(
            FunctionSignature::new()
                .describe("Joins the elements of an array with a separator.")
                .param(req("separator", Type::union([Type::String, any_list()])))
                .param(opt("array", nullable(any_list()), "null"))
                .returns(Type::String),
            "implode(', ', ['a', 'b'])",
        ),
        "array_keys" => pure(
            FunctionSignature::new()
                .describe("The keys of an array.")
                .param(array())
                .param(opt("filter_value", Type::Any, "null"))
                .param(opt("strict", Type::Boolean, "false"))
                .returns(Type::array(Type::union([Type::Integer, Type::String]))),
            "array_keys({a: 1})",
        ),
        "array_values" => pure(
            FunctionSignature::new()
                .describe("The values of an array, reindexed.")
                .param(array())
                .returns(any_list()),
            "array_values({a: 1})",
        ),
        "array_merge" => pure(
            FunctionSignature::new()
                .describe("Merges arrays.")
                .param(req("arrays", any_list()).variadic())
                .returns(any_list()),
            "array_merge([1], [2])",
        ),
        "array_reverse" => pure(
            FunctionSignature::new()
                .describe("The elements in reverse order.")
                .param(array())
                .param(opt("preserve_keys", Type::Boolean, "false"))
                .returns(any_list()),
            "array_reverse([1, 2])",
        ),
        "array_unique" => pure(
            FunctionSignature::new()
                .describe("The array without duplicate values.")
                .param(array())
                .param(opt("flags", Type::Integer, "2"))
                .returns(any_list()),
            "array_unique([1, 1])",
        ),
        "array_sum" => pure(
            FunctionSignature::new()
                .describe("The sum of the values.")
                .param(array())
                .returns(Type::Number),
            "array_sum([1, 2])",
        ),
        "in_array" => pure(
            FunctionSignature::new()
                .describe("Whether a value is in an array.")
                .param(req("needle", Type::Any))
                .param(req("haystack", any_list()))
                .param(opt("strict", Type::Boolean, "false"))
                .returns(Type::Boolean),
            "in_array(1, [1, 2])",
        ),
        "array_intersect" => pure(
            FunctionSignature::new()
                .describe("The values present in every array.")
                .param(array())
                .param(req("arrays", any_list()).variadic())
                .returns(any_list()),
            "array_intersect([1, 2], [2])",
        ),
        "array_slice" => pure(
            FunctionSignature::new()
                .describe("A slice of an array.")
                .param(array())
                .param(req("offset", Type::Integer))
                .param(opt("length", nullable(Type::Integer), "null"))
                .param(opt("preserve_keys", Type::Boolean, "false"))
                .returns(any_list()),
            "array_slice([1, 2, 3], 1)",
        ),
        // dates
        "checkdate" => pure(
            FunctionSignature::new()
                .describe("Whether a Gregorian date is valid.")
                .param(req("month", Type::Integer))
                .param(req("day", Type::Integer))
                .param(req("year", Type::Integer))
                .returns(Type::Boolean),
            "checkdate(2, 29, 2024)",
        ),
        "date" => calendar(
            "Formats a timestamp (now by default) in UTC.",
            "date('Y-m-d', 0)",
        ),
        "gmdate" => calendar(
            "Formats a timestamp (now by default) in GMT.",
            "gmdate('Y', 0)",
        ),
        "date_parse" => pure(
            FunctionSignature::new()
                .describe("Parses a date string into its parts.")
                .param(req("datetime", Type::String))
                .returns(Type::array(Type::Any)),
            "date_parse('2024-01-02')",
        ),
        "mktime" => mktime(
            "The timestamp of a date, missing parts being now.",
            "mktime(0, 0, 0, 1, 1, 2024)",
        ),
        "gmmktime" => mktime(
            "The GMT timestamp of a date, missing parts being now.",
            "gmmktime(0, 0, 0, 1, 1, 2024)",
        ),
        "strtotime" => FunctionSignature::new()
            .describe("Parses a date string into a timestamp; false when it cannot.")
            .param(req("datetime", Type::String))
            .param(opt("baseTimestamp", nullable(Type::Integer), "null"))
            .returns(Type::union([Type::Integer, Type::Boolean]))
            .example("strtotime('2024-01-02')"),
        "time" => FunctionSignature::new()
            .describe("The current timestamp, in seconds.")
            .no_params()
            .returns(Type::Integer)
            .example("time()"),
        _ => return None,
    })
}
