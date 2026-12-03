//! Schema-aware validation: every diagnostic code with positive and negative
//! cases in both dialects, spans, suggestions, short-circuit guards, function
//! metadata, a false-positive hunt over the differential corpora, a
//! randomized "never panics" check and the serde round trips.
#![allow(clippy::type_complexity)]

use expression_language::diagnostics::{self, code, has_errors, CODES};
use expression_language::function::{FunctionSignature, Parameter};
use expression_language::providers::{ArrayProvider, DateProvider, MathProvider, StringProvider};
use expression_language::schema::{Additional, EnumValue, Object, Schema, Type};
use expression_language::*;
use proptest::prelude::*;
use proptest::test_runner::Config;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn php() -> ExpressionLanguage {
    let mut el = ExpressionLanguage::new();
    register_providers(&mut el);
    el
}

fn js() -> ExpressionLanguage {
    let mut el = ExpressionLanguage::with_dialect(Dialect::Js);
    register_providers(&mut el);
    el
}

fn register_providers(el: &mut ExpressionLanguage) {
    el.register_provider(&StringProvider).unwrap();
    el.register_provider(&MathProvider).unwrap();
    el.register_provider(&ArrayProvider).unwrap();
    el.register_provider(&DateProvider).unwrap();
}

fn check(el: &ExpressionLanguage, source: &str, schema: &Schema) -> Vec<Diagnostic> {
    el.validate(source, schema)
        .unwrap_or_else(|e| panic!("`{source}` failed to parse: {e}"))
}

fn codes(el: &ExpressionLanguage, source: &str, schema: &Schema) -> Vec<&'static str> {
    check(el, source, schema).iter().map(|d| d.code).collect()
}

/// The only diagnostic of the expression.
fn one(el: &ExpressionLanguage, source: &str, schema: &Schema) -> Diagnostic {
    let mut found = check(el, source, schema);
    assert_eq!(found.len(), 1, "`{source}`: {found:#?}");
    found.remove(0)
}

fn silent(el: &ExpressionLanguage, source: &str, schema: &Schema) {
    let found = check(el, source, schema);
    assert!(found.is_empty(), "`{source}` should be silent: {found:#?}");
}

fn slice<'s>(d: &Diagnostic, source: &'s str) -> &'s str {
    d.span.expect("span").slice(source)
}

fn order_schema() -> Schema {
    Schema::new()
        .number("order.total")
        .string("order.status")
        .boolean("user.active")
        .closed()
}

fn shop() -> Schema {
    Schema::new()
        .number("order.total")
        .enumeration("order.status", ["open", "closed"])
        .array("order.tags", Type::String)
        .field("order.items[].price", Type::Number)
        .field("order.items[].name", Type::String)
        .optional(
            "user",
            Type::Object(
                Object::new()
                    .string("name")
                    .boolean("active")
                    .optional("nickname", Type::String)
                    .object("address", Object::new().string("city")),
            ),
        )
        .integer("count")
        .string("label")
        .boolean("flag")
}

// ---------------------------------------------------------------------------
// the schema and the type model
// ---------------------------------------------------------------------------

#[test]
fn paths_build_nested_objects_and_arrays() {
    let schema = Schema::new()
        .number("order.total")
        .string("order.status")
        .field("items[].price", Type::Number)
        .field("matrix[][]", Type::Integer)
        .array("tags", Type::String);
    assert_eq!(schema.type_of("order.total"), Some(Type::Number));
    assert_eq!(schema.type_of("order.status"), Some(Type::String));
    assert_eq!(schema.type_of("items[].price"), Some(Type::Number));
    assert_eq!(schema.type_of("matrix[][]"), Some(Type::Integer));
    assert_eq!(schema.type_of("matrix[]"), Some(Type::array(Type::Integer)));
    assert_eq!(schema.type_of("tags[]"), Some(Type::String));
    assert_eq!(schema.type_of("order.nope"), None);
    assert_eq!(schema.type_of("nope"), None);
    assert_eq!(schema.type_of(""), None);
    let order = schema.type_of("order").unwrap();
    assert_eq!(order.to_string(), "{total: number, status: string}");
}

#[test]
fn declaring_a_path_twice_merges_objects_and_overwrites_leaves() {
    let schema = Schema::new()
        .number("a.b")
        .string("a.c")
        .object("a", Object::new().boolean("d"))
        .integer("a.b");
    assert_eq!(schema.type_of("a.b"), Some(Type::Integer));
    assert_eq!(schema.type_of("a.c"), Some(Type::String));
    assert_eq!(schema.type_of("a.d"), Some(Type::Boolean));
}

#[test]
fn paths_through_optional_objects_keep_the_optional() {
    let schema = Schema::new()
        .optional("user", Type::Object(Object::new()))
        .string("user.name");
    assert_eq!(
        schema.variable("user").unwrap().to_string(),
        "{name: string} | null"
    );
    // the path goes through the optional
    assert_eq!(schema.type_of("user.name"), Some(Type::String));
}

#[test]
fn empty_and_odd_paths_are_ignored() {
    let schema = Schema::new()
        .string("")
        .string(".")
        .string("a..b")
        .any("[]");
    assert_eq!(
        schema.variables().map(|(n, _)| n).collect::<Vec<_>>(),
        ["a"]
    );
    assert_eq!(schema.type_of("a.b"), Some(Type::String));
}

#[test]
fn type_display_and_helpers() {
    assert_eq!(
        Type::array(Type::union([Type::String, Type::Null])).to_string(),
        "(string | null)[]"
    );
    assert_eq!(Type::optional(Type::Integer).to_string(), "integer | null");
    assert_eq!(Type::enumeration([1, 2]).to_string(), "1 | 2");
    assert_eq!(Type::enumeration([true]).to_string(), "true");
    assert_eq!(Type::Object(Object::new()).to_string(), "{}");
    assert_eq!(
        Type::map(Type::Integer).to_string(),
        "{[key: string]: integer}"
    );
    assert_eq!(Type::Any.to_string(), "any");
    assert_eq!(Type::Unknown.to_string(), "unknown");
    assert_eq!(Type::union([Type::Integer, Type::Unknown]), Type::Unknown);
    assert_eq!(
        Type::union([Type::Integer, Type::Any, Type::Unknown]),
        Type::Any
    );
    assert_eq!(Type::union([Type::Integer]), Type::Integer);
    assert_eq!(
        Type::union([Type::Integer, Type::Union(vec![Type::Integer, Type::Null])]),
        Type::Union(vec![Type::Integer, Type::Null])
    );
    assert!(Type::optional(Type::String).is_nullable());
    assert!(!Type::String.is_nullable());
    assert!(!Type::Any.is_nullable());
    assert!(Type::Any.is_dynamic());
    assert!(Type::union([Type::String, Type::Unknown]).is_dynamic());
    assert_eq!(
        Type::optional(Type::optional(Type::String)),
        Type::optional(Type::String)
    );
    assert_eq!(Type::optional(Type::Any), Type::Any);
    assert_eq!(
        Type::optional(Type::String).without_null(),
        Some(Type::String)
    );
    assert_eq!(Type::Null.without_null(), None);
    assert_eq!(EnumValue::from("a").to_value(), Value::from("a"));
    assert_eq!(EnumValue::from(2).to_value(), Value::Int(2));
    assert_eq!(EnumValue::from(false).to_value(), Value::Bool(false));
}

#[test]
fn object_policies() {
    let o = Object::new().string("a").closed();
    assert_eq!(o.additional_policy(), Some(&Additional::Deny));
    assert_eq!(o.property("a"), Some(&Type::String));
    assert_eq!(o.property("b"), None);
    assert_eq!(Object::new().additional_policy(), None);
    assert_eq!(Object::new().string("a").properties().count(), 1);
}

// ---------------------------------------------------------------------------
// EL001: unknown variable
// ---------------------------------------------------------------------------

#[test]
fn el001_unknown_variable_in_a_closed_schema() {
    let source = "order.total > limit";
    let d = one(&php(), source, &order_schema());
    assert_eq!((d.code, d.severity), ("EL001", Severity::Error));
    assert_eq!(slice(&d, source), "limit");
    assert_eq!(d.suggestion, None);
    assert!(d.message.contains("limit"));
}

#[test]
fn el001_suggests_the_closest_declared_variable() {
    let source = "ordr.total > 1";
    let d = one(&php(), source, &order_schema());
    assert_eq!(d.code, "EL001");
    assert_eq!(slice(&d, source), "ordr");
    assert_eq!(d.suggestion.as_deref(), Some("order"));
    // case only
    let d = one(&php(), "Order.total", &order_schema());
    assert_eq!(d.suggestion.as_deref(), Some("order"));
    // nothing close
    let d = one(&php(), "zzzzzz", &order_schema());
    assert_eq!(d.suggestion, None);
}

#[test]
fn el001_not_reported_in_an_open_schema() {
    let schema = Schema::new().number("order.total");
    silent(&php(), "order.total > limit and other", &schema);
    silent(&js(), "order.total > limit and other", &schema);
}

#[test]
fn el001_is_only_a_warning_when_guarded_by_null_coalescing() {
    let source = "limit ?? 10";
    let d = one(&php(), source, &order_schema());
    assert_eq!((d.code, d.severity), ("EL001", Severity::Warning));
    assert_eq!(slice(&d, source), "limit");
    // a declared one is fine
    silent(&php(), "order.total ?? 10", &order_schema());
}

#[test]
fn el001_every_use_is_reported_with_its_own_span() {
    let source = "x + y + x";
    let found = check(&php(), source, &Schema::new().closed());
    let spans: Vec<&str> = found.iter().map(|d| slice(d, source)).collect();
    assert_eq!(spans, ["x", "y", "x"]);
    assert_eq!(found[0].span.unwrap().start, 0);
    assert_eq!(found[2].span.unwrap().start, 8);
}

#[test]
fn el001_both_dialects() {
    for el in [php(), js()] {
        assert_eq!(codes(&el, "nope", &Schema::new().closed()), ["EL001"]);
        silent(&el, "yes", &Schema::new().any("yes").closed());
    }
}

// ---------------------------------------------------------------------------
// EL002: unknown property
// ---------------------------------------------------------------------------

#[test]
fn el002_unknown_property_with_a_suggestion() {
    let source = "order.totl > 100";
    for el in [php(), js()] {
        let d = one(&el, source, &order_schema());
        assert_eq!((d.code, d.severity), ("EL002", Severity::Error));
        assert_eq!(slice(&d, source), "totl");
        assert_eq!(d.suggestion.as_deref(), Some("total"));
        assert!(d.message.contains("order"));
    }
}

#[test]
fn el002_the_valid_property_is_silent() {
    for el in [php(), js()] {
        silent(
            &el,
            "order.total > 100 and order.status == 'open'",
            &order_schema(),
        );
    }
}

#[test]
fn el002_open_schema_accepts_extra_properties() {
    let schema = Schema::new().number("order.total");
    for el in [php(), js()] {
        silent(&el, "order.anything", &schema);
    }
}

#[test]
fn el002_an_object_can_be_closed_in_an_open_schema() {
    let schema = Schema::new().object("order", Object::new().number("total").closed());
    let source = "order.totl";
    let d = one(&php(), source, &schema);
    assert_eq!(d.code, "EL002");
    assert_eq!(slice(&d, source), "totl");
    silent(&php(), "other.thing", &schema);
}

#[test]
fn el002_an_object_can_stay_open_in_a_closed_schema() {
    let schema = Schema::new()
        .object(
            "order",
            Object::new().number("total").additional(Additional::Allow),
        )
        .closed();
    silent(&php(), "order.whatever", &schema);
    assert_eq!(codes(&php(), "nope", &schema), ["EL001"]);
}

#[test]
fn el002_typed_additional_properties_form_a_map() {
    let schema = Schema::new().map("prices", Type::Number).closed();
    silent(&php(), "prices.apple + prices['pear']", &schema);
    // the type of an entry is the type of the map
    let d = one(&php(), "count(prices.apple)", &schema);
    assert_eq!(d.code, "EL005");
    assert_eq!(d.actual, Some(Type::Number));
}

#[test]
fn el002_index_access_with_a_constant_key_is_a_property() {
    let source = "order['totl']";
    let d = one(&php(), source, &order_schema());
    assert_eq!(d.code, "EL002");
    assert_eq!(slice(&d, source), "'totl'");
    silent(&php(), "order['total']", &order_schema());
    // a dynamic key cannot be checked
    silent(&php(), "order[order.status]", &order_schema());
}

#[test]
fn el002_nested_objects_and_array_elements() {
    let schema = shop().closed();
    let source = "user.address.cty";
    let found = check(&php(), source, &schema);
    // `user` is optional too
    assert_eq!(codes(&php(), source, &schema), ["EL009", "EL002"]);
    let d = found.iter().find(|d| d.code == "EL002").unwrap();
    assert_eq!(d.code, "EL002");
    assert_eq!(slice(d, source), "cty");
    assert_eq!(d.suggestion.as_deref(), Some("city"));
    assert!(d.message.contains("user.address"));
    silent(&php(), "user && user.address.city", &schema);
    // through an array element
    let source = "order.items[0].pricee";
    let found = check(&php(), source, &schema);
    let d = found.iter().find(|d| d.code == "EL002").unwrap();
    assert_eq!(slice(d, source), "pricee");
    assert_eq!(d.suggestion.as_deref(), Some("price"));
    silent(&php(), "order.items[0].price", &schema);
    silent(&php(), "order.items[count].price", &schema);
}

// ---------------------------------------------------------------------------
// EL003: unknown function
// ---------------------------------------------------------------------------

#[test]
fn el003_unknown_function_even_in_an_open_schema() {
    let source = "nope(1) + 2";
    for el in [php(), js()] {
        let d = one(&el, source, &Schema::new());
        assert_eq!((d.code, d.severity), ("EL003", Severity::Error));
        assert_eq!(slice(&d, source), "nope");
    }
}

#[test]
fn el003_suggests_a_registered_function() {
    let source = "strtoupr(label)";
    let d = one(&php(), source, &shop());
    assert_eq!(d.code, "EL003");
    assert_eq!(d.suggestion.as_deref(), Some("strtoupper"));
    assert_eq!(slice(&d, source), "strtoupr");
}

#[test]
fn el003_arguments_are_still_checked() {
    let found = check(&php(), "nope(missing)", &Schema::new().closed());
    let mut got: Vec<&str> = found.iter().map(|d| d.code).collect();
    got.sort_unstable();
    assert_eq!(got, ["EL001", "EL003"]);
}

#[test]
fn el003_a_function_declared_in_the_schema_exists() {
    let schema = Schema::new().function(
        "discount",
        FunctionSignature::new()
            .param(Parameter::new("price", Type::Number))
            .returns(Type::Number),
    );
    silent(&php(), "discount(10) + 1", &schema);
    assert_eq!(codes(&php(), "discount()", &schema), ["EL004"]);
    // declared functions are suggested too
    let d = one(&php(), "discont(1)", &schema);
    assert_eq!(d.suggestion.as_deref(), Some("discount"));
}

#[test]
fn el003_registered_functions_exist() {
    for el in [php(), js()] {
        silent(&el, "min(1, 2) + max(3, 4) + count([1])", &Schema::new());
    }
    silent(&js(), "now() > 0", &Schema::new());
    // `now` and `isset` exist in JavaScript only
    assert_eq!(codes(&php(), "now()", &Schema::new()), ["EL003"]);
    assert_eq!(codes(&php(), "isset(a)", &Schema::new()), ["EL003"]);
}

// ---------------------------------------------------------------------------
// EL004: argument count
// ---------------------------------------------------------------------------

#[test]
fn el004_too_few_arguments() {
    let source = "strlen()";
    let d = one(&php(), source, &Schema::new());
    assert_eq!((d.code, d.severity), ("EL004", Severity::Error));
    assert_eq!(slice(&d, source), "strlen()");
    assert!(d.message.contains("exactly 1 argument"), "{}", d.message);
}

#[test]
fn el004_too_many_arguments_point_at_the_first_extra_one() {
    let source = "strlen(label, 2, 3)";
    let d = one(&php(), source, &shop());
    assert_eq!(d.code, "EL004");
    assert_eq!(slice(&d, source), "2");
    assert!(d.message.contains("exactly 1 argument"));
    assert!(d.message.contains("3 given"));
}

#[test]
fn el004_optional_parameters() {
    let el = php();
    let schema = shop();
    // round(num, precision = 0, mode = 1)
    silent(&el, "round(order.total)", &schema);
    silent(&el, "round(order.total, 2)", &schema);
    silent(&el, "round(order.total, 2, 1)", &schema);
    assert_eq!(codes(&el, "round()", &schema), ["EL004"]);
    let source = "round(order.total, 2, 1, 4)";
    let d = one(&el, source, &schema);
    assert_eq!(d.code, "EL004");
    assert!(d.message.contains("at most 3 arguments"), "{}", d.message);
    assert_eq!(slice(&d, source), "4");
}

#[test]
fn el004_variadic_parameters() {
    let el = php();
    let schema = Schema::new();
    // min(value, ...values)
    assert_eq!(codes(&el, "min()", &schema), ["EL004"]);
    silent(&el, "min(1)", &schema);
    silent(&el, "min(1, 2, 3, 4, 5, 6)", &schema);
    // array_merge(...arrays): zero is fine
    silent(&el, "array_merge()", &schema);
    silent(&el, "array_merge([1], [2], [3])", &schema);
    // array_intersect(array, ...arrays)
    assert_eq!(codes(&el, "array_intersect()", &schema), ["EL004"]);
    silent(&el, "array_intersect([1], [1], [1])", &schema);
    let d = one(&el, "array_intersect()", &schema);
    assert!(d.message.contains("at least 1 argument"), "{}", d.message);
}

#[test]
fn el004_no_parameters() {
    let d = one(&php(), "time(1)", &Schema::new());
    assert_eq!(d.code, "EL004");
    assert!(d.message.contains("exactly 0 arguments"));
    silent(&php(), "time()", &Schema::new());
    silent(&js(), "now()", &Schema::new());
    assert_eq!(codes(&js(), "now(1)", &Schema::new()), ["EL004"]);
}

#[test]
fn el004_both_dialects() {
    for el in [php(), js()] {
        assert_eq!(codes(&el, "count()", &Schema::new()), ["EL004"]);
        assert_eq!(codes(&el, "count([1], 0, 0)", &Schema::new()), ["EL004"]);
        silent(&el, "count([1], 1)", &Schema::new());
    }
}

#[test]
fn el004_a_function_without_declared_parameters_is_not_checked() {
    let mut el = php();
    el.add_function(ExpressionFunction::simple("anything", |_| Ok(Value::Null)))
        .unwrap();
    silent(&el, "anything() + anything(1, 2, 3)", &Schema::new());
    // metadata that does not declare the parameters changes nothing
    let mut el = php();
    el.add_function(ExpressionFunction::simple("anything", |_| Ok(Value::Null)).describe("x"))
        .unwrap();
    silent(&el, "anything(1, 2, 3)", &Schema::new());
}

// ---------------------------------------------------------------------------
// EL005: argument type
// ---------------------------------------------------------------------------

#[test]
fn el005_an_array_is_not_a_string() {
    let source = "strlen(order.tags)";
    let d = one(&php(), source, &shop());
    assert_eq!((d.code, d.severity), ("EL005", Severity::Error));
    assert_eq!(slice(&d, source), "order.tags");
    assert_eq!(d.expected, Some(Type::String));
    assert_eq!(d.actual, Some(Type::array(Type::String)));
}

#[test]
fn el005_a_non_numeric_string_literal_is_not_a_number() {
    let source = "substr(label, 'x')";
    let d = one(&php(), source, &shop());
    assert_eq!((d.code, d.severity), ("EL005", Severity::Error));
    assert_eq!(slice(&d, source), "'x'");
    assert_eq!(d.expected, Some(Type::Integer));
    silent(&php(), "substr(label, '1')", &shop());
    silent(&php(), "substr(label, 1)", &shop());
    silent(&php(), "substr(label, flag)", &shop());
}

#[test]
fn el005_a_string_of_unknown_content_is_only_a_warning() {
    let d = one(&php(), "substr(label, label)", &shop());
    assert_eq!((d.code, d.severity), ("EL005", Severity::Warning));
    let d = one(&php(), "sqrt(label)", &shop());
    assert_eq!((d.code, d.severity), ("EL005", Severity::Warning));
}

#[test]
fn el005_null_for_a_parameter_that_is_not_nullable() {
    let d = one(&php(), "strlen(null)", &Schema::new());
    assert_eq!((d.code, d.severity), ("EL005", Severity::Warning));
    // an optional string may be null
    let schema = Schema::new().optional("nick", Type::String);
    let d = one(&php(), "strlen(nick)", &schema);
    assert_eq!((d.code, d.severity), ("EL005", Severity::Warning));
    // a nullable parameter accepts null
    silent(&php(), "substr(label, 1, null)", &shop());
}

#[test]
fn el005_a_union_where_one_alternative_fails_is_a_warning() {
    let schema = Schema::new().union("x", [Type::String, Type::array(Type::String)]);
    let d = one(&php(), "strlen(x)", &schema);
    assert_eq!((d.code, d.severity), ("EL005", Severity::Warning));
    assert_eq!(
        d.actual,
        Some(Type::union([Type::String, Type::array(Type::String)]))
    );
}

#[test]
fn el005_coercible_scalars_are_fine() {
    let schema = shop();
    silent(&php(), "strlen(count)", &schema);
    silent(&php(), "strlen(flag)", &schema);
    silent(&php(), "strtoupper(order.total)", &schema);
    silent(&php(), "round(count)", &schema);
    silent(&php(), "round(flag)", &schema);
    silent(&php(), "abs(order.total)", &schema);
}

#[test]
fn el005_arrays_and_their_elements() {
    let schema = shop();
    silent(&php(), "count(order.tags)", &schema);
    silent(&php(), "implode(', ', order.tags)", &schema);
    silent(&php(), "in_array('x', order.tags)", &schema);
    let d = one(&php(), "count(order.total)", &schema);
    assert_eq!((d.code, d.severity), ("EL005", Severity::Error));
    assert_eq!(d.actual, Some(Type::Number));
    // elements that do not fit are a warning only
    let schema = Schema::new()
        .array("nested", Type::array(Type::Integer))
        .function(
            "join",
            FunctionSignature::new().param(Parameter::new("xs", Type::array(Type::String))),
        );
    silent(&php(), "join(['a'])", &schema);
    silent(&php(), "join([1, 2])", &schema);
    let d = one(&php(), "join(nested)", &schema);
    assert_eq!((d.code, d.severity), ("EL005", Severity::Warning));
    // an object shape may be an array
    silent(
        &php(),
        "count(user)",
        &Schema::new().object("user", Object::new()),
    );
}

#[test]
fn el005_declared_enum_parameters() {
    let schema = Schema::new()
        .function(
            "paint",
            FunctionSignature::new()
                .param(Parameter::new("color", Type::enumeration(["red", "green"])))
                .returns(Type::Boolean),
        )
        .string("name")
        .enumeration("color", ["red", "blue"])
        .enumeration("ok", ["red"]);
    let el = php();
    silent(&el, "paint('red')", &schema);
    silent(&el, "paint(ok)", &schema);
    let d = one(&el, "paint('blue')", &schema);
    assert_eq!((d.code, d.severity), ("EL005", Severity::Error));
    let d = one(&el, "paint(color)", &schema);
    assert_eq!((d.code, d.severity), ("EL005", Severity::Warning));
    let d = one(&el, "paint(name)", &schema);
    assert_eq!((d.code, d.severity), ("EL005", Severity::Warning));
    let d = one(&el, "paint([1])", &schema);
    assert_eq!((d.code, d.severity), ("EL005", Severity::Error));
}

#[test]
fn el005_custom_signatures_in_both_dialects() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let mut el = ExpressionLanguage::with_dialect(dialect);
        el.add_function(
            ExpressionFunction::simple("double", |a| Ok(a[0].clone()))
                .param(Parameter::new("n", Type::Number))
                .returns(Type::Number),
        )
        .unwrap();
        let schema = Schema::new()
            .string("s")
            .number("n")
            .array("xs", Type::Integer);
        silent(&el, "double(n)", &schema);
        silent(&el, "double(1.5)", &schema);
        assert_eq!(codes(&el, "double(xs)", &schema), ["EL005"]);
        assert_eq!(codes(&el, "double('abc')", &schema), ["EL005"]);
        assert_eq!(codes(&el, "double(s)", &schema), ["EL005"]);
        // the result is a number: a string function rejects nothing, an array one does
        assert_eq!(codes(&el, "count(double(n))", &schema), ["EL005"]);
        assert_eq!(codes(&el, "double()", &schema), ["EL004"]);
    }
}

#[test]
fn el005_variadic_arguments_are_checked_one_by_one() {
    let mut el = php();
    el.add_function(
        ExpressionFunction::simple("sum", |_| Ok(Value::Int(0)))
            .param(Parameter::new("first", Type::Number))
            .param(Parameter::new("rest", Type::Number).variadic()),
    )
    .unwrap();
    let schema = Schema::new();
    silent(&el, "sum(1, 2, 3)", &schema);
    let source = "sum(1, 2, [3], 4, [5])";
    let found = check(&el, source, &schema);
    assert_eq!(
        found.iter().map(|d| d.code).collect::<Vec<_>>(),
        ["EL005", "EL005"]
    );
    assert_eq!(slice(&found[0], source), "[3]");
    assert_eq!(slice(&found[1], source), "[5]");
}

#[test]
fn el005_any_and_unknown_are_always_accepted() {
    let schema = Schema::new().any("x");
    silent(&php(), "strlen(x) + strlen(undeclared)", &schema);
    silent(&php(), "count(x)", &schema);
}

// ---------------------------------------------------------------------------
// EL006: operators
// ---------------------------------------------------------------------------

#[test]
fn el006_php_array_arithmetic_is_an_error() {
    let schema = shop();
    let source = "order.tags + 1";
    let d = one(&php(), source, &schema);
    assert_eq!((d.code, d.severity), ("EL006", Severity::Error));
    assert_eq!(slice(&d, source), "order.tags");
    assert_eq!(d.actual, Some(Type::array(Type::String)));
    for op in ["-", "*", "/", "%", "**"] {
        assert_eq!(
            check(&php(), &format!("1 {op} order.tags"), &schema)
                .iter()
                .map(|d| (d.code, d.severity))
                .collect::<Vec<_>>(),
            [("EL006", Severity::Error)],
            "{op}"
        );
    }
    assert_eq!(
        check(&php(), "-order.tags", &schema)[0].severity,
        Severity::Error
    );
    assert_eq!(
        check(&php(), "+order.tags", &schema)[0].severity,
        Severity::Error
    );
}

#[test]
fn el006_php_adds_arrays_to_arrays() {
    let schema = shop();
    silent(&php(), "order.tags + order.tags", &schema);
    silent(&php(), "[1] + [2]", &schema);
    // an array and a number: the array is the culprit
    let source = "[1] + 1";
    let d = one(&php(), source, &schema);
    assert_eq!((d.code, d.severity), ("EL006", Severity::Error));
    assert_eq!(slice(&d, source), "[1]");
}

#[test]
fn el006_js_never_throws_on_plus() {
    let schema = shop();
    for source in ["order.tags + 1", "[1] + 1", "order.tags + order.tags"] {
        let found = check(&js(), source, &schema);
        assert!(!has_errors(&found), "{source}: {found:#?}");
    }
    // converted to a string: suspicious
    assert_eq!(
        check(&js(), "order.tags + 1", &schema)[0].severity,
        Severity::Warning
    );
    // and the other operators give NaN
    let found = check(&js(), "order.tags * 2", &schema);
    assert_eq!(
        (found[0].code, found[0].severity),
        ("EL006", Severity::Warning)
    );
}

#[test]
fn el006_non_numeric_string_literals() {
    let source = "'abc' * 2";
    let d = one(&php(), source, &Schema::new());
    assert_eq!((d.code, d.severity), ("EL006", Severity::Error));
    assert_eq!(slice(&d, source), "'abc'");
    // JavaScript gives NaN
    let d = one(&js(), source, &Schema::new());
    assert_eq!((d.code, d.severity), ("EL006", Severity::Warning));
    // a status of an enumeration that is not numeric
    let d = one(&php(), "order.status - 1", &shop());
    assert_eq!((d.code, d.severity), ("EL006", Severity::Error));
    assert!(d.message.contains("non-numeric"));
}

#[test]
fn el006_numeric_strings_are_suspicious_not_wrong() {
    let source = "'5' + 3";
    let d = one(&php(), source, &Schema::new());
    assert_eq!((d.code, d.severity), ("EL006", Severity::Warning));
    assert_eq!(slice(&d, source), "'5'");
    assert!(d.message.contains("8 in PHP"), "{}", d.message);
    // JS: `'5' + 3` is "53"
    let d = one(&js(), source, &Schema::new());
    assert_eq!((d.code, d.severity), ("EL006", Severity::Warning));
    assert!(d.message.contains("\"53\""));
    // both numeric strings multiply fine in both, with a note
    for el in [php(), js()] {
        let found = check(&el, "'5' * '2'", &Schema::new());
        assert!(!has_errors(&found));
    }
}

#[test]
fn el006_a_string_of_unknown_content() {
    let schema = shop();
    let d = one(&php(), "label * 2", &schema);
    assert_eq!((d.code, d.severity), ("EL006", Severity::Warning));
    assert_eq!(d.actual, Some(Type::String));
    // JS: string * number: NaN is possible, a hint
    let d = one(&js(), "label * 2", &schema);
    assert_eq!((d.code, d.severity), ("EL006", Severity::Hint));
    // JS: string + string is plain concatenation
    silent(&js(), "label + label", &schema);
    // JS: string + number concatenates
    let d = one(&js(), "label + count", &schema);
    assert_eq!((d.code, d.severity), ("EL006", Severity::Warning));
    assert!(d.message.contains("concatenates"));
}

#[test]
fn el006_null_and_booleans_are_hints() {
    let schema = shop();
    for el in [php(), js()] {
        let d = one(&el, "flag + 1", &schema);
        assert_eq!((d.code, d.severity), ("EL006", Severity::Hint));
    }
    let schema = Schema::new().optional("n", Type::Number);
    for el in [php(), js()] {
        let d = one(&el, "n + 1", &schema);
        assert_eq!((d.code, d.severity), ("EL006", Severity::Hint));
        assert!(d.message.contains("null"));
    }
    // null for sure
    let d = one(&php(), "null + 1", &Schema::new());
    assert_eq!((d.code, d.severity), ("EL006", Severity::Warning));
}

#[test]
fn el006_numbers_are_fine() {
    let schema = shop();
    for el in [php(), js()] {
        silent(&el, "order.total * 2 + count - 1 / 3 % 2 ** 2", &schema);
        silent(&el, "-order.total + +count", &schema);
        silent(&el, "1 + 2.5 - (3 * 4)", &schema);
    }
}

#[test]
fn el006_division_by_zero() {
    for el in [php(), js()] {
        for source in ["count / 0", "count % 0", "1 / 0", "count / 0.0"] {
            let d = one(&el, source, &shop());
            assert_eq!((d.code, d.severity), ("EL006", Severity::Error), "{source}");
            assert!(d.message.contains("by zero"));
            assert!(slice(&d, source).starts_with('0'));
        }
        silent(&el, "count / 2", &shop());
        silent(&el, "count / count", &shop());
        silent(&el, "0 / count", &shop());
    }
}

#[test]
fn el006_membership_needs_an_array() {
    let schema = shop();
    let source = "'a' in label";
    let d = one(&php(), source, &schema);
    assert_eq!((d.code, d.severity), ("EL006", Severity::Error));
    assert_eq!(slice(&d, source), "label");
    assert_eq!(codes(&js(), "'a' in label", &schema), ["EL006"]);
    let d = one(&php(), "'a' not in count", &schema);
    assert_eq!(d.code, "EL006");
    // possibly null: only a warning
    let schema = Schema::new().optional("xs", Type::array(Type::String));
    for el in [php(), js()] {
        let d = one(&el, "'a' in xs", &schema);
        assert_eq!((d.code, d.severity), ("EL006", Severity::Warning));
    }
    silent(&php(), "'a' in order.tags", &shop());
    silent(&js(), "'a' in order.tags", &shop());
    silent(&php(), "count in 1..10", &shop());
    // an object is an error in PHP and fine in JavaScript
    let schema = Schema::new().object("o", Object::new());
    assert_eq!(codes(&php(), "1 in o", &schema), ["EL006"]);
    silent(&js(), "1 in o", &schema);
}

#[test]
fn el006_string_operators_need_strings() {
    let schema = shop();
    for el in [php(), js()] {
        silent(
            &el,
            "label contains 'a' and label starts with 'b' and label ends with 'c'",
            &schema,
        );
        for op in ["contains", "starts with", "ends with"] {
            let source = format!("order.tags {op} 'a'");
            let d = one(&el, &source, &schema);
            assert_eq!((d.code, d.severity), ("EL006", Severity::Error), "{source}");
        }
        silent(&el, "count contains 1", &schema);
    }
}

#[test]
fn el006_matches_in_php() {
    let schema = shop();
    silent(&php(), "label matches '/a/'", &schema);
    assert_eq!(
        codes(&php(), "order.tags matches '/a/'", &schema),
        ["EL006"]
    );
    assert_eq!(
        codes(&php(), "label matches order.tags", &schema),
        ["EL006"]
    );
    assert_eq!(codes(&php(), "label matches null", &schema), ["EL006"]);
    // a null subject is an empty string
    silent(
        &php(),
        "user.nickname matches '/a/'",
        &Schema::new().string("user.nickname"),
    );
    // JavaScript converts everything
    silent(&js(), "order.tags matches '/a/'", &schema);
}

#[test]
fn el006_bitwise_operators() {
    let schema = shop();
    let d = one(&php(), "order.tags | 1", &schema);
    assert_eq!((d.code, d.severity), ("EL006", Severity::Error));
    assert_eq!(codes(&php(), "~order.tags", &schema), ["EL006"]);
    assert_eq!(codes(&php(), "~null", &schema), ["EL006"]);
    silent(&php(), "count & 1 | 2 ^ 3 << 1 >> 1", &schema);
    silent(&php(), "~count", &schema);
    silent(&js(), "order.tags | 1", &schema);
    silent(&js(), "~null", &schema);
}

#[test]
fn el006_concatenation_of_arrays_in_php() {
    let d = one(&php(), "'a' ~ order.tags", &shop());
    assert_eq!((d.code, d.severity), ("EL006", Severity::Warning));
    silent(&php(), "'a' ~ count ~ flag ~ label", &shop());
    silent(&js(), "'a' ~ order.tags", &shop());
}

// ---------------------------------------------------------------------------
// EL007: deprecated functions
// ---------------------------------------------------------------------------

#[test]
fn el007_the_deprecated_builtins() {
    for el in [php(), js()] {
        for source in ["constant('PHP_INT_MAX')", "enum('Foo::Bar')"] {
            let d = one(&el, source, &Schema::new());
            assert_eq!((d.code, d.severity), ("EL007", Severity::Warning));
            assert!(d.message.contains("deprecated"), "{}", d.message);
            assert_eq!(slice(&d, source), source.split('(').next().unwrap());
        }
    }
}

#[test]
fn el007_custom_deprecation() {
    let mut el = php();
    el.add_function(
        ExpressionFunction::simple("old", |_| Ok(Value::Int(1))).deprecate("Use new() instead."),
    )
    .unwrap();
    let source = "old() + 1";
    let d = one(&el, source, &Schema::new());
    assert_eq!(d.code, "EL007");
    assert!(d.message.contains("Use new() instead."));
    assert_eq!(slice(&d, source), "old");
    // a deprecated function still has its arguments checked
    el.add_function(
        ExpressionFunction::simple("older", |_| Ok(Value::Int(1)))
            .deprecate("gone")
            .no_params(),
    )
    .unwrap();
    assert_eq!(codes(&el, "older(1)", &Schema::new()), ["EL007", "EL004"]);
    silent(&php(), "min(1, 2)", &Schema::new());
}

// ---------------------------------------------------------------------------
// EL008: comparisons that are decided by the types
// ---------------------------------------------------------------------------

#[test]
fn el008_a_literal_outside_an_enumeration() {
    let source = "order.status == 'bogus'";
    for el in [php(), js()] {
        let d = one(&el, source, &shop());
        assert_eq!((d.code, d.severity), ("EL008", Severity::Warning));
        assert_eq!(slice(&d, source), source);
        assert!(d.message.contains("always false"));
        assert_eq!(d.expected, Some(Type::enumeration(["open", "closed"])));
        assert_eq!(d.actual, Some(Type::enumeration(["bogus"])));
    }
    let d = one(&php(), "order.status != 'bogus'", &shop());
    assert!(d.message.contains("always true"));
    // a value it can be
    for el in [php(), js()] {
        silent(&el, "order.status == 'open'", &shop());
        silent(&el, "'closed' != order.status", &shop());
    }
}

#[test]
fn el008_strict_comparisons_of_different_kinds() {
    let schema = shop();
    for el in [php(), js()] {
        let d = one(&el, "label === 1", &schema);
        assert_eq!((d.code, d.severity), ("EL008", Severity::Warning));
        let d = one(&el, "count !== 'a'", &schema);
        assert!(d.message.contains("always true"));
        // numbers of any flavour are comparable
        silent(&el, "count === order.total", &schema);
        silent(&el, "count === 1.5", &schema);
        // a non-optional value is never null
        let d = one(&el, "count === null", &schema);
        assert_eq!(d.code, "EL008");
        silent(&el, "user === null", &schema);
        silent(
            &el,
            "user.nickname === null",
            &Schema::new().optional("user.nickname", Type::String),
        );
    }
}

#[test]
fn el008_loose_comparisons_are_conservative() {
    let schema = shop();
    // PHP: 0 == null, '1' == 1, true == 'a': nothing to say
    for el in [php(), js()] {
        silent(&el, "count == null", &schema);
        silent(&el, "label == 1", &schema);
        silent(&el, "flag == 'a'", &schema);
        silent(&el, "count == '1'", &schema);
    }
    // PHP: an array is never loosely equal to a number or a string
    assert_eq!(codes(&php(), "order.tags == 1", &schema), ["EL008"]);
    assert_eq!(codes(&php(), "order.tags == label", &schema), ["EL008"]);
    // JavaScript converts arrays
    silent(&js(), "order.tags == 1", &schema);
    // enumerations are compared with the real equality of the dialect: '1' == 1 in PHP
    let schema = Schema::new().enumeration("n", ["1", "2"]);
    silent(&php(), "n == 1", &schema);
    silent(&js(), "n == 1", &schema);
    assert_eq!(codes(&php(), "n == 3", &schema), ["EL008"]);
    // ...but not strictly
    assert_eq!(codes(&php(), "n === 1", &schema), ["EL008"]);
}

#[test]
fn el008_in_an_array_that_cannot_contain_the_value() {
    let schema = shop();
    for el in [php(), js()] {
        let d = one(&el, "order.status in ['bogus', 'other']", &schema);
        assert_eq!((d.code, d.severity), ("EL008", Severity::Warning));
        assert!(d.message.contains("always false"));
        let d = one(&el, "order.status not in ['bogus']", &schema);
        assert!(d.message.contains("always true"));
        silent(&el, "order.status in ['open', 'other']", &schema);
        silent(&el, "label in ['bogus']", &schema);
        // an array of numbers cannot contain a string
        assert_eq!(codes(&el, "label in [1, 2]", &schema), ["EL008"]);
        silent(&el, "count in [1, 2]", &schema);
        silent(
            &el,
            "count in order.tags",
            &Schema::new().array("order.tags", Type::Any),
        );
    }
}

#[test]
fn el008_unknown_types_say_nothing() {
    let schema = Schema::new().any("x");
    silent(
        &php(),
        "x === 1 and x == 'a' and y === null and x in [1, 'a']",
        &schema,
    );
}

// ---------------------------------------------------------------------------
// EL009: possibly null access
// ---------------------------------------------------------------------------

#[test]
fn el009_reading_a_property_of_an_optional_object() {
    let source = "user.active";
    for el in [php(), js()] {
        let d = one(&el, source, &shop());
        assert_eq!((d.code, d.severity), ("EL009", Severity::Warning));
        // the span is the value that may be null
        assert_eq!(slice(&d, source), "user");
        assert_eq!(d.actual, shop().variable("user").cloned());
    }
}

#[test]
fn el009_nested_optional_values() {
    let source = "user.address.city";
    let d = one(&php(), source, &shop());
    assert_eq!(d.code, "EL009");
    assert_eq!(slice(&d, source), "user");
    let schema = Schema::new().object(
        "a",
        Object::new().optional("b", Type::Object(Object::new().string("c"))),
    );
    let source = "a.b.c";
    let d = one(&php(), source, &schema);
    assert_eq!(slice(&d, source), "a.b");
}

#[test]
fn el009_indexes_and_methods_on_optional_values() {
    let schema = Schema::new()
        .optional("xs", Type::array(Type::Integer))
        .optional("o", Type::Object(Object::new()));
    for el in [php(), js()] {
        assert_eq!(codes(&el, "xs[0]", &schema), ["EL009"]);
        assert_eq!(codes(&el, "o.run()", &schema), ["EL009"]);
        silent(&el, "xs?.[0]", &schema);
        silent(&el, "o?.run()", &schema);
        silent(&el, "xs[0] ?? 1", &schema);
    }
}

#[test]
fn el009_a_value_that_is_always_null_is_an_error() {
    let schema = Schema::new().field("n", Type::Null);
    for el in [php(), js()] {
        let d = one(&el, "n.name", &schema);
        assert_eq!((d.code, d.severity), ("EL009", Severity::Error));
        assert!(d.message.contains("always null"));
        let d = one(&el, "(null).name", &Schema::new());
        assert_eq!((d.code, d.severity), ("EL009", Severity::Error));
    }
}

#[test]
fn el009_the_guards_silence_it() {
    let schema = shop();
    for el in [php(), js()] {
        for source in [
            "user && user.active",
            "user and user.active",
            "user != null && user.active",
            "user !== null && user.active",
            "null != user && user.active",
            "not (user == null) && user.active",
            "!(user === null) && user.active",
            "user == null || user.active",
            "!user || user.active",
            "user ? user.active : false",
            "user != null ? user.name : 'anonymous'",
            "user == null ? 'anonymous' : user.name",
            "user ?: 'x'",
            "user && user.name && user.name == 'a'",
            "user && (user.active or user.name == 'a')",
            "user?.active",
            "user?.address.city",
            "user?.address?.city",
            "user.active ?? false",
            "user.address.city ?? 'x'",
            "user.nickname ?? user.name ?? 'anon'",
        ] {
            let found = check(&el, source, &schema);
            assert!(
                !found.iter().any(|d| d.code == "EL009"),
                "`{source}`: {found:#?}"
            );
        }
    }
}

#[test]
fn el009_guards_do_not_leak_to_the_wrong_branch() {
    let schema = shop();
    for source in [
        // the right of `||` runs when the left is falsy: `user` may be null
        "user || user.active",
        // the else branch
        "user ? 'x' : user.name",
        "user == null ? user.name : 'x'",
        // the guard is gone after the expression
        "(user && user.active) or user.name",
        // `or` does not prove anything for the right side
        "(user or flag) && user.active",
        // a guard on another path
        "user.address && user.name",
    ] {
        let found = check(&php(), source, &schema);
        assert!(
            found.iter().any(|d| d.code == "EL009"),
            "`{source}` should warn: {found:#?}"
        );
    }
}

#[test]
fn el009_the_js_isset_guard() {
    let schema = shop();
    silent(&js(), "isset(user) && user.active", &schema);
    silent(&js(), "isset(user, flag) && user.active", &schema);
    let source = "isset(user) || user.active";
    assert_eq!(codes(&js(), source, &schema), ["EL009"]);
}

#[test]
fn el009_the_null_safe_chain_is_not_reported_after_the_skip() {
    let schema = Schema::new().optional(
        "a",
        Type::Object(Object::new().object("b", Object::new().string("c"))),
    );
    for el in [php(), js()] {
        silent(&el, "a?.b.c", &schema);
        // `b` itself may be null: the second link is not safe
        let schema = Schema::new().optional(
            "a",
            Type::Object(Object::new().optional("b", Type::Object(Object::new().string("c")))),
        );
        let source = "a?.b.c";
        let d = one(&el, source, &schema);
        assert_eq!(d.code, "EL009");
        assert_eq!(slice(&d, source), "a?.b");
    }
}

#[test]
fn el009_inferred_types_flow_through_function_results() {
    let mut el = php();
    el.add_function(
        ExpressionFunction::simple("find", |_| Ok(Value::Null))
            .no_params()
            .returns(Type::optional(Type::Object(Object::new().string("name")))),
    )
    .unwrap();
    let source = "find().name";
    let d = one(&el, source, &Schema::new());
    assert_eq!(d.code, "EL009");
    assert_eq!(slice(&d, source), "find()");
    silent(&el, "find()?.name", &Schema::new());
    silent(&el, "find().name ?? ''", &Schema::new());
}

// ---------------------------------------------------------------------------
// EL010: accesses the type does not support
// ---------------------------------------------------------------------------

#[test]
fn el010_properties_of_scalars() {
    let source = "count.length";
    for el in [php(), js()] {
        let d = one(&el, source, &shop());
        assert_eq!((d.code, d.severity), ("EL010", Severity::Error));
        assert_eq!(slice(&d, source), source);
        assert!(d.message.contains("length"));
        assert_eq!(codes(&el, "label.length", &shop()), ["EL010"]);
        assert_eq!(codes(&el, "flag.x", &shop()), ["EL010"]);
        assert_eq!(codes(&el, "order.status.x", &shop()), ["EL010"]);
    }
}

#[test]
fn el010_properties_of_arrays_depend_on_the_dialect() {
    let schema = shop();
    // PHP only reads properties of objects
    let d = one(&php(), "order.tags.length", &schema);
    assert_eq!((d.code, d.severity), ("EL010", Severity::Error));
    // JavaScript reads `length` and the keys of an array
    silent(&js(), "order.tags.length", &schema);
    silent(&js(), "order.tags.whatever", &schema);
    // and `length` of an array is an integer
    assert!(codes(&js(), "strlen(order.tags.length)", &schema).is_empty());
    let d = one(&js(), "count(order.tags.length)", &schema);
    assert_eq!(d.actual, Some(Type::Integer));
}

#[test]
fn el010_items_of_scalars_and_strings() {
    let schema = shop();
    for el in [php(), js()] {
        assert_eq!(codes(&el, "count[0]", &schema), ["EL010"]);
        assert_eq!(codes(&el, "label[0]", &schema), ["EL010"]);
        assert_eq!(codes(&el, "flag['a']", &schema), ["EL010"]);
        silent(&el, "order.tags[0]", &schema);
        silent(&el, "order.items[0].price", &schema);
        silent(&el, "user && user['name']", &schema);
    }
}

#[test]
fn el010_methods_need_an_object() {
    let schema = shop();
    for el in [php(), js()] {
        assert_eq!(codes(&el, "count.run()", &schema), ["EL010"]);
        assert_eq!(codes(&el, "order.tags.run()", &schema), ["EL010"]);
        silent(&el, "user && user.run(1, 2)", &schema);
    }
}

#[test]
fn el010_is_a_warning_when_only_some_types_fail() {
    let schema = Schema::new().union(
        "x",
        [Type::Object(Object::new().string("name")), Type::Integer],
    );
    for el in [php(), js()] {
        let d = one(&el, "x.name", &schema);
        assert_eq!((d.code, d.severity), ("EL010", Severity::Warning));
        assert!(d.message.contains("some of the possible types"));
    }
}

#[test]
fn el010_is_tolerated_under_null_coalescing() {
    let schema = shop();
    for el in [php(), js()] {
        silent(&el, "count.length ?? 0", &schema);
        silent(&el, "label[0] ?? ''", &schema);
        silent(&el, "order.tags.length ?? 0", &schema);
    }
    // a method call is not
    assert_eq!(codes(&php(), "count.run() ?? 0", &schema), ["EL010"]);
}

#[test]
fn el010_null_safe_does_not_excuse_a_non_object() {
    assert_eq!(codes(&php(), "count?.x", &shop()), ["EL010"]);
}

#[test]
fn failures_in_parts_that_may_not_run_are_only_warnings() {
    let schema = shop().closed();
    for el in [php(), js()] {
        // evaluated for sure: errors
        for source in ["count.x && flag", "count.x ? 1 : 2", "count.x ?: 1"] {
            let d = &check(&el, source, &schema)[0];
            assert_eq!((d.code, d.severity), ("EL010", Severity::Error), "{source}");
        }
        // short-circuited: the same failure is a warning
        for source in [
            "flag && count.x",
            "flag and count.x",
            "flag || count.x",
            "flag ? count.x : 1",
            "flag ? 1 : count.x",
            "flag ?: count.x",
            "flag ?? count.x",
        ] {
            let found = check(&el, source, &schema);
            assert_eq!(found.len(), 1, "{source}: {found:#?}");
            assert_eq!(
                (found[0].code, found[0].severity),
                ("EL010", Severity::Warning),
                "{source}"
            );
        }
        let d = one(&el, "flag && count / 0", &schema);
        assert_eq!((d.code, d.severity), ("EL006", Severity::Warning));
        let d = one(&el, "flag && count()", &schema);
        assert_eq!((d.code, d.severity), ("EL004", Severity::Error));
        // what is wrong whether or not it runs stays an error
        for (source, expected) in [
            ("flag && order.nope", "EL002"),
            ("flag && nope", "EL001"),
            ("flag && nope()", "EL003"),
        ] {
            let d = one(&el, source, &schema);
            assert_eq!(
                (d.code, d.severity),
                (expected, Severity::Error),
                "{source}"
            );
        }
    }
}

#[test]
fn the_js_count_ignores_a_bad_mode() {
    // PHP rejects it, the JavaScript built-in does not look at it
    assert_eq!(codes(&php(), "count([1], [2])", &Schema::new()), ["EL005"]);
    let bare = ExpressionLanguage::with_dialect(Dialect::Js);
    silent(&bare, "count([1], [2])", &Schema::new());
    assert_eq!(codes(&bare, "count(1)", &Schema::new()), ["EL005"]);
}

// ---------------------------------------------------------------------------
// inference, nesting, unions
// ---------------------------------------------------------------------------

#[test]
fn inferred_types_are_reported_as_actual() {
    // `count(x)` expects an array: the actual type shows what was inferred
    let schema = shop();
    let actual = |source: &str| {
        let mut found = check(&php(), source, &schema);
        assert_eq!(found.len(), 1, "{source}: {found:#?}");
        found.remove(0).actual.unwrap()
    };
    assert_eq!(actual("count(1 + 2)"), Type::Integer);
    assert_eq!(actual("count(1 + 2.5)"), Type::Float);
    assert_eq!(actual("count(order.total * 2)"), Type::Number);
    assert_eq!(actual("count(1.5 + 1.5)"), Type::Float);
    assert_eq!(actual("count(7 % 3)"), Type::Integer);
    assert_eq!(actual("count(7 / 3)"), Type::Number);
    assert_eq!(actual("count(2 ** 3)"), Type::Number);
    assert_eq!(actual("count('a' ~ 'b')"), Type::String);
    assert_eq!(actual("count(not flag)"), Type::Boolean);
    assert_eq!(actual("count(flag and true)"), Type::Boolean);
    assert_eq!(actual("count(count > 1)"), Type::Boolean);
    assert_eq!(actual("count(true)"), Type::Boolean);
    assert_eq!(actual("count(null)"), Type::Null);
    assert_eq!(actual("count(1.5)"), Type::Float);
    assert_eq!(actual("count('abc')"), Type::enumeration(["abc"]));
    assert_eq!(actual("count(5)"), Type::enumeration([5]));
    assert_eq!(actual("strlen(1..3)"), Type::array(Type::Integer));
    assert_eq!(actual("count(user && user.name)"), Type::Boolean);
    assert_eq!(
        actual("count(flag ? 1 : 'a')"),
        Type::union([Type::enumeration([1]), Type::enumeration(["a"])])
    );
    assert_eq!(
        actual("count(user.nickname ?? 5)").to_string(),
        "string | 5"
    );
    assert_eq!(actual("count(order.items[0].price)"), Type::Number);
    assert_eq!(
        actual("strlen(order.items[0])").to_string(),
        "{price: number, name: string}"
    );
    assert_eq!(
        actual("count(order.status)"),
        Type::enumeration(["open", "closed"])
    );
    assert_eq!(
        actual("count(['a', 'b'][0])"),
        Type::union([Type::enumeration(["a"]), Type::enumeration(["b"])])
    );
}

#[test]
fn inferred_types_in_javascript() {
    let schema = shop();
    let actual = |source: &str| {
        let mut found = check(&js(), source, &schema);
        assert_eq!(found.len(), 1, "{source}: {found:#?}");
        found.remove(0).actual.unwrap()
    };
    // `&&` and `||` return one of their operands
    assert_eq!(
        actual("count(flag && label)"),
        Type::union([Type::Boolean, Type::String])
    );
    assert_eq!(actual("count(label || 5)").to_string(), "string | 5");
    assert_eq!(actual("count(count * 2)"), Type::Number);
    // string + number is a string
    let found = check(&js(), "count(label + count)", &schema);
    assert!(found.iter().any(|d| d.actual == Some(Type::String)));
}

#[test]
fn deeply_nested_shapes() {
    let schema = Schema::new()
        .field("a.b[].c[].d", Type::Integer)
        .field("a.b[].e", Type::String)
        .closed();
    silent(&php(), "a.b[0].c[1].d + 1", &schema);
    silent(&php(), "a.b[0].e ~ 'x'", &schema);
    let source = "a.b[0].c[1].dd";
    let found = check(&php(), source, &schema);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].suggestion.as_deref(), Some("d"));
    assert_eq!(slice(&found[0], source), "dd");
    // an index into an object is a property read
    let found = check(&php(), "a.b.c", &schema);
    assert_eq!(codes(&php(), "a.b.c", &schema), ["EL010"]);
    assert!(found[0].message.contains("array"));
}

#[test]
fn union_types_check_every_alternative() {
    let schema = Schema::new()
        .union(
            "v",
            [
                Type::Object(Object::new().string("name")),
                Type::Object(Object::new().string("title")),
            ],
        )
        .closed();
    // `name` exists on one alternative, not the other: reported once per object lacking it
    let found = check(&php(), "v.name", &schema);
    assert!(found.iter().all(|d| d.code == "EL002"));
    assert!(!found.is_empty());
}

// ---------------------------------------------------------------------------
// spans: bytes and UTF-16
// ---------------------------------------------------------------------------

#[test]
fn spans_slice_the_source_in_bytes_and_in_utf16_units() {
    // `ñ` is two bytes and one UTF-16 unit; `😀` four bytes and two units
    let source = "'ñ😀' ~ ordr.total";
    let d = one(&php(), source, &order_schema());
    assert_eq!(d.code, "EL001");
    let span = d.span.unwrap();
    assert_eq!(span.slice(source), "ordr");
    assert_eq!((span.start, span.end), (11, 15));
    assert_eq!((span.utf16_start, span.utf16_end), (8, 12));
    let units: Vec<u16> = source.encode_utf16().collect();
    assert_eq!(
        String::from_utf16(&units[span.utf16_start..span.utf16_end]).unwrap(),
        "ordr"
    );
}

#[test]
fn spans_of_every_code() {
    let el = php();
    let cases: &[(&str, &str, &str)] = &[
        ("1 + nope", "EL001", "nope"),
        ("order.totl", "EL002", "totl"),
        ("nope(1)", "EL003", "nope"),
        ("strlen(label, 1)", "EL004", "1"),
        ("strlen(order.tags)", "EL005", "order.tags"),
        ("1 + order.tags", "EL006", "order.tags"),
        ("constant('X')", "EL007", "constant"),
        ("order.status == 'x'", "EL008", "order.status == 'x'"),
        ("user.name", "EL009", "user"),
        ("count.x", "EL010", "count.x"),
    ];
    let schema = shop().closed();
    for (source, expected_code, text) in cases {
        let found = check(&el, source, &schema);
        let d = found
            .iter()
            .find(|d| d.code == *expected_code)
            .unwrap_or_else(|| panic!("`{source}` has no {expected_code}: {found:#?}"));
        assert_eq!(slice(d, source), *text, "{source}");
    }
}

#[test]
fn diagnostics_are_ordered_by_position() {
    let source = "nope(1) + order.totl + other";
    let found = check(&php(), source, &order_schema());
    let starts: Vec<usize> = found.iter().map(|d| d.span.unwrap().start).collect();
    let mut sorted = starts.clone();
    sorted.sort_unstable();
    assert_eq!(starts, sorted);
    assert_eq!(found.len(), 3);
}

#[test]
fn spans_survive_chains_arrays_and_ternaries() {
    let source = "[1, flag ? order.tags + 1 : 0, {a: order.nope}]";
    let found = check(&php(), source, &shop().closed());
    let spans: Vec<(&str, &str)> = found.iter().map(|d| (d.code, slice(d, source))).collect();
    assert_eq!(spans, [("EL006", "order.tags"), ("EL002", "nope")]);
}

// ---------------------------------------------------------------------------
// validate_parsed, prepared expressions, sources
// ---------------------------------------------------------------------------

#[test]
fn validate_accepts_parsed_and_prepared_expressions() {
    let el = php();
    let schema = order_schema();
    let source = "order.total > limit";
    let parsed = el.parse(source, &[], IGNORE_UNKNOWN_VARIABLES).unwrap();
    let a = el.validate_parsed(&parsed, &schema).unwrap();
    let b = el.validate(parsed.clone(), &schema).unwrap();
    let c = el.validate(source, &schema).unwrap();
    assert_eq!(a, c);
    assert_eq!(b, c);
    assert_eq!(slice(&a[0], source), "limit");

    let prepared = el
        .prepare_with_flags(source, &[Name::new("order")], IGNORE_UNKNOWN_VARIABLES)
        .unwrap();
    assert_eq!(el.validate(&prepared, &schema).unwrap(), c);
    assert_eq!(el.validate_parsed(prepared.parsed(), &schema).unwrap(), c);
    // String and Expression sources
    assert_eq!(el.validate(source.to_owned(), &schema).unwrap(), c);
    assert_eq!(el.validate(Expression::new(source), &schema).unwrap(), c);
}

#[test]
fn a_tree_that_does_not_match_its_source_has_no_spans() {
    let el = php();
    let tree = Node::binary("+", Node::name("x"), Node::constant(1));
    let parsed = ParsedExpression::new("completely different", tree);
    let found = el
        .validate_parsed(&parsed, &Schema::new().closed())
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].code, "EL001");
    assert_eq!(found[0].span, None);
    assert!(!found[0].to_string().contains(" at "));
}

#[test]
fn syntax_errors_are_errors_not_diagnostics() {
    for el in [php(), js()] {
        assert!(matches!(
            el.validate("a +", &Schema::new()),
            Err(Error::Syntax(_))
        ));
        assert!(matches!(
            el.validate("(", &Schema::new()),
            Err(Error::Syntax(_))
        ));
        assert!(matches!(
            el.validate("'abc", &Schema::new()),
            Err(Error::Syntax(_))
        ));
        assert!(matches!(
            el.validate("1 1", &Schema::new()),
            Err(Error::Syntax(_))
        ));
        assert!(el.validate("", &Schema::new()).is_err());
    }
}

#[test]
fn parse_limits_apply() {
    let el = ExpressionLanguage::builder()
        .limits(ExecutionLimits::untrusted().with_max_expression_length(8))
        .build()
        .unwrap();
    assert!(matches!(
        el.validate("1 + 2 + 3 + 4 + 5", &Schema::new()),
        Err(Error::Limit(_))
    ));
    assert!(el.validate("1 + 2", &Schema::new()).is_ok());
}

#[test]
fn validate_does_not_evaluate_or_call_anything() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let mut el = php();
    el.add_function(ExpressionFunction::simple("spy", move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        Ok(Value::Null)
    }))
    .unwrap();
    silent(&el, "spy() ?? spy()", &Schema::new());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn validate_does_not_pollute_the_expression_cache() {
    let el = php();
    el.validate("x + 1", &Schema::new()).unwrap();
    // `x` was never declared to the parser: evaluating still fails like before
    assert!(el.evaluate("x + 1", &Values::new()).is_err());
}

// ---------------------------------------------------------------------------
// function metadata
// ---------------------------------------------------------------------------

#[test]
fn builtin_metadata() {
    let el = php();
    let get = |n: &str| {
        el.functions()
            .get(n)
            .unwrap_or_else(|| panic!("{n}"))
            .signature()
            .unwrap_or_else(|| panic!("{n} has no signature"))
    };
    for name in ["min", "max", "count", "constant", "enum"] {
        let sig = get(name);
        assert!(sig.description().is_some(), "{name}");
        assert!(sig.has_parameters(), "{name}");
        assert!(!sig.examples().is_empty(), "{name}");
    }
    assert_eq!(get("min").min_arguments(), 1);
    assert_eq!(get("min").max_arguments(), None);
    assert_eq!(get("count").min_arguments(), 1);
    assert_eq!(get("count").max_arguments(), Some(2));
    assert_eq!(get("count").return_type(), &Type::Integer);
    assert_eq!(get("constant").parameters()[0].ty(), &Type::String);
    assert!(
        get("min").is_deterministic() && get("min").is_pure() && !get("min").has_side_effects()
    );
    assert!(get("min").is_foldable());
    assert!(!get("constant").is_foldable());
    // deprecation is on the function, not the signature
    assert!(el
        .functions()
        .get("constant")
        .unwrap()
        .deprecation()
        .is_some());

    let el = js();
    let get = |n: &str| el.functions().get(n).unwrap().signature().unwrap();
    assert_eq!(get("now").max_arguments(), Some(0));
    assert!(!get("now").is_deterministic());
    assert!(!get("now").is_foldable());
    assert_eq!(get("now").return_type(), &Type::Integer);
    assert_eq!(get("isset").return_type(), &Type::Boolean);
    assert_eq!(get("isset").min_arguments(), 0);
    assert!(get("isset").parameters()[0].is_variadic());
    assert!(get("isset").is_foldable());
}

#[test]
fn provider_metadata() {
    let el = php();
    let names: Vec<(&String, &ExpressionFunction)> = el.functions().iter().collect();
    for (name, f) in names {
        let sig = f
            .signature()
            .unwrap_or_else(|| panic!("{name} has no signature"));
        assert!(sig.has_parameters(), "{name}");
        assert!(sig.description().is_some(), "{name}");
        // optional parameters come after the required ones; a variadic is last
        let params = sig.parameters();
        let mut seen_optional = false;
        for (i, p) in params.iter().enumerate() {
            if p.is_optional() || p.is_variadic() {
                seen_optional = true;
            } else {
                assert!(
                    !seen_optional,
                    "{name}: required parameter after an optional one"
                );
            }
            if p.is_variadic() {
                assert_eq!(i, params.len() - 1, "{name}: variadic is not last");
            }
        }
    }
    let sig = |n: &str| el.functions().get(n).unwrap().signature().unwrap().clone();
    assert_eq!(sig("strlen").return_type(), &Type::Integer);
    assert_eq!(sig("explode").return_type(), &Type::array(Type::String));
    assert_eq!(sig("round").min_arguments(), 1);
    assert_eq!(sig("round").max_arguments(), Some(3));
    assert_eq!(sig("round").parameters()[1].default(), Some("0"));
    assert_eq!(sig("str_replace").min_arguments(), 3);
    assert_eq!(sig("substr").max_arguments(), Some(3));
    assert_eq!(sig("array_merge").max_arguments(), None);
    assert_eq!(sig("mktime").max_arguments(), Some(6));
    assert_eq!(sig("checkdate").min_arguments(), 3);
    assert_eq!(sig("time").max_arguments(), Some(0));
    // time-dependent functions are not deterministic
    for name in ["time", "date", "gmdate", "mktime", "gmmktime", "strtotime"] {
        assert!(!sig(name).is_foldable(), "{name}");
    }
    for name in [
        "strlen",
        "abs",
        "implode",
        "in_array",
        "checkdate",
        "array_sum",
        "substr",
    ] {
        assert!(sig(name).is_foldable(), "{name}");
    }
}

#[test]
fn provider_signatures_agree_with_the_implementations_on_arity() {
    // call every provider function with every plausible count of integer
    // arguments: the signature accepts a count exactly when the function
    // does not fail with an argument-count error
    let el = php();
    for (name, f) in el.functions().iter() {
        if matches!(name.as_str(), "constant" | "enum") {
            continue;
        }
        let sig = f.signature().unwrap();
        for given in 0..=7usize {
            let source = format!("{}({})", name, vec!["1"; given].join(", "));
            let found = el.validate(source.as_str(), &Schema::new()).unwrap();
            let rejected = found.iter().any(|d| d.code == "EL004");
            let expected =
                given < sig.min_arguments() || sig.max_arguments().is_some_and(|m| given > m);
            assert_eq!(rejected, expected, "{source}");
            // the evaluator agrees: a rejected count fails with a count error
            if rejected {
                let err = el.evaluate(source.as_str(), &Values::new()).unwrap_err();
                assert!(
                    err.message().contains("expects") || err.message().contains("argument"),
                    "{source}: {err}"
                );
            }
        }
    }
}

#[test]
fn metadata_does_not_change_evaluation() {
    let mut el = php();
    el.add_function(
        ExpressionFunction::simple("twice", |a| match &a[0] {
            Value::Int(i) => Ok(Value::Int(i * 2)),
            _ => Ok(Value::Null),
        })
        .describe("Doubles.")
        .param(Parameter::new("n", Type::Integer))
        .returns(Type::Integer)
        .example("twice(2)")
        .deterministic(true)
        .pure(true)
        .side_effects(true),
    )
    .unwrap();
    assert_eq!(
        el.evaluate("twice(21)", &Values::new()).unwrap(),
        Value::Int(42)
    );
    // metadata is only advice: a call that fails validation still evaluates
    assert_eq!(
        el.evaluate("twice('a')", &Values::new()).unwrap(),
        Value::Null
    );
    assert_eq!(el.compile("twice(1)", &[]).unwrap(), "\\twice(1)");
}

#[test]
fn signature_builders_and_flags() {
    let sig = FunctionSignature::new()
        .describe("d")
        .param(Parameter::new("a", Type::String).describe("first"))
        .param(Parameter::new("b", Type::Integer).default_value("1"))
        .param(Parameter::new("rest", Type::Any).variadic())
        .returns(Type::Boolean)
        .example("f('x')")
        .deterministic(true)
        .pure(true)
        .side_effects(false);
    assert_eq!(sig.description(), Some("d"));
    assert_eq!(sig.parameters().len(), 3);
    assert_eq!(sig.parameters()[0].description(), Some("first"));
    assert!(sig.parameters()[1].is_optional());
    assert_eq!(sig.parameters()[1].default(), Some("1"));
    assert_eq!(sig.min_arguments(), 1);
    assert_eq!(sig.max_arguments(), None);
    assert_eq!(sig.parameter_for(0).unwrap().name(), "a");
    assert_eq!(sig.parameter_for(1).unwrap().name(), "b");
    assert_eq!(sig.parameter_for(2).unwrap().name(), "rest");
    assert_eq!(sig.parameter_for(9).unwrap().name(), "rest");
    assert!(sig.is_foldable());
    assert!(!sig.clone().side_effects(true).is_foldable());
    assert!(!FunctionSignature::new().is_foldable());
    assert!(FunctionSignature::new().parameter_for(0).is_none());
    assert!(FunctionSignature::new().no_params().has_parameters());
    assert_eq!(FunctionSignature::new().return_type(), &Type::Any);

    // an ExpressionFunction accumulates the same metadata
    let f = ExpressionFunction::simple("f", |_| Ok(Value::Null))
        .describe("d")
        .param(Parameter::new("a", Type::String))
        .returns(Type::Boolean)
        .example("f('x')")
        .deterministic(true)
        .pure(true);
    assert_eq!(f.signature().unwrap().parameters().len(), 1);
    assert!(f.signature().unwrap().is_foldable());
    let g = f.clone().with_signature(sig.clone());
    assert_eq!(g.signature(), Some(&sig));
    assert!(ExpressionFunction::simple("h", |_| Ok(Value::Null))
        .signature()
        .is_none());
}

#[test]
fn the_schema_overrides_registered_metadata() {
    let mut el = php();
    el.add_function(
        ExpressionFunction::simple("f", |_| Ok(Value::Null))
            .param(Parameter::new("a", Type::String)),
    )
    .unwrap();
    assert_eq!(codes(&el, "f()", &Schema::new()), ["EL004"]);
    let schema = Schema::new().function("f", FunctionSignature::new().no_params());
    silent(&el, "f()", &schema);
    assert_eq!(codes(&el, "f(1)", &schema), ["EL004"]);
}

#[test]
fn constructors_and_registration_are_unchanged() {
    // the compiler, the fallible compiler and the evaluator work as before
    let f = ExpressionFunction::new_fallible("f", |_| Ok("x".into()), |_, _| Ok(Value::Int(1)))
        .describe("d");
    assert_eq!(f.try_compile(&[]).unwrap(), "x");
    assert_eq!(f.name(), "f");
    let g = ExpressionFunction::simple("g", |_| Ok(Value::Int(1))).deprecate("old");
    assert_eq!(g.deprecation(), Some("old"));
    // the function registry has the same names as before
    let el = ExpressionLanguage::new();
    let names: Vec<&str> = el.functions().keys().map(String::as_str).collect();
    assert_eq!(names, ["constant", "min", "max", "count", "enum"]);
    let el = ExpressionLanguage::with_dialect(Dialect::Js);
    let names: Vec<&str> = el.functions().keys().map(String::as_str).collect();
    assert_eq!(
        names,
        ["constant", "min", "max", "now", "count", "isset", "enum"]
    );
}

// ---------------------------------------------------------------------------
// diagnostics
// ---------------------------------------------------------------------------

#[test]
fn the_code_catalog_is_complete_and_documented() {
    assert_eq!(CODES.len(), 10);
    for (i, (c, summary)) in CODES.iter().enumerate() {
        assert_eq!(*c, format!("EL{:03}", i + 1));
        assert!(!summary.is_empty());
        assert_eq!(diagnostics::explain(c), Some(*summary));
    }
    assert_eq!(diagnostics::explain("EL000"), None);
    assert_eq!(code::UNKNOWN_VARIABLE, "EL001");
    assert_eq!(code::UNKNOWN_PROPERTY, "EL002");
    assert_eq!(code::UNKNOWN_FUNCTION, "EL003");
    assert_eq!(code::ARGUMENT_COUNT, "EL004");
    assert_eq!(code::ARGUMENT_TYPE, "EL005");
    assert_eq!(code::OPERATOR_TYPE, "EL006");
    assert_eq!(code::DEPRECATED_FUNCTION, "EL007");
    assert_eq!(code::ALWAYS_BY_TYPE, "EL008");
    assert_eq!(code::POSSIBLY_NULL, "EL009");
    assert_eq!(code::INVALID_ACCESS, "EL010");
}

#[test]
fn every_code_is_produced_in_every_dialect_where_it_applies() {
    let schema = shop().closed();
    let sources = [
        ("EL001", "nope", true),
        ("EL002", "order.nope", true),
        ("EL003", "nope()", true),
        ("EL004", "count()", true),
        ("EL005", "strlen(order.tags)", true),
        ("EL006", "order.tags * 2", true),
        ("EL007", "constant('X')", true),
        ("EL008", "label === 1", true),
        ("EL009", "user.name", true),
        ("EL010", "count.x", true),
    ];
    for (expected, source, _) in sources {
        for el in [php(), js()] {
            assert!(
                codes(&el, source, &schema).contains(&expected),
                "{expected} in `{source}`"
            );
        }
    }
}

#[test]
fn display_formats() {
    let source = "ordr.total";
    let d = one(&php(), source, &order_schema());
    assert_eq!(
        d.to_string(),
        "error[EL001]: unknown variable \"ordr\" (at 0..4). Did you mean \"order\"?"
    );
    let d = Diagnostic::new(Severity::Hint, "EL006", "x");
    assert_eq!(d.to_string(), "hint[EL006]: x");
    assert_eq!(Severity::Warning.to_string(), "warning");
    assert!(Severity::Hint < Severity::Warning && Severity::Warning < Severity::Error);
    assert!(!d.is_error());
    assert!(has_errors(&[Diagnostic::new(
        Severity::Error,
        "EL003",
        "x"
    )]));
    assert!(!has_errors(&[]));
}

#[test]
#[should_panic(expected = "unknown diagnostic code")]
fn a_diagnostic_with_an_unknown_code_is_a_bug() {
    let _ = Diagnostic::new(Severity::Error, "EL999", "x");
}

#[test]
fn diagnostic_builders() {
    let span = Span::from_bytes("abc", 1, 2);
    let d = Diagnostic::new(Severity::Warning, "EL005", "m")
        .at(span)
        .expecting(Type::String)
        .found(Type::Integer)
        .suggest("s");
    assert_eq!(d.span, Some(span));
    assert_eq!(d.expected, Some(Type::String));
    assert_eq!(d.actual, Some(Type::Integer));
    assert_eq!(d.suggestion.as_deref(), Some("s"));
}

#[cfg(feature = "serde")]
mod json {
    use super::*;
    use serde_json::json;

    #[test]
    fn diagnostic_shape() {
        let source = "ordr.total";
        let d = one(&php(), source, &order_schema());
        let value = serde_json::to_value(&d).unwrap();
        assert_eq!(
            value,
            json!({
                "severity": "error",
                "code": "EL001",
                "message": "unknown variable \"ordr\"",
                "span": {"start": 0, "end": 4, "utf16_start": 0, "utf16_end": 4},
                "suggestion": "order"
            })
        );
        let back: Diagnostic = serde_json::from_value(value).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn diagnostics_with_types_round_trip() {
        let found = check(
            &php(),
            "strlen(order.tags) + user.name + order.status == 'x'",
            &shop(),
        );
        assert!(found.len() >= 2);
        let text = serde_json::to_string(&found).unwrap();
        let back: Vec<Diagnostic> = serde_json::from_str(&text).unwrap();
        assert_eq!(back, found);
        let value = serde_json::to_value(&found[0]).unwrap();
        assert_eq!(value["expected"], json!({"type": "string"}));
        assert_eq!(
            value["actual"],
            json!({"type": "array", "of": {"type": "string"}})
        );
    }

    #[test]
    fn absent_members_are_omitted() {
        let d = Diagnostic::new(Severity::Hint, "EL006", "m");
        assert_eq!(
            serde_json::to_value(&d).unwrap(),
            json!({"severity": "hint", "code": "EL006", "message": "m"})
        );
    }

    #[test]
    fn an_unknown_code_does_not_deserialize() {
        let bad = json!({"severity": "error", "code": "EL999", "message": "m"});
        assert!(serde_json::from_value::<Diagnostic>(bad).is_err());
        let bad = json!({"severity": "fatal", "code": "EL001", "message": "m"});
        assert!(serde_json::from_value::<Diagnostic>(bad).is_err());
    }

    #[test]
    fn type_shapes() {
        assert_eq!(
            serde_json::to_value(Type::String).unwrap(),
            json!({"type": "string"})
        );
        assert_eq!(
            serde_json::to_value(Type::optional(Type::Integer)).unwrap(),
            json!({"type": "optional", "of": {"type": "integer"}})
        );
        assert_eq!(
            serde_json::to_value(Type::enumeration(["a"])).unwrap(),
            json!({"type": "enum", "of": ["a"]})
        );
        assert_eq!(
            serde_json::to_value(Type::union([Type::Integer, Type::String])).unwrap(),
            json!({"type": "union", "of": [{"type": "integer"}, {"type": "string"}]})
        );
        let object = Type::Object(Object::new().number("total").closed());
        assert_eq!(
            serde_json::to_value(&object).unwrap(),
            json!({"type": "object", "of": {"properties": {"total": {"type": "number"}}, "additional": "deny"}})
        );
        let typed = Type::map(Type::Integer);
        let value = serde_json::to_value(&typed).unwrap();
        assert_eq!(
            value["of"]["additional"],
            json!({"typed": {"type": "integer"}})
        );
        for t in [
            Type::Any,
            Type::Unknown,
            Type::Null,
            Type::Boolean,
            Type::Float,
            Type::Number,
            typed,
            object,
            Type::enumeration([
                EnumValue::Bool(true),
                EnumValue::Int(3),
                EnumValue::from("x"),
            ]),
            Type::array(Type::union([Type::Integer, Type::Null])),
        ] {
            let back: Type = serde_json::from_value(serde_json::to_value(&t).unwrap()).unwrap();
            assert_eq!(back, t);
        }
    }

    #[test]
    fn schema_round_trip() {
        let schema = shop()
            .function(
                "f",
                FunctionSignature::new()
                    .param(Parameter::new("a", Type::String).optional())
                    .returns(Type::Boolean)
                    .pure(true),
            )
            .closed();
        let value = serde_json::to_value(&schema).unwrap();
        assert_eq!(value["closed"], true);
        assert_eq!(
            serde_json::from_value::<Schema>(value.clone()).unwrap(),
            schema
        );
        assert_eq!(
            value["functions"]["f"]["returns"],
            json!({"type": "boolean"})
        );
        let back: Schema = serde_json::from_str(&serde_json::to_string(&schema).unwrap()).unwrap();
        assert_eq!(back, schema);
        // the variables keep their order (when read from text)
        assert_eq!(
            back.variables().map(|(n, _)| n).collect::<Vec<_>>(),
            schema.variables().map(|(n, _)| n).collect::<Vec<_>>()
        );
        // a schema written by hand
        let hand: Schema = serde_json::from_value(json!({
            "variables": {"n": {"type": "number"}},
        }))
        .unwrap();
        assert!(!hand.is_closed());
        assert_eq!(hand.variable("n"), Some(&Type::Number));
        // and used
        assert_eq!(codes(&php(), "strlen(n) + count(n)", &hand), ["EL005"]);
    }

    #[test]
    fn function_signature_round_trip() {
        let sig = FunctionSignature::new()
            .describe("d")
            .param(Parameter::new("a", Type::Any).variadic())
            .returns(Type::Null)
            .example("f()");
        let back: FunctionSignature =
            serde_json::from_value(serde_json::to_value(&sig).unwrap()).unwrap();
        assert_eq!(back, sig);
    }
}

// ---------------------------------------------------------------------------
// false positives: the differential corpora
// ---------------------------------------------------------------------------

use serde_json::Value as J;

fn decode(j: &J) -> Value {
    match j["t"].as_str().unwrap() {
        "null" => Value::Null,
        "bool" => Value::Bool(j["v"].as_bool().unwrap()),
        "int" => Value::Int(j["v"].as_i64().unwrap()),
        "float" => Value::Float(match j["v"].as_str() {
            Some("NAN") => f64::NAN,
            Some("INF") => f64::INFINITY,
            Some("-INF") => f64::NEG_INFINITY,
            Some(s) => s.parse().unwrap(),
            None => j["v"].as_f64().unwrap(),
        }),
        "string" => Value::String(j["v"].as_str().unwrap().to_owned()),
        "array" => {
            let mut a = Array::new();
            for pair in j["v"].as_array().unwrap() {
                a.insert(
                    Key::from_value(&decode(&pair[0])).unwrap(),
                    decode(&pair[1]),
                );
            }
            Value::Array(a)
        }
        other => panic!("unknown tag {other}"),
    }
}

/// The most precise type of a value.
fn type_of_value(value: &Value) -> Type {
    match value {
        Value::Null => Type::Null,
        Value::Bool(_) => Type::Boolean,
        Value::Int(_) => Type::Integer,
        Value::Float(_) => Type::Float,
        Value::String(_) => Type::String,
        Value::Array(a) => Type::array(Type::union(a.values().map(type_of_value))),
        _ => Type::Any,
    }
}

fn corpus(file: &str) -> Option<Vec<J>> {
    let path = format!("{}/tests/fixtures/{}", env!("CARGO_MANIFEST_DIR"), file);
    match std::fs::read_to_string(&path) {
        Ok(text) => Some(serde_json::from_str(&text).unwrap()),
        Err(_) => {
            let required = std::env::var("EXPRESSION_LANGUAGE_REQUIRE_FIXTURES")
                .is_ok_and(|v| !v.is_empty() && v != "0");
            assert!(
                !required,
                "fixture {path} is missing; run tools/regen-fixtures.sh"
            );
            eprintln!("skipping: {path} not found");
            None
        }
    }
}

/// Validates every expression of the corpus that evaluates without error
/// against (a) an open schema where every variable is `any` and (b) a closed
/// schema with the exact types of the values: neither may report an error.
fn hunt_false_positives(file: &str, dialect: Dialect) -> (usize, usize) {
    let Some(cases) = corpus(file) else {
        return (0, 0);
    };
    let el = ExpressionLanguage::with_dialect(dialect);
    let (mut checked, mut diagnosed) = (0, 0);
    let mut failures = Vec::new();
    for case in &cases {
        let expr = case["expr"].as_str().unwrap();
        let mut values = Values::new();
        let mut open = Schema::new();
        let mut exact = Schema::new().closed();
        if let Some(object) = case["values"].as_object() {
            for (name, v) in object {
                let value = decode(v);
                open = open.any(name);
                exact = exact.field(name, type_of_value(&value));
                values.insert(name.clone(), value);
            }
        }
        // only expressions that run: an expression that fails may well be an error
        let Ok(_) = el.evaluate(expr, &values) else {
            continue;
        };
        for (label, schema) in [("open any", &open), ("exact types", &exact)] {
            let found = match el.validate(expr, schema) {
                Ok(found) => found,
                Err(e) => {
                    failures.push(format!("`{expr}` ({label}): validate failed: {e}"));
                    continue;
                }
            };
            checked += 1;
            diagnosed += usize::from(!found.is_empty());
            for d in found.iter().filter(|d| d.is_error()) {
                failures.push(format!("`{expr}` ({label}, {dialect:?}): {d}"));
            }
            // every span slices the source
            for d in &found {
                if let Some(span) = d.span {
                    assert!(
                        expr.is_char_boundary(span.start) && expr.is_char_boundary(span.end),
                        "`{expr}`: {d}"
                    );
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} false positives:\n{}",
        failures.len(),
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    (checked, diagnosed)
}

#[test]
fn syntax_corpus_has_no_false_errors_in_php() {
    let (checked, _) = hunt_false_positives("syntax.expected.json", Dialect::Php);
    if corpus("syntax.expected.json").is_some() {
        assert!(checked > 500, "{checked}");
    }
}

#[test]
fn syntax_corpus_has_no_false_errors_in_js() {
    let (checked, _) = hunt_false_positives("syntax.expected.json", Dialect::Js);
    if corpus("syntax.expected.json").is_some() {
        assert!(checked > 300, "{checked}");
    }
}

#[test]
fn eval_corpus_has_no_false_errors_in_php() {
    let (checked, diagnosed) = hunt_false_positives("eval.expected.json", Dialect::Php);
    if corpus("eval.expected.json").is_some() {
        assert!(checked > 10_000, "{checked}");
        // the check is not vacuous: warnings and hints do appear
        assert!(diagnosed > 100, "{diagnosed}");
    }
}

#[test]
fn eval_corpus_has_no_false_errors_in_js() {
    let (checked, _) = hunt_false_positives("eval.expected.json", Dialect::Js);
    if corpus("eval.expected.json").is_some() {
        assert!(checked > 5_000, "{checked}");
    }
}

/// The corpus the other way round: what the validator calls an error does
/// fail when evaluated with values of the declared types.
#[test]
fn errors_are_real_in_the_eval_corpus() {
    let Some(cases) = corpus("eval.expected.json") else {
        return;
    };
    let el = ExpressionLanguage::new();
    let mut confirmed = 0;
    for case in &cases {
        let expr = case["expr"].as_str().unwrap();
        let mut values = Values::new();
        let mut exact = Schema::new().closed();
        if let Some(object) = case["values"].as_object() {
            for (name, v) in object {
                let value = decode(v);
                exact = exact.field(name, type_of_value(&value));
                values.insert(name.clone(), value);
            }
        }
        let Ok(found) = el.validate(expr, &exact) else {
            continue;
        };
        if found.iter().any(Diagnostic::is_error) {
            assert!(
                el.evaluate(expr, &values).is_err(),
                "`{expr}` {values:?}: {found:#?}"
            );
            confirmed += 1;
        }
    }
    assert!(confirmed > 50, "{confirmed}");
}

// ---------------------------------------------------------------------------
// randomized: validation never panics
// ---------------------------------------------------------------------------

fn random_schema() -> impl Strategy<Value = Schema> {
    let ty = prop_oneof![
        Just(Type::Any),
        Just(Type::Null),
        Just(Type::Boolean),
        Just(Type::Integer),
        Just(Type::Float),
        Just(Type::Number),
        Just(Type::String),
        Just(Type::optional(Type::String)),
        Just(Type::array(Type::Integer)),
        Just(Type::optional(Type::Object(
            Object::new().string("name").number("n")
        ))),
        Just(Type::enumeration(["a", "b"])),
        Just(Type::union([Type::Integer, Type::String])),
        Just(Type::map(Type::Number)),
    ];
    (ty.clone(), ty.clone(), ty, any::<bool>()).prop_map(|(a, b, c, closed)| {
        let schema = Schema::new().field("a", a).field("b", b).field("c.d", c);
        if closed {
            schema.closed()
        } else {
            schema
        }
    })
}

fn token() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        "a",
        "b",
        "c",
        "c.d",
        "c.e",
        "a.name",
        "a.n",
        "b[0]",
        "a?.name",
        "1",
        "2.5",
        "0",
        "'x'",
        "'5'",
        "null",
        "true",
        "[1, 2]",
        "{k: 1}",
        "+",
        "-",
        "*",
        "/",
        "%",
        "**",
        "~",
        "&&",
        "||",
        "and",
        "or",
        "not",
        "!",
        "==",
        "===",
        "!=",
        "!==",
        "<",
        ">",
        "in",
        "not in",
        "matches",
        "contains",
        "starts with",
        "..",
        "?",
        ":",
        "??",
        "?:",
        "(",
        ")",
        ",",
        "min",
        "count",
        "strlen",
        "nope",
        "isset",
        "now",
        "&",
        "|",
        "^",
        "<<",
        ".",
    ])
}

fn run_validation(el: &ExpressionLanguage, source: &str, schema: &Schema) {
    if let Ok(found) = el.validate(source, schema) {
        for d in &found {
            if let Some(span) = d.span {
                // never out of bounds, always on character boundaries
                let _ = span.slice(source);
                assert!(span.utf16_start <= span.utf16_end);
            }
            assert!(diagnostics::explain(d.code).is_some());
        }
        // parsed trees go through the same path
        if let Ok(parsed) = el.parse(
            source,
            &[],
            IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS,
        ) {
            let again = el.validate_parsed(&parsed, schema).unwrap();
            assert_eq!(again, found, "`{source}`");
        }
    }
}

proptest! {
    #![proptest_config(Config { failure_persistence: None, ..Config::default() })]

    #[test]
    fn arbitrary_text_never_panics(source in "\\PC{0,60}", schema in random_schema()) {
        run_validation(&php(), &source, &schema);
        run_validation(&js(), &source, &schema);
    }

    #[test]
    fn arbitrary_token_soup_never_panics(tokens in prop::collection::vec(token(), 0..24), schema in random_schema()) {
        let source = tokens.join(" ");
        run_validation(&php(), &source, &schema);
        run_validation(&js(), &source, &schema);
    }

    #[test]
    fn open_all_any_schema_has_no_errors_when_evaluation_cannot_fail(
        x in -50i64..50, y in -50i64..50, op in prop::sample::select(vec!["+", "-", "*", "<", ">", "==", "===", "!=", "and", "or", "~"]),
    ) {
        let source = format!("a {op} b");
        let schema = Schema::new().any("a").any("b").closed();
        let mut values = Values::new();
        values.insert("a".into(), Value::Int(x));
        values.insert("b".into(), Value::Int(y));
        for el in [php(), js()] {
            if el.evaluate(source.as_str(), &values).is_ok() {
                prop_assert!(!has_errors(&el.validate(source.as_str(), &schema).unwrap()));
            }
        }
        // with the exact types too
        let exact = Schema::new().integer("a").integer("b").closed();
        for el in [php(), js()] {
            prop_assert!(!has_errors(&el.validate(source.as_str(), &exact).unwrap()));
        }
    }
}
