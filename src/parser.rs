//! The parser: a precedence-climbing parser producing a [`Node`] tree.

use crate::deprecation::DeprecationHandler;
use crate::error::{Error, Result};
use crate::function::{Dialect, Functions};
use crate::limits::{exceeded, tree_stats, ExecutionLimits, LimitKind, MAX_PARSE_NESTING};
use crate::node::{ArrayNode, GetAttrType, Node};
use crate::policy::AccessPolicy;
use crate::token::{Token, TokenStream, TokenType, TokenValue};
use crate::value::Value;

/// Do not fail on variables that are not declared in the names list.
pub const IGNORE_UNKNOWN_VARIABLES: u32 = 1;
/// Do not fail on functions that are not registered.
pub const IGNORE_UNKNOWN_FUNCTIONS: u32 = 2;

const MAX_NESTING_LEVEL: usize = MAX_PARSE_NESTING;

/// The variables read by an expression, see [`Parser::parse_with_variables`].
pub type Variables = indexmap::IndexMap<String, Option<usize>>;

/// A variable name that expressions may use.
///
/// When the name used in the compiled code must differ from the one used in
/// the expression, use [`Name::aliased`]: `Name::aliased("this", "container")`
/// lets the expression say `container` and compiles to `$this`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    /// The name used in expressions.
    pub name: String,
    /// The name used in compiled code, when different.
    pub compiled: Option<String>,
}

impl Name {
    pub fn new(name: impl Into<String>) -> Self {
        Name {
            name: name.into(),
            compiled: None,
        }
    }

    pub fn aliased(compiled: impl Into<String>, name: impl Into<String>) -> Self {
        Name {
            name: name.into(),
            compiled: Some(compiled.into()),
        }
    }
}

impl From<&str> for Name {
    fn from(s: &str) -> Self {
        Name::new(s)
    }
}
impl From<String> for Name {
    fn from(s: String) -> Self {
        Name::new(s)
    }
}
impl From<&String> for Name {
    fn from(s: &String) -> Self {
        Name::new(s.clone())
    }
}

/// Converts a token stream into a [`Node`] tree.
///
/// A parser can enforce the tree limits of an
/// [`ExecutionLimits`] (`max_ast_depth`,
/// `max_ast_nodes`) with [`with_limits`](Parser::with_limits), and refuse the
/// functions an [`AccessPolicy`] denies with [`with_policy`](Parser::with_policy).
#[derive(Clone)]
pub struct Parser {
    functions: Vec<String>,
    deprecations: std::collections::HashMap<String, String>,
    on_deprecation: Option<DeprecationHandler>,
    dialect: Dialect,
    /// the nesting cap, and whether it was lowered by the limits
    nesting_cap: usize,
    nesting_from_limits: bool,
    max_nodes: Option<usize>,
    policy: AccessPolicy,
}

impl Default for Parser {
    fn default() -> Self {
        Parser::new(Vec::<String>::new())
    }
}

impl std::fmt::Debug for Parser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parser")
            .field("functions", &self.functions)
            .finish_non_exhaustive()
    }
}

impl Parser {
    /// `functions` are the names of the functions expressions may call.
    pub fn new<I, S>(functions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Parser {
            functions: functions.into_iter().map(Into::into).collect(),
            deprecations: Default::default(),
            on_deprecation: None,
            dialect: Dialect::Php,
            nesting_cap: MAX_NESTING_LEVEL,
            nesting_from_limits: false,
            max_nodes: None,
            policy: AccessPolicy::allow_all(),
        }
    }

    /// Makes this parser enforce `max_ast_depth` and `max_ast_nodes` of the
    /// limits. The nesting cap of 256 always applies; `max_ast_depth` can only
    /// lower it.
    ///
    /// ```
    /// use expression_language::{Error, ExecutionLimits, Lexer, LimitKind, Parser};
    ///
    /// let parser = Parser::new(["min"]).with_limits(&ExecutionLimits::default().with_max_ast_nodes(3));
    /// let tokens = Lexer::new().tokenize("1 + 2 + 3").unwrap();
    /// match parser.parse(tokens, &[], 0).unwrap_err() {
    ///     Error::Limit(e) => assert_eq!(e.limit, LimitKind::MaxAstNodes),
    ///     other => panic!("{other:?}"),
    /// }
    /// ```
    #[must_use]
    pub fn with_limits(mut self, limits: &ExecutionLimits) -> Self {
        let (cap, from_limits) = limits.parse_nesting();
        self.nesting_cap = cap;
        self.nesting_from_limits = from_limits;
        self.max_nodes = limits.max_ast_nodes;
        self
    }

    /// Makes this parser refuse the functions `policy` denies
    /// ([`Error::AccessDenied`]), also when the parse is only a lint.
    #[must_use]
    pub fn with_policy(mut self, policy: &AccessPolicy) -> Self {
        self.policy = policy.clone();
        self
    }

    /// Makes this parser follow the given [`Dialect`].
    pub fn with_dialect(mut self, dialect: Dialect) -> Self {
        self.dialect = dialect;
        self
    }

    /// The dialect this parser follows.
    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// A parser aware of the registered functions, including their deprecations.
    /// `handler` receives the deprecation messages.
    pub fn from_functions(functions: &Functions, handler: DeprecationHandler) -> Self {
        Parser {
            functions: functions.keys().cloned().collect(),
            deprecations: functions
                .iter()
                .filter_map(|(n, f)| f.deprecation().map(|d| (n.clone(), d.to_owned())))
                .collect(),
            on_deprecation: Some(handler),
            dialect: functions.dialect(),
            ..Parser::default()
        }
    }

    /// Converts a token stream into a node tree.
    pub fn parse(&self, stream: TokenStream, names: &[Name], flags: u32) -> Result<Node> {
        self.parse_with_variables(stream, names, flags)
            .map(|(node, _)| node)
    }

    /// Like [`parse`](Self::parse), but on a stream the caller keeps: the parse
    /// advances it, so a failed (or partial) parse leaves it where it stopped
    /// and a later parse of the same stream resumes from there, as when the
    /// TypeScript port parses one `TokenStream` object twice.
    pub fn parse_stream(
        &self,
        stream: &mut TokenStream,
        names: &[Name],
        flags: u32,
    ) -> Result<Node> {
        self.parse_stream_with_variables(stream, names, flags)
            .map(|(node, _)| node)
    }

    /// Like [`parse`](Self::parse), also returning the variables the expression
    /// reads (PHP's `Parser::getVariables()`).
    ///
    /// Each name maps to the cursor (1-based position) where the expression
    /// first reads it without `??`, or to `None` when `??` guards every read.
    /// The names are in the order the parser meets them.
    pub fn parse_with_variables(
        &self,
        mut stream: TokenStream,
        names: &[Name],
        flags: u32,
    ) -> Result<(Node, Variables)> {
        self.parse_stream_with_variables(&mut stream, names, flags)
    }

    /// [`parse_with_variables`](Self::parse_with_variables) on a stream the
    /// caller keeps, see [`parse_stream`](Self::parse_stream).
    pub fn parse_stream_with_variables(
        &self,
        stream: &mut TokenStream,
        names: &[Name],
        flags: u32,
    ) -> Result<(Node, Variables)> {
        let mut ctx = Context {
            parser: self,
            stream,
            names,
            flags,
            nesting_level: 0,
            variables: Variables::new(),
        };
        let node = ctx.parse_expression(0)?;
        if !ctx.stream.is_eof() {
            let t = ctx.stream.current();
            return Err(Error::syntax(
                format!("Unexpected token \"{}\" of value \"{}\".", t.kind, t.value),
                t.cursor,
                ctx.stream.expression(),
                None,
                None,
            ));
        }
        // a node tree is at most one level deeper than its number of tokens
        // (the JS dialect counts the tokens, as the source text of a stream is optional)
        let size = match self.dialect {
            Dialect::Php => ctx.stream.expression().len(),
            Dialect::Js => ctx.stream.tokens().len(),
        };
        if self.nesting_cap <= size {
            ctx.check_depth(&node)?;
        }
        if let Some(max) = self.max_nodes {
            let (nodes, _) = tree_stats(&node);
            if nodes > max {
                return Err(exceeded(LimitKind::MaxAstNodes, max, nodes));
            }
        }
        Ok((node, ctx.variables))
    }

    /// Validates the syntax of an expression without keeping the tree.
    pub fn lint(&self, stream: TokenStream, names: &[Name], flags: u32) -> Result<()> {
        self.parse(stream, names, flags).map(|_| ())
    }
}

fn binary_operator(op: &str) -> Option<(u32, bool)> {
    // (precedence, left associative)
    Some(match op {
        "or" | "||" => (10, true),
        "xor" => (12, true),
        "and" | "&&" => (15, true),
        "|" => (16, true),
        "^" => (17, true),
        "&" => (18, true),
        "==" | "===" | "!=" | "!==" | "<" | ">" | ">=" | "<=" | "not in" | "in" | "contains"
        | "starts with" | "ends with" | "matches" => (20, true),
        ".." | "<<" | ">>" => (25, true),
        "+" | "-" => (30, true),
        "~" => (40, true),
        "*" | "/" | "%" => (60, true),
        "**" => (200, false),
        _ => return None,
    })
}

fn unary_operator(op: &str) -> Option<u32> {
    Some(match op {
        "not" | "!" => 50,
        "-" | "+" | "~" => 500,
        _ => return None,
    })
}

struct Context<'a> {
    parser: &'a Parser,
    stream: &'a mut TokenStream,
    names: &'a [Name],
    flags: u32,
    nesting_level: usize,
    variables: Variables,
}

impl Context<'_> {
    fn err(&self, message: impl AsRef<str>, cursor: usize) -> Error {
        Error::syntax(message, cursor, self.stream.expression(), None, None)
    }

    fn unexpected_token(&self, token: &Token) -> Error {
        self.err(
            format!(
                "Unexpected token \"{}\" of value \"{}\".",
                token.kind, token.value
            ),
            token.cursor,
        )
    }

    fn cur(&self) -> &Token {
        self.stream.current()
    }

    fn cur_is_punct(&self, p: &str) -> bool {
        self.cur().test(TokenType::Punctuation, Some(p))
    }

    fn is_js(&self) -> bool {
        self.parser.dialect == Dialect::Js
    }

    fn expect_punct(&mut self, p: &str, message: Option<&str>) -> Result<()> {
        self.expect(TokenType::Punctuation, Some(p), message)
    }

    /// `TokenStream::expect`. The JS dialect reports a failure like the
    /// TypeScript port: the caller's message only, then the position, and a
    /// "Did you mean" built from the token found and the value expected.
    fn expect(
        &mut self,
        kind: TokenType,
        value: Option<&str>,
        message: Option<&str>,
    ) -> Result<()> {
        if !self.is_js() {
            return self.stream.expect(kind, value, message);
        }
        let token = self.stream.current();
        if !token.test(kind, value) {
            let msg = match message {
                Some(m) if !m.is_empty() => format!("{}. ", m),
                _ => String::new(),
            };
            let subject = match &token.value {
                TokenValue::None => None,
                v => Some(v.to_string()),
            };
            let proposals: Option<Vec<String>> = match value {
                Some(v) if !v.is_empty() => Some(vec![v.to_owned()]),
                _ => None,
            };
            return Err(Error::syntax(
                msg,
                token.cursor,
                self.stream.expression(),
                subject.as_deref(),
                proposals.as_deref(),
            ));
        }
        self.stream.next()
    }

    fn enter_nesting_level(&mut self) -> Result<()> {
        self.nesting_level += 1;
        if self.parser.nesting_cap < self.nesting_level {
            if self.parser.nesting_from_limits {
                return Err(exceeded(
                    LimitKind::MaxAstDepth,
                    self.parser.nesting_cap,
                    self.nesting_level,
                ));
            }
            return Err(self.err(
                format!(
                    "Expression is nested too deeply, the maximum nesting level is {}",
                    MAX_NESTING_LEVEL
                ),
                self.cur().cursor,
            ));
        }
        Ok(())
    }

    fn parse_expression(&mut self, precedence: u32) -> Result<Node> {
        let nesting_level = self.nesting_level;
        self.enter_nesting_level()?;

        let mut expr = self.get_primary()?;
        let mut token = self.cur().clone();
        while token.kind == TokenType::Operator {
            let Some((op_precedence, left)) = binary_operator(token.str_value()) else {
                break;
            };
            if op_precedence < precedence {
                break;
            }
            // JS: a right-associative operand recurses for the rest of the chain
            // and is accounted for by that frame, so only a left-associative
            // operator adds a level here.
            if left || !self.is_js() {
                self.enter_nesting_level()?;
            }
            self.stream.next()?;
            let next_precedence = if left {
                op_precedence + 1
            } else {
                op_precedence
            };
            let expr1 = self.parse_expression(next_precedence)?;
            expr = Node::binary(token.str_value(), expr, expr1);
            token = self.cur().clone();
        }

        if precedence == 0 {
            self.nesting_level = nesting_level + 1;
            let result = self.parse_conditional_expression(expr);
            self.nesting_level = nesting_level;
            return result;
        }
        self.nesting_level = nesting_level;
        Ok(expr)
    }

    fn get_primary(&mut self) -> Result<Node> {
        let token = self.cur().clone();
        if token.kind == TokenType::Operator {
            if let Some(precedence) = unary_operator(token.str_value()) {
                self.stream.next()?;
                let expr = self.parse_expression(precedence)?;
                return self.parse_postfix_expression(Node::unary(token.str_value(), expr));
            }
        }
        if token.test(TokenType::Punctuation, Some("(")) {
            self.stream.next()?;
            let expr = self.parse_expression(0)?;
            self.expect_punct(")", Some("An opened parenthesis is not properly closed"))?;
            return self.parse_postfix_expression(expr);
        }
        self.parse_primary_expression()
    }

    fn parse_conditional_expression(&mut self, mut expr: Node) -> Result<Node> {
        while self.cur_is_punct("??") {
            self.enter_nesting_level()?;
            self.stream.next()?;
            let expr2 = self.parse_expression(0)?;
            expr = Node::null_coalesce(expr, expr2);
        }
        while self.cur_is_punct("?") {
            self.enter_nesting_level()?;
            self.stream.next()?;
            let (expr2, expr3);
            if !self.cur_is_punct(":") {
                let e2 = self.parse_expression(0)?;
                if self.cur_is_punct(":") {
                    self.stream.next()?;
                    expr3 = self.parse_expression(0)?;
                } else {
                    expr3 = Node::constant(Value::Null);
                }
                expr2 = Some(e2);
            } else {
                self.stream.next()?;
                expr2 = None;
                expr3 = self.parse_expression(0)?;
            }
            expr = Node::conditional(expr, expr2, expr3);
        }
        Ok(expr)
    }

    fn parse_primary_expression(&mut self) -> Result<Node> {
        let token = self.cur().clone();
        let node = match token.kind {
            TokenType::Name => {
                self.stream.next()?;
                match token.str_value() {
                    "true" | "TRUE" => return Ok(Node::constant(true)),
                    "false" | "FALSE" => return Ok(Node::constant(false)),
                    "null" | "NULL" => return Ok(Node::constant(Value::Null)),
                    name => {
                        let next_is_paren =
                            matches!(&self.cur().value, TokenValue::Str(s) if s == "(");
                        if next_is_paren {
                            if self.parser.policy.restricts_functions() {
                                self.parser.policy.check_function(name)?;
                            }
                            if self.flags & IGNORE_UNKNOWN_FUNCTIONS == 0
                                && !self.parser.functions.iter().any(|f| f == name)
                            {
                                return Err(Error::syntax(
                                    format!("The function \"{}\" does not exist.", name),
                                    token.cursor,
                                    self.stream.expression(),
                                    Some(name),
                                    Some(&self.parser.functions),
                                ));
                            }
                            if let (Some(message), Some(handler)) = (
                                self.parser.deprecations.get(name),
                                &self.parser.on_deprecation,
                            ) {
                                handler(message);
                            }
                            let arguments = self.parse_arguments()?;
                            Node::function(name, arguments)
                        } else {
                            // `$this->variables[$name] ??= next is "??" ? null : cursor`
                            if !matches!(self.variables.get(name), Some(Some(_))) {
                                let guarded = self.cur_is_punct("??");
                                self.variables
                                    .insert(name.to_owned(), (!guarded).then_some(token.cursor));
                            }
                            let compiled_name = if self.flags & IGNORE_UNKNOWN_VARIABLES == 0 {
                                match self.names.iter().find(|n| n.name == name) {
                                    None => {
                                        if self.cur_is_punct("??") {
                                            return Ok(Node::NullCoalescedName(name.to_owned()));
                                        }
                                        let proposals: Vec<String> =
                                            self.names.iter().map(|n| n.name.clone()).collect();
                                        return Err(Error::syntax(
                                            format!("Variable \"{}\" is not valid.", name),
                                            token.cursor,
                                            self.stream.expression(),
                                            Some(name),
                                            Some(&proposals),
                                        ));
                                    }
                                    // is the name used in the compiled code different
                                    // from the name used in the expression?
                                    Some(n) => {
                                        n.compiled.clone().unwrap_or_else(|| name.to_owned())
                                    }
                                }
                            } else {
                                name.to_owned()
                            };
                            Node::Name(compiled_name)
                        }
                    }
                }
            }
            TokenType::Number | TokenType::String => {
                self.stream.next()?;
                return Ok(Node::constant(token_to_value(&token.value)));
            }
            _ => {
                if token.test(TokenType::Punctuation, Some("[")) {
                    Node::array(self.parse_array_expression()?)
                } else if token.test(TokenType::Punctuation, Some("{")) {
                    Node::array(self.parse_hash_expression()?)
                } else {
                    return Err(self.unexpected_token(&token));
                }
            }
        };
        self.parse_postfix_expression(node)
    }

    fn parse_array_expression(&mut self) -> Result<ArrayNode> {
        self.expect_punct("[", Some("An array element was expected"))?;
        let mut node = ArrayNode::new();
        let mut first = true;
        while !self.cur_is_punct("]") {
            if !first {
                self.expect_punct(",", Some("An array element must be followed by a comma"))?;
                // trailing ,?
                if self.cur_is_punct("]") {
                    break;
                }
            }
            first = false;
            let value = self.parse_expression(0)?;
            node.add_element(value, None);
        }
        self.expect_punct("]", Some("An opened array is not properly closed"))?;
        Ok(node)
    }

    fn parse_hash_expression(&mut self) -> Result<ArrayNode> {
        self.expect_punct("{", Some("A hash element was expected"))?;
        let mut node = ArrayNode::new();
        let mut first = true;
        while !self.cur_is_punct("}") {
            if !first {
                self.expect_punct(",", Some("A hash value must be followed by a comma"))?;
                // trailing ,?
                if self.cur_is_punct("}") {
                    break;
                }
            }
            first = false;

            // a hash key can be:
            //
            //  * a number -- 12
            //  * a string -- 'a'
            //  * a name, which is equivalent to a string -- a
            //  * an expression, which must be enclosed in parentheses -- (1 + 2)
            let current = self.cur().clone();
            let key = if matches!(
                current.kind,
                TokenType::String | TokenType::Name | TokenType::Number
            ) {
                self.stream.next()?;
                Node::constant(token_to_value(&current.value))
            } else if current.test(TokenType::Punctuation, Some("(")) {
                self.parse_expression(0)?
            } else {
                if self.is_js() {
                    // the TS error carries no expression text
                    return Err(Error::syntax(
                        format!(
                            "A hash key must be a quoted string, a number, a name, or an expression enclosed in parentheses (unexpected token \"{}\" with value \"{}\").",
                            current.kind, current.value
                        ),
                        current.cursor,
                        "",
                        None,
                        None,
                    ));
                }
                return Err(self.err(
                    format!(
                        "A hash key must be a quoted string, a number, a name, or an expression enclosed in parentheses (unexpected token \"{}\" of value \"{}\".",
                        current.kind, current.value
                    ),
                    current.cursor,
                ));
            };

            self.expect_punct(":", Some("A hash key must be followed by a colon (:)"))?;
            let value = self.parse_expression(0)?;
            node.add_element(value, Some(key));
        }
        self.expect_punct("}", Some("An opened hash is not properly closed"))?;
        Ok(node)
    }

    fn parse_postfix_expression(&mut self, mut node: Node) -> Result<Node> {
        let mut token = self.cur().clone();
        while token.kind == TokenType::Punctuation {
            let value = token.str_value();
            if value == "." || value == "?." {
                self.enter_nesting_level()?;
                let is_null_safe = value == "?.";
                self.stream.next()?;
                token = self.cur().clone();

                if token.test(TokenType::Punctuation, Some("[")) {
                    if !is_null_safe {
                        return Err(self.err("Expected name.", token.cursor));
                    }
                    self.stream.next()?;
                    let arg = self.parse_expression(0)?;
                    self.expect(TokenType::Punctuation, Some("]"), None)?;
                    node = Node::get_attr(node, arg, vec![], GetAttrType::Array, true);
                } else {
                    self.stream.next()?;
                    // Operators like "not" and "matches" are valid method or property
                    // names: the lexer sees them as operators first. Only operators that
                    // start like a valid name are accepted.
                    let valid_name = token.kind == TokenType::Name
                        || (token.kind == TokenType::Operator
                            && token.str_value().bytes().next().is_some_and(|b| {
                                b.is_ascii_alphabetic() || b == b'_' || b >= 0x7f
                            }));
                    if !valid_name {
                        return Err(self.err("Expected name.", token.cursor));
                    }
                    let arg = Node::identifier(token.str_value(), is_null_safe);
                    let (kind, arguments) = if self.cur_is_punct("(") {
                        (GetAttrType::Method, self.parse_arguments()?)
                    } else {
                        (GetAttrType::Property, vec![])
                    };
                    node = Node::get_attr(node, arg, arguments, kind, false);
                }
            } else if value == "[" {
                self.enter_nesting_level()?;
                self.stream.next()?;
                let arg = self.parse_expression(0)?;
                self.expect(TokenType::Punctuation, Some("]"), None)?;
                node = Node::get_attr(node, arg, vec![], GetAttrType::Array, false);
            } else {
                break;
            }
            token = self.cur().clone();
        }
        Ok(node)
    }

    fn parse_arguments(&mut self) -> Result<Vec<Node>> {
        let mut args = Vec::new();
        self.expect_punct(
            "(",
            Some("A list of arguments must begin with an opening parenthesis"),
        )?;
        while !self.cur_is_punct(")") {
            if !args.is_empty() {
                self.expect_punct(",", Some("Arguments must be separated by a comma"))?;
            }
            args.push(self.parse_expression(0)?);
        }
        self.expect_punct(
            ")",
            Some("A list of arguments must be closed by a parenthesis"),
        )?;
        Ok(args)
    }

    /// Bounds the depth of the resulting node tree.
    fn check_depth(&self, root: &Node) -> Result<()> {
        let mut stack: Vec<(&Node, usize)> = vec![(root, 1)];
        while let Some((node, depth)) = stack.pop() {
            if self.parser.nesting_cap < depth {
                if self.parser.nesting_from_limits {
                    return Err(exceeded(
                        LimitKind::MaxAstDepth,
                        self.parser.nesting_cap,
                        depth,
                    ));
                }
                return Err(self.err(
                    format!(
                        "Expression is nested too deeply, the maximum nesting level is {}",
                        MAX_NESTING_LEVEL
                    ),
                    self.cur().cursor,
                ));
            }
            match node {
                // call arguments live in an extra wrapper node in Symfony's tree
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
        Ok(())
    }
}

fn token_to_value(v: &TokenValue) -> Value {
    match v {
        TokenValue::None => Value::Null,
        TokenValue::Str(s) => Value::String(s.clone()),
        TokenValue::Int(i) => Value::Int(*i),
        TokenValue::Float(f) => Value::Float(*f),
    }
}
