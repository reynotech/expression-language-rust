//! Functions callable from expressions, and function providers.

use crate::constant::{evaluate_enum_case, resolve_constant, Constants};
use crate::error::{Error, Result};
use crate::ops::{compare, js_number_value, js_to_number};
use crate::schema::Type;
use crate::value::{Value, Values};
use indexmap::IndexMap;
use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

/// Turns the already-compiled arguments into the compiled call.
pub type CompilerFn = Arc<dyn Fn(&[String]) -> String + Send + Sync>;
/// Like [`CompilerFn`], but may fail (Symfony's compilers may throw).
pub type TryCompilerFn = Arc<dyn Fn(&[String]) -> Result<String> + Send + Sync>;
/// Evaluates the call: receives the expression variables and the evaluated arguments.
pub type EvaluatorFn = Arc<dyn Fn(&Values, &[Value]) -> Result<Value> + Send + Sync>;

/// A function registered in an [`ExpressionLanguage`](crate::ExpressionLanguage).
#[derive(Clone)]
pub struct ExpressionFunction {
    name: String,
    compiler: CompilerFn,
    try_compiler: Option<TryCompilerFn>,
    evaluator: EvaluatorFn,
    deprecation: Option<String>,
    signature: Option<Arc<FunctionSignature>>,
}

impl ExpressionFunction {
    pub fn new<C, E>(name: impl Into<String>, compiler: C, evaluator: E) -> Self
    where
        C: Fn(&[String]) -> String + Send + Sync + 'static,
        E: Fn(&Values, &[Value]) -> Result<Value> + Send + Sync + 'static,
    {
        ExpressionFunction {
            name: name.into(),
            compiler: Arc::new(compiler),
            try_compiler: None,
            evaluator: Arc::new(evaluator),
            deprecation: None,
            signature: None,
        }
    }

    /// A function whose compiler can fail, like a Symfony compiler that throws.
    ///
    /// `compile()` propagates the error, and
    /// [`CompiledExpressionLanguage::dump_compiled`](crate::CompiledExpressionLanguage::dump_compiled)
    /// falls back to calling the evaluator. [`compiler`](Self::compiler)
    /// remains available as a lossy view that returns an empty string when
    /// the compilation fails.
    pub fn new_fallible<C, E>(name: impl Into<String>, compiler: C, evaluator: E) -> Self
    where
        C: Fn(&[String]) -> Result<String> + Send + Sync + 'static,
        E: Fn(&Values, &[Value]) -> Result<Value> + Send + Sync + 'static,
    {
        let try_compiler: TryCompilerFn = Arc::new(compiler);
        let lossy = try_compiler.clone();
        ExpressionFunction {
            name: name.into(),
            compiler: Arc::new(move |args| lossy(args).unwrap_or_default()),
            try_compiler: Some(try_compiler),
            evaluator: Arc::new(evaluator),
            deprecation: None,
            signature: None,
        }
    }

    /// Compiles a call, reporting a failing compiler as an error.
    pub fn try_compile(&self, arguments: &[String]) -> Result<String> {
        match &self.try_compiler {
            Some(compile) => compile(arguments),
            None => Ok((self.compiler)(arguments)),
        }
    }

    /// Marks the function as deprecated: parsing an expression that calls it
    /// reports the message.
    pub fn deprecate(mut self, message: impl Into<String>) -> Self {
        self.deprecation = Some(message.into());
        self
    }

    /// The deprecation message, if any.
    pub fn deprecation(&self) -> Option<&str> {
        self.deprecation.as_deref()
    }

    /// A function whose compiled form is the PHP call `\name(args)`
    /// (Symfony's `ExpressionFunction::fromPhp()`), evaluated by `evaluator`
    /// without access to the variables.
    pub fn simple<E>(name: impl Into<String>, evaluator: E) -> Self
    where
        E: Fn(&[Value]) -> Result<Value> + Send + Sync + 'static,
    {
        let name = name.into();
        let php_name = name.clone();
        ExpressionFunction::new(
            name,
            move |args| format!("\\{}({})", php_name, args.join(", ")),
            move |_, args| evaluator(args),
        )
    }

    /// The unrestricted `constant()` function, resolving names in `constants`
    /// (compiled to the PHP call `\\constant(name)`).
    pub fn constant(constants: Constants) -> Self {
        ExpressionFunction::new(
            "constant",
            |args| format!("\\constant({})", args.join(", ")),
            move |_, args| resolve_constant(&constants, args.first()),
        )
    }

    /// The unrestricted `enum()` function, resolving names in `constants`.
    pub fn enum_case(constants: Constants) -> Self {
        ExpressionFunction::new(
            "enum",
            |args| {
                format!(
                    "(static fn ($v) => \\constant($v) instanceof \\UnitEnum ? \\constant($v) : throw new \\Symfony\\Component\\ExpressionLanguage\\Exception\\TypeError(\\sprintf('The string \"%s\" is not the name of a valid enum case.', $v)))({})",
                    args.first().map_or("", String::as_str)
                )
            },
            move |_, args| evaluate_enum_case(&constants, args.first().unwrap_or(&Value::Null)),
        )
    }

    /// Describes the function: shown by editors and tooling.
    ///
    /// ```
    /// use expression_language::{ExpressionFunction, Value};
    ///
    /// let f = ExpressionFunction::simple("answer", |_| Ok(Value::Int(42))).describe("The answer.");
    /// assert_eq!(f.signature().unwrap().description(), Some("The answer."));
    /// ```
    #[must_use]
    pub fn describe(self, description: impl Into<String>) -> Self {
        self.edit_signature(|s| s.description = Some(description.into()))
    }

    /// Declares the next parameter. A function with at least one declared
    /// parameter (or [`no_params`](Self::no_params)) gets its calls checked by
    /// [`ExpressionLanguage::validate`](crate::ExpressionLanguage::validate).
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    /// use expression_language::{ExpressionFunction, Value};
    ///
    /// let f = ExpressionFunction::simple("double", |a| Ok(a[0].clone()))
    ///     .param(Parameter::new("n", Type::Number))
    ///     .returns(Type::Number);
    /// assert_eq!(f.signature().unwrap().parameters().len(), 1);
    /// ```
    #[must_use]
    pub fn param(self, parameter: Parameter) -> Self {
        self.edit_signature(|s| s.parameters.get_or_insert_with(Vec::new).push(parameter))
    }

    /// Declares that the function takes no parameter at all.
    ///
    /// ```
    /// use expression_language::{ExpressionFunction, Value};
    ///
    /// let f = ExpressionFunction::simple("answer", |_| Ok(Value::Int(42))).no_params();
    /// assert!(f.signature().unwrap().parameters().is_empty());
    /// assert!(f.signature().unwrap().has_parameters());
    /// ```
    #[must_use]
    pub fn no_params(self) -> Self {
        self.edit_signature(|s| {
            s.parameters.get_or_insert_with(Vec::new);
        })
    }

    /// Declares the return type.
    ///
    /// ```
    /// use expression_language::schema::Type;
    /// use expression_language::{ExpressionFunction, Value};
    ///
    /// let f = ExpressionFunction::simple("answer", |_| Ok(Value::Int(42))).returns(Type::Integer);
    /// assert_eq!(f.signature().unwrap().return_type(), &Type::Integer);
    /// ```
    #[must_use]
    pub fn returns(self, ty: Type) -> Self {
        self.edit_signature(|s| s.returns = ty)
    }

    /// Adds an example call, as expression source.
    ///
    /// ```
    /// use expression_language::{ExpressionFunction, Value};
    ///
    /// let f = ExpressionFunction::simple("answer", |_| Ok(Value::Int(42))).example("answer()");
    /// assert_eq!(f.signature().unwrap().examples(), ["answer()"]);
    /// ```
    #[must_use]
    pub fn example(self, example: impl Into<String>) -> Self {
        self.edit_signature(|s| s.examples.push(example.into()))
    }

    /// Declares whether the same arguments always give the same result.
    /// Metadata only: it does not change how the function is evaluated.
    ///
    /// ```
    /// use expression_language::{ExpressionFunction, Value};
    ///
    /// let f = ExpressionFunction::simple("answer", |_| Ok(Value::Int(42))).deterministic(true);
    /// assert!(f.signature().unwrap().is_deterministic());
    /// ```
    #[must_use]
    pub fn deterministic(self, value: bool) -> Self {
        self.edit_signature(|s| s.deterministic = value)
    }

    /// Declares whether the result depends on the arguments only (it reads
    /// no variable, clock or host state). Metadata only.
    ///
    /// ```
    /// use expression_language::{ExpressionFunction, Value};
    ///
    /// let f = ExpressionFunction::simple("answer", |_| Ok(Value::Int(42))).pure(true);
    /// assert!(f.signature().unwrap().is_pure());
    /// ```
    #[must_use]
    pub fn pure(self, value: bool) -> Self {
        self.edit_signature(|s| s.pure = value)
    }

    /// Declares whether calling the function changes something outside it.
    /// Metadata only.
    ///
    /// ```
    /// use expression_language::{ExpressionFunction, Value};
    ///
    /// let f = ExpressionFunction::simple("log", |_| Ok(Value::Null)).side_effects(true);
    /// assert!(f.signature().unwrap().has_side_effects());
    /// ```
    #[must_use]
    pub fn side_effects(self, value: bool) -> Self {
        self.edit_signature(|s| s.side_effects = value)
    }

    /// Attaches a whole [`FunctionSignature`], replacing the one built so far.
    ///
    /// ```
    /// use expression_language::function::{FunctionSignature, Parameter};
    /// use expression_language::schema::Type;
    /// use expression_language::{ExpressionFunction, Value};
    ///
    /// let sig = FunctionSignature::new().param(Parameter::new("x", Type::Any));
    /// let f = ExpressionFunction::simple("id", |a| Ok(a[0].clone())).with_signature(sig.clone());
    /// assert_eq!(f.signature(), Some(&sig));
    /// ```
    #[must_use]
    pub fn with_signature(mut self, signature: FunctionSignature) -> Self {
        self.signature = Some(Arc::new(signature));
        self
    }

    /// The metadata of the function, when it has any.
    ///
    /// ```
    /// use expression_language::ExpressionLanguage;
    ///
    /// let el = ExpressionLanguage::new();
    /// let min = el.functions().get("min").unwrap();
    /// assert!(min.signature().unwrap().is_pure());
    /// ```
    pub fn signature(&self) -> Option<&FunctionSignature> {
        self.signature.as_deref()
    }

    fn edit_signature(mut self, edit: impl FnOnce(&mut FunctionSignature)) -> Self {
        let signature = self
            .signature
            .get_or_insert_with(|| Arc::new(FunctionSignature::new()));
        edit(Arc::make_mut(signature));
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn compiler(&self) -> &CompilerFn {
        &self.compiler
    }

    pub fn evaluator(&self) -> &EvaluatorFn {
        &self.evaluator
    }
}

/// A parameter of a function, see [`FunctionSignature`].
///
/// ```
/// use expression_language::function::Parameter;
/// use expression_language::schema::Type;
///
/// let p = Parameter::new("precision", Type::Integer).optional().default_value("0");
/// assert!(p.is_optional());
/// assert_eq!(p.default(), Some("0"));
/// ```
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct Parameter {
    name: String,
    ty: Type,
    optional: bool,
    variadic: bool,
    default: Option<String>,
    description: Option<String>,
}

impl Parameter {
    /// A required parameter.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// let p = Parameter::new("value", Type::String);
    /// assert_eq!((p.name(), p.ty()), ("value", &Type::String));
    /// assert!(!p.is_optional() && !p.is_variadic());
    /// ```
    pub fn new(name: impl Into<String>, ty: Type) -> Self {
        Parameter {
            name: name.into(),
            ty,
            optional: false,
            variadic: false,
            default: None,
            description: None,
        }
    }

    /// Makes the parameter optional.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// assert!(Parameter::new("n", Type::Integer).optional().is_optional());
    /// ```
    #[must_use]
    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// Makes the parameter variadic: it takes zero or more arguments, each of
    /// the parameter's type. It must be the last one.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// assert!(Parameter::new("rest", Type::Any).variadic().is_variadic());
    /// ```
    #[must_use]
    pub fn variadic(mut self) -> Self {
        self.variadic = true;
        self
    }

    /// The default value, as expression source (`"0"`, `"null"`, `"' '"`);
    /// makes the parameter optional.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// let p = Parameter::new("n", Type::Integer).default_value("1");
    /// assert!(p.is_optional());
    /// assert_eq!(p.default(), Some("1"));
    /// ```
    #[must_use]
    pub fn default_value(mut self, source: impl Into<String>) -> Self {
        self.default = Some(source.into());
        self.optional = true;
        self
    }

    /// Describes the parameter.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// let p = Parameter::new("n", Type::Integer).describe("How many.");
    /// assert_eq!(p.description(), Some("How many."));
    /// ```
    #[must_use]
    pub fn describe(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The name.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(Parameter::new("n", Type::Any).name(), "n");
    /// ```
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The accepted type.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(Parameter::new("n", Type::Any).ty(), &Type::Any);
    /// ```
    pub fn ty(&self) -> &Type {
        &self.ty
    }

    /// Whether the argument may be omitted.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// assert!(!Parameter::new("n", Type::Any).is_optional());
    /// ```
    pub fn is_optional(&self) -> bool {
        self.optional
    }

    /// Whether the parameter takes any number of arguments.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// assert!(!Parameter::new("n", Type::Any).is_variadic());
    /// ```
    pub fn is_variadic(&self) -> bool {
        self.variadic
    }

    /// The default value, as expression source.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(Parameter::new("n", Type::Any).default(), None);
    /// ```
    pub fn default(&self) -> Option<&str> {
        self.default.as_deref()
    }

    /// The description.
    ///
    /// ```
    /// use expression_language::function::Parameter;
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(Parameter::new("n", Type::Any).description(), None);
    /// ```
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

/// What is known about a function besides how to run it: its parameters, its
/// return type, examples and a few flags. It is attached to an
/// [`ExpressionFunction`] (see [`ExpressionFunction::param`] and friends) or
/// declared in a [`Schema`](crate::schema::Schema), and is used by
/// [`ExpressionLanguage::validate`](crate::ExpressionLanguage::validate).
///
/// Everything is optional: a signature without parameters declared does not
/// check the arguments, and a missing return type is [`Type::Any`]. The name
/// and the deprecation of a function are those of the
/// [`ExpressionFunction`].
///
/// # Flags
///
/// `deterministic`, `pure` and `side_effects` are *declarations by the host*,
/// recorded for tools such as constant folding; they do not change how a
/// function is evaluated. They all default to `false`, so an undeclared
/// function is never assumed foldable: a call may be folded only when
/// `deterministic && pure && !side_effects`.
///
/// ```
/// use expression_language::function::{FunctionSignature, Parameter};
/// use expression_language::schema::Type;
///
/// let sig = FunctionSignature::new()
///     .describe("Clamps a number into a range.")
///     .param(Parameter::new("value", Type::Number))
///     .param(Parameter::new("min", Type::Number))
///     .param(Parameter::new("max", Type::Number))
///     .returns(Type::Number)
///     .example("clamp(15, 0, 10)")
///     .deterministic(true)
///     .pure(true);
/// assert_eq!(sig.min_arguments(), 3);
/// assert_eq!(sig.max_arguments(), Some(3));
/// assert!(sig.is_foldable());
/// ```
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct FunctionSignature {
    description: Option<String>,
    parameters: Option<Vec<Parameter>>,
    returns: Type,
    examples: Vec<String>,
    deterministic: bool,
    pure: bool,
    side_effects: bool,
}

impl Default for FunctionSignature {
    fn default() -> Self {
        FunctionSignature {
            description: None,
            parameters: None,
            returns: Type::Any,
            examples: Vec::new(),
            deterministic: false,
            pure: false,
            side_effects: false,
        }
    }
}

impl FunctionSignature {
    /// A signature that declares nothing yet.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// let sig = FunctionSignature::new();
    /// assert!(!sig.has_parameters());
    /// assert!(!sig.is_foldable());
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Describes the function.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert_eq!(FunctionSignature::new().describe("x").description(), Some("x"));
    /// ```
    #[must_use]
    pub fn describe(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Declares the next parameter.
    ///
    /// ```
    /// use expression_language::function::{FunctionSignature, Parameter};
    /// use expression_language::schema::Type;
    ///
    /// let sig = FunctionSignature::new().param(Parameter::new("a", Type::Any));
    /// assert_eq!(sig.parameters().len(), 1);
    /// ```
    #[must_use]
    pub fn param(mut self, parameter: Parameter) -> Self {
        self.parameters.get_or_insert_with(Vec::new).push(parameter);
        self
    }

    /// Declares that the function takes no parameter.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert_eq!(FunctionSignature::new().no_params().max_arguments(), Some(0));
    /// ```
    #[must_use]
    pub fn no_params(mut self) -> Self {
        self.parameters.get_or_insert_with(Vec::new);
        self
    }

    /// Declares the return type.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(FunctionSignature::new().returns(Type::String).return_type(), &Type::String);
    /// ```
    #[must_use]
    pub fn returns(mut self, ty: Type) -> Self {
        self.returns = ty;
        self
    }

    /// Adds an example call.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert_eq!(FunctionSignature::new().example("f(1)").examples(), ["f(1)"]);
    /// ```
    #[must_use]
    pub fn example(mut self, example: impl Into<String>) -> Self {
        self.examples.push(example.into());
        self
    }

    /// Sets the `deterministic` flag.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert!(FunctionSignature::new().deterministic(true).is_deterministic());
    /// ```
    #[must_use]
    pub fn deterministic(mut self, value: bool) -> Self {
        self.deterministic = value;
        self
    }

    /// Sets the `pure` flag.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert!(FunctionSignature::new().pure(true).is_pure());
    /// ```
    #[must_use]
    pub fn pure(mut self, value: bool) -> Self {
        self.pure = value;
        self
    }

    /// Sets the `side_effects` flag.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert!(FunctionSignature::new().side_effects(true).has_side_effects());
    /// ```
    #[must_use]
    pub fn side_effects(mut self, value: bool) -> Self {
        self.side_effects = value;
        self
    }

    /// The description.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert_eq!(FunctionSignature::new().description(), None);
    /// ```
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Whether the parameters were declared (possibly none).
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert!(!FunctionSignature::new().has_parameters());
    /// assert!(FunctionSignature::new().no_params().has_parameters());
    /// ```
    pub fn has_parameters(&self) -> bool {
        self.parameters.is_some()
    }

    /// The declared parameters.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert!(FunctionSignature::new().parameters().is_empty());
    /// ```
    pub fn parameters(&self) -> &[Parameter] {
        self.parameters.as_deref().unwrap_or(&[])
    }

    /// The return type ([`Type::Any`] when not declared).
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    /// use expression_language::schema::Type;
    ///
    /// assert_eq!(FunctionSignature::new().return_type(), &Type::Any);
    /// ```
    pub fn return_type(&self) -> &Type {
        &self.returns
    }

    /// The example calls.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert!(FunctionSignature::new().examples().is_empty());
    /// ```
    pub fn examples(&self) -> &[String] {
        &self.examples
    }

    /// The `deterministic` flag.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert!(!FunctionSignature::new().is_deterministic());
    /// ```
    pub fn is_deterministic(&self) -> bool {
        self.deterministic
    }

    /// The `pure` flag.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert!(!FunctionSignature::new().is_pure());
    /// ```
    pub fn is_pure(&self) -> bool {
        self.pure
    }

    /// The `side_effects` flag.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// assert!(!FunctionSignature::new().has_side_effects());
    /// ```
    pub fn has_side_effects(&self) -> bool {
        self.side_effects
    }

    /// `deterministic && pure && !side_effects`: a call with constant
    /// arguments may be replaced by its result.
    ///
    /// ```
    /// use expression_language::function::FunctionSignature;
    ///
    /// let sig = FunctionSignature::new().deterministic(true).pure(true);
    /// assert!(sig.is_foldable());
    /// assert!(!sig.side_effects(true).is_foldable());
    /// ```
    pub fn is_foldable(&self) -> bool {
        self.deterministic && self.pure && !self.side_effects
    }

    /// The fewest arguments a call needs.
    ///
    /// ```
    /// use expression_language::function::{FunctionSignature, Parameter};
    /// use expression_language::schema::Type;
    ///
    /// let sig = FunctionSignature::new()
    ///     .param(Parameter::new("a", Type::Any))
    ///     .param(Parameter::new("b", Type::Any).optional());
    /// assert_eq!(sig.min_arguments(), 1);
    /// ```
    pub fn min_arguments(&self) -> usize {
        self.parameters()
            .iter()
            .filter(|p| !p.optional && !p.variadic)
            .count()
    }

    /// The most arguments a call takes, `None` when a parameter is variadic.
    ///
    /// ```
    /// use expression_language::function::{FunctionSignature, Parameter};
    /// use expression_language::schema::Type;
    ///
    /// let sig = FunctionSignature::new().param(Parameter::new("rest", Type::Any).variadic());
    /// assert_eq!(sig.max_arguments(), None);
    /// ```
    pub fn max_arguments(&self) -> Option<usize> {
        if self.parameters().iter().any(|p| p.variadic) {
            None
        } else {
            Some(self.parameters().len())
        }
    }

    /// The parameter an argument at `index` is checked against: the one at that
    /// position or, past the end, the variadic one.
    ///
    /// ```
    /// use expression_language::function::{FunctionSignature, Parameter};
    /// use expression_language::schema::Type;
    ///
    /// let sig = FunctionSignature::new()
    ///     .param(Parameter::new("a", Type::String))
    ///     .param(Parameter::new("rest", Type::Integer).variadic());
    /// assert_eq!(sig.parameter_for(0).unwrap().name(), "a");
    /// assert_eq!(sig.parameter_for(5).unwrap().name(), "rest");
    /// ```
    pub fn parameter_for(&self, index: usize) -> Option<&Parameter> {
        let parameters = self.parameters();
        parameters
            .get(index)
            .or_else(|| parameters.last().filter(|p| p.variadic))
    }
}

impl fmt::Debug for ExpressionFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExpressionFunction")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// The flavour of expression language to speak.
///
/// [`Dialect::Php`] (the default) is Symfony's: PHP value semantics and
/// `compile()` emitting PHP source. [`Dialect::Js`] follows the TypeScript
/// port (`typescript-expression-language`): JavaScript value semantics and
/// `compile()` emitting JavaScript source. [`Dialect::Strict`] is a dialect
/// for business rules: the syntax of `Php`, but no implicit conversion
/// between kinds (`'5' + 3` is an error, `0 == false` is `false`, only a
/// `bool` is a condition), checked integer arithmetic and no `compile()`; see
/// `docs/strict-dialect.md`.
///
/// The enum is `#[non_exhaustive]`: new dialects may appear in minor versions,
/// so a `match` needs a wildcard arm.
///
/// ```
/// use expression_language::{Dialect, ExpressionLanguage, Values};
///
/// let strict = ExpressionLanguage::with_dialect(Dialect::Strict);
/// assert_eq!(strict.dialect(), Dialect::Strict);
/// assert!(strict.evaluate("'5' + 3", &Values::new()).is_err());
///
/// let name = match strict.dialect() {
///     Dialect::Php => "php",
///     Dialect::Js => "js",
///     Dialect::Strict => "strict",
///     _ => "other",
/// };
/// assert_eq!(name, "strict");
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Dialect {
    #[default]
    Php,
    Js,
    /// Business-rule semantics: no implicit conversions, see the type
    /// documentation.
    Strict,
}

/// Registered functions, in registration order, plus the [`Dialect`] the
/// evaluator and compiler must follow.
#[derive(Clone, Debug, Default)]
pub struct Functions {
    map: IndexMap<String, ExpressionFunction>,
    dialect: Dialect,
}

impl Functions {
    /// An empty PHP-dialect registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty registry for the given dialect.
    pub fn with_dialect(dialect: Dialect) -> Self {
        Functions {
            map: IndexMap::new(),
            dialect,
        }
    }

    /// The dialect evaluation and compilation follow.
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub fn set_dialect(&mut self, dialect: Dialect) {
        self.dialect = dialect;
    }
}

impl std::ops::Deref for Functions {
    type Target = IndexMap<String, ExpressionFunction>;
    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl std::ops::DerefMut for Functions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.map
    }
}

impl FromIterator<(String, ExpressionFunction)> for Functions {
    fn from_iter<T: IntoIterator<Item = (String, ExpressionFunction)>>(iter: T) -> Self {
        Functions {
            map: iter.into_iter().collect(),
            dialect: Dialect::Php,
        }
    }
}

/// A group of functions that can be registered together.
pub trait ExpressionFunctionProvider {
    fn functions(&self) -> Vec<ExpressionFunction>;
}

/// The functions available in every [`ExpressionLanguage`](crate::ExpressionLanguage):
/// `constant`, `min`, `max`, `count` and `enum` (plus `now` and `isset` in the
/// [`Dialect::Js`] dialect; the [`Dialect::Strict`] dialect has `min`, `max`,
/// `count`, `len`, `str`, `int`, `float`, `intdiv`, `floor`, `ceil` and `round`
/// instead). `constant` and `enum` are deprecated in favour of a
/// [`ConstantFunctionProvider`](crate::constant::ConstantFunctionProvider).
pub(crate) fn builtin_functions(
    constants: &Constants,
    dialect: Dialect,
) -> Vec<ExpressionFunction> {
    match dialect {
        Dialect::Js => return with_builtin_signatures(js_builtin_functions(constants), dialect),
        Dialect::Strict => {
            return with_builtin_signatures(crate::strictops::builtin_functions(), dialect)
        }
        _ => {}
    }
    let deprecation = |name: &str| {
        format!(
            "Using the built-in \"{}()\" expression function is deprecated, register a \"ConstantFunctionProvider\" listing the allowed constants instead.",
            name
        )
    };
    let functions = vec![
        ExpressionFunction::constant(constants.clone()).deprecate(deprecation("constant")),
        ExpressionFunction::simple("min", |args| min_max("min", args, Ordering::Less)),
        ExpressionFunction::simple("max", |args| min_max("max", args, Ordering::Greater)),
        ExpressionFunction::simple("count", |args| {
            let recursive = match args {
                [] => {
                    return Err(Error::Type(
                        "count() expects at least 1 argument, 0 given".into(),
                    ))
                }
                [_] => false,
                [_, Value::Int(mode)] => *mode == 1,
                [_, other] => {
                    return Err(Error::Type(format!(
                        "count(): Argument #2 ($mode) must be of type int, {} given",
                        other.zend_type_name()
                    )))
                }
                _ => {
                    return Err(Error::Type(format!(
                        "count() expects at most 2 arguments, {} given",
                        args.len()
                    )))
                }
            };
            match &args[0] {
                Value::Array(a) => Ok(Value::Int(count_array(a, recursive) as i64)),
                other => Err(Error::Type(format!(
                    "count(): Argument #1 ($value) must be of type Countable|array, {} given",
                    other.zend_type_name()
                ))),
            }
        }),
        ExpressionFunction::enum_case(constants.clone()).deprecate(deprecation("enum")),
    ];
    with_builtin_signatures(functions, dialect)
}

/// Attaches the metadata of `signatures::builtin` to the built-ins.
fn with_builtin_signatures(
    functions: Vec<ExpressionFunction>,
    dialect: Dialect,
) -> Vec<ExpressionFunction> {
    functions
        .into_iter()
        .map(
            |function| match crate::signatures::builtin(function.name(), dialect) {
                Some(signature) => function.with_signature(signature),
                None => function,
            },
        )
        .collect()
}

/// PHP's `min()` / `max()`: one array argument, or several values.
fn min_max(name: &str, args: &[Value], wanted: Ordering) -> Result<Value> {
    let items: Vec<&Value> = match args {
        [] => {
            return Err(Error::Type(format!(
                "{}() expects at least 1 argument, 0 given",
                name
            )))
        }
        [Value::Array(a)] => {
            if a.is_empty() {
                return Err(Error::Value(format!(
                    "{}(): Argument #1 ($value) must contain at least one element",
                    name
                )));
            }
            a.values().collect()
        }
        [other] => {
            return Err(Error::Type(format!(
                "{}(): Argument #1 ($value) must be of type array, {} given",
                name,
                other.zend_type_name()
            )))
        }
        many => many.iter().collect(),
    };
    let mut best = items[0];
    for item in &items[1..] {
        if compare(item, best) == Some(wanted) {
            best = item;
        }
    }
    Ok(best.clone())
}

fn count_array(a: &crate::value::Array, recursive: bool) -> usize {
    if !recursive {
        return a.len();
    }
    a.values().fold(a.len(), |n, v| match v {
        Value::Array(inner) if recursive => n + count_array(inner, true),
        _ => n,
    })
}

/// The built-ins of the TypeScript port, in its registration order. Compiled
/// forms are JavaScript calls (`name(args)`), type names in errors are the
/// JavaScript ones (`number`, `boolean`...).
fn js_builtin_functions(constants: &Constants) -> Vec<ExpressionFunction> {
    let deprecation = |name: &str| {
        format!(
            "Using the built-in \"{}()\" expression function is deprecated, register a \"ConstantFunctionProvider\" listing the allowed constants instead.",
            name
        )
    };
    let call = |name: &'static str| move |args: &[String]| format!("{}({})", name, args.join(", "));
    let enum_constants = constants.clone();
    vec![
        ExpressionFunction::new(
            "constant",
            call("constant"),
            {
                let constants = constants.clone();
                move |_, args| resolve_constant(&constants, args.first())
            },
        )
        .deprecate(deprecation("constant")),
        ExpressionFunction::new("min", call("min"), |_, args| js_min_max("min", args, Ordering::Less)),
        ExpressionFunction::new("max", call("max"), |_, args| {
            js_min_max("max", args, Ordering::Greater)
        }),
        ExpressionFunction::new("now", call("now"), |_, _| {
            Ok(Value::Int(crate::clock::now_millis()?))
        }),
        ExpressionFunction::new("count", call("count"), |_, args| {
            let Some(value) = args.first() else {
                return Err(Error::Type(
                    "count(): Argument #1 ($value) must be of type Countable|array, undefined given".into(),
                ));
            };
            let recursive = matches!(args.get(1), Some(Value::Int(1)))
                || matches!(args.get(1), Some(Value::Float(f)) if *f == 1.0);
            match value {
                Value::Array(a) => Ok(Value::Int(count_array(a, recursive) as i64)),
                other => Err(Error::Type(format!(
                    "count(): Argument #1 ($value) must be of type Countable|array, {} given",
                    other.js_type_name()
                ))),
            }
        }),
        ExpressionFunction::new(
            "isset",
            |args| {
                if args.is_empty() {
                    "false".to_owned()
                } else {
                    args.iter()
                        .map(|arg| format!("({} != null)", arg))
                        .collect::<Vec<_>>()
                        .join(" && ")
                }
            },
            |_, args| Ok(Value::Bool(!args.is_empty() && args.iter().all(|v| !v.is_null()))),
        ),
        ExpressionFunction::new(
            "enum",
            |args| {
                format!(
                    "(function(v){{return constant(v)&&typeof constant(v)==='object'&&'name'in constant(v)?constant(v):(function(){{throw new TypeError('The string \"'+v+'\" is not the name of a valid enum case.')}})()}})({})",
                    args.first().map_or("", String::as_str)
                )
            },
            move |_, args| evaluate_enum_case(&enum_constants, args.first().unwrap_or(&Value::Null)),
        )
        .deprecate(deprecation("enum")),
    ]
}

/// `min()` / `max()` of the TypeScript port: one array of values or the
/// values themselves, compared like `Math.min` / `Math.max` (numerically).
fn js_min_max(name: &str, args: &[Value], wanted: Ordering) -> Result<Value> {
    if args.is_empty() {
        return Err(Error::Type(format!(
            "{}() expects at least 1 argument, 0 given",
            name
        )));
    }
    let items: Vec<&Value> = match args {
        [Value::Array(a)] => a.values().collect(),
        many => many.iter().collect(),
    };
    if items.is_empty() {
        return Err(Error::Value(format!(
            "{}(): Argument #1 ($value) must contain at least one element",
            name
        )));
    }
    let mut best = items[0];
    let mut best_number = js_to_number(best);
    for item in &items[1..] {
        let number = js_to_number(item);
        if number.is_nan() || best_number.is_nan() {
            return Ok(Value::Float(f64::NAN));
        }
        if number.partial_cmp(&best_number) == Some(wanted) {
            best = item;
            best_number = number;
        }
    }
    Ok(match best {
        Value::Int(_) | Value::Float(_) => best.clone(),
        other if items.len() == 1 => other.clone(),
        _ => js_number_value(best_number),
    })
}
