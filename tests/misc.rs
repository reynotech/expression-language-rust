//! PHP-based tests of the pieces that are not covered elsewhere:
//! `Parser::getVariables()`, `Node::__toString()` (`NodeTest::testToString`),
//! the cache, `SyntaxError`, `Token` and `TokenStream`.
//! The TypeScript tests are ported literally in `ts_misc.rs`.
//!
//! The expected trees and variables were checked against the real Symfony
//! component (PHP 8.5).
#![allow(
    clippy::excessive_precision,
    clippy::type_complexity,
    clippy::needless_borrows_for_generic_args,
    clippy::cloned_ref_to_slice_refs,
    clippy::approx_constant
)]

use expression_language::parser::Variables;
use expression_language::*;

fn el() -> ExpressionLanguage {
    let mut el = ExpressionLanguage::new();
    el.register("f", |_| String::new(), |_, _| Ok(Value::Int(1)))
        .unwrap();
    el
}

fn tree(expression: &str) -> String {
    el().parse(expression, &[Name::new("a"), Name::new("b")], 0)
        .unwrap()
        .nodes()
        .tree()
}

fn variables(expression: &str, flags: u32) -> Vec<(String, Option<usize>)> {
    let tokens = Lexer::new().tokenize(expression).unwrap();
    let (_, variables): (Node, Variables) = Parser::new(["f"])
        .parse_with_variables(tokens, &[], flags | IGNORE_UNKNOWN_VARIABLES)
        .unwrap();
    variables.into_iter().collect()
}

fn v(items: &[(&str, Option<usize>)]) -> Vec<(String, Option<usize>)> {
    items.iter().map(|(k, c)| ((*k).to_owned(), *c)).collect()
}

// ------------------------------------------------- Parser::getVariables()

#[test]
fn variables_are_the_cursor_of_the_first_read() {
    assert_eq!(variables("a + b", 0), v(&[("a", Some(1)), ("b", Some(5))]));
    assert_eq!(
        variables("b + a + b", 0),
        v(&[("b", Some(1)), ("a", Some(5))])
    );
    assert_eq!(variables("1 + 2", 0), v(&[]));
    assert_eq!(
        variables("f(x, [y, {k: z}])", 0),
        v(&[("x", Some(3)), ("y", Some(7)), ("z", Some(14))])
    );
}

#[test]
fn variables_guarded_by_null_coalescing_are_null() {
    assert_eq!(variables("a ?? 1", 0), v(&[("a", None)]));
    assert_eq!(variables("a ?? b", 0), v(&[("a", None), ("b", Some(6))]));
    // a later read without "??" replaces the null
    assert_eq!(variables("a ?? 1 + a", 0), v(&[("a", Some(10))]));
    assert_eq!(
        variables("a ?? b + a", 0),
        v(&[("a", Some(10)), ("b", Some(6))])
    );
    // only a direct "??" guards: `a.b ?? 1` reads `a`
    assert_eq!(variables("a.b ?? 1", 0), v(&[("a", Some(1))]));
}

#[test]
fn variables_are_not_functions_nor_properties() {
    assert_eq!(variables("f(1) + a.f + a.g()", 0), v(&[("a", Some(8))]));
}

#[test]
fn parse_does_not_change() {
    let tokens = Lexer::new().tokenize("a + 1").unwrap();
    let node = Parser::new(Vec::<String>::new())
        .parse(tokens, &[Name::new("a")], 0)
        .unwrap();
    assert_eq!(node.dump(), "(a + 1)");
}

#[test]
fn unknown_variables_still_fail_with_the_variables_api() {
    let tokens = Lexer::new().tokenize("a + 1").unwrap();
    let error = Parser::new(Vec::<String>::new())
        .parse_with_variables(tokens, &[], 0)
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Variable \"a\" is not valid around position 1 for expression `a + 1`."
    );
}

// --------------------------------------------------- Node::__toString()

#[test]
fn node_to_string_of_a_generic_node() {
    // NodeTest::testToString
    assert_eq!(
        Node::tree_of(&[Node::constant("foo")]),
        "Node(\n    ConstantNode(value: 'foo')\n)"
    );
    assert_eq!(Node::tree_of(&[]), "Node()");
}

#[test]
fn node_to_string_of_a_function_call() {
    assert_eq!(
        tree("f(1, 'x')"),
        "FunctionNode(name: 'f'\n    Node(\n        ConstantNode(value: 1)\n        ConstantNode(value: 'x')\n    )\n)"
    );
    assert_eq!(tree("f()"), "FunctionNode(name: 'f'\n    Node()\n)");
}

#[test]
fn node_to_string_of_attribute_access() {
    assert_eq!(
        tree("a?.b"),
        "GetAttrNode(type: 1, is_null_coalesce: false, is_null_safe: false
    NameNode(name: 'a')
    ConstantNode(value: 'b')
    ArgumentsNode()
)"
    );
    assert_eq!(
        tree("a.b(1)"),
        "GetAttrNode(type: 2, is_null_coalesce: false, is_null_safe: false
    NameNode(name: 'a')
    ConstantNode(value: 'b')
    ArgumentsNode(
        ConstantNode(value: 0)
        ConstantNode(value: 1)
    )
)"
    );
    assert_eq!(
        tree("a?.[1]"),
        "GetAttrNode(type: 3, is_null_coalesce: false, is_null_safe: true
    NameNode(name: 'a')
    ConstantNode(value: 1)
    ArgumentsNode()
)"
    );
}

#[test]
fn node_to_string_of_operators_and_literals() {
    assert_eq!(
        tree("a ?: b"),
        "ConditionalNode(\n    NameNode(name: 'a')\n    NameNode(name: 'a')\n    NameNode(name: 'b')\n)"
    );
    assert_eq!(
        tree("a ?? b"),
        "NullCoalesceNode(\n    NameNode(name: 'a')\n    NameNode(name: 'b')\n)"
    );
    assert_eq!(
        tree("-1"),
        "UnaryNode(operator: '-'\n    ConstantNode(value: 1)\n)"
    );
    assert_eq!(
        tree("{a: 1, 'b': [1]}"),
        "ArrayNode(
    ConstantNode(value: 'a')
    ConstantNode(value: 1)
    ConstantNode(value: 'b')
    ArrayNode(
        ConstantNode(value: 0)
        ConstantNode(value: 1)
    )
)"
    );
    assert_eq!(
        tree("a + 1"),
        "BinaryNode(operator: '+'\n    NameNode(name: 'a')\n    ConstantNode(value: 1)\n)"
    );
}

#[test]
fn node_to_string_renders_attributes_like_var_export() {
    assert_eq!(
        Node::constant("it's").tree(),
        "ConstantNode(value: 'it\\'s')"
    );
    assert_eq!(Node::constant(1.5).tree(), "ConstantNode(value: 1.5)");
    assert_eq!(Node::constant(2.0).tree(), "ConstantNode(value: 2.0)");
    assert_eq!(Node::constant(true).tree(), "ConstantNode(value: true)");
    assert_eq!(
        Node::constant(Value::Null).tree(),
        "ConstantNode(value: NULL)"
    );
    assert_eq!(
        Node::constant(Value::list([1.into(), 2.into()])).tree(),
        "ConstantNode(value: array (  0 => 1,  1 => 2,))"
    );
    assert_eq!(
        Node::constant(Value::hash([
            ("a", Value::list([1.into()])),
            ("c", 1.5.into())
        ]))
        .tree(),
        "ConstantNode(value: array (  'a' =>   array (    0 => 1,  ),  'c' => 1.5,))"
    );
    assert_eq!(
        Node::constant(Value::list([])).tree(),
        "ConstantNode(value: array ())"
    );
    assert_eq!(
        Node::constant("a\0b").tree(),
        "ConstantNode(value: 'a' . \"\\0\" . 'b')"
    );
}

#[test]
fn display_of_a_node_is_still_its_dump() {
    let parsed = el().parse("a + 1", &[Name::new("a")], 0).unwrap();
    assert_eq!(parsed.nodes().to_string(), "(a + 1)");
    assert_ne!(parsed.nodes().to_string(), parsed.nodes().tree());
}

// ------------------------------------------------------------ ArrayCache

#[test]
fn cache_refreshes_an_existing_key() {
    let mut cache: ArrayCache<&str, i32> = ArrayCache::with_max_items(2).unwrap();
    cache.set("a", 1);
    cache.set("b", 2);
    cache.set("a", 3);
    cache.set("c", 4);
    assert_eq!(cache.get(&"a"), Some(&3));
    assert_eq!(cache.get(&"b"), None);
    assert_eq!(cache.get(&"c"), Some(&4));
}

#[test]
fn cache_with_one_item() {
    let mut cache: ArrayCache<&str, i32> = ArrayCache::with_max_items(1).unwrap();
    cache.set("a", 1);
    cache.set("b", 2);
    assert_eq!(cache.len(), 1);
    assert!(!cache.is_empty());
    assert_eq!(cache.get(&"a"), None);
}

#[test]
fn cache_error_message() {
    assert_eq!(
        ArrayCache::<i32, i32>::with_max_items(0).unwrap_err(),
        Error::InvalidArgument(
            "The maximum number of cache items must be a positive integer.".into()
        )
    );
}

#[test]
fn expression_language_cache_stores_parsed_expressions() {
    let el = ExpressionLanguage::new();
    assert!(el.cache().is_empty());
    el.parse("1 + 1", &[], 0).unwrap();
    el.parse("1 + 1", &[], 0).unwrap();
    assert_eq!(el.cache().len(), 1);
}

// ----------------------------------------------------------- SyntaxError

#[test]
fn syntax_error_message_format() {
    assert_eq!(
        Error::syntax("Boom.", 3, "a + b", None, None).to_string(),
        "Boom around position 3 for expression `a + b`."
    );
    // PHP: an empty or "0" expression is falsy
    assert_eq!(
        Error::syntax("Boom", 3, "", None, None).to_string(),
        "Boom around position 3."
    );
    assert_eq!(
        Error::syntax("Boom", 3, "0", None, None).to_string(),
        "Boom around position 3."
    );
    assert_eq!(
        Error::syntax_simple("Boom").to_string(),
        "Boom around position 0."
    );
}

#[test]
fn syntax_error_suggestions_need_a_distance_below_three() {
    let proposals = vec!["abc".to_owned(), "xyz".to_owned()];
    let message =
        |subject: &str| Error::syntax("Bad", 1, "e", Some(subject), Some(&proposals)).to_string();
    assert_eq!(
        message("abd"),
        "Bad around position 1 for expression `e`. Did you mean \"abc\"?"
    );
    assert_eq!(
        message("a"),
        "Bad around position 1 for expression `e`. Did you mean \"abc\"?"
    );
    assert_eq!(
        message("zzzzzz"),
        "Bad around position 1 for expression `e`."
    );
    // the first of two equally close proposals wins
    let proposals = vec!["ab".to_owned(), "ac".to_owned()];
    assert_eq!(
        Error::syntax("Bad", 1, "e", Some("ax"), Some(&proposals)).to_string(),
        "Bad around position 1 for expression `e`. Did you mean \"ab\"?"
    );
}

#[test]
fn syntax_error_kind() {
    assert_eq!(Error::syntax("x", 1, "", None, None).kind(), "SyntaxError");
}

// ------------------------------------------------------- Token and stream

#[test]
fn token_to_string_pads_like_sprintf() {
    let token = |kind, cursor| Token::new(kind, TokenValue::Str("x".into()), cursor);
    assert_eq!(token(TokenType::Name, 7).to_string(), "  7 NAME        x");
    assert_eq!(token(TokenType::Name, 123).to_string(), "123 NAME        x");
    assert_eq!(
        token(TokenType::Name, 1234).to_string(),
        "1234 NAME        x"
    );
    assert_eq!(
        token(TokenType::Punctuation, 1).to_string(),
        "  1 PUNCTUATION x"
    );
    assert_eq!(
        token(TokenType::Eof, 1).to_string(),
        "  1 END OF EXPRESSION x"
    );
    assert_eq!(
        Token::new(TokenType::Number, TokenValue::Float(1.5), 2).to_string(),
        "  2 NUMBER      1.5"
    );
}

#[test]
fn token_stream_to_string_and_walk() {
    let tokens = Lexer::new().tokenize("a + 1").unwrap();
    let mut stream = tokens;
    assert_eq!(
        stream.to_string(),
        "  1 NAME        a\n  3 OPERATOR    +\n  5 NUMBER      1\n  6 END OF EXPRESSION "
    );
    let mut seen = 0;
    while !stream.is_eof() {
        stream.next().unwrap();
        seen += 1;
    }
    assert_eq!(seen, 3);
    assert_eq!(stream.position(), 3);
    assert_eq!(
        stream.next().unwrap_err().to_string(),
        "Unexpected end of expression around position 6 for expression `a + 1`."
    );
}
