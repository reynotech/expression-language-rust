//! `SerializedParsedExpression`: an expression whose node tree is kept in
//! serialized form until it is needed.
//!
//! PHP stores the result of `serialize($parsedExpression->getNodes())` and
//! `unserialize()`s it lazily. The Rust equivalent is JSON produced by
//! `serde_json`, available behind the default-off cargo feature `serde`:
//!
//! ```toml
//! expression-language = { version = "0.2", features = ["serde"] }
//! ```
//!
//! With the feature enabled, [`Node`] (and everything it contains: constants,
//! arrays, [`Value`](crate::Value)s...) implements `Serialize`/`Deserialize`, and
//! [`ParsedExpression::serialize`] returns the string to hand to
//! [`SerializedParsedExpression::new`]. Objects ([`Value::Object`](crate::Value::Object)) cannot be
//! serialized, like PHP closures: serializing a tree holding one is an error.
//!
//! Like in PHP, the serialized form MUST come from a trusted source.
//!
//! Without the feature the type still exists (the expression text can always
//! be used), but [`get_nodes`](SerializedParsedExpression::get_nodes) fails.

use crate::error::{Error, Result};
use crate::expression::{ExpressionSource, ParsedExpression};
use crate::limits::{exceeded, tree_stats, ExecutionLimits, LimitKind};
use crate::node::Node;
use std::fmt;
use std::sync::{Arc, OnceLock};

/// An already serialized parsed expression.
///
/// When used where an expression is expected (`evaluate`, `compile`...), the
/// nodes are deserialized once and the expression is not parsed again. If the
/// payload cannot be deserialized, the expression text is parsed as usual
/// (PHP would raise a `TypeError`); [`get_nodes`](Self::get_nodes) reports the
/// failure.
#[derive(Clone, Debug)]
pub struct SerializedParsedExpression {
    expression: Arc<str>,
    nodes: String,
    max_size: Option<usize>,
    max_nodes: Option<usize>,
    max_depth: Option<usize>,
    parsed: OnceLock<Option<ParsedExpression>>,
}

impl SerializedParsedExpression {
    /// `expression` is the expression text, `nodes` the serialized node tree
    /// (see [`ParsedExpression::serialize`]).
    pub fn new(expression: impl AsRef<str>, nodes: impl Into<String>) -> Self {
        SerializedParsedExpression {
            expression: Arc::from(expression.as_ref()),
            nodes: nodes.into(),
            max_size: None,
            max_nodes: None,
            max_depth: None,
            parsed: OnceLock::new(),
        }
    }

    /// Bounds what unserializing may cost: `max_deserialized_size` (bytes of
    /// the serialized form, checked before anything is decoded),
    /// `max_deserialized_nodes` and `max_ast_depth` (checked on the
    /// unserialized tree) of the limits. A payload over a limit makes
    /// [`get_nodes`](Self::get_nodes) fail with [`Error::Limit`].
    ///
    /// Without the limits the whole payload is decoded, however large.
    ///
    /// ```
    /// use expression_language::{Error, ExecutionLimits, LimitKind, SerializedParsedExpression};
    ///
    /// let payload = SerializedParsedExpression::new("1", "x".repeat(100))
    ///     .with_limits(&ExecutionLimits::default().with_max_deserialized_size(10));
    /// match payload.get_nodes().unwrap_err() {
    ///     Error::Limit(e) => assert_eq!(e.limit, LimitKind::MaxDeserializedSize),
    ///     other => panic!("{other:?}"),
    /// }
    /// ```
    #[must_use]
    pub fn with_limits(mut self, limits: &ExecutionLimits) -> Self {
        self.max_size = limits.max_deserialized_size;
        self.max_nodes = limits.max_deserialized_nodes;
        self.max_depth = limits.max_ast_depth;
        // the limits may change what a previous call decided
        self.parsed = OnceLock::new();
        self
    }

    /// The expression text.
    pub fn expression(&self) -> &str {
        &self.expression
    }

    /// The serialized nodes, as given to [`new`](Self::new).
    pub fn serialized_nodes(&self) -> &str {
        &self.nodes
    }

    /// Unserializes the nodes. Fails when the payload is not a serialized node
    /// tree (the TypeScript port returns `false`).
    pub fn get_nodes(&self) -> Result<Node> {
        if let Some(max) = self.max_size {
            if self.nodes.len() > max {
                return Err(exceeded(
                    LimitKind::MaxDeserializedSize,
                    max,
                    self.nodes.len(),
                ));
            }
        }
        let nodes = unserialize_nodes(&self.nodes)?;
        if self.max_nodes.is_some() || self.max_depth.is_some() {
            let (count, depth) = tree_stats(&nodes);
            if let Some(max) = self.max_nodes {
                if count > max {
                    return Err(exceeded(LimitKind::MaxDeserializedNodes, max, count));
                }
            }
            if let Some(max) = self.max_depth {
                if depth > max {
                    return Err(exceeded(LimitKind::MaxAstDepth, max, depth));
                }
            }
        }
        Ok(nodes)
    }

    /// The expression and its unserialized nodes as a [`ParsedExpression`].
    pub fn to_parsed(&self) -> Result<ParsedExpression> {
        Ok(ParsedExpression::new(&*self.expression, self.get_nodes()?))
    }
}

impl fmt::Display for SerializedParsedExpression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.expression)
    }
}

impl ExpressionSource for SerializedParsedExpression {
    fn source(&self) -> &str {
        &self.expression
    }

    fn as_parsed(&self) -> Option<&ParsedExpression> {
        self.parsed.get_or_init(|| self.to_parsed().ok()).as_ref()
    }
}

#[cfg(feature = "serde")]
fn unserialize_nodes(nodes: &str) -> Result<Node> {
    serde_json::from_str(nodes)
        .map_err(|e| Error::Runtime(format!("Unable to unserialize the nodes: {}", e)))
}

#[cfg(not(feature = "serde"))]
fn unserialize_nodes(_nodes: &str) -> Result<Node> {
    Err(Error::Logic(
        "Unserializing nodes requires the \"serde\" cargo feature.".into(),
    ))
}

#[cfg(feature = "serde")]
impl ParsedExpression {
    /// Serializes the node tree (PHP: `serialize($parsedExpression->getNodes())`),
    /// ready for [`SerializedParsedExpression::new`].
    ///
    /// Fails when the tree holds a value that cannot be serialized (an object).
    pub fn serialize(&self) -> Result<String> {
        serde_json::to_string(self.nodes()).map_err(|e| Error::Runtime(format!("{}", e)))
    }
}

#[cfg(feature = "serde")]
mod value_serde {
    use crate::value::{Array, Key, Value};
    use serde::de::Deserializer;
    use serde::ser::{Error as _, SerializeSeq, Serializer};
    use serde::{Deserialize, Serialize};

    impl Serialize for Key {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            match self {
                Key::Int(i) => s.serialize_newtype_variant("Key", 0, "Int", i),
                Key::Str(v) => s.serialize_newtype_variant("Key", 1, "Str", v),
            }
        }
    }

    #[derive(Deserialize)]
    #[serde(rename = "Key")]
    enum KeyRepr {
        Int(i64),
        Str(String),
    }

    impl<'de> Deserialize<'de> for Key {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            Ok(match KeyRepr::deserialize(d)? {
                KeyRepr::Int(i) => Key::Int(i),
                KeyRepr::Str(s) => Key::Str(s),
            })
        }
    }

    struct Pairs<'a>(&'a Array);

    impl Serialize for Pairs<'_> {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            let mut seq = s.serialize_seq(Some(self.0.len()))?;
            for pair in self.0.iter() {
                seq.serialize_element(&pair)?;
            }
            seq.end()
        }
    }

    impl Serialize for Array {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            Pairs(self).serialize(s)
        }
    }

    impl<'de> Deserialize<'de> for Array {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            let pairs: Vec<(Key, Value)> = Vec::deserialize(d)?;
            Ok(pairs.into_iter().collect())
        }
    }

    impl Serialize for Value {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            match self {
                Value::Null => s.serialize_unit_variant("Value", 0, "Null"),
                Value::Bool(b) => s.serialize_newtype_variant("Value", 1, "Bool", b),
                Value::Int(i) => s.serialize_newtype_variant("Value", 2, "Int", i),
                // JSON has no NaN/INF
                Value::Float(f) if f.is_nan() => {
                    s.serialize_newtype_variant("Value", 3, "NonFinite", "NAN")
                }
                Value::Float(f) if f.is_infinite() => s.serialize_newtype_variant(
                    "Value",
                    3,
                    "NonFinite",
                    if *f > 0.0 { "INF" } else { "-INF" },
                ),
                Value::Float(f) => s.serialize_newtype_variant("Value", 4, "Float", f),
                Value::String(v) => s.serialize_newtype_variant("Value", 5, "String", v),
                Value::Array(a) => s.serialize_newtype_variant("Value", 6, "Array", a),
                Value::Object(o) => Err(S::Error::custom(format!(
                    "Serialization of '{}' is not allowed",
                    o.class_name()
                ))),
            }
        }
    }

    #[derive(Deserialize)]
    #[serde(rename = "Value")]
    enum ValueRepr {
        Null,
        Bool(bool),
        Int(i64),
        NonFinite(String),
        Float(f64),
        String(String),
        Array(Array),
    }

    impl<'de> Deserialize<'de> for Value {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            Ok(match ValueRepr::deserialize(d)? {
                ValueRepr::Null => Value::Null,
                ValueRepr::Bool(b) => Value::Bool(b),
                ValueRepr::Int(i) => Value::Int(i),
                ValueRepr::Float(f) => Value::Float(f),
                ValueRepr::NonFinite(v) => match v.as_str() {
                    "NAN" => Value::Float(f64::NAN),
                    "INF" => Value::Float(f64::INFINITY),
                    "-INF" => Value::Float(f64::NEG_INFINITY),
                    other => {
                        return Err(serde::de::Error::custom(format!(
                            "invalid float \"{}\"",
                            other
                        )))
                    }
                },
                ValueRepr::String(s) => Value::String(s),
                ValueRepr::Array(a) => Value::Array(a),
            })
        }
    }
}
