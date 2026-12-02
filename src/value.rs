//! The dynamic value model, mirroring the subset of PHP values that
//! Symfony expressions manipulate.

use crate::error::{Error, Result};
use indexmap::IndexMap;
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// The variables available to an expression.
pub type Values = HashMap<String, Value>;

/// An array key: PHP arrays are ordered maps keyed by integers or strings.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Int(i64),
    Str(String),
}

impl Key {
    /// Converts a value to an array key the way PHP does.
    ///
    /// Decimal integer strings become integers, floats are truncated, booleans
    /// become `0`/`1`, `null` becomes `""`. Arrays and objects are rejected.
    pub fn from_value(value: &Value) -> Result<Key> {
        Ok(match value {
            Value::Null => Key::Str(String::new()),
            Value::Bool(b) => Key::Int(i64::from(*b)),
            Value::Int(i) => Key::Int(*i),
            Value::Float(f) => Key::Int(float_to_int(*f)),
            Value::String(s) => Key::from_str(s),
            Value::Array(_) | Value::Object(_) => {
                return Err(Error::Type(format!(
                    "Cannot access offset of type {} on array",
                    value.type_name()
                )));
            }
        })
    }

    /// The key an `int` or a `string` names, with no conversion: `'12'` stays
    /// the string key `"12"` (the [`Dialect::Strict`](crate::Dialect::Strict)
    /// rule, where [`from_value`](Self::from_value) would make it `12`).
    /// Any other kind is a `TypeError`.
    ///
    /// ```
    /// use expression_language::{Key, Value};
    ///
    /// assert_eq!(Key::strict_from_value(&Value::from("12")).unwrap(), Key::Str("12".into()));
    /// assert_eq!(Key::strict_from_value(&Value::Int(12)).unwrap(), Key::Int(12));
    /// assert!(Key::strict_from_value(&Value::Float(1.0)).is_err());
    /// ```
    pub fn strict_from_value(value: &Value) -> Result<Key> {
        match value {
            Value::Int(i) => Ok(Key::Int(*i)),
            Value::String(s) => Ok(Key::Str(s.clone())),
            other => Err(Error::Type(format!(
                "Cannot access offset of type {} on array",
                other.type_name()
            ))),
        }
    }

    #[allow(clippy::should_implement_trait)]
    /// A string key, normalised (`"12"` becomes `Int(12)`).
    pub fn from_str(s: &str) -> Key {
        match canonical_int(s) {
            Some(i) => Key::Int(i),
            None => Key::Str(s.to_owned()),
        }
    }

    /// The key as a PHP value.
    pub fn to_value(&self) -> Value {
        match self {
            Key::Int(i) => Value::Int(*i),
            Key::Str(s) => Value::String(s.clone()),
        }
    }
}

impl From<i64> for Key {
    fn from(i: i64) -> Self {
        Key::Int(i)
    }
}
impl From<&str> for Key {
    fn from(s: &str) -> Self {
        Key::from_str(s)
    }
}
impl From<String> for Key {
    fn from(s: String) -> Self {
        Key::from_str(&s)
    }
}

/// `"123"` -> 123, but not `"0123"`, `"+1"`, `"-0"` or out-of-range numbers.
fn canonical_int(s: &str) -> Option<i64> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 20 {
        return None;
    }
    let digits = bytes.strip_prefix(b"-").unwrap_or(bytes);
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    if digits[0] == b'0' && (digits.len() > 1 || bytes.len() != digits.len()) {
        return None;
    }
    s.parse::<i64>().ok()
}

/// PHP's float to int conversion (truncation; NaN and infinities become 0).
pub(crate) fn float_to_int(f: f64) -> i64 {
    if !f.is_finite() {
        return 0;
    }
    if (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&f) {
        f as i64
    } else {
        // PHP wraps modulo 2^64 for out-of-range finite floats.
        let m = f.trunc().rem_euclid(18_446_744_073_709_551_616.0);
        (m as u64) as i64
    }
}

/// An ordered map with PHP array semantics (list or hash).
///
/// An `Array` is a value, like a PHP array: changing one never changes
/// another. Internally the storage is shared and copied on write, so
/// **cloning an `Array` is O(1)** (a reference count) whatever its size, and
/// the evaluator reads variables, passes them to functions and compares them
/// without copying their elements. The first mutation of a shared array
/// copies its storage once.
#[derive(Clone, Default)]
pub struct Array {
    storage: Arc<Storage>,
    next_free: i64,
}

/// What the clones of an array share.
struct Storage {
    map: IndexMap<Key, Value>,
    /// [`Value::approx_size`] of the array, once measured (`UNMEASURED` until
    /// then). Mutating the array resets it; the elements cannot change in
    /// place, only be replaced through the array.
    size: AtomicUsize,
}

const UNMEASURED: usize = usize::MAX;

impl Default for Storage {
    fn default() -> Self {
        Storage::new(IndexMap::new())
    }
}

impl Storage {
    fn new(map: IndexMap<Key, Value>) -> Self {
        Storage {
            map,
            size: AtomicUsize::new(UNMEASURED),
        }
    }
}

impl Clone for Storage {
    fn clone(&self) -> Self {
        Storage {
            map: self.map.clone(),
            size: AtomicUsize::new(self.size.load(Ordering::Relaxed)),
        }
    }
}

impl fmt::Debug for Array {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Array")
            .field("map", &self.storage.map)
            .field("next_free", &self.next_free)
            .finish()
    }
}

impl Array {
    pub fn new() -> Self {
        Self::default()
    }

    /// The map, to be changed: copies the storage first when it is shared,
    /// and forgets the size measured.
    fn map_mut(&mut self) -> &mut IndexMap<Key, Value> {
        let storage = Arc::make_mut(&mut self.storage);
        *storage.size.get_mut() = UNMEASURED;
        &mut storage.map
    }

    /// Appends a value with the next free integer key (`$a[] = $v`).
    pub fn push(&mut self, value: Value) {
        let key = self.next_free;
        self.map_mut().insert(Key::Int(key), value);
        self.next_free = key.saturating_add(1);
    }

    /// Sets a key (`$a[$k] = $v`).
    pub fn insert(&mut self, key: Key, value: Value) {
        if let Key::Int(i) = key {
            if i >= self.next_free {
                self.next_free = i.saturating_add(1);
            }
        }
        self.map_mut().insert(key, value);
    }

    pub fn get(&self, key: &Key) -> Option<&Value> {
        self.storage.map.get(key)
    }

    pub fn len(&self) -> usize {
        self.storage.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.storage.map.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Key, &Value)> {
        self.storage.map.iter()
    }

    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.storage.map.values()
    }

    pub fn keys(&self) -> impl Iterator<Item = &Key> {
        self.storage.map.keys()
    }

    /// True when keys are exactly `0, 1, 2...` in order (i.e. not a "hash").
    pub fn is_list(&self) -> bool {
        self.storage
            .map
            .keys()
            .enumerate()
            .all(|(i, k)| *k == Key::Int(i as i64))
    }

    /// Builds a list.
    pub fn from_list<I: IntoIterator<Item = Value>>(items: I) -> Self {
        let mut builder = ArrayBuilder::new();
        for v in items {
            builder.push(v);
        }
        builder.build()
    }

    /// The size [`Value::approx_size`] measured for this array, if it did and
    /// nothing changed since.
    pub(crate) fn measured_size(&self) -> Option<usize> {
        match self.storage.size.load(Ordering::Relaxed) {
            UNMEASURED => None,
            size => Some(size),
        }
    }

    /// Remembers the size of this array, as [`measured_size`](Self::measured_size).
    pub(crate) fn remember_size(&self, size: usize) {
        self.storage.size.store(size, Ordering::Relaxed);
    }
}

/// Builds an [`Array`] without paying for the copy-on-write check at every
/// element: the storage is not shared until it is built.
#[derive(Default)]
pub(crate) struct ArrayBuilder {
    map: IndexMap<Key, Value>,
    next_free: i64,
}

impl ArrayBuilder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_capacity(capacity: usize) -> Self {
        ArrayBuilder {
            map: IndexMap::with_capacity(capacity),
            next_free: 0,
        }
    }

    pub(crate) fn push(&mut self, value: Value) {
        let key = self.next_free;
        self.map.insert(Key::Int(key), value);
        self.next_free = key.saturating_add(1);
    }

    pub(crate) fn insert(&mut self, key: Key, value: Value) {
        if let Key::Int(i) = key {
            if i >= self.next_free {
                self.next_free = i.saturating_add(1);
            }
        }
        self.map.insert(key, value);
    }

    pub(crate) fn build(self) -> Array {
        Array {
            storage: Arc::new(Storage::new(self.map)),
            next_free: self.next_free,
        }
    }
}

impl FromIterator<Value> for Array {
    fn from_iter<T: IntoIterator<Item = Value>>(iter: T) -> Self {
        Array::from_list(iter)
    }
}

impl FromIterator<(Key, Value)> for Array {
    fn from_iter<T: IntoIterator<Item = (Key, Value)>>(iter: T) -> Self {
        let mut builder = ArrayBuilder::new();
        for (k, v) in iter {
            builder.insert(k, v);
        }
        builder.build()
    }
}

/// An object exposed to expressions (`foo.bar`, `foo.method(1)`, `foo[1]`).
///
/// Implement this for your own types to make them reachable from expressions.
pub trait Object: Send + Sync + fmt::Debug {
    /// Class name used in error messages (PHP's `get_debug_type()`).
    fn class_name(&self) -> String {
        "object".to_owned()
    }

    /// Reads a property. `None` means "undefined" (evaluates to `null`).
    fn get_property(&self, _name: &str) -> Option<Value> {
        None
    }

    /// Calls a method. `None` means the method does not exist / is not callable.
    fn call_method(&self, _name: &str, _args: &[Value]) -> Option<Result<Value>> {
        None
    }

    /// Whether the object supports `obj[key]` (PHP `ArrayAccess`).
    fn is_array_access(&self) -> bool {
        false
    }

    /// `ArrayAccess::offsetGet`.
    fn offset_get(&self, _key: &Value) -> Result<Value> {
        Ok(Value::Null)
    }

    /// Whether the object is an enum case (PHP `UnitEnum`), as `enum()` requires.
    fn is_enum_case(&self) -> bool {
        false
    }

    /// `__toString`, used by `~` and string functions.
    fn to_php_string(&self) -> Option<String> {
        None
    }
}

/// A dynamically-built object: handy for tests and ad-hoc data.
#[derive(Default)]
pub struct DynObject {
    class: String,
    properties: HashMap<String, Value>,
    #[allow(clippy::type_complexity)]
    methods: HashMap<String, Arc<dyn Fn(&[Value]) -> Result<Value> + Send + Sync>>,
}

impl DynObject {
    pub fn new(class: impl Into<String>) -> Self {
        DynObject {
            class: class.into(),
            ..Default::default()
        }
    }

    pub fn property(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.properties.insert(name.into(), value.into());
        self
    }

    pub fn method<F>(mut self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value> + Send + Sync + 'static,
    {
        self.methods.insert(name.into(), Arc::new(f));
        self
    }

    pub fn into_value(self) -> Value {
        Value::Object(Arc::new(self))
    }
}

impl fmt::Debug for DynObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DynObject")
            .field("class", &self.class)
            .field("properties", &self.properties)
            .finish_non_exhaustive()
    }
}

impl Object for DynObject {
    fn class_name(&self) -> String {
        self.class.clone()
    }
    fn get_property(&self, name: &str) -> Option<Value> {
        self.properties.get(name).cloned()
    }
    fn call_method(&self, name: &str, args: &[Value]) -> Option<Result<Value>> {
        self.methods.get(name).map(|m| m(args))
    }
}

/// A PHP-like dynamic value.
#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Array),
    Object(Arc<dyn Object>),
}

impl Value {
    /// PHP's `get_debug_type()`.
    pub fn type_name(&self) -> String {
        match self {
            Value::Null => "null".into(),
            Value::Bool(_) => "bool".into(),
            Value::Int(_) => "int".into(),
            Value::Float(_) => "float".into(),
            Value::String(_) => "string".into(),
            Value::Array(_) => "array".into(),
            Value::Object(o) => o.class_name(),
        }
    }

    /// The type name PHP uses in internal-function errors: like
    /// [`type_name`](Self::type_name) but booleans are `true` / `false`.
    pub fn zend_type_name(&self) -> String {
        match self {
            Value::Bool(true) => "true".into(),
            Value::Bool(false) => "false".into(),
            other => other.type_name(),
        }
    }

    /// The type name JavaScript errors use: `typeof`, with `null` and the
    /// class name for objects (the [`Dialect::Js`](crate::Dialect::Js) flavour
    /// of [`zend_type_name`](Self::zend_type_name)).
    pub fn js_type_name(&self) -> String {
        match self {
            Value::Null => "null".into(),
            Value::Bool(_) => "boolean".into(),
            Value::Int(_) | Value::Float(_) => "number".into(),
            Value::String(_) => "string".into(),
            Value::Array(_) => "object".into(),
            Value::Object(o) => o.class_name(),
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// Wraps an [`Object`] implementation.
    pub fn object(o: impl Object + 'static) -> Value {
        Value::Object(Arc::new(o))
    }

    /// Builds a list value.
    pub fn list<I: IntoIterator<Item = Value>>(items: I) -> Value {
        Value::Array(Array::from_list(items))
    }

    /// Builds a hash value from `(key, value)` pairs.
    pub fn hash<K: Into<Key>, V: Into<Value>, I: IntoIterator<Item = (K, V)>>(pairs: I) -> Value {
        Value::Array(
            pairs
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub fn as_float(&self) -> Option<f64> {
        match self {
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Array> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }
}

/// `==` on values is PHP's strict identity (`===`), which is what you want in
/// Rust assertions. Use [`crate::ops::loose_eq`] for PHP's `==`.
impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        crate::ops::strict_eq(self, other)
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
macro_rules! from_int {
    ($($t:ty),*) => {$(
        impl From<$t> for Value {
            fn from(v: $t) -> Self { Value::Int(v as i64) }
        }
    )*};
}
from_int!(i8, i16, i32, i64, u8, u16, u32, isize);
impl From<usize> for Value {
    fn from(v: usize) -> Self {
        i64::try_from(v)
            .map(Value::Int)
            .unwrap_or(Value::Float(v as f64))
    }
}
impl From<u64> for Value {
    fn from(v: u64) -> Self {
        i64::try_from(v)
            .map(Value::Int)
            .unwrap_or(Value::Float(v as f64))
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Float(v)
    }
}
impl From<f32> for Value {
    fn from(v: f32) -> Self {
        Value::Float(f64::from(v))
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::String(v.to_owned())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::String(v)
    }
}
impl From<Array> for Value {
    fn from(v: Array) -> Self {
        Value::Array(v)
    }
}
impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Value::Null, Into::into)
    }
}
impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(v: Vec<T>) -> Self {
        Value::list(v.into_iter().map(Into::into))
    }
}
impl<V: Into<Value>> From<HashMap<String, V>> for Value {
    fn from(v: HashMap<String, V>) -> Self {
        Value::hash(v)
    }
}
impl<V: Into<Value>> From<IndexMap<String, V>> for Value {
    fn from(v: IndexMap<String, V>) -> Self {
        Value::hash(v)
    }
}
