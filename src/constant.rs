//! `ConstantFunctionProvider` and the constants registry.
//!
//! PHP resolves `constant()` against the constants and classes of the running
//! process; Rust has no such thing, so a [`Constants`] registry plays that
//! role. It is cloneable and shared: every clone sees the same entries.
//!
//! Names resolve the way the TypeScript port resolves them against its global
//! object: a *root* name is looked up in the registry, then each `.`-separated
//! segment is read as a member of the previous value (a property of an
//! [`Object`], a key of an array). A `Class::CONST` name resolves the part
//! before `::` the same way and reads `CONST` from it, so classes are plain
//! objects: see [`ConstClass`] and [`EnumCase`].

use crate::error::{Error, Result};
use crate::function::{ExpressionFunction, ExpressionFunctionProvider};
use crate::value::{Key, Object, Value};
use regex::Regex;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// The marker method that tells a [`ConstClass`] apart from any other object.
const CLASS_MARKER: &str = "::class";

/// A class: an object holding constants (PHP `class Foo { const A = 1; }`,
/// an interface, or a JavaScript class with static members).
///
/// ```
/// use expression_language::constant::{ConstClass, Constants};
/// let constants = Constants::new();
/// constants.register_class(ConstClass::new("Roles").constant("ROLE_ADMIN", "admin"));
/// assert_eq!(constants.get("Roles::ROLE_ADMIN").unwrap(), "admin".into());
/// ```
#[derive(Default)]
pub struct ConstClass {
    name: String,
    constants: RwLock<HashMap<String, Value>>,
}

impl ConstClass {
    pub fn new(name: impl Into<String>) -> Self {
        ConstClass {
            name: name.into(),
            constants: RwLock::default(),
        }
    }

    /// Adds a constant (builder style).
    pub fn constant(self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.set(name, value);
        self
    }

    /// Adds or replaces a constant.
    pub fn set(&self, name: impl Into<String>, value: impl Into<Value>) {
        self.constants
            .write()
            .unwrap()
            .insert(name.into(), value.into());
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn into_value(self) -> Value {
        Value::Object(Arc::new(self))
    }
}

impl fmt::Debug for ConstClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConstClass")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Object for ConstClass {
    fn class_name(&self) -> String {
        self.name.clone()
    }

    fn get_property(&self, name: &str) -> Option<Value> {
        self.constants.read().unwrap().get(name).cloned()
    }

    fn call_method(&self, name: &str, _args: &[Value]) -> Option<Result<Value>> {
        (name == CLASS_MARKER).then(|| Ok(Value::Bool(true)))
    }
}

/// Whether the value is a [`ConstClass`].
fn is_class_value(value: &Value) -> bool {
    match value {
        Value::Object(o) => matches!(
            o.call_method(CLASS_MARKER, &[]),
            Some(Ok(Value::Bool(true)))
        ),
        _ => false,
    }
}

/// An enum case (PHP `UnitEnum` / `BackedEnum`): exposes `name` and, when
/// backed, `value`, and answers `true` to [`Object::is_enum_case`].
///
/// Register one with [`Constants::register_enum_case`].
#[derive(Debug, Clone)]
pub struct EnumCase {
    class: String,
    name: String,
    value: Option<Value>,
}

impl EnumCase {
    pub fn new(class: impl Into<String>, name: impl Into<String>) -> Self {
        EnumCase {
            class: class.into(),
            name: name.into(),
            value: None,
        }
    }

    /// Makes it a case of a backed enum.
    pub fn with_value(mut self, value: impl Into<Value>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn into_value(self) -> Value {
        Value::Object(Arc::new(self))
    }
}

impl Object for EnumCase {
    fn class_name(&self) -> String {
        self.class.clone()
    }

    fn get_property(&self, name: &str) -> Option<Value> {
        match name {
            "name" => Some(Value::String(self.name.clone())),
            "value" => self.value.clone(),
            _ => None,
        }
    }

    fn is_enum_case(&self) -> bool {
        true
    }
}

#[derive(Default)]
struct Registry {
    roots: HashMap<String, Value>,
    /// The classes created by `register("Class::CONST", ...)` or `register_class()`.
    classes: HashMap<String, Arc<ConstClass>>,
    defaults: bool,
}

/// A shared registry of the constants `constant()` and `enum()` can resolve.
///
/// [`Constants::new`] starts with the usual PHP core constants (`PHP_INT_MAX`,
/// `PHP_EOL`, `E_ALL`, `M_PI`...); [`Constants::empty`] starts with nothing.
/// Clones share the same entries.
#[derive(Clone)]
pub struct Constants {
    inner: Arc<RwLock<Registry>>,
}

impl Default for Constants {
    fn default() -> Self {
        Constants::new()
    }
}

impl fmt::Debug for Constants {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let registry = self.inner.read().unwrap();
        let mut names: Vec<&String> = registry.roots.keys().collect();
        names.sort();
        f.debug_struct("Constants")
            .field("defaults", &registry.defaults)
            .field("registered", &names)
            .finish()
    }
}

impl Constants {
    /// A registry with the PHP core constants.
    pub fn new() -> Self {
        Constants {
            inner: Arc::new(RwLock::new(Registry {
                defaults: true,
                ..Registry::default()
            })),
        }
    }

    /// A registry with nothing in it.
    pub fn empty() -> Self {
        Constants {
            inner: Arc::default(),
        }
    }

    /// Registers a constant.
    ///
    /// `name` is a root name (`PHP_EOL`, `Config`, `Foo\Bar`), or `Class::CONST`
    /// to add a constant to a class, creating the class when needed.
    pub fn register(&self, name: impl Into<String>, value: impl Into<Value>) -> &Self {
        let name = name.into();
        let name = name.trim_start_matches('\\');
        let value = value.into();
        let mut registry = self.inner.write().unwrap();
        match name.split_once("::") {
            Some((class, constant)) => {
                if let Some(existing) = registry.classes.get(class) {
                    existing.set(constant, value);
                } else {
                    let created = Arc::new(ConstClass::new(class).constant(constant, value));
                    registry.classes.insert(class.to_owned(), created.clone());
                    registry
                        .roots
                        .insert(class.to_owned(), Value::Object(created));
                }
            }
            None => {
                registry.classes.remove(name);
                registry.roots.insert(name.to_owned(), value);
            }
        }
        self
    }

    /// Registers a class (or interface), under its own name.
    pub fn register_class(&self, class: ConstClass) -> &Self {
        let name = class.name.trim_start_matches('\\').to_owned();
        let class = Arc::new(class);
        let mut registry = self.inner.write().unwrap();
        registry.classes.insert(name.clone(), class.clone());
        registry.roots.insert(name, Value::Object(class));
        self
    }

    /// Registers an enum case as `Class::Case` and returns it.
    pub fn register_enum_case(
        &self,
        class: &str,
        case: &str,
        backing_value: Option<Value>,
    ) -> Value {
        let class = class.trim_start_matches('\\');
        let mut case_object = EnumCase::new(class, case);
        if let Some(value) = backing_value {
            case_object = case_object.with_value(value);
        }
        let value = case_object.into_value();
        self.register(format!("{}::{}", class, case), value.clone());
        value
    }

    /// Removes a root name; returns whether it was registered.
    pub fn unregister(&self, name: &str) -> bool {
        let name = name.trim_start_matches('\\');
        let mut registry = self.inner.write().unwrap();
        registry.classes.remove(name);
        registry.roots.remove(name).is_some()
    }

    /// Resolves a name like `constant()` does, without any restriction.
    pub fn get(&self, name: &str) -> Result<Value> {
        self.resolve(name)
            .ok_or_else(|| Error::Php(format!("Constant '{}' is not defined", name)))
    }

    /// The value of a name, or `None` when it is not defined.
    pub fn resolve(&self, name: &str) -> Option<Value> {
        let name = name.trim_start_matches('\\');
        let (path, member) = match name.split_once("::") {
            Some((class, rest)) => (class, Some(rest.split("::").next().unwrap_or(""))),
            None => (name, None),
        };
        let mut segments = path.split('.');
        let mut current = self.root(segments.next()?)?;
        for segment in segments {
            current = member_of(&current, segment)?;
        }
        match member {
            Some(constant) => member_of(&current, constant),
            None => Some(current),
        }
    }

    /// Whether the name resolves to a class or an interface (PHP's
    /// `class_exists() || interface_exists()`).
    pub fn is_class(&self, name: &str) -> bool {
        self.resolve(name).is_some_and(|v| is_class_value(&v))
    }

    fn root(&self, name: &str) -> Option<Value> {
        let registry = self.inner.read().unwrap();
        if let Some(value) = registry.roots.get(name) {
            return Some(value.clone());
        }
        if registry.defaults {
            return default_constants().get(name).cloned();
        }
        None
    }
}

/// `part in current`, then `current[part]`.
fn member_of(value: &Value, name: &str) -> Option<Value> {
    match value {
        Value::Object(o) => o.get_property(name),
        Value::Array(a) => a.get(&Key::from_str(name)).cloned(),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// ConstantFunctionProvider
// ---------------------------------------------------------------------------

const CLASS: &str = "Symfony\\Component\\ExpressionLanguage\\ConstantFunctionProvider";
const RUNTIME_EXCEPTION: &str =
    "Symfony\\Component\\ExpressionLanguage\\Exception\\RuntimeException";
const TYPE_ERROR: &str = "Symfony\\Component\\ExpressionLanguage\\Exception\\TypeError";

/// What `*` stands for in an allowed name.
const WILDCARD: &str = "[^.:]*";
const NEVER: &str = "{(?!)}";
const PREFIX: &str = "{^(?!\\\\?(?i:self|static|parent)::)\\\\?(?:";
const SUFFIX: &str = ")$}D";

/// Provides the `constant()` and `enum()` functions, restricted to a list of
/// allowed constants.
///
/// Each entry is a constant name, such as `PHP_EOL`, `Math.PI` or
/// `Roles::ROLE_ADMIN`, in which `*` matches one segment of the name: any
/// sequence of characters except `.` and `:`. Names are matched
/// case-sensitively; `self::`, `static::` and `parent::` are never allowed, and
/// neither are the segments `__proto__`, `constructor` and `prototype`.
///
/// ```
/// use expression_language::constant::{ConstantFunctionProvider, Constants};
/// use expression_language::ExpressionLanguage;
///
/// let provider = ConstantFunctionProvider::new(&["PHP_INT_*"], Constants::new()).unwrap();
/// let el = ExpressionLanguage::with_providers(&[&provider]).unwrap();
/// assert!(el.evaluate("constant('PHP_INT_SIZE')", &Default::default()).is_ok());
/// assert!(el.evaluate("constant('PHP_EOL')", &Default::default()).is_err());
/// ```
#[derive(Debug, Clone)]
pub struct ConstantFunctionProvider {
    regexp: String,
    constants: Constants,
}

impl ConstantFunctionProvider {
    /// Builds the provider.
    ///
    /// Fails when an entry is empty, or names a class or an object rather
    /// than a constant (use `Class::*` or `object.*` to allow its members).
    pub fn new(allowed: &[&str], constants: Constants) -> Result<Self> {
        let mut patterns: Vec<String> = Vec::new();

        for constant in allowed {
            if constant.is_empty() {
                return Err(Error::Type(
                    "An allowed constant must be a non-empty string.".into(),
                ));
            }
            assert_names_constant(&constants, constant)?;

            // str_replace('\*', '[^.:]*', preg_quote(ltrim($constant, '\\')))
            let pattern = preg_quote(constant.trim_start_matches('\\')).replace("\\*", WILDCARD);
            patterns.push(if pattern.ends_with(WILDCARD) {
                format!("{}+", pattern)
            } else {
                pattern
            });
        }

        let regexp = if patterns.is_empty() {
            NEVER.to_owned()
        } else {
            format!("{}{}{}", PREFIX, patterns.join("|"), SUFFIX)
        };

        Ok(ConstantFunctionProvider { regexp, constants })
    }

    /// The pattern the names are matched against, in the PHP form
    /// (`{^(?!...)\\?(?:...)$}D`) that the compiled code embeds.
    pub fn regexp(&self) -> &str {
        &self.regexp
    }

    /// The registry the names are resolved in.
    pub fn constants(&self) -> &Constants {
        &self.constants
    }

    /// Whether the allowed constants include a name.
    pub fn is_allowed(&self, name: &str) -> bool {
        is_allowed(&self.regexp, name)
    }

    /// `ConstantFunctionProvider::getConstant()`: what the compiled code calls
    /// for a name only known at runtime.
    pub fn get_constant(name: &str, regexp: &str, constants: &Constants) -> Result<Value> {
        if !is_allowed(regexp, name) {
            return Err(Error::Runtime(format!(
                "Constant \"{}\" is not allowed.",
                name
            )));
        }
        constants.get(name)
    }

    /// `ConstantFunctionProvider::getEnumCase()`.
    pub fn get_enum_case(name: &str, regexp: &str, constants: &Constants) -> Result<Value> {
        if !is_allowed(regexp, name) {
            return Err(Error::Runtime(format!(
                "Enum case \"{}\" is not allowed.",
                name
            )));
        }
        evaluate_enum_case(constants, &Value::String(name.to_owned()))
    }

    fn compile_constant(&self, name: &str) -> String {
        if let Some(literal) = parse_string_literal(name) {
            return if self.is_allowed(&literal) {
                format!("\\constant({})", name)
            } else {
                compile_not_allowed("Constant", &literal)
            };
        }
        format!(
            "\\{}::getConstant({}, {})",
            CLASS,
            name,
            var_export_string(&self.regexp)
        )
    }

    fn compile_enum(&self, name: &str) -> String {
        if let Some(literal) = parse_string_literal(name) {
            return if self.is_allowed(&literal) {
                format!(
                    "(\\constant({0}) instanceof \\UnitEnum ? \\constant({0}) : throw new \\{1}({2}))",
                    name,
                    TYPE_ERROR,
                    var_export_string(&format!(
                        "The string \"{}\" is not the name of a valid enum case.",
                        literal
                    ))
                )
            } else {
                compile_not_allowed("Enum case", &literal)
            };
        }
        format!(
            "\\{}::getEnumCase({}, {})",
            CLASS,
            name,
            var_export_string(&self.regexp)
        )
    }
}

impl ExpressionFunctionProvider for ConstantFunctionProvider {
    fn functions(&self) -> Vec<ExpressionFunction> {
        let (compile_c, compile_e) = (self.clone(), self.clone());
        let (eval_c, eval_e) = (self.clone(), self.clone());
        vec![
            ExpressionFunction::new(
                "constant",
                move |args| compile_c.compile_constant(args.first().map_or("", String::as_str)),
                move |_, args| {
                    if let Some(Value::String(name)) = args.first() {
                        if !eval_c.is_allowed(name) {
                            return Err(Error::Runtime(format!(
                                "Constant \"{}\" is not allowed.",
                                name
                            )));
                        }
                    }
                    resolve_constant(&eval_c.constants, args.first())
                },
            ),
            ExpressionFunction::new(
                "enum",
                move |args| compile_e.compile_enum(args.first().map_or("", String::as_str)),
                move |_, args| {
                    if let Some(Value::String(name)) = args.first() {
                        if !eval_e.is_allowed(name) {
                            return Err(Error::Runtime(format!(
                                "Enum case \"{}\" is not allowed.",
                                name
                            )));
                        }
                    }
                    evaluate_enum_case(&eval_e.constants, args.first().unwrap_or(&Value::Null))
                },
            ),
        ]
    }
}

/// The unrestricted `constant()`.
pub(crate) fn resolve_constant(constants: &Constants, name: Option<&Value>) -> Result<Value> {
    match name {
        Some(Value::String(name)) => constants.get(name),
        _ => Err(Error::Php(
            "constant() expects parameter 1 to be string".into(),
        )),
    }
}

/// The unrestricted `enum()`: the value must be an enum case (an object that
/// has a `name`), or a plain string, number or boolean (a TypeScript enum).
pub(crate) fn evaluate_enum_case(constants: &Constants, name: &Value) -> Result<Value> {
    let name = match name {
        Value::String(s) if !s.is_empty() => s,
        _ => {
            return Err(Error::Type(
                "enum() expects parameter 1 to be string".into(),
            ))
        }
    };
    let invalid = || {
        Error::Type(format!(
            "The string \"{}\" is not the name of a valid enum case.",
            name
        ))
    };
    let value = constants.get(name).map_err(|_| invalid())?;
    let valid = match &value {
        Value::Object(o) => {
            !is_class_value(&value) && (o.is_enum_case() || o.get_property("name").is_some())
        }
        Value::String(_) | Value::Int(_) | Value::Float(_) | Value::Bool(_) => true,
        Value::Null | Value::Array(_) => false,
    };
    if valid {
        Ok(value)
    } else {
        Err(invalid())
    }
}

/// Rejects an entry that names a class or an object, since allowing it hands
/// an expression every member of it. Enum cases, arrays, names that are not
/// defined yet and entries with a `*` are accepted.
fn assert_names_constant(constants: &Constants, constant: &str) -> Result<()> {
    if constant.contains('*') {
        return Ok(());
    }
    let Some(value) = constants.resolve(constant) else {
        return Ok(());
    };
    // "A::B" resolves like "A.B", the form the hints use since a name is not
    // resolved any further after its "::"
    let path = constant.replacen("::", ".", 1);
    if is_class_value(&value) {
        return Err(Error::Type(format!(
            "\"{}\" is a class name, use \"{}::*\" to allow its constants.",
            constant, path
        )));
    }
    let is_plain_object = match &value {
        Value::Object(o) => !o.is_enum_case() && o.get_property("name").is_none(),
        Value::Array(a) => !a.is_list() && a.get(&Key::Str("name".into())).is_none(),
        _ => false,
    };
    if is_plain_object {
        return Err(Error::Type(format!(
            "\"{}\" is an object, use \"{}.*\" to allow its properties.",
            constant, path
        )));
    }
    Ok(())
}

fn compile_not_allowed(kind: &str, name: &str) -> String {
    format!(
        "(throw new \\{}({}))",
        RUNTIME_EXCEPTION,
        var_export_string(&format!("{} \"{}\" is not allowed.", kind, name))
    )
}

/// The value of a string literal generated by `Compiler::string()`, or `None`
/// for any other code (`{^"((?:[^"$\\]++|\\\\)*+)"$}D`).
fn parse_string_literal(code: &str) -> Option<String> {
    let inner = code.strip_prefix('"')?.strip_suffix('"')?;
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' | '$' => return None,
            '\\' => {
                if chars.next() != Some('\\') {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(inner.replace("\\\\", "\\"))
}

/// PHP's `var_export()` of a string.
fn var_export_string(value: &str) -> String {
    let mut out = String::from("'");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\0' => out.push_str("' . \"\\0\" . '"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// PHP's `preg_quote()` without a delimiter.
fn preg_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '.' | '\\' | '+' | '*' | '?' | '[' | '^' | ']' | '$' | '(' | ')' | '{' | '}' | '='
            | '!' | '<' | '>' | '|' | ':' | '-' | '#' => {
                out.push('\\');
                out.push(c);
            }
            '\0' => out.push_str("\\000"),
            c => out.push(c),
        }
    }
    out
}

/// `(?:^|[.:])(?:__proto__|constructor|prototype)(?:$|[.:])`: the segments
/// every JavaScript object has, never allowed.
fn has_prototype_segment(name: &str) -> bool {
    name.split(['.', ':'])
        .any(|s| matches!(s, "__proto__" | "constructor" | "prototype"))
}

fn is_allowed(regexp: &str, name: &str) -> bool {
    regexp_matches(regexp, name) && !has_prototype_segment(name)
}

enum Matcher {
    Never,
    /// The standard form: the alternatives of `{^(?!self|static|parent::)\\?(?:...)$}D`.
    Standard(Regex),
    /// Any other pattern, run through the PCRE front end.
    Other(String),
}

fn matchers() -> &'static Mutex<HashMap<String, Arc<Matcher>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Matcher>>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

fn matcher_for(regexp: &str) -> Arc<Matcher> {
    if let Some(m) = matchers().lock().unwrap().get(regexp) {
        return m.clone();
    }
    let matcher = Arc::new(build_matcher(regexp));
    let mut cache = matchers().lock().unwrap();
    if cache.len() >= 1024 {
        cache.clear();
    }
    cache.insert(regexp.to_owned(), matcher.clone());
    matcher
}

fn build_matcher(regexp: &str) -> Matcher {
    if regexp == NEVER {
        return Matcher::Never;
    }
    if let Some(inner) = regexp
        .strip_prefix(PREFIX)
        .and_then(|r| r.strip_suffix(SUFFIX))
    {
        if let Some(alternatives) = translate_alternatives(inner) {
            if let Ok(re) = Regex::new(&format!("^\\\\?(?:{})$", alternatives)) {
                return Matcher::Standard(re);
            }
        }
    }
    Matcher::Other(regexp.to_owned())
}

/// Matches a name against a pattern built by [`ConstantFunctionProvider::new`]
/// (or any PCRE pattern the `regex` crate can run).
fn regexp_matches(regexp: &str, name: &str) -> bool {
    match &*matcher_for(regexp) {
        Matcher::Never => false,
        Matcher::Standard(re) => {
            // the negative lookahead (?!\\?(?i:self|static|parent)::)
            let rest = name.strip_prefix('\\').unwrap_or(name);
            let denied = ["self::", "static::", "parent::"].iter().any(|word| {
                rest.get(..word.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(word))
            });
            !denied && re.is_match(name)
        }
        Matcher::Other(pattern) => crate::pcre::preg_match(pattern, name).unwrap_or(false),
    }
}

/// Turns the PCRE alternatives that `new()` builds (`preg_quote()`d text, `|`,
/// and `[^.:]*` wildcards, possibly possessive) into a pattern for the `regex`
/// crate. `None` for anything else.
fn translate_alternatives(pattern: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest
            .strip_prefix(WILDCARD)
            .or_else(|| rest.strip_prefix("[^:]*"))
        {
            out.push_str("[^.:]*");
            rest = after.strip_prefix('+').unwrap_or(after);
            continue;
        }
        match c {
            '\\' => {
                let after = &rest[1..];
                if let Some(tail) = after.strip_prefix("000") {
                    out.push_str("\\x00");
                    rest = tail;
                } else {
                    let escaped = after.chars().next()?;
                    out.push_str(&regex::escape(&escaped.to_string()));
                    rest = &after[escaped.len_utf8()..];
                }
            }
            '|' => {
                out.push('|');
                rest = &rest[1..];
            }
            '.' | '+' | '?' | '[' | ']' | '^' | '$' | '(' | ')' | '{' | '}' | '*' => return None,
            c => {
                out.push_str(&regex::escape(&c.to_string()));
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Default constants
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum C {
    I(i64),
    F(f64),
    S(&'static str),
}

fn default_constants() -> &'static HashMap<String, Value> {
    static DEFAULTS: OnceLock<HashMap<String, Value>> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        let mut map: HashMap<String, Value> = PHP_CONSTANTS
            .iter()
            .map(|(name, c)| {
                let value = match *c {
                    C::I(i) => Value::Int(i),
                    C::F(f) => Value::Float(f),
                    C::S(s) => Value::String(s.to_owned()),
                };
                ((*name).to_owned(), value)
            })
            .collect();
        let (os, family) = if cfg!(target_os = "macos") {
            ("Darwin", "Darwin")
        } else if cfg!(windows) {
            ("WINNT", "Windows")
        } else if cfg!(target_os = "linux") {
            ("Linux", "Linux")
        } else {
            ("Unknown", "Unknown")
        };
        let (separator, path_separator) = if cfg!(windows) {
            ("\\", ";")
        } else {
            ("/", ":")
        };
        for (name, value) in [
            ("PHP_OS", os),
            ("PHP_OS_FAMILY", family),
            ("DIRECTORY_SEPARATOR", separator),
            ("PATH_SEPARATOR", path_separator),
        ] {
            map.insert(name.to_owned(), Value::String(value.to_owned()));
        }
        map
    })
}

#[allow(clippy::approx_constant)]
static PHP_CONSTANTS: &[(&str, C)] = &[
    ("E_ERROR", C::I(1)),
    ("E_WARNING", C::I(2)),
    ("E_PARSE", C::I(4)),
    ("E_NOTICE", C::I(8)),
    ("E_CORE_ERROR", C::I(16)),
    ("E_CORE_WARNING", C::I(32)),
    ("E_COMPILE_ERROR", C::I(64)),
    ("E_COMPILE_WARNING", C::I(128)),
    ("E_USER_ERROR", C::I(256)),
    ("E_USER_WARNING", C::I(512)),
    ("E_USER_NOTICE", C::I(1024)),
    ("E_STRICT", C::I(2048)),
    ("E_RECOVERABLE_ERROR", C::I(4096)),
    ("E_DEPRECATED", C::I(8192)),
    ("E_USER_DEPRECATED", C::I(16384)),
    ("E_ALL", C::I(30719)),
    ("DEBUG_BACKTRACE_PROVIDE_OBJECT", C::I(1)),
    ("DEBUG_BACKTRACE_IGNORE_ARGS", C::I(2)),
    ("PHP_VERSION", C::S("8.5.0")),
    ("PHP_MAJOR_VERSION", C::I(8)),
    ("PHP_MINOR_VERSION", C::I(5)),
    ("PHP_RELEASE_VERSION", C::I(0)),
    ("PHP_EXTRA_VERSION", C::S("")),
    ("PHP_VERSION_ID", C::I(80500)),
    ("PHP_EOL", C::S("\n")),
    ("PHP_MAXPATHLEN", C::I(1024)),
    ("PHP_INT_MAX", C::I(9223372036854775807)),
    ("PHP_INT_MIN", C::I(i64::MIN)),
    ("PHP_INT_SIZE", C::I(8)),
    ("PHP_FD_SETSIZE", C::I(1024)),
    ("PHP_FLOAT_DIG", C::I(15)),
    ("PHP_FLOAT_EPSILON", C::F(2.220446049250313e-16)),
    ("PHP_FLOAT_MAX", C::F(1.7976931348623157e308)),
    ("PHP_FLOAT_MIN", C::F(2.2250738585072014e-308)),
    ("PHP_OUTPUT_HANDLER_START", C::I(1)),
    ("PHP_OUTPUT_HANDLER_WRITE", C::I(0)),
    ("PHP_OUTPUT_HANDLER_FLUSH", C::I(4)),
    ("PHP_OUTPUT_HANDLER_CLEAN", C::I(2)),
    ("PHP_OUTPUT_HANDLER_FINAL", C::I(8)),
    ("PHP_OUTPUT_HANDLER_CONT", C::I(0)),
    ("PHP_OUTPUT_HANDLER_END", C::I(8)),
    ("PHP_OUTPUT_HANDLER_CLEANABLE", C::I(16)),
    ("PHP_OUTPUT_HANDLER_FLUSHABLE", C::I(32)),
    ("PHP_OUTPUT_HANDLER_REMOVABLE", C::I(64)),
    ("PHP_OUTPUT_HANDLER_STDFLAGS", C::I(112)),
    ("PHP_OUTPUT_HANDLER_STARTED", C::I(4096)),
    ("PHP_OUTPUT_HANDLER_DISABLED", C::I(8192)),
    ("PHP_OUTPUT_HANDLER_PROCESSED", C::I(16384)),
    ("UPLOAD_ERR_OK", C::I(0)),
    ("UPLOAD_ERR_INI_SIZE", C::I(1)),
    ("UPLOAD_ERR_FORM_SIZE", C::I(2)),
    ("UPLOAD_ERR_PARTIAL", C::I(3)),
    ("UPLOAD_ERR_NO_FILE", C::I(4)),
    ("UPLOAD_ERR_NO_TMP_DIR", C::I(6)),
    ("UPLOAD_ERR_CANT_WRITE", C::I(7)),
    ("UPLOAD_ERR_EXTENSION", C::I(8)),
    ("EXTR_OVERWRITE", C::I(0)),
    ("EXTR_SKIP", C::I(1)),
    ("EXTR_PREFIX_SAME", C::I(2)),
    ("EXTR_PREFIX_ALL", C::I(3)),
    ("EXTR_PREFIX_INVALID", C::I(4)),
    ("EXTR_PREFIX_IF_EXISTS", C::I(5)),
    ("EXTR_IF_EXISTS", C::I(6)),
    ("EXTR_REFS", C::I(256)),
    ("SORT_ASC", C::I(4)),
    ("SORT_DESC", C::I(3)),
    ("SORT_REGULAR", C::I(0)),
    ("SORT_NUMERIC", C::I(1)),
    ("SORT_STRING", C::I(2)),
    ("SORT_LOCALE_STRING", C::I(5)),
    ("SORT_NATURAL", C::I(6)),
    ("SORT_FLAG_CASE", C::I(8)),
    ("CASE_LOWER", C::I(0)),
    ("CASE_UPPER", C::I(1)),
    ("COUNT_NORMAL", C::I(0)),
    ("COUNT_RECURSIVE", C::I(1)),
    ("ARRAY_FILTER_USE_BOTH", C::I(1)),
    ("ARRAY_FILTER_USE_KEY", C::I(2)),
    ("ASSERT_ACTIVE", C::I(1)),
    ("ASSERT_CALLBACK", C::I(2)),
    ("ASSERT_BAIL", C::I(3)),
    ("ASSERT_WARNING", C::I(4)),
    ("ASSERT_EXCEPTION", C::I(5)),
    ("CONNECTION_ABORTED", C::I(1)),
    ("CONNECTION_NORMAL", C::I(0)),
    ("CONNECTION_TIMEOUT", C::I(2)),
    ("INI_USER", C::I(1)),
    ("INI_PERDIR", C::I(2)),
    ("INI_SYSTEM", C::I(4)),
    ("INI_ALL", C::I(7)),
    ("INI_SCANNER_NORMAL", C::I(0)),
    ("INI_SCANNER_RAW", C::I(1)),
    ("INI_SCANNER_TYPED", C::I(2)),
    ("PHP_URL_SCHEME", C::I(0)),
    ("PHP_URL_HOST", C::I(1)),
    ("PHP_URL_PORT", C::I(2)),
    ("PHP_URL_USER", C::I(3)),
    ("PHP_URL_PASS", C::I(4)),
    ("PHP_URL_PATH", C::I(5)),
    ("PHP_URL_QUERY", C::I(6)),
    ("PHP_URL_FRAGMENT", C::I(7)),
    ("PHP_QUERY_RFC1738", C::I(1)),
    ("PHP_QUERY_RFC3986", C::I(2)),
    ("M_E", C::F(2.718281828459045)),
    ("M_LOG2E", C::F(1.4426950408889634)),
    ("M_LOG10E", C::F(0.4342944819032518)),
    ("M_LN2", C::F(0.6931471805599453)),
    ("M_LN10", C::F(2.302585092994046)),
    ("M_PI", C::F(3.141592653589793)),
    ("M_PI_2", C::F(1.5707963267948966)),
    ("M_PI_4", C::F(0.7853981633974483)),
    ("M_1_PI", C::F(0.3183098861837907)),
    ("M_2_PI", C::F(0.6366197723675814)),
    ("M_SQRTPI", C::F(1.772453850905516)),
    ("M_2_SQRTPI", C::F(1.1283791670955126)),
    ("M_LNPI", C::F(1.1447298858494002)),
    ("M_EULER", C::F(0.5772156649015329)),
    ("M_SQRT2", C::F(1.4142135623730951)),
    ("M_SQRT1_2", C::F(0.7071067811865476)),
    ("M_SQRT3", C::F(1.7320508075688772)),
    ("INF", C::F(f64::INFINITY)),
    ("NAN", C::F(f64::NAN)),
    ("PHP_ROUND_HALF_UP", C::I(1)),
    ("PHP_ROUND_HALF_DOWN", C::I(2)),
    ("PHP_ROUND_HALF_EVEN", C::I(3)),
    ("PHP_ROUND_HALF_ODD", C::I(4)),
    ("CRYPT_SALT_LENGTH", C::I(123)),
    ("CRYPT_STD_DES", C::I(1)),
    ("CRYPT_EXT_DES", C::I(1)),
    ("CRYPT_MD5", C::I(1)),
    ("CRYPT_BLOWFISH", C::I(1)),
    ("CRYPT_SHA256", C::I(1)),
    ("CRYPT_SHA512", C::I(1)),
    ("DNS_A", C::I(1)),
    ("DNS_NS", C::I(2)),
    ("DNS_CNAME", C::I(16)),
    ("DNS_SOA", C::I(32)),
    ("DNS_PTR", C::I(2048)),
    ("DNS_HINFO", C::I(4096)),
    ("DNS_CAA", C::I(8192)),
    ("DNS_MX", C::I(16384)),
    ("DNS_TXT", C::I(32768)),
    ("DNS_SRV", C::I(33554432)),
    ("DNS_NAPTR", C::I(67108864)),
    ("DNS_AAAA", C::I(134217728)),
    ("DNS_A6", C::I(16777216)),
    ("DNS_ANY", C::I(268435456)),
    ("DNS_ALL", C::I(251721779)),
    ("HTML_SPECIALCHARS", C::I(0)),
    ("HTML_ENTITIES", C::I(1)),
    ("ENT_COMPAT", C::I(2)),
    ("ENT_QUOTES", C::I(3)),
    ("ENT_NOQUOTES", C::I(0)),
    ("ENT_IGNORE", C::I(4)),
    ("ENT_SUBSTITUTE", C::I(8)),
    ("ENT_DISALLOWED", C::I(128)),
    ("ENT_HTML401", C::I(0)),
    ("ENT_XML1", C::I(16)),
    ("ENT_XHTML", C::I(32)),
    ("ENT_HTML5", C::I(48)),
    ("IMAGETYPE_GIF", C::I(1)),
    ("IMAGETYPE_JPEG", C::I(2)),
    ("IMAGETYPE_PNG", C::I(3)),
    ("IMAGETYPE_SWF", C::I(4)),
    ("IMAGETYPE_PSD", C::I(5)),
    ("IMAGETYPE_BMP", C::I(6)),
    ("IMAGETYPE_TIFF_II", C::I(7)),
    ("IMAGETYPE_TIFF_MM", C::I(8)),
    ("IMAGETYPE_JPC", C::I(9)),
    ("IMAGETYPE_JP2", C::I(10)),
    ("IMAGETYPE_JPX", C::I(11)),
    ("IMAGETYPE_JB2", C::I(12)),
    ("IMAGETYPE_SWC", C::I(13)),
    ("IMAGETYPE_IFF", C::I(14)),
    ("IMAGETYPE_WBMP", C::I(15)),
    ("IMAGETYPE_JPEG2000", C::I(9)),
    ("IMAGETYPE_XBM", C::I(16)),
    ("IMAGETYPE_ICO", C::I(17)),
    ("IMAGETYPE_WEBP", C::I(18)),
    ("IMAGETYPE_AVIF", C::I(19)),
    ("IMAGETYPE_HEIF", C::I(20)),
    ("IMAGETYPE_UNKNOWN", C::I(0)),
    ("IMAGETYPE_COUNT", C::I(22)),
    ("INFO_GENERAL", C::I(1)),
    ("INFO_CREDITS", C::I(2)),
    ("INFO_CONFIGURATION", C::I(4)),
    ("INFO_MODULES", C::I(8)),
    ("INFO_ENVIRONMENT", C::I(16)),
    ("INFO_VARIABLES", C::I(32)),
    ("INFO_LICENSE", C::I(64)),
    ("INFO_ALL", C::I(4294967295)),
    ("CREDITS_GROUP", C::I(1)),
    ("CREDITS_GENERAL", C::I(2)),
    ("CREDITS_SAPI", C::I(4)),
    ("CREDITS_MODULES", C::I(8)),
    ("CREDITS_DOCS", C::I(16)),
    ("CREDITS_FULLPAGE", C::I(32)),
    ("CREDITS_QA", C::I(64)),
    ("CREDITS_ALL", C::I(4294967295)),
    ("LOG_EMERG", C::I(0)),
    ("LOG_ALERT", C::I(1)),
    ("LOG_CRIT", C::I(2)),
    ("LOG_ERR", C::I(3)),
    ("LOG_WARNING", C::I(4)),
    ("LOG_NOTICE", C::I(5)),
    ("LOG_INFO", C::I(6)),
    ("LOG_DEBUG", C::I(7)),
    ("LOG_KERN", C::I(0)),
    ("LOG_USER", C::I(8)),
    ("LOG_MAIL", C::I(16)),
    ("LOG_DAEMON", C::I(24)),
    ("LOG_AUTH", C::I(32)),
    ("LOG_SYSLOG", C::I(40)),
    ("LOG_LPR", C::I(48)),
    ("LOG_NEWS", C::I(56)),
    ("LOG_UUCP", C::I(64)),
    ("LOG_CRON", C::I(72)),
    ("LOG_AUTHPRIV", C::I(80)),
    ("LOG_LOCAL0", C::I(128)),
    ("LOG_LOCAL1", C::I(136)),
    ("LOG_LOCAL2", C::I(144)),
    ("LOG_LOCAL3", C::I(152)),
    ("LOG_LOCAL4", C::I(160)),
    ("LOG_LOCAL5", C::I(168)),
    ("LOG_LOCAL6", C::I(176)),
    ("LOG_LOCAL7", C::I(184)),
    ("LOG_PID", C::I(1)),
    ("LOG_CONS", C::I(2)),
    ("LOG_ODELAY", C::I(4)),
    ("LOG_NDELAY", C::I(8)),
    ("LOG_NOWAIT", C::I(16)),
    ("LOG_PERROR", C::I(32)),
    ("STR_PAD_LEFT", C::I(0)),
    ("STR_PAD_RIGHT", C::I(1)),
    ("STR_PAD_BOTH", C::I(2)),
    ("PATHINFO_DIRNAME", C::I(1)),
    ("PATHINFO_BASENAME", C::I(2)),
    ("PATHINFO_EXTENSION", C::I(4)),
    ("PATHINFO_FILENAME", C::I(8)),
    ("PATHINFO_ALL", C::I(15)),
    ("CHAR_MAX", C::I(127)),
    ("LC_CTYPE", C::I(2)),
    ("LC_NUMERIC", C::I(4)),
    ("LC_TIME", C::I(5)),
    ("LC_COLLATE", C::I(1)),
    ("LC_MONETARY", C::I(3)),
    ("LC_ALL", C::I(0)),
    ("LC_MESSAGES", C::I(6)),
    ("SEEK_SET", C::I(0)),
    ("SEEK_CUR", C::I(1)),
    ("SEEK_END", C::I(2)),
    ("LOCK_SH", C::I(1)),
    ("LOCK_EX", C::I(2)),
    ("LOCK_UN", C::I(3)),
    ("LOCK_NB", C::I(4)),
    ("FILE_USE_INCLUDE_PATH", C::I(1)),
    ("FILE_IGNORE_NEW_LINES", C::I(2)),
    ("FILE_SKIP_EMPTY_LINES", C::I(4)),
    ("FILE_APPEND", C::I(8)),
    ("FILE_NO_DEFAULT_CONTEXT", C::I(16)),
    ("FILE_TEXT", C::I(0)),
    ("FILE_BINARY", C::I(0)),
    ("PASSWORD_DEFAULT", C::S("2y")),
    ("PASSWORD_BCRYPT", C::S("2y")),
    ("PASSWORD_BCRYPT_DEFAULT_COST", C::I(12)),
    ("PASSWORD_ARGON2I", C::S("argon2i")),
    ("PASSWORD_ARGON2ID", C::S("argon2id")),
    ("PASSWORD_ARGON2_PROVIDER", C::S("standard")),
    ("PASSWORD_ARGON2_DEFAULT_MEMORY_COST", C::I(65536)),
    ("PASSWORD_ARGON2_DEFAULT_TIME_COST", C::I(4)),
    ("PASSWORD_ARGON2_DEFAULT_THREADS", C::I(1)),
    ("GLOB_BRACE", C::I(128)),
    ("GLOB_ERR", C::I(4)),
    ("GLOB_MARK", C::I(8)),
    ("GLOB_NOCHECK", C::I(16)),
    ("GLOB_NOESCAPE", C::I(4096)),
    ("GLOB_NOSORT", C::I(32)),
    ("GLOB_ONLYDIR", C::I(1073741824)),
    ("GLOB_AVAILABLE_FLAGS", C::I(1073746108)),
    ("SCANDIR_SORT_ASCENDING", C::I(0)),
    ("SCANDIR_SORT_DESCENDING", C::I(1)),
    ("SCANDIR_SORT_NONE", C::I(2)),
    ("IMAGETYPE_SVG", C::I(21)),
    ("JSON_HEX_TAG", C::I(1)),
    ("JSON_HEX_AMP", C::I(2)),
    ("JSON_HEX_APOS", C::I(4)),
    ("JSON_HEX_QUOT", C::I(8)),
    ("JSON_FORCE_OBJECT", C::I(16)),
    ("JSON_NUMERIC_CHECK", C::I(32)),
    ("JSON_UNESCAPED_SLASHES", C::I(64)),
    ("JSON_PRETTY_PRINT", C::I(128)),
    ("JSON_UNESCAPED_UNICODE", C::I(256)),
    ("JSON_PARTIAL_OUTPUT_ON_ERROR", C::I(512)),
    ("JSON_PRESERVE_ZERO_FRACTION", C::I(1024)),
    ("JSON_UNESCAPED_LINE_TERMINATORS", C::I(2048)),
    ("JSON_OBJECT_AS_ARRAY", C::I(1)),
    ("JSON_BIGINT_AS_STRING", C::I(2)),
    ("JSON_INVALID_UTF8_IGNORE", C::I(1048576)),
    ("JSON_INVALID_UTF8_SUBSTITUTE", C::I(2097152)),
    ("JSON_THROW_ON_ERROR", C::I(4194304)),
    ("JSON_ERROR_NONE", C::I(0)),
    ("JSON_ERROR_DEPTH", C::I(1)),
    ("JSON_ERROR_STATE_MISMATCH", C::I(2)),
    ("JSON_ERROR_CTRL_CHAR", C::I(3)),
    ("JSON_ERROR_SYNTAX", C::I(4)),
    ("JSON_ERROR_UTF8", C::I(5)),
    ("JSON_ERROR_RECURSION", C::I(6)),
    ("JSON_ERROR_INF_OR_NAN", C::I(7)),
    ("JSON_ERROR_UNSUPPORTED_TYPE", C::I(8)),
    ("JSON_ERROR_INVALID_PROPERTY_NAME", C::I(9)),
    ("JSON_ERROR_UTF16", C::I(10)),
    ("JSON_ERROR_NON_BACKED_ENUM", C::I(11)),
    ("PREG_PATTERN_ORDER", C::I(1)),
    ("PREG_SET_ORDER", C::I(2)),
    ("PREG_OFFSET_CAPTURE", C::I(256)),
    ("PREG_UNMATCHED_AS_NULL", C::I(512)),
    ("PREG_SPLIT_NO_EMPTY", C::I(1)),
    ("PREG_SPLIT_DELIM_CAPTURE", C::I(2)),
    ("PREG_SPLIT_OFFSET_CAPTURE", C::I(4)),
    ("PREG_GREP_INVERT", C::I(1)),
    ("PREG_NO_ERROR", C::I(0)),
    ("PREG_INTERNAL_ERROR", C::I(1)),
    ("PREG_BACKTRACK_LIMIT_ERROR", C::I(2)),
    ("PREG_RECURSION_LIMIT_ERROR", C::I(3)),
    ("PREG_BAD_UTF8_ERROR", C::I(4)),
    ("PREG_BAD_UTF8_OFFSET_ERROR", C::I(5)),
    ("PREG_JIT_STACKLIMIT_ERROR", C::I(6)),
];
