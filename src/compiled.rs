//! `CompiledExpressionLanguage`: decorates an [`ExpressionLanguage`] to
//! evaluate and lint pre-registered expressions without parsing them.
//!
//! # Deviation from Symfony
//!
//! Symfony's `dumpCompiled()` generates a PHP file that the constructor
//! `require`s: the expressions it holds are evaluated by the generated PHP
//! code. Rust cannot load PHP, so:
//!
//! * [`CompiledExpressionLanguage::precompile`] analyzes the expressions once
//!   and returns an in-memory [`CompiledExpressions`] value (the equivalent of
//!   the file). A pre-registered expression is then evaluated by walking its
//!   already-parsed nodes: no lexing, no parsing, no cache lookup.
//! * [`CompiledExpressionLanguage::dump_compiled`] still generates the very
//!   same PHP file text as Symfony (namespace hash, methods, map), so it can
//!   be handed to a PHP runtime; it is also kept in
//!   [`CompiledExpressions::php_code`].
//! * Because the nodes are evaluated with the registered evaluators (not the
//!   compiled PHP code), "an error raised by the compiled code is evaluated
//!   again to report it" does not exist: an evaluation error is the error of
//!   the nodes. A function whose compiler *throws* in PHP is, in Rust, one
//!   whose compiler *fails* (see [`ExpressionFunction::new_fallible`]): the function is called
//!   through its evaluator, like PHP does.

use crate::deprecation::default_handler;
use crate::error::{Error, Result};
use crate::expression::{ExpressionSource, ParsedExpression};
use crate::function::{ExpressionFunction, ExpressionFunctionProvider, Functions};
use crate::lexer::Lexer;
use crate::node::{var_export_string, Node};
use crate::parser::{Name, Parser, Variables, IGNORE_UNKNOWN_VARIABLES};
use crate::prepared::PreparedExpression;
use crate::value::{Key, Value, Values};
use crate::ExpressionLanguage;
use indexmap::{IndexMap, IndexSet};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;

/// What is known about a pre-registered expression: the equivalent of one
/// entry of the array returned by the generated PHP file.
#[derive(Clone, Debug)]
pub struct CompiledExpression {
    method: String,
    variables: Variables,
    uses_functions: bool,
    has_calls: bool,
    nodes: Arc<Node>,
}

impl CompiledExpression {
    /// The generated PHP method, e.g. `ExpressionLanguage0123456789abcdef\CompiledExpressions::e0`.
    pub fn method(&self) -> &str {
        &self.method
    }

    /// The variables the expression reads, sorted by the position where they
    /// are first read without `??` (`None`: `??` guards every read; those come last).
    pub fn variables(&self) -> &Variables {
        &self.variables
    }

    /// Whether the compiled code calls a function through its evaluator.
    pub fn uses_functions(&self) -> bool {
        self.uses_functions
    }

    /// Whether the expression calls a function or a method.
    pub fn has_calls(&self) -> bool {
        self.has_calls
    }

    /// The parsed nodes (variables unchecked).
    pub fn nodes(&self) -> &Node {
        &self.nodes
    }
}

/// The expressions pre-registered by [`CompiledExpressionLanguage::precompile`].
#[derive(Clone, Debug)]
pub struct CompiledExpressions {
    entries: IndexMap<String, CompiledExpression>,
    php_code: String,
}

impl Default for CompiledExpressions {
    fn default() -> Self {
        CompiledExpressions {
            entries: IndexMap::new(),
            php_code: "<?php\n\nreturn [];\n".to_owned(),
        }
    }
}

impl CompiledExpressions {
    /// No expression at all.
    pub fn new() -> Self {
        Self::default()
    }

    /// The entry of an expression.
    pub fn get(&self, expression: &str) -> Option<&CompiledExpression> {
        self.entries.get(expression)
    }

    pub fn contains(&self, expression: &str) -> bool {
        self.entries.contains_key(expression)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The registered expressions, in registration order.
    pub fn expressions(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// The PHP file Symfony's `dumpCompiled()` generates for these expressions.
    pub fn php_code(&self) -> &str {
        &self.php_code
    }
}

/// An [`ExpressionLanguage`] that evaluates and lints pre-registered
/// expressions without parsing them.
///
/// ```
/// use expression_language::compiled::CompiledExpressionLanguage;
/// use expression_language::{ExpressionLanguage, Value, Values};
///
/// let precompiler = CompiledExpressionLanguage::new(ExpressionLanguage::new());
/// let compiled = precompiler.precompile(["a + 1"]);
///
/// let el = CompiledExpressionLanguage::with_compiled(ExpressionLanguage::new(), compiled);
/// let mut values = Values::new();
/// values.insert("a".into(), Value::Int(2));
/// assert_eq!(el.evaluate("a + 1", &values).unwrap(), Value::Int(3));
/// ```
pub struct CompiledExpressionLanguage {
    inner: ExpressionLanguage,
    compiled: CompiledExpressions,
}

impl CompiledExpressionLanguage {
    /// Decorates `inner`, with no pre-registered expression.
    pub fn new(inner: ExpressionLanguage) -> Self {
        Self::with_compiled(inner, CompiledExpressions::new())
    }

    /// Decorates `inner` with the expressions returned by [`precompile`](Self::precompile).
    pub fn with_compiled(inner: ExpressionLanguage, compiled: CompiledExpressions) -> Self {
        CompiledExpressionLanguage { inner, compiled }
    }

    /// Replaces the pre-registered expressions.
    pub fn set_compiled(&mut self, compiled: CompiledExpressions) {
        self.compiled = compiled;
    }

    /// The pre-registered expressions.
    pub fn compiled(&self) -> &CompiledExpressions {
        &self.compiled
    }

    /// The decorated expression language.
    pub fn inner(&self) -> &ExpressionLanguage {
        &self.inner
    }

    /// Gives back the decorated expression language.
    pub fn into_inner(self) -> ExpressionLanguage {
        self.inner
    }

    /// See [`ExpressionLanguage::compile`].
    pub fn compile(&self, expression: impl ExpressionSource, names: &[Name]) -> Result<String> {
        self.inner.compile(expression, names)
    }

    /// Evaluates an expression. A pre-registered expression is evaluated from
    /// its parsed nodes once all the variables it reads are known; when one is
    /// missing, the plain evaluation reports the error the way it always did.
    pub fn evaluate(&self, expression: impl ExpressionSource, values: &Values) -> Result<Value> {
        let Some(compiled) = self.compiled.get(expression.source()) else {
            return self.inner.evaluate(expression, values);
        };

        // the expression was compiled without knowing which variables would be valid:
        // when one is missing, parsing it again reports the error
        for (name, cursor) in &compiled.variables {
            if cursor.is_none() {
                break;
            }
            if !values.contains_key(name) {
                return self.inner.evaluate(expression, values);
            }
        }

        // goes through the instance, so limits and access policy apply
        self.inner.evaluate_nodes(&compiled.nodes, values)
    }

    /// See [`ExpressionLanguage::parse`].
    pub fn parse(
        &self,
        expression: impl ExpressionSource,
        names: &[Name],
        flags: u32,
    ) -> Result<ParsedExpression> {
        self.inner.parse(expression, names, flags)
    }

    /// Validates an expression. A pre-registered expression is checked from
    /// the variables recorded for it, without parsing it.
    pub fn lint(
        &self,
        expression: impl ExpressionSource,
        names: &[Name],
        flags: u32,
    ) -> Result<()> {
        let compiled = if expression.as_parsed().is_some() {
            None
        } else {
            self.compiled.get(expression.source())
        };
        let Some(compiled) = compiled else {
            return self.inner.lint(expression, names, flags);
        };

        if flags & IGNORE_UNKNOWN_VARIABLES != 0 {
            return Ok(());
        }

        // variables are sorted by the position where they're first read without "??",
        // like the parser meets them
        for (name, cursor) in &compiled.variables {
            let Some(cursor) = cursor else {
                return Ok(());
            };
            if !names.iter().any(|n| &n.name == name) {
                let proposals: Vec<String> = names.iter().map(|n| n.name.clone()).collect();
                return Err(Error::syntax(
                    format!("Variable \"{}\" is not valid.", name),
                    *cursor,
                    expression.source(),
                    Some(name),
                    Some(&proposals),
                ));
            }
        }
        Ok(())
    }

    /// Prepares an expression, see [`ExpressionLanguage::prepare`]. A
    /// pre-registered expression is not parsed: its stored nodes are wrapped
    /// and the declared `names` are checked against the variables recorded
    /// for it (as [`lint`](Self::lint) does), so the error for an undeclared
    /// variable is the same. One difference: the stored nodes were built
    /// without knowing the valid names, so `x ?? 1` with `x` undeclared reads
    /// `x` from the values at evaluation (like
    /// [`evaluate`](Self::evaluate) does) instead of being `null` for good.
    ///
    /// ```
    /// use expression_language::compiled::CompiledExpressionLanguage;
    /// use expression_language::{ExpressionLanguage, Name, Value, Values};
    ///
    /// let precompiler = CompiledExpressionLanguage::new(ExpressionLanguage::new());
    /// let compiled = precompiler.precompile(["a + 1"]);
    /// let el = CompiledExpressionLanguage::with_compiled(ExpressionLanguage::new(), compiled);
    ///
    /// let rule = el.prepare("a + 1", &[Name::new("a")]).unwrap();
    /// let values = Values::from_iter([("a".to_owned(), Value::Int(2))]);
    /// assert_eq!(rule.evaluate(&values).unwrap(), Value::Int(3));
    /// assert!(el.prepare("a + 1", &[]).is_err());
    /// ```
    pub fn prepare(
        &self,
        expression: impl ExpressionSource,
        names: &[Name],
    ) -> Result<PreparedExpression> {
        if expression.as_parsed().is_none() {
            if let Some(compiled) = self.compiled.get(expression.source()) {
                self.lint(expression.source(), names, 0)?;
                let parsed =
                    ParsedExpression::from_arc(expression.source(), compiled.nodes.clone());
                return self.inner.prepare(parsed, names);
            }
        }
        self.inner.prepare(expression, names)
    }

    /// See [`ExpressionLanguage::register`].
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
        self.inner.register(name, compiler, evaluator)
    }

    /// See [`ExpressionLanguage::add_function`].
    pub fn add_function(&mut self, function: ExpressionFunction) -> Result<()> {
        self.inner.add_function(function)
    }

    /// See [`ExpressionLanguage::register_provider`].
    pub fn register_provider(&mut self, provider: &dyn ExpressionFunctionProvider) -> Result<()> {
        self.inner.register_provider(provider)
    }

    /// Compiles expressions to the PHP code of a file, like Symfony's `dumpCompiled()`.
    pub fn dump_compiled<I>(&self, expressions: I) -> String
    where
        I: IntoIterator,
        I::Item: ExpressionSource,
    {
        self.precompile(expressions).php_code
    }

    /// Registers expressions so that they are evaluated and linted without
    /// being parsed. The returned value is the in-memory equivalent of the
    /// file generated by `dumpCompiled()`; it also holds that file's code.
    ///
    /// A function whose compiler fails is called through its evaluator. The
    /// expressions that cannot be parsed or compiled are left out.
    pub fn precompile<I>(&self, expressions: I) -> CompiledExpressions
    where
        I: IntoIterator,
        I::Item: ExpressionSource,
    {
        let functions = self.inner.functions();
        // a Strict expression has no compiled form: every one is left out and
        // evaluated by the decorated instance (which applies the Strict parse checks)
        if functions.dialect() == crate::function::Dialect::Strict {
            return CompiledExpressions::default();
        }
        let parser = Parser::from_functions(functions, default_handler());

        let mut methods: Vec<String> = Vec::new();
        let mut map: IndexMap<String, CompiledExpression> = IndexMap::new();

        // placeholders for the parameters of the generated methods, renamed once
        // the variables of each expression are known
        let values_placeholder = format!("values{:016x}", random_u64());
        let functions_placeholder = format!("functions{:016x}", random_u64());

        let mut wrapped = Functions::new();
        for (name, function) in functions.iter() {
            wrapped.insert(
                name.clone(),
                wrap_function(function, &values_placeholder, &functions_placeholder),
            );
        }

        let lexer = Lexer::new();

        for expression in expressions {
            let expression = expression.source().to_owned();
            if map.contains_key(&expression) {
                continue;
            }

            let Ok(tokens) = lexer.tokenize(&expression) else {
                continue;
            };
            let Ok((mut nodes, variables)) =
                parser.parse_with_variables(tokens, &[], IGNORE_UNKNOWN_VARIABLES)
            else {
                continue;
            };

            // uasort(): stable, "null" (guarded by ??) last
            let mut sorted: Vec<(String, Option<usize>)> = variables.into_iter().collect();
            sorted.sort_by_key(|(_, cursor)| cursor.unwrap_or(usize::MAX));
            let variables: Variables = sorted.into_iter().collect();

            let eval_nodes = Arc::new(nodes.clone());

            let mut this_variable: Option<String> = None;
            if variables.contains_key("this") {
                let mut name = "this_".to_owned();
                while variables.contains_key(&name) {
                    name.push('_');
                }
                rename_variable(&mut nodes, "this", &name);
                this_variable = Some(name);
            }

            let mut compiler = crate::compiler::Compiler::new(&wrapped);
            let source = match compiler.compile(&nodes) {
                Ok(_) => compiler.source().to_owned(),
                Err(_) => continue,
            };

            let mut php_variables = php_variables(&source);
            if php_variables.contains("this") {
                continue;
            }

            let uses_functions = php_variables.contains(&functions_placeholder);
            php_variables.shift_remove(&values_placeholder);
            php_variables.shift_remove(&functions_placeholder);

            let mut param = "values".to_owned();
            while php_variables.contains(&param) {
                param.push('_');
            }
            let mut params = format!("array ${}", param);
            let mut source =
                source.replace(&format!("${}", values_placeholder), &format!("${}", param));

            if uses_functions {
                let mut functions_param = "functions".to_owned();
                while php_variables.contains(&functions_param) {
                    functions_param.push('_');
                }
                params.push_str(&format!(", array ${}", functions_param));
                source = source.replace(
                    &format!("${}", functions_placeholder),
                    &format!("${}", functions_param),
                );
            }

            let method = format!("e{}", methods.len());
            let mut code = String::new();
            for name in &php_variables {
                let key = if this_variable.as_deref() == Some(name.as_str()) {
                    "this"
                } else {
                    name.as_str()
                };
                code.push_str(&format!(
                    "            ${} = ${}[{}] ?? null;\n",
                    name,
                    param,
                    var_export_string(key)
                ));
            }
            if !code.is_empty() {
                code.push('\n');
            }

            methods.push(format!(
                "        public static function {}({}): mixed\n        {{\n{}            return {};\n        }}\n",
                method, params, code, source
            ));
            map.insert(
                expression,
                CompiledExpression {
                    method,
                    variables,
                    uses_functions,
                    has_calls: has_calls(&nodes),
                    nodes: eval_nodes,
                },
            );
        }

        if map.is_empty() {
            return CompiledExpressions::default();
        }

        let methods = methods.join("\n");
        let namespace = format!(
            "ExpressionLanguage{}",
            &xxh128_hex(methods.as_bytes())[..16]
        );
        let mut code = format!(
            "<?php\n\n// This file has been auto-generated by the Symfony ExpressionLanguage component.\n\nnamespace {};\n\n",
            namespace
        );
        code.push_str(&format!(
            "if (!\\class_exists(CompiledExpressions::class, false)) {{\n    final class CompiledExpressions\n    {{\n{}    }}\n}}\n\nreturn [\n",
            methods
        ));

        for (expression, entry) in &mut map {
            entry.method = format!("{}\\CompiledExpressions::{}", namespace, entry.method);
            code.push_str(&format!(
                "    {} => [{}, {}, {}, {}],\n",
                export_key(expression),
                var_export_string(&entry.method),
                export_variables(&entry.variables),
                entry.uses_functions,
                entry.has_calls
            ));
        }
        code.push_str("];\n");

        CompiledExpressions {
            entries: map,
            php_code: code,
        }
    }
}

/// A function whose failing compiler is replaced by a call to its evaluator.
fn wrap_function(
    function: &ExpressionFunction,
    values_placeholder: &str,
    functions_placeholder: &str,
) -> ExpressionFunction {
    let original = function.clone();
    let evaluator = function.evaluator().clone();
    let name = function.name().to_owned();
    let values_placeholder = values_placeholder.to_owned();
    let functions_placeholder = functions_placeholder.to_owned();
    ExpressionFunction::new(
        function.name(),
        move |arguments: &[String]| {
            original.try_compile(arguments).unwrap_or_else(|_| {
                format!(
                    "${}[{}]['evaluator'](${}{})",
                    functions_placeholder,
                    var_export_string(&name),
                    values_placeholder,
                    if arguments.is_empty() {
                        String::new()
                    } else {
                        format!(", {}", arguments.join(", "))
                    }
                )
            })
        },
        move |values, arguments| evaluator(values, arguments),
    )
}

fn random_u64() -> u64 {
    RandomState::new().build_hasher().finish()
}

fn rename_variable(node: &mut Node, from: &str, to: &str) {
    match node {
        Node::Name(n) if n == from => *n = to.to_owned(),
        Node::Name(_) | Node::NullCoalescedName(_) | Node::Constant(_) => {}
        Node::Unary { node, .. } => rename_variable(node, from, to),
        Node::Binary { left, right, .. } => {
            rename_variable(left, from, to);
            rename_variable(right, from, to);
        }
        Node::Conditional {
            expr1,
            expr2,
            expr3,
        } => {
            rename_variable(expr1, from, to);
            if let Some(e) = expr2 {
                rename_variable(e, from, to);
            }
            rename_variable(expr3, from, to);
        }
        Node::NullCoalesce { expr1, expr2 } => {
            rename_variable(expr1, from, to);
            rename_variable(expr2, from, to);
        }
        Node::GetAttr(g) => {
            rename_variable(&mut g.node, from, to);
            rename_variable(&mut g.attribute, from, to);
            for a in &mut g.arguments {
                rename_variable(a, from, to);
            }
        }
        Node::Function { arguments, .. } => {
            for a in arguments {
                rename_variable(a, from, to);
            }
        }
        Node::Array(a) => {
            for (k, v) in &mut a.pairs {
                rename_variable(k, from, to);
                rename_variable(v, from, to);
            }
        }
    }
}

fn has_calls(node: &Node) -> bool {
    use crate::node::GetAttrType;
    match node {
        Node::Function { .. } => true,
        Node::GetAttr(g) if g.kind == GetAttrType::Method => true,
        other => other.children().into_iter().any(has_calls),
    }
}

/// `var_export($expression, true)` of an array key: integer-like strings are
/// integer keys in PHP.
fn export_key(expression: &str) -> String {
    match Key::from_str(expression) {
        Key::Int(i) => i.to_string(),
        Key::Str(_) => var_export_string(expression),
    }
}

fn export_variables(variables: &Variables) -> String {
    let items: Vec<String> = variables
        .iter()
        .map(|(name, cursor)| {
            format!(
                "{} => {}",
                var_export_string(name),
                cursor.map_or_else(|| "NULL".to_owned(), |c| c.to_string())
            )
        })
        .collect();
    format!("[{}]", items.join(", "))
}

/// The variables (`T_VARIABLE` tokens) of a PHP expression, without the `$`,
/// in order of appearance. Single-quoted strings are skipped; double-quoted
/// ones only count unescaped `$name` interpolations.
fn php_variables(source: &str) -> IndexSet<String> {
    let bytes = source.as_bytes();
    let mut out = IndexSet::new();
    let is_start = |b: u8| b.is_ascii_alphabetic() || b == b'_' || b >= 0x80;
    let is_part = |b: u8| is_start(b) || b.is_ascii_digit();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == q {
                    quote = None;
                } else if q == b'"' && b == b'$' && i + 1 < bytes.len() && is_start(bytes[i + 1]) {
                    i = read_variable(bytes, i, &is_part, &mut out);
                    continue;
                }
            }
            None => {
                if b == b'\'' || b == b'"' {
                    quote = Some(b);
                } else if b == b'$' && i + 1 < bytes.len() && is_start(bytes[i + 1]) {
                    i = read_variable(bytes, i, &is_part, &mut out);
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn read_variable(
    bytes: &[u8],
    dollar: usize,
    is_part: &dyn Fn(u8) -> bool,
    out: &mut IndexSet<String>,
) -> usize {
    let start = dollar + 1;
    let mut end = start;
    while end < bytes.len() && is_part(bytes[end]) {
        end += 1;
    }
    out.insert(String::from_utf8_lossy(&bytes[start..end]).into_owned());
    end
}

/// `hash('xxh128', $data)`.
fn xxh128_hex(data: &[u8]) -> String {
    format!("{:032x}", xxh3::hash128(data))
}

/// XXH3, 128 bits, seed 0 and default secret (PHP's `xxh128`).
mod xxh3 {
    const SECRET: [u8; 192] = [
        0xb8, 0xfe, 0x6c, 0x39, 0x23, 0xa4, 0x4b, 0xbe, 0x7c, 0x01, 0x81, 0x2c, 0xf7, 0x21, 0xad,
        0x1c, 0xde, 0xd4, 0x6d, 0xe9, 0x83, 0x90, 0x97, 0xdb, 0x72, 0x40, 0xa4, 0xa4, 0xb7, 0xb3,
        0x67, 0x1f, 0xcb, 0x79, 0xe6, 0x4e, 0xcc, 0xc0, 0xe5, 0x78, 0x82, 0x5a, 0xd0, 0x7d, 0xcc,
        0xff, 0x72, 0x21, 0xb8, 0x08, 0x46, 0x74, 0xf7, 0x43, 0x24, 0x8e, 0xe0, 0x35, 0x90, 0xe6,
        0x81, 0x3a, 0x26, 0x4c, 0x3c, 0x28, 0x52, 0xbb, 0x91, 0xc3, 0x00, 0xcb, 0x88, 0xd0, 0x65,
        0x8b, 0x1b, 0x53, 0x2e, 0xa3, 0x71, 0x64, 0x48, 0x97, 0xa2, 0x0d, 0xf9, 0x4e, 0x38, 0x19,
        0xef, 0x46, 0xa9, 0xde, 0xac, 0xd8, 0xa8, 0xfa, 0x76, 0x3f, 0xe3, 0x9c, 0x34, 0x3f, 0xf9,
        0xdc, 0xbb, 0xc7, 0xc7, 0x0b, 0x4f, 0x1d, 0x8a, 0x51, 0xe0, 0x4b, 0xcd, 0xb4, 0x59, 0x31,
        0xc8, 0x9f, 0x7e, 0xc9, 0xd9, 0x78, 0x73, 0x64, 0xea, 0xc5, 0xac, 0x83, 0x34, 0xd3, 0xeb,
        0xc3, 0xc5, 0x81, 0xa0, 0xff, 0xfa, 0x13, 0x63, 0xeb, 0x17, 0x0d, 0xdd, 0x51, 0xb7, 0xf0,
        0xda, 0x49, 0xd3, 0x16, 0x55, 0x26, 0x29, 0xd4, 0x68, 0x9e, 0x2b, 0x16, 0xbe, 0x58, 0x7d,
        0x47, 0xa1, 0xfc, 0x8f, 0xf8, 0xb8, 0xd1, 0x7a, 0xd0, 0x31, 0xce, 0x45, 0xcb, 0x3a, 0x8f,
        0x95, 0x16, 0x04, 0x28, 0xaf, 0xd7, 0xfb, 0xca, 0xbb, 0x4b, 0x40, 0x7e,
    ];

    const P32_1: u64 = 0x9E3779B1;
    const P32_2: u64 = 0x85EBCA77;
    const P32_3: u64 = 0xC2B2AE3D;
    const P64_1: u64 = 0x9E3779B185EBCA87;
    const P64_2: u64 = 0xC2B2AE3D27D4EB4F;
    const P64_3: u64 = 0x165667B19E3779F9;
    const P64_4: u64 = 0x85EBCA77C2B2AE63;
    const P64_5: u64 = 0x27D4EB2F165667C5;

    fn r64(b: &[u8], o: usize) -> u64 {
        u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
    }

    fn r32(b: &[u8], o: usize) -> u32 {
        u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
    }

    fn mul128(a: u64, b: u64) -> (u64, u64) {
        let p = u128::from(a) * u128::from(b);
        (p as u64, (p >> 64) as u64)
    }

    fn fold(a: u64, b: u64) -> u64 {
        let (lo, hi) = mul128(a, b);
        lo ^ hi
    }

    fn xxh64_avalanche(mut h: u64) -> u64 {
        h ^= h >> 33;
        h = h.wrapping_mul(P64_2);
        h ^= h >> 29;
        h = h.wrapping_mul(P64_3);
        h ^ (h >> 32)
    }

    fn avalanche(mut h: u64) -> u64 {
        h ^= h >> 37;
        h = h.wrapping_mul(0x165667919E3779F9);
        h ^ (h >> 32)
    }

    fn pack(lo: u64, hi: u64) -> u128 {
        u128::from(lo) | (u128::from(hi) << 64)
    }

    fn len_1_to_3(input: &[u8]) -> u128 {
        let (c1, c2, c3) = (input[0], input[input.len() >> 1], input[input.len() - 1]);
        let combined = (u32::from(c1) << 16)
            | (u32::from(c2) << 24)
            | u32::from(c3)
            | ((input.len() as u32) << 8);
        let combined_h = combined.swap_bytes().rotate_left(13);
        let flip_lo = u64::from(r32(&SECRET, 0)) ^ u64::from(r32(&SECRET, 4));
        let flip_hi = u64::from(r32(&SECRET, 8)) ^ u64::from(r32(&SECRET, 12));
        pack(
            xxh64_avalanche(u64::from(combined) ^ flip_lo),
            xxh64_avalanche(u64::from(combined_h) ^ flip_hi),
        )
    }

    fn len_4_to_8(input: &[u8]) -> u128 {
        let lo32 = r32(input, 0);
        let hi32 = r32(input, input.len() - 4);
        let input64 = u64::from(lo32).wrapping_add(u64::from(hi32) << 32);
        let flip = r64(&SECRET, 16) ^ r64(&SECRET, 24);
        let keyed = input64 ^ flip;
        let (mut lo, mut hi) = mul128(keyed, P64_1.wrapping_add((input.len() as u64) << 2));
        hi = hi.wrapping_add(lo << 1);
        lo ^= hi >> 3;
        lo ^= lo >> 35;
        lo = lo.wrapping_mul(0x9FB21C651E98DF25);
        lo ^= lo >> 28;
        hi = avalanche(hi);
        pack(lo, hi)
    }

    fn len_9_to_16(input: &[u8]) -> u128 {
        let flip_lo = r64(&SECRET, 32) ^ r64(&SECRET, 40);
        let flip_hi = r64(&SECRET, 48) ^ r64(&SECRET, 56);
        let input_lo = r64(input, 0);
        let mut input_hi = r64(input, input.len() - 8);
        let (mut mul_lo, mut mul_hi) = mul128(input_lo ^ input_hi ^ flip_lo, P64_1);
        mul_lo = mul_lo.wrapping_add((input.len() as u64 - 1) << 54);
        input_hi ^= flip_hi;
        mul_hi = mul_hi.wrapping_add(
            input_hi.wrapping_add(u64::from(input_hi as u32).wrapping_mul(P32_2 - 1)),
        );
        mul_lo ^= mul_hi.swap_bytes();
        let (res_lo, mut res_hi) = mul128(mul_lo, P64_2);
        res_hi = res_hi.wrapping_add(mul_hi.wrapping_mul(P64_2));
        pack(avalanche(res_lo), avalanche(res_hi))
    }

    fn len_0(_: &[u8]) -> u128 {
        let flip_lo = r64(&SECRET, 64) ^ r64(&SECRET, 72);
        let flip_hi = r64(&SECRET, 80) ^ r64(&SECRET, 88);
        pack(xxh64_avalanche(flip_lo), xxh64_avalanche(flip_hi))
    }

    fn mix16(input: &[u8], io: usize, secret: usize) -> u64 {
        fold(
            r64(input, io) ^ r64(&SECRET, secret),
            r64(input, io + 8) ^ r64(&SECRET, secret + 8),
        )
    }

    fn mix32(lo: &mut u64, hi: &mut u64, input: &[u8], i1: usize, i2: usize, secret: usize) {
        *lo = lo.wrapping_add(mix16(input, i1, secret));
        *lo ^= r64(input, i2).wrapping_add(r64(input, i2 + 8));
        *hi = hi.wrapping_add(mix16(input, i2, secret + 16));
        *hi ^= r64(input, i1).wrapping_add(r64(input, i1 + 8));
    }

    fn finish_mid(len: usize, lo: u64, hi: u64) -> u128 {
        let low = avalanche(lo.wrapping_add(hi));
        let high = 0u64.wrapping_sub(avalanche(
            lo.wrapping_mul(P64_1)
                .wrapping_add(hi.wrapping_mul(P64_4))
                .wrapping_add((len as u64).wrapping_mul(P64_2)),
        ));
        pack(low, high)
    }

    fn len_17_to_128(input: &[u8]) -> u128 {
        let len = input.len();
        let mut lo = (len as u64).wrapping_mul(P64_1);
        let mut hi = 0u64;
        if len > 32 {
            if len > 64 {
                if len > 96 {
                    mix32(&mut lo, &mut hi, input, 48, len - 64, 96);
                }
                mix32(&mut lo, &mut hi, input, 32, len - 48, 64);
            }
            mix32(&mut lo, &mut hi, input, 16, len - 32, 32);
        }
        mix32(&mut lo, &mut hi, input, 0, len - 16, 0);
        finish_mid(len, lo, hi)
    }

    fn len_129_to_240(input: &[u8]) -> u128 {
        let len = input.len();
        let rounds = len / 32;
        let mut lo = (len as u64).wrapping_mul(P64_1);
        let mut hi = 0u64;
        for i in 0..4 {
            mix32(&mut lo, &mut hi, input, 32 * i, 32 * i + 16, 32 * i);
        }
        lo = avalanche(lo);
        hi = avalanche(hi);
        for i in 4..rounds {
            mix32(
                &mut lo,
                &mut hi,
                input,
                32 * i,
                32 * i + 16,
                3 + 32 * (i - 4),
            );
        }
        // last 32 bytes, with a 16 bytes swapped order
        mix32(&mut lo, &mut hi, input, len - 16, len - 32, 136 - 17 - 16);
        finish_mid(len, lo, hi)
    }

    fn accumulate(acc: &mut [u64; 8], input: &[u8], io: usize, secret: usize) {
        for i in 0..8 {
            let data = r64(input, io + 8 * i);
            let key = data ^ r64(&SECRET, secret + 8 * i);
            acc[i ^ 1] = acc[i ^ 1].wrapping_add(data);
            acc[i] = acc[i].wrapping_add((key & 0xFFFF_FFFF).wrapping_mul(key >> 32));
        }
    }

    fn scramble(acc: &mut [u64; 8], secret: usize) {
        for i in 0..8 {
            let mut v = acc[i];
            v ^= v >> 47;
            v ^= r64(&SECRET, secret + 8 * i);
            acc[i] = v.wrapping_mul(P32_1);
        }
    }

    fn merge(acc: &[u64; 8], secret: usize, mut result: u64) -> u64 {
        for i in 0..4 {
            result = result.wrapping_add(fold(
                acc[2 * i] ^ r64(&SECRET, secret + 16 * i),
                acc[2 * i + 1] ^ r64(&SECRET, secret + 16 * i + 8),
            ));
        }
        avalanche(result)
    }

    fn long(input: &[u8]) -> u128 {
        let len = input.len();
        let mut acc = [P32_3, P64_1, P64_2, P64_3, P64_4, P32_2, P64_5, P32_1];
        let stripes_per_block = (SECRET.len() - 64) / 8;
        let block_len = 64 * stripes_per_block;
        let blocks = (len - 1) / block_len;
        for b in 0..blocks {
            for s in 0..stripes_per_block {
                accumulate(&mut acc, input, b * block_len + s * 64, s * 8);
            }
            scramble(&mut acc, SECRET.len() - 64);
        }
        let stripes = ((len - 1) - block_len * blocks) / 64;
        for s in 0..stripes {
            accumulate(&mut acc, input, blocks * block_len + s * 64, s * 8);
        }
        accumulate(&mut acc, input, len - 64, SECRET.len() - 64 - 7);

        let lo = merge(&acc, 11, (len as u64).wrapping_mul(P64_1));
        let hi = merge(
            &acc,
            SECRET.len() - 64 - 11,
            !(len as u64).wrapping_mul(P64_2),
        );
        pack(lo, hi)
    }

    pub fn hash128(input: &[u8]) -> u128 {
        match input.len() {
            0 => len_0(input),
            1..=3 => len_1_to_3(input),
            4..=8 => len_4_to_8(input),
            9..=16 => len_9_to_16(input),
            17..=128 => len_17_to_128(input),
            129..=240 => len_129_to_240(input),
            _ => long(input),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xxh128_matches_php() {
        // hash('xxh128', ...) computed with PHP 8.5
        assert_eq!(xxh128_hex(b"abc"), "06b05ab6733a618578af5f94892f3950");
    }
}
