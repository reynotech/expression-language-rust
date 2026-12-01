//! Error types, mirroring Symfony's exception hierarchy.

use crate::limits::LimitExceeded;
use crate::policy::AccessKind;
use std::fmt;

/// All the errors that lexing, parsing, compiling or evaluating can produce.
///
/// The variants map to the Symfony exceptions of the same name. The payload is
/// the final, fully formatted message.
///
/// [`Limit`](Error::Limit), [`Cancelled`](Error::Cancelled) and
/// [`AccessDenied`](Error::AccessDenied) have no Symfony counterpart: they
/// report that the host's [`ExecutionLimits`](crate::ExecutionLimits),
/// [`CancellationToken`](crate::CancellationToken) or
/// [`AccessPolicy`](crate::policy::AccessPolicy) stopped the expression.
///
/// The enum is `#[non_exhaustive]`: new variants may appear in minor versions,
/// so a `match` needs a wildcard arm.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// `SyntaxError`: invalid expression (lexer, parser, invalid regexp...).
    Syntax(String),
    /// `RuntimeException`: failure while evaluating (non-object property access...).
    Runtime(String),
    /// `DivisionByZeroError`: `/` or `%` by zero.
    DivisionByZero(String),
    /// `TypeError`: an operand or argument has the wrong type.
    Type(String),
    /// `LogicException`: misuse of the API (registering functions too late...).
    Logic(String),
    /// `InvalidArgumentException`.
    InvalidArgument(String),
    /// `BadMethodCallException`.
    BadMethodCall(String),
    /// `ValueError`: an argument has the right type but an invalid value.
    Value(String),
    /// `ArithmeticError`: e.g. a bit shift by a negative number.
    Arithmetic(String),
    /// PHP's generic `Error` (e.g. `Undefined constant`).
    Php(String),
    /// A resource limit was exceeded, see [`ExecutionLimits`](crate::ExecutionLimits).
    Limit(LimitExceeded),
    /// The evaluation was stopped by a [`CancellationToken`](crate::CancellationToken).
    Cancelled,
    /// The [`AccessPolicy`](crate::policy::AccessPolicy) refused the access.
    /// `name` is the function or constant name, or the property or method
    /// (dotted path when known).
    AccessDenied {
        /// What kind of access was refused.
        kind: AccessKind,
        /// What it was aimed at.
        name: String,
    },
}

/// Crate-wide result alias.
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// The message, without the exception class.
    ///
    /// For the structured variants ([`Limit`](Error::Limit),
    /// [`Cancelled`](Error::Cancelled), [`AccessDenied`](Error::AccessDenied))
    /// this is a constant summary; the `Display` output has the details
    /// (`Execution limit exceeded: max_operations (10000)`).
    pub fn message(&self) -> &str {
        match self {
            Error::Limit(_) => "Execution limit exceeded.",
            Error::Cancelled => "Evaluation cancelled.",
            Error::AccessDenied { .. } => "Access denied.",
            Error::Syntax(m)
            | Error::Runtime(m)
            | Error::DivisionByZero(m)
            | Error::Type(m)
            | Error::Logic(m)
            | Error::InvalidArgument(m)
            | Error::BadMethodCall(m)
            | Error::Value(m)
            | Error::Arithmetic(m)
            | Error::Php(m) => m,
        }
    }

    /// Builds a syntax error exactly like Symfony's `SyntaxError` constructor:
    /// `<message> around position <cursor> for expression <expr>.`, plus an
    /// optional "Did you mean" suggestion.
    pub fn syntax(
        message: impl AsRef<str>,
        cursor: usize,
        expression: &str,
        subject: Option<&str>,
        proposals: Option<&[String]>,
    ) -> Error {
        Error::syntax_at(message, Some(cursor), expression, subject, proposals)
    }

    /// Like [`syntax`](Self::syntax), but the cursor is optional like in the
    /// TypeScript port: without it the message has no `around position` part
    /// (`Error::syntax_at("Test error", None, "", None, None)` is `Test error.`).
    pub fn syntax_at(
        message: impl AsRef<str>,
        cursor: Option<usize>,
        expression: &str,
        subject: Option<&str>,
        proposals: Option<&[String]>,
    ) -> Error {
        let mut msg = message.as_ref().trim_end_matches('.').to_owned();
        if let Some(cursor) = cursor {
            msg = format!("{} around position {}", msg, cursor);
        }
        // PHP truthiness: "" and "0" are falsy.
        if !expression.is_empty() && expression != "0" {
            msg = format!("{} for expression `{}`", msg, expression);
        }
        msg.push('.');

        if let (Some(subject), Some(proposals)) = (subject, proposals) {
            let mut min_score = usize::MAX;
            let mut guess: Option<&str> = None;
            for proposal in proposals {
                let distance = levenshtein(subject, proposal);
                if distance < min_score {
                    guess = Some(proposal);
                    min_score = distance;
                }
            }
            if let Some(guess) = guess {
                if min_score < 3 {
                    msg.push_str(&format!(" Did you mean \"{}\"?", guess));
                }
            }
        }
        Error::Syntax(msg)
    }

    /// A syntax error with no position information (cursor 0, no expression).
    pub fn syntax_simple(message: impl AsRef<str>) -> Error {
        Error::syntax(message, 0, "", None, None)
    }

    /// Short class-like name (`SyntaxError`, `RuntimeException`...).
    pub fn kind(&self) -> &'static str {
        match self {
            Error::Syntax(_) => "SyntaxError",
            Error::Runtime(_) => "RuntimeException",
            Error::DivisionByZero(_) => "DivisionByZeroError",
            Error::Type(_) => "TypeError",
            Error::Logic(_) => "LogicException",
            Error::InvalidArgument(_) => "InvalidArgumentException",
            Error::BadMethodCall(_) => "BadMethodCallException",
            Error::Value(_) => "ValueError",
            Error::Arithmetic(_) => "ArithmeticError",
            Error::Php(_) => "Error",
            Error::Limit(_) => "LimitExceeded",
            Error::Cancelled => "Cancelled",
            Error::AccessDenied { .. } => "AccessDenied",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Limit(e) => e.fmt(f),
            Error::Cancelled => f.write_str("Evaluation cancelled."),
            Error::AccessDenied { kind, name } => {
                write!(f, "Access to the {} \"{}\" is denied.", kind, name)
            }
            other => f.write_str(other.message()),
        }
    }
}

impl std::error::Error for Error {}

/// Byte-wise Levenshtein distance (same as PHP's `levenshtein()`).
pub(crate) fn levenshtein(a: &str, b: &str) -> usize {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}
