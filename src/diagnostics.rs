//! Structured findings of [`ExpressionLanguage::validate`](crate::ExpressionLanguage::validate).
//!
//! A [`Diagnostic`] says how serious a finding is ([`Severity`]), which rule
//! found it (a stable [`code`](Diagnostic::code)), what is wrong, where in the
//! source, and, when it helps, which type was expected, which one was found
//! and what to write instead.
//!
//! ```
//! use expression_language::schema::Schema;
//! use expression_language::{ExpressionLanguage, Severity};
//!
//! let schema = Schema::new().number("order.total").closed();
//! let source = "ordr.total > 10";
//! let found = ExpressionLanguage::new().validate(source, &schema)?;
//!
//! let d = &found[0];
//! assert_eq!(d.severity, Severity::Error);
//! assert_eq!(d.code, "EL001");
//! assert_eq!(d.span.unwrap().slice(source), "ordr");
//! assert_eq!(d.suggestion.as_deref(), Some("order"));
//! assert_eq!(
//!     d.to_string(),
//!     "error[EL001]: unknown variable \"ordr\" (at 0..4). Did you mean \"order\"?"
//! );
//! # Ok::<(), expression_language::Error>(())
//! ```
//!
//! # Codes
//!
//! Codes are stable: a code never changes meaning, and new rules get new
//! codes. [`CODES`] lists them all with their summary, [`explain`] looks one
//! up, and the constants of the [`code`] module name them.
//!
//! | code | rule | severity |
//! |------|------|----------|
//! | `EL001` | unknown variable (closed schema) | error, warning when guarded by `??` |
//! | `EL002` | unknown property of an object that denies extra properties | error |
//! | `EL003` | unknown function | error |
//! | `EL004` | wrong number of arguments | error |
//! | `EL005` | argument type mismatch | error when no possible type fits, warning otherwise |
//! | `EL006` | operator applied to unsuitable types, or to types coerced implicitly | error, warning or hint |
//! | `EL007` | deprecated function | warning |
//! | `EL008` | comparison that is always true or false by type | warning |
//! | `EL009` | access on a value that may be (or is) `null` | warning, error when always `null` |
//! | `EL010` | property, index or method access on a type that does not support it | error, warning when only some types fail |
//!
//! # What is an error
//!
//! Dialects differ: validation uses the dialect of the
//! [`ExpressionLanguage`](crate::ExpressionLanguage). A combination that
//! *always* fails at run time in that dialect is an `Error` (PHP: `[1] + 1`,
//! `'abc' * 2`, `x / 0`; both: `n.length` on a number, `null.name`). A
//! combination that works through an implicit coercion is a `Warning` or a
//! `Hint`, never an error: `'5' + 3` is `8` in PHP and `"53"` in JavaScript.
//! Whenever the validator cannot tell, it says nothing.
//!
//! # JSON
//!
//! With the `serde` feature a diagnostic is
//!
//! ```text
//! {
//!   "severity": "error",
//!   "code": "EL002",
//!   "message": "unknown property \"totl\" of \"order\"",
//!   "span": { "start": 6, "end": 10, "utf16_start": 6, "utf16_end": 10 },
//!   "expected": { "type": "string" },
//!   "actual": { "type": "number" },
//!   "suggestion": "total"
//! }
//! ```
//!
//! `severity` is `"error"`, `"warning"` or `"hint"`; `span`, `expected`,
//! `actual` and `suggestion` are omitted when absent (`span` is absent only
//! when validating a tree that was not parsed from its source text);
//! `expected` and `actual` are [`Type`]s, see the [`schema`](crate::schema)
//! module for their JSON form. Deserializing a code this version does not know
//! is an error.
//!
//! ```
//! # #[cfg(feature = "serde")]
//! # {
//! use expression_language::schema::Schema;
//! use expression_language::{Diagnostic, ExpressionLanguage};
//!
//! let schema = Schema::new().object("order", expression_language::schema::Object::new().number("total")).closed();
//! let found = ExpressionLanguage::new().validate("order.totl", &schema).unwrap();
//! let json = serde_json::to_value(&found[0]).unwrap();
//! assert_eq!(json["code"], "EL002");
//! assert_eq!(json["severity"], "error");
//! assert_eq!(json["suggestion"], "total");
//! let back: Diagnostic = serde_json::from_value(json).unwrap();
//! assert_eq!(back, found[0]);
//! # }
//! ```

use crate::schema::Type;
use crate::span::Span;
use std::fmt;

/// How serious a [`Diagnostic`] is. Ordered: `Hint < Warning < Error`.
///
/// ```
/// use expression_language::Severity;
///
/// assert!(Severity::Error > Severity::Warning);
/// assert!(Severity::Warning > Severity::Hint);
/// assert_eq!(Severity::Warning.to_string(), "warning");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum Severity {
    /// Something worth knowing, such as an implicit coercion that is harmless.
    Hint,
    /// Probably a mistake, or a failure for some data.
    Warning,
    /// A failure for any data, in the dialect of the instance.
    Error,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Severity::Hint => "hint",
            Severity::Warning => "warning",
            Severity::Error => "error",
        })
    }
}

/// The codes of the diagnostics, as constants.
///
/// ```
/// use expression_language::diagnostics::code;
///
/// assert_eq!(code::UNKNOWN_VARIABLE, "EL001");
/// ```
pub mod code {
    /// `EL001`: a variable the closed schema does not declare.
    pub const UNKNOWN_VARIABLE: &str = "EL001";
    /// `EL002`: a property an object that denies extra properties does not declare.
    pub const UNKNOWN_PROPERTY: &str = "EL002";
    /// `EL003`: a function that is neither registered nor declared in the schema.
    pub const UNKNOWN_FUNCTION: &str = "EL003";
    /// `EL004`: a call with too few or too many arguments.
    pub const ARGUMENT_COUNT: &str = "EL004";
    /// `EL005`: an argument whose type does not fit the parameter.
    pub const ARGUMENT_TYPE: &str = "EL005";
    /// `EL006`: an operator applied to unsuitable or implicitly coerced types.
    pub const OPERATOR_TYPE: &str = "EL006";
    /// `EL007`: a call to a deprecated function.
    pub const DEPRECATED_FUNCTION: &str = "EL007";
    /// `EL008`: a comparison that is always true or always false by type.
    pub const ALWAYS_BY_TYPE: &str = "EL008";
    /// `EL009`: an access on a value that may be `null`.
    pub const POSSIBLY_NULL: &str = "EL009";
    /// `EL010`: an access the type of the value does not support.
    pub const INVALID_ACCESS: &str = "EL010";
}

/// Every diagnostic code with a one-line summary, in order.
///
/// ```
/// use expression_language::diagnostics::CODES;
///
/// assert_eq!(CODES.len(), 10);
/// assert_eq!(CODES[0].0, "EL001");
/// ```
pub const CODES: &[(&str, &str)] = &[
    (code::UNKNOWN_VARIABLE, "unknown variable"),
    (code::UNKNOWN_PROPERTY, "unknown property"),
    (code::UNKNOWN_FUNCTION, "unknown function"),
    (code::ARGUMENT_COUNT, "wrong number of arguments"),
    (code::ARGUMENT_TYPE, "argument type mismatch"),
    (code::OPERATOR_TYPE, "operator type mismatch"),
    (code::DEPRECATED_FUNCTION, "deprecated function"),
    (
        code::ALWAYS_BY_TYPE,
        "comparison always true or false by type",
    ),
    (code::POSSIBLY_NULL, "access on a possibly null value"),
    (
        code::INVALID_ACCESS,
        "invalid property, index or method access",
    ),
];

/// The summary of a code, `None` for a code that does not exist.
///
/// ```
/// use expression_language::diagnostics::explain;
///
/// assert_eq!(explain("EL003"), Some("unknown function"));
/// assert_eq!(explain("EL999"), None);
/// ```
pub fn explain(code: &str) -> Option<&'static str> {
    CODES.iter().find(|(c, _)| *c == code).map(|(_, s)| *s)
}

/// The code with this text, as a `&'static str`.
pub(crate) fn intern(code: &str) -> Option<&'static str> {
    CODES.iter().find(|(c, _)| *c == code).map(|(c, _)| *c)
}

/// One finding of the validation of an expression. See the
/// [module documentation](self) for the codes and the JSON shape.
///
/// ```
/// use expression_language::schema::Type;
/// use expression_language::{Diagnostic, Severity};
///
/// let d = Diagnostic::new(Severity::Warning, "EL005", "bad argument")
///     .expecting(Type::String)
///     .found(Type::Integer)
///     .suggest("'1'");
/// assert_eq!(d.to_string(), "warning[EL005]: bad argument. Did you mean \"'1'\"?");
/// assert!(!d.is_error());
/// ```
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Diagnostic {
    /// How serious it is.
    pub severity: Severity,
    /// The stable code of the rule (`"EL001"`...), see [`CODES`].
    pub code: &'static str,
    /// What is wrong, in English.
    pub message: String,
    /// Where, in bytes and UTF-16 units; `None` when the tree being validated
    /// was not parsed from its source text.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub span: Option<Span>,
    /// The type that was expected.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub expected: Option<Type>,
    /// The type that was found.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub actual: Option<Type>,
    /// What to write instead of the text at [`span`](Self::span), found with
    /// the crate's Levenshtein distance ("did you mean").
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub suggestion: Option<String>,
}

impl Diagnostic {
    /// A diagnostic with no span, types or suggestion.
    ///
    /// ```
    /// use expression_language::{Diagnostic, Severity};
    ///
    /// let d = Diagnostic::new(Severity::Hint, "EL006", "implicit coercion");
    /// assert_eq!(d.code, "EL006");
    /// assert!(d.span.is_none());
    /// ```
    ///
    /// # Panics
    ///
    /// When `code` is not one of [`CODES`].
    pub fn new(severity: Severity, code: &str, message: impl Into<String>) -> Self {
        let code = intern(code).unwrap_or_else(|| panic!("unknown diagnostic code {code:?}"));
        Diagnostic {
            severity,
            code,
            message: message.into(),
            span: None,
            expected: None,
            actual: None,
            suggestion: None,
        }
    }

    /// Sets the span.
    ///
    /// ```
    /// use expression_language::{Diagnostic, Severity, Span};
    ///
    /// let d = Diagnostic::new(Severity::Hint, "EL006", "x").at(Span::from_bytes("ab", 0, 1));
    /// assert_eq!(d.span.unwrap().end, 1);
    /// ```
    #[must_use]
    pub fn at(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }

    /// Sets the expected type.
    ///
    /// ```
    /// use expression_language::schema::Type;
    /// use expression_language::{Diagnostic, Severity};
    ///
    /// let d = Diagnostic::new(Severity::Hint, "EL005", "x").expecting(Type::String);
    /// assert_eq!(d.expected, Some(Type::String));
    /// ```
    #[must_use]
    pub fn expecting(mut self, ty: Type) -> Self {
        self.expected = Some(ty);
        self
    }

    /// Sets the type that was found.
    ///
    /// ```
    /// use expression_language::schema::Type;
    /// use expression_language::{Diagnostic, Severity};
    ///
    /// let d = Diagnostic::new(Severity::Hint, "EL005", "x").found(Type::Null);
    /// assert_eq!(d.actual, Some(Type::Null));
    /// ```
    #[must_use]
    pub fn found(mut self, ty: Type) -> Self {
        self.actual = Some(ty);
        self
    }

    /// Sets the replacement text.
    ///
    /// ```
    /// use expression_language::{Diagnostic, Severity};
    ///
    /// let d = Diagnostic::new(Severity::Hint, "EL001", "x").suggest("order");
    /// assert_eq!(d.suggestion.as_deref(), Some("order"));
    /// ```
    #[must_use]
    pub fn suggest(mut self, text: impl Into<String>) -> Self {
        self.suggestion = Some(text.into());
        self
    }

    /// Whether the severity is [`Severity::Error`].
    ///
    /// ```
    /// use expression_language::{Diagnostic, Severity};
    ///
    /// assert!(Diagnostic::new(Severity::Error, "EL003", "x").is_error());
    /// ```
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}[{}]: {}", self.severity, self.code, self.message)?;
        if let Some(span) = &self.span {
            write!(f, " (at {}..{})", span.start, span.end)?;
        }
        if let Some(suggestion) = &self.suggestion {
            write!(f, ". Did you mean \"{}\"?", suggestion)?;
        }
        Ok(())
    }
}

/// Whether any diagnostic is an error.
///
/// ```
/// use expression_language::diagnostics::has_errors;
/// use expression_language::{Diagnostic, Severity};
///
/// let warning = Diagnostic::new(Severity::Warning, "EL009", "x");
/// assert!(!has_errors(&[warning.clone()]));
/// assert!(has_errors(&[warning, Diagnostic::new(Severity::Error, "EL003", "y")]));
/// ```
pub fn has_errors(diagnostics: &[Diagnostic]) -> bool {
    diagnostics.iter().any(Diagnostic::is_error)
}

/// The wire form of a [`Diagnostic`]: the code is an owned string until it
/// is checked against [`CODES`].
#[cfg(feature = "serde")]
#[derive(serde::Deserialize)]
struct DiagnosticRepr {
    severity: Severity,
    code: String,
    message: String,
    #[serde(default)]
    span: Option<Span>,
    #[serde(default)]
    expected: Option<Type>,
    #[serde(default)]
    actual: Option<Type>,
    #[serde(default)]
    suggestion: Option<String>,
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Diagnostic {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let repr = <DiagnosticRepr as serde::Deserialize>::deserialize(deserializer)?;
        let code = intern(&repr.code).ok_or_else(|| {
            serde::de::Error::custom(format!("unknown diagnostic code \"{}\"", repr.code))
        })?;
        Ok(Diagnostic {
            severity: repr.severity,
            code,
            message: repr.message,
            span: repr.span,
            expected: repr.expected,
            actual: repr.actual,
            suggestion: repr.suggestion,
        })
    }
}
