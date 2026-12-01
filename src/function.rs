//! Functions callable from expressions, and function providers.

use crate::constant::{evaluate_enum_case, resolve_constant, Constants};
use crate::error::{Error, Result};
use crate::ops::{compare, js_number_value, js_to_number};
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
/// `compile()` emitting JavaScript source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Dialect {
    #[default]
    Php,
    Js,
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
/// [`Dialect::Js`] dialect). `constant` and `enum` are deprecated in favour of a
/// [`ConstantFunctionProvider`](crate::constant::ConstantFunctionProvider).
pub(crate) fn builtin_functions(
    constants: &Constants,
    dialect: Dialect,
) -> Vec<ExpressionFunction> {
    if dialect == Dialect::Js {
        return js_builtin_functions(constants);
    }
    let deprecation = |name: &str| {
        format!(
            "Using the built-in \"{}()\" expression function is deprecated, register a \"ConstantFunctionProvider\" listing the allowed constants instead.",
            name
        )
    };
    vec![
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
    ]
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
