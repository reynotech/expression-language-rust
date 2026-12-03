//! The parser: a precedence-climbing parser producing a [`Node`] tree.

use crate::deprecation::DeprecationHandler;
use crate::error::{Error, Result};
use crate::function::{Dialect, Functions};
use crate::limits::{exceeded, tree_stats, ExecutionLimits, LimitKind, MAX_PARSE_NESTING};
use crate::node::{ArrayNode, GetAttrType, Node};
use crate::policy::AccessPolicy;
use crate::span::{Entry, SpanMap};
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
        self.parse_stream_inner(stream, names, flags, None)
            .map(|(node, variables, _)| (node, variables))
    }

    /// Like [`parse`](Self::parse), also returning the [`SpanMap`]: where every
    /// node comes from in the source. Nothing about the tree changes.
    ///
    /// The stream must come from
    /// [`Lexer::tokenize_with_spans`](crate::Lexer::tokenize_with_spans),
    /// which records the position of each token; any other stream is a
    /// [`Error::Logic`]. See [`span`](crate::span) for how nodes are indexed
    /// and what a span covers.
    ///
    /// ```
    /// use expression_language::{Lexer, Parser, IGNORE_UNKNOWN_FUNCTIONS, IGNORE_UNKNOWN_VARIABLES};
    ///
    /// let source = "price * qty";
    /// let stream = Lexer::new().tokenize_with_spans(source)?;
    /// let flags = IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS;
    /// let (node, spans) = Parser::default().parse_with_spans(stream, &[], flags)?;
    /// assert_eq!(node.dump(), "(price * qty)");
    /// // node 0 is the product, 1 is `price`, 2 is `qty`
    /// assert_eq!(spans.get(2).unwrap().slice(source), "qty");
    /// assert_eq!(spans.head(0).unwrap().slice(source), "*");
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn parse_with_spans(
        &self,
        stream: TokenStream,
        names: &[Name],
        flags: u32,
    ) -> Result<(Node, SpanMap)> {
        self.parse_with_variables_and_spans(stream, names, flags)
            .map(|(node, _, spans)| (node, spans))
    }

    /// [`parse_with_spans`](Self::parse_with_spans) that also returns the
    /// variables, like [`parse_with_variables`](Self::parse_with_variables).
    pub fn parse_with_variables_and_spans(
        &self,
        mut stream: TokenStream,
        names: &[Name],
        flags: u32,
    ) -> Result<(Node, Variables, SpanMap)> {
        let Some(ranges) = stream.token_ranges().map(<[(usize, usize)]>::to_vec) else {
            return Err(Error::Logic(
                "Parser::parse_with_spans() needs a token stream from Lexer::tokenize_with_spans()."
                    .into(),
            ));
        };
        let recorder = Recorder {
            ranges,
            entries: Vec::new(),
        };
        let (node, variables, recorder) =
            self.parse_stream_inner(&mut stream, names, flags, Some(recorder))?;
        let entries = recorder.map(|r| r.entries).unwrap_or_default();
        let spans =
            SpanMap::from_post_order(entries, &node, stream.expression()).ok_or_else(|| {
                Error::Logic("The parser recorded an inconsistent span table.".into())
            })?;
        Ok((node, variables, spans))
    }

    fn parse_stream_inner(
        &self,
        stream: &mut TokenStream,
        names: &[Name],
        flags: u32,
        recorder: Option<Recorder>,
    ) -> Result<(Node, Variables, Option<Recorder>)> {
        let mut ctx = Context {
            parser: self,
            stream,
            names,
            flags,
            nesting_level: 0,
            variables: Variables::new(),
            recorder,
            nodes: Vec::new(),
        };
        ctx.parse_expression(0).map_err(|error| *error)?;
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
        let node = ctx.pop();
        // a node tree is at most one level deeper than its number of tokens
        // (the JS dialect counts the tokens, as the source text of a stream is optional)
        let size = match self.dialect {
            Dialect::Php | Dialect::Strict => ctx.stream.expression().len(),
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
        Ok((node, ctx.variables, ctx.recorder))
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

/// What a span-recording parse collects: the byte range of each token and the
/// [`Entry`] of every node created, in creation order. That is the post-order
/// of the tree: a node is created after its children, which are created in
/// the order of `Node::children()`.
struct Recorder {
    ranges: Vec<(usize, usize)>,
    entries: Vec<Entry>,
}

/// The result of a recursive parsing step.
///
/// The parser is a recursive descent, so every local of a recursive function
/// costs stack at each of up to 256 nesting levels, and a debug build gives
/// every temporary its own slot (audit M3). The recursive functions therefore
/// hold no [`Node`], [`Error`] or [`Token`]: the nodes go on
/// [`Context::nodes`], the error is boxed, and everything that does not
/// recurse (`begin_*`, `finish_*`) is a separate function whose frame is gone
/// before the recursion goes on.
type Step<T = ()> = std::result::Result<T, Box<Error>>;

/// How a primary expression starts, and so what is left to parse of it.
enum Primary {
    /// a unary operator was consumed: the operand, of this precedence
    Unary(u32),
    /// `(` was consumed: an expression and `)`
    Group,
    /// at `[`
    Array,
    /// at `{`
    Hash,
    /// a function name was consumed: the arguments
    Call,
    /// complete, and `.`, `?.` or `[` may follow
    Operand,
    /// complete, nothing applies to it
    Literal,
}

/// What follows an operand, see [`Context::begin_access`].
enum Access {
    /// not an access: the operand is complete
    End,
    /// a property, already built
    Property,
    /// a method name was consumed: the arguments
    Method { access_at: usize },
    /// `[` or `?.[` was consumed: an expression and `]`
    Item { access_at: usize, null_safe: bool },
}

struct Context<'a> {
    parser: &'a Parser,
    stream: &'a mut TokenStream,
    names: &'a [Name],
    flags: u32,
    nesting_level: usize,
    variables: Variables,
    recorder: Option<Recorder>,
    /// The nodes parsed and not yet attached to a parent, in source order.
    nodes: Vec<Node>,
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

    /// The index of the current token, to hand to [`mark`](Self::mark) later.
    fn pos(&self) -> usize {
        self.stream.position()
    }

    /// Records the node just created: it spans from the token at `start` to the
    /// last token consumed, `head` being the token that operates it.
    fn mark(&mut self, start: usize, head: Option<usize>) {
        let end = self.stream.position().saturating_sub(1).max(start);
        if let Some(r) = &mut self.recorder {
            let head = head.map(|h| r.ranges[h]);
            r.entries.push(Entry {
                span: (r.ranges[start].0, r.ranges[end].1),
                head,
            });
        }
    }

    /// Records the node just created from the single token at `at`.
    fn mark_token(&mut self, at: usize) {
        if let Some(r) = &mut self.recorder {
            r.entries.push(Entry {
                span: r.ranges[at],
                head: None,
            });
        }
    }

    /// Records a node that is not in the source: an empty span at `offset`.
    fn mark_empty_at(&mut self, offset: usize) {
        if let Some(r) = &mut self.recorder {
            r.entries.push(Entry {
                span: (offset, offset),
                head: None,
            });
        }
    }

    /// Records an empty node at the end of the last token consumed.
    fn mark_empty_after(&mut self) {
        let end = self.stream.position().saturating_sub(1);
        let offset = self.recorder.as_ref().map(|r| r.ranges[end].1);
        if let Some(offset) = offset {
            self.mark_empty_at(offset);
        }
    }

    /// The number of nodes recorded so far.
    fn recorded(&self) -> usize {
        self.recorder.as_ref().map_or(0, |r| r.entries.len())
    }

    /// Records the implicit integer key of a list element: an empty span at
    /// the start of the value, placed before the value's own nodes (a key
    /// precedes its value in `Node::children()`).
    fn mark_list_key(&mut self, recorded_before_value: usize, value_start: usize) {
        if let Some(r) = &mut self.recorder {
            let offset = r.ranges[value_start].0;
            r.entries.insert(
                recorded_before_value,
                Entry {
                    span: (offset, offset),
                    head: None,
                },
            );
        }
    }

    fn cur_is_punct(&self, p: &str) -> bool {
        self.cur().test(TokenType::Punctuation, Some(p))
    }

    fn is_js(&self) -> bool {
        self.parser.dialect == Dialect::Js
    }

    fn is_strict(&self) -> bool {
        self.parser.dialect == Dialect::Strict
    }

    /// The value of a number or string token. In the Strict dialect an
    /// integer literal must fit an `int` and a float literal must be finite
    /// (the other dialects turn them into floats, silently).
    fn literal_value(&self, token: &Token) -> Result<Value> {
        if self.is_strict() && token.kind == TokenType::Number {
            if let TokenValue::Float(f) = token.value {
                let text = crate::lexer::number_literal_at(
                    self.stream.expression(),
                    token.cursor.saturating_sub(1),
                )
                .unwrap_or("");
                if text.contains(['.', 'e', 'E']) {
                    if !f.is_finite() {
                        return Err(self.err(
                            format!("The float literal \"{}\" is out of range", text),
                            token.cursor,
                        ));
                    }
                } else {
                    return Err(self.err(
                        format!(
                            "The integer literal \"{}\" is out of the 64-bit range",
                            text
                        ),
                        token.cursor,
                    ));
                }
            }
        }
        Ok(token_to_value(&token.value))
    }

    /// Whether the current token is the literal `9223372036854775808`, which
    /// is only valid as the direct operand of a unary `-` (`i64::MIN`).
    fn at_min_int_magnitude(&self) -> bool {
        let token = self.cur();
        if token.kind != TokenType::Number || !matches!(token.value, TokenValue::Float(_)) {
            return false;
        }
        crate::lexer::number_literal_at(self.stream.expression(), token.cursor.saturating_sub(1))
            .is_some_and(|text| text.replace('_', "") == "9223372036854775808")
    }

    fn push(&mut self, node: Node) {
        self.nodes.push(node);
    }

    fn pop(&mut self) -> Node {
        self.nodes
            .pop()
            .expect("every parsing step leaves its node")
    }

    /// The last `count` nodes, in source order.
    fn pop_list(&mut self, count: usize) -> Vec<Node> {
        let from = self.nodes.len() - count;
        self.nodes.drain(from..).collect()
    }

    fn advance(&mut self) -> Step {
        Ok(self.stream.next()?)
    }

    fn expect_punct(&mut self, p: &str, message: Option<&str>) -> Step {
        self.expect(TokenType::Punctuation, Some(p), message)
    }

    /// `TokenStream::expect`. The JS dialect reports a failure like the
    /// TypeScript port: the caller's message only, then the position, and a
    /// "Did you mean" built from the token found and the value expected.
    fn expect(&mut self, kind: TokenType, value: Option<&str>, message: Option<&str>) -> Step {
        if !self.is_js() {
            return Ok(self.stream.expect(kind, value, message)?);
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
            return Err(Box::new(Error::syntax(
                msg,
                token.cursor,
                self.stream.expression(),
                subject.as_deref(),
                proposals.as_deref(),
            )));
        }
        self.advance()
    }

    fn enter_nesting_level(&mut self) -> Step {
        self.nesting_level += 1;
        if self.parser.nesting_cap < self.nesting_level {
            if self.parser.nesting_from_limits {
                return Err(Box::new(exceeded(
                    LimitKind::MaxAstDepth,
                    self.parser.nesting_cap,
                    self.nesting_level,
                )));
            }
            return Err(Box::new(self.err(
                format!(
                    "Expression is nested too deeply, the maximum nesting level is {}",
                    MAX_NESTING_LEVEL
                ),
                self.cur().cursor,
            )));
        }
        Ok(())
    }

    /// Parses an expression made of operators binding at least as much as
    /// `precedence`, and pushes its node.
    fn parse_expression(&mut self, precedence: u32) -> Step {
        let nesting_level = self.nesting_level;
        self.enter_nesting_level()?;

        let start = self.pos();
        self.get_primary()?;
        while let Some((operator_at, next_precedence)) = self.begin_binary(precedence)? {
            self.parse_expression(next_precedence)?;
            self.finish_binary(start, operator_at);
        }

        if precedence == 0 {
            self.nesting_level = nesting_level + 1;
            let result = self.parse_conditional_expression(start);
            self.nesting_level = nesting_level;
            return result;
        }
        self.nesting_level = nesting_level;
        Ok(())
    }

    /// Consumes the binary operator that continues an expression of
    /// `precedence`, if any: its token index and the precedence of its right
    /// operand.
    fn begin_binary(&mut self, precedence: u32) -> Step<Option<(usize, u32)>> {
        let token = self.cur();
        if token.kind != TokenType::Operator {
            return Ok(None);
        }
        let Some((op_precedence, left)) = binary_operator(token.str_value()) else {
            return Ok(None);
        };
        if op_precedence < precedence {
            return Ok(None);
        }
        // JS: a right-associative operand recurses for the rest of the chain
        // and is accounted for by that frame, so only a left-associative
        // operator adds a level here.
        if left || !self.is_js() {
            self.enter_nesting_level()?;
        }
        let operator_at = self.pos();
        self.advance()?;
        let next_precedence = if left {
            op_precedence + 1
        } else {
            op_precedence
        };
        Ok(Some((operator_at, next_precedence)))
    }

    fn finish_binary(&mut self, start: usize, operator_at: usize) {
        let right = self.pop();
        let left = self.pop();
        let operator = self.stream.tokens()[operator_at].str_value();
        self.nodes.push(Node::binary(operator, left, right));
        self.mark(start, Some(operator_at));
    }

    fn get_primary(&mut self) -> Step {
        let start = self.pos();
        match self.begin_primary(start)? {
            Primary::Literal => return Ok(()),
            Primary::Operand => {}
            Primary::Unary(precedence) => {
                self.parse_expression(precedence)?;
                self.finish_unary(start);
            }
            Primary::Group => {
                self.parse_expression(0)?;
                self.expect_punct(")", Some("An opened parenthesis is not properly closed"))?;
            }
            Primary::Array => {
                self.parse_array_expression()?;
                self.mark(start, None);
            }
            Primary::Hash => {
                self.parse_hash_expression()?;
                self.mark(start, None);
            }
            Primary::Call => {
                let count = self.parse_arguments()?;
                self.finish_function(start, count);
            }
        }
        self.parse_postfix_expression(start)
    }

    /// Consumes what can be of a primary expression without recursing.
    fn begin_primary(&mut self, start: usize) -> Step<Primary> {
        let token = self.cur().clone();
        if token.kind == TokenType::Operator {
            if let Some(precedence) = unary_operator(token.str_value()) {
                self.advance()?;
                if self.is_strict() && token.str_value() == "-" && self.at_min_int_magnitude() {
                    // `-9223372036854775808` is the smallest integer
                    self.advance()?;
                    self.mark(start, None);
                    self.push(Node::constant(i64::MIN));
                    return Ok(Primary::Operand);
                }
                return Ok(Primary::Unary(precedence));
            }
        }
        if token.test(TokenType::Punctuation, Some("(")) {
            self.advance()?;
            return Ok(Primary::Group);
        }
        match token.kind {
            TokenType::Name => {
                self.advance()?;
                self.begin_name(start, &token)
            }
            TokenType::Number | TokenType::String => {
                let value = self.literal_value(&token)?;
                self.advance()?;
                self.mark_token(start);
                self.push(Node::constant(value));
                Ok(Primary::Literal)
            }
            _ if token.test(TokenType::Punctuation, Some("[")) => Ok(Primary::Array),
            _ if token.test(TokenType::Punctuation, Some("{")) => Ok(Primary::Hash),
            _ => Err(Box::new(self.unexpected_token(&token))),
        }
    }

    /// A keyword, function name or variable; `token`, at `start`, is consumed.
    fn begin_name(&mut self, start: usize, token: &Token) -> Step<Primary> {
        let name = token.str_value();
        let keyword = match name {
            "true" | "TRUE" => Some(Value::Bool(true)),
            "false" | "FALSE" => Some(Value::Bool(false)),
            "null" | "NULL" => Some(Value::Null),
            _ => None,
        };
        if let Some(value) = keyword {
            self.mark_token(start);
            self.push(Node::constant(value));
            return Ok(Primary::Literal);
        }

        let next_is_paren = matches!(&self.cur().value, TokenValue::Str(s) if s == "(");
        if next_is_paren {
            if self.parser.policy.restricts_functions() {
                self.parser.policy.check_function(name)?;
            }
            if self.flags & IGNORE_UNKNOWN_FUNCTIONS == 0
                && !self.parser.functions.iter().any(|f| f == name)
            {
                return Err(Box::new(Error::syntax(
                    format!("The function \"{}\" does not exist.", name),
                    token.cursor,
                    self.stream.expression(),
                    Some(name),
                    Some(&self.parser.functions),
                )));
            }
            if let (Some(message), Some(handler)) = (
                self.parser.deprecations.get(name),
                &self.parser.on_deprecation,
            ) {
                handler(message);
            }
            return Ok(Primary::Call);
        }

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
                        self.mark_token(start);
                        self.push(Node::NullCoalescedName(name.to_owned()));
                        return Ok(Primary::Literal);
                    }
                    let proposals: Vec<String> =
                        self.names.iter().map(|n| n.name.clone()).collect();
                    return Err(Box::new(Error::syntax(
                        format!("Variable \"{}\" is not valid.", name),
                        token.cursor,
                        self.stream.expression(),
                        Some(name),
                        Some(&proposals),
                    )));
                }
                // is the name used in the compiled code different
                // from the name used in the expression?
                Some(n) => n.compiled.clone().unwrap_or_else(|| name.to_owned()),
            }
        } else {
            name.to_owned()
        };
        self.mark_token(start);
        self.push(Node::Name(compiled_name));
        Ok(Primary::Operand)
    }

    fn finish_unary(&mut self, start: usize) {
        let operand = self.pop();
        let operator = self.stream.tokens()[start].str_value();
        self.nodes.push(Node::unary(operator, operand));
        self.mark(start, Some(start));
    }

    fn finish_function(&mut self, start: usize, count: usize) {
        let arguments = self.pop_list(count);
        let name = self.stream.tokens()[start].str_value();
        self.nodes.push(Node::function(name, arguments));
        self.mark(start, Some(start));
    }

    fn parse_conditional_expression(&mut self, start: usize) -> Step {
        while self.cur_is_punct("??") {
            let operator_at = self.begin_coalesce()?;
            self.parse_expression(0)?;
            self.finish_coalesce(start, operator_at);
        }
        while self.cur_is_punct("?") {
            let operator_at = self.begin_ternary()?;
            let has_then = !self.cur_is_punct(":");
            if has_then {
                self.parse_expression(0)?;
                if self.cur_is_punct(":") {
                    self.advance()?;
                    self.parse_expression(0)?;
                } else {
                    self.push_missing_else();
                }
            } else {
                self.advance()?;
                self.parse_expression(0)?;
            }
            self.finish_ternary(start, operator_at, has_then);
        }
        Ok(())
    }

    fn begin_coalesce(&mut self) -> Step<usize> {
        self.enter_nesting_level()?;
        let operator_at = self.pos();
        self.advance()?;
        Ok(operator_at)
    }

    fn finish_coalesce(&mut self, start: usize, operator_at: usize) {
        let fallback = self.pop();
        let value = self.pop();
        self.push(Node::null_coalesce(value, fallback));
        self.mark(start, Some(operator_at));
    }

    fn begin_ternary(&mut self) -> Step<usize> {
        self.enter_nesting_level()?;
        let operator_at = self.pos();
        let question_cursor = self.cur().cursor;
        self.advance()?;
        if self.is_strict() && self.cur_is_punct(":") {
            return Err(Box::new(self.err(
                "The \"?:\" operator is not available in the Strict dialect",
                question_cursor,
            )));
        }
        Ok(operator_at)
    }

    /// `a ? b`: the `null` the source leaves out.
    fn push_missing_else(&mut self) {
        self.push(Node::constant(Value::Null));
        self.mark_empty_after();
    }

    fn finish_ternary(&mut self, start: usize, operator_at: usize, has_then: bool) {
        let otherwise = self.pop();
        let then = has_then.then(|| self.pop());
        let condition = self.pop();
        self.push(Node::conditional(condition, then, otherwise));
        self.mark(start, Some(operator_at));
    }

    /// Consumes the `,` between two items of a literal; `false` at its end.
    fn next_item(&mut self, close: &str, message: &str, first: &mut bool) -> Step<bool> {
        if self.cur_is_punct(close) {
            return Ok(false);
        }
        if !*first {
            self.expect_punct(",", Some(message))?;
            // trailing ,?
            if self.cur_is_punct(close) {
                return Ok(false);
            }
        }
        *first = false;
        Ok(true)
    }

    /// Adds the node(s) on top of the stack to the literal below them.
    fn add_item(&mut self, keyed: bool) {
        let value = self.pop();
        let key = keyed.then(|| self.pop());
        match self.nodes.last_mut() {
            Some(Node::Array(array)) => array.add_element(value, key),
            _ => unreachable!("items follow their literal"),
        }
    }

    fn parse_array_expression(&mut self) -> Step {
        self.expect_punct("[", Some("An array element was expected"))?;
        self.push(Node::array(ArrayNode::new()));
        let mut first = true;
        while self.next_item(
            "]",
            "An array element must be followed by a comma",
            &mut first,
        )? {
            let (recorded, value_start) = (self.recorded(), self.pos());
            self.parse_expression(0)?;
            self.add_item(false);
            self.mark_list_key(recorded, value_start);
        }
        self.expect_punct("]", Some("An opened array is not properly closed"))
    }

    fn parse_hash_expression(&mut self) -> Step {
        self.expect_punct("{", Some("A hash element was expected"))?;
        self.push(Node::array(ArrayNode::new()));
        let mut first = true;
        while self.next_item("}", "A hash value must be followed by a comma", &mut first)? {
            if !self.simple_hash_key()? {
                self.parse_expression(0)?;
            }
            self.expect_punct(":", Some("A hash key must be followed by a colon (:)"))?;
            self.parse_expression(0)?;
            self.add_item(true);
        }
        self.expect_punct("}", Some("An opened hash is not properly closed"))
    }

    /// A hash key can be:
    ///
    /// * a number -- 12
    /// * a string -- 'a'
    /// * a name, which is equivalent to a string -- a
    /// * an expression, which must be enclosed in parentheses -- (1 + 2)
    ///
    /// Parses the first three; `false` leaves an expression to the caller.
    fn simple_hash_key(&mut self) -> Step<bool> {
        let current = self.cur().clone();
        if matches!(
            current.kind,
            TokenType::String | TokenType::Name | TokenType::Number
        ) {
            let at = self.pos();
            let value = self.literal_value(&current)?;
            self.advance()?;
            self.mark_token(at);
            self.push(Node::constant(value));
            return Ok(true);
        }
        if current.test(TokenType::Punctuation, Some("(")) {
            return Ok(false);
        }
        if self.is_js() {
            // the TS error carries no expression text
            return Err(Box::new(Error::syntax(
                format!(
                    "A hash key must be a quoted string, a number, a name, or an expression enclosed in parentheses (unexpected token \"{}\" with value \"{}\").",
                    current.kind, current.value
                ),
                current.cursor,
                "",
                None,
                None,
            )));
        }
        Err(Box::new(self.err(
            format!(
                "A hash key must be a quoted string, a number, a name, or an expression enclosed in parentheses (unexpected token \"{}\" of value \"{}\".",
                current.kind, current.value
            ),
            current.cursor,
        )))
    }

    /// Parses the `.`, `?.` and `[` accesses of the node on top of the stack.
    fn parse_postfix_expression(&mut self, start: usize) -> Step {
        loop {
            match self.begin_access(start)? {
                Access::End => return Ok(()),
                Access::Property => {}
                Access::Method { access_at } => {
                    let count = self.parse_arguments()?;
                    self.finish_method(start, access_at, count);
                }
                Access::Item {
                    access_at,
                    null_safe,
                } => {
                    self.parse_expression(0)?;
                    self.expect(TokenType::Punctuation, Some("]"), None)?;
                    self.finish_item(start, access_at, null_safe);
                }
            }
        }
    }

    fn begin_access(&mut self, start: usize) -> Step<Access> {
        let token = self.cur();
        if token.kind != TokenType::Punctuation {
            return Ok(Access::End);
        }
        let is_null_safe = match token.str_value() {
            "." => false,
            "?." => true,
            "[" => {
                let access_at = self.pos();
                self.enter_nesting_level()?;
                self.advance()?;
                return Ok(Access::Item {
                    access_at,
                    null_safe: false,
                });
            }
            _ => return Ok(Access::End),
        };
        let access_at = self.pos();
        self.enter_nesting_level()?;
        self.advance()?;
        let token = self.cur().clone();

        if token.test(TokenType::Punctuation, Some("[")) {
            if !is_null_safe {
                return Err(Box::new(self.err("Expected name.", token.cursor)));
            }
            self.advance()?;
            return Ok(Access::Item {
                access_at,
                null_safe: true,
            });
        }

        let name_at = self.pos();
        self.advance()?;
        // Operators like "not" and "matches" are valid method or property
        // names: the lexer sees them as operators first. Only operators that
        // start like a valid name are accepted.
        let valid_name = token.kind == TokenType::Name
            || (token.kind == TokenType::Operator
                && token
                    .str_value()
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_' || b >= 0x7f));
        if !valid_name {
            return Err(Box::new(self.err("Expected name.", token.cursor)));
        }
        self.push(Node::identifier(token.str_value(), is_null_safe));
        self.mark_token(name_at);
        if self.cur_is_punct("(") {
            return Ok(Access::Method { access_at });
        }
        self.finish_attribute(start, access_at, Vec::new(), GetAttrType::Property);
        Ok(Access::Property)
    }

    fn finish_method(&mut self, start: usize, access_at: usize, count: usize) {
        let arguments = self.pop_list(count);
        self.finish_attribute(start, access_at, arguments, GetAttrType::Method);
    }

    /// Builds a property or method access from the object and the name on top
    /// of the stack.
    fn finish_attribute(
        &mut self,
        start: usize,
        access_at: usize,
        arguments: Vec<Node>,
        kind: GetAttrType,
    ) {
        let attribute = self.pop();
        let object = self.pop();
        self.push(Node::get_attr(object, attribute, arguments, kind, false));
        self.mark(start, Some(access_at));
    }

    fn finish_item(&mut self, start: usize, access_at: usize, null_safe: bool) {
        let index = self.pop();
        let object = self.pop();
        self.push(Node::get_attr(
            object,
            index,
            Vec::new(),
            GetAttrType::Array,
            null_safe,
        ));
        self.mark(start, Some(access_at));
    }

    /// Parses `(a, b)`, pushing the arguments: how many there are.
    fn parse_arguments(&mut self) -> Step<usize> {
        let mut count = 0;
        self.expect_punct(
            "(",
            Some("A list of arguments must begin with an opening parenthesis"),
        )?;
        while !self.cur_is_punct(")") {
            if count > 0 {
                self.expect_punct(",", Some("Arguments must be separated by a comma"))?;
            }
            self.parse_expression(0)?;
            count += 1;
        }
        self.expect_punct(
            ")",
            Some("A list of arguments must be closed by a parenthesis"),
        )?;
        Ok(count)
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
