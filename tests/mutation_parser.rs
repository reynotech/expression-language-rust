//! Survivors of `cargo mutants --file src/parser.rs`.

use expression_language::*;

fn instance(dialect: Dialect) -> ExpressionLanguage {
    let mut el = ExpressionLanguage::new();
    el.set_dialect(dialect).unwrap();
    el
}

/// The JavaScript dialect reports a missing token with the caller's message,
/// then the position and a suggestion, like the TypeScript port.
#[test]
fn javascript_expectation_errors_carry_message_and_suggestion() {
    let el = instance(Dialect::Js);
    for (source, message, position) in [
        ("max(1 2)", "Arguments must be separated by a comma.", 7),
        ("[1 2]", "An array element must be followed by a comma.", 4),
        (
            "{a: 1 b: 2}",
            "A hash value must be followed by a comma.",
            7,
        ),
    ] {
        let error = el.parse(source, &[], 0).unwrap_err().to_string();
        assert_eq!(
            error,
            format!("{message}  around position {position} for expression `{source}`. Did you mean \",\"?"),
        );
    }
}

/// Operators spelled like names are valid member names.
#[test]
fn operator_words_are_member_names() {
    for dialect in [Dialect::Php, Dialect::Js] {
        let el = instance(dialect);
        for source in [
            "a.not",
            "a.matches",
            "a.in",
            "a.contains(1)",
            "a?.not",
            "a._x",
            "a.\u{e9}",
        ] {
            let parsed = el
                .parse(source, &["a".into()], 0)
                .unwrap_or_else(|e| panic!("{dialect:?} {source}: {e}"));
            assert_eq!(parsed.nodes().dump(), source);
        }
        assert!(el.parse("a.+", &["a".into()], 0).is_err(), "{dialect:?}");
    }
}

/// (source, smallest `max_ast_depth` that parses it in PHP, in JavaScript).
/// The values are this implementation's own: they pin the accounting of the
/// recursion and tree depth, so that a refactor of the parser keeps them.
const DEPTHS: [(&str, usize, usize); 26] = [
    ("1", 1, 1),
    ("-1", 2, 2),
    ("(1)", 2, 2),
    ("1 + 2", 3, 3),
    ("1 + 2 + 3", 4, 4),
    ("2 ** 3 ** 4", 5, 3),
    ("a ? b : c", 3, 3),
    ("a ?: b", 3, 3),
    ("a ? b", 3, 3),
    ("a ?? b ?? c", 5, 5),
    ("f(1)", 3, 3),
    ("f(f(1))", 5, 5),
    ("a.b", 2, 2),
    ("a.b.c", 3, 3),
    ("a.b(1)", 3, 3),
    ("a.b(f(1))", 5, 5),
    ("a[0]", 3, 3),
    ("a[0][1]", 4, 4),
    ("a?.[0]", 3, 3),
    ("[1]", 2, 2),
    ("[[1]]", 3, 3),
    ("{k: [1]}", 3, 3),
    ("not not a", 3, 3),
    ("a ? (b ? 1 : 2) : 3", 6, 6),
    ("1 + f(a.b[c ?? 1])", 9, 9),
    ("f(1 + 2) * 3", 5, 5),
];

#[test]
fn the_depth_limit_is_inclusive_for_every_shape() {
    let names = ["a".into(), "b".into(), "c".into()];
    for dialect in [Dialect::Php, Dialect::Js] {
        for (source, php, js) in DEPTHS {
            let needed = if dialect == Dialect::Js { js } else { php };
            for (cap, accepted) in [(needed, true), (needed - 1, false)] {
                let mut el = instance(dialect);
                el.set_limits(ExecutionLimits::default().with_max_ast_depth(cap))
                    .unwrap();
                el.register("f", |_| String::new(), |_, a| Ok(a[0].clone()))
                    .unwrap();
                let result = el.parse(source, &names, 0);
                assert_eq!(
                    result.is_ok(),
                    accepted,
                    "{dialect:?} {source} at depth {cap}: {:?}",
                    result.err()
                );
            }
        }
    }
}

#[test]
fn a_parser_reports_its_dialect() {
    for dialect in [Dialect::Php, Dialect::Js, Dialect::Strict] {
        let parser = Parser::new(Vec::<String>::new()).with_dialect(dialect);
        assert_eq!(parser.dialect(), dialect);
    }
}
