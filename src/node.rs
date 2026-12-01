//! The abstract syntax tree.

use crate::function::Dialect;
use crate::js;
use crate::ops::float_repr;
use crate::value::{Array, Key, Value};

/// How a [`GetAttrNode`] reads its attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum GetAttrType {
    /// `foo.bar`
    Property = 1,
    /// `foo.bar()`
    Method = 2,
    /// `foo[bar]`
    Array = 3,
}

/// A literal. With `is_identifier`, it is a property/method name.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ConstantNode {
    pub value: Value,
    pub is_identifier: bool,
    pub is_null_safe: bool,
}

/// `node.attr`, `node.attr(args)`, `node[attr]` and their null-safe forms.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GetAttrNode {
    pub node: Node,
    pub attribute: Node,
    pub arguments: Vec<Node>,
    pub kind: GetAttrType,
    pub is_null_coalesce: bool,
    pub is_null_safe: bool,
}

/// A list or hash literal: `[1, 2]`, `{a: 1}`.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ArrayNode {
    pub(crate) pairs: Vec<(Node, Node)>,
    index: i64,
}

impl ArrayNode {
    pub fn new() -> Self {
        ArrayNode {
            pairs: Vec::new(),
            index: -1,
        }
    }

    /// Adds an element; without a key, the next integer index is used.
    pub fn add_element(&mut self, value: Node, key: Option<Node>) {
        let key = key.unwrap_or_else(|| {
            self.index += 1;
            Node::constant(Value::Int(self.index))
        });
        self.pairs.push((key, value));
    }

    pub fn pairs(&self) -> &[(Node, Node)] {
        &self.pairs
    }

    /// The same array (and the same next implicit index) with other pairs, to
    /// rebuild a tree, see [`Node::map`].
    pub(crate) fn with_pairs(&self, pairs: Vec<(Node, Node)>) -> ArrayNode {
        ArrayNode {
            pairs,
            index: self.index,
        }
    }
}

/// A node of the expression tree.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Node {
    Constant(ConstantNode),
    /// A variable (the name used in the compiled code).
    Name(String),
    /// A variable guarded by `??` that is not defined: always `null`.
    NullCoalescedName(String),
    Unary {
        operator: String,
        node: Box<Node>,
    },
    Binary {
        operator: String,
        left: Box<Node>,
        right: Box<Node>,
    },
    /// `expr1 ? expr2 : expr3`; `expr2` is `None` for `expr1 ?: expr3`.
    Conditional {
        expr1: Box<Node>,
        expr2: Option<Box<Node>>,
        expr3: Box<Node>,
    },
    NullCoalesce {
        expr1: Box<Node>,
        expr2: Box<Node>,
    },
    GetAttr(Box<GetAttrNode>),
    Function {
        name: String,
        arguments: Vec<Node>,
    },
    Array(ArrayNode),
}

impl Node {
    pub fn constant(value: impl Into<Value>) -> Node {
        Node::Constant(ConstantNode {
            value: value.into(),
            is_identifier: false,
            is_null_safe: false,
        })
    }

    /// A property or method name.
    pub fn identifier(name: impl Into<String>, is_null_safe: bool) -> Node {
        Node::Constant(ConstantNode {
            value: Value::String(name.into()),
            is_identifier: true,
            is_null_safe,
        })
    }

    pub fn name(name: impl Into<String>) -> Node {
        Node::Name(name.into())
    }

    pub fn unary(operator: impl Into<String>, node: Node) -> Node {
        Node::Unary {
            operator: operator.into(),
            node: Box::new(node),
        }
    }

    pub fn binary(operator: impl Into<String>, left: Node, right: Node) -> Node {
        Node::Binary {
            operator: operator.into(),
            left: Box::new(left),
            right: Box::new(right),
        }
    }

    pub fn conditional(expr1: Node, expr2: Option<Node>, expr3: Node) -> Node {
        Node::Conditional {
            expr1: Box::new(expr1),
            expr2: expr2.map(Box::new),
            expr3: Box::new(expr3),
        }
    }

    /// `expr1 ?? expr2`. Marks the property/array accesses of `expr1` as
    /// null-coalescing so that they do not fail on missing data.
    pub fn null_coalesce(mut expr1: Node, expr2: Node) -> Node {
        mark_null_coalesce(&mut expr1);
        Node::NullCoalesce {
            expr1: Box::new(expr1),
            expr2: Box::new(expr2),
        }
    }

    pub fn function(name: impl Into<String>, arguments: Vec<Node>) -> Node {
        Node::Function {
            name: name.into(),
            arguments,
        }
    }

    pub fn get_attr(
        node: Node,
        attribute: Node,
        arguments: Vec<Node>,
        kind: GetAttrType,
        is_null_safe: bool,
    ) -> Node {
        Node::GetAttr(Box::new(GetAttrNode {
            node,
            attribute,
            arguments,
            kind,
            is_null_coalesce: false,
            is_null_safe: kind == GetAttrType::Array && is_null_safe,
        }))
    }

    pub fn array(node: ArrayNode) -> Node {
        Node::Array(node)
    }

    /// The direct children of the node (in PHP's `$nodes` order).
    pub fn children(&self) -> Vec<&Node> {
        match self {
            Node::Constant(_) | Node::Name(_) | Node::NullCoalescedName(_) => vec![],
            Node::Unary { node, .. } => vec![node],
            Node::Binary { left, right, .. } => vec![left, right],
            Node::Conditional {
                expr1,
                expr2,
                expr3,
            } => {
                let mut v: Vec<&Node> = vec![expr1];
                if let Some(e) = expr2 {
                    v.push(e);
                }
                v.push(expr3);
                v
            }
            Node::NullCoalesce { expr1, expr2 } => vec![expr1, expr2],
            Node::GetAttr(g) => {
                let mut v = vec![&g.node, &g.attribute];
                v.extend(g.arguments.iter());
                v
            }
            Node::Function { arguments, .. } => arguments.iter().collect(),
            Node::Array(a) => a.pairs.iter().flat_map(|(k, v)| [k, v]).collect(),
        }
    }

    /// Dumps the node back to expression syntax, e.g. `(a + 1)`.
    pub fn dump(&self) -> String {
        self.dump_with(Dialect::Php)
    }

    /// Dumps the node back to expression syntax the way the given dialect's
    /// implementation does. [`Dialect::Js`] follows the TypeScript port:
    /// `a ?? b` is dumped without outer parentheses, hash literals list their
    /// keys in JavaScript object order, always quoted (`{"0": "b", "b": "a"}`),
    /// and numbers are formatted like `String(number)`.
    pub fn dump_with(&self, dialect: Dialect) -> String {
        let mut out = String::new();
        self.dump_into_with(&mut out, dialect);
        out
    }

    pub(crate) fn dump_into_with(&self, out: &mut String, d: Dialect) {
        match self {
            Node::Constant(c) => dump_constant(c, out, d),
            Node::Name(n) => out.push_str(n),
            Node::NullCoalescedName(n) => {
                out.push_str(n);
                out.push_str(" ?? null");
            }
            Node::Unary { operator, node } => {
                out.push('(');
                out.push_str(operator);
                out.push(' ');
                node.dump_into_with(out, d);
                out.push(')');
            }
            Node::Binary {
                operator,
                left,
                right,
            } => {
                out.push('(');
                left.dump_into_with(out, d);
                out.push(' ');
                out.push_str(operator);
                out.push(' ');
                right.dump_into_with(out, d);
                out.push(')');
            }
            Node::Conditional {
                expr1,
                expr2,
                expr3,
            } => {
                out.push('(');
                expr1.dump_into_with(out, d);
                match expr2 {
                    None => out.push_str(" ?: "),
                    Some(e) => {
                        out.push_str(" ? ");
                        e.dump_into_with(out, d);
                        out.push_str(" : ");
                    }
                }
                expr3.dump_into_with(out, d);
                out.push(')');
            }
            Node::NullCoalesce { expr1, expr2 } => {
                let js = d == Dialect::Js;
                out.push_str(if js { "(" } else { "((" });
                expr1.dump_into_with(out, d);
                out.push_str(") ?? (");
                expr2.dump_into_with(out, d);
                out.push_str(if js { ")" } else { "))" });
            }
            Node::GetAttr(g) => dump_get_attr(g, out, d),
            Node::Function { name, arguments } => {
                out.push_str(name);
                out.push('(');
                dump_list(arguments, out, d);
                out.push(')');
            }
            Node::Array(a) => dump_array(a, out, d),
        }
    }
}

impl Node {
    /// The tree form of the node, like PHP's `Node::__toString()`:
    ///
    /// ```text
    /// FunctionNode(name: 'f')
    ///     Node(
    ///         ConstantNode(value: 'foo')
    ///     )
    /// )
    /// ```
    ///
    /// Attributes are rendered with `var_export()` (newlines removed). The
    /// arguments of a function call are wrapped in a generic `Node`, and the
    /// ones of a method call in an `ArgumentsNode`, like Symfony's tree.
    /// `Display` is [`dump`](Self::dump), the expression syntax.
    pub fn tree(&self) -> String {
        self.tree_repr().render()
    }

    /// The tree form of a generic Symfony `Node` holding `children` (the
    /// class Symfony uses for call arguments), e.g. `Node(\n    ConstantNode(value: 'foo')\n)`.
    pub fn tree_of(children: &[Node]) -> String {
        TreeRepr {
            class: "Node".to_owned(),
            attrs: vec![],
            children: children.iter().map(Node::tree_repr).collect(),
        }
        .render()
    }

    fn tree_repr(&self) -> TreeRepr {
        fn t(class: &str, attrs: Vec<(&str, String)>, children: Vec<TreeRepr>) -> TreeRepr {
            TreeRepr {
                class: class.to_owned(),
                attrs: attrs
                    .into_iter()
                    .map(|(k, v)| format!("{}: {}", k, v))
                    .collect(),
                children,
            }
        }
        fn s(v: &str) -> String {
            var_export_string(v)
        }
        match self {
            Node::Constant(c) => t(
                "ConstantNode",
                vec![("value", var_export_inline(&c.value))],
                vec![],
            ),
            Node::Name(n) => t("NameNode", vec![("name", s(n))], vec![]),
            Node::NullCoalescedName(n) => t("NullCoalescedNameNode", vec![("name", s(n))], vec![]),
            Node::Unary { operator, node } => t(
                "UnaryNode",
                vec![("operator", s(operator))],
                vec![node.tree_repr()],
            ),
            Node::Binary {
                operator,
                left,
                right,
            } => t(
                "BinaryNode",
                vec![("operator", s(operator))],
                vec![left.tree_repr(), right.tree_repr()],
            ),
            Node::Conditional {
                expr1,
                expr2,
                expr3,
            } => t(
                "ConditionalNode",
                vec![],
                vec![
                    expr1.tree_repr(),
                    // `a ?: b` reuses `a` as the middle expression
                    expr2.as_ref().unwrap_or(expr1).tree_repr(),
                    expr3.tree_repr(),
                ],
            ),
            Node::NullCoalesce { expr1, expr2 } => t(
                "NullCoalesceNode",
                vec![],
                vec![expr1.tree_repr(), expr2.tree_repr()],
            ),
            Node::GetAttr(g) => {
                let mut arguments = ArrayNode::new();
                for a in &g.arguments {
                    arguments.add_element(a.clone(), None);
                }
                let mut args = arguments.tree_repr();
                args.class = "ArgumentsNode".to_owned();
                t(
                    "GetAttrNode",
                    vec![
                        ("type", (g.kind as i32).to_string()),
                        ("is_null_coalesce", g.is_null_coalesce.to_string()),
                        ("is_null_safe", g.is_null_safe.to_string()),
                    ],
                    vec![g.node.tree_repr(), g.attribute.tree_repr(), args],
                )
            }
            Node::Function { name, arguments } => t(
                "FunctionNode",
                vec![("name", s(name))],
                vec![t(
                    "Node",
                    vec![],
                    arguments.iter().map(Node::tree_repr).collect(),
                )],
            ),
            Node::Array(a) => a.tree_repr(),
        }
    }
}

impl ArrayNode {
    fn tree_repr(&self) -> TreeRepr {
        TreeRepr {
            class: "ArrayNode".to_owned(),
            attrs: vec![],
            children: self
                .pairs
                .iter()
                .flat_map(|(k, v)| [k.tree_repr(), v.tree_repr()])
                .collect(),
        }
    }
}

/// A node as `Node::__toString()` sees it: class, attributes and child nodes.
struct TreeRepr {
    class: String,
    attrs: Vec<String>,
    children: Vec<TreeRepr>,
}

impl TreeRepr {
    fn render(&self) -> String {
        let mut repr = vec![format!("{}({}", self.class, self.attrs.join(", "))];
        if self.children.is_empty() {
            repr[0].push(')');
        } else {
            for child in &self.children {
                for line in child.render().split('\n') {
                    repr.push(format!("    {}", line));
                }
            }
            repr.push(")".to_owned());
        }
        repr.join("\n")
    }
}

/// `var_export($string, true)`.
pub(crate) fn var_export_string(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('\'', "\\'");
    // PHP cannot put a NUL byte in a single-quoted string
    format!("'{}'", escaped.replace('\0', "' . \"\\0\" . '"))
}

/// `str_replace("\n", '', var_export($value, true))`.
fn var_export_inline(value: &Value) -> String {
    let mut out = String::new();
    var_export_into(value, 0, &mut out);
    out.replace('\n', "")
}

fn var_export_into(value: &Value, indent: usize, out: &mut String) {
    match value {
        Value::Null | Value::Object(_) => out.push_str("NULL"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) => out.push_str(&float_repr(*f)),
        Value::String(s) => out.push_str(&var_export_string(s)),
        Value::Array(a) => {
            let pad = " ".repeat(indent);
            out.push_str("array (\n");
            for (k, v) in a.iter() {
                out.push_str(&pad);
                out.push_str("  ");
                match k {
                    Key::Int(i) => out.push_str(&i.to_string()),
                    Key::Str(s) => out.push_str(&var_export_string(s)),
                }
                out.push_str(" => ");
                if matches!(v, Value::Array(_)) {
                    out.push('\n');
                    out.push_str(&pad);
                    out.push_str("  ");
                }
                var_export_into(v, indent + 2, out);
                out.push_str(",\n");
            }
            out.push_str(&pad);
            out.push(')');
        }
    }
}

impl std::fmt::Display for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.dump())
    }
}

fn mark_null_coalesce(node: &mut Node) {
    if let Node::GetAttr(g) = node {
        g.is_null_coalesce = true;
        mark_null_coalesce(&mut g.node);
        mark_null_coalesce(&mut g.attribute);
        // the arguments are an ArgumentsNode, never a GetAttrNode: untouched
    }
}

fn dump_list(nodes: &[Node], out: &mut String, d: Dialect) {
    for (i, n) in nodes.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        n.dump_into_with(out, d);
    }
}

fn dump_get_attr(g: &GetAttrNode, out: &mut String, d: Dialect) {
    let null_safe = matches!(&g.attribute, Node::Constant(c) if c.is_null_safe);
    // A scalar literal must be enclosed in parentheses before accessing its attributes or items
    let wrap = d == Dialect::Php
        && matches!(&g.node, Node::Constant(c) if !matches!(c.value, Value::Array(_)));
    if wrap {
        out.push('(');
    }
    g.node.dump_into_with(out, d);
    if wrap {
        out.push(')');
    }
    match g.kind {
        GetAttrType::Property => {
            out.push_str(if null_safe { "?." } else { "." });
            g.attribute.dump_into_with(out, d);
        }
        GetAttrType::Method => {
            out.push_str(if null_safe { "?." } else { "." });
            g.attribute.dump_into_with(out, d);
            out.push('(');
            dump_list(&g.arguments, out, d);
            out.push(')');
        }
        GetAttrType::Array => {
            out.push_str(if g.is_null_safe { "?.[" } else { "[" });
            g.attribute.dump_into_with(out, d);
            out.push(']');
        }
    }
}

fn dump_array_js(a: &ArrayNode, out: &mut String, d: Dialect) {
    let entries = js::object_entries(a.pairs.iter().map(|(k, v)| (crate::compiler::js_key(k), v)));
    let is_hash = js::is_hash(&entries);
    out.push(if is_hash { '{' } else { '[' });
    for (i, (k, v)) in entries.into_iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        if is_hash {
            out.push_str(&dump_string(&k, d));
            out.push_str(": ");
        }
        v.dump_into_with(out, d);
    }
    out.push(if is_hash { '}' } else { ']' });
}

fn dump_array(a: &ArrayNode, out: &mut String, d: Dialect) {
    if d == Dialect::Js {
        return dump_array_js(a, out, d);
    }
    let is_list = a.pairs.iter().enumerate().all(|(i, (k, _))| {
        matches!(k, Node::Constant(c) if matches!(c.value, Value::Int(v) if v == i as i64))
    });
    out.push(if is_list { '[' } else { '{' });
    for (i, (k, v)) in a.pairs.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        if !is_list {
            // Non-literal hash keys must be enclosed in parentheses.
            let literal = matches!(k, Node::Constant(c) if match &c.value {
                Value::String(_) => true,
                Value::Int(i) => *i >= 0,
                Value::Float(f) => *f >= 0.0,
                _ => false,
            });
            if literal {
                k.dump_into_with(out, d);
            } else {
                out.push('(');
                k.dump_into_with(out, d);
                out.push(')');
            }
            out.push_str(": ");
        }
        v.dump_into_with(out, d);
    }
    out.push(if is_list { ']' } else { '}' });
}

fn dump_constant(c: &ConstantNode, out: &mut String, d: Dialect) {
    if c.is_identifier {
        if let Value::String(s) = &c.value {
            out.push_str(s);
            return;
        }
    }
    dump_value(&c.value, out, d);
}

fn dump_value(value: &Value, out: &mut String, d: Dialect) {
    match value {
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Null => out.push_str("null"),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) if d == Dialect::Js => out.push_str(&js::number_to_string(*f)),
        Value::Float(f) => out.push_str(&float_repr(*f)),
        Value::String(s) => out.push_str(&dump_string(s, d)),
        Value::Object(_) => out.push_str("null"),
        Value::Array(a) => dump_constant_array(a, out, d),
    }
}

fn dump_constant_array(a: &Array, out: &mut String, d: Dialect) {
    if a.is_list() {
        out.push('[');
        for (i, v) in a.values().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            dump_value(v, out, d);
        }
        out.push(']');
    } else {
        out.push('{');
        for (i, (k, v)) in a.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            match k {
                Key::Int(n) if *n < 0 => out.push_str(&format!("({})", n)),
                other => dump_value(&other.to_value(), out, d),
            }
            out.push_str(": ");
            dump_value(v, out, d);
        }
        out.push('}');
    }
}

/// PHP's `addcslashes($s, $chars)`.
pub(crate) fn addcslashes(s: &str, chars: &[u8]) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        let is_target = c.is_ascii() && chars.contains(&(c as u8));
        if !is_target {
            out.push(c);
            continue;
        }
        let b = c as u8;
        if !(32..=126).contains(&b) {
            match b {
                b'\n' => out.push_str("\\n"),
                b'\t' => out.push_str("\\t"),
                b'\r' => out.push_str("\\r"),
                0x07 => out.push_str("\\a"),
                0x0b => out.push_str("\\v"),
                0x08 => out.push_str("\\b"),
                0x0c => out.push_str("\\f"),
                _ => out.push_str(&format!("\\{:03o}", b)),
            }
        } else {
            out.push('\\');
            out.push(c);
        }
    }
    out
}

pub(crate) fn dump_string(value: &str, d: Dialect) -> String {
    // the TypeScript port only escapes NUL, tab, the quote and the backslash
    let chars: &[u8] = if d == Dialect::Js {
        b"\0\t\"\\"
    } else {
        b"\0\t\n\x0b\x0c\r\"\\"
    };
    format!("\"{}\"", addcslashes(value, chars))
}
