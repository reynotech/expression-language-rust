//! The type model and the [`Schema`] that
//! [`ExpressionLanguage::validate`](crate::ExpressionLanguage::validate) checks
//! expressions against.
//!
//! PHP and JavaScript are not statically typed, and neither is this crate: a
//! schema is an *opt-in description of the data you intend to pass* to an
//! expression. Validation uses it to find mistakes before any data exists
//! (a typo in a variable, a property that is not there, a function called with
//! the wrong number of arguments), and stays silent whenever it cannot tell:
//! [`Type::Any`] and [`Type::Unknown`] are valid everywhere.
//!
//! ```
//! use expression_language::schema::{Object, Schema, Type};
//!
//! let schema = Schema::new()
//!     .number("order.total")
//!     .string("order.status")
//!     .boolean("user.active")
//!     .optional("user.nickname", Type::String)
//!     .array("tags", Type::String)
//!     .field("items[].price", Type::Number)
//!     .object("customer", Object::new().string("name").integer("age"))
//!     .enumeration("order.kind", ["retail", "wholesale"])
//!     .closed();
//!
//! assert_eq!(schema.type_of("order.total"), Some(Type::Number));
//! assert_eq!(schema.type_of("items[].price"), Some(Type::Number));
//! assert_eq!(schema.type_of("customer.age"), Some(Type::Integer));
//! assert_eq!(schema.type_of("order.missing"), None);
//! ```
//!
//! # Paths
//!
//! The builder methods take a *path*: dotted names (`order.total`) declare
//! nested objects, created on the way and merged with what is already there,
//! and `[]` declares the element of an array (`items[].price` is an array of
//! objects with a `price`; `matrix[][]` an array of arrays).
//!
//! # Open and closed schemas
//!
//! By default a schema is *open*: a variable or property it does not mention
//! is [`Type::Unknown`] and is accepted. [`Schema::closed`] turns the
//! undeclared variables into `EL001` errors and, for every object that does
//! not say otherwise (see [`Object::additional`]), the undeclared properties
//! into `EL002` errors.
//!
//! # JSON
//!
//! With the `serde` feature a [`Type`] is `{"type": "<kind>"}` plus an `"of"`
//! member for the kinds that have a payload:
//!
//! ```text
//! {"type": "string"}
//! {"type": "array", "of": {"type": "number"}}
//! {"type": "optional", "of": {"type": "string"}}
//! {"type": "union", "of": [{"type": "string"}, {"type": "integer"}]}
//! {"type": "enum", "of": ["open", "closed", 3, true]}
//! {"type": "object", "of": {"properties": {"total": {"type": "number"}}, "additional": "deny"}}
//! ```
//!
//! `additional` is `"allow"`, `"deny"` or `{"typed": <type>}` and is omitted
//! when the object inherits the policy of the schema. A [`Schema`] is
//! `{"variables": {name: type}, "functions": {name: signature}, "closed": bool}`.
//!
//! ```
//! # #[cfg(feature = "serde")]
//! # {
//! use expression_language::schema::{Schema, Type};
//!
//! let schema = Schema::new().number("order.total").closed();
//! let json = serde_json::to_value(&schema).unwrap();
//! assert_eq!(json["closed"], true);
//! assert_eq!(json["variables"]["order"]["of"]["properties"]["total"]["type"], "number");
//! let back: Schema = serde_json::from_value(json).unwrap();
//! assert_eq!(back, schema);
//! # }
//! ```

use crate::function::FunctionSignature;
use crate::value::Value;
use indexmap::IndexMap;
use std::fmt;

/// A literal value an [`Type::Enum`] allows.
///
/// ```
/// use expression_language::schema::EnumValue;
///
/// assert_eq!(EnumValue::from("open").to_string(), "'open'");
/// assert_eq!(EnumValue::from(3).to_string(), "3");
/// assert_eq!(EnumValue::from(true).to_string(), "true");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(untagged))]
pub enum EnumValue {
    /// `true` or `false`.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A string.
    String(String),
}

impl EnumValue {
    /// The runtime value this literal stands for.
    ///
    /// ```
    /// use expression_language::{schema::EnumValue, Value};
    ///
    /// assert_eq!(EnumValue::from("a").to_value(), Value::from("a"));
    /// ```
    pub fn to_value(&self) -> Value {
        match self {
            EnumValue::Bool(b) => Value::Bool(*b),
            EnumValue::Int(i) => Value::Int(*i),
            EnumValue::String(s) => Value::String(s.clone()),
        }
    }
}

impl fmt::Display for EnumValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnumValue::Bool(b) => write!(f, "{}", b),
            EnumValue::Int(i) => write!(f, "{}", i),
            EnumValue::String(s) => write!(f, "'{}'", s),
        }
    }
}

impl From<&str> for EnumValue {
    fn from(s: &str) -> Self {
        EnumValue::String(s.to_owned())
    }
}

impl From<String> for EnumValue {
    fn from(s: String) -> Self {
        EnumValue::String(s)
    }
}

impl From<i64> for EnumValue {
    fn from(i: i64) -> Self {
        EnumValue::Int(i)
    }
}

impl From<i32> for EnumValue {
    fn from(i: i32) -> Self {
        EnumValue::Int(i64::from(i))
    }
}

impl From<bool> for EnumValue {
    fn from(b: bool) -> Self {
        EnumValue::Bool(b)
    }
}

/// What an [`Object`] says about the properties it does not list.
///
/// ```
/// use expression_language::schema::{Additional, Object, Type};
///
/// let strict = Object::new().string("name").additional(Additional::Deny);
/// let dictionary = Object::new().additional(Additional::Typed(Box::new(Type::Number)));
/// assert_eq!(strict.additional_policy(), Some(&Additional::Deny));
/// assert!(dictionary.additional_policy().is_some());
/// ```
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Additional {
    /// Any other property may exist; its type is [`Type::Unknown`].
    Allow,
    /// Any other property is an error (`EL002`).
    Deny,
    /// Any other property exists and has this type (a string-keyed map).
    Typed(Box<Type>),
}

/// An object shape: the properties an object (or a string-keyed array) is
/// known to have, with their types.
///
/// This is *not* [`value::Object`](crate::value::Object), the trait host objects
/// implement. A shape describes both host objects and associative arrays;
/// `.name` and `['name']` read the same property.
///
/// ```
/// use expression_language::schema::{Additional, Object, Type};
///
/// let order = Object::new()
///     .number("total")
///     .string("status")
///     .optional("coupon", Type::String)
///     .object("customer", Object::new().string("name"))
///     .additional(Additional::Deny);
/// assert_eq!(order.property("total"), Some(&Type::Number));
/// assert_eq!(order.properties().count(), 4);
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Object {
    properties: IndexMap<String, Type>,
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    additional: Option<Additional>,
}

impl Object {
    /// An object with no known property, whose policy for undeclared
    /// properties is inherited from the schema.
    ///
    /// ```
    /// use expression_language::schema::Object;
    ///
    /// assert_eq!(Object::new().properties().count(), 0);
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets what happens with the properties that are not listed. Without it,
    /// an object follows its schema: [`Additional::Deny`] in a
    /// [`closed`](Schema::closed) one, [`Additional::Allow`] otherwise.
    ///
    /// ```
    /// use expression_language::schema::{Additional, Object};
    ///
    /// let o = Object::new().additional(Additional::Deny);
    /// assert_eq!(o.additional_policy(), Some(&Additional::Deny));
    /// ```
    #[must_use]
    pub fn additional(mut self, policy: Additional) -> Self {
        self.additional = Some(policy);
        self
    }

    /// Shorthand for `additional(Additional::Deny)`.
    ///
    /// ```
    /// use expression_language::schema::{Additional, Object};
    ///
    /// assert_eq!(Object::new().closed().additional_policy(), Some(&Additional::Deny));
    /// ```
    #[must_use]
    pub fn closed(self) -> Self {
        self.additional(Additional::Deny)
    }

    /// The explicit policy for undeclared properties, if any.
    ///
    /// ```
    /// use expression_language::schema::Object;
    ///
    /// assert_eq!(Object::new().additional_policy(), None);
    /// ```
    pub fn additional_policy(&self) -> Option<&Additional> {
        self.additional.as_ref()
    }

    /// The type of a declared property.
    ///
    /// ```
    /// use expression_language::schema::{Object, Type};
    ///
    /// assert_eq!(Object::new().string("a").property("a"), Some(&Type::String));
    /// assert_eq!(Object::new().property("a"), None);
    /// ```
    pub fn property(&self, name: &str) -> Option<&Type> {
        self.properties.get(name)
    }

    /// The declared properties, in declaration order.
    ///
    /// ```
    /// use expression_language::schema::Object;
    ///
    /// let object = Object::new().string("b").string("a");
    /// let names: Vec<&str> = object.properties().map(|(n, _)| n).collect();
    /// assert_eq!(names, ["b", "a"]);
    /// ```
    pub fn properties(&self) -> impl Iterator<Item = (&str, &Type)> {
        self.properties.iter().map(|(n, t)| (n.as_str(), t))
    }

    /// Declares the type at `path`, creating and merging the objects and
    /// arrays on the way (see the [module documentation](self)).
    fn declare_path(&mut self, path: &str, ty: Type) {
        let steps = parse_path(path);
        if let Some((Step::Prop(name), rest)) = steps.split_first() {
            let old = self.properties.get(name).cloned();
            self.properties.insert(name.clone(), merge(old, rest, ty));
        }
    }

    fn merged(mut self, other: Object) -> Object {
        for (name, ty) in other.properties {
            let old = self.properties.get(&name).cloned();
            self.properties.insert(name, merge(old, &[], ty));
        }
        if other.additional.is_some() {
            self.additional = other.additional;
        }
        self
    }
}

impl fmt::Display for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("{")?;
        for (i, (name, ty)) in self.properties.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{}: {}", name, ty)?;
        }
        if let Some(Additional::Typed(ty)) = &self.additional {
            if !self.properties.is_empty() {
                f.write_str(", ")?;
            }
            write!(f, "[key: string]: {}", ty)?;
        }
        f.write_str("}")
    }
}

/// The type of a value, as far as a [`Schema`] can say.
///
/// `Any` is a declaration ("this can be anything, do not check it") and
/// `Unknown` is what the validator concludes when it cannot tell; both are
/// valid wherever a type is expected and never produce a diagnostic.
///
/// ```
/// use expression_language::schema::Type;
///
/// let t = Type::optional(Type::array(Type::String));
/// assert_eq!(t.to_string(), "string[] | null");
/// assert!(t.is_nullable());
/// assert_eq!(Type::union([Type::Integer, Type::String]).to_string(), "integer | string");
/// assert_eq!(Type::enumeration(["open", "closed"]).to_string(), "'open' | 'closed'");
/// ```
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(tag = "type", content = "of", rename_all = "snake_case")
)]
pub enum Type {
    /// Anything: never checked.
    Any,
    /// Not known (for instance an undeclared variable of an open schema).
    Unknown,
    /// `null`.
    Null,
    /// `true` or `false`.
    Boolean,
    /// An integer.
    Integer,
    /// A floating point number.
    Float,
    /// An integer or a float.
    Number,
    /// A string.
    String,
    /// A list or a hash whose values all have this type.
    Array(Box<Type>),
    /// An object or associative array with known properties.
    Object(Object),
    /// One of a closed set of literals.
    Enum(Vec<EnumValue>),
    /// The type or `null` (`T | null`).
    Optional(Box<Type>),
    /// Any of several types.
    Union(Vec<Type>),
}

impl Type {
    /// A list or hash of `elem`.
    ///
    /// ```
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(Type::array(Type::Integer).to_string(), "integer[]");
    /// ```
    pub fn array(elem: Type) -> Type {
        Type::Array(Box::new(elem))
    }

    /// Alias of [`array`](Self::array), for lists.
    ///
    /// ```
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(Type::list(Type::String), Type::array(Type::String));
    /// ```
    pub fn list(elem: Type) -> Type {
        Type::array(elem)
    }

    /// A string-keyed map whose values are `value`.
    ///
    /// ```
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(Type::map(Type::Number).to_string(), "{[key: string]: number}");
    /// ```
    pub fn map(value: Type) -> Type {
        Type::Object(Object::new().additional(Additional::Typed(Box::new(value))))
    }

    /// An object shape.
    ///
    /// ```
    /// use expression_language::schema::{Object, Type};
    ///
    /// assert_eq!(Type::object(Object::new().string("a")).to_string(), "{a: string}");
    /// ```
    pub fn object(object: Object) -> Type {
        Type::Object(object)
    }

    /// `inner | null`. An optional optional is one optional.
    ///
    /// ```
    /// use expression_language::schema::Type;
    ///
    /// let t = Type::optional(Type::optional(Type::Integer));
    /// assert_eq!(t, Type::optional(Type::Integer));
    /// ```
    pub fn optional(inner: Type) -> Type {
        match inner {
            Type::Optional(_) | Type::Any | Type::Unknown | Type::Null => inner,
            other => Type::Optional(Box::new(other)),
        }
    }

    /// The union of `types`, flattened and without duplicates. A union that
    /// contains [`Type::Any`] is `Any`; one that contains [`Type::Unknown`] is
    /// `Unknown`; a union of one type is that type.
    ///
    /// ```
    /// use expression_language::schema::Type;
    ///
    /// let t = Type::union([Type::String, Type::union([Type::String, Type::Null])]);
    /// assert_eq!(t.to_string(), "string | null");
    /// assert_eq!(Type::union([Type::Integer, Type::Any]), Type::Any);
    /// ```
    pub fn union(types: impl IntoIterator<Item = Type>) -> Type {
        let mut flat: Vec<Type> = Vec::new();
        let mut any = false;
        let mut unknown = false;
        for ty in types {
            for atom in ty.atoms() {
                match atom {
                    Type::Any => any = true,
                    Type::Unknown => unknown = true,
                    other => {
                        if !flat.contains(&other) {
                            flat.push(other);
                        }
                    }
                }
            }
        }
        if any {
            return Type::Any;
        }
        if unknown {
            return Type::Unknown;
        }
        match flat.len() {
            0 => Type::Unknown,
            1 => flat.remove(0),
            _ => Type::Union(flat),
        }
    }

    /// An enumeration of literals.
    ///
    /// ```
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(Type::enumeration([1, 2, 3]).to_string(), "1 | 2 | 3");
    /// ```
    pub fn enumeration<V: Into<EnumValue>>(values: impl IntoIterator<Item = V>) -> Type {
        Type::Enum(values.into_iter().map(Into::into).collect())
    }

    /// Whether `null` is one of the possible values (`Any` and `Unknown` are
    /// not: nothing is known about them).
    ///
    /// ```
    /// use expression_language::schema::Type;
    ///
    /// assert!(Type::optional(Type::String).is_nullable());
    /// assert!(Type::Null.is_nullable());
    /// assert!(!Type::Any.is_nullable());
    /// ```
    pub fn is_nullable(&self) -> bool {
        self.atoms().iter().any(|t| matches!(t, Type::Null))
    }

    /// Whether nothing is known about the value (`Any` or `Unknown`, alone
    /// or inside a union).
    ///
    /// ```
    /// use expression_language::schema::Type;
    ///
    /// assert!(Type::Any.is_dynamic());
    /// assert!(!Type::String.is_dynamic());
    /// ```
    pub fn is_dynamic(&self) -> bool {
        self.atoms()
            .iter()
            .any(|t| matches!(t, Type::Any | Type::Unknown))
    }

    /// The type without `null`, `None` when it was only `null`.
    ///
    /// ```
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(Type::optional(Type::String).without_null(), Some(Type::String));
    /// assert_eq!(Type::Null.without_null(), None);
    /// ```
    pub fn without_null(&self) -> Option<Type> {
        let rest: Vec<Type> = self
            .atoms()
            .into_iter()
            .filter(|t| !matches!(t, Type::Null))
            .collect();
        if rest.is_empty() {
            None
        } else {
            Some(Type::union(rest))
        }
    }

    /// The alternatives of the type: the members of a union, the inner type
    /// and `null` of an optional, or the type itself.
    pub(crate) fn atoms(&self) -> Vec<Type> {
        match self {
            Type::Optional(inner) => {
                let mut atoms = inner.atoms();
                if !atoms.contains(&Type::Null) {
                    atoms.push(Type::Null);
                }
                atoms
            }
            Type::Union(types) => {
                let mut atoms: Vec<Type> = Vec::new();
                for ty in types {
                    for atom in ty.atoms() {
                        if !atoms.contains(&atom) {
                            atoms.push(atom);
                        }
                    }
                }
                atoms
            }
            other => vec![other.clone()],
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Any => f.write_str("any"),
            Type::Unknown => f.write_str("unknown"),
            Type::Null => f.write_str("null"),
            Type::Boolean => f.write_str("boolean"),
            Type::Integer => f.write_str("integer"),
            Type::Float => f.write_str("float"),
            Type::Number => f.write_str("number"),
            Type::String => f.write_str("string"),
            Type::Array(elem) => match &**elem {
                Type::Union(_) | Type::Optional(_) => write!(f, "({})[]", elem),
                Type::Enum(values) if values.len() > 1 => write!(f, "({})[]", elem),
                other => write!(f, "{}[]", other),
            },
            Type::Object(object) => object.fmt(f),
            Type::Enum(values) => {
                for (i, v) in values.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" | ")?;
                    }
                    write!(f, "{}", v)?;
                }
                Ok(())
            }
            Type::Optional(inner) => write!(f, "{} | null", inner),
            Type::Union(types) => {
                for (i, t) in types.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" | ")?;
                    }
                    write!(f, "{}", t)?;
                }
                Ok(())
            }
        }
    }
}

/// One step of a path: a named property or the element of an array.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Prop(String),
    Elem,
}

/// `items[].price` is `Prop(items), Elem, Prop(price)`. Empty names are skipped.
pub(crate) fn parse_path(path: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    for segment in path.split('.') {
        let end = segment.find('[').unwrap_or(segment.len());
        let name = segment[..end].trim();
        if name.is_empty() {
            continue;
        }
        steps.push(Step::Prop(name.to_owned()));
        for _ in 0..segment[end..].matches("[]").count() {
            steps.push(Step::Elem);
        }
    }
    steps
}

/// Puts `ty` at `steps` below `existing`, building the objects and arrays on
/// the way and keeping what is already declared.
fn merge(existing: Option<Type>, steps: &[Step], ty: Type) -> Type {
    match steps.split_first() {
        None => match (existing, ty) {
            (Some(Type::Object(old)), Type::Object(new)) => Type::Object(old.merged(new)),
            (_, ty) => ty,
        },
        Some((Step::Prop(name), rest)) => {
            let (mut object, nullable) = match existing {
                Some(Type::Object(o)) => (o, false),
                Some(Type::Optional(inner)) => match *inner {
                    Type::Object(o) => (o, true),
                    _ => (Object::new(), false),
                },
                _ => (Object::new(), false),
            };
            let old = object.properties.get(name).cloned();
            object.properties.insert(name.clone(), merge(old, rest, ty));
            let result = Type::Object(object);
            if nullable {
                Type::Optional(Box::new(result))
            } else {
                result
            }
        }
        Some((Step::Elem, rest)) => {
            let (elem, nullable) = match existing {
                Some(Type::Array(e)) => (Some(*e), false),
                Some(Type::Optional(inner)) => match *inner {
                    Type::Array(e) => (Some(*e), true),
                    _ => (None, false),
                },
                _ => (None, false),
            };
            let result = Type::Array(Box::new(merge(elem, rest, ty)));
            if nullable {
                Type::Optional(Box::new(result))
            } else {
                result
            }
        }
    }
}

/// The builder methods [`Schema`] and [`Object`] share. `$ctor` is the
/// expression that makes the builder in the examples and `$lookup` the one
/// that reads the declared type of `x` back, as text.
macro_rules! shape_builders {
    ($ctor:literal, $lookup:literal) => {
        shape_builders!(@doc $ctor, $lookup, "Declares `path` with an explicit [`Type`].",
            "field(\"x\", Type::Number)", "number",
            pub fn field(mut self, path: &str, ty: Type) -> Self {
                self.declare_path(path, ty);
                self
            });
        shape_builders!(@simple $ctor, $lookup, any, Type::Any, "any", "Declares `path` as [`Type::Any`].");
        shape_builders!(@simple $ctor, $lookup, boolean, Type::Boolean, "boolean", "Declares `path` as [`Type::Boolean`].");
        shape_builders!(@simple $ctor, $lookup, integer, Type::Integer, "integer", "Declares `path` as [`Type::Integer`].");
        shape_builders!(@simple $ctor, $lookup, float, Type::Float, "float", "Declares `path` as [`Type::Float`].");
        shape_builders!(@simple $ctor, $lookup, number, Type::Number, "number", "Declares `path` as [`Type::Number`].");
        shape_builders!(@simple $ctor, $lookup, string, Type::String, "string", "Declares `path` as [`Type::String`].");
        shape_builders!(@doc $ctor, $lookup, "Declares `path` as `ty | null`.",
            "optional(\"x\", Type::String)", "string | null",
            pub fn optional(self, path: &str, ty: Type) -> Self {
                self.field(path, Type::optional(ty))
            });
        shape_builders!(@doc $ctor, $lookup, "Declares `path` as an array of `elem`.",
            "array(\"x\", Type::Integer)", "integer[]",
            pub fn array(self, path: &str, elem: Type) -> Self {
                self.field(path, Type::array(elem))
            });
        shape_builders!(@doc $ctor, $lookup, "Declares `path` as a string-keyed map of `value`.",
            "map(\"x\", Type::Number)", "{[key: string]: number}",
            pub fn map(self, path: &str, value: Type) -> Self {
                self.field(path, Type::map(value))
            });
        shape_builders!(@doc $ctor, $lookup,
            "Declares `path` as an object with the given shape; merged with what the path already holds.",
            "object(\"x\", Object::new().string(\"a\"))", "{a: string}",
            pub fn object(self, path: &str, shape: Object) -> Self {
                self.field(path, Type::Object(shape))
            });
        shape_builders!(@doc $ctor, $lookup, "Declares `path` as one of a closed set of literals.",
            "enumeration(\"x\", [\"a\", \"b\"])", "'a' | 'b'",
            pub fn enumeration<V: Into<EnumValue>>(
                self,
                path: &str,
                values: impl IntoIterator<Item = V>,
            ) -> Self {
                self.field(path, Type::enumeration(values))
            });
        shape_builders!(@doc $ctor, $lookup, "Declares `path` as any of `types`.",
            "union(\"x\", [Type::Integer, Type::String])", "integer | string",
            pub fn union(self, path: &str, types: impl IntoIterator<Item = Type>) -> Self {
                self.field(path, Type::union(types))
            });
    };
    (@simple $ctor:literal, $lookup:literal, $name:ident, $ty:expr, $shown:literal, $summary:literal) => {
        shape_builders!(@doc $ctor, $lookup, $summary,
            concat!(stringify!($name), "(\"x\")"), $shown,
            pub fn $name(self, path: &str) -> Self {
                self.field(path, $ty)
            });
    };
    (@doc $ctor:literal, $lookup:literal, $summary:expr, $call:expr, $expected:expr, $item:item) => {
        #[doc = $summary]
        ///
        /// ```
        /// use expression_language::schema::{Object, Schema, Type};
        ///
        #[doc = concat!("let s = ", $ctor, ".", $call, ";")]
        #[doc = concat!("assert_eq!(", $lookup, ", Some(", stringify!($expected), ".to_string()));")]
        /// ```
        #[must_use]
        $item
    };
}

impl Object {
    shape_builders!("Object::new()", "s.property(\"x\").map(|t| t.to_string())");
}

/// The variables, their types and the functions an expression is checked
/// against. See the [module documentation](self) for paths, open and closed
/// schemas and the JSON form.
///
/// ```
/// use expression_language::schema::Schema;
/// use expression_language::ExpressionLanguage;
///
/// let schema = Schema::new().number("order.total").string("order.status").closed();
/// let el = ExpressionLanguage::new();
/// assert!(el.validate("order.total > 100 and order.status == 'open'", &schema)?.is_empty());
/// let diagnostics = el.validate("order.totl > 100", &schema)?;
/// assert_eq!(diagnostics[0].code, "EL002");
/// # Ok::<(), expression_language::Error>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Schema {
    variables: IndexMap<String, Type>,
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "IndexMap::is_empty")
    )]
    functions: IndexMap<String, FunctionSignature>,
    #[cfg_attr(feature = "serde", serde(default))]
    closed: bool,
}

impl Schema {
    /// An empty, open schema.
    ///
    /// ```
    /// use expression_language::schema::Schema;
    ///
    /// assert!(!Schema::new().is_closed());
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes the schema closed: an undeclared variable is an `EL001` error and
    /// an undeclared property of an object without an explicit
    /// [`Object::additional`] policy an `EL002` error.
    ///
    /// ```
    /// use expression_language::schema::Schema;
    ///
    /// assert!(Schema::new().closed().is_closed());
    /// ```
    #[must_use]
    pub fn closed(mut self) -> Self {
        self.closed = true;
        self
    }

    /// Makes the schema open again (the default).
    ///
    /// ```
    /// use expression_language::schema::Schema;
    ///
    /// assert!(!Schema::new().closed().open().is_closed());
    /// ```
    #[must_use]
    pub fn open(mut self) -> Self {
        self.closed = false;
        self
    }

    /// Whether the schema is closed.
    ///
    /// ```
    /// use expression_language::schema::Schema;
    ///
    /// assert!(Schema::new().closed().is_closed());
    /// ```
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Declares a function by its signature, for functions registered without
    /// metadata or to override the registered metadata. The function must
    /// still be registered in the [`ExpressionLanguage`](crate::ExpressionLanguage)
    /// to run, but validation only needs the signature.
    ///
    /// ```
    /// use expression_language::function::{FunctionSignature, Parameter};
    /// use expression_language::schema::{Schema, Type};
    ///
    /// let schema = Schema::new().function(
    ///     "discount",
    ///     FunctionSignature::new()
    ///         .param(Parameter::new("price", Type::Number))
    ///         .returns(Type::Number),
    /// );
    /// assert!(schema.function_signature("discount").is_some());
    /// ```
    #[must_use]
    pub fn function(mut self, name: impl Into<String>, signature: FunctionSignature) -> Self {
        self.functions.insert(name.into(), signature);
        self
    }

    /// The signature declared for a function.
    ///
    /// ```
    /// use expression_language::schema::Schema;
    ///
    /// assert!(Schema::new().function_signature("f").is_none());
    /// ```
    pub fn function_signature(&self, name: &str) -> Option<&FunctionSignature> {
        self.functions.get(name)
    }

    /// The names of the functions declared in the schema.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    /// use expression_language::schema::Schema;
    ///
    /// let s = Schema::new().function("f", FunctionSignature::new());
    /// assert_eq!(s.function_names().collect::<Vec<_>>(), ["f"]);
    /// ```
    pub fn function_names(&self) -> impl Iterator<Item = &str> {
        self.functions.keys().map(String::as_str)
    }

    /// The declared type of a top-level variable.
    ///
    /// ```
    /// use expression_language::schema::{Schema, Type};
    ///
    /// assert_eq!(Schema::new().integer("n").variable("n"), Some(&Type::Integer));
    /// ```
    pub fn variable(&self, name: &str) -> Option<&Type> {
        self.variables.get(name)
    }

    /// The declared variables, in declaration order.
    ///
    /// ```
    /// use expression_language::schema::Schema;
    ///
    /// let s = Schema::new().integer("a").string("b");
    /// assert_eq!(s.variables().map(|(n, _)| n).collect::<Vec<_>>(), ["a", "b"]);
    /// ```
    pub fn variables(&self) -> impl Iterator<Item = (&str, &Type)> {
        self.variables.iter().map(|(n, t)| (n.as_str(), t))
    }

    /// The type found by following a path (`order.total`, `items[].price`),
    /// `None` when the path leaves what the schema declares.
    ///
    /// ```
    /// use expression_language::schema::{Schema, Type};
    ///
    /// let s = Schema::new().number("order.total").field("tags[]", Type::String);
    /// assert_eq!(s.type_of("order.total"), Some(Type::Number));
    /// assert_eq!(s.type_of("tags[]"), Some(Type::String));
    /// assert_eq!(s.type_of("order.nope"), None);
    /// ```
    pub fn type_of(&self, path: &str) -> Option<Type> {
        let steps = parse_path(path);
        let (Step::Prop(name), rest) = steps.split_first()? else {
            return None;
        };
        let mut current = self.variables.get(name)?.clone();
        for step in rest {
            let atoms: Vec<Type> = current
                .atoms()
                .into_iter()
                .filter(|t| *t != Type::Null)
                .collect();
            current = match (step, atoms.as_slice()) {
                (Step::Prop(name), [Type::Object(o)]) => match o.property(name) {
                    Some(t) => t.clone(),
                    None => match o.additional_policy() {
                        Some(Additional::Typed(t)) => (**t).clone(),
                        _ => return None,
                    },
                },
                (Step::Elem, [Type::Array(e)]) => (**e).clone(),
                _ => return None,
            };
        }
        Some(current)
    }

    fn declare_path(&mut self, path: &str, ty: Type) {
        let steps = parse_path(path);
        if let Some((Step::Prop(name), rest)) = steps.split_first() {
            let old = self.variables.get(name).cloned();
            self.variables.insert(name.clone(), merge(old, rest, ty));
        }
    }

    shape_builders!("Schema::new()", "s.type_of(\"x\").map(|t| t.to_string())");
}
