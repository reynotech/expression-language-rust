//! Traversing and rewriting expression trees without evaluating them.
//!
//! [`Node`] is a plain enum, so any analysis can `match` on it, but writing the
//! recursion again for each analysis is tedious and easy to get wrong. This
//! module offers:
//!
//! * the [`Visitor`] trait with a pre-order (`enter_*`) and a post-order
//!   (`leave_*`) hook per kind of node, all of them optional, and
//!   [`Node::accept`] to drive it. Hooks return a [`Flow`] to skip a subtree or
//!   stop the whole walk;
//! * [`Node::walk`], the same with a closure, and small helpers
//!   ([`pre_order`](Node::pre_order), [`node_count`](Node::node_count),
//!   [`depth`](Node::depth));
//! * [`Node::map`], [`Node::transform`] and [`Node::map_children`] to build a
//!   new tree out of an existing one.
//!
//! The traversal order is the one of [`Node::children`]: a node, then its
//! children from the first to the last (for `a.b(c)`: the receiver `a`, the
//! name `b`, then the arguments). The position of a node in that order is its
//! *pre-order index*, given by [`NodeContext::index`]; it is also the key of a
//! [`SpanMap`](crate::span::SpanMap) and of the
//! [`Analysis`](crate::analysis::Analysis) spans.
//!
//! Method and property names are [`Node::Constant`]s with
//! `is_identifier == true`; they are visited like any other child.
//!
//! # Collecting data
//!
//! ```
//! use expression_language::visitor::{Flow, NodeContext, Visitor};
//! use expression_language::{ConstantNode, ExpressionLanguage, Value};
//!
//! /// Every string literal of an expression, in source order.
//! #[derive(Default)]
//! struct Strings(Vec<String>);
//!
//! impl Visitor for Strings {
//!     fn visit_constant(&mut self, node: &ConstantNode, _cx: &NodeContext) -> Flow {
//!         if let (Value::String(s), false) = (&node.value, node.is_identifier) {
//!             self.0.push(s.clone());
//!         }
//!         Flow::Continue
//!     }
//! }
//!
//! let el = ExpressionLanguage::new();
//! let parsed = el.parse("status in ['new', 'open'] and user.role == \"admin\"", &[], 3)?;
//! let mut strings = Strings::default();
//! parsed.nodes().accept(&mut strings);
//! assert_eq!(strings.0, ["new", "open", "admin"]);
//! # Ok::<(), expression_language::Error>(())
//! ```
//!
//! # Rewriting
//!
//! ```
//! use expression_language::{ExpressionLanguage, Node};
//!
//! let el = ExpressionLanguage::new();
//! let tree = el.parse("price * qty > limit", &[], 3)?.nodes().clone();
//! // inline a variable
//! let inlined = tree.transform(&mut |node| match node {
//!     Node::Name(name) if name == "limit" => Some(Node::constant(100)),
//!     _ => None,
//! });
//! assert_eq!(inlined.dump(), "((price * qty) > 100)");
//! # Ok::<(), expression_language::Error>(())
//! ```

use crate::node::{ArrayNode, ConstantNode, GetAttrNode, Node};

/// What a [`Visitor`] hook asks the traversal to do next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flow {
    /// Go on: visit the children, then the next node.
    #[default]
    Continue,
    /// Do not visit the children of this node. Its `leave_*` hooks are still
    /// called, so enter/leave pairs stay balanced. Returned by a `leave_*` or
    /// a `visit_*` hook, it is the same as [`Continue`](Flow::Continue).
    Skip,
    /// End the traversal now: no other hook is called.
    Stop,
}

/// Where the node being visited is in the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeContext {
    /// The pre-order index of the node, `0` for the root. Indexes count the
    /// nodes of skipped subtrees too, so they do not depend on what a visitor
    /// skips.
    pub index: usize,
    /// The number of ancestors: `0` for the root.
    pub depth: usize,
    /// The pre-order index of the parent, `None` for the root.
    pub parent: Option<usize>,
}

/// Hooks called while a tree is traversed, see [`Node::accept`].
///
/// Every method has a default implementation that does nothing and returns
/// [`Flow::Continue`], so a visitor implements only the hooks it needs.
///
/// Leaves ([`Node::Constant`], [`Node::Name`], [`Node::NullCoalescedName`])
/// have one `visit_*` hook. The other kinds have `enter_*` (before the
/// children) and `leave_*` (after them). [`enter_node`](Visitor::enter_node)
/// and [`leave_node`](Visitor::leave_node) are called for every node, around
/// the specific hooks.
///
/// ```
/// use expression_language::visitor::{Flow, NodeContext, Visitor};
/// use expression_language::{ExpressionLanguage, Node};
///
/// /// Counts the nodes, not looking inside function calls.
/// struct Shallow(usize);
///
/// impl Visitor for Shallow {
///     fn enter_node(&mut self, _node: &Node, _cx: &NodeContext) -> Flow {
///         self.0 += 1;
///         Flow::Continue
///     }
///     fn enter_function(&mut self, _name: &str, _args: &[Node], _cx: &NodeContext) -> Flow {
///         Flow::Skip
///     }
/// }
///
/// let parsed = ExpressionLanguage::new().parse("a + max(b, c)", &[], 3)?;
/// let mut v = Shallow(0);
/// parsed.nodes().accept(&mut v);
/// assert_eq!(v.0, 3); // a + max(..), a, max(..)
/// # Ok::<(), expression_language::Error>(())
/// ```
#[allow(unused_variables)]
pub trait Visitor {
    /// Before any node, before its specific `enter_*`/`visit_*` hook.
    fn enter_node(&mut self, node: &Node, cx: &NodeContext) -> Flow {
        Flow::Continue
    }
    /// After any node, after its specific `leave_*` hook.
    fn leave_node(&mut self, node: &Node, cx: &NodeContext) -> Flow {
        Flow::Continue
    }

    /// A literal, or the name of a property or method (`is_identifier`).
    fn visit_constant(&mut self, node: &ConstantNode, cx: &NodeContext) -> Flow {
        Flow::Continue
    }
    /// A variable.
    fn visit_name(&mut self, name: &str, cx: &NodeContext) -> Flow {
        Flow::Continue
    }
    /// A variable that is not defined and guarded by `??`.
    fn visit_null_coalesced_name(&mut self, name: &str, cx: &NodeContext) -> Flow {
        Flow::Continue
    }

    /// Before the operand of `-x`, `not x`...
    fn enter_unary(&mut self, operator: &str, operand: &Node, cx: &NodeContext) -> Flow {
        Flow::Continue
    }
    /// After the operand of `-x`, `not x`...
    fn leave_unary(&mut self, operator: &str, operand: &Node, cx: &NodeContext) -> Flow {
        Flow::Continue
    }

    /// Before the operands of `left op right`.
    fn enter_binary(
        &mut self,
        operator: &str,
        left: &Node,
        right: &Node,
        cx: &NodeContext,
    ) -> Flow {
        Flow::Continue
    }
    /// After the operands of `left op right`.
    fn leave_binary(
        &mut self,
        operator: &str,
        left: &Node,
        right: &Node,
        cx: &NodeContext,
    ) -> Flow {
        Flow::Continue
    }

    /// Before the parts of `expr1 ? expr2 : expr3` (`expr2` is `None` for `expr1 ?: expr3`).
    fn enter_conditional(
        &mut self,
        expr1: &Node,
        expr2: Option<&Node>,
        expr3: &Node,
        cx: &NodeContext,
    ) -> Flow {
        Flow::Continue
    }
    /// After the parts of `expr1 ? expr2 : expr3`.
    fn leave_conditional(
        &mut self,
        expr1: &Node,
        expr2: Option<&Node>,
        expr3: &Node,
        cx: &NodeContext,
    ) -> Flow {
        Flow::Continue
    }

    /// Before the operands of `expr1 ?? expr2`.
    fn enter_null_coalesce(&mut self, expr1: &Node, expr2: &Node, cx: &NodeContext) -> Flow {
        Flow::Continue
    }
    /// After the operands of `expr1 ?? expr2`.
    fn leave_null_coalesce(&mut self, expr1: &Node, expr2: &Node, cx: &NodeContext) -> Flow {
        Flow::Continue
    }

    /// Before the parts of `a.b`, `a.b(c)`, `a[b]`: receiver, attribute, arguments.
    fn enter_get_attr(&mut self, node: &GetAttrNode, cx: &NodeContext) -> Flow {
        Flow::Continue
    }
    /// After the parts of `a.b`, `a.b(c)`, `a[b]`.
    fn leave_get_attr(&mut self, node: &GetAttrNode, cx: &NodeContext) -> Flow {
        Flow::Continue
    }

    /// Before the arguments of a call `name(arguments)`.
    fn enter_function(&mut self, name: &str, arguments: &[Node], cx: &NodeContext) -> Flow {
        Flow::Continue
    }
    /// After the arguments of a call `name(arguments)`.
    fn leave_function(&mut self, name: &str, arguments: &[Node], cx: &NodeContext) -> Flow {
        Flow::Continue
    }

    /// Before the keys and values of an array or hash literal.
    fn enter_array(&mut self, array: &ArrayNode, cx: &NodeContext) -> Flow {
        Flow::Continue
    }
    /// After the keys and values of an array or hash literal.
    fn leave_array(&mut self, array: &ArrayNode, cx: &NodeContext) -> Flow {
        Flow::Continue
    }
}

struct Walker<'v, V: ?Sized> {
    visitor: &'v mut V,
    next: usize,
}

impl<V: Visitor + ?Sized> Walker<'_, V> {
    fn walk(&mut self, node: &Node, depth: usize, parent: Option<usize>) -> Flow {
        let index = self.next;
        self.next += 1;
        let cx = NodeContext {
            index,
            depth,
            parent,
        };

        let mut skip = false;
        for flow in [self.visitor.enter_node(node, &cx), self.enter(node, &cx)] {
            match flow {
                Flow::Stop => return Flow::Stop,
                Flow::Skip => skip = true,
                Flow::Continue => {}
            }
        }
        if skip {
            self.next += node.node_count() - 1;
        } else {
            for child in node.children() {
                if self.walk(child, depth + 1, Some(index)) == Flow::Stop {
                    return Flow::Stop;
                }
            }
        }
        if self.leave(node, &cx) == Flow::Stop {
            return Flow::Stop;
        }
        match self.visitor.leave_node(node, &cx) {
            Flow::Stop => Flow::Stop,
            _ => Flow::Continue,
        }
    }

    fn enter(&mut self, node: &Node, cx: &NodeContext) -> Flow {
        let v = &mut *self.visitor;
        match node {
            Node::Constant(c) => v.visit_constant(c, cx),
            Node::Name(n) => v.visit_name(n, cx),
            Node::NullCoalescedName(n) => v.visit_null_coalesced_name(n, cx),
            Node::Unary { operator, node } => v.enter_unary(operator, node, cx),
            Node::Binary {
                operator,
                left,
                right,
            } => v.enter_binary(operator, left, right, cx),
            Node::Conditional {
                expr1,
                expr2,
                expr3,
            } => v.enter_conditional(expr1, expr2.as_deref(), expr3, cx),
            Node::NullCoalesce { expr1, expr2 } => v.enter_null_coalesce(expr1, expr2, cx),
            Node::GetAttr(g) => v.enter_get_attr(g, cx),
            Node::Function { name, arguments } => v.enter_function(name, arguments, cx),
            Node::Array(a) => v.enter_array(a, cx),
        }
    }

    fn leave(&mut self, node: &Node, cx: &NodeContext) -> Flow {
        let v = &mut *self.visitor;
        match node {
            Node::Constant(_) | Node::Name(_) | Node::NullCoalescedName(_) => Flow::Continue,
            Node::Unary { operator, node } => v.leave_unary(operator, node, cx),
            Node::Binary {
                operator,
                left,
                right,
            } => v.leave_binary(operator, left, right, cx),
            Node::Conditional {
                expr1,
                expr2,
                expr3,
            } => v.leave_conditional(expr1, expr2.as_deref(), expr3, cx),
            Node::NullCoalesce { expr1, expr2 } => v.leave_null_coalesce(expr1, expr2, cx),
            Node::GetAttr(g) => v.leave_get_attr(g, cx),
            Node::Function { name, arguments } => v.leave_function(name, arguments, cx),
            Node::Array(a) => v.leave_array(a, cx),
        }
    }
}

/// A [`Visitor`] made of a closure called on entering every node.
struct Closure<F>(F);

impl<F: FnMut(&Node, &NodeContext) -> Flow> Visitor for Closure<F> {
    fn enter_node(&mut self, node: &Node, cx: &NodeContext) -> Flow {
        (self.0)(node, cx)
    }
}

impl Node {
    /// Traverses the tree depth-first with a [`Visitor`]: `enter_*` hooks
    /// before the children of a node, `leave_*` hooks after them.
    ///
    /// Returns [`Flow::Stop`] when a hook stopped the traversal, and
    /// [`Flow::Continue`] when the whole tree was visited.
    ///
    /// ```
    /// use expression_language::visitor::{Flow, NodeContext, Visitor};
    /// use expression_language::ExpressionLanguage;
    ///
    /// #[derive(Default)]
    /// struct Variables(Vec<String>);
    /// impl Visitor for Variables {
    ///     fn visit_name(&mut self, name: &str, _cx: &NodeContext) -> Flow {
    ///         self.0.push(name.to_owned());
    ///         // one is enough
    ///         Flow::Stop
    ///     }
    /// }
    ///
    /// let parsed = ExpressionLanguage::new().parse("a + b", &[], 3)?;
    /// let mut v = Variables::default();
    /// assert_eq!(parsed.nodes().accept(&mut v), Flow::Stop);
    /// assert_eq!(v.0, ["a"]);
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn accept<V: Visitor + ?Sized>(&self, visitor: &mut V) -> Flow {
        Walker { visitor, next: 0 }.walk(self, 0, None)
    }

    /// Calls `f` on every node in pre-order (a node before its children).
    /// `f` can [skip](Flow::Skip) a subtree or [stop](Flow::Stop) the walk.
    ///
    /// ```
    /// use expression_language::visitor::Flow;
    /// use expression_language::{ExpressionLanguage, Node};
    ///
    /// let parsed = ExpressionLanguage::new().parse("f(a) + b", &[], 3)?;
    /// let mut names = Vec::new();
    /// parsed.nodes().walk(|node, _cx| {
    ///     if let Node::Name(n) = node {
    ///         names.push(n.clone());
    ///     }
    ///     Flow::Continue
    /// });
    /// assert_eq!(names, ["a", "b"]);
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn walk<F>(&self, f: F) -> Flow
    where
        F: FnMut(&Node, &NodeContext) -> Flow,
    {
        self.accept(&mut Closure(f))
    }

    /// Every node of the tree in pre-order: the position in the returned
    /// vector is the pre-order index of the node.
    ///
    /// ```
    /// use expression_language::ExpressionLanguage;
    ///
    /// let parsed = ExpressionLanguage::new().parse("a + f(b)", &[], 3)?;
    /// let dumps: Vec<String> = parsed.nodes().pre_order().iter().map(|n| n.dump()).collect();
    /// assert_eq!(dumps, ["(a + f(b))", "a", "f(b)", "b"]);
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn pre_order(&self) -> Vec<&Node> {
        let mut out = Vec::new();
        fn go<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
            out.push(node);
            for child in node.children() {
                go(child, out);
            }
        }
        go(self, &mut out);
        out
    }

    /// The number of nodes of the tree, this one included. Counted over
    /// [`children`](Node::children): the name of a property is a node, a
    /// `a ?: b` has two children.
    ///
    /// ```
    /// use expression_language::ExpressionLanguage;
    ///
    /// let parsed = ExpressionLanguage::new().parse("order.total > 10", &[], 3)?;
    /// // `>`, `order.total`, `order`, `total`, `10`
    /// assert_eq!(parsed.nodes().node_count(), 5);
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn node_count(&self) -> usize {
        1 + self
            .children()
            .into_iter()
            .map(Node::node_count)
            .sum::<usize>()
    }

    /// The depth of the tree: `1` for a leaf, one more than the deepest child
    /// otherwise. Counted over [`children`](Node::children), unlike the
    /// nesting limits of the parser, which count the arguments of a call one
    /// level deeper.
    ///
    /// ```
    /// use expression_language::ExpressionLanguage;
    ///
    /// let parsed = ExpressionLanguage::new().parse("a + b * c", &[], 3)?;
    /// assert_eq!(parsed.nodes().depth(), 3);
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn depth(&self) -> usize {
        1 + self
            .children()
            .into_iter()
            .map(Node::depth)
            .max()
            .unwrap_or(0)
    }

    /// A copy of the node whose direct children went through `f`. Everything
    /// else (operators, names, null-safe and null-coalescing flags) is kept.
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Node};
    ///
    /// let parsed = ExpressionLanguage::new().parse("a + b", &[], 3)?;
    /// let swapped = match parsed.nodes() {
    ///     Node::Binary { operator, left, right } => {
    ///         Node::binary(operator.clone(), (**right).clone(), (**left).clone())
    ///     }
    ///     _ => unreachable!(),
    /// };
    /// let renamed = parsed.nodes().map_children(|child| match child {
    ///     Node::Name(n) => Node::name(n.to_uppercase()),
    ///     other => other.clone(),
    /// });
    /// assert_eq!(swapped.dump(), "(b + a)");
    /// assert_eq!(renamed.dump(), "(A + B)");
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn map_children<F>(&self, mut f: F) -> Node
    where
        F: FnMut(&Node) -> Node,
    {
        match self {
            Node::Constant(_) | Node::Name(_) | Node::NullCoalescedName(_) => self.clone(),
            Node::Unary { operator, node } => Node::Unary {
                operator: operator.clone(),
                node: Box::new(f(node)),
            },
            Node::Binary {
                operator,
                left,
                right,
            } => Node::Binary {
                operator: operator.clone(),
                left: Box::new(f(left)),
                right: Box::new(f(right)),
            },
            Node::Conditional {
                expr1,
                expr2,
                expr3,
            } => Node::Conditional {
                expr1: Box::new(f(expr1)),
                expr2: expr2.as_deref().map(|e| Box::new(f(e))),
                expr3: Box::new(f(expr3)),
            },
            // not `Node::null_coalesce`, which marks the accesses of `expr1`
            Node::NullCoalesce { expr1, expr2 } => Node::NullCoalesce {
                expr1: Box::new(f(expr1)),
                expr2: Box::new(f(expr2)),
            },
            Node::GetAttr(g) => Node::GetAttr(Box::new(GetAttrNode {
                node: f(&g.node),
                attribute: f(&g.attribute),
                arguments: g.arguments.iter().map(&mut f).collect(),
                kind: g.kind,
                is_null_coalesce: g.is_null_coalesce,
                is_null_safe: g.is_null_safe,
            })),
            Node::Function { name, arguments } => Node::Function {
                name: name.clone(),
                arguments: arguments.iter().map(&mut f).collect(),
            },
            Node::Array(a) => Node::Array(
                a.with_pairs(
                    a.pairs()
                        .iter()
                        .map(|(k, v)| {
                            let k = f(k);
                            (k, f(v))
                        })
                        .collect(),
                ),
            ),
        }
    }

    /// A new tree in which every node was replaced by `f`, children first:
    /// `f` receives each node after its children were rewritten, and returns
    /// the node to use in its place.
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Node};
    ///
    /// let parsed = ExpressionLanguage::new().parse("a + 1", &[], 3)?;
    /// // every variable becomes `ctx.<name>`
    /// let scoped = parsed.nodes().map(&mut |node| match node {
    ///     Node::Name(n) => Node::get_attr(
    ///         Node::name("ctx"),
    ///         Node::identifier(n, false),
    ///         vec![],
    ///         expression_language::GetAttrType::Property,
    ///         false,
    ///     ),
    ///     other => other,
    /// });
    /// assert_eq!(scoped.dump(), "(ctx.a + 1)");
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn map<F>(&self, f: &mut F) -> Node
    where
        F: FnMut(Node) -> Node,
    {
        let rebuilt = self.map_children(|child| child.map(&mut *f));
        f(rebuilt)
    }

    /// A new tree built top-down: `f` is called on each node before its
    /// children; when it returns `Some(replacement)` the replacement is used
    /// as is (its children are not visited), when it returns `None` the node
    /// is kept and its children are rewritten in turn.
    ///
    /// With `|_| None` the result is a copy, so `tree.transform(..).dump()`
    /// equals `tree.dump()`.
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Node};
    ///
    /// let parsed = ExpressionLanguage::new().parse("a and b.c", &[], 3)?;
    /// let copy = parsed.nodes().transform(&mut |_| None);
    /// assert_eq!(copy.dump(), parsed.nodes().dump());
    ///
    /// let replaced = parsed.nodes().transform(&mut |node| match node {
    ///     Node::GetAttr(_) => Some(Node::constant(true)),
    ///     _ => None,
    /// });
    /// assert_eq!(replaced.dump(), "(a and true)");
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn transform<F>(&self, f: &mut F) -> Node
    where
        F: FnMut(&Node) -> Option<Node>,
    {
        match f(self) {
            Some(replacement) => replacement,
            None => self.map_children(|child| child.transform(&mut *f)),
        }
    }
}
