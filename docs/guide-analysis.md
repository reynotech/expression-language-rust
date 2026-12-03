# Static analysis and the visitor

Experimental, see [`STABILITY.md`](../STABILITY.md). Runnable version:
[`examples/form_builder.rs`](../examples/form_builder.rs).

`analyze` parses an expression (any variable and function is accepted) and reports what it depends on without
evaluating it.

```rust
use expression_language::ExpressionLanguage;

let source = "order.total > threshold && user.active";
let analysis = ExpressionLanguage::new().analyze(source)?;

assert_eq!(analysis.variable_names(), ["order", "threshold", "user"]);
assert_eq!(analysis.property_paths(), ["order.total", "user.active"]);
// the right side of `&&` may not run
assert_eq!(analysis.definite_property_paths(), ["order.total"]);
assert_eq!(analysis.potential_property_paths(), ["user.active"]);

let span = analysis.properties[1].occurrences[0].span.unwrap();
assert_eq!(span.slice(source), "user.active");
# Ok::<(), expression_language::Error>(())
```

An `Analysis` also lists functions, methods (with their receiver), operators, literals, constant references,
index accesses and **`dynamic_dependencies`**: accesses that cannot be resolved statically (`items[i]`,
`f(x).name`). A dependency tracker must treat those as "depends on anything below that point". `report()` and
`Display` give a human summary; with the `serde` feature the result is serializable.

## Walking the tree

Implement the hooks you need of `Visitor`. `Flow::Skip` prunes a subtree and `Flow::Stop` ends the traversal.
`Node::walk` does the same with a closure.

```rust
use expression_language::visitor::{Flow, NodeContext, Visitor};
use expression_language::{ExpressionLanguage, Node};

#[derive(Default)]
struct Calls(Vec<String>);

impl Visitor for Calls {
    fn enter_function(&mut self, name: &str, _args: &[Node], _cx: &NodeContext) -> Flow {
        self.0.push(name.to_owned());
        Flow::Continue
    }
}

let parsed = ExpressionLanguage::new().parse("max(a, min(b, c))", &[], 3)?;
let mut calls = Calls::default();
parsed.nodes().accept(&mut calls);
assert_eq!(calls.0, ["max", "min"]);
# Ok::<(), expression_language::Error>(())
```

The flags value `3` is `IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS`.

## Rewriting

`Node::map` rebuilds the tree bottom-up; `Node::transform` works top-down and replaces whole subtrees. Both
return a new tree.

```rust
use expression_language::{ExpressionLanguage, Node, Value, Values};

let el = ExpressionLanguage::new();
let parsed = el.parse("price * qty > limit", &[], 3)?;
let inlined = parsed.nodes().transform(&mut |node| match node {
    Node::Name(name) if name == "limit" => Some(Node::constant(100)),
    _ => None,
});

let values = Values::from_iter([("price".to_owned(), Value::Int(30)), ("qty".to_owned(), Value::Int(4))]);
assert_eq!(el.evaluate_nodes(&inlined, &values)?, Value::Bool(true));
# Ok::<(), expression_language::Error>(())
```

Nodes carry no positions. `Parser::parse_with_spans` returns a side table (`SpanMap`) indexed by the pre-order
position of each node.
