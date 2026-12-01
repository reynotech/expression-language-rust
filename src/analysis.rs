//! Static analysis: what an expression depends on, without evaluating it.
//!
//! [`ExpressionLanguage::analyze`] parses an expression (in the dialect of the
//! instance, accepting any variable and function) and returns an [`Analysis`]:
//! the variables it reads, the property paths (`order.total`), the functions
//! and methods it calls, its operators and literals, the accesses that cannot
//! be resolved statically, a few size metrics and the position in the source
//! of each finding. It is meant for computed fields, dynamic forms,
//! permission engines, dependency graphs, autocompletion and visual editors.
//!
//! ```
//! use expression_language::ExpressionLanguage;
//!
//! let el = ExpressionLanguage::new();
//! let a = el.analyze("order.total > threshold && user.active")?;
//! assert_eq!(a.variable_names(), ["order", "threshold", "user"]);
//! assert_eq!(a.property_paths(), ["order.total", "user.active"]);
//! // `user.active` is on the right of `&&`: it may not be evaluated
//! assert_eq!(a.definite_property_paths(), ["order.total"]);
//! assert_eq!(a.potential_property_paths(), ["user.active"]);
//! # Ok::<(), expression_language::Error>(())
//! ```
//!
//! # Definite and potential dependencies
//!
//! Each finding is [`Certainty::Definite`] when evaluating the expression
//! always reaches it, and [`Certainty::Potential`] when it depends on the
//! data. The rules follow the short-circuit semantics of the evaluator, which
//! are the same in the PHP and JS dialects:
//!
//! | construct | always evaluated | potential |
//! |-----------|------------------|-----------|
//! | `a and b`, `a && b`, `a or b`, `a \|\| b` | `a` | `b` |
//! | `a ? b : c` | `a` | `b`, `c` |
//! | `a ?: c` | `a` | `c` |
//! | `a ?? b` | `a` | `b` |
//! | `a?.b`, `a?.b(c)`, `a?.[c]` | `a` | the access `.b`, its arguments `c`, and every later link of the chain (`a?.b.c`) |
//! | `a xor b`, every other operator, call arguments, array items | all operands | |
//!
//! Something nested in a potential part is potential itself; a variable that
//! is used several times is definite when at least one use is. The certainty
//! of each *use* is kept in [`Occurrence::certainty`].
//!
//! # Property paths
//!
//! A chain of accesses rooted at a variable is reported once, as the longest
//! static path, with every segment normalised: `a.b`, `a?.b` and `(a).b` all
//! give `a.b`; [`PropertyPath::null_safe`] tells that `?.` was used. A
//! constant key is a segment: `items[0].price`, `data["name"]`; a key that is
//! not a literal is `[]`: `items[].price`. The path ends where it stops being
//! static: `user.profile.getName().first` gives the path `user.profile`, the
//! method `getName` (receiver `user.profile`) and a [dynamic
//! dependency](DynamicDependency) for `.first`. When a chain has a null-safe
//! link, the path up to that link is reported too (`a.b?.c` gives `a.b` and
//! `a.b.c`).
//!
//! # Spans
//!
//! [`ExpressionLanguage::analyze`] records where each finding is in the source
//! ([`Occurrence::span`], with byte and UTF-16 offsets); an analysis built
//! with [`Analysis::of`] has none, and [`Analysis::of_with_spans`] takes a
//! [`SpanMap`]. Variables point at the name, properties and indexes at the
//! whole access (`order.total`), functions at the name, methods at the method
//! name and operators at the operator token.
//!
//! # Metrics
//!
//! * `node_count` is the number of nodes of the tree, see [`Node::node_count`];
//! * `depth` is the depth of the tree (`1` for a leaf), see [`Node::depth`];
//! * `complexity` is the estimate
//!
//!   ```text
//!   complexity = node_count + depth
//!              + 2 * function calls + 3 * method calls
//!              + 2 * branches  (every ?:, ? :, ??, and, &&, or, ||)
//!              + 5 * `matches` + 3 * `..`
//!   ```
//!
//!   counting every occurrence (not every distinct name). `1 + 2` is `3 + 2`
//!   = `5`; it only says which expressions are likely heavier than others.
//!
//! # JSON
//!
//! With the `serde` feature, [`Analysis`] and everything in it implement
//! `Serialize` and `Deserialize`. The field names are the ones of the structs;
//! enums are lowercase strings (`"definite"`, `"potential"`, `"binary"`, ...);
//! `span` is omitted when unknown. For `a && b.c`:
//!
//! ```text
//! {
//!   "expression": "a && b.c",
//!   "variables": [
//!     { "name": "a", "guarded": false, "certainty": "definite",
//!       "occurrences": [ { "certainty": "definite",
//!         "span": { "start": 0, "end": 1, "utf16_start": 0, "utf16_end": 1 } } ] },
//!     { "name": "b", "guarded": false, "certainty": "potential", "occurrences": [ ... ] }
//!   ],
//!   "properties": [
//!     { "path": "b.c", "root": "b", "null_safe": false, "null_coalesced": false,
//!       "certainty": "potential", "occurrences": [ ... ] }
//!   ],
//!   "functions": [], "methods": [],
//!   "operators": [ { "operator": "&&", "kind": "binary", "certainty": "definite", "occurrences": [ ... ] } ],
//!   "literals": [], "constant_references": [], "index_accesses": [],
//!   "dynamic_dependencies": [],
//!   "array_literals": 0, "hash_literals": 0,
//!   "node_count": 5, "depth": 3, "complexity": 10
//! }
//! ```
//!
//! ```
//! # #[cfg(feature = "serde")]
//! # {
//! use expression_language::ExpressionLanguage;
//!
//! let analysis = ExpressionLanguage::new().analyze("a && b.c")?;
//! let json = serde_json::to_value(&analysis).unwrap();
//! assert_eq!(json["variables"][1]["name"], "b");
//! assert_eq!(json["variables"][1]["certainty"], "potential");
//! assert_eq!(json["properties"][0]["path"], "b.c");
//! let back: expression_language::analysis::Analysis = serde_json::from_value(json).unwrap();
//! assert_eq!(back, analysis);
//! # }
//! # Ok::<(), expression_language::Error>(())
//! ```

use crate::error::Result;
use crate::expression::ExpressionSource;
use crate::function::Dialect;
use crate::language::ExpressionLanguage;
use crate::lexer::Lexer;
use crate::limits::check_tree;
use crate::node::{ConstantNode as Constant, GetAttrType, Node};
use crate::parser::{Parser, IGNORE_UNKNOWN_FUNCTIONS, IGNORE_UNKNOWN_VARIABLES};
use crate::span::{Span, SpanMap};
use crate::value::Value;
use indexmap::IndexMap;
use std::fmt;

/// Whether evaluating the expression always reaches something.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Certainty {
    /// Always evaluated.
    Definite,
    /// Evaluated only for some data: it sits in a short-circuited part.
    Potential,
}

impl Certainty {
    fn of(definite: bool) -> Certainty {
        if definite {
            Certainty::Definite
        } else {
            Certainty::Potential
        }
    }

    /// Whether this is [`Certainty::Definite`].
    pub fn is_definite(self) -> bool {
        self == Certainty::Definite
    }
}

impl fmt::Display for Certainty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Certainty::Definite => "definite",
            Certainty::Potential => "potential",
        })
    }
}

/// One place of the expression where something was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Occurrence {
    /// Whether this use is always evaluated.
    pub certainty: Certainty,
    /// Where it is in the source; `None` when the analysis has no spans.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub span: Option<Span>,
}

/// Implements the fields every entry shares.
macro_rules! entry_methods {
    ($ty:ty) => {
        impl $ty {
            /// Whether at least one use is always evaluated.
            pub fn is_definite(&self) -> bool {
                self.certainty.is_definite()
            }

            /// How many times it is used.
            pub fn count(&self) -> usize {
                self.occurrences.len()
            }

            /// The spans of the uses (none without spans).
            pub fn spans(&self) -> Vec<Span> {
                self.occurrences.iter().filter_map(|o| o.span).collect()
            }
        }
    };
}

/// A variable the expression reads.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct VariableUse {
    /// The name.
    pub name: String,
    /// Whether every use is guarded by `??` (`name ?? default`), in which
    /// case the variable may be missing. This is the meaning of the `None`
    /// values of
    /// [`Parser::parse_with_variables`](crate::Parser::parse_with_variables).
    pub guarded: bool,
    /// [`Definite`](Certainty::Definite) when at least one use is.
    pub certainty: Certainty,
    /// Every use, in source order.
    pub occurrences: Vec<Occurrence>,
}
entry_methods!(VariableUse);

/// A static path of property and index accesses rooted at a variable.
/// See the [module documentation](self) for the notation.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PropertyPath {
    /// The normalised path: `order.total`, `items[0].price`, `rows[].id`.
    pub path: String,
    /// The variable the path starts with.
    pub root: String,
    /// Whether a use goes through a null-safe link (`?.`).
    pub null_safe: bool,
    /// Whether every use is on the left of a `??`, so a missing value is fine.
    pub null_coalesced: bool,
    /// [`Definite`](Certainty::Definite) when at least one use is.
    pub certainty: Certainty,
    /// Every use, in source order.
    pub occurrences: Vec<Occurrence>,
}
entry_methods!(PropertyPath);

/// A function the expression calls (`min(a, b)`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FunctionUse {
    /// The name of the function.
    pub name: String,
    /// [`Definite`](Certainty::Definite) when at least one call is.
    pub certainty: Certainty,
    /// Every call, in source order; the span is the name of the function.
    pub occurrences: Vec<Occurrence>,
}
entry_methods!(FunctionUse);

/// A method the expression calls (`user.getName()`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MethodUse {
    /// The name of the method.
    pub name: String,
    /// The path of the object, when it is static (`user` or `order.customer`);
    /// `None` when the object is the result of an expression (`f().m()`).
    pub receiver: Option<String>,
    /// Whether a call goes through `?.`.
    pub null_safe: bool,
    /// [`Definite`](Certainty::Definite) when at least one call is.
    pub certainty: Certainty,
    /// Every call, in source order; the span is the name of the method.
    pub occurrences: Vec<Occurrence>,
}
entry_methods!(MethodUse);

/// The shape of an operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum OperatorKind {
    /// `-a`, `not a`, `!a`, `+a`, `~a`.
    Unary,
    /// `a + b`, `a and b`, `a in b`, `a..b`, `a matches b`...
    Binary,
    /// `a ? b : c` (also `a ? b`); the operator is `? :`.
    Ternary,
    /// `a ?: b`; the operator is `?:`.
    Elvis,
    /// `a ?? b`; the operator is `??`.
    NullCoalesce,
}

/// An operator the expression uses.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OperatorUse {
    /// The operator as written (`>`, `&&`, `not in`), or `? :`, `?:`, `??`.
    pub operator: String,
    /// Its shape (`-` is both a unary and a binary operator).
    pub kind: OperatorKind,
    /// [`Definite`](Certainty::Definite) when at least one use is.
    pub certainty: Certainty,
    /// Every use, in source order; the span is the operator token (the `?`
    /// of a conditional).
    pub occurrences: Vec<Occurrence>,
}
entry_methods!(OperatorUse);

/// The type of a [`LiteralUse`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum LiteralKind {
    String,
    Int,
    Float,
    Bool,
    Null,
}

/// A scalar literal (`'open'`, `10`, `1.5`, `true`, `null`). Property and
/// method names are not literals, nor are the implicit keys of `[a, b]`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct LiteralUse {
    /// Its type.
    pub kind: LiteralKind,
    /// The text of a string; the expression syntax of the others (`10`,
    /// `1.5`, `true`, `null`).
    pub value: String,
    /// [`Definite`](Certainty::Definite) when at least one use is.
    pub certainty: Certainty,
    /// Every use, in source order.
    pub occurrences: Vec<Occurrence>,
}
entry_methods!(LiteralUse);

/// A call of `constant('NAME')` or `enum('NAME')` with a literal name, to find
/// out which PHP constants an expression reads.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ConstantReference {
    /// `constant` or `enum`.
    pub function: String,
    /// The literal argument.
    pub name: String,
    /// Whether the call is always evaluated.
    pub certainty: Certainty,
    /// The name of the function in the source.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub span: Option<Span>,
}

/// An index access `base[key]`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct IndexAccess {
    /// The path indexed, when static (`items` in `items[0]`).
    pub base: Option<String>,
    /// The key as written (`0`, `"name"`) when it is a literal; `None` when
    /// it is computed (`items[i]`).
    pub key: Option<String>,
    /// Whether it is `?.[key]`.
    pub null_safe: bool,
    /// Whether the access is always evaluated.
    pub certainty: Certainty,
    /// The whole access in the source.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub span: Option<Span>,
}

/// The kind of access of a [`DynamicDependency`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum DynamicKind {
    /// `a[b]`.
    Index,
    /// `(expr).name`.
    Property,
    /// `(expr).name()`.
    Method,
}

/// Why an access cannot be resolved statically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum DynamicReason {
    /// The key is not a literal: `items[i]`.
    NonLiteralKey,
    /// The object is not a variable path: `f(x).name`, `(a + b)[0]`,
    /// `user.getProfile().name`.
    ExpressionReceiver,
}

/// An access whose target depends on the data, so a dependency graph cannot
/// resolve it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DynamicDependency {
    /// The kind of access.
    pub kind: DynamicKind,
    /// Why it is dynamic.
    pub reason: DynamicReason,
    /// The access in expression syntax (`items[i]`, `(a + b).c`).
    pub expression: String,
    /// Whether the access is always evaluated.
    pub certainty: Certainty,
    /// The access in the source.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub span: Option<Span>,
}

/// The result of the static analysis of an expression. See the
/// [module documentation](self) for what is reported, the certainty rules, the
/// spans, the metrics and the JSON form.
///
/// The lists are in order of first use in the source. The exceptions are the
/// property paths, the index accesses and the dynamic dependencies, which are in
/// order of where they end: an access nested in another one (`a.b` in
/// `x[a.b].c`, `f(x).y` in `f(x).y[0]`) comes first.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Analysis {
    /// The source text, when the analysis was made from it.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub expression: Option<String>,
    /// The variables read.
    pub variables: Vec<VariableUse>,
    /// The static property and index paths read.
    pub properties: Vec<PropertyPath>,
    /// The functions called.
    pub functions: Vec<FunctionUse>,
    /// The methods called.
    pub methods: Vec<MethodUse>,
    /// The operators used.
    pub operators: Vec<OperatorUse>,
    /// The scalar literals.
    pub literals: Vec<LiteralUse>,
    /// The `constant()` and `enum()` calls naming a constant.
    pub constant_references: Vec<ConstantReference>,
    /// Every `[key]` access, in source order.
    pub index_accesses: Vec<IndexAccess>,
    /// The accesses that cannot be resolved statically, in source order.
    pub dynamic_dependencies: Vec<DynamicDependency>,
    /// The number of list literals `[a, b]` (and `{0: a, 1: b}`).
    pub array_literals: usize,
    /// The number of hash literals `{a: 1}`.
    pub hash_literals: usize,
    /// The number of nodes of the tree.
    pub node_count: usize,
    /// The depth of the tree.
    pub depth: usize,
    /// The estimated complexity, see the [module documentation](self).
    pub complexity: usize,
}

/// The static path of a chain of accesses built so far.
#[derive(Clone)]
struct StaticPath {
    root: String,
    path: String,
    null_safe: bool,
}

/// What visiting a node tells its parent access.
struct Chain {
    /// The static path the node evaluates to, if it has one.
    path: Option<StaticPath>,
    /// Whether the node is a chain with a null-safe link, which can
    /// short-circuit the links after it.
    nullable: bool,
}

impl Chain {
    fn none() -> Chain {
        Chain {
            path: None,
            nullable: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Ctx {
    certain: bool,
    /// the node is the name on the left of `??`
    guarded: bool,
    /// the node is the receiver of an access that continues its path
    extends: bool,
}

/// One use of something, before the uses of the same thing are merged: the
/// pre-order index of the node, what identifies the thing (`key`), what is
/// merged across uses (`extra`).
struct Raw<K, E = ()> {
    index: usize,
    key: K,
    extra: E,
    certain: bool,
    span: Option<Span>,
}

#[derive(Default)]
struct Collector<'a> {
    spans: Option<&'a SpanMap>,
    next: usize,
    /// key: name, extra: guarded by `??`
    variables: Vec<Raw<String, bool>>,
    /// key: path, extra: root, null-safe, on the left of a `??`
    properties: Vec<Raw<String, (String, bool, bool)>>,
    functions: Vec<Raw<String>>,
    /// key: name and receiver, extra: null-safe
    methods: Vec<Raw<(String, Option<String>), bool>>,
    operators: Vec<Raw<(OperatorKind, String)>>,
    literals: Vec<Raw<(LiteralKind, String)>>,
    constants: Vec<ConstantReference>,
    indexes: Vec<IndexAccess>,
    dynamics: Vec<DynamicDependency>,
    arrays: usize,
    hashes: usize,
}

fn is_short_circuit(operator: &str) -> bool {
    matches!(operator, "and" | "&&" | "or" | "||")
}

/// The key of an index access when it is a literal, in expression syntax.
fn literal_key(node: &Node) -> Option<String> {
    match node {
        Node::Constant(c) if !c.is_identifier => match c.value {
            Value::Array(_) | Value::Object(_) => None,
            _ => Some(node.dump()),
        },
        Node::Unary {
            operator,
            node: inner,
        } if operator == "-" || operator == "+" => match &**inner {
            Node::Constant(c) if matches!(c.value, Value::Int(_) | Value::Float(_)) => {
                Some(format!("{}{}", operator, inner.dump()))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether the array literal is a plain list (`[a, b]`): its keys are `0, 1...`.
fn is_list(pairs: &[(Node, Node)]) -> bool {
    pairs.iter().enumerate().all(|(i, (k, _))| {
        matches!(k, Node::Constant(c) if matches!(c.value, Value::Int(v) if v == i as i64))
    })
}

impl Collector<'_> {
    fn span(&self, index: usize) -> Option<Span> {
        self.spans.and_then(|s| s.get(index))
    }

    fn head(&self, index: usize) -> Option<Span> {
        self.spans.and_then(|s| s.head(index))
    }

    fn raw<K, E>(
        &self,
        index: usize,
        key: K,
        extra: E,
        certain: bool,
        span: Option<Span>,
    ) -> Raw<K, E> {
        Raw {
            index,
            key,
            extra,
            certain,
            span,
        }
    }

    fn operator(&mut self, index: usize, kind: OperatorKind, operator: &str, certain: bool) {
        let span = self.head(index);
        self.operators
            .push(self.raw(index, (kind, operator.to_owned()), (), certain, span));
    }

    fn dynamic(
        &mut self,
        index: usize,
        kind: DynamicKind,
        reason: DynamicReason,
        node: &Node,
        certain: bool,
    ) {
        let dynamic = DynamicDependency {
            kind,
            reason,
            expression: node.dump(),
            certainty: Certainty::of(certain),
            span: self.span(index),
        };
        self.dynamics.push(dynamic);
    }

    fn visit(&mut self, node: &Node, ctx: Ctx) -> Chain {
        let index = self.next;
        self.next += 1;
        let certain = ctx.certain;
        let below = Ctx {
            guarded: false,
            extends: false,
            ..ctx
        };
        match node {
            Node::Constant(c) => {
                self.constant(index, c, certain);
                Chain::none()
            }
            Node::Name(name) | Node::NullCoalescedName(name) => {
                let guarded = ctx.guarded || matches!(node, Node::NullCoalescedName(_));
                let span = self.span(index);
                self.variables
                    .push(self.raw(index, name.clone(), guarded, certain, span));
                Chain {
                    path: Some(StaticPath {
                        root: name.clone(),
                        path: name.clone(),
                        null_safe: false,
                    }),
                    nullable: false,
                }
            }
            Node::Unary { operator, node } => {
                self.operator(index, OperatorKind::Unary, operator, certain);
                self.visit(node, below);
                Chain::none()
            }
            Node::Binary {
                operator,
                left,
                right,
            } => {
                self.operator(index, OperatorKind::Binary, operator, certain);
                self.visit(left, below);
                self.visit(
                    right,
                    Ctx {
                        certain: certain && !is_short_circuit(operator),
                        ..below
                    },
                );
                Chain::none()
            }
            Node::Conditional {
                expr1,
                expr2,
                expr3,
            } => {
                let (kind, operator) = match expr2 {
                    Some(_) => (OperatorKind::Ternary, "? :"),
                    None => (OperatorKind::Elvis, "?:"),
                };
                self.operator(index, kind, operator, certain);
                self.visit(expr1, below);
                let branch = Ctx {
                    certain: false,
                    ..below
                };
                if let Some(e) = expr2 {
                    self.visit(e, branch);
                }
                self.visit(expr3, branch);
                Chain::none()
            }
            Node::NullCoalesce { expr1, expr2 } => {
                self.operator(index, OperatorKind::NullCoalesce, "??", certain);
                self.visit(
                    expr1,
                    Ctx {
                        guarded: matches!(**expr1, Node::Name(_)),
                        ..below
                    },
                );
                self.visit(
                    expr2,
                    Ctx {
                        certain: false,
                        ..below
                    },
                );
                Chain::none()
            }
            Node::Function { name, arguments } => {
                let span = self.head(index);
                self.functions
                    .push(self.raw(index, name.clone(), (), certain, span));
                if matches!(name.as_str(), "constant" | "enum") {
                    if let Some(Node::Constant(c)) = arguments.first() {
                        if let Value::String(constant) = &c.value {
                            self.constants.push(ConstantReference {
                                function: name.clone(),
                                name: constant.clone(),
                                certainty: Certainty::of(certain),
                                span,
                            });
                        }
                    }
                }
                for a in arguments {
                    self.visit(a, below);
                }
                Chain::none()
            }
            Node::Array(a) => {
                let list = is_list(a.pairs());
                if list {
                    self.arrays += 1;
                } else {
                    self.hashes += 1;
                }
                for (k, v) in a.pairs() {
                    if list {
                        // the implicit keys are not in the source
                        self.next += 1;
                    } else {
                        self.visit(k, below);
                    }
                    self.visit(v, below);
                }
                Chain::none()
            }
            Node::GetAttr(g) => self.get_attr(index, node, g, ctx),
        }
    }

    fn constant(&mut self, index: usize, c: &Constant, certain: bool) {
        if c.is_identifier {
            return;
        }
        let kind = match &c.value {
            Value::String(_) => LiteralKind::String,
            Value::Int(_) => LiteralKind::Int,
            Value::Float(_) => LiteralKind::Float,
            Value::Bool(_) => LiteralKind::Bool,
            Value::Null => LiteralKind::Null,
            Value::Array(a) => {
                if a.is_list() {
                    self.arrays += 1;
                } else {
                    self.hashes += 1;
                }
                return;
            }
            Value::Object(_) => return,
        };
        let value = match &c.value {
            Value::String(s) => s.clone(),
            other => Node::constant(other.clone()).dump(),
        };
        let span = self.span(index);
        self.literals
            .push(self.raw(index, (kind, value), (), certain, span));
    }

    fn get_attr(
        &mut self,
        index: usize,
        node: &Node,
        g: &crate::node::GetAttrNode,
        ctx: Ctx,
    ) -> Chain {
        let link_null_safe = match g.kind {
            GetAttrType::Array => g.is_null_safe,
            _ => matches!(&g.attribute, Node::Constant(c) if c.is_null_safe),
        };
        // the path of the receiver goes on in this node, unless it must be
        // reported on its own (before a call, before a null-safe link)
        let extends = g.kind != GetAttrType::Method && !link_null_safe;
        let receiver = self.visit(
            &g.node,
            Ctx {
                guarded: false,
                extends,
                ..ctx
            },
        );
        let link_certain = ctx.certain && !receiver.nullable && !link_null_safe;
        let nullable = receiver.nullable || link_null_safe;
        let attribute_index = self.next;
        let inner = Ctx {
            certain: link_certain,
            guarded: false,
            extends: false,
        };
        self.visit(&g.attribute, inner);
        let span = self.span(index);

        let path = match g.kind {
            GetAttrType::Property => {
                let name = match &g.attribute {
                    Node::Constant(c) => match &c.value {
                        Value::String(s) => Some(s.as_str()),
                        _ => None,
                    },
                    _ => None,
                };
                let path = receiver
                    .path
                    .as_ref()
                    .zip(name)
                    .map(|(p, name)| StaticPath {
                        root: p.root.clone(),
                        path: format!("{}.{}", p.path, name),
                        null_safe: p.null_safe || link_null_safe,
                    });
                if path.is_none() {
                    self.dynamic(
                        index,
                        DynamicKind::Property,
                        DynamicReason::ExpressionReceiver,
                        node,
                        link_certain,
                    );
                }
                path
            }
            GetAttrType::Method => {
                for a in &g.arguments {
                    self.visit(a, inner);
                }
                let name = match &g.attribute {
                    Node::Constant(Constant {
                        value: Value::String(s),
                        ..
                    }) => s.clone(),
                    _ => String::new(),
                };
                let receiver_path = receiver.path.as_ref().map(|p| p.path.clone());
                if receiver_path.is_none() {
                    self.dynamic(
                        index,
                        DynamicKind::Method,
                        DynamicReason::ExpressionReceiver,
                        node,
                        link_certain,
                    );
                }
                let name_span = self.span(attribute_index);
                self.methods.push(self.raw(
                    attribute_index,
                    (name, receiver_path),
                    link_null_safe,
                    link_certain,
                    name_span,
                ));
                None
            }
            GetAttrType::Array => {
                let key = literal_key(&g.attribute);
                self.indexes.push(IndexAccess {
                    base: receiver.path.as_ref().map(|p| p.path.clone()),
                    key: key.clone(),
                    null_safe: link_null_safe,
                    certainty: Certainty::of(link_certain),
                    span,
                });
                let path = receiver.path.as_ref().map(|p| StaticPath {
                    root: p.root.clone(),
                    path: format!("{}[{}]", p.path, key.as_deref().unwrap_or("")),
                    null_safe: p.null_safe || link_null_safe,
                });
                if path.is_none() {
                    self.dynamic(
                        index,
                        DynamicKind::Index,
                        DynamicReason::ExpressionReceiver,
                        node,
                        link_certain,
                    );
                } else if key.is_none() {
                    self.dynamic(
                        index,
                        DynamicKind::Index,
                        DynamicReason::NonLiteralKey,
                        node,
                        link_certain,
                    );
                }
                path
            }
        };

        if let (Some(p), false) = (&path, ctx.extends) {
            // in order of where the path ends: `x[a.b].c` lists `a.b` first
            self.properties.push(self.raw(
                self.properties.len(),
                p.path.clone(),
                (p.root.clone(), p.null_safe, g.is_null_coalesce),
                link_certain,
                span,
            ));
        }
        Chain { path, nullable }
    }
}

/// Merges the raw uses of the same thing into one entry, in order of first use.
fn group<K: std::hash::Hash + Eq, E>(mut raw: Vec<Raw<K, E>>) -> Vec<(K, Vec<(E, Occurrence)>)> {
    raw.sort_by_key(|r| r.index);
    let mut groups: IndexMap<K, Vec<(E, Occurrence)>> = IndexMap::new();
    for r in raw {
        groups.entry(r.key).or_default().push((
            r.extra,
            Occurrence {
                certainty: Certainty::of(r.certain),
                span: r.span,
            },
        ));
    }
    groups.into_iter().collect()
}

fn certainty_of(uses: &[Occurrence]) -> Certainty {
    Certainty::of(uses.iter().any(|o| o.certainty.is_definite()))
}

/// Splits the extras of the merged uses from the occurrences.
fn split<E>(uses: Vec<(E, Occurrence)>) -> (Vec<E>, Vec<Occurrence>) {
    uses.into_iter().unzip()
}

impl Analysis {
    /// Analyses a tree. The result has no spans; use
    /// [`of_with_spans`](Self::of_with_spans) to get them, or
    /// [`ExpressionLanguage::analyze`] to start from the source.
    ///
    /// Whether a variable is `guarded` is read from the tree here: it is the
    /// left operand of a `??`. [`ExpressionLanguage::analyze`] reads it from
    /// the parser, which looks at the next token, so `(a) ?? b` and
    /// `x + a ?? b` are the only expressions on which the two differ.
    ///
    /// ```
    /// use expression_language::analysis::Analysis;
    /// use expression_language::ExpressionLanguage;
    ///
    /// let parsed = ExpressionLanguage::new().parse("a ?? b.c", &[], 3)?;
    /// let analysis = Analysis::of(parsed.nodes());
    /// assert_eq!(analysis.variable_names(), ["a", "b"]);
    /// assert!(analysis.variables[0].guarded);
    /// assert!(!analysis.variables[1].guarded);
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn of(root: &Node) -> Analysis {
        Self::build(root, None)
    }

    /// Like [`of`](Self::of), with the positions of `spans`, which must have
    /// been produced with `root` (see
    /// [`Parser::parse_with_spans`](crate::Parser::parse_with_spans)).
    ///
    /// ```
    /// use expression_language::analysis::Analysis;
    /// use expression_language::{Lexer, Parser};
    ///
    /// let source = "a + max(b, 2)";
    /// let stream = Lexer::new().tokenize_with_spans(source)?;
    /// let (root, spans) = Parser::default().parse_with_spans(stream, &[], 3)?;
    /// let analysis = Analysis::of_with_spans(&root, &spans);
    /// let max = analysis.functions[0].occurrences[0].span.unwrap();
    /// assert_eq!(max.slice(source), "max");
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn of_with_spans(root: &Node, spans: &SpanMap) -> Analysis {
        Self::build(root, Some(spans))
    }

    fn build(root: &Node, spans: Option<&SpanMap>) -> Analysis {
        let mut c = Collector {
            spans,
            ..Collector::default()
        };
        c.visit(
            root,
            Ctx {
                certain: true,
                guarded: false,
                extends: false,
            },
        );

        let count = |kind: OperatorKind, only: &[&str]| {
            c.operators
                .iter()
                .filter(|o| {
                    o.key.0 == kind && (only.is_empty() || only.contains(&o.key.1.as_str()))
                })
                .count()
        };
        let branches = count(OperatorKind::Ternary, &[])
            + count(OperatorKind::Elvis, &[])
            + count(OperatorKind::NullCoalesce, &[])
            + count(OperatorKind::Binary, &["and", "&&", "or", "||"]);
        let matches = count(OperatorKind::Binary, &["matches"]);
        let ranges = count(OperatorKind::Binary, &[".."]);
        let node_count = root.node_count();
        let depth = root.depth();
        let complexity = node_count
            + depth
            + 2 * c.functions.len()
            + 3 * c.methods.len()
            + 2 * branches
            + 5 * matches
            + 3 * ranges;

        let variables = group(c.variables)
            .into_iter()
            .map(|(name, uses)| {
                let (guarded, occurrences) = split(uses);
                VariableUse {
                    name,
                    guarded: guarded.into_iter().all(|g| g),
                    certainty: certainty_of(&occurrences),
                    occurrences,
                }
            })
            .collect();
        let properties = group(c.properties)
            .into_iter()
            .map(|(path, uses)| {
                let (extras, occurrences) = split(uses);
                PropertyPath {
                    root: extras[0].0.clone(),
                    null_safe: extras.iter().any(|e| e.1),
                    null_coalesced: extras.iter().all(|e| e.2),
                    path,
                    certainty: certainty_of(&occurrences),
                    occurrences,
                }
            })
            .collect();
        let functions = group(c.functions)
            .into_iter()
            .map(|(name, uses)| {
                let (_, occurrences) = split(uses);
                FunctionUse {
                    name,
                    certainty: certainty_of(&occurrences),
                    occurrences,
                }
            })
            .collect();
        let methods = group(c.methods)
            .into_iter()
            .map(|((name, receiver), uses)| {
                let (null_safe, occurrences) = split(uses);
                MethodUse {
                    name,
                    receiver,
                    null_safe: null_safe.into_iter().any(|n| n),
                    certainty: certainty_of(&occurrences),
                    occurrences,
                }
            })
            .collect();
        let operators = group(c.operators)
            .into_iter()
            .map(|((kind, operator), uses)| {
                let (_, occurrences) = split(uses);
                OperatorUse {
                    operator,
                    kind,
                    certainty: certainty_of(&occurrences),
                    occurrences,
                }
            })
            .collect();
        let literals = group(c.literals)
            .into_iter()
            .map(|((kind, value), uses)| {
                let (_, occurrences) = split(uses);
                LiteralUse {
                    kind,
                    value,
                    certainty: certainty_of(&occurrences),
                    occurrences,
                }
            })
            .collect();

        Analysis {
            expression: None,
            variables,
            properties,
            functions,
            methods,
            operators,
            literals,
            constant_references: c.constants,
            index_accesses: c.indexes,
            dynamic_dependencies: c.dynamics,
            array_literals: c.arrays,
            hash_literals: c.hashes,
            node_count,
            depth,
            complexity,
        }
    }
}

impl Analysis {
    /// The names of the variables, in order of first use.
    pub fn variable_names(&self) -> Vec<&str> {
        self.variables.iter().map(|v| v.name.as_str()).collect()
    }

    /// The variables that are always evaluated.
    pub fn definite_variables(&self) -> Vec<&str> {
        self.variables
            .iter()
            .filter(|v| v.is_definite())
            .map(|v| v.name.as_str())
            .collect()
    }

    /// The variables that are only evaluated for some data.
    pub fn potential_variables(&self) -> Vec<&str> {
        self.variables
            .iter()
            .filter(|v| !v.is_definite())
            .map(|v| v.name.as_str())
            .collect()
    }

    /// The use of a variable, if the expression reads it.
    pub fn variable(&self, name: &str) -> Option<&VariableUse> {
        self.variables.iter().find(|v| v.name == name)
    }

    /// The static property paths, in order of first use.
    pub fn property_paths(&self) -> Vec<&str> {
        self.properties.iter().map(|p| p.path.as_str()).collect()
    }

    /// The property paths that are always evaluated.
    pub fn definite_property_paths(&self) -> Vec<&str> {
        self.properties
            .iter()
            .filter(|p| p.is_definite())
            .map(|p| p.path.as_str())
            .collect()
    }

    /// The property paths that are only evaluated for some data.
    pub fn potential_property_paths(&self) -> Vec<&str> {
        self.properties
            .iter()
            .filter(|p| !p.is_definite())
            .map(|p| p.path.as_str())
            .collect()
    }

    /// The names of the functions called.
    pub fn function_names(&self) -> Vec<&str> {
        self.functions.iter().map(|f| f.name.as_str()).collect()
    }

    /// The names of the methods called (without their receiver).
    pub fn method_names(&self) -> Vec<&str> {
        self.methods.iter().map(|m| m.name.as_str()).collect()
    }

    /// The operators used, as written (`>`, `&&`, `? :`, `??`...).
    pub fn operator_names(&self) -> Vec<&str> {
        self.operators.iter().map(|o| o.operator.as_str()).collect()
    }

    /// The text of the string literals.
    pub fn string_literals(&self) -> Vec<&str> {
        self.literals
            .iter()
            .filter(|l| l.kind == LiteralKind::String)
            .map(|l| l.value.as_str())
            .collect()
    }

    /// Whether some access cannot be resolved statically, so the lists above
    /// may not be everything the expression reads.
    pub fn has_dynamic_dependencies(&self) -> bool {
        !self.dynamic_dependencies.is_empty()
    }

    /// A human-readable summary, one line per kind of finding (the kinds with
    /// nothing found are left out). It is also what `Display` prints.
    ///
    /// ```
    /// use expression_language::ExpressionLanguage;
    ///
    /// let analysis = ExpressionLanguage::new().analyze("a && b.c")?;
    /// assert_eq!(
    ///     analysis.report(),
    ///     "Expression: a && b.c\n\
    ///      Variables: a (definite), b (potential)\n\
    ///      Properties: b.c (potential)\n\
    ///      Operators: && (binary, definite)\n\
    ///      Metrics: 5 nodes, depth 3, complexity 10",
    /// );
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn report(&self) -> String {
        fn line<T>(out: &mut Vec<String>, title: &str, items: &[T], show: impl Fn(&T) -> String) {
            if !items.is_empty() {
                let items: Vec<String> = items.iter().map(show).collect();
                out.push(format!("{}: {}", title, items.join(", ")));
            }
        }
        let mut out = Vec::new();
        if let Some(expression) = &self.expression {
            out.push(format!("Expression: {}", expression));
        }
        line(&mut out, "Variables", &self.variables, |v| {
            let guarded = if v.guarded { ", guarded by ??" } else { "" };
            format!("{} ({}{})", v.name, v.certainty, guarded)
        });
        line(&mut out, "Properties", &self.properties, |p| {
            let mut notes = vec![p.certainty.to_string()];
            if p.null_safe {
                notes.push("null-safe".to_owned());
            }
            if p.null_coalesced {
                notes.push("guarded by ??".to_owned());
            }
            format!("{} ({})", p.path, notes.join(", "))
        });
        line(&mut out, "Functions", &self.functions, |f| {
            format!("{} ({})", f.name, f.certainty)
        });
        line(&mut out, "Methods", &self.methods, |m| {
            let name = match &m.receiver {
                Some(r) => format!("{}.{}", r, m.name),
                None => format!("<expression>.{}", m.name),
            };
            format!("{} ({})", name, m.certainty)
        });
        line(&mut out, "Operators", &self.operators, |o| {
            let kind = serde_name(o.kind);
            format!("{} ({}, {})", o.operator, kind, o.certainty)
        });
        line(&mut out, "Literals", &self.literals, |l| {
            let value = match l.kind {
                LiteralKind::String => format!("{:?}", l.value),
                _ => l.value.clone(),
            };
            format!("{} ({})", value, l.certainty)
        });
        line(&mut out, "Constants", &self.constant_references, |c| {
            format!("{}({:?}) ({})", c.function, c.name, c.certainty)
        });
        line(&mut out, "Dynamic", &self.dynamic_dependencies, |d| {
            format!("{} ({})", d.expression, d.certainty)
        });
        if self.array_literals + self.hash_literals > 0 {
            out.push(format!(
                "Arrays: {} lists, {} hashes",
                self.array_literals, self.hash_literals
            ));
        }
        out.push(format!(
            "Metrics: {} nodes, depth {}, complexity {}",
            self.node_count, self.depth, self.complexity
        ));
        out.join("\n")
    }
}

/// The lowercase name of an operator kind, as in JSON.
fn serde_name(kind: OperatorKind) -> &'static str {
    match kind {
        OperatorKind::Unary => "unary",
        OperatorKind::Binary => "binary",
        OperatorKind::Ternary => "ternary",
        OperatorKind::Elvis => "elvis",
        OperatorKind::NullCoalesce => "null_coalesce",
    }
}

impl fmt::Display for Analysis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.report())
    }
}

/// Both unknown variables and unknown functions are accepted: an analysis has
/// to work on any rule, whatever the host registers.
const ANALYSIS_FLAGS: u32 = IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS;

impl ExpressionLanguage {
    /// Statically analyses an expression: what it reads, calls and uses,
    /// without evaluating it. See the [module documentation](self) for what the
    /// [`Analysis`] holds.
    ///
    /// The expression is parsed in the dialect of this instance, accepting any
    /// variable and function (`IGNORE_UNKNOWN_VARIABLES |
    /// IGNORE_UNKNOWN_FUNCTIONS`), so it works on arbitrary rules; use
    /// [`lint`](ExpressionLanguage::lint) to check names. The limits of the
    /// instance apply (length, tokens, tree size), the access policy does not:
    /// an analysis is how you find out what a policy would refuse. Nothing is
    /// cached. An already parsed expression is analysed without spans.
    ///
    /// ```
    /// use expression_language::analysis::Certainty;
    /// use expression_language::ExpressionLanguage;
    ///
    /// let el = ExpressionLanguage::new();
    /// let a = el.analyze("user?.profile.name ?? default_name")?;
    /// assert_eq!(a.variable_names(), ["user", "default_name"]);
    /// // `user?.profile.name` is evaluated; the null-safe link may stop it early
    /// assert_eq!(a.properties[0].path, "user.profile.name");
    /// assert!(a.properties[0].null_safe && a.properties[0].null_coalesced);
    /// assert_eq!(a.properties[0].certainty, Certainty::Potential);
    /// // the span of `user` in the source
    /// let span = a.variables[0].occurrences[0].span.unwrap();
    /// assert_eq!(span.slice("user?.profile.name ?? default_name"), "user");
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn analyze(&self, expression: impl ExpressionSource) -> Result<Analysis> {
        if let Some(parsed) = expression.as_parsed() {
            check_tree(parsed.nodes(), self.limits())?;
            let mut analysis = Analysis::of(parsed.nodes());
            analysis.expression = Some(expression.source().to_owned());
            return Ok(analysis);
        }
        let source = expression.source();
        let dialect: Dialect = self.dialect();
        let stream = Lexer::with_dialect(dialect)
            .limited_by(self.limits())
            .tokenize_with_spans(source)?;
        let (node, variables, spans) = Parser::new(Vec::<String>::new())
            .with_dialect(dialect)
            .with_limits(self.limits())
            .parse_with_variables_and_spans(stream, &[], ANALYSIS_FLAGS)?;
        let mut analysis = Analysis::of_with_spans(&node, &spans);
        // the parser's own notion of "guarded": the next token is `??`
        for variable in &mut analysis.variables {
            variable.guarded = variables
                .get(&variable.name)
                .is_some_and(|cursor| cursor.is_none());
        }
        analysis.expression = Some(source.to_owned());
        Ok(analysis)
    }
}
