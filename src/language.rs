//! The public entry point: [`ExpressionLanguage`].

use crate::cache::{ArrayCache, ExpressionCache};
use crate::compiler::Compiler;
use crate::constant::Constants;
use crate::deprecation::{default_handler, DeprecationHandler};
use crate::error::{Error, Result};
use crate::expression::{ExpressionSource, ParsedExpression};
use crate::function::{
    builtin_functions, Dialect, ExpressionFunction, ExpressionFunctionProvider, Functions,
};
use crate::lexer::Lexer;
use crate::limits::{
    check_tree, exceeded, Budget, CancellationToken, EvalContext, ExecutionLimits, ExecutionReport,
    LimitKind,
};
use crate::node::Node;
use crate::parser::{Name, Parser};
use crate::policy::AccessPolicy;
use crate::value::{Value, Values};
use std::sync::{Arc, Mutex, OnceLock};

/// Compiles and evaluates expressions.
///
/// ```
/// use expression_language::{ExpressionLanguage, Value, Values};
///
/// let el = ExpressionLanguage::new();
/// assert_eq!(el.evaluate("1 + 2", &Values::new()).unwrap(), Value::Int(3));
///
/// let mut values = Values::new();
/// values.insert("name".into(), "World".into());
/// assert_eq!(
///     el.evaluate("'Hello ' ~ name", &values).unwrap(),
///     Value::String("Hello World".into())
/// );
/// ```
///
/// Functions must be registered before the first call to `evaluate`,
/// `compile`, `parse` or `lint`.
///
/// # Limits and access policy
///
/// By default nothing but the historical caps is limited. To run expressions
/// you do not fully trust, build the instance with
/// [`ExpressionLanguage::builder`], giving it [`ExecutionLimits`] (how much an
/// expression may consume) and an [`AccessPolicy`] (what it may touch):
///
/// ```
/// use expression_language::policy::AccessPolicy;
/// use expression_language::{Error, ExecutionLimits, ExpressionLanguage, LimitKind, Values};
///
/// let el = ExpressionLanguage::builder()
///     .limits(ExecutionLimits::untrusted().with_max_operations(5))
///     .policy(AccessPolicy::deny_all().allow_functions(["min", "max"]))
///     .build()
///     .unwrap();
///
/// assert!(el.evaluate("max(1, 2)", &Values::new()).is_ok());
/// assert!(matches!(
///     el.evaluate("count([1])", &Values::new()),
///     Err(Error::AccessDenied { .. })
/// ));
/// match el.evaluate("1 + 2 + 3 + 4", &Values::new()).unwrap_err() {
///     Error::Limit(e) => assert_eq!(e.limit, LimitKind::MaxOperations),
///     other => panic!("{other:?}"),
/// }
/// ```
///
/// Host-provided functions and [`Object`](crate::Object) implementations are
/// not sandboxed, see the [`limits`](crate::limits) module.
pub struct ExpressionLanguage {
    // shared with the `PreparedExpression`s made by this instance (copy on write)
    pub(crate) functions: Arc<Functions>,
    cache: Arc<dyn ExpressionCache>,
    deprecation_handler: DeprecationHandler,
    constants: Constants,
    pub(crate) limits: Arc<ExecutionLimits>,
    pub(crate) policy: Arc<AccessPolicy>,
    parser: OnceLock<Parser>,
    namespace: OnceLock<String>,
}

impl Default for ExpressionLanguage {
    fn default() -> Self {
        Self::new()
    }
}

impl ExpressionLanguage {
    /// A new instance with the built-in functions (`constant`, `min`, `max`,
    /// `count`, `enum`), resolving constants in the default [`Constants`].
    ///
    /// `constant()` and `enum()` are deprecated: register a
    /// [`ConstantFunctionProvider`](crate::constant::ConstantFunctionProvider)
    /// listing the allowed constants instead.
    pub fn new() -> Self {
        Self::with_cache(Arc::new(Mutex::new(ArrayCache::new())))
    }

    /// A new instance whose built-in `constant()` and `enum()` resolve names in `constants`.
    pub fn with_constants(constants: Constants) -> Self {
        Self::with_cache_and_constants(Arc::new(Mutex::new(ArrayCache::new())), constants)
    }

    /// Like [`with_constants`](Self::with_constants), speaking the given [`Dialect`].
    pub fn with_constants_and_dialect(constants: Constants, dialect: Dialect) -> Self {
        let mut el = Self::with_constants(constants);
        el.install_dialect(dialect);
        el
    }

    /// A new instance speaking the given [`Dialect`].
    ///
    /// ```
    /// use expression_language::{Dialect, ExpressionLanguage, Value, Values};
    ///
    /// let php = ExpressionLanguage::with_dialect(Dialect::Php);
    /// let js = ExpressionLanguage::with_dialect(Dialect::Js);
    /// let strict = ExpressionLanguage::with_dialect(Dialect::Strict);
    /// let none = Values::new();
    /// assert_eq!(php.evaluate("'5' + 3", &none), Ok(Value::Int(8)));
    /// assert_eq!(js.evaluate("'5' + 3", &none), Ok(Value::from("53")));
    /// assert!(strict.evaluate("'5' + 3", &none).is_err());
    /// // the explicit way
    /// assert_eq!(strict.evaluate("int('5') + 3", &none), Ok(Value::Int(8)));
    /// ```
    pub fn with_dialect(dialect: Dialect) -> Self {
        let mut el = Self::new();
        el.install_dialect(dialect);
        el
    }

    /// Switches the registry to `dialect` and (re)registers the built-ins of
    /// that dialect: `now` and `isset` exist in [`Dialect::Js`] only, and
    /// [`Dialect::Strict`] has its own set (`len`, `str`, `int`, `float`,
    /// `intdiv`, `floor`, `ceil`, `round` and no `constant()` / `enum()`).
    fn install_dialect(&mut self, dialect: Dialect) {
        if self.functions.dialect() == dialect {
            return;
        }
        let functions = Arc::make_mut(&mut self.functions);
        // the built-ins of the dialect that goes away
        for function in builtin_functions(&self.constants, functions.dialect()) {
            functions.shift_remove(function.name());
        }
        functions.set_dialect(dialect);
        for (index, function) in builtin_functions(&self.constants, dialect)
            .into_iter()
            .enumerate()
        {
            functions.shift_insert(index, function.name().to_owned(), function);
        }
    }

    /// Changes the dialect (before the first parse).
    pub fn set_dialect(&mut self, dialect: Dialect) -> Result<()> {
        if self.parser.get().is_some() {
            return Err(Error::Logic(
                "The dialect cannot be changed after calling evaluate(), compile() or parse()."
                    .into(),
            ));
        }
        self.install_dialect(dialect);
        Ok(())
    }

    /// The dialect in use.
    pub fn dialect(&self) -> Dialect {
        self.functions.dialect()
    }

    /// A new instance storing parsed expressions in `cache`.
    pub fn with_cache(cache: Arc<dyn ExpressionCache>) -> Self {
        Self::with_cache_and_constants(cache, Constants::new())
    }

    /// A new instance storing parsed expressions in `cache`, resolving constants in `constants`.
    pub fn with_cache_and_constants(cache: Arc<dyn ExpressionCache>, constants: Constants) -> Self {
        let mut el = ExpressionLanguage {
            functions: Arc::new(Functions::new()),
            cache,
            deprecation_handler: default_handler(),
            constants,
            limits: Arc::new(ExecutionLimits::default()),
            policy: Arc::new(AccessPolicy::allow_all()),
            parser: OnceLock::new(),
            namespace: OnceLock::new(),
        };
        for function in builtin_functions(&el.constants, Dialect::Php) {
            Arc::make_mut(&mut el.functions).insert(function.name().to_owned(), function);
        }
        el
    }

    /// A new instance with the given function providers registered.
    pub fn with_providers(providers: &[&dyn ExpressionFunctionProvider]) -> Result<Self> {
        let mut el = Self::new();
        for p in providers {
            el.register_provider(*p)?;
        }
        Ok(el)
    }

    /// Compiles an expression to PHP source (see [`Compiler`]), or to
    /// JavaScript in the [`Dialect::Js`] dialect. The [`Dialect::Strict`]
    /// dialect has no compiled form: it fails with [`Error::Logic`].
    ///
    /// ```
    /// use expression_language::{Dialect, Error, ExpressionLanguage};
    ///
    /// let strict = ExpressionLanguage::with_dialect(Dialect::Strict);
    /// assert_eq!(
    ///     strict.compile("1 + 2", &[]),
    ///     Err(Error::Logic("The Strict dialect does not support compile().".into()))
    /// );
    /// ```
    pub fn compile(&self, expression: impl ExpressionSource, names: &[Name]) -> Result<String> {
        if self.functions.dialect() == Dialect::Strict {
            return Err(crate::compiler::strict_compile_error());
        }
        let parsed = self.parse(expression, names, 0)?;
        let mut compiler = Compiler::new(&self.functions);
        compiler.compile(parsed.nodes())?;
        Ok(compiler.source().to_owned())
    }

    /// Starts building an instance with limits, an access policy and more,
    /// see [`ExpressionLanguageBuilder`].
    pub fn builder() -> ExpressionLanguageBuilder {
        ExpressionLanguageBuilder::new()
    }

    /// Evaluates an expression, under the limits and the access policy of
    /// this instance.
    pub fn evaluate(&self, expression: impl ExpressionSource, values: &Values) -> Result<Value> {
        self.evaluate_under(expression, values, &self.limits).0
    }

    /// Like [`evaluate`](Self::evaluate), but another thread can stop the
    /// evaluation by cancelling `token`, which then fails with
    /// [`Error::Cancelled`]. The token is looked at every 64 operations and
    /// right before every function and method call.
    ///
    /// ```
    /// use expression_language::{CancellationToken, Error, ExpressionLanguage, Values};
    ///
    /// let el = ExpressionLanguage::new();
    /// let token = CancellationToken::new();
    /// assert!(el.evaluate_with_cancellation("1 + 1", &Values::new(), &token).is_ok());
    /// token.cancel();
    /// assert_eq!(
    ///     el.evaluate_with_cancellation("1 + 1", &Values::new(), &token),
    ///     Err(Error::Cancelled)
    /// );
    /// ```
    pub fn evaluate_with_cancellation(
        &self,
        expression: impl ExpressionSource,
        values: &Values,
        token: &CancellationToken,
    ) -> Result<Value> {
        let mut limits = ExecutionLimits::clone(&self.limits);
        limits.cancellation = Some(token.clone());
        self.evaluate_under(expression, values, &limits).0
    }

    /// Like [`evaluate`](Self::evaluate), also returning what the evaluation
    /// cost, even when it failed (to see which counter was exhausted). The
    /// report is deterministic: the same expression and values always cost
    /// the same.
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Value, Values};
    ///
    /// let el = ExpressionLanguage::new();
    /// let (result, report) = el.evaluate_with_report("min(1, 2) + 3", &Values::new());
    /// assert_eq!(result.unwrap(), Value::Int(4));
    /// assert_eq!(report.operations, 5);
    /// assert_eq!(report.function_calls, 1);
    /// ```
    pub fn evaluate_with_report(
        &self,
        expression: impl ExpressionSource,
        values: &Values,
    ) -> (Result<Value>, ExecutionReport) {
        self.evaluate_under(expression, values, &self.limits)
    }

    fn evaluate_under(
        &self,
        expression: impl ExpressionSource,
        values: &Values,
        limits: &ExecutionLimits,
    ) -> (Result<Value>, ExecutionReport) {
        let names: Vec<Name> = values.keys().map(|k| Name::new(k.as_str())).collect();
        let parsed = match self.parse(expression, &names, 0) {
            Ok(parsed) => parsed,
            Err(e) => return (Err(e), ExecutionReport::default()),
        };
        self.run(parsed.nodes(), values, limits)
    }

    /// Evaluates a node tree under the limits and the access policy of this
    /// instance. Use it for trees you keep yourself (parsed once, stored,
    /// deserialized...), where [`Node::evaluate`] would apply neither.
    ///
    /// ```
    /// use expression_language::{ExpressionLanguage, Value, Values};
    ///
    /// let el = ExpressionLanguage::new();
    /// let parsed = el.parse("1 + 2", &[], 0).unwrap();
    /// assert_eq!(el.evaluate_nodes(parsed.nodes(), &Values::new()).unwrap(), Value::Int(3));
    /// ```
    pub fn evaluate_nodes(&self, nodes: &Node, values: &Values) -> Result<Value> {
        self.run(nodes, values, &self.limits).0
    }

    /// Evaluates a tree under `limits` and the policy of this instance.
    fn run(
        &self,
        nodes: &Node,
        values: &Values,
        limits: &ExecutionLimits,
    ) -> (Result<Value>, ExecutionReport) {
        let budget = Budget::new(limits);
        let ctx = EvalContext::new(&self.functions, values, &budget, &self.policy);
        let result = nodes.evaluate_with(&ctx);
        (result, budget.report())
    }

    /// The limits in force.
    pub fn limits(&self) -> &ExecutionLimits {
        &self.limits
    }

    /// The access policy in force.
    pub fn policy(&self) -> &AccessPolicy {
        &self.policy
    }

    /// Replaces the limits (before the first parse: they decide what parsing
    /// accepts).
    pub fn set_limits(&mut self, limits: ExecutionLimits) -> Result<()> {
        if self.parser.get().is_some() {
            return Err(Error::Logic(
                "The limits cannot be changed after calling evaluate(), compile() or parse()."
                    .into(),
            ));
        }
        self.limits = Arc::new(limits);
        Ok(())
    }

    /// Replaces the access policy (before the first parse: it also filters the
    /// functions at parse time).
    pub fn set_policy(&mut self, policy: AccessPolicy) -> Result<()> {
        if self.parser.get().is_some() {
            return Err(Error::Logic(
                "The access policy cannot be changed after calling evaluate(), compile() or parse()."
                    .into(),
            ));
        }
        self.policy = Arc::new(policy);
        Ok(())
    }

    /// Parses an expression. `names` are the variables it may use.
    pub fn parse(
        &self,
        expression: impl ExpressionSource,
        names: &[Name],
        flags: u32,
    ) -> Result<ParsedExpression> {
        if let Some(parsed) = expression.as_parsed() {
            // a tree that did not come out of this parser is checked here
            check_tree(parsed.nodes(), &self.limits)?;
            return Ok(parsed.clone());
        }
        let source = expression.source();
        // before the cache key (a copy of the source) is built
        if let Some(max) = self.limits.max_expression_length {
            if source.len() > max {
                return Err(exceeded(LimitKind::MaxExpressionLength, max, source.len()));
            }
        }

        // like PHP's asort(): the parser sees the names sorted by value
        let mut sorted: Vec<Name> = names.to_vec();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));
        let key_items: Vec<String> = sorted
            .iter()
            .map(|n| match &n.compiled {
                Some(c) => format!("{}:{}", c, n.name),
                None => n.name.clone(),
            })
            .collect();
        let mut key = format!("{}//{}", source, key_items.join("|"));
        if flags != 0 {
            key.push_str(&format!("//{}", flags));
        }
        // The key is an opaque string. Percent-encoding it (PSR-6 reserved
        // characters) is the job of a cache adapter that needs it: doing it
        // here cost 60-80% of a cache-hit `evaluate()` (see benchmarks/RESULTS.md).
        let key = format!("{}|{}", self.cache_namespace(), key);

        if let Some(hit) = self.cache.get(&key) {
            return Ok(hit);
        }
        let nodes = self
            .parser()
            .parse(self.lexer().tokenize(source)?, &sorted, flags)?;
        let parsed = ParsedExpression::new(source, nodes);
        self.cache.set(&key, parsed.clone());
        Ok(parsed)
    }

    /// Validates the syntax of an expression.
    ///
    /// Pass [`IGNORE_UNKNOWN_VARIABLES`](crate::IGNORE_UNKNOWN_VARIABLES) /
    /// [`IGNORE_UNKNOWN_FUNCTIONS`](crate::IGNORE_UNKNOWN_FUNCTIONS) in `flags`
    /// to skip checking dynamic names.
    pub fn lint(
        &self,
        expression: impl ExpressionSource,
        names: &[Name],
        flags: u32,
    ) -> Result<()> {
        if expression.as_parsed().is_some() {
            return Ok(());
        }
        let tokens = self.lexer().tokenize(expression.source())?;
        self.parser().lint(tokens, names, flags)
    }

    /// Registers a function.
    pub fn register<C, E>(
        &mut self,
        name: impl Into<String>,
        compiler: C,
        evaluator: E,
    ) -> Result<()>
    where
        C: Fn(&[String]) -> String + Send + Sync + 'static,
        E: Fn(&Values, &[Value]) -> Result<Value> + Send + Sync + 'static,
    {
        self.add_function(ExpressionFunction::new(name, compiler, evaluator))
    }

    /// Registers an [`ExpressionFunction`].
    pub fn add_function(&mut self, function: ExpressionFunction) -> Result<()> {
        if self.parser.get().is_some() {
            return Err(Error::Logic(
                "Registering functions after calling evaluate(), compile() or parse() is not supported."
                    .into(),
            ));
        }
        Arc::make_mut(&mut self.functions).insert(function.name().to_owned(), function);
        Ok(())
    }

    /// Registers all the functions of a provider.
    pub fn register_provider(&mut self, provider: &dyn ExpressionFunctionProvider) -> Result<()> {
        for function in provider.functions() {
            self.add_function(function)?;
        }
        Ok(())
    }

    /// The cache holding the parsed expressions.
    pub fn cache(&self) -> &Arc<dyn ExpressionCache> {
        &self.cache
    }

    /// The registry the built-in `constant()` and `enum()` resolve names in.
    pub fn constants(&self) -> &Constants {
        &self.constants
    }

    /// The registered functions.
    pub fn functions(&self) -> &Functions {
        &self.functions
    }

    /// Replaces where deprecation notices go (default: stderr, once per message).
    /// Must be called before the first parse.
    pub fn set_deprecation_handler(&mut self, handler: DeprecationHandler) -> Result<()> {
        if self.parser.get().is_some() {
            return Err(Error::Logic(
                "The deprecation handler cannot be changed after calling evaluate(), compile() or parse()."
                    .into(),
            ));
        }
        self.deprecation_handler = handler;
        Ok(())
    }

    /// Everything besides the expression text that changes what parsing
    /// produces: crate version, dialect, the registered functions (their
    /// names and deprecations), the parse-time limits (expression length,
    /// tokens, tree depth and size) and the function rules of the access
    /// policy. The evaluation-only limits are not part of it. It prefixes
    /// every cache key, so a cache
    /// shared between instances never returns a tree built under different
    /// rules.
    ///
    /// Reading the namespace freezes the registration of functions, like the
    /// first parse does.
    pub fn cache_namespace(&self) -> &str {
        let _ = self.parser();
        self.namespace.get_or_init(|| {
            let mut hash = Fnv64::new();
            for (name, function) in self.functions.iter() {
                hash.write(name.as_bytes());
                hash.write(&[0]);
                hash.write(function.deprecation().unwrap_or("").as_bytes());
                hash.write(&[1]);
            }
            hash.write(self.limits.parse_fingerprint().as_bytes());
            hash.write(&[2]);
            hash.write(self.policy.parse_fingerprint().as_bytes());
            format!(
                "el{}:{:?}:{:016x}",
                env!("CARGO_PKG_VERSION"),
                self.functions.dialect(),
                hash.finish()
            )
        })
    }

    fn lexer(&self) -> Lexer {
        Lexer::with_dialect(self.functions.dialect()).limited_by(&self.limits)
    }

    fn parser(&self) -> &Parser {
        self.parser.get_or_init(|| {
            Parser::from_functions(&self.functions, self.deprecation_handler.clone())
                .with_limits(&self.limits)
                .with_policy(&self.policy)
        })
    }
}

/// Builds an [`ExpressionLanguage`] with its dialect, limits, access policy,
/// cache, constants and functions in one go. Get one with
/// [`ExpressionLanguage::builder`].
///
/// Every setting is optional; the defaults are those of
/// [`ExpressionLanguage::new`]. The functions are registered in the order of
/// the calls, after the built-ins of the dialect (so they can override them).
///
/// ```
/// use expression_language::policy::AccessPolicy;
/// use expression_language::providers::StringProvider;
/// use expression_language::{Dialect, ExecutionLimits, ExpressionFunction, ExpressionLanguage, Value, Values};
///
/// let el = ExpressionLanguage::builder()
///     .dialect(Dialect::Js)
///     .limits(ExecutionLimits::untrusted())
///     .policy(AccessPolicy::allow_all().deny_function("exec"))
///     .provider(&StringProvider)
///     .function(ExpressionFunction::simple("answer", |_| Ok(Value::Int(42))))
///     .build()
///     .unwrap();
///
/// assert_eq!(el.evaluate("answer()", &Values::new()).unwrap(), Value::Int(42));
/// assert_eq!(el.evaluate("strtoupper('a')", &Values::new()).unwrap(), Value::from("A"));
/// ```
pub struct ExpressionLanguageBuilder {
    dialect: Dialect,
    limits: ExecutionLimits,
    policy: AccessPolicy,
    cache: Option<Arc<dyn ExpressionCache>>,
    constants: Option<Constants>,
    functions: Vec<ExpressionFunction>,
    deprecation_handler: Option<DeprecationHandler>,
}

impl Default for ExpressionLanguageBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl ExpressionLanguageBuilder {
    /// A builder with the defaults of [`ExpressionLanguage::new`].
    pub fn new() -> Self {
        ExpressionLanguageBuilder {
            dialect: Dialect::Php,
            limits: ExecutionLimits::default(),
            policy: AccessPolicy::allow_all(),
            cache: None,
            constants: None,
            functions: Vec::new(),
            deprecation_handler: None,
        }
    }

    /// The [`Dialect`] to speak (PHP by default).
    #[must_use]
    pub fn dialect(mut self, dialect: Dialect) -> Self {
        self.dialect = dialect;
        self
    }

    /// The [`ExecutionLimits`] (the default profile when not set).
    #[must_use]
    pub fn limits(mut self, limits: ExecutionLimits) -> Self {
        self.limits = limits;
        self
    }

    /// The [`AccessPolicy`] (everything is allowed when not set).
    #[must_use]
    pub fn policy(mut self, policy: AccessPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Where parsed expressions are cached. Without it the instance gets an
    /// [`ArrayCache`] holding [`ExecutionLimits::cache_capacity`] expressions
    /// (1024 when unset).
    #[must_use]
    pub fn cache(mut self, cache: Arc<dyn ExpressionCache>) -> Self {
        self.cache = Some(cache);
        self
    }

    /// The registry the built-in `constant()` and `enum()` resolve names in.
    #[must_use]
    pub fn constants(mut self, constants: Constants) -> Self {
        self.constants = Some(constants);
        self
    }

    /// Registers all the functions of a provider.
    #[must_use]
    pub fn provider(mut self, provider: &dyn ExpressionFunctionProvider) -> Self {
        self.functions.extend(provider.functions());
        self
    }

    /// Registers a function.
    #[must_use]
    pub fn function(mut self, function: ExpressionFunction) -> Self {
        self.functions.push(function);
        self
    }

    /// Where deprecation notices go (stderr, once per message, by default).
    #[must_use]
    pub fn deprecation_handler(mut self, handler: DeprecationHandler) -> Self {
        self.deprecation_handler = Some(handler);
        self
    }

    /// Builds the instance. Fails when `cache_capacity` is 0.
    pub fn build(self) -> Result<ExpressionLanguage> {
        let cache = match self.cache {
            Some(cache) => cache,
            None => Arc::new(Mutex::new(ArrayCache::with_max_items(
                self.limits.cache_capacity.unwrap_or(1024),
            )?)),
        };
        let mut el =
            ExpressionLanguage::with_cache_and_constants(cache, self.constants.unwrap_or_default());
        el.install_dialect(self.dialect);
        if let Some(handler) = self.deprecation_handler {
            el.deprecation_handler = handler;
        }
        el.limits = Arc::new(self.limits);
        el.policy = Arc::new(self.policy);
        for function in self.functions {
            el.add_function(function)?;
        }
        Ok(el)
    }
}

/// FNV-1a, 64 bits: a stable hash (unlike `DefaultHasher`) for cache keys.
struct Fnv64(u64);

impl Fnv64 {
    fn new() -> Self {
        Fnv64(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}
