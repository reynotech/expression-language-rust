//! The public entry point: [`ExpressionLanguage`].

use crate::cache::{rawurlencode, ArrayCache, ExpressionCache};
use crate::compiler::Compiler;
use crate::constant::Constants;
use crate::deprecation::{default_handler, DeprecationHandler};
use crate::error::{Error, Result};
use crate::expression::{ExpressionSource, ParsedExpression};
use crate::function::{
    builtin_functions, Dialect, ExpressionFunction, ExpressionFunctionProvider, Functions,
};
use crate::lexer::Lexer;
use crate::parser::{Name, Parser};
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
pub struct ExpressionLanguage {
    functions: Functions,
    cache: Arc<dyn ExpressionCache>,
    deprecation_handler: DeprecationHandler,
    constants: Constants,
    parser: OnceLock<Parser>,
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
    pub fn with_dialect(dialect: Dialect) -> Self {
        let mut el = Self::new();
        el.install_dialect(dialect);
        el
    }

    /// Switches the registry to `dialect` and (re)registers the built-ins of
    /// that dialect (`now` and `isset` exist in [`Dialect::Js`] only).
    fn install_dialect(&mut self, dialect: Dialect) {
        if self.functions.dialect() == dialect {
            return;
        }
        if self.functions.dialect() == Dialect::Js {
            self.functions.shift_remove("now");
            self.functions.shift_remove("isset");
        }
        self.functions.set_dialect(dialect);
        for (index, function) in builtin_functions(&self.constants, dialect)
            .into_iter()
            .enumerate()
        {
            self.functions
                .shift_insert(index, function.name().to_owned(), function);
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
            functions: Functions::new(),
            cache,
            deprecation_handler: default_handler(),
            constants,
            parser: OnceLock::new(),
        };
        for function in builtin_functions(&el.constants, Dialect::Php) {
            el.functions.insert(function.name().to_owned(), function);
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

    /// Compiles an expression to PHP source (see [`Compiler`]).
    pub fn compile(&self, expression: impl ExpressionSource, names: &[Name]) -> Result<String> {
        let parsed = self.parse(expression, names, 0)?;
        let mut compiler = Compiler::new(&self.functions);
        compiler.compile(parsed.nodes())?;
        Ok(compiler.source().to_owned())
    }

    /// Evaluates an expression.
    pub fn evaluate(&self, expression: impl ExpressionSource, values: &Values) -> Result<Value> {
        let names: Vec<Name> = values.keys().map(|k| Name::new(k.as_str())).collect();
        let parsed = self.parse(expression, &names, 0)?;
        parsed.nodes().evaluate(&self.functions, values)
    }

    /// Parses an expression. `names` are the variables it may use.
    pub fn parse(
        &self,
        expression: impl ExpressionSource,
        names: &[Name],
        flags: u32,
    ) -> Result<ParsedExpression> {
        if let Some(parsed) = expression.as_parsed() {
            return Ok(parsed.clone());
        }
        let source = expression.source();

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
        let key = rawurlencode(&key);

        if let Some(hit) = self.cache.get(&key) {
            return Ok(hit);
        }
        let nodes = self.parser().parse(
            Lexer::with_dialect(self.functions.dialect()).tokenize(source)?,
            &sorted,
            flags,
        )?;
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
        let tokens = Lexer::with_dialect(self.functions.dialect()).tokenize(expression.source())?;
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
        self.functions.insert(function.name().to_owned(), function);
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

    fn parser(&self) -> &Parser {
        self.parser.get_or_init(|| {
            Parser::from_functions(&self.functions, self.deprecation_handler.clone())
        })
    }
}
