//! The `Visitor` trait, the traversal helpers and the tree rewriting helpers.

use expression_language::analysis::Analysis;
use expression_language::visitor::{Flow, NodeContext, Visitor};
use expression_language::{
    ArrayNode, ConstantNode, Dialect, ExpressionLanguage, GetAttrNode, GetAttrType, Lexer, Node,
    Parser, Value, IGNORE_UNKNOWN_FUNCTIONS, IGNORE_UNKNOWN_VARIABLES,
};

const FLAGS: u32 = IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS;

fn tree(source: &str) -> Node {
    ExpressionLanguage::new()
        .parse(source, &[], FLAGS)
        .unwrap_or_else(|e| panic!("`{source}`: {e}"))
        .nodes()
        .clone()
}

fn corpus() -> Vec<String> {
    let path = format!(
        "{}/tests/fixtures/syntax.expected.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut all: Vec<String> = [
        "a",
        "a ?? b.c",
        "(a) ?? b",
        "a?.b.c ?? d?.e",
        "items[i].price * qty",
        "user.getProfile(x, y).name",
        "{a: 1, (b): c, 'd': [e, f]}",
        "[a, [b, c], {d: e}]",
        "a ? b : c ? d : e",
        "a ?: b",
        "a ? b",
        "a and not b or c xor d",
        "-a ** 2 + +b - ~c",
        "a in [1, 2] and b not in {x: y}",
        "1..10",
        "a?.[b]?.c(d)",
        "min(a, max(b, 2)) matches 'x'",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let cases: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
            all.extend(cases.iter().map(|c| c["expr"].as_str().unwrap().to_owned()));
        }
        Err(_) => assert!(
            !std::env::var("EXPRESSION_LANGUAGE_REQUIRE_FIXTURES")
                .is_ok_and(|v| !v.is_empty() && v != "0"),
            "fixture {path} is missing"
        ),
    }
    all
}

/// The trees of the corpus that parse, in the PHP dialect.
fn trees() -> Vec<(String, Node)> {
    let parser = Parser::default();
    let out: Vec<(String, Node)> = corpus()
        .into_iter()
        .filter_map(|source| {
            let tokens = Lexer::new().tokenize(&source).ok()?;
            let node = parser.parse(tokens, &[], FLAGS).ok()?;
            Some((source, node))
        })
        .collect();
    assert!(out.len() >= 17);
    out
}

// ------------------------------------------------------------- the visitor

/// Every string literal of an expression, in source order.
#[derive(Default)]
struct Strings(Vec<String>);

impl Visitor for Strings {
    fn visit_constant(&mut self, node: &ConstantNode, _cx: &NodeContext) -> Flow {
        if let (Value::String(s), false) = (&node.value, node.is_identifier) {
            self.0.push(s.clone());
        }
        Flow::Continue
    }
}

#[test]
fn a_custom_analyzer_collects_string_literals() {
    let node =
        tree("status in ['new', 'open'] and user.role == \"admin\" ? f('x', {k: 'v'}) : 'none'");
    let mut strings = Strings::default();
    assert_eq!(node.accept(&mut strings), Flow::Continue);
    // the hash key `k` is a string constant too; the property `role` is not
    assert_eq!(strings.0, ["new", "open", "admin", "x", "k", "v", "none"]);
}

/// Records every hook as text.
#[derive(Default)]
struct Events(Vec<String>);

impl Visitor for Events {
    fn enter_node(&mut self, node: &Node, cx: &NodeContext) -> Flow {
        self.0.push(format!("> {} #{}", node.dump(), cx.index));
        Flow::Continue
    }
    fn leave_node(&mut self, node: &Node, cx: &NodeContext) -> Flow {
        self.0.push(format!("< {} #{}", node.dump(), cx.index));
        Flow::Continue
    }
    fn visit_constant(&mut self, node: &ConstantNode, _: &NodeContext) -> Flow {
        self.0.push(format!("constant {:?}", node.value));
        Flow::Continue
    }
    fn visit_name(&mut self, name: &str, _: &NodeContext) -> Flow {
        self.0.push(format!("name {name}"));
        Flow::Continue
    }
    fn visit_null_coalesced_name(&mut self, name: &str, _: &NodeContext) -> Flow {
        self.0.push(format!("nc-name {name}"));
        Flow::Continue
    }
    fn enter_unary(&mut self, operator: &str, operand: &Node, _: &NodeContext) -> Flow {
        self.0
            .push(format!("enter unary {operator} {}", operand.dump()));
        Flow::Continue
    }
    fn leave_unary(&mut self, operator: &str, _: &Node, _: &NodeContext) -> Flow {
        self.0.push(format!("leave unary {operator}"));
        Flow::Continue
    }
    fn enter_binary(&mut self, operator: &str, left: &Node, right: &Node, _: &NodeContext) -> Flow {
        self.0.push(format!(
            "enter binary {operator} {} {}",
            left.dump(),
            right.dump()
        ));
        Flow::Continue
    }
    fn leave_binary(&mut self, operator: &str, _: &Node, _: &Node, _: &NodeContext) -> Flow {
        self.0.push(format!("leave binary {operator}"));
        Flow::Continue
    }
    fn enter_conditional(
        &mut self,
        _: &Node,
        expr2: Option<&Node>,
        _: &Node,
        _: &NodeContext,
    ) -> Flow {
        self.0
            .push(format!("enter conditional {}", expr2.is_some()));
        Flow::Continue
    }
    fn leave_conditional(&mut self, _: &Node, _: Option<&Node>, _: &Node, _: &NodeContext) -> Flow {
        self.0.push("leave conditional".into());
        Flow::Continue
    }
    fn enter_null_coalesce(&mut self, _: &Node, _: &Node, _: &NodeContext) -> Flow {
        self.0.push("enter ??".into());
        Flow::Continue
    }
    fn leave_null_coalesce(&mut self, _: &Node, _: &Node, _: &NodeContext) -> Flow {
        self.0.push("leave ??".into());
        Flow::Continue
    }
    fn enter_get_attr(&mut self, node: &GetAttrNode, _: &NodeContext) -> Flow {
        self.0.push(format!("enter get_attr {:?}", node.kind));
        Flow::Continue
    }
    fn leave_get_attr(&mut self, node: &GetAttrNode, _: &NodeContext) -> Flow {
        self.0.push(format!("leave get_attr {:?}", node.kind));
        Flow::Continue
    }
    fn enter_function(&mut self, name: &str, arguments: &[Node], _: &NodeContext) -> Flow {
        self.0
            .push(format!("enter function {name}/{}", arguments.len()));
        Flow::Continue
    }
    fn leave_function(&mut self, name: &str, _: &[Node], _: &NodeContext) -> Flow {
        self.0.push(format!("leave function {name}"));
        Flow::Continue
    }
    fn enter_array(&mut self, array: &ArrayNode, _: &NodeContext) -> Flow {
        self.0.push(format!("enter array {}", array.pairs().len()));
        Flow::Continue
    }
    fn leave_array(&mut self, _: &ArrayNode, _: &NodeContext) -> Flow {
        self.0.push("leave array".into());
        Flow::Continue
    }
}

fn events(source: &str) -> Vec<String> {
    let mut e = Events::default();
    tree(source).accept(&mut e);
    e.0
}

#[test]
fn hooks_are_called_in_pre_and_post_order() {
    assert_eq!(
        events("a + f(1)"),
        [
            "> (a + f(1)) #0",
            "enter binary + a f(1)",
            "> a #1",
            "name a",
            "< a #1",
            "> f(1) #2",
            "enter function f/1",
            "> 1 #3",
            "constant Int(1)",
            "< 1 #3",
            "leave function f",
            "< f(1) #2",
            "leave binary +",
            "< (a + f(1)) #0",
        ]
    );
}

#[test]
fn every_kind_of_node_has_its_hooks() {
    let all = events("-a ? b.c(d)[e] : [f] ?? {g: h}");
    let has = |s: &str| assert!(all.iter().any(|e| e == s), "{s} in {all:#?}");
    for hook in [
        "enter unary - a",
        "leave unary -",
        "enter conditional true",
        "leave conditional",
        "enter ??",
        "leave ??",
        "enter get_attr Method",
        "leave get_attr Method",
        "enter get_attr Array",
        "enter array 1",
        "leave array",
        "name a",
        "constant String(\"c\")",
    ] {
        has(hook);
    }
    // `a ?: b` has no middle expression
    assert!(events("a ?: b").contains(&"enter conditional false".to_owned()));
}

#[test]
fn null_coalesced_names_have_their_hook() {
    // a name that is not declared, guarded by `??`, parsed without ignoring it
    let parsed = ExpressionLanguage::new()
        .parse("undefined ?? 1", &[], 0)
        .unwrap();
    let mut e = Events::default();
    parsed.nodes().accept(&mut e);
    assert!(e.0.contains(&"nc-name undefined".to_owned()), "{:?}", e.0);
    assert_eq!(Analysis::of(parsed.nodes()).variable_names(), ["undefined"]);
}

#[test]
fn the_context_gives_index_depth_and_parent() {
    struct Contexts(Vec<(usize, usize, Option<usize>)>);
    impl Visitor for Contexts {
        fn enter_node(&mut self, _: &Node, cx: &NodeContext) -> Flow {
            self.0.push((cx.index, cx.depth, cx.parent));
            Flow::Continue
        }
    }
    let node = tree("a + f(b, c)");
    let mut c = Contexts(vec![]);
    node.accept(&mut c);
    assert_eq!(
        c.0,
        [
            (0, 0, None),
            (1, 1, Some(0)),
            (2, 1, Some(0)),
            (3, 2, Some(2)),
            (4, 2, Some(2))
        ]
    );
}

#[test]
fn skip_does_not_enter_children_but_still_leaves() {
    struct SkipCalls(Vec<String>);
    impl Visitor for SkipCalls {
        fn enter_node(&mut self, node: &Node, cx: &NodeContext) -> Flow {
            self.0.push(format!("{}={}", cx.index, node.dump()));
            Flow::Continue
        }
        fn enter_function(&mut self, _: &str, _: &[Node], _: &NodeContext) -> Flow {
            Flow::Skip
        }
        fn leave_function(&mut self, name: &str, _: &[Node], cx: &NodeContext) -> Flow {
            self.0.push(format!("left {name} at {}", cx.index));
            Flow::Continue
        }
    }
    let node = tree("f(a, b) + c");
    let mut v = SkipCalls(vec![]);
    assert_eq!(node.accept(&mut v), Flow::Continue);
    // `c` keeps its index (4) although the arguments of `f` were not visited
    assert_eq!(v.0, ["0=(f(a, b) + c)", "1=f(a, b)", "left f at 1", "4=c"]);
}

#[test]
fn skip_from_the_generic_hook_and_from_leaves() {
    struct Shallow(usize);
    impl Visitor for Shallow {
        fn enter_node(&mut self, _: &Node, cx: &NodeContext) -> Flow {
            self.0 += 1;
            if cx.depth >= 1 {
                Flow::Skip
            } else {
                Flow::Continue
            }
        }
        fn visit_name(&mut self, _: &str, _: &NodeContext) -> Flow {
            Flow::Skip
        }
    }
    let mut v = Shallow(0);
    assert_eq!(tree("a + f(b.c) * d").accept(&mut v), Flow::Continue);
    assert_eq!(v.0, 3);
}

#[test]
fn stop_ends_the_walk() {
    struct FirstName(Option<String>, usize);
    impl Visitor for FirstName {
        fn enter_node(&mut self, _: &Node, _: &NodeContext) -> Flow {
            self.1 += 1;
            Flow::Continue
        }
        fn leave_node(&mut self, _: &Node, _: &NodeContext) -> Flow {
            panic!("no hook is called after a stop");
        }
        fn visit_name(&mut self, name: &str, _: &NodeContext) -> Flow {
            self.0 = Some(name.to_owned());
            Flow::Stop
        }
    }
    let mut v = FirstName(None, 0);
    assert_eq!(tree("x.y + (a && b)").accept(&mut v), Flow::Stop);
    assert_eq!(v.0.as_deref(), Some("x"));
    assert_eq!(v.1, 3);

    // a stop from a leave hook
    struct StopOnLeave;
    impl Visitor for StopOnLeave {
        fn leave_binary(&mut self, _: &str, _: &Node, _: &Node, _: &NodeContext) -> Flow {
            Flow::Stop
        }
    }
    assert_eq!(tree("(a + b) + c").accept(&mut StopOnLeave), Flow::Stop);
}

#[test]
fn a_visitor_can_be_a_trait_object() {
    let mut strings = Strings::default();
    let dynamic: &mut dyn Visitor = &mut strings;
    tree("'a' + 'b'").accept(dynamic);
    assert_eq!(strings.0, ["a", "b"]);
}

#[test]
fn the_default_visitor_does_nothing() {
    struct Nothing;
    impl Visitor for Nothing {}
    for (source, node) in trees() {
        assert_eq!(node.accept(&mut Nothing), Flow::Continue, "{source}");
    }
}

#[test]
fn hooks_are_balanced_and_visit_every_node_once() {
    struct Balance {
        entered: usize,
        left: usize,
        open: Vec<usize>,
    }
    impl Visitor for Balance {
        fn enter_node(&mut self, _: &Node, cx: &NodeContext) -> Flow {
            assert_eq!(cx.index, self.entered);
            assert_eq!(cx.depth, self.open.len());
            assert_eq!(cx.parent, self.open.last().copied());
            self.entered += 1;
            self.open.push(cx.index);
            Flow::Continue
        }
        fn leave_node(&mut self, _: &Node, cx: &NodeContext) -> Flow {
            assert_eq!(self.open.pop(), Some(cx.index));
            self.left += 1;
            Flow::Continue
        }
    }
    for (source, node) in trees() {
        let mut b = Balance {
            entered: 0,
            left: 0,
            open: vec![],
        };
        node.accept(&mut b);
        assert_eq!(
            (b.entered, b.left),
            (node.node_count(), node.node_count()),
            "{source}"
        );
        assert!(b.open.is_empty());
    }
}

// ----------------------------------------------------------------- helpers

#[test]
fn walk_with_a_closure() {
    let node = tree("a + f(b, c) * 2");
    let mut names = Vec::new();
    node.walk(|n, _| {
        if let Node::Name(name) = n {
            names.push(name.clone());
        }
        Flow::Continue
    });
    assert_eq!(names, ["a", "b", "c"]);

    // skip the arguments, then stop at the first constant
    let mut seen = Vec::new();
    let flow = node.walk(|n, _| {
        seen.push(n.dump());
        match n {
            Node::Function { .. } => Flow::Skip,
            Node::Constant(_) => Flow::Stop,
            _ => Flow::Continue,
        }
    });
    assert_eq!(flow, Flow::Stop);
    assert_eq!(
        seen,
        ["(a + (f(b, c) * 2))", "a", "(f(b, c) * 2)", "f(b, c)", "2"]
    );
}

#[test]
fn pre_order_node_count_and_depth() {
    for (source, node) in trees() {
        let nodes = node.pre_order();
        assert_eq!(nodes.len(), node.node_count(), "{source}");
        assert!(std::ptr::eq(nodes[0], &node));
        let mut seen = 0;
        node.walk(|n, cx| {
            assert!(std::ptr::eq(n, nodes[cx.index]), "{source}");
            seen += 1;
            Flow::Continue
        });
        assert_eq!(seen, nodes.len());
        let mut deepest = 0;
        node.walk(|_, cx| {
            deepest = deepest.max(cx.depth + 1);
            Flow::Continue
        });
        assert_eq!(node.depth(), deepest, "{source}");
        let analysis = Analysis::of(&node);
        assert_eq!(
            (analysis.node_count, analysis.depth),
            (node.node_count(), node.depth())
        );
    }
}

#[test]
fn the_indexes_of_the_visitor_are_those_of_the_span_map() {
    for source in [
        "(a + b) * f(c, 'd').e ?? [x, y]",
        "a?.[b] ? {k: c} : d.e(f)",
    ] {
        let stream = Lexer::new().tokenize_with_spans(source).unwrap();
        let (root, spans) = Parser::default()
            .parse_with_spans(stream, &[], FLAGS)
            .unwrap();
        assert_eq!(spans.len(), root.node_count());
        root.walk(|node, cx| {
            let text = spans.get(cx.index).unwrap().slice(source);
            if let Node::Name(name) = node {
                assert_eq!(text, name);
            }
            Flow::Continue
        });
    }
}

// ----------------------------------------------------------- transformation

#[test]
fn map_with_the_identity_is_a_round_trip() {
    for (source, node) in trees() {
        let copy = node.map(&mut |n| n);
        assert_eq!(copy.dump(), node.dump(), "{source}");
        // the tree form also shows the null-safe and null-coalescing flags
        assert_eq!(copy.tree(), node.tree(), "{source}");
        assert_eq!(
            copy.dump_with(Dialect::Js),
            node.dump_with(Dialect::Js),
            "{source}"
        );
    }
}

#[test]
fn transform_with_nothing_to_replace_is_a_round_trip() {
    for (source, node) in trees() {
        let copy = node.transform(&mut |_| None);
        assert_eq!(copy.dump(), node.dump(), "{source}");
        assert_eq!(copy.tree(), node.tree(), "{source}");
    }
}

#[test]
fn map_children_rebuilds_one_level() {
    for (source, node) in trees() {
        let copy = node.map_children(Node::clone);
        assert_eq!(copy.tree(), node.tree(), "{source}");
    }
    let node = tree("a + b");
    let shifted = node.map_children(|c| match c {
        Node::Name(n) => Node::name(format!("{n}{n}")),
        other => other.clone(),
    });
    assert_eq!(shifted.dump(), "(aa + bb)");
    // only the direct children
    let nested = tree("-(a + b)").map_children(|c| match c {
        Node::Name(_) => Node::name("x"),
        other => other.clone(),
    });
    assert_eq!(nested.dump(), "(- (a + b))");
}

#[test]
fn map_works_bottom_up() {
    let node = tree("a + b * 2");
    let mut order = Vec::new();
    node.map(&mut |n| {
        order.push(n.dump());
        n
    });
    assert_eq!(order, ["a", "b", "2", "(b * 2)", "(a + (b * 2))"]);

    // rename the variables, fold `x * 1`
    let renamed = tree("price * 1 + qty").map(&mut |n| match n {
        Node::Name(name) => Node::name(format!("order_{name}")),
        Node::Binary {
            operator,
            left,
            right,
        } if operator == "*"
            && matches!(&*right, Node::Constant(c) if matches!(c.value, Value::Int(1))) =>
        {
            *left
        }
        other => other,
    });
    assert_eq!(renamed.dump(), "(order_price + order_qty)");
}

#[test]
fn transform_replaces_top_down() {
    let node = tree("a && (limit > 1 || b.c) ? f(limit) : g");
    let inlined = node.transform(&mut |n| match n {
        Node::Name(name) if name == "limit" => Some(Node::constant(100)),
        _ => None,
    });
    assert_eq!(inlined.dump(), "((a && ((100 > 1) || b.c)) ? f(100) : g)");

    // a replacement is final: its children are not visited again
    let mut calls = 0;
    let replaced = tree("a + b").transform(&mut |n| {
        calls += 1;
        match n {
            Node::Binary { .. } => Some(tree("a + a")),
            _ => None,
        }
    });
    assert_eq!(replaced.dump(), "(a + a)");
    assert_eq!(calls, 1);
}

#[test]
fn rewritten_trees_still_evaluate_and_analyze() {
    use expression_language::Values;
    let el = ExpressionLanguage::new();
    let node = tree("a + limit");
    let inlined = node.transform(&mut |n| match n {
        Node::Name(name) if name == "limit" => Some(Node::constant(40)),
        _ => None,
    });
    let mut values = Values::new();
    values.insert("a".into(), Value::Int(2));
    assert_eq!(
        el.evaluate_nodes(&inlined, &values).unwrap(),
        Value::Int(42)
    );
    assert_eq!(Analysis::of(&inlined).variable_names(), ["a"]);
}

#[test]
fn null_safe_and_null_coalescing_flags_survive_a_rewrite() {
    let node = tree("a?.b.c ?? d?.[e]");
    let copy = node.map(&mut |n| n);
    assert_eq!(copy.tree(), node.tree());
    assert!(copy.tree().contains("is_null_coalesce: true"));
    assert!(copy.tree().contains("is_null_safe: true"));
    // rebuilding does not mark anything that was not marked
    let plain = tree("a.b ?? 1");
    let moved = plain.map_children(Node::clone);
    assert_eq!(moved.tree(), plain.tree());
    let unmarked = Node::NullCoalesce {
        expr1: Box::new(Node::get_attr(
            Node::name("a"),
            Node::identifier("b", false),
            vec![],
            GetAttrType::Property,
            false,
        )),
        expr2: Box::new(Node::constant(1)),
    };
    assert_eq!(unmarked.map(&mut |n| n).tree(), unmarked.tree());
}

#[test]
fn list_arrays_keep_their_implicit_index() {
    let node = tree("[a, b]");
    let copy = node.map(&mut |n| n);
    assert_eq!(copy.dump(), "[a, b]");
    if let Node::Array(mut array) = copy {
        array.add_element(Node::name("c"), None);
        assert_eq!(Node::Array(array).dump(), "[a, b, c]");
    } else {
        panic!("not an array");
    }
}

#[test]
fn trees_built_by_hand_are_traversed_too() {
    let node = Node::binary(
        "+",
        Node::function("max", vec![Node::constant(1), Node::name("x")]),
        Node::constant("s"),
    );
    let mut strings = Strings::default();
    node.accept(&mut strings);
    assert_eq!(strings.0, ["s"]);
    assert_eq!(node.node_count(), 5);
}
