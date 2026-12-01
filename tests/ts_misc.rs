//! Literal port of the TypeScript package's tests (the source of truth):
//! array-cache, syntax-error, token, token-stream, parsed-expression,
//! expression and node/node tests. Test names, inputs and expected values are
//! the TS ones.
//!
//! What cannot be expressed in Rust (reported, not adjusted):
//!  - array-cache: `new ArrayCache(-1)` / `new ArrayCache(1.5)`: the maximum
//!    is a `usize`, so only `0` can be invalid.
//!  - array-cache: `undefined` values; `Option<i32>` with `None` stands for
//!    them (a miss is `get() == None`, a cached undefined is `Some(&None)`).
//!  - syntax-error: the cursor/subject/proposals are typed (`usize`,
//!    `&str`), `new SyntaxError('Test error')` is `Error::syntax_at(.., None, ..)`.
//!  - token-stream: "default expression": the Rust constructor has no
//!    default parameter, `""` is passed explicitly.
//!  - node: there is no generic `Node` class (the tree is an enum) so
//!    `toArray()` of a base Node, `isHash` (protected), the `compile` /
//!    `evaluate` spies on mock children and `Object.assign` of a JSON
//!    payload have no equivalent; the closest behaviours are tested instead.
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::function::Functions;
use expression_language::token::TokenToStringJs;
use expression_language::*;

fn name_token(value: &str, cursor: usize) -> Token {
    Token::new(TokenType::Name, TokenValue::Str(value.to_owned()), cursor)
}

fn number_token(value: i64, cursor: usize) -> Token {
    Token::new(TokenType::Number, TokenValue::Int(value), cursor)
}

fn list(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

// ------------------------------------------------------------ ArrayCache

mod array_cache {
    use super::*;

    #[test]
    fn evicts_the_least_recently_used_item_at_capacity() {
        let mut cache: ArrayCache<String, i32> = ArrayCache::with_max_items(2).unwrap();
        cache.set("first".to_owned(), 1);
        cache.set("second".to_owned(), 2);

        assert_eq!(cache.get(&"first".to_owned()), Some(&1));

        cache.set("third".to_owned(), 3);

        assert_eq!(cache.get(&"first".to_owned()), Some(&1));
        assert_eq!(cache.get(&"second".to_owned()), None);
        assert_eq!(cache.get(&"third".to_owned()), Some(&3));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn keeps_the_last_1024_items_by_default() {
        let mut cache: ArrayCache<i32, i32> = ArrayCache::new();
        for i in 0..=1024 {
            cache.set(i, i);
        }

        assert_eq!(cache.len(), 1024);
        assert_eq!(cache.get(&0), None);
        assert_eq!(cache.get(&1), Some(&1));
    }

    #[test]
    fn rejects_an_invalid_maximum_item_count_of_0() {
        // -1 and 1.5 cannot be expressed: the maximum is a usize
        let error = ArrayCache::<String, i32>::with_max_items(0).unwrap_err();
        assert!(error
            .to_string()
            .contains("The maximum number of cache items must be a positive integer."));
    }

    #[test]
    fn supports_undefined_values() {
        let mut cache: ArrayCache<String, Option<i32>> = ArrayCache::with_max_items(2).unwrap();
        cache.set("key".to_owned(), None);
        cache.set("second".to_owned(), None);

        assert_eq!(cache.get(&"key".to_owned()).and_then(|v| v.as_ref()), None);
        cache.set("third".to_owned(), None);

        assert_eq!(
            cache.get(&"second".to_owned()).and_then(|v| v.as_ref()),
            None
        );
        assert_eq!(cache.len(), 2);
    }
}

// ----------------------------------------------------------- SyntaxError

mod syntax_error {
    use super::*;

    #[test]
    fn should_create_syntax_error_with_basic_message() {
        let error = Error::syntax("Test error", 10, "foo + bar", None, None);
        assert!(error.to_string().contains("Test error"));
        assert!(error.to_string().contains("around position 10"));
        assert!(error.to_string().contains("foo + bar"));
    }

    #[test]
    fn should_create_syntax_error_without_cursor_or_expression() {
        let error = Error::syntax_at("Test error", None, "", None, None);
        assert_eq!(error.to_string(), "Test error.");
    }

    #[test]
    fn should_handle_syntax_error_with_subject_and_proposals() {
        let proposals = list(&["foo", "bar", "baz"]);
        let error = Error::syntax(
            "Unknown function",
            5,
            "fooo()",
            Some("fooo"),
            Some(&proposals),
        );
        assert!(error.to_string().contains("Unknown function"));
        assert!(error.to_string().contains("Did you mean \"foo\"?"));
    }

    #[test]
    fn should_handle_syntax_error_with_subject_but_no_close_proposals() {
        let proposals = list(&["foo", "bar", "baz"]);
        let error = Error::syntax(
            "Unknown function",
            5,
            "verydifferentstring()",
            Some("verydifferentstring"),
            Some(&proposals),
        );
        assert!(error.to_string().contains("Unknown function"));
        assert!(!error.to_string().contains("Did you mean"));
    }

    #[test]
    fn should_handle_syntax_error_with_empty_proposals_array() {
        let proposals: Vec<String> = vec![];
        let error = Error::syntax(
            "Test error",
            5,
            "expression",
            Some("subject"),
            Some(&proposals),
        );
        assert!(error.to_string().contains("Test error"));
        assert!(!error.to_string().contains("Did you mean"));
    }

    #[test]
    fn should_handle_syntax_error_with_null_subject() {
        let proposals = list(&["foo", "bar"]);
        let error = Error::syntax("Test error", 5, "expression", None, Some(&proposals));
        assert!(error.to_string().contains("Test error"));
        assert!(!error.to_string().contains("Did you mean"));
    }

    #[test]
    fn should_handle_syntax_error_with_null_proposals() {
        let error = Error::syntax("Test error", 5, "expression", Some("subject"), None);
        assert!(error.to_string().contains("Test error"));
        assert!(!error.to_string().contains("Did you mean"));
    }

    #[test]
    fn should_choose_closest_proposal_using_levenshtein_distance() {
        let proposals = list(&["foo", "foobar", "completely_different"]);
        let error = Error::syntax(
            "Unknown function",
            5,
            "fooo()",
            Some("fooo"),
            Some(&proposals),
        );
        assert!(error.to_string().contains("Did you mean \"foo\"?"));
    }
}

// ----------------------------------------------------------------- Token

mod token {
    use super::*;

    mod to_string {
        use super::*;

        #[test]
        fn should_format_with_cursor_type_and_value_when_cursor_is_present() {
            let token = name_token("foo", 7);
            assert_eq!(token.to_string(), "  7 NAME        foo");
        }

        #[test]
        fn should_format_with_spaces_for_cursor_when_cursor_is_undefined() {
            // no cursor is cursor 0
            let token = Token::new(TokenType::Operator, TokenValue::Str("+".into()), 0);
            assert_eq!(token.to_string(), "    OPERATOR    +");
        }

        #[test]
        fn should_pad_type_and_cursor_correctly_for_short_values() {
            let token = number_token(3, 1);
            assert_eq!(token.to_string(), "  1 NUMBER      3");
        }

        #[test]
        fn should_handle_null_value() {
            let token = Token::new(TokenType::Punctuation, TokenValue::None, 2);
            assert_eq!(token.to_string(), "  2 PUNCTUATION null");
        }
    }

    mod test {
        use super::*;

        #[test]
        fn should_return_true_for_matching_type_and_value() {
            let token = name_token("foo", 0);
            assert!(token.test(TokenType::Name, Some("foo")));
        }

        #[test]
        fn should_return_true_for_matching_type_and_null_value_value_not_checked() {
            let token = name_token("foo", 0);
            assert!(token.test(TokenType::Name, None));
        }

        #[test]
        fn should_return_false_for_non_matching_type() {
            let token = name_token("foo", 0);
            assert!(!token.test(TokenType::Number, Some("foo")));
        }

        #[test]
        fn should_return_false_for_non_matching_value() {
            let token = name_token("foo", 0);
            assert!(!token.test(TokenType::Name, Some("bar")));
        }

        #[test]
        fn should_handle_null_value_in_token() {
            let token = Token::new(TokenType::Punctuation, TokenValue::None, 0);
            assert!(token.test(TokenType::Punctuation, None));
            assert!(token.test(TokenType::Punctuation, None));
            assert!(!token.test(TokenType::Punctuation, Some(".")));
        }

        #[test]
        fn should_handle_number_value() {
            let token = number_token(42, 0);
            assert!(token.test(TokenType::Number, Some("42")));
            assert!(!token.test(TokenType::Number, Some("43")));
        }
    }
}

// ----------------------------------------------------------- TokenStream

mod token_stream {
    use super::*;

    #[test]
    #[should_panic(expected = "TokenStream requires at least one token.")]
    fn should_throw_if_constructed_with_no_tokens() {
        let _ = TokenStream::new(vec![], "expr");
    }

    #[test]
    fn should_set_current_to_first_token() {
        let t = name_token("foo", 1);
        let ts = TokenStream::new(vec![t.clone()], "foo");
        assert_eq!(ts.current(), &t);
        assert_eq!(ts.position(), 0);
    }

    #[test]
    fn to_string_should_join_tokens_with_newline() {
        let t1 = name_token("foo", 1);
        let t2 = number_token(42, 2);
        let ts = TokenStream::new(vec![t1.clone(), t2.clone()], "foo 42");
        assert_eq!(ts.to_string(), format!("{}\n{}", t1, t2));
    }

    #[test]
    fn next_should_advance_and_update_current() {
        let t1 = name_token("foo", 1);
        let t2 = number_token(42, 2);
        let mut ts = TokenStream::new(vec![t1, t2.clone()], "foo 42");
        ts.next().unwrap();
        assert_eq!(ts.current(), &t2);
        assert_eq!(ts.position(), 1);
    }

    #[test]
    fn next_should_throw_syntax_error_at_end() {
        let t1 = name_token("foo", 1);
        let mut ts = TokenStream::new(vec![t1], "foo");
        assert!(matches!(ts.next(), Err(Error::Syntax(_))));
    }

    #[test]
    fn next_should_use_cursor_zero_when_the_current_token_has_no_cursor() {
        let mut ts = TokenStream::new(vec![name_token("foo", 0)], "foo");
        assert!(ts
            .next()
            .unwrap_err()
            .to_string()
            .contains("around position 0"));
    }

    #[test]
    fn expect_should_throw_syntax_error_if_type_value_mismatch() {
        let t1 = name_token("foo", 1);
        let mut ts = TokenStream::new(vec![t1], "foo");
        assert!(matches!(
            ts.expect(TokenType::Number, Some("bar"), None),
            Err(Error::Syntax(_))
        ));
    }

    #[test]
    fn expect_should_use_cursor_zero_when_the_token_has_no_cursor() {
        let mut ts = TokenStream::new(vec![name_token("foo", 0)], "foo");
        assert!(ts
            .expect(TokenType::Number, None, None)
            .unwrap_err()
            .to_string()
            .contains("around position 0"));
    }

    #[test]
    fn expect_should_advance_if_type_value_match() {
        let t1 = name_token("foo", 1);
        let t2 = number_token(42, 2);
        let mut ts = TokenStream::new(vec![t1, t2.clone()], "foo 42");
        ts.expect(TokenType::Name, Some("foo"), None).unwrap();
        assert_eq!(ts.current(), &t2);
        assert_eq!(ts.position(), 1);
    }

    #[test]
    fn is_eof_should_return_true_for_eof_type() {
        let t = Token::new(TokenType::Eof, TokenValue::None, 3);
        let ts = TokenStream::new(vec![t], "");
        assert!(ts.is_eof());
    }

    #[test]
    fn get_expression_should_return_original_expression() {
        let t = name_token("foo", 1);
        let ts = TokenStream::new(vec![t], "foo");
        assert_eq!(ts.expression(), "foo");
    }

    #[test]
    fn expect_should_throw_with_custom_message_and_value() {
        let t1 = name_token("foo", 1);
        let mut ts = TokenStream::new(vec![t1], "foo");
        let error = ts
            .expect(TokenType::Number, Some("bar"), Some("Custom error"))
            .unwrap_err();
        assert!(error.to_string().contains("Custom error"));
    }

    #[test]
    fn expect_should_throw_with_type_mismatch_only() {
        let t1 = name_token("foo", 1);
        let mut ts = TokenStream::new(vec![t1], "foo");
        assert!(matches!(
            ts.expect(TokenType::Number, None, None),
            Err(Error::Syntax(_))
        ));
    }

    #[test]
    fn expect_should_throw_with_value_but_no_message() {
        let t1 = name_token("foo", 1);
        let mut ts = TokenStream::new(vec![t1], "foo");
        assert!(matches!(
            ts.expect(TokenType::Name, Some("bar"), None),
            Err(Error::Syntax(_))
        ));
    }

    #[test]
    fn token_stream_sets_default_expression_to_empty_string() {
        let t = name_token("foo", 1);
        let ts = TokenStream::new(vec![t], "");
        assert_eq!(ts.expression(), "");
    }
}

// ------------------------------------------------------ ParsedExpression

mod parsed_expression {
    use super::*;

    #[test]
    fn should_serialize_correctly() {
        let expression = ParsedExpression::new("25", Node::constant("25"));
        let serialized_expression = serde_json::to_string(&expression.to_string()).unwrap();
        let un_serialized_expression: String =
            serde_json::from_str(&serialized_expression).unwrap();
        assert_eq!(expression.to_string(), un_serialized_expression);
    }
}

// ------------------------------------------------------------ Expression

mod expression {
    use super::*;

    #[test]
    fn should_serialize_and_un_serialize() {
        let expression = Expression::new("kernel.boot()");
        let serialized_expression = serde_json::to_string(&expression.to_string()).unwrap();
        let un_serialized_expression: String =
            serde_json::from_str(&serialized_expression).unwrap();
        assert_eq!(un_serialized_expression, expression.to_string());
    }
}

// ------------------------------------------------------------------ Node

mod node {
    use super::*;

    #[test]
    fn should_have_the_same_to_string_output() {
        // the generic `Node` wrapper Symfony uses for call arguments
        let output = Node::tree_of(&[Node::constant("foo")]);

        let expected_output = "Node(
    ConstantNode(value: 'foo')
)";
        assert_eq!(output, expected_output);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn should_serialize_correctly() {
        let node = Node::function("foo", vec![Node::constant("bar")]);
        let serialized_node = serde_json::to_string(&node).unwrap();
        let unserialized_node: Node = serde_json::from_str(&serialized_node).unwrap();
        assert_eq!(unserialized_node.tree(), node.tree());
    }

    #[test]
    fn should_evaluate_all_nodes_correctly() {
        // the evaluation of the children of a node: an ArrayNode of constants
        let mut root = ArrayNode::new();
        root.add_element(Node::constant(1), None);
        root.add_element(Node::constant(2), None);
        root.add_element(Node::constant(3), None);
        let result = Node::array(root)
            .evaluate(&Functions::with_dialect(Dialect::Js), &Values::new())
            .unwrap();
        assert_eq!(result, Value::list([1.into(), 2.into(), 3.into()]));
    }

    #[test]
    fn should_detect_hash_and_non_hash_arrays_with_is_hash() {
        let array = |pairs: Vec<(Key, &str)>| -> Array {
            pairs
                .into_iter()
                .map(|(k, v)| (k, Value::from(v)))
                .collect()
        };
        // Sequential keys (not a hash)
        assert!(array(vec![
            (Key::Int(0), "a"),
            (Key::Int(1), "b"),
            (Key::Int(2), "c")
        ])
        .is_list());
        // Non-sequential keys (is a hash)
        assert!(!array(vec![(Key::Int(0), "a"), (Key::Int(2), "b")]).is_list());
        // String keys (is a hash)
        assert!(!array(vec![(Key::Str("foo".into()), "bar"), (Key::Int(0), "baz")]).is_list());
        // Empty object (not a hash)
        assert!(array(vec![]).is_list());
    }
}
