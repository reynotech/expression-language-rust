//! Literal port of the TypeScript `serialized-parsed-expression.test.ts`.
//!
//! Not expressible in Rust: the TS payload is an arbitrary object
//! (`{ attributes, nodes: { left, right } }`), a Rust node tree is a typed
//! enum, so a real tree is round-tripped instead. `getNodes()` returning
//! `false` is `Err`, and the console spy is meaningless.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::serialized::SerializedParsedExpression;

mod serialized_parsed_expression {
    use super::*;

    #[test]
    fn should_keep_the_expression() {
        assert_eq!(
            SerializedParsedExpression::new("a + 1", serde_json::to_string("nodes").unwrap())
                .expression(),
            "a + 1"
        );
    }

    #[cfg(feature = "serde")]
    #[test]
    fn should_unserialize_the_nodes() {
        use expression_language::{ArrayNode, Node};

        let mut right = ArrayNode::new();
        right.add_element(Node::constant(1), None);
        right.add_element(Node::constant(2), None);
        let nodes = Node::binary("+", Node::name("a"), Node::array(right));

        let serialized =
            SerializedParsedExpression::new("a", serde_json::to_string(&nodes).unwrap());
        let unserialized = serialized.get_nodes().unwrap();
        assert_eq!(unserialized.tree(), nodes.tree());
        assert_eq!(unserialized.dump(), "(a + [1, 2])");
    }

    #[test]
    fn should_return_false_for_nodes_that_are_not_serialized() {
        // `false` in TS, an error in Rust
        assert!(SerializedParsedExpression::new("a", "garbage")
            .get_nodes()
            .is_err());
    }
}
