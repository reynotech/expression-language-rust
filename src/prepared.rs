//! [`PreparedExpression`]: an expression parsed once, evaluated many times.
//!
//! [`ExpressionLanguage::evaluate`] is convenient but does work on every call
//! that has nothing to do with the expression itself: it builds the list of
//! variable names from the values, builds the cache key (the source, the
//! sorted names, the namespace, percent-encoded) and looks the parsed
//! expression up in the cache. When the same expression runs against many
//! records, [`ExpressionLanguage::prepare`] does all of that once:
//!
//! ```
//! use expression_language::{ExpressionLanguage, Name, Value, Values};
//!
//! let el = ExpressionLanguage::new();
//! let rule = el
//!     .prepare("price * quantity > 100", &[Name::new("price"), Name::new("quantity")])
//!     .unwrap();
//!
//! let mut values = Values::new();
//! values.insert("price".into(), Value::Int(30));
//! values.insert("quantity".into(), Value::Int(4));
//! assert_eq!(rule.evaluate(&values).unwrap(), Value::Bool(true));
//! ```
//!
//! A prepared expression reuses the existing pieces: it holds a
//! [`ParsedExpression`] and evaluates its tree exactly like
//! [`ExpressionLanguage::evaluate_nodes`] does, under a snapshot of the
//! functions, the [`ExecutionLimits`], the [`AccessPolicy`] and the
//! [`Dialect`] of the instance that made it. It never touches the parsed
//! expression cache.
//!
//! # Variables
//!
//! [`ExpressionLanguage::evaluate`] declares as variable names the keys of the
//! values it is given, on every call. A prepared expression declares them
//! once, when it is prepared, and validates them then:
//!
//! * a variable the expression reads that is not in `names` is a syntax error
//!   *at prepare time* (`Variable "x" is not valid.`), unless it is only read
//!   with `??` or [`IGNORE_UNKNOWN_VARIABLES`](crate::IGNORE_UNKNOWN_VARIABLES)
//!   is passed to [`prepare_with_flags`](ExpressionLanguage::prepare_with_flags);
//! * a variable that is declared but missing from the values given to
//!   [`evaluate`](PreparedExpression::evaluate) reads as `null`, like
//!   [`ExpressionLanguage::evaluate_nodes`] does (and like a `Name` node
//!   always did): where `evaluate` fails at parse time with `Variable "x" is
//!   not valid.`, the prepared expression goes on with `null`. `x ?? 1` is
//!   `1` either way. In the [`Dialect::Strict`] dialect it is *undefined*,
//!   which is not `null`: reading it is an `Error::Runtime`
//!   (`Undefined variable "x".`) and only `??` looks through it;
//! * extra values that the expression does not read are ignored;
//! * a name declared with [`Name::aliased`] is looked up in the values by its
//!   *compiled* name, exactly as [`ExpressionLanguage::parse`] produces it.
//!
//! So `prepared.evaluate(v)` and `el.evaluate(source, v)` give identical
//! results whenever `names` are the keys of `v` (the case the equivalence
//! tests cover), and also when `v` has more keys than `names` as long as the
//! expression only reads declared ones. A name the expression reads with `??`
//! must be declared, or the `??` is resolved to `null` once and for all at
//! prepare time.
//!
//! # Batches and threads
//!
//! [`evaluate_many`](PreparedExpression::evaluate_many) evaluates a slice of
//! records sequentially and
//! [`evaluate_many_parallel`](PreparedExpression::evaluate_many_parallel)
//! spreads them over scoped threads ([`std::thread::scope`]: no runtime, no
//! extra dependency). Both return one `Result` per record, in order, and a
//! failing record never stops the others. Each record gets its own fresh
//! budget: the limits apply per record, not to the batch.
//!
//! Custom functions, [`Object`](crate::Object) implementations and the
//! [`CancellationToken`] are `Send + Sync` by construction, but they are
//! called from several threads at once in the parallel variant: they must be
//! thread-safe in the sense of not relying on unsynchronised external state.
//! A function that panics unwinds out of
//! [`evaluate_many_parallel`](PreparedExpression::evaluate_many_parallel)
//! (the panic is propagated to the caller once the threads have stopped).

use crate::error::Result;
use crate::expression::{ExpressionSource, ParsedExpression};
use crate::function::{Dialect, Functions};
use crate::limits::{Budget, CancellationToken, EvalContext, ExecutionLimits, ExecutionReport};
use crate::node::Node;
use crate::parser::Name;
use crate::policy::AccessPolicy;
use crate::value::{Value, Values};
use crate::ExpressionLanguage;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Records per unit of work handed to a thread by
/// [`PreparedExpression::evaluate_many_parallel`].
const MAX_CHUNK: usize = 1024;

struct Inner {
    parsed: ParsedExpression,
    names: Box<[Name]>,
    functions: Arc<Functions>,
    limits: Arc<ExecutionLimits>,
    policy: Arc<AccessPolicy>,
}

/// An expression parsed once against a declared set of variable names, ready
/// to be evaluated many times, see the [module documentation](self).
///
/// Cloning is cheap (one `Arc`), and the value is `Send + Sync`: prepare it
/// once, share it between threads.
///
/// ```
/// use expression_language::{ExpressionLanguage, Name, PreparedExpression, Value, Values};
///
/// fn assert_send_sync<T: Send + Sync>() {}
/// assert_send_sync::<PreparedExpression>();
///
/// let el = ExpressionLanguage::new();
/// let rule = el.prepare("n * 2", &[Name::new("n")]).unwrap();
/// let copy = rule.clone();
///
/// let handle = std::thread::spawn(move || {
///     let mut values = Values::new();
///     values.insert("n".into(), Value::Int(21));
///     copy.evaluate(&values)
/// });
/// assert_eq!(handle.join().unwrap().unwrap(), Value::Int(42));
/// ```
#[derive(Clone)]
pub struct PreparedExpression {
    inner: Arc<Inner>,
}

impl fmt::Debug for PreparedExpression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedExpression")
            .field("source", &self.source())
            .field("names", &self.names())
            .field("dialect", &self.dialect())
            .finish_non_exhaustive()
    }
}

impl fmt::Display for PreparedExpression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.inner.parsed, f)
    }
}

impl ExpressionSource for PreparedExpression {
    fn source(&self) -> &str {
        PreparedExpression::source(self)
    }
    fn as_parsed(&self) -> Option<&ParsedExpression> {
        Some(&self.inner.parsed)
    }
}

impl PreparedExpression {
    /// The expression text.
    ///
    /// ```
    /// use expression_language::ExpressionLanguage;
    ///
    /// let rule = ExpressionLanguage::new().prepare("1 + 2", &[]).unwrap();
    /// assert_eq!(rule.source(), "1 + 2");
    /// ```
    pub fn source(&self) -> &str {
        ExpressionSource::source(&self.inner.parsed)
    }

    /// The root of the parsed tree.
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Node};
    ///
    /// let rule = ExpressionLanguage::new().prepare("1", &[]).unwrap();
    /// assert!(matches!(rule.nodes(), Node::Constant(_)));
    /// ```
    pub fn nodes(&self) -> &Node {
        self.inner.parsed.nodes()
    }

    /// The parsed expression this one wraps (a cheap clone away from being
    /// passed to [`ExpressionLanguage::evaluate`] or serialized).
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Value, Values};
    ///
    /// let el = ExpressionLanguage::new();
    /// let rule = el.prepare("1 + 2", &[]).unwrap();
    /// assert_eq!(el.evaluate(rule.parsed().clone(), &Values::new()).unwrap(), Value::Int(3));
    /// ```
    pub fn parsed(&self) -> &ParsedExpression {
        &self.inner.parsed
    }

    /// The variable names declared when the expression was prepared.
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Name};
    ///
    /// let rule = ExpressionLanguage::new().prepare("a + b", &[Name::new("a"), Name::new("b")]).unwrap();
    /// let names: Vec<&str> = rule.names().iter().map(|n| n.name.as_str()).collect();
    /// assert_eq!(names, ["a", "b"]);
    /// ```
    pub fn names(&self) -> &[Name] {
        &self.inner.names
    }

    /// The dialect the expression was parsed and is evaluated in.
    ///
    /// ```
    /// use expression_language::{Dialect, ExpressionLanguage};
    ///
    /// let rule = ExpressionLanguage::with_dialect(Dialect::Js).prepare("1", &[]).unwrap();
    /// assert_eq!(rule.dialect(), Dialect::Js);
    /// ```
    pub fn dialect(&self) -> Dialect {
        self.inner.functions.dialect()
    }

    /// The limits every evaluation runs under (those of the instance that
    /// prepared the expression).
    ///
    /// ```
    /// use expression_language::{ExecutionLimits, ExpressionLanguage};
    ///
    /// let el = ExpressionLanguage::builder()
    ///     .limits(ExecutionLimits::untrusted())
    ///     .build()
    ///     .unwrap();
    /// let rule = el.prepare("1", &[]).unwrap();
    /// assert_eq!(rule.limits().max_operations, el.limits().max_operations);
    /// ```
    pub fn limits(&self) -> &ExecutionLimits {
        &self.inner.limits
    }

    /// The access policy every evaluation runs under.
    ///
    /// ```
    /// use expression_language::{AccessPolicy, ExpressionLanguage};
    ///
    /// let el = ExpressionLanguage::builder()
    ///     .policy(AccessPolicy::deny_all())
    ///     .build()
    ///     .unwrap();
    /// assert!(!el.prepare("1", &[]).unwrap().policy().is_function_allowed("min"));
    /// ```
    pub fn policy(&self) -> &AccessPolicy {
        &self.inner.policy
    }

    /// Evaluates the expression, under the limits and the access policy of
    /// the instance that prepared it. Like
    /// [`ExpressionLanguage::evaluate`] it never mutates anything; unlike it,
    /// it does not touch the cache nor build names or keys.
    ///
    /// A declared variable missing from `values` reads as `null`, see the
    /// [module documentation](self).
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Name, Value, Values};
    ///
    /// let el = ExpressionLanguage::new();
    /// let rule = el.prepare("a ?? 'none'", &[Name::new("a")]).unwrap();
    /// assert_eq!(rule.evaluate(&Values::new()).unwrap(), Value::from("none"));
    ///
    /// let mut values = Values::new();
    /// values.insert("a".into(), Value::Int(1));
    /// assert_eq!(rule.evaluate(&values).unwrap(), Value::Int(1));
    /// ```
    pub fn evaluate(&self, values: &Values) -> Result<Value> {
        self.run(values, &self.inner.limits).0
    }

    /// Like [`evaluate`](Self::evaluate), also returning what the evaluation
    /// cost, even when it failed (see [`ExpressionLanguage::evaluate_with_report`]).
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Value, Values};
    ///
    /// let rule = ExpressionLanguage::new().prepare("min(1, 2) + 3", &[]).unwrap();
    /// let (result, report) = rule.evaluate_with_report(&Values::new());
    /// assert_eq!(result.unwrap(), Value::Int(4));
    /// assert_eq!(report.operations, 5);
    /// assert_eq!(report.function_calls, 1);
    /// ```
    pub fn evaluate_with_report(&self, values: &Values) -> (Result<Value>, ExecutionReport) {
        self.run(values, &self.inner.limits)
    }

    /// Like [`evaluate`](Self::evaluate), but another thread can stop the
    /// evaluation by cancelling `token` (see
    /// [`ExpressionLanguage::evaluate_with_cancellation`]), which fails with
    /// [`Error::Cancelled`](crate::Error::Cancelled).
    ///
    /// ```
    /// use expression_language::{CancellationToken, Error, ExpressionLanguage, Values};
    ///
    /// let rule = ExpressionLanguage::new().prepare("1 + 1", &[]).unwrap();
    /// let token = CancellationToken::new();
    /// assert!(rule.evaluate_with_cancellation(&Values::new(), &token).is_ok());
    /// token.cancel();
    /// assert_eq!(rule.evaluate_with_cancellation(&Values::new(), &token), Err(Error::Cancelled));
    /// ```
    pub fn evaluate_with_cancellation(
        &self,
        values: &Values,
        token: &CancellationToken,
    ) -> Result<Value> {
        let limits = self.limits_with(token);
        self.run(values, &limits).0
    }

    /// Evaluates each record in turn and returns one result per record, in
    /// the same order. An error in one record does not stop the batch, and
    /// each record gets a fresh budget.
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Name, Value, Values};
    ///
    /// let el = ExpressionLanguage::new();
    /// let rule = el.prepare("10 / n", &[Name::new("n")]).unwrap();
    /// let records: Vec<Values> = [5, 0, 2]
    ///     .into_iter()
    ///     .map(|n| Values::from_iter([("n".to_owned(), Value::Int(n))]))
    ///     .collect();
    ///
    /// let results = rule.evaluate_many(&records);
    /// assert_eq!(results.len(), 3);
    /// assert_eq!(results[0], Ok(Value::Int(2)));
    /// assert!(results[1].is_err()); // division by zero
    /// assert_eq!(results[2], Ok(Value::Int(5)));
    /// ```
    pub fn evaluate_many(&self, records: &[Values]) -> Vec<Result<Value>> {
        records.iter().map(|record| self.evaluate(record)).collect()
    }

    /// [`evaluate_many`](Self::evaluate_many) on `threads` scoped threads.
    ///
    /// The result is exactly that of the sequential version (same length,
    /// same order, same values and errors): the records are handed to the
    /// threads in chunks and the results are put back in order. `threads == 0`
    /// means [`std::thread::available_parallelism`]; fewer threads than that
    /// are used when there are not enough records. Each record has its own
    /// budget, so the limits are per record.
    ///
    /// Custom functions and objects are called concurrently from several
    /// threads, see the [module documentation](self).
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Name, Value, Values};
    ///
    /// let el = ExpressionLanguage::new();
    /// let rule = el.prepare("n * n", &[Name::new("n")]).unwrap();
    /// let records: Vec<Values> = (0..1000)
    ///     .map(|n| Values::from_iter([("n".to_owned(), Value::Int(n))]))
    ///     .collect();
    ///
    /// let results = rule.evaluate_many_parallel(&records, 4);
    /// assert_eq!(results.len(), 1000);
    /// assert_eq!(results[30], Ok(Value::Int(900)));
    /// assert_eq!(results, rule.evaluate_many(&records));
    /// ```
    pub fn evaluate_many_parallel(&self, records: &[Values], threads: usize) -> Vec<Result<Value>> {
        self.many_parallel(records, threads, &self.inner.limits)
    }

    /// [`evaluate_many_parallel`](Self::evaluate_many_parallel) where `token`
    /// stops the whole batch: once it is cancelled, the record being
    /// evaluated by each thread and every record not started yet fail with
    /// [`Error::Cancelled`](crate::Error::Cancelled) (the results already produced are kept).
    ///
    /// ```
    /// use expression_language::{CancellationToken, Error, ExpressionLanguage, Values};
    ///
    /// let rule = ExpressionLanguage::new().prepare("1 + 1", &[]).unwrap();
    /// let token = CancellationToken::new();
    /// token.cancel();
    /// let records = vec![Values::new(); 10];
    /// let results = rule.evaluate_many_parallel_with_cancellation(&records, 2, &token);
    /// assert!(results.iter().all(|r| *r == Err(Error::Cancelled)));
    /// ```
    pub fn evaluate_many_parallel_with_cancellation(
        &self,
        records: &[Values],
        threads: usize,
        token: &CancellationToken,
    ) -> Vec<Result<Value>> {
        let limits = self.limits_with(token);
        self.many_parallel(records, threads, &limits)
    }

    fn limits_with(&self, token: &CancellationToken) -> ExecutionLimits {
        let mut limits = ExecutionLimits::clone(&self.inner.limits);
        limits.cancellation = Some(token.clone());
        limits
    }

    fn run(&self, values: &Values, limits: &ExecutionLimits) -> (Result<Value>, ExecutionReport) {
        let inner = &*self.inner;
        let budget = Budget::new(limits);
        let ctx = EvalContext::new(&inner.functions, values, &budget, &inner.policy);
        let result = inner.parsed.nodes().evaluate_with(&ctx);
        (result, budget.report())
    }

    fn many_parallel(
        &self,
        records: &[Values],
        threads: usize,
        limits: &ExecutionLimits,
    ) -> Vec<Result<Value>> {
        let threads = if threads == 0 {
            std::thread::available_parallelism().map_or(1, |n| n.get())
        } else {
            threads
        };
        let chunk = (records.len() / threads.saturating_mul(8).max(1)).clamp(1, MAX_CHUNK);
        let chunks = records.len().div_ceil(chunk);
        let threads = threads.min(chunks);
        if threads <= 1 {
            return records.iter().map(|r| self.run(r, limits).0).collect();
        }

        // workers take the next chunk from a shared counter (so an uneven
        // record does not leave a thread idle) and the chunks are put back in
        // order at the end
        let next = AtomicUsize::new(0);
        let done: Mutex<Vec<(usize, Vec<Result<Value>>)>> = Mutex::new(Vec::with_capacity(chunks));
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= chunks {
                            break;
                        }
                        let start = index * chunk;
                        let end = (start + chunk).min(records.len());
                        let results: Vec<Result<Value>> = records[start..end]
                            .iter()
                            .map(|r| self.run(r, limits).0)
                            .collect();
                        mine.push((index, results));
                    }
                    done.lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .extend(mine);
                });
            }
        });
        let mut done = done
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        done.sort_unstable_by_key(|(index, _)| *index);
        let mut out = Vec::with_capacity(records.len());
        for (_, results) in done {
            out.extend(results);
        }
        out
    }
}

impl ExpressionLanguage {
    /// Parses `expression` once, declaring `names` as its variables, and
    /// returns a [`PreparedExpression`] that evaluates it cheaply and
    /// repeatedly under this instance's limits, access policy, functions and
    /// dialect (a snapshot: later changes to the instance do not affect it).
    ///
    /// `expression` may be a string, an [`Expression`](crate::Expression) or an
    /// already parsed [`ParsedExpression`]. The parse goes through the cache
    /// like [`parse`](Self::parse) (once); evaluating never does.
    ///
    /// ```
    /// use expression_language::{Error, ExpressionLanguage, Name, Value, Values};
    ///
    /// let el = ExpressionLanguage::new();
    /// let rule = el.prepare("a * b + c > 10", &[Name::new("a"), Name::new("b"), Name::new("c")]).unwrap();
    /// let values = Values::from_iter([
    ///     ("a".to_owned(), Value::Int(3)),
    ///     ("b".to_owned(), Value::Int(4)),
    ///     ("c".to_owned(), Value::Int(1)),
    /// ]);
    /// assert_eq!(rule.evaluate(&values).unwrap(), Value::Bool(true));
    ///
    /// // an undeclared variable is rejected when preparing, not when evaluating
    /// assert!(matches!(el.prepare("a + z", &[Name::new("a")]), Err(Error::Syntax(_))));
    /// ```
    pub fn prepare(
        &self,
        expression: impl ExpressionSource,
        names: &[Name],
    ) -> Result<PreparedExpression> {
        self.prepare_with_flags(expression, names, 0)
    }

    /// [`prepare`](Self::prepare) with the parser `flags` of
    /// [`parse`](Self::parse) ([`IGNORE_UNKNOWN_VARIABLES`](crate::IGNORE_UNKNOWN_VARIABLES),
    /// [`IGNORE_UNKNOWN_FUNCTIONS`](crate::IGNORE_UNKNOWN_FUNCTIONS)).
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Value, Values, IGNORE_UNKNOWN_VARIABLES};
    ///
    /// let el = ExpressionLanguage::new();
    /// let rule = el.prepare_with_flags("x + 1", &[], IGNORE_UNKNOWN_VARIABLES).unwrap();
    /// let values = Values::from_iter([("x".to_owned(), Value::Int(1))]);
    /// assert_eq!(rule.evaluate(&values).unwrap(), Value::Int(2));
    /// ```
    pub fn prepare_with_flags(
        &self,
        expression: impl ExpressionSource,
        names: &[Name],
        flags: u32,
    ) -> Result<PreparedExpression> {
        let parsed = self.parse(expression, names, flags)?;
        Ok(self.prepared_from(parsed, names))
    }

    /// Wraps an already parsed (and checked) expression.
    pub(crate) fn prepared_from(
        &self,
        parsed: ParsedExpression,
        names: &[Name],
    ) -> PreparedExpression {
        PreparedExpression {
            inner: Arc::new(Inner {
                parsed,
                names: names.into(),
                functions: Arc::clone(&self.functions),
                limits: Arc::clone(&self.limits),
                policy: Arc::clone(&self.policy),
            }),
        }
    }
}

// the guarantee advertised in the documentation, checked at compile time
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PreparedExpression>();
};
