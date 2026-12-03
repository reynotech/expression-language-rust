//! Expression wrappers.

use crate::node::Node;
use std::fmt;
use std::sync::Arc;

/// Anything that can be passed where an expression is expected: a `&str`, a
/// `String`, an [`Expression`] or an already parsed [`ParsedExpression`].
pub trait ExpressionSource {
    /// The expression text.
    fn source(&self) -> &str;

    /// The parsed form, when the expression is already parsed.
    fn as_parsed(&self) -> Option<&ParsedExpression> {
        None
    }
}

impl ExpressionSource for str {
    fn source(&self) -> &str {
        self
    }
}
impl ExpressionSource for String {
    fn source(&self) -> &str {
        self
    }
}
impl<T: ExpressionSource + ?Sized> ExpressionSource for &T {
    fn source(&self) -> &str {
        (**self).source()
    }
    fn as_parsed(&self) -> Option<&ParsedExpression> {
        (**self).as_parsed()
    }
}
impl<T: ExpressionSource + ?Sized> ExpressionSource for Arc<T> {
    fn source(&self) -> &str {
        (**self).source()
    }
    fn as_parsed(&self) -> Option<&ParsedExpression> {
        (**self).as_parsed()
    }
}

/// An expression string (Symfony's `Expression`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Expression {
    expression: String,
}

impl Expression {
    pub fn new(expression: impl Into<String>) -> Self {
        Expression {
            expression: expression.into(),
        }
    }
}

impl fmt::Display for Expression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.expression)
    }
}

impl ExpressionSource for Expression {
    fn source(&self) -> &str {
        &self.expression
    }
}

/// An expression together with its parsed tree. Cloning is cheap.
#[derive(Clone, Debug)]
pub struct ParsedExpression {
    expression: Arc<str>,
    nodes: Arc<Node>,
}

impl ParsedExpression {
    pub fn new(expression: impl AsRef<str>, nodes: Node) -> Self {
        ParsedExpression {
            expression: Arc::from(expression.as_ref()),
            nodes: Arc::new(nodes),
        }
    }

    /// Wraps a tree that is already shared (no copy of the tree).
    pub(crate) fn from_arc(expression: &str, nodes: Arc<Node>) -> Self {
        ParsedExpression {
            expression: Arc::from(expression),
            nodes,
        }
    }

    /// The root node of the tree.
    pub fn nodes(&self) -> &Node {
        &self.nodes
    }
}

impl fmt::Display for ParsedExpression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.expression)
    }
}

impl ExpressionSource for ParsedExpression {
    fn source(&self) -> &str {
        &self.expression
    }
    fn as_parsed(&self) -> Option<&ParsedExpression> {
        Some(self)
    }
}

#[cfg(feature = "serde")]
mod serde_impls {
    use super::{Expression, ParsedExpression};
    use crate::node::Node;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    impl Serialize for Expression {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_str(&self.expression)
        }
    }

    impl<'de> Deserialize<'de> for Expression {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            Ok(Expression::new(String::deserialize(d)?))
        }
    }

    #[derive(Serialize)]
    #[serde(rename = "ParsedExpression")]
    struct ParsedRef<'a> {
        expression: &'a str,
        nodes: &'a Node,
    }

    #[derive(Deserialize)]
    #[serde(rename = "ParsedExpression")]
    struct ParsedOwned {
        expression: String,
        nodes: Node,
    }

    impl Serialize for ParsedExpression {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            ParsedRef {
                expression: &self.expression,
                nodes: &self.nodes,
            }
            .serialize(s)
        }
    }

    impl<'de> Deserialize<'de> for ParsedExpression {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            let p = ParsedOwned::deserialize(d)?;
            Ok(ParsedExpression::new(p.expression, p.nodes))
        }
    }
}
