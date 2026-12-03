//! Static analysis: `ExpressionLanguage::analyze`, `Analysis::of`, spans.
#![allow(clippy::type_complexity)]

use expression_language::analysis::{
    Analysis, Certainty, DynamicKind, DynamicReason, LiteralKind, OperatorKind,
};
use expression_language::{
    Dialect, ExecutionLimits, ExpressionLanguage, Lexer, Node, Parser, Span,
    IGNORE_UNKNOWN_FUNCTIONS, IGNORE_UNKNOWN_VARIABLES,
};

const FLAGS: u32 = IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS;

fn analyze(expression: &str) -> Analysis {
    ExpressionLanguage::new()
        .analyze(expression)
        .unwrap_or_else(|e| panic!("`{expression}`: {e}"))
}

fn analyze_js(expression: &str) -> Analysis {
    ExpressionLanguage::with_dialect(Dialect::Js)
        .analyze(expression)
        .unwrap_or_else(|e| panic!("`{expression}`: {e}"))
}

/// The expressions of the syntax fixtures (see `differential.rs`).
fn corpus() -> Vec<String> {
    let path = format!(
        "{}/tests/fixtures/syntax.expected.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let Ok(text) = std::fs::read_to_string(&path) else {
        let required = std::env::var("EXPRESSION_LANGUAGE_REQUIRE_FIXTURES")
            .is_ok_and(|v| !v.is_empty() && v != "0");
        assert!(!required, "fixture {path} is missing");
        eprintln!("skipping the fixture corpus: {path} not found");
        return Vec::new();
    };
    let cases: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
    cases
        .iter()
        .map(|c| c["expr"].as_str().unwrap().to_owned())
        .collect()
}

/// A corpus that works without fixtures too.
fn extra_corpus() -> Vec<&'static str> {
    vec![
        "a",
        "a ?? b",
        "(a) ?? b",
        "x + a ?? b",
        "a.b ?? c",
        "a ?? b ?? c",
        "a?.b.c ?? d?.e",
        "items[i].price * qty",
        "user.getProfile(x, y).name",
        "{a: 1, (b): c, 'd': [e, f]}",
        "[a, [b, c], {d: e}]",
        "a ? b : c ? d : e",
        "a ?: b",
        "a ? b",
        "f(a)(b)",
        "a and not b or c xor d",
        "-a ** 2 + +b - ~c",
        "a in [1, 2] and b not in {x: y}",
        "a matches '/x/' and b starts with 'p' and c ends with 's' and d contains 'q'",
        "1..10",
        "constant('A') + enum('B::C')",
        "ñ + «x»",
        "a /* comment */ + /* other */ b",
        "(a + b).c[d](e)",
        "a?.[b]?.c(d)",
    ]
}

fn certainty_of(a: &Analysis, name: &str) -> Certainty {
    a.variable(name)
        .unwrap_or_else(|| panic!("no variable {name}"))
        .certainty
}

// ---------------------------------------------------------------- basics

#[test]
fn the_example_of_the_issue() {
    let a = analyze("order.total > threshold && user.active");
    assert_eq!(a.variable_names(), ["order", "threshold", "user"]);
    assert_eq!(a.property_paths(), ["order.total", "user.active"]);
    assert_eq!(a.operator_names(), ["&&", ">"]);
    assert_eq!(a.definite_variables(), ["order", "threshold"]);
    assert_eq!(a.potential_variables(), ["user"]);
    assert_eq!(a.definite_property_paths(), ["order.total"]);
    assert_eq!(a.potential_property_paths(), ["user.active"]);
    assert_eq!(a.properties[0].root, "order");
    assert!(a.functions.is_empty() && a.methods.is_empty());
    assert!(!a.has_dynamic_dependencies());
    assert_eq!(
        a.expression.as_deref(),
        Some("order.total > threshold && user.active")
    );
}

#[test]
fn unknown_variables_and_functions_are_accepted() {
    let a = analyze("nothing_registered(unknown_var) + other(1)");
    assert_eq!(a.function_names(), ["nothing_registered", "other"]);
    assert_eq!(a.variable_names(), ["unknown_var"]);
}

#[test]
fn first_use_order_and_occurrences() {
    let a = analyze("b + a + b + c.d + a");
    assert_eq!(a.variable_names(), ["b", "a", "c"]);
    assert_eq!(a.variable("b").unwrap().count(), 2);
    assert_eq!(a.variable("a").unwrap().spans().len(), 2);
}

#[test]
fn syntax_errors_are_errors() {
    let el = ExpressionLanguage::new();
    assert!(el.analyze("a +").is_err());
    assert!(el.analyze("(a").is_err());
    assert!(el.analyze("a ? b : ").is_err());
}

#[test]
fn limits_apply_but_not_the_policy() {
    use expression_language::policy::AccessPolicy;
    let el = ExpressionLanguage::builder()
        .limits(ExecutionLimits::default().with_max_expression_length(10))
        .build()
        .unwrap();
    assert!(el.analyze("a + b").is_ok());
    assert!(el.analyze("aaaa + bbbb + cccc").is_err());

    let el = ExpressionLanguage::builder()
        .policy(AccessPolicy::allow_all().deny_function("exec"))
        .build()
        .unwrap();
    // the analysis is how a policy refusal can be found out beforehand
    let a = el.analyze("exec(cmd)").unwrap();
    assert_eq!(a.function_names(), ["exec"]);
}

// -------------------------------------------------- definite vs potential

#[test]
fn short_circuit_operators() {
    for op in ["and", "&&", "or", "||"] {
        let a = analyze(&format!("a {op} b.c"));
        assert_eq!(certainty_of(&a, "a"), Certainty::Definite, "{op}");
        assert_eq!(certainty_of(&a, "b"), Certainty::Potential, "{op}");
        assert_eq!(a.potential_property_paths(), ["b.c"], "{op}");
        assert_eq!(a.operators[0].certainty, Certainty::Definite);
    }
}

#[test]
fn xor_and_other_operators_evaluate_both_sides() {
    for op in [
        "xor", "+", "==", "===", "in", "not in", "matches", "contains", "..", "~", "**",
    ] {
        let a = analyze(&format!("a {op} b.c"));
        assert_eq!(certainty_of(&a, "a"), Certainty::Definite, "{op}");
        assert_eq!(certainty_of(&a, "b"), Certainty::Definite, "{op}");
        assert_eq!(a.definite_property_paths(), ["b.c"], "{op}");
    }
}

#[test]
fn ternary_and_elvis() {
    let a = analyze("a ? b : c");
    assert_eq!(a.definite_variables(), ["a"]);
    assert_eq!(a.potential_variables(), ["b", "c"]);
    assert_eq!(a.operators[0].operator, "? :");
    assert_eq!(a.operators[0].kind, OperatorKind::Ternary);

    let a = analyze("a ?: c");
    assert_eq!(a.definite_variables(), ["a"]);
    assert_eq!(a.potential_variables(), ["c"]);
    assert_eq!(a.operators[0].operator, "?:");
    assert_eq!(a.operators[0].kind, OperatorKind::Elvis);

    // a ternary without an else branch
    let a = analyze("a ? b");
    assert_eq!(a.definite_variables(), ["a"]);
    assert_eq!(a.potential_variables(), ["b"]);
}

#[test]
fn null_coalescing() {
    let a = analyze("a ?? b");
    assert_eq!(a.definite_variables(), ["a"]);
    assert_eq!(a.potential_variables(), ["b"]);
    assert!(a.variable("a").unwrap().guarded);
    assert!(!a.variable("b").unwrap().guarded);
    assert_eq!(a.operators[0].kind, OperatorKind::NullCoalesce);

    let a = analyze("a.b.c ?? d.e");
    assert_eq!(a.definite_property_paths(), ["a.b.c"]);
    assert_eq!(a.potential_property_paths(), ["d.e"]);
    assert!(a.properties[0].null_coalesced);
    assert!(!a.properties[1].null_coalesced);
}

#[test]
fn certainty_nests() {
    let a = analyze("a && (b || c.d) ? e : f(g && h)");
    assert_eq!(a.definite_variables(), ["a"]);
    assert_eq!(a.potential_variables(), ["b", "c", "e", "g", "h"]);
    assert_eq!(a.potential_property_paths(), ["c.d"]);
    // `f` is in a branch of the ternary
    assert_eq!(a.functions[0].certainty, Certainty::Potential);

    let a = analyze("f(a && b, c)");
    assert_eq!(a.functions[0].certainty, Certainty::Definite);
    assert_eq!(a.definite_variables(), ["a", "c"]);
    assert_eq!(a.potential_variables(), ["b"]);
}

#[test]
fn a_variable_is_definite_when_one_use_is() {
    let a = analyze("(x && a) + a");
    assert_eq!(a.variable("a").unwrap().certainty, Certainty::Definite);
    let uses: Vec<Certainty> = a
        .variable("a")
        .unwrap()
        .occurrences
        .iter()
        .map(|o| o.certainty)
        .collect();
    assert_eq!(uses, [Certainty::Potential, Certainty::Definite]);

    let a = analyze("(x && a) + (y || a)");
    assert_eq!(a.variable("a").unwrap().certainty, Certainty::Potential);
}

#[test]
fn array_items_and_hash_keys_are_always_evaluated() {
    let a = analyze("[a, {k: b, (c): d}]");
    assert_eq!(a.definite_variables(), ["a", "b", "c", "d"]);
}

// ----------------------------------------------------------- null-safe

#[test]
fn null_safe_chains_are_potential() {
    let a = analyze("a?.b.c");
    assert_eq!(a.definite_variables(), ["a"]);
    assert_eq!(a.property_paths(), ["a.b.c"]);
    assert!(a.properties[0].null_safe);
    assert_eq!(a.properties[0].certainty, Certainty::Potential);

    // the path before the null-safe link is read for sure
    let a = analyze("a.b?.c");
    assert_eq!(a.property_paths(), ["a.b", "a.b.c"]);
    assert_eq!(a.properties[0].certainty, Certainty::Definite);
    assert!(!a.properties[0].null_safe);
    assert_eq!(a.properties[1].certainty, Certainty::Potential);
    assert!(a.properties[1].null_safe);

    // an ordinary chain is definite
    let a = analyze("a.b.c");
    assert_eq!(a.property_paths(), ["a.b.c"]);
    assert_eq!(a.properties[0].certainty, Certainty::Definite);
    assert!(!a.properties[0].null_safe);
}

#[test]
fn null_safe_calls_and_indexes_skip_their_arguments() {
    let a = analyze("a?.b(c)");
    assert_eq!(a.definite_variables(), ["a"]);
    assert_eq!(a.potential_variables(), ["c"]);
    assert_eq!(a.methods[0].certainty, Certainty::Potential);
    assert!(a.methods[0].null_safe);

    let a = analyze("a.b(c)");
    assert_eq!(a.definite_variables(), ["a", "c"]);
    assert_eq!(a.methods[0].certainty, Certainty::Definite);
    assert!(!a.methods[0].null_safe);

    let a = analyze("a?.[k]");
    assert_eq!(a.definite_variables(), ["a"]);
    assert_eq!(a.potential_variables(), ["k"]);
    assert!(a.index_accesses[0].null_safe);

    // the short circuit goes on along the chain
    let a = analyze("a?.b.c(d)");
    assert_eq!(a.potential_variables(), ["d"]);
}

#[test]
fn null_safe_forms_normalise_to_one_path() {
    for e in ["a.b", "(a).b", "a?.b"] {
        assert_eq!(analyze(e).property_paths(), ["a.b"], "{e}");
    }
    let a = analyze("user?.profile?.name");
    assert_eq!(a.property_paths(), ["user.profile", "user.profile.name"]);
    assert!(a.properties.iter().all(|p| p.null_safe));
}

#[test]
fn guarded_variables_follow_the_parser() {
    let el = ExpressionLanguage::new();
    for e in [
        "a ?? b",
        "(a) ?? b",
        "x + a ?? b",
        "a.b ?? c",
        "a ?? b ?? c",
        "a + (a ?? 1)",
        "(a ?? 1) + a",
        "a ?? a",
    ] {
        let analysis = el.analyze(e).unwrap();
        let (_, variables) = Parser::default()
            .parse_with_variables(Lexer::new().tokenize(e).unwrap(), &[], FLAGS)
            .unwrap();
        for v in &analysis.variables {
            assert_eq!(v.guarded, variables[&v.name].is_none(), "{e}: {}", v.name);
        }
    }
    // `Analysis::of` reads it from the tree
    let parsed = el.parse("a ?? b", &[], FLAGS).unwrap();
    let of = Analysis::of(parsed.nodes());
    assert!(of.variables[0].guarded && !of.variables[1].guarded);
}

// ------------------------------------------------------------- methods

#[test]
fn method_calls_with_a_static_receiver() {
    let a = analyze("user.getName()");
    assert_eq!(a.variable_names(), ["user"]);
    assert!(a.properties.is_empty());
    assert_eq!(a.methods.len(), 1);
    assert_eq!(a.methods[0].name, "getName");
    assert_eq!(a.methods[0].receiver.as_deref(), Some("user"));
    assert!(a.dynamic_dependencies.is_empty());

    let a = analyze("order.customer.address.format('x') + order.customer.getName()");
    assert_eq!(
        a.property_paths(),
        ["order.customer.address", "order.customer"]
    );
    assert_eq!(
        a.methods[0].receiver.as_deref(),
        Some("order.customer.address")
    );
    assert_eq!(a.methods[1].receiver.as_deref(), Some("order.customer"));
    assert_eq!(a.method_names(), ["format", "getName"]);

    let a = analyze("items[0].total() + items[i].total()");
    let receivers: Vec<_> = a
        .methods
        .iter()
        .map(|m| m.receiver.clone().unwrap())
        .collect();
    assert_eq!(receivers, ["items[0]", "items[]"]);
}

#[test]
fn the_same_method_on_one_receiver_is_one_entry() {
    let a = analyze("u.f() + u.f(1) + v.f()");
    assert_eq!(a.methods.len(), 2);
    assert_eq!(a.methods[0].count(), 2);
    assert_eq!(a.methods[1].receiver.as_deref(), Some("v"));
}

#[test]
fn a_call_on_an_expression_is_dynamic() {
    let a = analyze("make().run()");
    assert_eq!(a.methods[0].receiver, None);
    assert_eq!(a.function_names(), ["make"]);
    let d = &a.dynamic_dependencies[0];
    assert_eq!(
        (d.kind, d.reason),
        (DynamicKind::Method, DynamicReason::ExpressionReceiver)
    );
    assert_eq!(d.expression, "make().run()");
}

#[test]
fn a_property_of_a_call_result_is_dynamic() {
    let a = analyze("user.getProfile().name");
    assert_eq!(a.methods[0].receiver.as_deref(), Some("user"));
    assert!(a.properties.is_empty());
    assert_eq!(a.dynamic_dependencies.len(), 1);
    let d = &a.dynamic_dependencies[0];
    assert_eq!(
        (d.kind, d.reason),
        (DynamicKind::Property, DynamicReason::ExpressionReceiver)
    );
    assert_eq!(d.expression, "user.getProfile().name");
}

// ------------------------------------------------------------ indexing

#[test]
fn index_accesses() {
    let a = analyze("items[0].price + data['name'] + rows[-1]");
    assert_eq!(
        a.property_paths(),
        ["items[0].price", "data[\"name\"]", "rows[-1]"]
    );
    assert!(a.dynamic_dependencies.is_empty());
    let keys: Vec<_> = a
        .index_accesses
        .iter()
        .map(|i| (i.base.clone(), i.key.clone()))
        .collect();
    assert_eq!(
        keys,
        [
            (Some("items".to_owned()), Some("0".to_owned())),
            (Some("data".to_owned()), Some("\"name\"".to_owned())),
            (Some("rows".to_owned()), Some("-1".to_owned())),
        ]
    );
}

#[test]
fn a_computed_key_is_a_dynamic_dependency() {
    let a = analyze("items[i].price");
    assert_eq!(a.variable_names(), ["items", "i"]);
    assert_eq!(a.property_paths(), ["items[].price"]);
    assert_eq!(a.dynamic_dependencies.len(), 1);
    let d = &a.dynamic_dependencies[0];
    assert_eq!(d.kind, DynamicKind::Index);
    assert_eq!(d.reason, DynamicReason::NonLiteralKey);
    assert_eq!(d.expression, "items[i]");
    assert_eq!(a.index_accesses[0].key, None);
    assert_eq!(a.index_accesses[0].base.as_deref(), Some("items"));

    // a key computed from a literal is still not a literal key
    let a = analyze("items[1 + 1]");
    assert_eq!(a.dynamic_dependencies.len(), 1);
}

#[test]
fn an_access_on_an_expression_is_dynamic() {
    let a = analyze("(a + b).c");
    assert_eq!(a.variable_names(), ["a", "b"]);
    assert!(a.properties.is_empty());
    let d = &a.dynamic_dependencies[0];
    assert_eq!(d.kind, DynamicKind::Property);
    assert_eq!(d.reason, DynamicReason::ExpressionReceiver);
    assert_eq!(d.expression, "(a + b).c");

    let a = analyze("(x ? y : z)[0]");
    assert_eq!(a.dynamic_dependencies[0].kind, DynamicKind::Index);
    assert_eq!(a.index_accesses[0].base, None);

    // a literal receiver is not a variable path either
    let a = analyze("[1, 2, 3][0]");
    assert_eq!(a.dynamic_dependencies.len(), 1);
}

#[test]
fn dynamic_dependencies_carry_certainty_and_spans() {
    let source = "ok && f(x).y";
    let a = analyze(source);
    let d = &a.dynamic_dependencies[0];
    assert_eq!(d.certainty, Certainty::Potential);
    assert_eq!(d.span.unwrap().slice(source), "f(x).y");
}

// --------------------------------------------- functions, literals, ...

#[test]
fn functions_and_constant_references() {
    let a = analyze("min(a, max(b, 2)) + constant('PHP_INT_MAX') + enum('Suit::Hearts')");
    assert_eq!(a.function_names(), ["min", "max", "constant", "enum"]);
    let refs: Vec<_> = a
        .constant_references
        .iter()
        .map(|c| (c.function.as_str(), c.name.as_str()))
        .collect();
    assert_eq!(
        refs,
        [("constant", "PHP_INT_MAX"), ("enum", "Suit::Hearts")]
    );
    // a computed name is not a reference
    assert!(analyze("constant(name)").constant_references.is_empty());
}

#[test]
fn literals_and_array_counts() {
    let a =
        analyze("status in ['new', 'open'] and n > 10 and r < 1.5 and ok == true and x == null");
    assert_eq!(a.string_literals(), ["new", "open"]);
    let kinds: Vec<_> = a
        .literals
        .iter()
        .map(|l| (l.kind, l.value.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            (LiteralKind::String, "new"),
            (LiteralKind::String, "open"),
            (LiteralKind::Int, "10"),
            (LiteralKind::Float, "1.5"),
            (LiteralKind::Bool, "true"),
            (LiteralKind::Null, "null"),
        ]
    );
    // the implicit keys of the list are not literals
    assert_eq!((a.array_literals, a.hash_literals), (1, 0));

    let a = analyze("[[1, 2], {a: 1}, {b: [3]}, []]");
    assert_eq!((a.array_literals, a.hash_literals), (4, 2));
    // names of properties and methods are not literals
    let a = analyze("a.b + c.d()");
    assert!(a.literals.is_empty());
}

#[test]
fn repeated_literals_are_one_entry_with_every_use() {
    let a = analyze("a == 'x' || b == 'x' && c == 'x'");
    assert_eq!(a.literals.len(), 1);
    assert_eq!(a.literals[0].count(), 3);
    assert_eq!(a.literals[0].certainty, Certainty::Definite);
}

#[test]
fn operators() {
    let a = analyze("-a + b * -c not in d and not e");
    let ops: Vec<_> = a
        .operators
        .iter()
        .map(|o| (o.operator.as_str(), o.kind))
        .collect();
    assert_eq!(
        ops,
        [
            ("and", OperatorKind::Binary),
            ("not in", OperatorKind::Binary),
            ("+", OperatorKind::Binary),
            ("-", OperatorKind::Unary),
            ("*", OperatorKind::Binary),
            ("not", OperatorKind::Unary),
        ]
    );
    // `-` is a unary and a binary operator: two entries
    let a = analyze("-a - b - c");
    assert_eq!(a.operators.len(), 2);
    assert_eq!(
        a.operators
            .iter()
            .find(|o| o.kind == OperatorKind::Binary)
            .unwrap()
            .count(),
        2
    );
}

// --------------------------------------------------------------- metrics

#[test]
fn node_count_and_depth() {
    for (e, nodes, depth) in [
        ("a", 1, 1),
        ("1 + 2 * 3", 5, 3),
        ("f(a, b)", 3, 2),
        ("a.b(c)", 4, 2),
        ("a ?: b", 3, 2),
        ("a ? b : c", 4, 2),
        ("[1, 2]", 5, 2),
        ("order.total > threshold && user.active", 9, 4),
        ("-(-(-a))", 4, 4),
    ] {
        let a = analyze(e);
        assert_eq!((a.node_count, a.depth), (nodes, depth), "{e}");
        let parsed = ExpressionLanguage::new().parse(e, &[], FLAGS).unwrap();
        assert_eq!(parsed.nodes().node_count(), nodes, "{e}");
        assert_eq!(parsed.nodes().depth(), depth, "{e}");
    }
}

#[test]
fn complexity_follows_the_documented_formula() {
    // nodes + depth + 2 per call + 3 per method + 2 per branch + 5 per `matches` + 3 per `..`
    for (e, expected) in [
        ("1 + 2", 3 + 2),
        ("a && b.c", 5 + 3 + 2),
        ("a.m()", 3 + 2 + 3),
        ("min(a, b) matches 'x'", 5 + 3 + 2 + 5),
        ("1..10", 3 + 2 + 3),
        ("a ? b : c", 4 + 2 + 2),
        ("a ?: b", 3 + 2 + 2),
        ("a ?? b", 3 + 2 + 2),
        ("a xor b", 3 + 2),
        ("f(g(1))", 3 + 3 + 2 * 2),
    ] {
        assert_eq!(analyze(e).complexity, expected, "{e}");
    }
}

#[test]
fn heavier_expressions_score_higher() {
    assert!(analyze("a").complexity < analyze("a + b").complexity);
    assert!(analyze("a + b").complexity < analyze("f(a) + g(b) ? x.m() : y").complexity);
}

// ---------------------------------------------------------------- dialects

#[test]
fn the_javascript_dialect() {
    let a = analyze_js("order.total > threshold && user.active");
    assert_eq!(a.variable_names(), ["order", "threshold", "user"]);
    assert_eq!(a.definite_property_paths(), ["order.total"]);
    assert_eq!(a.potential_property_paths(), ["user.active"]);

    let a = analyze_js("a ? b : c");
    assert_eq!(a.potential_variables(), ["b", "c"]);
    let a = analyze_js("a ?? b.c");
    assert_eq!(a.potential_property_paths(), ["b.c"]);
    let a = analyze_js("a?.b(c) || d");
    assert_eq!(a.potential_variables(), ["c", "d"]);

    // `xor` evaluates both sides in both dialects
    let a = analyze_js("a xor b");
    assert_eq!(a.definite_variables(), ["a", "b"]);

    // JS-only builtins and `===`
    let a = analyze_js("isset(a.b) && now() > t && a === 'x'");
    assert_eq!(a.function_names(), ["isset", "now"]);
    assert_eq!(a.potential_variables(), ["t"]);
    assert_eq!(a.string_literals(), ["x"]);
}

#[test]
fn the_dialect_decides_how_the_source_is_read() {
    // `\d` is an escape in PHP (it reads `d`) and two characters in JS
    let php = ExpressionLanguage::new()
        .analyze(r"a matches '/\d+/'")
        .unwrap();
    assert_eq!(php.string_literals(), ["/d+/"]);
    let js = analyze_js(r"a matches '/\d+/'");
    assert_eq!(js.string_literals(), [r"/\d+/"]);
    // hashes and dots in the JS dialect
    let a = analyze_js("{a: x, b: y.z}");
    assert_eq!(a.hash_literals, 1);
    assert_eq!(a.property_paths(), ["y.z"]);
}

// -------------------------------------------------------------------- spans

fn slices(source: &str, spans: Vec<Span>) -> Vec<&str> {
    spans.iter().map(|s| s.slice(source)).collect()
}

#[test]
fn spans_slice_the_source() {
    let source = "order.total > threshold && user.active";
    let a = analyze(source);
    assert_eq!(
        slices(source, a.variable("order").unwrap().spans()),
        ["order"]
    );
    assert_eq!(
        slices(source, a.variable("threshold").unwrap().spans()),
        ["threshold"]
    );
    assert_eq!(slices(source, a.properties[0].spans()), ["order.total"]);
    assert_eq!(slices(source, a.properties[1].spans()), ["user.active"]);
    let ops: Vec<_> = a
        .operators
        .iter()
        .flat_map(|o| slices(source, o.spans()))
        .collect();
    assert_eq!(ops, ["&&", ">"]);
    // the whole offsets, byte = UTF-16 here
    let s = a.properties[1].occurrences[0].span.unwrap();
    assert_eq!(
        (s.start, s.end, s.utf16_start, s.utf16_end),
        (27, 38, 27, 38)
    );
}

#[test]
fn spans_of_functions_methods_and_multiword_operators() {
    let source = "min(a, b) + user.getName('x') + (c not in d ? 1 : 2) + e?.f";
    let a = analyze(source);
    assert_eq!(slices(source, a.functions[0].spans()), ["min"]);
    assert_eq!(slices(source, a.methods[0].spans()), ["getName"]);
    let find = |op: &str| {
        a.operators
            .iter()
            .find(|o| o.operator == op)
            .map(|o| slices(source, o.spans()))
            .unwrap()
    };
    assert_eq!(find("not in"), ["not in"]);
    assert_eq!(find("? :"), ["?"]);
    assert_eq!(find("+"), ["+", "+", "+"]);
    assert_eq!(slices(source, a.properties[0].spans()), ["e?.f"]);
}

#[test]
fn spans_in_non_ascii_sources() {
    // the emoji is 4 bytes and 2 UTF-16 units, `é` 2 bytes and 1 unit
    let source = "'😀é' ~ user.name";
    let a = analyze(source);
    let user = a.variable("user").unwrap().occurrences[0].span.unwrap();
    assert_eq!(user.slice(source), "user");
    assert_eq!((user.start, user.end), (11, 15));
    // 1 (quote) + 2 + 1 + 1 (quote) + 1 + 1 (~) + 1 = 8
    assert_eq!((user.utf16_start, user.utf16_end), (8, 12));
    let path = a.properties[0].occurrences[0].span.unwrap();
    assert_eq!(path.slice(source), "user.name");
    assert_eq!((path.utf16_start, path.utf16_end), (8, 17));
    // every span converts the same way a char count does
    for span in [user, path] {
        assert_eq!(
            source[..span.start].encode_utf16().count(),
            span.utf16_start
        );
        assert_eq!(source[..span.end].encode_utf16().count(), span.utf16_end);
    }
    let op = a.operators[0].occurrences[0].span.unwrap();
    assert_eq!(op.slice(source), "~");
    let lit = a.literals[0].occurrences[0].span.unwrap();
    assert_eq!(lit.slice(source), "'😀é'");
    assert_eq!(
        (lit.start, lit.end, lit.utf16_start, lit.utf16_end),
        (0, 8, 0, 5)
    );
}

#[test]
fn spans_in_non_ascii_names_and_the_js_dialect() {
    for source in ["ñandú.total > limit", "é + ü.x"] {
        for a in [analyze(source), analyze_js(source)] {
            for v in &a.variables {
                for o in &v.occurrences {
                    let s = o.span.unwrap();
                    assert_eq!(s.slice(source), v.name, "{source}");
                    assert_eq!(source[..s.start].encode_utf16().count(), s.utf16_start);
                    assert_eq!(source[..s.end].encode_utf16().count(), s.utf16_end);
                }
            }
        }
    }
    let source = "'💡' + a";
    let a = analyze_js(source);
    let s = a.variable("a").unwrap().occurrences[0].span.unwrap();
    // the emoji is 4 bytes and 2 units: 1 + 4 + 1 + 3 = 9 bytes, 1 + 2 + 1 + 3 = 7 units
    assert_eq!((s.start, s.utf16_start), (9, 7));
}

#[test]
fn newlines_and_comments_do_not_move_spans() {
    let source = "a\n  && /* note */\tb.c";
    let a = analyze(source);
    assert_eq!(slices(source, a.variable("b").unwrap().spans()), ["b"]);
    assert_eq!(slices(source, a.properties[0].spans()), ["b.c"]);
    assert_eq!(slices(source, a.operators[0].spans()), ["&&"]);
}

#[test]
fn an_analysis_of_a_tree_or_a_parsed_expression_has_no_spans() {
    let el = ExpressionLanguage::new();
    let parsed = el.parse("a.b + c", &[], FLAGS).unwrap();
    let from_tree = Analysis::of(parsed.nodes());
    assert!(from_tree.variables[0].occurrences[0].span.is_none());
    assert_eq!(from_tree.property_paths(), ["a.b"]);
    assert_eq!(from_tree.expression, None);

    let from_parsed = el.analyze(parsed.clone()).unwrap();
    assert!(from_parsed.variables[0].occurrences[0].span.is_none());
    assert_eq!(from_parsed.expression.as_deref(), Some("a.b + c"));
    assert_eq!(from_parsed.property_paths(), ["a.b"]);
}

// the span table of the parser

fn parse_spans(source: &str, dialect: Dialect) -> (Node, expression_language::SpanMap) {
    let stream = Lexer::with_dialect(dialect)
        .tokenize_with_spans(source)
        .unwrap();
    Parser::default()
        .with_dialect(dialect)
        .parse_with_spans(stream, &[], FLAGS)
        .unwrap()
}

#[test]
fn every_node_gets_a_span_and_children_stay_inside_their_parent() {
    let corpus: Vec<String> = corpus()
        .into_iter()
        .chain(extra_corpus().into_iter().map(String::from))
        .collect();
    let mut checked = 0;
    for dialect in [Dialect::Php, Dialect::Js] {
        for source in &corpus {
            let Ok(stream) = Lexer::with_dialect(dialect).tokenize_with_spans(source) else {
                continue;
            };
            let Ok((node, spans)) =
                Parser::default()
                    .with_dialect(dialect)
                    .parse_with_spans(stream, &[], FLAGS)
            else {
                continue;
            };
            checked += 1;
            assert_eq!(spans.len(), node.node_count(), "{source}");
            let nodes = node.pre_order();
            // the parent of each node, by pre-order index
            let mut parents = vec![None; nodes.len()];
            node.walk(|_, cx| {
                parents[cx.index] = cx.parent;
                expression_language::visitor::Flow::Continue
            });
            for (i, parent) in parents.iter().enumerate() {
                let span = spans.get(i).unwrap();
                assert!(span.end <= source.len(), "{source}");
                assert_eq!(
                    source[..span.start].encode_utf16().count(),
                    span.utf16_start
                );
                assert_eq!(source[..span.end].encode_utf16().count(), span.utf16_end);
                if let Some(p) = parent {
                    assert!(
                        spans.get(*p).unwrap().contains(&span),
                        "`{source}`: node {i} {span:?} not in node {p}"
                    );
                }
            }
        }
    }
    assert!(checked > 20, "the corpus is too small: {checked}");
}

/// Each node (but the names of properties, the keys written as names and the
/// nodes that are not in the source) is itself a valid expression: parsing
/// the text of its span gives back the same node.
#[test]
fn the_text_of_a_span_parses_back_to_the_node() {
    let corpus: Vec<String> = corpus()
        .into_iter()
        .chain(extra_corpus().into_iter().map(String::from))
        .collect();
    let mut compared = 0;
    for dialect in [Dialect::Php, Dialect::Js] {
        for source in &corpus {
            let Ok(stream) = Lexer::with_dialect(dialect).tokenize_with_spans(source) else {
                continue;
            };
            let parser = Parser::default().with_dialect(dialect);
            let Ok((root, spans)) = parser.parse_with_spans(stream, &[], FLAGS) else {
                continue;
            };
            let mut skip = std::collections::HashSet::new();
            root.walk(|node, cx| {
                match node {
                    // the names of the attributes, written as names
                    Node::GetAttr(g) if g.kind != expression_language::GetAttrType::Array => {
                        skip.insert(cx.index + 1 + g.node.node_count());
                    }
                    _ => {}
                }
                expression_language::visitor::Flow::Continue
            });
            for (i, (node, span)) in spans.annotate(&root).into_iter().enumerate() {
                if skip.contains(&i) || span.is_empty() {
                    continue;
                }
                let text = span.slice(source);
                // constants may be written as a bare name (`{a: 1}`)
                if matches!(node, Node::Constant(_))
                    && !text.starts_with(['\'', '"'])
                    && !text.starts_with(|c: char| c.is_ascii_digit() || c == '.')
                    && !matches!(text, "true" | "false" | "null" | "TRUE" | "FALSE" | "NULL")
                {
                    continue;
                }
                let Ok(stream) = Lexer::with_dialect(dialect).tokenize(text) else {
                    panic!("`{source}`: the span `{text}` does not tokenize");
                };
                let reparsed = parser.parse(stream, &[], FLAGS).unwrap_or_else(|e| {
                    panic!("`{source}`: the span `{text}` does not parse: {e}")
                });
                assert_eq!(
                    reparsed.dump_with(dialect),
                    node.dump_with(dialect),
                    "`{source}` node {i}, span `{text}`"
                );
                compared += 1;
            }
        }
    }
    assert!(compared > 100, "{compared}");
}

#[test]
fn spans_of_the_nodes_of_a_small_expression() {
    let source = "(a + b) * f(c, 'd').e ?? [x, y]";
    let (root, spans) = parse_spans(source, Dialect::Php);
    let got: Vec<&str> = spans
        .annotate(&root)
        .into_iter()
        .map(|(_, s)| s.slice(source))
        .collect();
    // the parentheses belong to the `*` that swallows them, not to `a + b`;
    // the implicit keys of `[x, y]` are empty
    assert_eq!(
        got,
        [
            source,
            "(a + b) * f(c, 'd').e",
            "a + b",
            "a",
            "b",
            "f(c, 'd').e",
            "f(c, 'd')",
            "c",
            "'d'",
            "e",
            "[x, y]",
            "",
            "x",
            "",
            "y",
        ]
    );
    // the implicit keys sit at the start of their value
    assert_eq!(spans.get(11).unwrap().start, source.find('x').unwrap());
    assert_eq!(spans.get(13).unwrap().start, source.find('y').unwrap());
    assert!(spans.get(11).unwrap().is_empty());
    // the parenthesised expression on its own does not include them
    let (_, spans) = parse_spans("(a + b)", Dialect::Php);
    assert_eq!(spans.get(0).unwrap().slice("(a + b)"), "a + b");
    // `a ? b` has an implicit `null` after `b`
    let (root, spans) = parse_spans("a ? b", Dialect::Php);
    assert_eq!(root.node_count(), 4);
    let implicit = spans.get(3).unwrap();
    assert!(implicit.is_empty());
    assert_eq!(implicit.start, 5);
}

#[test]
fn heads_name_the_operator_of_a_node() {
    let source = "a + f(b)[c] ?? -d ? e : g?.h";
    let (root, spans) = parse_spans(source, Dialect::Php);
    let heads: Vec<(String, Option<&str>)> = root
        .pre_order()
        .iter()
        .enumerate()
        .filter_map(|(i, n)| match n {
            Node::Constant(_) | Node::Name(_) => None,
            n => Some((
                n.dump().chars().take(12).collect(),
                spans.head(i).map(|h| h.slice(source)),
            )),
        })
        .collect();
    let operators: Vec<&str> = heads.iter().filter_map(|(_, h)| *h).collect();
    // the null coalescing is the root: `a + f(b)[c] ?? (-d ? e : g?.h)`
    assert_eq!(operators, ["??", "+", "[", "f", "?", "-", "?."]);
    assert_eq!(heads.len(), operators.len());
}

#[test]
fn parse_with_spans_needs_a_stream_with_ranges() {
    let stream = Lexer::new().tokenize("a + b").unwrap();
    let err = Parser::default()
        .parse_with_spans(stream, &[], FLAGS)
        .unwrap_err();
    assert!(err.to_string().contains("tokenize_with_spans"), "{err}");
}

#[test]
fn spans_do_not_change_the_tree() {
    let parser = Parser::default();
    for source in corpus().iter().map(String::as_str).chain(extra_corpus()) {
        let plain = Lexer::new()
            .tokenize(source)
            .and_then(|tokens| parser.parse(tokens, &[], FLAGS));
        let spanned = Lexer::new()
            .tokenize_with_spans(source)
            .and_then(|tokens| parser.parse_with_spans(tokens, &[], FLAGS));
        match (plain, spanned) {
            (Ok(p), Ok((s, _))) => assert_eq!(p.tree(), s.tree(), "{source}"),
            (Err(p), Err(s)) => assert_eq!(p.to_string(), s.to_string(), "{source}"),
            (p, s) => panic!("`{source}`: {p:?} / {s:?}"),
        }
    }
}

#[test]
fn token_ranges() {
    let stream = Lexer::new()
        .tokenize_with_spans("ab + 'c d' /* x */ ?? é")
        .unwrap();
    let ranges = stream.token_ranges().unwrap();
    let texts: Vec<&str> = ranges
        .iter()
        .map(|&(s, e)| &stream.expression()[s..e])
        .collect();
    assert_eq!(texts, ["ab", "+", "'c d'", "??", "é", ""]);
    assert!(Lexer::new().tokenize("a").unwrap().token_ranges().is_none());
}

// ----------------------------------------------------- differential: variables

#[test]
fn the_variables_equal_those_of_parse_with_variables() {
    let corpus: Vec<String> = corpus()
        .into_iter()
        .chain(extra_corpus().into_iter().map(String::from))
        .collect();
    let mut compared = 0;
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = ExpressionLanguage::with_dialect(dialect);
        for source in &corpus {
            let expected = Lexer::with_dialect(dialect)
                .tokenize(source)
                .and_then(|tokens| {
                    Parser::default()
                        .with_dialect(dialect)
                        .parse_with_variables(tokens, &[], FLAGS)
                });
            match (el.analyze(source.as_str()), expected) {
                (Ok(a), Ok((node, variables))) => {
                    compared += 1;
                    let keys: Vec<&str> = variables.keys().map(String::as_str).collect();
                    // same names, same order, same guards
                    assert_eq!(a.variable_names(), keys, "{source}");
                    for v in &a.variables {
                        assert_eq!(
                            v.guarded,
                            variables[&v.name].is_none(),
                            "{source}: {}",
                            v.name
                        );
                    }
                    // the analysis of the tree alone finds the same names
                    let of = Analysis::of(&node);
                    assert_eq!(of.variable_names(), keys, "{source}");
                    assert_eq!(of.node_count, a.node_count);
                }
                (Err(_), Err(_)) => {}
                (a, e) => panic!("`{source}`: analyze {a:?}, parse {e:?}"),
            }
        }
    }
    assert!(compared > 20, "{compared}");
}

#[test]
fn analysis_of_a_tree_equals_the_analysis_of_the_source_but_for_spans() {
    let el = ExpressionLanguage::new();
    for source in corpus().iter().map(String::as_str).chain(extra_corpus()) {
        let Ok(full) = el.analyze(source) else {
            continue;
        };
        let parsed = el.parse(source, &[], FLAGS).unwrap();
        let mut bare = Analysis::of(parsed.nodes());
        bare.expression = full.expression.clone();
        // erase the spans and the guards (the parser's idea of them differs on edge cases)
        let mut full = full;
        for v in full.variables.iter_mut().chain(bare.variables.iter_mut()) {
            v.guarded = false;
            v.occurrences.iter_mut().for_each(|o| o.span = None);
        }
        macro_rules! erase {
            ($($field:ident),*) => {$(
                for entry in full.$field.iter_mut().chain(bare.$field.iter_mut()) {
                    entry.occurrences.iter_mut().for_each(|o| o.span = None);
                }
            )*};
        }
        erase!(properties, functions, methods, operators, literals);
        for c in full
            .constant_references
            .iter_mut()
            .chain(bare.constant_references.iter_mut())
        {
            c.span = None;
        }
        for c in full
            .index_accesses
            .iter_mut()
            .chain(bare.index_accesses.iter_mut())
        {
            c.span = None;
        }
        for c in full
            .dynamic_dependencies
            .iter_mut()
            .chain(bare.dynamic_dependencies.iter_mut())
        {
            c.span = None;
        }
        assert_eq!(full, bare, "{source}");
    }
}

// -------------------------------------------------------------- display, serde

#[test]
fn report_and_display() {
    let a = analyze("a && b.c");
    assert_eq!(
        a.to_string(),
        "Expression: a && b.c\n\
         Variables: a (definite), b (potential)\n\
         Properties: b.c (potential)\n\
         Operators: && (binary, definite)\n\
         Metrics: 5 nodes, depth 3, complexity 10"
    );
    assert_eq!(a.to_string(), a.report());

    let a = analyze("user?.getName(1) ?? x['k']");
    let report = a.report();
    assert!(
        report.contains("Methods: user.getName (potential)"),
        "{report}"
    );
    assert!(
        report.contains("Literals: 1 (potential), \"k\" (potential)"),
        "{report}"
    );
    assert!(!report.contains("Dynamic:"), "{report}");
    assert!(
        report.contains("Properties: x[\"k\"] (potential)"),
        "{report}"
    );
    let report = analyze("a?.b ?? 1").report();
    assert!(
        report.contains("Properties: a.b (potential, null-safe, guarded by ??)"),
        "{report}"
    );

    let a = analyze("[a][i] + {k: 1}");
    assert!(a.report().contains("Arrays: 1 lists, 1 hashes"));
    assert!(
        a.report().contains("Dynamic: [a][i] (definite)"),
        "{}",
        a.report()
    );
}

#[cfg(feature = "serde")]
mod json {
    use super::*;

    #[test]
    fn analysis_round_trips() {
        for source in corpus().iter().map(String::as_str).chain(extra_corpus()) {
            let Ok(a) = ExpressionLanguage::new().analyze(source) else {
                continue;
            };
            let json = serde_json::to_string(&a).unwrap();
            let back: Analysis = serde_json::from_str(&json).unwrap();
            assert_eq!(back, a, "{source}");
        }
    }

    #[test]
    fn the_documented_shape() {
        let a = analyze("a && b.c");
        let v = serde_json::to_value(&a).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            [
                "array_literals",
                "complexity",
                "constant_references",
                "depth",
                "dynamic_dependencies",
                "expression",
                "functions",
                "hash_literals",
                "index_accesses",
                "literals",
                "methods",
                "node_count",
                "operators",
                "properties",
                "variables",
            ]
        );
        assert_eq!(v["expression"], "a && b.c");
        assert_eq!(v["variables"][0]["name"], "a");
        assert_eq!(v["variables"][0]["guarded"], false);
        assert_eq!(v["variables"][0]["certainty"], "definite");
        assert_eq!(v["variables"][1]["certainty"], "potential");
        assert_eq!(
            v["variables"][1]["occurrences"][0],
            serde_json::json!({
                "certainty": "potential",
                "span": {"start": 5, "end": 6, "utf16_start": 5, "utf16_end": 6}
            })
        );
        assert_eq!(
            v["properties"][0],
            serde_json::json!({
                "path": "b.c", "root": "b", "null_safe": false, "null_coalesced": false,
                "certainty": "potential",
                "occurrences": [{"certainty": "potential",
                    "span": {"start": 5, "end": 8, "utf16_start": 5, "utf16_end": 8}}]
            })
        );
        assert_eq!(v["operators"][0]["operator"], "&&");
        assert_eq!(v["operators"][0]["kind"], "binary");
        assert_eq!(
            (v["node_count"].clone(), v["depth"].clone()),
            (5.into(), 3.into())
        );

        let a = analyze("x ?? items[i].m(1)");
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(v["dynamic_dependencies"][0]["kind"], "index");
        assert_eq!(v["dynamic_dependencies"][0]["reason"], "non_literal_key");
        assert_eq!(v["literals"][0]["kind"], "int");
        assert_eq!(v["operators"][0]["kind"], "null_coalesce");
        assert_eq!(v["methods"][0]["receiver"], "items[]");
    }

    #[test]
    fn spans_are_left_out_when_unknown() {
        let parsed = ExpressionLanguage::new()
            .parse("a + b", &[], FLAGS)
            .unwrap();
        let v = serde_json::to_value(Analysis::of(parsed.nodes())).unwrap();
        assert_eq!(
            v["variables"][0]["occurrences"][0],
            serde_json::json!({"certainty": "definite"})
        );
        assert!(v.get("expression").is_none());
        // and they are optional when reading
        let back: Analysis = serde_json::from_value(v).unwrap();
        assert!(back.variables[0].occurrences[0].span.is_none());
    }

    #[test]
    fn a_span_is_json() {
        let span = Span::from_bytes("é + a", 5, 6);
        let v = serde_json::to_value(span).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"start": 5, "end": 6, "utf16_start": 4, "utf16_end": 5})
        );
    }
}
