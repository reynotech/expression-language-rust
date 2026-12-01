//! Access policy: *what* an expression may touch.
//!
//! This is deliberately separate from the resource
//! [limits](crate::limits). Limits answer "how much may an expression
//! consume?" and an expression that stays within them can still call a
//! function you did not mean to expose or read `user.password`. The
//! [`AccessPolicy`] answers the other question: which functions, constants,
//! properties and methods are reachable at all. A hardened embedding wants
//! both.
//!
//! A policy has four independent rule sets, one per [`AccessKind`]. Each is
//! made of an allow list and a deny list of glob patterns, and a default
//! (allow or deny) for names that match neither list:
//!
//! * a name that matches a deny pattern is **always denied**;
//! * otherwise it is allowed when it matches an allow pattern;
//! * otherwise the default of the rule set decides.
//!
//! [`AccessPolicy::allow_all`] (the default) starts with everything allowed
//! and is refined with `deny_*` calls; [`AccessPolicy::deny_all`] starts with
//! everything denied and is opened with `allow_*` calls.
//!
//! # Patterns
//!
//! A pattern is a literal, where `*` matches any run of characters
//! (including dots and the empty run). There is nothing else: no `?`, no
//! character classes, no escapes.
//!
//! * Functions and constants are matched against their name
//!   (`str_*`, `PHP_INT_*`, `Foo::BAR`).
//! * Properties and methods are matched against the member **name**
//!   (`password`) *and*, when the path is statically known, against the
//!   **dotted path** (`user.profile.password`). A rule applies when either
//!   matches, so `deny_property("*.password")` refuses `user.password`,
//!   `a.b.password` and `users[0].password`, and `deny_property("password")`
//!   refuses any property of that name wherever it is. A path is known when
//!   it starts at a variable and goes through property reads, method calls
//!   and constant keys (`users[0]` has the segment `0`); when it goes
//!   through anything else (a function call, a computed key...) the unknown
//!   part matches only a leading `*`.
//!
//! # What is checked, and when
//!
//! * a call `f(x)`: while parsing (so [`lint`](crate::ExpressionLanguage::lint)
//!   reports it) and again when evaluating, so trees built by hand or
//!   deserialized are checked too;
//! * `constant('NAME')` and `enum('NAME')`: the constant rules apply to the
//!   name they receive (this is how the names allowed by a
//!   [`ConstantFunctionProvider`](crate::ConstantFunctionProvider) can be
//!   narrowed further), in addition to the rules of the function itself;
//! * `a.b` and `a.b()` when evaluated; the key of `a['b']` on an
//!   [`Object`](crate::Object) is a property read too.
//!
//! A violation is [`Error::AccessDenied`](crate::Error::AccessDenied).
//! The property rules also apply to `a.b` on arrays in the JavaScript
//! dialect, where it is a property read. Indexing a plain array
//! (`data['password']`) is data access, not object access, and is not
//! checked: arrays hold what you chose to hand over. Put secrets behind an
//! [`Object`](crate::Object), or leave them out of the values.
//!
//! ```
//! use expression_language::policy::AccessPolicy;
//! use expression_language::{DynObject, Error, ExpressionLanguage, Value, Values};
//!
//! let policy = AccessPolicy::allow_all().deny_property("*.password");
//! let el = ExpressionLanguage::builder().policy(policy).build().unwrap();
//!
//! let mut values = Values::new();
//! values.insert(
//!     "user".into(),
//!     DynObject::new("User").property("name", "ann").property("password", "x").into_value(),
//! );
//! assert_eq!(el.evaluate("user.name", &values).unwrap(), Value::from("ann"));
//! assert!(matches!(
//!     el.evaluate("user.password", &values),
//!     Err(Error::AccessDenied { .. })
//! ));
//! ```
//!
//! Host-provided functions and objects run unsandboxed: the policy decides
//! whether they can be reached, not what they do once called.

use std::fmt;

/// What an access rule talks about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AccessKind {
    /// A function call, `f(x)`.
    Function,
    /// A constant or enum case, `constant('X')`, `enum('X')`.
    Constant,
    /// A property read, `a.b`.
    Property,
    /// A method call, `a.b()`.
    Method,
}

impl AccessKind {
    /// `"function"`, `"constant"`, `"property"` or `"method"`.
    pub fn as_str(self) -> &'static str {
        match self {
            AccessKind::Function => "function",
            AccessKind::Constant => "constant",
            AccessKind::Property => "property",
            AccessKind::Method => "method",
        }
    }
}

impl fmt::Display for AccessKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The rules of one [`AccessKind`].
#[derive(Clone, Debug)]
struct Rules {
    default_allow: bool,
    allow: Vec<String>,
    deny: Vec<String>,
}

impl Rules {
    const ALLOW_ALL: Rules = Rules {
        default_allow: true,
        allow: Vec::new(),
        deny: Vec::new(),
    };
    const DENY_ALL: Rules = Rules {
        default_allow: false,
        allow: Vec::new(),
        deny: Vec::new(),
    };

    fn unrestricted(&self) -> bool {
        self.default_allow && self.deny.is_empty()
    }

    /// Whether any of the `candidates` is allowed (and none is denied).
    fn permits(&self, candidates: &[&str]) -> bool {
        if candidates
            .iter()
            .any(|c| self.deny.iter().any(|p| glob_match(p, c)))
        {
            return false;
        }
        self.default_allow
            || candidates
                .iter()
                .any(|c| self.allow.iter().any(|p| glob_match(p, c)))
    }
}

/// Which functions, constants, properties and methods an expression may
/// reach. See the [module documentation](self) for the rules.
///
/// ```
/// use expression_language::policy::{AccessKind, AccessPolicy};
///
/// let policy = AccessPolicy::deny_all()
///     .allow_functions(["min", "max", "str_*"])
///     .allow_property("name");
/// assert!(policy.is_function_allowed("str_contains"));
/// assert!(!policy.is_function_allowed("exec"));
/// assert!(policy.is_property_allowed("user.name", Some("name")));
/// assert!(!policy.is_property_allowed("user.id", Some("id")));
/// ```
#[derive(Clone, Debug)]
pub struct AccessPolicy {
    functions: Rules,
    constants: Rules,
    properties: Rules,
    methods: Rules,
}

impl AccessPolicy {
    /// The policy that allows everything: `const`, so it needs no allocation.
    pub(crate) const ALLOW_ALL: AccessPolicy = AccessPolicy {
        functions: Rules::ALLOW_ALL,
        constants: Rules::ALLOW_ALL,
        properties: Rules::ALLOW_ALL,
        methods: Rules::ALLOW_ALL,
    };

    /// Allows everything, until `deny_*` calls say otherwise. This is the
    /// default, and what every expression language used before policies
    /// existed.
    pub fn allow_all() -> Self {
        AccessPolicy::ALLOW_ALL
    }

    /// Denies everything, until `allow_*` calls say otherwise.
    pub fn deny_all() -> Self {
        AccessPolicy {
            functions: Rules::DENY_ALL,
            constants: Rules::DENY_ALL,
            properties: Rules::DENY_ALL,
            methods: Rules::DENY_ALL,
        }
    }

    /// Whether the policy allows everything (the evaluator then skips every
    /// check).
    pub fn is_unrestricted(&self) -> bool {
        self.functions.unrestricted()
            && self.constants.unrestricted()
            && self.properties.unrestricted()
            && self.methods.unrestricted()
    }

    pub(crate) fn restricts_functions(&self) -> bool {
        !self.functions.unrestricted()
    }

    pub(crate) fn restricts_constants(&self) -> bool {
        !self.constants.unrestricted()
    }

    pub(crate) fn restricts_properties(&self) -> bool {
        !self.properties.unrestricted()
    }

    pub(crate) fn restricts_methods(&self) -> bool {
        !self.methods.unrestricted()
    }
}

impl Default for AccessPolicy {
    fn default() -> Self {
        AccessPolicy::allow_all()
    }
}

macro_rules! builders {
    ($field:ident, $kind:literal, $allow:ident, $allows:ident, $deny:ident, $denies:ident) => {
        #[doc = concat!("Allows the ", $kind, "s matching `pattern`.")]
        #[must_use]
        pub fn $allow(mut self, pattern: impl Into<String>) -> Self {
            self.$field.allow.push(pattern.into());
            self
        }

        #[doc = concat!("Allows the ", $kind, "s matching any of the `patterns`.")]
        #[must_use]
        pub fn $allows<I, S>(mut self, patterns: I) -> Self
        where
            I: IntoIterator<Item = S>,
            S: Into<String>,
        {
            self.$field.allow.extend(patterns.into_iter().map(Into::into));
            self
        }

        #[doc = concat!("Denies the ", $kind, "s matching `pattern` (a deny always wins over an allow).")]
        #[must_use]
        pub fn $deny(mut self, pattern: impl Into<String>) -> Self {
            self.$field.deny.push(pattern.into());
            self
        }

        #[doc = concat!("Denies the ", $kind, "s matching any of the `patterns`.")]
        #[must_use]
        pub fn $denies<I, S>(mut self, patterns: I) -> Self
        where
            I: IntoIterator<Item = S>,
            S: Into<String>,
        {
            self.$field.deny.extend(patterns.into_iter().map(Into::into));
            self
        }
    };
}

impl AccessPolicy {
    builders!(
        functions,
        "function",
        allow_function,
        allow_functions,
        deny_function,
        deny_functions
    );
    builders!(
        constants,
        "constant",
        allow_constant,
        allow_constants,
        deny_constant,
        deny_constants
    );
    builders!(
        properties,
        "property",
        allow_property,
        allow_properties,
        deny_property,
        deny_properties
    );
    builders!(
        methods,
        "method",
        allow_method,
        allow_methods,
        deny_method,
        deny_methods
    );

    /// Sets what happens to the functions that match no pattern.
    #[must_use]
    pub fn default_functions(mut self, allow: bool) -> Self {
        self.functions.default_allow = allow;
        self
    }

    /// Sets what happens to the constants that match no pattern.
    #[must_use]
    pub fn default_constants(mut self, allow: bool) -> Self {
        self.constants.default_allow = allow;
        self
    }

    /// Sets what happens to the properties that match no pattern.
    #[must_use]
    pub fn default_properties(mut self, allow: bool) -> Self {
        self.properties.default_allow = allow;
        self
    }

    /// Sets what happens to the methods that match no pattern.
    #[must_use]
    pub fn default_methods(mut self, allow: bool) -> Self {
        self.methods.default_allow = allow;
        self
    }

    /// Whether a function may be called.
    pub fn is_function_allowed(&self, name: &str) -> bool {
        self.functions.permits(&[name])
    }

    /// Whether a constant (or enum case) may be read.
    pub fn is_constant_allowed(&self, name: &str) -> bool {
        self.constants.permits(&[name])
    }

    /// Whether a property may be read. `path` is the dotted path (or the
    /// member name when nothing more is known), `name` the member name.
    pub fn is_property_allowed(&self, path: &str, name: Option<&str>) -> bool {
        permits_member(&self.properties, path, name)
    }

    /// Whether a method may be called, see
    /// [`is_property_allowed`](Self::is_property_allowed).
    pub fn is_method_allowed(&self, path: &str, name: Option<&str>) -> bool {
        permits_member(&self.methods, path, name)
    }

    /// The part of the policy that changes what *parsing* produces (the
    /// function rules), to namespace the parsed expression cache.
    pub(crate) fn parse_fingerprint(&self) -> String {
        format!("{:?}", self.functions)
    }
}

fn permits_member(rules: &Rules, path: &str, name: Option<&str>) -> bool {
    match name {
        Some(name) if name != path => rules.permits(&[name, path]),
        _ => rules.permits(&[path]),
    }
}

// crate-internal checks, used by the evaluator and the parser

impl AccessPolicy {
    pub(crate) fn check_function(&self, name: &str) -> crate::Result<()> {
        if self.is_function_allowed(name) {
            Ok(())
        } else {
            Err(denied(AccessKind::Function, name))
        }
    }

    pub(crate) fn check_constant(&self, name: &str) -> crate::Result<()> {
        if self.is_constant_allowed(name) {
            Ok(())
        } else {
            Err(denied(AccessKind::Constant, name))
        }
    }

    pub(crate) fn check_property(&self, path: &str, name: &str) -> crate::Result<()> {
        if self.is_property_allowed(path, Some(name)) {
            Ok(())
        } else {
            Err(denied(AccessKind::Property, path))
        }
    }

    pub(crate) fn check_method(&self, path: &str, name: &str) -> crate::Result<()> {
        if self.is_method_allowed(path, Some(name)) {
            Ok(())
        } else {
            Err(denied(AccessKind::Method, path))
        }
    }
}

fn denied(kind: AccessKind, name: &str) -> crate::Error {
    crate::Error::AccessDenied {
        kind,
        name: name.to_owned(),
    }
}

/// The text standing for the unknown part of a dotted path.
pub(crate) const UNKNOWN_SEGMENT: &str = "\u{1}";

/// `*` matches any run of characters, everything else matches itself.
fn glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::glob_match;

    #[test]
    fn globs() {
        assert!(glob_match("*", ""));
        assert!(glob_match("*.password", "a.b.password"));
        assert!(!glob_match("*.password", "password"));
        assert!(glob_match("str_*", "str_contains"));
        assert!(!glob_match("str_*", "xstr_contains"));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
        assert!(glob_match("exact", "exact"));
        assert!(!glob_match("exact", "exacts"));
    }
}
