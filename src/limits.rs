//! Resource limits, deterministic budgets and cancellation.
//!
//! Expressions are small programs, and a hostile (or merely careless) one can
//! make an evaluator burn CPU and memory: `[1..999999, 1..999999, ...]`,
//! a thousand-term `s ~ s ~ s ~ ...` over a big string, a 100,000-key hash
//! literal... This module is how a host application bounds that.
//!
//! # The pieces
//!
//! * [`ExecutionLimits`]: a set of optional ceilings (expression length,
//!   tokens, AST depth and size, evaluation depth, operations, calls, value
//!   sizes, regular expression sizes, deserialization sizes, cache capacity).
//!   It comes with three profiles: [`ExecutionLimits::default`] (today's
//!   behaviour, nothing new is limited), [`ExecutionLimits::untrusted`]
//!   (strict, for user-supplied rules) and [`ExecutionLimits::unlimited`]
//!   (dangerous).
//! * [`Budget`]: the per-evaluation counters the evaluator charges as it
//!   works. Charging is deterministic: the same expression over the same
//!   values always costs the same number of [`operations`](Budget::operations),
//!   whatever the machine or the load. There are no clocks involved.
//! * [`CancellationToken`]: a clone-able flag another thread can raise to stop
//!   an evaluation (no async runtime needed).
//! * [`EvalContext`]: what [`Node::evaluate_with`](crate::Node::evaluate_with)
//!   needs: the functions, the variables, a [`Budget`] and an
//!   [`AccessPolicy`].
//!
//! Limits are about *how much* an expression may consume. *What* it may touch
//! (which functions, constants, properties and methods) is the business of the
//! [`AccessPolicy`]; the two are independent and
//! usually used together.
//!
//! # What the engine can and cannot bound
//!
//! The engine bounds everything it does itself: parsing, the evaluation of
//! operators, the size of every value it builds, the built-in functions and
//! the bundled providers (their results are measured when they return).
//!
//! It does **not** sandbox code supplied by the host. A function registered
//! with [`ExpressionFunction`](crate::ExpressionFunction), a method of an
//! [`Object`](crate::Object) implementation or a property getter is ordinary
//! Rust code: it can allocate, loop or block as much as it likes, and the
//! engine cannot interrupt it. What the engine does around such code is:
//!
//! * a cancellation point (and the call counters) right before every function
//!   and method call;
//! * the [`AccessPolicy`], which can refuse the
//!   call;
//! * the size checks on whatever the call returns (after the fact).
//!
//! If a host function can be expensive, bound it inside the function.
//!
//! ```
//! use expression_language::{ExecutionLimits, ExpressionLanguage, Error, LimitKind, Values};
//!
//! let el = ExpressionLanguage::builder()
//!     .limits(ExecutionLimits::untrusted())
//!     .build()
//!     .unwrap();
//!
//! // 50 ranges of a million elements: stopped long before it allocates them
//! let evil = vec!["1..999999"; 50].join(", ");
//! let err = el.evaluate(format!("[{}]", evil), &Values::new()).unwrap_err();
//! assert!(matches!(err, Error::Limit(_)));
//! ```

use crate::error::{Error, Result};
use crate::function::Functions;
use crate::policy::AccessPolicy;
use crate::value::{Value, Values};
use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The deepest expression nesting the parser accepts (Symfony's own limit).
///
/// It is a stack-safety cap: it applies to every profile, including
/// [`ExecutionLimits::unlimited`]. [`ExecutionLimits::max_ast_depth`] can only
/// lower it.
pub const MAX_PARSE_NESTING: usize = 256;

/// The default cap of the `..` operator (and `range()`-like operations).
pub const DEFAULT_MAX_RANGE_LENGTH: usize = 1_000_000;

/// The default capacity of the process-wide compiled regular expression cache.
pub const DEFAULT_MAX_REGEX_CACHE_ENTRIES: usize = 4096;

/// The deepest evaluation nesting the evaluator accepts, whatever the limits.
///
/// A parsed expression never nests deeper than [`MAX_PARSE_NESTING`], so this
/// only matters for hand-built or deserialized trees. It is a stack-safety
/// cap, [`ExecutionLimits::max_eval_depth`] can only lower it.
pub const HARD_MAX_EVAL_DEPTH: usize = 512;

/// How often (in operations) the evaluator looks at the
/// [`CancellationToken`].
const CANCEL_CHECK_INTERVAL: usize = 64;

// ---------------------------------------------------------------------------
// LimitKind / LimitExceeded
// ---------------------------------------------------------------------------

/// Which limit of an [`ExecutionLimits`] was exceeded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LimitKind {
    /// [`ExecutionLimits::max_expression_length`]
    MaxExpressionLength,
    /// [`ExecutionLimits::max_tokens`]
    MaxTokens,
    /// [`ExecutionLimits::max_ast_depth`]
    MaxAstDepth,
    /// [`ExecutionLimits::max_ast_nodes`]
    MaxAstNodes,
    /// [`ExecutionLimits::max_eval_depth`]
    MaxEvalDepth,
    /// [`ExecutionLimits::max_operations`]
    MaxOperations,
    /// [`ExecutionLimits::max_function_calls`]
    MaxFunctionCalls,
    /// [`ExecutionLimits::max_property_accesses`]
    MaxPropertyAccesses,
    /// [`ExecutionLimits::max_method_calls`]
    MaxMethodCalls,
    /// [`ExecutionLimits::max_array_size`]
    MaxArraySize,
    /// [`ExecutionLimits::max_string_length`]
    MaxStringLength,
    /// [`ExecutionLimits::max_range_length`]
    MaxRangeLength,
    /// [`ExecutionLimits::max_total_size`]
    MaxTotalSize,
    /// [`ExecutionLimits::max_regex_pattern_length`]
    MaxRegexPatternLength,
    /// [`ExecutionLimits::max_regex_compiled_size`] (also reported when the
    /// pattern exceeds the lazy DFA size)
    MaxRegexCompiledSize,
    /// [`ExecutionLimits::max_deserialized_size`]
    MaxDeserializedSize,
    /// [`ExecutionLimits::max_deserialized_nodes`]
    MaxDeserializedNodes,
}

impl LimitKind {
    /// The name of the matching [`ExecutionLimits`] field (`max_operations`...).
    pub fn as_str(self) -> &'static str {
        match self {
            LimitKind::MaxExpressionLength => "max_expression_length",
            LimitKind::MaxTokens => "max_tokens",
            LimitKind::MaxAstDepth => "max_ast_depth",
            LimitKind::MaxAstNodes => "max_ast_nodes",
            LimitKind::MaxEvalDepth => "max_eval_depth",
            LimitKind::MaxOperations => "max_operations",
            LimitKind::MaxFunctionCalls => "max_function_calls",
            LimitKind::MaxPropertyAccesses => "max_property_accesses",
            LimitKind::MaxMethodCalls => "max_method_calls",
            LimitKind::MaxArraySize => "max_array_size",
            LimitKind::MaxStringLength => "max_string_length",
            LimitKind::MaxRangeLength => "max_range_length",
            LimitKind::MaxTotalSize => "max_total_size",
            LimitKind::MaxRegexPatternLength => "max_regex_pattern_length",
            LimitKind::MaxRegexCompiledSize => "max_regex_compiled_size",
            LimitKind::MaxDeserializedSize => "max_deserialized_size",
            LimitKind::MaxDeserializedNodes => "max_deserialized_nodes",
        }
    }
}

impl fmt::Display for LimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The payload of [`Error::Limit`]: which limit was exceeded, its value and,
/// when known, how much the expression asked for.
///
/// ```
/// use expression_language::{LimitExceeded, LimitKind};
///
/// let e = LimitExceeded { limit: LimitKind::MaxOperations, max: 10_000, observed: None };
/// assert_eq!(e.to_string(), "Execution limit exceeded: max_operations (10000)");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LimitExceeded {
    /// The limit that was hit.
    pub limit: LimitKind,
    /// Its configured value.
    pub max: usize,
    /// What the expression asked for, when the engine knows (it is the size
    /// it was about to allocate, or the counter at the moment of the check).
    pub observed: Option<usize>,
}

impl LimitExceeded {
    pub(crate) fn new(limit: LimitKind, max: usize, observed: usize) -> Self {
        LimitExceeded {
            limit,
            max,
            observed: Some(observed),
        }
    }
}

impl fmt::Display for LimitExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Execution limit exceeded: {} ({})", self.limit, self.max)
    }
}

impl std::error::Error for LimitExceeded {}

impl From<LimitExceeded> for Error {
    fn from(e: LimitExceeded) -> Self {
        Error::Limit(e)
    }
}

#[cold]
#[inline(never)]
pub(crate) fn exceeded(limit: LimitKind, max: usize, observed: usize) -> Error {
    Error::Limit(LimitExceeded::new(limit, max, observed))
}

// ---------------------------------------------------------------------------
// ExecutionLimits
// ---------------------------------------------------------------------------

macro_rules! limits_struct {
    ($( $(#[$meta:meta])* $field:ident, $setter:ident; )*) => {
        /// Ceilings on what parsing and evaluating an expression may consume.
        ///
        /// Every field is an `Option<usize>`: `None` means "not limited by
        /// this setting". Build one from a profile and refine it with the
        /// chainable `with_*` setters (each takes a `usize` or an
        /// `Option<usize>`):
        ///
        /// ```
        /// use expression_language::ExecutionLimits;
        ///
        /// let limits = ExecutionLimits::untrusted()
        ///     .with_max_operations(500)
        ///     .with_max_string_length(None); // lift a limit of the profile
        /// assert_eq!(limits.max_operations, Some(500));
        /// assert_eq!(limits.max_string_length, None);
        /// ```
        ///
        /// The struct is `#[non_exhaustive]`: new limits can appear in minor
        /// versions, so it cannot be built with a struct literal outside this
        /// crate. The fields stay public, to be read or assigned.
        ///
        /// # Profiles
        ///
        /// * [`ExecutionLimits::default()`](ExecutionLimits::default): exactly
        ///   the historical behaviour. The parser nests at most 256 levels
        ///   ([`MAX_PARSE_NESTING`]), `..` builds at most 1,000,000 elements
        ///   ([`DEFAULT_MAX_RANGE_LENGTH`]) and nothing else is limited.
        /// * [`ExecutionLimits::untrusted()`](ExecutionLimits::untrusted):
        ///   strict values for rules written by users of your application.
        /// * [`ExecutionLimits::unlimited()`](ExecutionLimits::unlimited):
        ///   nothing is limited but the stack-safety caps. Dangerous.
        ///
        /// # Units
        ///
        /// * lengths and sizes of text are in bytes;
        /// * `max_*_size` of arrays is in elements;
        /// * `max_total_size` is in "size units", see [`Value::approx_size`]
        ///   (roughly bytes of memory);
        /// * an *operation* is one node of the expression tree evaluated.
        #[derive(Clone, Debug)]
        #[non_exhaustive]
        pub struct ExecutionLimits {
            $( $(#[$meta])* pub $field: Option<usize>, )*
            /// A token that stops the evaluations using these limits when it
            /// is cancelled, see [`CancellationToken`].
            pub cancellation: Option<CancellationToken>,
        }

        impl ExecutionLimits {
            const fn none() -> Self {
                ExecutionLimits {
                    $( $field: None, )*
                    cancellation: None,
                }
            }

            $(
                /// Sets the limit of the same name (`None` lifts it).
                #[must_use]
                pub fn $setter(mut self, value: impl Into<Option<usize>>) -> Self {
                    self.$field = value.into();
                    self
                }
            )*
        }
    };
}

limits_struct! {
    /// Longest expression accepted, in bytes. Checked before anything else,
    /// so an enormous input costs nothing but this comparison.
    max_expression_length, with_max_expression_length;
    /// Most tokens the lexer may produce (the end-of-input token excluded).
    max_tokens, with_max_tokens;
    /// Deepest nesting of the syntax tree. The parser's own cap of 256
    /// ([`MAX_PARSE_NESTING`]) always applies, this can only lower it.
    max_ast_depth, with_max_ast_depth;
    /// Most nodes in the syntax tree (a list literal `[a, b]` has one extra
    /// constant key node per element, like in Symfony's tree).
    max_ast_nodes, with_max_ast_nodes;
    /// Deepest nesting of node evaluations. Parsed trees are already bounded
    /// by the parser; this matters for hand-built or deserialized trees, and
    /// to bound the stack of embedded evaluators more tightly. A hard cap of
    /// [`HARD_MAX_EVAL_DEPTH`] always applies.
    max_eval_depth, with_max_eval_depth;
    /// Most operations (nodes evaluated) in one evaluation.
    max_operations, with_max_operations;
    /// Most calls of functions (`f(x)`) in one evaluation.
    max_function_calls, with_max_function_calls;
    /// Most property reads (`a.b`) in one evaluation.
    max_property_accesses, with_max_property_accesses;
    /// Most method calls (`a.b()`) in one evaluation.
    max_method_calls, with_max_method_calls;
    /// Most elements of any single array value. Variables read by the
    /// expression are checked too.
    max_array_size, with_max_array_size;
    /// Longest string value, in bytes. Variables read by the expression are
    /// checked too.
    max_string_length, with_max_string_length;
    /// Most elements `a..b` may build. The default, 1,000,000, keeps
    /// reporting the historical [`Error::Value`]; any other value reports
    /// [`Error::Limit`] with [`LimitKind::MaxRangeLength`].
    max_range_length, with_max_range_length;
    /// Cumulative size of every intermediate value of one evaluation, in the
    /// units of [`Value::approx_size`]. This is the memory-churn limit: it
    /// stops `[1..9999, 1..9999, ...]` or `s ~ s ~ s ...` even if no single
    /// value is above the other caps. Every node result is charged, and so
    /// are the variables the expression reads (each read is charged as if
    /// the variable were copied, although arrays are shared, not copied).
    max_total_size, with_max_total_size;
    /// Longest regular expression accepted by `matches`, in bytes (the
    /// pattern with its delimiters and modifiers).
    max_regex_pattern_length, with_max_regex_pattern_length;
    /// Largest compiled regular expression, in bytes: the `size_limit` of
    /// the `regex` crate (its own default is 10 MiB).
    max_regex_compiled_size, with_max_regex_compiled_size;
    /// Largest lazy DFA cache of a regular expression, in bytes: the
    /// `dfa_size_limit` of the `regex` crate (its own default is 2 MiB).
    max_regex_dfa_size, with_max_regex_dfa_size;
    /// Most entries of the process-wide cache of compiled regular
    /// expressions (it is emptied when full). The default is 4096
    /// ([`DEFAULT_MAX_REGEX_CACHE_ENTRIES`]). The cache is shared by every
    /// expression language of the process: the smallest value in use wins.
    max_regex_cache_entries, with_max_regex_cache_entries;
    /// Largest serialized expression tree, in bytes, see
    /// [`SerializedParsedExpression::with_limits`](crate::SerializedParsedExpression::with_limits).
    max_deserialized_size, with_max_deserialized_size;
    /// Most nodes of a deserialized expression tree.
    max_deserialized_nodes, with_max_deserialized_nodes;
    /// Capacity of the parsed expression cache that
    /// [`ExpressionLanguageBuilder`](crate::ExpressionLanguageBuilder) creates
    /// when no cache is given (1024 when unset).
    cache_capacity, with_cache_capacity;
}

impl ExecutionLimits {
    /// A `const` copy of the default profile.
    pub(crate) const DEFAULT: ExecutionLimits = {
        let mut l = ExecutionLimits::none();
        l.max_range_length = Some(DEFAULT_MAX_RANGE_LENGTH);
        l
    };

    /// No limit but the stack-safety caps ([`MAX_PARSE_NESTING`] and
    /// [`HARD_MAX_EVAL_DEPTH`]).
    ///
    /// **Dangerous**: even the 1,000,000-element range cap is lifted, so
    /// `[1..1000000000]` tries to allocate tens of gigabytes. Use it for
    /// expressions you wrote yourself, and not even then if you can avoid it.
    ///
    /// ```
    /// use expression_language::ExecutionLimits;
    /// assert_eq!(ExecutionLimits::unlimited().max_range_length, None);
    /// ```
    pub fn unlimited() -> Self {
        ExecutionLimits::none()
    }

    /// Strict limits for expressions written by the users of your
    /// application (rules, filters, templates...), sized for rules that fit
    /// on a screen:
    ///
    /// | limit | value |
    /// |---|---|
    /// | `max_expression_length` | 8,192 bytes |
    /// | `max_tokens` | 2,048 |
    /// | `max_ast_depth` | 32 |
    /// | `max_ast_nodes` | 4,096 |
    /// | `max_eval_depth` | 64 |
    /// | `max_operations` | 10,000 |
    /// | `max_function_calls` | 100 |
    /// | `max_property_accesses` | 1,000 |
    /// | `max_method_calls` | 100 |
    /// | `max_array_size` | 10,000 elements |
    /// | `max_string_length` | 65,536 bytes |
    /// | `max_range_length` | 10,000 elements |
    /// | `max_total_size` | 4 Mi size units |
    /// | `max_regex_pattern_length` | 256 bytes |
    /// | `max_regex_compiled_size` | 256 KiB |
    /// | `max_regex_dfa_size` | 1 MiB |
    /// | `max_regex_cache_entries` | 256 |
    /// | `max_deserialized_size` | 64 KiB |
    /// | `max_deserialized_nodes` | 4,096 |
    /// | `cache_capacity` | 256 |
    ///
    /// These limits bound the engine. They do not bound the functions and
    /// objects *you* register (see the [module documentation](self)), and
    /// they do not decide what the expression may call: combine them with an
    /// [`AccessPolicy`].
    ///
    /// ```
    /// use expression_language::{Error, ExecutionLimits, ExpressionLanguage, LimitKind, Values};
    ///
    /// let el = ExpressionLanguage::builder()
    ///     .limits(ExecutionLimits::untrusted())
    ///     .build()
    ///     .unwrap();
    /// let err = el.evaluate("'a' ~ 'b'", &Values::new());
    /// assert!(err.is_ok());
    ///
    /// let long = format!("1{}", " + 1".repeat(5000));
    /// match el.evaluate(long, &Values::new()).unwrap_err() {
    ///     Error::Limit(e) => assert_eq!(e.limit, LimitKind::MaxExpressionLength),
    ///     other => panic!("{other:?}"),
    /// }
    /// ```
    pub fn untrusted() -> Self {
        ExecutionLimits {
            max_expression_length: Some(8 * 1024),
            max_tokens: Some(2048),
            max_ast_depth: Some(32),
            max_ast_nodes: Some(4096),
            max_eval_depth: Some(64),
            max_operations: Some(10_000),
            max_function_calls: Some(100),
            max_property_accesses: Some(1000),
            max_method_calls: Some(100),
            max_array_size: Some(10_000),
            max_string_length: Some(64 * 1024),
            max_range_length: Some(10_000),
            max_total_size: Some(4 * 1024 * 1024),
            max_regex_pattern_length: Some(256),
            max_regex_compiled_size: Some(256 * 1024),
            max_regex_dfa_size: Some(1024 * 1024),
            max_regex_cache_entries: Some(256),
            max_deserialized_size: Some(64 * 1024),
            max_deserialized_nodes: Some(4096),
            cache_capacity: Some(256),
            cancellation: None,
        }
    }

    /// Sets the [`CancellationToken`] that stops the evaluations.
    ///
    /// ```
    /// use expression_language::{CancellationToken, ExecutionLimits};
    ///
    /// let token = CancellationToken::new();
    /// let limits = ExecutionLimits::default().with_cancellation(token.clone());
    /// assert!(limits.cancellation.is_some());
    /// ```
    #[must_use]
    pub fn with_cancellation(mut self, token: impl Into<Option<CancellationToken>>) -> Self {
        self.cancellation = token.into();
        self
    }

    /// The part of the limits that changes what *parsing* produces. Used to
    /// namespace the parsed expression cache.
    pub(crate) fn parse_fingerprint(&self) -> String {
        format!(
            "{:?}/{:?}/{:?}/{:?}",
            self.max_expression_length, self.max_tokens, self.max_ast_depth, self.max_ast_nodes
        )
    }

    /// The effective parser nesting cap and whether it came from the limits.
    pub(crate) fn parse_nesting(&self) -> (usize, bool) {
        match self.max_ast_depth {
            Some(d) if d < MAX_PARSE_NESTING => (d, true),
            _ => (MAX_PARSE_NESTING, false),
        }
    }
}

impl Default for ExecutionLimits {
    /// Exactly the historical behaviour, see [`ExecutionLimits`].
    fn default() -> Self {
        ExecutionLimits::DEFAULT
    }
}

// ---------------------------------------------------------------------------
// Cancellation
// ---------------------------------------------------------------------------

/// A flag that stops running evaluations, usable across threads without an
/// async runtime.
///
/// Clones share the flag: keep one, give the other to the limits, and call
/// [`cancel`](Self::cancel) from anywhere (a watchdog thread, a request
/// handler that timed out...). The evaluator looks at the flag every 64
/// operations and right before every function and method call, and fails
/// with [`Error::Cancelled`].
///
/// ```
/// use expression_language::{CancellationToken, Error, ExpressionLanguage, Values};
///
/// let token = CancellationToken::new();
/// let el = ExpressionLanguage::new();
/// token.cancel();
/// let err = el
///     .evaluate_with_cancellation("1 + 2", &Values::new(), &token)
///     .unwrap_err();
/// assert_eq!(err, Error::Cancelled);
/// ```
///
/// Cancellation is cooperative: code of the host (functions, methods, object
/// properties) is not interrupted while it runs.
#[derive(Clone, Debug, Default)]
pub struct CancellationToken {
    flag: Arc<AtomicBool>,
}

impl CancellationToken {
    /// A token that is not cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels every evaluation watching this token (or a clone of it).
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }

    /// Whether [`cancel`](Self::cancel) was called.
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

// ---------------------------------------------------------------------------
// Budget
// ---------------------------------------------------------------------------

/// What an evaluation cost, as counted by a [`Budget`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ExecutionReport {
    /// Nodes evaluated.
    pub operations: usize,
    /// Calls of functions (`f(x)`).
    pub function_calls: usize,
    /// Property reads (`a.b`).
    pub property_accesses: usize,
    /// Method calls (`a.b()`).
    pub method_calls: usize,
    /// Cumulative size of the values created, in the units of
    /// [`Value::approx_size`]. Only measured when
    /// [`ExecutionLimits::max_total_size`] is set (it costs a walk over every
    /// value), `0` otherwise.
    pub total_size: usize,
}

/// The counters of one evaluation, charged as the evaluator works.
///
/// A budget is cheap (a few `Cell`s, no atomics: it belongs to one thread)
/// and deterministic: the cost of an expression depends on the expression and
/// its values only. Create one per evaluation, pass it in an [`EvalContext`]
/// and read the cost afterwards:
///
/// ```
/// use expression_language::{Budget, EvalContext, ExecutionLimits, ExpressionLanguage, Values};
/// use expression_language::policy::AccessPolicy;
///
/// let el = ExpressionLanguage::new();
/// let parsed = el.parse("1 + 2 * 3", &[], 0).unwrap();
///
/// let limits = ExecutionLimits::default();
/// let budget = Budget::new(&limits);
/// let values = Values::new();
/// let policy = AccessPolicy::allow_all();
/// let ctx = EvalContext::new(el.functions(), &values, &budget, &policy);
/// parsed.nodes().evaluate_with(&ctx).unwrap();
///
/// // the five nodes of the tree
/// assert_eq!(budget.operations(), 5);
/// ```
pub struct Budget<'a> {
    limits: &'a ExecutionLimits,
    operations: Cell<usize>,
    function_calls: Cell<usize>,
    property_accesses: Cell<usize>,
    method_calls: Cell<usize>,
    total_size: Cell<usize>,
    depth: Cell<usize>,
    max_operations: usize,
    /// the operation count from which `enter` has something to look at (the
    /// operation limit, or the next cancellation check)
    check_at: Cell<usize>,
    max_depth: usize,
    /// whether the evaluation depth is tracked (it is when it is limited)
    track_depth: bool,
    /// `inspect || track_depth`
    slow_path: bool,
    track_size: bool,
    has_cancellation: bool,
}

impl fmt::Debug for Budget<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Budget")
            .field("report", &self.report())
            .finish_non_exhaustive()
    }
}

impl Budget<'static> {
    /// A fresh budget for the default limits, built without looking at them.
    #[allow(clippy::declare_interior_mutable_const)]
    pub(crate) const DEFAULT: Budget<'static> = Budget {
        limits: &ExecutionLimits::DEFAULT,
        operations: Cell::new(0),
        function_calls: Cell::new(0),
        property_accesses: Cell::new(0),
        method_calls: Cell::new(0),
        total_size: Cell::new(0),
        depth: Cell::new(0),
        max_operations: usize::MAX,
        check_at: Cell::new(usize::MAX),
        max_depth: HARD_MAX_EVAL_DEPTH,
        track_depth: false,
        slow_path: false,
        track_size: false,
        has_cancellation: false,
    };
}

impl<'a> Budget<'a> {
    /// A fresh budget enforcing `limits`.
    pub fn new(limits: &'a ExecutionLimits) -> Self {
        Budget {
            limits,
            operations: Cell::new(0),
            function_calls: Cell::new(0),
            property_accesses: Cell::new(0),
            method_calls: Cell::new(0),
            total_size: Cell::new(0),
            depth: Cell::new(0),
            max_operations: limits.max_operations.unwrap_or(usize::MAX),
            check_at: Cell::new(if limits.cancellation.is_some() {
                1
            } else {
                limits
                    .max_operations
                    .map_or(usize::MAX, |m| m.saturating_add(1))
            }),
            max_depth: limits
                .max_eval_depth
                .map_or(HARD_MAX_EVAL_DEPTH, |d| d.min(HARD_MAX_EVAL_DEPTH)),
            track_depth: limits.max_eval_depth.is_some(),
            slow_path: limits.max_eval_depth.is_some()
                || limits.max_string_length.is_some()
                || limits.max_array_size.is_some()
                || limits.max_total_size.is_some(),
            track_size: limits.max_total_size.is_some(),
            has_cancellation: limits.cancellation.is_some(),
        }
    }

    /// The limits this budget enforces.
    pub fn limits(&self) -> &ExecutionLimits {
        self.limits
    }

    /// Nodes evaluated so far.
    pub fn operations(&self) -> usize {
        self.operations.get()
    }

    /// Function calls so far.
    pub fn function_calls(&self) -> usize {
        self.function_calls.get()
    }

    /// Property reads so far.
    pub fn property_accesses(&self) -> usize {
        self.property_accesses.get()
    }

    /// Method calls so far.
    pub fn method_calls(&self) -> usize {
        self.method_calls.get()
    }

    /// Size units created so far (0 unless
    /// [`ExecutionLimits::max_total_size`] is set).
    pub fn total_size(&self) -> usize {
        self.total_size.get()
    }

    /// Everything counted so far.
    pub fn report(&self) -> ExecutionReport {
        ExecutionReport {
            operations: self.operations(),
            function_calls: self.function_calls(),
            property_accesses: self.property_accesses(),
            method_calls: self.method_calls(),
            total_size: self.total_size(),
        }
    }

    /// Fails with [`Error::Cancelled`] when the token of the limits is
    /// cancelled.
    pub fn check_cancelled(&self) -> Result<()> {
        match &self.limits.cancellation {
            Some(token) if token.is_cancelled() => Err(Error::Cancelled),
            _ => Ok(()),
        }
    }

    /// Charges one operation and enters one level of evaluation. Pair it with
    /// [`leave`](Self::leave).
    #[inline]
    pub(crate) fn enter(&self) -> Result<()> {
        self.tick()?;
        if self.track_depth {
            let depth = self.depth.get() + 1;
            if depth > self.max_depth {
                return Err(exceeded(LimitKind::MaxEvalDepth, self.max_depth, depth));
            }
            self.depth.set(depth);
        }
        Ok(())
    }

    /// Charges one operation for a node that has no children (nothing is
    /// entered, so there is nothing to leave).
    #[inline]
    pub(crate) fn enter_leaf(&self) -> Result<()> {
        self.tick()?;
        if self.track_depth && self.depth.get() >= self.max_depth {
            return Err(exceeded(
                LimitKind::MaxEvalDepth,
                self.max_depth,
                self.depth.get() + 1,
            ));
        }
        Ok(())
    }

    /// Whether the evaluation depth is tracked or the values are measured.
    #[inline]
    pub(crate) fn needs_inspection(&self) -> bool {
        self.slow_path
    }

    #[inline(always)]
    pub(crate) fn tick(&self) -> Result<()> {
        let n = self.operations.get() + 1;
        self.operations.set(n);
        if n >= self.check_at.get() {
            return self.tick_slow(n);
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn tick_slow(&self, n: usize) -> Result<()> {
        if n > self.max_operations {
            return Err(exceeded(LimitKind::MaxOperations, self.max_operations, n));
        }
        let mut next = self.max_operations.saturating_add(1);
        if self.has_cancellation {
            self.check_cancelled()?;
            // the next multiple of the interval, plus one
            next = next.min(n + CANCEL_CHECK_INTERVAL - ((n - 1) % CANCEL_CHECK_INTERVAL));
        }
        self.check_at.set(next);
        Ok(())
    }

    #[inline]
    pub(crate) fn leave(&self) {
        if self.track_depth {
            self.depth.set(self.depth.get() - 1);
        }
    }

    /// Charges a call of a function (and gives the cancellation a chance).
    pub(crate) fn function_call(&self) -> Result<()> {
        let n = self.function_calls.get() + 1;
        self.function_calls.set(n);
        if let Some(max) = self.limits.max_function_calls {
            if n > max {
                return Err(exceeded(LimitKind::MaxFunctionCalls, max, n));
            }
        }
        self.check_cancelled()
    }

    pub(crate) fn property_access(&self) -> Result<()> {
        let n = self.property_accesses.get() + 1;
        self.property_accesses.set(n);
        if let Some(max) = self.limits.max_property_accesses {
            if n > max {
                return Err(exceeded(LimitKind::MaxPropertyAccesses, max, n));
            }
        }
        Ok(())
    }

    /// Charges a method call (and gives the cancellation a chance).
    pub(crate) fn method_call(&self) -> Result<()> {
        let n = self.method_calls.get() + 1;
        self.method_calls.set(n);
        if let Some(max) = self.limits.max_method_calls {
            if n > max {
                return Err(exceeded(LimitKind::MaxMethodCalls, max, n));
            }
        }
        self.check_cancelled()
    }

    /// Checks a string about to be built.
    pub(crate) fn check_string_len(&self, len: usize) -> Result<()> {
        match self.limits.max_string_length {
            Some(max) if len > max => Err(exceeded(LimitKind::MaxStringLength, max, len)),
            _ => Ok(()),
        }
    }

    /// Checks an array about to be built.
    pub(crate) fn check_array_len(&self, len: usize) -> Result<()> {
        match self.limits.max_array_size {
            Some(max) if len > max => Err(exceeded(LimitKind::MaxArraySize, max, len)),
            _ => Ok(()),
        }
    }

    /// Checks a range about to be built; `count` is the number of elements.
    /// Returns the range cap in effect so that the caller can pick the error.
    pub(crate) fn range_cap(&self) -> Option<usize> {
        self.limits.max_range_length
    }

    /// Checks (and charges the size of) a value that was just produced.
    pub(crate) fn inspect(&self, value: &Value) -> Result<()> {
        match value {
            Value::String(s) => self.check_string_len(s.len())?,
            Value::Array(a) => self.check_array_len(a.len())?,
            _ => {}
        }
        if self.track_size {
            self.charge_size(value)?;
        }
        Ok(())
    }

    /// Adds the size of `value` to the total, failing when it is exceeded.
    fn charge_size(&self, value: &Value) -> Result<()> {
        self.charge_with(|cap| value.approx_size_capped(cap))
    }

    /// Charges what `measure` returns: the size of a value, walked no further
    /// than the cap it is given.
    fn charge_with(&self, measure: impl FnOnce(usize) -> usize) -> Result<()> {
        let Some(max) = self.limits.max_total_size else {
            return Ok(());
        };
        let total = self.total_size.get();
        let size = measure(max.saturating_sub(total).saturating_add(1));
        let total = total.saturating_add(size);
        self.total_size.set(total);
        if total > max {
            return Err(exceeded(LimitKind::MaxTotalSize, max, total));
        }
        Ok(())
    }

    /// What [`inspect`](Self::inspect) does to a list of `len` integers
    /// (`a..b` and its relatives), without building the list: the same
    /// checks, the same charge, the same error.
    pub(crate) fn inspect_int_list(&self, len: usize) -> Result<()> {
        self.check_array_len(len)?;
        if self.track_size {
            self.charge_with(|cap| int_list_size_capped(len, cap))?;
        }
        Ok(())
    }

    /// Fails when building something of `units` size units would exceed the
    /// total, without charging it (the value is charged once it exists).
    pub(crate) fn precheck_size(&self, units: usize) -> Result<()> {
        if !self.track_size {
            return Ok(());
        }
        match self.limits.max_total_size {
            Some(max) if self.total_size.get().saturating_add(units) > max => Err(exceeded(
                LimitKind::MaxTotalSize,
                max,
                self.total_size.get().saturating_add(units),
            )),
            _ => Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------
// EvalContext
// ---------------------------------------------------------------------------

/// Everything [`Node::evaluate_with`](crate::Node::evaluate_with) needs.
///
/// [`Node::evaluate`](crate::Node::evaluate) builds one with the compatible
/// defaults (the default limits and a policy that allows everything).
///
/// ```
/// use expression_language::{Budget, EvalContext, ExecutionLimits, ExpressionLanguage, Value, Values};
/// use expression_language::policy::AccessPolicy;
///
/// let el = ExpressionLanguage::new();
/// let parsed = el.parse("max(1, 5, 3)", &[], 0).unwrap();
///
/// let limits = ExecutionLimits::untrusted();
/// let budget = Budget::new(&limits);
/// let values = Values::new();
/// let policy = AccessPolicy::allow_all();
/// let ctx = EvalContext {
///     functions: el.functions(),
///     values: &values,
///     budget: &budget,
///     policy: &policy,
/// };
/// assert_eq!(parsed.nodes().evaluate_with(&ctx).unwrap(), Value::Int(5));
/// assert_eq!(budget.function_calls(), 1);
/// ```
#[derive(Clone, Copy)]
pub struct EvalContext<'a> {
    /// The functions expressions may call (and the dialect they follow).
    pub functions: &'a Functions,
    /// The variables.
    pub values: &'a Values,
    /// The counters charged by the evaluation.
    pub budget: &'a Budget<'a>,
    /// What the expression may touch.
    pub policy: &'a AccessPolicy,
}

impl<'a> EvalContext<'a> {
    /// Groups the four parts.
    pub fn new(
        functions: &'a Functions,
        values: &'a Values,
        budget: &'a Budget<'a>,
        policy: &'a AccessPolicy,
    ) -> Self {
        EvalContext {
            functions,
            values,
            budget,
            policy,
        }
    }
}

impl fmt::Debug for EvalContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EvalContext")
            .field("budget", &self.budget)
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------------------
// Value sizes
// ---------------------------------------------------------------------------

/// Size units of one scalar value (and of the header of a string or an array).
const UNIT: usize = 16;

impl Value {
    /// An estimate of the memory a value holds, in "size units" (about one
    /// byte each), used by [`ExecutionLimits::max_total_size`].
    ///
    /// A scalar (and an object handle: objects are shared, not copied) is 16
    /// units, a string is 16 plus its length, and an array is 16 plus, per
    /// element, 16 plus the size of its key (16 for an integer, 16 plus the
    /// length of a string key) plus the size of the element, recursively.
    /// The size of an array is remembered (clones of the array share it)
    /// until the array changes, so measuring a big variable again is free.
    ///
    /// ```
    /// use expression_language::Value;
    ///
    /// assert_eq!(Value::Int(1).approx_size(), 16);
    /// assert_eq!(Value::from("abcd").approx_size(), 20);
    /// assert_eq!(Value::list([Value::Int(1)]).approx_size(), 16 + 16 + 16 + 16);
    /// ```
    pub fn approx_size(&self) -> usize {
        self.approx_size_capped(usize::MAX)
    }

    /// Like [`approx_size`](Self::approx_size), but stops walking as soon as
    /// the size reaches `cap`: the result is then at least `cap`. Walks
    /// iteratively, so a deeply nested value cannot overflow the stack, and
    /// does not allocate unless arrays are nested more than a few levels
    /// deep.
    pub(crate) fn approx_size_capped(&self, cap: usize) -> usize {
        match self {
            Value::String(s) => return UNIT + s.len(),
            Value::Array(a) => {
                // measured before, and not changed since: the walk would not stop early either
                if let Some(size) = a.measured_size().filter(|size| *size < cap) {
                    return size;
                }
            }
            _ => return UNIT,
        }
        let mut total = 0usize;
        let mut pending = Pending::new();
        let mut next = Some(self);
        while let Some(value) = next.take().or_else(|| pending.pop()) {
            match value {
                Value::String(s) => total = total.saturating_add(UNIT + s.len()),
                Value::Array(a) => {
                    total = total.saturating_add(UNIT);
                    for (key, child) in a.iter() {
                        total = total.saturating_add(UNIT);
                        if let crate::value::Key::Str(s) = key {
                            total = total.saturating_add(UNIT + s.len());
                        } else {
                            total = total.saturating_add(UNIT);
                        }
                        match child {
                            Value::Array(_) => pending.push(child),
                            Value::String(s) => total = total.saturating_add(UNIT + s.len()),
                            _ => total = total.saturating_add(UNIT),
                        }
                        if total >= cap {
                            return total;
                        }
                    }
                }
                _ => total = total.saturating_add(UNIT),
            }
            if total >= cap {
                return total;
            }
        }
        // the whole value was walked: remember it
        if let Value::Array(a) = self {
            a.remember_size(total);
        }
        total
    }
}

/// The size [`Value::approx_size_capped`] returns for a list of `len`
/// integers: the header, then three units per element until the cap is
/// reached (at least one element is always counted).
pub(crate) fn int_list_size_capped(len: usize, cap: usize) -> usize {
    const ELEMENT: usize = 3 * UNIT;
    if len == 0 {
        return UNIT;
    }
    let counted = cap.saturating_sub(UNIT).div_ceil(ELEMENT).clamp(1, len);
    UNIT.saturating_add(counted.saturating_mul(ELEMENT))
}

/// The arrays still to walk, most recent last: a few inline, the rest on the
/// heap, so that the common shapes of value never allocate.
struct Pending<'v> {
    inline: [Option<&'v Value>; 8],
    inline_len: usize,
    heap: Vec<&'v Value>,
}

impl<'v> Pending<'v> {
    fn new() -> Self {
        Pending {
            inline: [None; 8],
            inline_len: 0,
            heap: Vec::new(),
        }
    }

    fn push(&mut self, value: &'v Value) {
        if self.heap.is_empty() && self.inline_len < self.inline.len() {
            self.inline[self.inline_len] = Some(value);
            self.inline_len += 1;
        } else {
            self.heap.push(value);
        }
    }

    fn pop(&mut self) -> Option<&'v Value> {
        if let Some(value) = self.heap.pop() {
            return Some(value);
        }
        self.inline_len = self.inline_len.checked_sub(1)?;
        self.inline[self.inline_len].take()
    }
}

// ---------------------------------------------------------------------------
// Tree statistics
// ---------------------------------------------------------------------------

/// The number of nodes of a tree and its depth, counted like the parser does
/// (the arguments of a call live one wrapper node deeper, like in Symfony).
pub(crate) fn tree_stats(root: &crate::node::Node) -> (usize, usize) {
    use crate::node::Node;
    let mut nodes = 0usize;
    let mut max_depth = 0usize;
    let mut stack: Vec<(&Node, usize)> = vec![(root, 1)];
    while let Some((node, depth)) = stack.pop() {
        nodes += 1;
        max_depth = max_depth.max(depth);
        match node {
            Node::Function { arguments, .. } => {
                stack.extend(arguments.iter().map(|a| (a, depth + 2)));
            }
            Node::GetAttr(g) => {
                stack.push((&g.node, depth + 1));
                stack.push((&g.attribute, depth + 1));
                stack.extend(g.arguments.iter().map(|a| (a, depth + 2)));
            }
            other => stack.extend(other.children().into_iter().map(|c| (c, depth + 1))),
        }
    }
    (nodes, max_depth)
}

/// Checks a tree that was not built by the parser (a [`ParsedExpression`]
/// handed to the evaluator, a deserialized tree) against the tree limits.
///
/// [`ParsedExpression`]: crate::ParsedExpression
pub(crate) fn check_tree(root: &crate::node::Node, limits: &ExecutionLimits) -> Result<()> {
    if limits.max_ast_depth.is_none() && limits.max_ast_nodes.is_none() {
        return Ok(());
    }
    let (nodes, depth) = tree_stats(root);
    let (cap, _) = limits.parse_nesting();
    if depth > cap {
        return Err(exceeded(LimitKind::MaxAstDepth, cap, depth));
    }
    if let Some(max) = limits.max_ast_nodes {
        if nodes > max {
            return Err(exceeded(LimitKind::MaxAstNodes, max, nodes));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::{Array, Key};

    /// `approx_size_capped` as it was before it stopped allocating: a `Vec` as the stack.
    fn naive_size_capped(root: &Value, cap: usize) -> usize {
        let mut total = 0usize;
        let mut stack: Vec<&Value> = vec![root];
        while let Some(value) = stack.pop() {
            match value {
                Value::String(s) => total = total.saturating_add(UNIT + s.len()),
                Value::Array(a) => {
                    total = total.saturating_add(UNIT);
                    for (key, child) in a.iter() {
                        total = total.saturating_add(UNIT);
                        if let Key::Str(s) = key {
                            total = total.saturating_add(UNIT + s.len());
                        } else {
                            total = total.saturating_add(UNIT);
                        }
                        match child {
                            Value::Array(_) => stack.push(child),
                            Value::String(s) => total = total.saturating_add(UNIT + s.len()),
                            _ => total = total.saturating_add(UNIT),
                        }
                        if total >= cap {
                            return total;
                        }
                    }
                }
                _ => total = total.saturating_add(UNIT),
            }
            if total >= cap {
                return total;
            }
        }
        total
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    fn random_value(rng: &mut Rng, depth: u32) -> Value {
        match rng.below(if depth == 0 { 5 } else { 8 }) {
            0 => Value::Null,
            1 => Value::Bool(true),
            2 => Value::Int(rng.next() as i64),
            3 => Value::Float(1.5),
            4 => Value::String("x".repeat(rng.below(40) as usize)),
            _ => {
                let mut a = Array::new();
                // wide arrays of arrays overflow the inline part of the stack
                for _ in 0..rng.below(14) {
                    let child = random_value(rng, depth - 1);
                    if rng.below(3) == 0 {
                        a.insert(Key::Str("k".repeat(rng.below(9) as usize)), child);
                    } else {
                        a.push(child);
                    }
                }
                Value::Array(a)
            }
        }
    }

    #[test]
    fn size_walk_gives_the_same_totals_as_the_stack_walk_it_replaces() {
        let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
        for _ in 0..3_000 {
            let value = random_value(&mut rng, 4);
            let full = naive_size_capped(&value, usize::MAX);
            assert_eq!(value.approx_size_capped(usize::MAX), full);
            assert_eq!(value.approx_size(), full);
            // every cap gets the same overshoot, in the same walk order
            for cap in [
                0,
                1,
                16,
                17,
                64,
                100,
                333,
                full / 2,
                full.saturating_sub(1),
                full,
                full + 1,
            ] {
                assert_eq!(
                    value.approx_size_capped(cap),
                    naive_size_capped(&value, cap),
                    "cap {cap} of {value:?}"
                );
            }
        }
    }

    #[test]
    fn size_walk_survives_deep_and_wide_nesting() {
        // 100,000 levels: the walk must not recurse
        let mut deep = Value::Int(1);
        for _ in 0..100_000 {
            deep = Value::list([deep]);
        }
        // 99,999 arrays holding an array (header, entry, key), and the innermost one holding an integer
        assert_eq!(deep.approx_size(), 99_999 * 48 + 64);
        // 1,000 arrays side by side: more than the inline stack holds
        let wide = Value::list((0..1000).map(|i| Value::list([Value::Int(i), Value::list([])])));
        assert_eq!(wide.approx_size(), naive_size_capped(&wide, usize::MAX));
        // the walk order decides the overshoot of a capped walk
        for cap in (0..2000).step_by(7) {
            assert_eq!(wide.approx_size_capped(cap), naive_size_capped(&wide, cap));
        }
        // dropping `deep` recursively would overflow the stack of a test thread: leak it
        std::mem::forget(deep);
    }

    #[test]
    fn integer_list_size_is_the_size_of_the_list() {
        for len in (0..40).chain([100, 1000]) {
            let list = Value::list((0..len as i64).map(Value::Int));
            for cap in (0..=48 * 41).step_by(5).chain([usize::MAX, usize::MAX - 1]) {
                assert_eq!(
                    int_list_size_capped(len, cap),
                    list.approx_size_capped(cap),
                    "len {len} cap {cap}"
                );
            }
        }
    }
}
