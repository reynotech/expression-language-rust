//! Compiles an AST to PHP source, exactly like Symfony's `Compiler`.
//!
//! Rust cannot evaluate the generated code, but the output is useful for
//! debugging, caching or handing expressions to a PHP runtime, and it is what
//! the Symfony test-suite asserts.

use crate::error::{Error, Result};
use crate::function::{Dialect, ExpressionFunction, Functions};
use crate::js;
use crate::node::{addcslashes, GetAttrType, Node};
use crate::ops::float_repr;
use crate::pcre;
use crate::value::{Key, Value};

/// The error of `compile()` in the Strict dialect.
pub(crate) fn strict_compile_error() -> Error {
    Error::Logic("The Strict dialect does not support compile().".into())
}

const GET_ATTR_CLASS: &str = "\\Symfony\\Component\\ExpressionLanguage\\Node\\GetAttrNode";

/// Accumulates generated source.
pub struct Compiler<'a> {
    functions: &'a Functions,
    source: String,
}

impl<'a> Compiler<'a> {
    pub fn new(functions: &'a Functions) -> Self {
        Compiler {
            functions,
            source: String::new(),
        }
    }

    pub fn get_function(&self, name: &str) -> Result<&ExpressionFunction> {
        self.functions
            .get(name)
            .ok_or_else(|| Error::Logic(format!("The function \"{}\" does not exist.", name)))
    }

    /// The source generated so far.
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn reset(&mut self) -> &mut Self {
        self.source.clear();
        self
    }

    pub fn raw(&mut self, s: &str) -> &mut Self {
        self.source.push_str(s);
        self
    }

    /// Compiles a node into the current source. The Strict dialect has no
    /// compiled form: it is an [`Error::Logic`].
    pub fn compile(&mut self, node: &Node) -> Result<&mut Self> {
        if self.functions.dialect() == Dialect::Strict {
            return Err(strict_compile_error());
        }
        compile_node(node, self)?;
        Ok(self)
    }

    /// Compiles a node on its own and returns its source.
    pub fn subcompile(&mut self, node: &Node) -> Result<String> {
        let current = std::mem::take(&mut self.source);
        let result = compile_node(node, self);
        let source = std::mem::replace(&mut self.source, current);
        result.map(|()| source)
    }

    /// The dialect the generated source follows.
    pub fn dialect(&self) -> Dialect {
        self.functions.dialect()
    }

    fn is_js(&self) -> bool {
        self.functions.dialect() == Dialect::Js
    }

    /// A double-quoted string literal (PHP or JavaScript, depending on the dialect).
    pub fn string(&mut self, value: &str) -> &mut Self {
        // PHP also escapes `$`, which would interpolate in a double-quoted string
        let chars: &[u8] = if self.is_js() {
            b"\0\t\"\\"
        } else {
            b"\0\t\"$\\"
        };
        self.source
            .push_str(&format!("\"{}\"", addcslashes(value, chars)));
        self
    }

    /// A literal for a value. With `is_identifier` (JavaScript dialect only),
    /// the value is written raw, like a property or method name.
    pub fn repr_with(&mut self, value: &Value, is_identifier: bool) -> &mut Self {
        if self.is_js() && is_identifier {
            return self.raw(&js::value_to_string(value));
        }
        self.repr(value)
    }

    /// A literal for a value.
    pub fn repr(&mut self, value: &Value) -> &mut Self {
        if self.is_js() {
            return self.repr_js(value);
        }
        match value {
            Value::Int(i) => self.raw(&i.to_string()),
            Value::Float(f) => self.raw(&float_repr(*f)),
            Value::Null | Value::Object(_) => self.raw("null"),
            Value::Bool(b) => self.raw(if *b { "true" } else { "false" }),
            Value::Array(a) => {
                self.raw("[");
                for (i, (k, v)) in a.iter().enumerate() {
                    if i > 0 {
                        self.raw(", ");
                    }
                    match k {
                        Key::Int(n) => self.raw(&n.to_string()),
                        Key::Str(s) => self.string(s),
                    };
                    self.raw(" => ");
                    self.repr(v);
                }
                self.raw("]")
            }
            Value::String(s) => self.string(s),
        }
    }

    /// A JavaScript literal: numbers as `String(number)`, arrays as `[..]`,
    /// hashes as `{"key":value}`.
    fn repr_js(&mut self, value: &Value) -> &mut Self {
        match value {
            Value::Int(i) => self.raw(&i.to_string()),
            Value::Float(f) => self.raw(&js::number_to_string(*f)),
            Value::Null | Value::Object(_) => self.raw("null"),
            Value::Bool(b) => self.raw(if *b { "true" } else { "false" }),
            Value::String(s) => self.string(s),
            Value::Array(a) if a.is_list() => {
                self.raw("[");
                for (i, v) in a.values().enumerate() {
                    if i > 0 {
                        self.raw(", ");
                    }
                    self.repr_js(v);
                }
                self.raw("]")
            }
            Value::Array(a) => {
                self.raw("{");
                let entries = js::object_entries(a.iter().map(|(k, v)| (js::key_to_string(k), v)));
                for (i, (k, v)) in entries.into_iter().enumerate() {
                    if i > 0 {
                        self.raw(", ");
                    }
                    self.string(&k).raw(":");
                    self.repr_js(v);
                }
                self.raw("}")
            }
        }
    }
}

fn binary_function(op: &str) -> Option<&'static str> {
    Some(match op {
        "**" => "pow",
        ".." => "range",
        "in" => "\\in_array",
        "not in" => "!\\in_array",
        "contains" => "str_contains",
        "starts with" => "str_starts_with",
        "ends with" => "str_ends_with",
        _ => return None,
    })
}

fn compile_node(node: &Node, c: &mut Compiler<'_>) -> Result<()> {
    if c.is_js() {
        return compile_node_js(node, c);
    }
    match node {
        Node::Constant(k) => {
            c.repr(&k.value);
        }
        Node::Name(n) => {
            c.raw("$").raw(n);
        }
        Node::NullCoalescedName(n) => {
            c.raw("($").raw(n).raw(" ?? null)");
        }
        Node::Unary { operator, node } => {
            let op = match operator.as_str() {
                "not" | "!" => "!",
                "+" => "+",
                "-" => "-",
                _ => "~",
            };
            c.raw("(").raw(op);
            compile_node(node, c)?;
            c.raw(")");
        }
        Node::Binary {
            operator,
            left,
            right,
        } => compile_binary(operator, left, right, c)?,
        Node::Conditional {
            expr1,
            expr2,
            expr3,
        } => {
            c.raw("((");
            compile_node(expr1, c)?;
            match expr2 {
                None => c.raw(") ?: ("),
                Some(e) => {
                    c.raw(") ? (");
                    compile_node(e, c)?;
                    c.raw(") : (")
                }
            };
            compile_node(expr3, c)?;
            c.raw("))");
        }
        Node::NullCoalesce { expr1, expr2 } => {
            c.raw("((");
            compile_node(expr1, c)?;
            c.raw(") ?? (");
            compile_node(expr2, c)?;
            c.raw("))");
        }
        Node::Function { name, arguments } => {
            let mut args = Vec::with_capacity(arguments.len());
            for a in arguments {
                args.push(c.subcompile(a)?);
            }
            let source = c.get_function(name)?.try_compile(&args)?;
            c.raw(&source);
        }
        Node::GetAttr(g) => {
            let null_safe =
                matches!(&g.attribute, Node::Constant(k) if k.is_null_safe) || g.is_null_safe;
            let attr_name = match &g.attribute {
                Node::Constant(k) => crate::ops::to_php_string(&k.value).unwrap_or_default(),
                _ => String::new(),
            };
            match g.kind {
                GetAttrType::Property => {
                    compile_node(&g.node, c)?;
                    c.raw(if null_safe { "?->" } else { "->" }).raw(&attr_name);
                }
                GetAttrType::Method => {
                    compile_node(&g.node, c)?;
                    c.raw(if null_safe { "?->" } else { "->" })
                        .raw(&attr_name)
                        .raw("(");
                    compile_list(&g.arguments, c)?;
                    c.raw(")");
                }
                GetAttrType::Array => {
                    if null_safe {
                        c.raw(GET_ATTR_CLASS).raw("::convertToArrayAccess(");
                        compile_node(&g.node, c)?;
                        c.raw(", ").string(&g.node.dump()).raw(")?->offsetGet(");
                        compile_node(&g.attribute, c)?;
                        c.raw(")");
                    } else {
                        compile_node(&g.node, c)?;
                        c.raw("[");
                        compile_node(&g.attribute, c)?;
                        c.raw("]");
                    }
                }
            }
        }
        Node::Array(a) => {
            c.raw("[");
            for (i, (k, v)) in a.pairs().iter().enumerate() {
                if i > 0 {
                    c.raw(", ");
                }
                compile_node(k, c)?;
                c.raw(" => ");
                compile_node(v, c)?;
            }
            c.raw("]");
        }
    }
    Ok(())
}

fn js_binary_function(op: &str) -> Option<&'static str> {
    Some(match op {
        "**" => "pow",
        ".." => "range",
        "in" => "inArray",
        "not in" => "notInArray",
        "contains" => "strContains",
        "starts with" => "strStartsWith",
        "ends with" => "strEndsWith",
        _ => return None,
    })
}

const JS_MATCHES: &str = r#"(function (regexp, str) { try { var m = /^\/(.+)\/([a-z]*)$/.exec(regexp); if (m) { return new RegExp(m[1], m[2]).test(str ?? ""); } return new RegExp(regexp).test(str ?? ""); } catch (e) { throw new SyntaxError('Invalid regex passed to "matches".'); } })("#;

/// The JavaScript output, as the TypeScript port's `compile()` methods produce it.
fn compile_node_js(node: &Node, c: &mut Compiler<'_>) -> Result<()> {
    match node {
        Node::Constant(k) => {
            c.repr_with(&k.value, k.is_identifier);
        }
        Node::Name(n) => {
            c.raw(n);
        }
        Node::NullCoalescedName(n) => {
            c.raw(n).raw(" ?? null");
        }
        Node::Unary { operator, node } => {
            let op = match operator.as_str() {
                "not" | "!" => "!",
                "+" => "+",
                "-" => "-",
                _ => "~",
            };
            c.raw("(").raw(op);
            compile_node_js(node, c)?;
            c.raw(")");
        }
        Node::Binary {
            operator,
            left,
            right,
        } => {
            if operator == "matches" {
                match &**right {
                    Node::Constant(k) => {
                        // validates the regexp at compile time
                        let regexp = js::value_to_string(&k.value);
                        if let Some(error) = js::regexp_error(&regexp) {
                            return Err(Error::syntax_simple(format!(
                                "Regexp \"{}\" passed to \"matches\" is not valid.[{}]",
                                regexp, error
                            )));
                        }
                    }
                    Node::Binary { operator, .. } if operator != "~" => {
                        return Err(Error::syntax_simple(
                            "The regex passed to \"matches\" must be a string.",
                        ));
                    }
                    _ => {}
                }
                c.raw(JS_MATCHES);
                compile_node_js(right, c)?;
                c.raw(", ");
                compile_node_js(left, c)?;
                c.raw(")");
            } else if let Some(function) = js_binary_function(operator) {
                c.raw(function).raw("(");
                compile_node_js(left, c)?;
                c.raw(", ");
                compile_node_js(right, c)?;
                c.raw(")");
            } else {
                let op = match operator.as_str() {
                    "~" => ".",
                    "and" => "&&",
                    "or" => "||",
                    other => other,
                };
                c.raw("(");
                compile_node_js(left, c)?;
                c.raw(" ").raw(op).raw(" ");
                compile_node_js(right, c)?;
                c.raw(")");
            }
        }
        Node::Conditional {
            expr1,
            expr2,
            expr3,
        } => {
            c.raw("((");
            compile_node_js(expr1, c)?;
            c.raw(") ? (");
            // `a ?: b` is parsed as `a ? a : b`
            compile_node_js(expr2.as_deref().unwrap_or(expr1), c)?;
            c.raw(") : (");
            compile_node_js(expr3, c)?;
            c.raw("))");
        }
        Node::NullCoalesce { expr1, expr2 } => {
            c.raw("((");
            compile_node_js(expr1, c)?;
            c.raw(") ?? (");
            compile_node_js(expr2, c)?;
            c.raw("))");
        }
        Node::Function { name, arguments } => {
            let mut args = Vec::with_capacity(arguments.len());
            for a in arguments {
                args.push(c.subcompile(a)?);
            }
            let source = c.get_function(name)?.try_compile(&args)?;
            // `ExpressionFunction::simple` builds the PHP call `\name(args)`;
            // in JavaScript it is the plain `name(args)`
            match source.strip_prefix('\\') {
                Some(call) if call.starts_with(&format!("{}(", name)) => c.raw(call),
                _ => c.raw(&source),
            };
        }
        Node::GetAttr(g) => {
            let null_safe =
                matches!(&g.attribute, Node::Constant(k) if k.is_null_safe) || g.is_null_safe;
            // inside "??", a missing or scalar link must not throw
            let optional = null_safe || g.is_null_coalesce;
            let attr_name = match &g.attribute {
                Node::Constant(k) => js::value_to_string(&k.value),
                _ => "undefined".to_owned(),
            };
            match g.kind {
                GetAttrType::Property => {
                    compile_node_js(&g.node, c)?;
                    c.raw(if optional { "?." } else { "." }).raw(&attr_name);
                }
                GetAttrType::Method => {
                    compile_node_js(&g.node, c)?;
                    c.raw(if null_safe { "?." } else { "." })
                        .raw(&attr_name)
                        .raw("(");
                    compile_list_js(&g.arguments, c)?;
                    c.raw(")");
                }
                GetAttrType::Array => {
                    compile_node_js(&g.node, c)?;
                    c.raw(if optional { "?.[" } else { "[" });
                    compile_node_js(&g.attribute, c)?;
                    c.raw("]");
                }
            }
        }
        Node::Array(a) => {
            let entries = js::object_entries(a.pairs().iter().map(|(k, v)| (js_key(k), v)));
            let is_object = js::is_hash(&entries);
            c.raw(if is_object { "{" } else { "[" });
            for (i, (k, v)) in a.pairs().iter().enumerate() {
                if i > 0 {
                    c.raw(", ");
                }
                if is_object {
                    let proto = matches!(k, Node::Constant(k) if matches!(&k.value, Value::String(s) if s == "__proto__"));
                    if proto {
                        // a literal `"__proto__":` key sets the prototype in
                        // JavaScript; a computed one is an own property
                        c.raw("[");
                        compile_node_js(k, c)?;
                        c.raw("]: ");
                    } else {
                        compile_node_js(k, c)?;
                        c.raw(": ");
                    }
                }
                compile_node_js(v, c)?;
            }
            c.raw(if is_object { "}" } else { "]" });
        }
    }
    Ok(())
}

/// The property key of an array element (`String(key.attributes.value)`).
pub(crate) fn js_key(key: &Node) -> String {
    match key {
        Node::Constant(k) => js::property_key(&k.value),
        _ => "undefined".to_owned(),
    }
}

fn compile_list_js(nodes: &[Node], c: &mut Compiler<'_>) -> Result<()> {
    for (i, n) in nodes.iter().enumerate() {
        if i > 0 {
            c.raw(", ");
        }
        compile_node_js(n, c)?;
    }
    Ok(())
}

fn compile_list(nodes: &[Node], c: &mut Compiler<'_>) -> Result<()> {
    for (i, n) in nodes.iter().enumerate() {
        if i > 0 {
            c.raw(", ");
        }
        compile_node(n, c)?;
    }
    Ok(())
}

fn compile_binary(op: &str, left: &Node, right: &Node, c: &mut Compiler<'_>) -> Result<()> {
    if op == "matches" {
        match right {
            Node::Constant(k) => {
                // validates the regexp at compile time
                let regexp = crate::ops::to_php_string(&k.value)?;
                matches_checked(&regexp, "")?;
            }
            Node::Binary { operator, .. } if operator != "~" => {
                return Err(Error::syntax_simple(
                    "The regex passed to \"matches\" must be a string.",
                ));
            }
            _ => {}
        }
        c.raw("(static function ($regexp, $str) { set_error_handler(static fn ($t, $m) => throw new \\Symfony\\Component\\ExpressionLanguage\\SyntaxError(sprintf('Regexp \"%s\" passed to \"matches\" is not valid', $regexp).substr($m, 12))); try { return preg_match($regexp, (string) $str); } finally { restore_error_handler(); } })(");
        compile_node(right, c)?;
        c.raw(", ");
        compile_node(left, c)?;
        c.raw(")");
        return Ok(());
    }

    if let Some(function) = binary_function(op) {
        c.raw(function).raw("(");
        compile_node(left, c)?;
        c.raw(", ");
        compile_node(right, c)?;
        if op == "in" || op == "not in" {
            c.raw(", true");
        }
        c.raw(")");
        return Ok(());
    }

    let php_op = match op {
        "~" => ".",
        "and" => "&&",
        "or" => "||",
        other => other,
    };
    c.raw("(");
    compile_node(left, c)?;
    c.raw(" ").raw(php_op).raw(" ");
    compile_node(right, c)?;
    c.raw(")");
    Ok(())
}

/// `preg_match` that reports invalid patterns as Symfony's `SyntaxError`.
pub(crate) fn matches_checked(regexp: &str, subject: &str) -> Result<bool> {
    matches_checked_with(regexp, subject, &pcre::RegexLimits::DEFAULT)
}

/// [`matches_checked`] under regular expression limits.
pub(crate) fn matches_checked_with(
    regexp: &str,
    subject: &str,
    limits: &pcre::RegexLimits,
) -> Result<bool> {
    pcre::preg_match_with(regexp, subject, limits).map_err(|e| match e {
        pcre::PregError::Limit(error) => error,
        pcre::PregError::Warning(warning) => Error::syntax_simple(format!(
            "Regexp \"{}\" passed to \"matches\" is not valid{}",
            regexp, warning
        )),
    })
}
