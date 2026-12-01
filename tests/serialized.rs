//! Port of Symfony's `ParsedExpressionTest::testSerialization`,
//! `ExpressionTest::testSerialization` and of `SerializedParsedExpression`
//! (PHP `serialize()` is JSON through the `serde` cargo feature).
//! The TypeScript tests are ported literally in `ts_serialized.rs`.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::serialized::SerializedParsedExpression;

#[cfg(not(feature = "serde"))]
#[test]
fn without_the_serde_feature_nodes_cannot_be_unserialized() {
    let serialized = SerializedParsedExpression::new("a", "{}");
    assert_eq!(serialized.expression(), "a");
    assert_eq!(serialized.serialized_nodes(), "{}");
    let error = serialized.get_nodes().unwrap_err();
    assert!(error.to_string().contains("\"serde\" cargo feature"));
}

#[cfg(feature = "serde")]
mod with_serde {
    use super::*;
    use expression_language::*;

    fn values<const N: usize>(items: [(&str, Value); N]) -> Values {
        items.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
    }

    fn names(items: &[&str]) -> Vec<Name> {
        items.iter().map(|n| Name::new(*n)).collect()
    }

    #[test]
    fn parsed_expression_serialization() {
        // ParsedExpressionTest::testSerialization
        let expression = ParsedExpression::new("25", Node::constant("25"));

        let serialized = serde_json::to_string(&expression).unwrap();
        let unserialized: ParsedExpression = serde_json::from_str(&serialized).unwrap();

        assert_eq!(unserialized.to_string(), expression.to_string());
        assert_eq!(unserialized.nodes().tree(), expression.nodes().tree());
    }

    #[test]
    fn expression_serialization() {
        // ExpressionTest::testSerialization
        let expression = Expression::new("kernel.boot()");

        let serialized = serde_json::to_string(&expression).unwrap();
        let unserialized: Expression = serde_json::from_str(&serialized).unwrap();

        assert_eq!(unserialized, expression);
    }

    #[test]
    fn round_trip_of_every_kind_of_node() {
        let mut el = ExpressionLanguage::new();
        el.register(
            "double",
            |a| format!("({} * 2)", a[0]),
            |_, a| Ok(Value::Int(a[0].as_int().unwrap() * 2)),
        )
        .unwrap();
        let object = DynObject::new("Foo")
            .property("bar", 2)
            .method("baz", |a| Ok(a[0].clone()))
            .into_value();
        let vars = values([
            ("a", 1.into()),
            ("b", Value::Null),
            ("list", Value::list([1.into(), 5.into()])),
            ("o", object),
        ]);
        let n = names(&["a", "b", "list", "o"]);
        for expression in [
            "a + 1",
            "not a or !b",
            "-a ~ 'x' ~ -1.5",
            "a ? 1 : 2",
            "a ?: 2",
            "b ?? 'default'",
            "unknown ?? 7",
            "list[1] + list[0]",
            "o.bar",
            "o.baz(3)",
            "o?.bar",
            "b?.bar",
            "b?.[1]",
            "[1, 'a', [2], {k: 3}]",
            "{a: 1, 'b': 2, 3: 4, (a + 1): 5}",
            "double(a) + count(list)",
            "'abc' matches '/b/'",
            "a in [1, 2] and 1 .. 3",
            "1.0 + 0.1",
            "9223372036854775807",
            "'é\"' ~ 'ok'",
        ] {
            let parsed = el.parse(expression, &n, 0).unwrap();
            let serialized = parsed.serialize().unwrap();
            let lazy = SerializedParsedExpression::new(expression, serialized);

            let nodes = lazy.get_nodes().unwrap();
            assert_eq!(nodes.tree(), parsed.nodes().tree(), "{}", expression);
            assert_eq!(nodes.dump(), parsed.nodes().dump(), "{}", expression);

            // evaluate after unserialize
            assert_eq!(
                el.evaluate(&lazy, &vars),
                el.evaluate(expression, &vars),
                "{}",
                expression
            );
            // and compile
            assert_eq!(
                el.compile(&lazy, &n).unwrap(),
                el.compile(expression, &n).unwrap(),
                "{}",
                expression
            );
        }
    }

    #[test]
    fn serialized_expression_is_not_parsed() {
        let el = ExpressionLanguage::new();
        let parsed = el.parse("a + 1", &names(&["a"]), 0).unwrap();
        let lazy = SerializedParsedExpression::new("a + 1", parsed.serialize().unwrap());
        assert_eq!(lazy.to_string(), "a + 1");

        let fresh = ExpressionLanguage::new();
        assert_eq!(
            fresh.evaluate(&lazy, &values([("a", 2.into())])).unwrap(),
            Value::Int(3)
        );
        assert_eq!(fresh.cache().len(), 0);
        // `lint` of a parsed expression always succeeds
        fresh.lint(&lazy, &[], 0).unwrap();
    }

    #[test]
    fn invalid_payload_is_reported_by_get_nodes_and_falls_back_to_the_text() {
        let el = ExpressionLanguage::new();
        for payload in ["", "garbage", "null", "{}", "{\"Name\": 3}", "\"nodes\""] {
            let lazy = SerializedParsedExpression::new("1 + 1", payload);
            assert!(lazy.get_nodes().is_err(), "{}", payload);
            assert!(lazy.to_parsed().is_err(), "{}", payload);
            // the expression text is parsed instead
            assert_eq!(el.evaluate(&lazy, &Values::new()).unwrap(), Value::Int(2));
        }
    }

    #[test]
    fn constants_keep_their_types() {
        let mut keyed = Array::new();
        keyed.insert(Key::Int(-3), "neg".into());
        keyed.insert(Key::Str("12".into()), "never happens: normalised".into());
        keyed.insert(
            Key::Str("k".into()),
            Value::list([Value::Null, true.into()]),
        );
        let constants = [
            Value::Null,
            Value::Bool(false),
            Value::Int(i64::MIN),
            Value::Float(1.0),
            Value::Float(-0.5),
            Value::Float(f64::INFINITY),
            Value::Float(f64::NEG_INFINITY),
            Value::from("a\u{0}\u{e9}"),
            Value::Array(keyed),
        ];
        for value in constants {
            let node = Node::constant(value.clone());
            let json = serde_json::to_string(&node).unwrap();
            let back: Node = serde_json::from_str(&json).unwrap();
            match &back {
                Node::Constant(c) => assert_eq!(c.value, value, "{}", json),
                other => panic!("unexpected node {:?}", other),
            }
        }

        // NaN is not equal to itself
        let json = serde_json::to_string(&Node::constant(f64::NAN)).unwrap();
        match serde_json::from_str::<Node>(&json).unwrap() {
            Node::Constant(c) => assert!(c.value.as_float().unwrap().is_nan()),
            other => panic!("unexpected node {:?}", other),
        }

        // 1.0 stays a float, 1 an int
        let json = serde_json::to_string(&Node::constant(1.0)).unwrap();
        let back: Node = serde_json::from_str(&json).unwrap();
        assert!(matches!(&back, Node::Constant(c) if c.value.as_float() == Some(1.0)));
    }

    #[test]
    fn objects_are_not_serializable() {
        let node = Node::constant(DynObject::new("Closure").into_value());
        let error = serde_json::to_string(&node).unwrap_err();
        assert!(error
            .to_string()
            .contains("Serialization of 'Closure' is not allowed"));

        let parsed = ParsedExpression::new("x", node);
        assert_eq!(
            parsed.serialize().unwrap_err(),
            Error::Runtime("Serialization of 'Closure' is not allowed".into())
        );
    }

    #[test]
    fn serialized_nodes_are_json() {
        let parsed = ExpressionLanguage::new()
            .parse("a", &names(&["a"]), 0)
            .unwrap();
        assert_eq!(parsed.serialize().unwrap(), "{\"Name\":\"a\"}");
        let lazy = SerializedParsedExpression::new("a", parsed.serialize().unwrap());
        assert_eq!(lazy.serialized_nodes(), "{\"Name\":\"a\"}");
        assert_eq!(lazy.get_nodes().unwrap().dump(), "a");
    }
}
