//! Evaluation of the AST, following PHP semantics.

use crate::compiler::matches_checked_with;
use crate::error::{Error, Result};
use crate::function::{Dialect, Functions};
use crate::jsops;
use crate::limits::{Budget, EvalContext};
use crate::node::{GetAttrNode, GetAttrType, Node};
use crate::ops;
use crate::pcre::RegexLimits;
use crate::policy::{AccessPolicy, UNKNOWN_SEGMENT};
use crate::strictops;
use crate::value::{float_to_int, ArrayBuilder, Key, Value, Values};
use std::borrow::Cow;

static ALLOW_ALL: AccessPolicy = AccessPolicy::ALLOW_ALL;

impl Node {
    /// Evaluates the node with the registered functions and variables.
    ///
    /// This is [`evaluate_with`](Self::evaluate_with) under the compatible
    /// defaults: `ExecutionLimits::default()` and an `AccessPolicy` that
    /// allows everything.
    pub fn evaluate(&self, functions: &Functions, values: &Values) -> Result<Value> {
        let budget = Budget::DEFAULT;
        let ctx = EvalContext::new(functions, values, &budget, &ALLOW_ALL);
        self.evaluate_with(&ctx)
    }

    /// Evaluates the node, charging the budget of `ctx` and enforcing its
    /// access policy.
    ///
    /// Each node evaluated is one operation; function, property and method
    /// calls are also counted on their own; the values built are measured
    /// against the size limits. The budget can be read afterwards.
    ///
    /// ```
    /// use expression_language::{Budget, Error, EvalContext, ExecutionLimits, ExpressionLanguage, LimitKind, Values};
    /// use expression_language::policy::AccessPolicy;
    ///
    /// let el = ExpressionLanguage::new();
    /// let parsed = el.parse("1 + 2 + 3 + 4", &[], 0).unwrap();
    ///
    /// let limits = ExecutionLimits::default().with_max_operations(3);
    /// let budget = Budget::new(&limits);
    /// let (values, policy) = (Values::new(), AccessPolicy::allow_all());
    /// let ctx = EvalContext::new(el.functions(), &values, &budget, &policy);
    /// match parsed.nodes().evaluate_with(&ctx).unwrap_err() {
    ///     Error::Limit(e) => assert_eq!(e.limit, LimitKind::MaxOperations),
    ///     other => panic!("{other:?}"),
    /// }
    /// ```
    pub fn evaluate_with(&self, ctx: &EvalContext<'_>) -> Result<Value> {
        // the common case, where only the operations are counted
        if ctx.budget.needs_inspection() {
            return self.evaluate_inspected(ctx);
        }
        ctx.budget.tick()?;
        self.eval_node(ctx)
    }

    /// [`evaluate_with`](Self::evaluate_with) when the depth is tracked or
    /// the values are measured.
    #[inline(never)]
    fn evaluate_inspected(&self, ctx: &EvalContext<'_>) -> Result<Value> {
        match self {
            // the nodes without children: no level to enter
            Node::Name(name) => {
                ctx.budget.enter_leaf()?;
                // measured before it is cloned: a huge variable is never copied
                match ctx.values.get(name) {
                    Some(v) => {
                        ctx.budget.inspect(v)?;
                        Ok(v.clone())
                    }
                    None => missing_variable(ctx, name),
                }
            }
            Node::Constant(c) => {
                ctx.budget.enter_leaf()?;
                ctx.budget.inspect(&c.value)?;
                Ok(c.value.clone())
            }
            _ => {
                ctx.budget.enter()?;
                let result = self.eval_node(ctx);
                ctx.budget.leave();
                if !self.passes_values_through() {
                    let value = result?;
                    ctx.budget.inspect(&value)?;
                    return Ok(value);
                }
                result
            }
        }
    }

    /// Whether the node returns a value one of its children produced (and
    /// that was measured there).
    fn passes_values_through(&self) -> bool {
        matches!(self, Node::Conditional { .. } | Node::NullCoalesce { .. })
    }

    /// The evaluation proper, once the operation is charged.
    fn eval_node(&self, ctx: &EvalContext<'_>) -> Result<Value> {
        match self {
            Node::Constant(c) => Ok(c.value.clone()),
            // the one dispatch point of the Strict dialect (see `strictops`)
            _ if ctx.functions.dialect() == Dialect::Strict => strictops::eval_node(self, ctx),
            Node::Name(name) => match ctx.values.get(name) {
                Some(v) => Ok(v.clone()),
                None => Ok(Value::Null),
            },
            Node::NullCoalescedName(_) => Ok(Value::Null),
            Node::Unary { operator, node } => {
                let value = node.evaluate_with(ctx)?;
                evaluate_unary(operator, value, ctx.functions.dialect() == Dialect::Js)
            }
            Node::Binary {
                operator,
                left,
                right,
            } => evaluate_binary(operator, left, right, ctx),
            Node::Conditional {
                expr1,
                expr2,
                expr3,
            } => {
                let value = expr1.evaluate_with(ctx)?;
                let truthy = if ctx.functions.dialect() == Dialect::Js {
                    ops::js_truthy(&value)
                } else {
                    ops::to_bool(&value)
                };
                if truthy {
                    match expr2 {
                        None => Ok(value),
                        Some(e) => e.evaluate_with(ctx),
                    }
                } else {
                    expr3.evaluate_with(ctx)
                }
            }
            Node::NullCoalesce { expr1, expr2 } => {
                let value = expr1.evaluate_with(ctx)?;
                if value.is_null() {
                    expr2.evaluate_with(ctx)
                } else {
                    Ok(value)
                }
            }
            Node::Function { name, arguments } => evaluate_function(name, arguments, ctx),
            Node::GetAttr(g) => {
                // this node was charged by the caller, the links below charge themselves
                let mut short_circuited = false;
                evaluate_link(g, ctx, &mut short_circuited).map(Cow::into_owned)
            }
            Node::Array(a) => evaluate_array(a, ctx),
        }
    }
}

fn evaluate_unary(operator: &str, value: Value, js: bool) -> Result<Value> {
    match operator {
        "not" | "!" if js => Ok(Value::Bool(!ops::js_truthy(&value))),
        "not" | "!" => Ok(Value::Bool(!ops::to_bool(&value))),
        "+" if js => jsops::plus(&value),
        "-" if js => jsops::neg(&value),
        "~" if js => jsops::bit_not(&value),
        "+" => ops::plus(&value),
        "-" => ops::neg(&value),
        "~" => ops::bit_not(&value),
        _ => Ok(value),
    }
}

/// A variable that is not in the values: `null`, except in the Strict
/// dialect, where reading it is an error.
#[cold]
#[inline(never)]
pub(crate) fn missing_variable(ctx: &EvalContext<'_>, name: &str) -> Result<Value> {
    if ctx.functions.dialect() == Dialect::Strict {
        Err(strictops::undefined_variable(name))
    } else {
        Ok(Value::Null)
    }
}

pub(crate) fn evaluate_function(
    name: &str,
    arguments: &[Node],
    ctx: &EvalContext<'_>,
) -> Result<Value> {
    if ctx.policy.restricts_functions() {
        ctx.policy.check_function(name)?;
    }
    let mut args = Vec::with_capacity(arguments.len());
    for a in arguments {
        args.push(a.evaluate_with(ctx)?);
    }
    // right before host code runs: a cancellation point
    ctx.budget.function_call()?;
    if ctx.policy.restricts_constants() && matches!(name, "constant" | "enum") {
        if let Some(Value::String(constant)) = args.first() {
            ctx.policy.check_constant(constant)?;
        }
    }
    let function = ctx
        .functions
        .get(name)
        .ok_or_else(|| Error::Logic(format!("The function \"{}\" does not exist.", name)))?;
    (function.evaluator())(ctx.values, &args)
}

fn evaluate_array(a: &crate::node::ArrayNode, ctx: &EvalContext<'_>) -> Result<Value> {
    ctx.budget.check_array_len(a.pairs().len())?;
    let mut result = ArrayBuilder::with_capacity(a.pairs().len());
    for (k, v) in a.pairs() {
        let key = Key::from_value(&k.evaluate_with(ctx)?)?;
        result.insert(key, v.evaluate_with(ctx)?);
    }
    Ok(Value::Array(result.build()))
}

/// Evaluates an operand of a binary operator. A variable is borrowed from the
/// values instead of being cloned (it is charged and measured exactly as
/// [`Node::evaluate_with`] charges a variable): the operators only look at
/// their operands, and a long string is not copied to be searched.
pub(crate) fn operand<'v>(node: &Node, ctx: &EvalContext<'v>) -> Result<Cow<'v, Value>> {
    let Node::Name(name) = node else {
        return node.evaluate_with(ctx).map(Cow::Owned);
    };
    #[cfg(test)]
    if tests::NAIVE_OPERANDS.with(std::cell::Cell::get) {
        return node.evaluate_with(ctx).map(Cow::Owned);
    }
    if ctx.budget.needs_inspection() {
        ctx.budget.enter_leaf()?;
        match ctx.values.get(name) {
            Some(v) => {
                ctx.budget.inspect(v)?;
                Ok(Cow::Borrowed(v))
            }
            None => missing_variable(ctx, name).map(Cow::Owned),
        }
    } else {
        ctx.budget.tick()?;
        match ctx.values.get(name) {
            Some(v) => Ok(Cow::Borrowed(v)),
            None => missing_variable(ctx, name).map(Cow::Owned),
        }
    }
}

fn evaluate_binary<'v>(
    op: &str,
    left: &Node,
    right: &Node,
    ctx: &EvalContext<'v>,
) -> Result<Value> {
    let l = operand(left, ctx)?;
    let js = ctx.functions.dialect() == Dialect::Js;

    // short-circuit operators
    if js {
        // JavaScript: `||` and `&&` return one of their operands
        match op {
            "or" | "||" => {
                return if ops::js_truthy(&l) {
                    Ok(l.into_owned())
                } else {
                    right.evaluate_with(ctx)
                }
            }
            "and" | "&&" => {
                return if ops::js_truthy(&l) {
                    right.evaluate_with(ctx)
                } else {
                    Ok(l.into_owned())
                }
            }
            "xor" => {
                let r = operand(right, ctx)?;
                return Ok(Value::Bool(ops::js_truthy(&l) != ops::js_truthy(&r)));
            }
            _ => {}
        }
    }
    match op {
        "or" | "||" => {
            return Ok(Value::Bool(
                ops::to_bool(&l) || ops::to_bool(&*operand(right, ctx)?),
            ))
        }
        "and" | "&&" => {
            return Ok(Value::Bool(
                ops::to_bool(&l) && ops::to_bool(&*operand(right, ctx)?),
            ))
        }
        "xor" => {
            return Ok(Value::Bool(
                ops::to_bool(&l) ^ ops::to_bool(&*operand(right, ctx)?),
            ))
        }
        _ => {}
    }

    // `x in a..b`: the range is not built when it is a run of integers
    if matches!(op, "in" | "not in") && in_range_fast_path() {
        if let Node::Binary {
            operator,
            left: first,
            right: last,
        } = right
        {
            if operator == ".." {
                let found = evaluate_in_range(&l, first, last, js, ctx)?;
                return Ok(Value::Bool(found == (op == "in")));
            }
        }
    }

    let r = operand(right, ctx)?;
    if js {
        match op {
            "in" => return Ok(Value::Bool(ops::js_in_array(&l, &r)?)),
            "not in" => return Ok(Value::Bool(!ops::js_in_array(&l, &r)?)),
            ".." => return ops::js_range_with(&l, &r, ctx.budget),
            "===" => return Ok(Value::Bool(ops::js_strict_eq(&l, &r))),
            "!==" => return Ok(Value::Bool(!ops::js_strict_eq(&l, &r))),
            "~" => {
                let (left, right) = (ops::js_to_string(&l), ops::js_to_string(&r));
                ctx.budget
                    .check_string_len(left.len().saturating_add(right.len()))?;
                return Ok(Value::String(format!("{}{}", left, right)));
            }
            "matches" => {
                let subject = if l.is_null() {
                    String::new()
                } else {
                    ops::js_to_string(&l)
                };
                return Ok(Value::Bool(ops::js_matches_with(
                    &ops::js_to_string(&r),
                    &subject,
                    &RegexLimits::from_limits(ctx.budget.limits()),
                )?));
            }
            "+" => {
                if let (Value::String(a), Value::String(b)) = (&*l, &*r) {
                    ctx.budget
                        .check_string_len(a.len().saturating_add(b.len()))?;
                }
                return jsops::add(&l, &r);
            }
            "-" => return jsops::sub(&l, &r),
            "*" => return jsops::mul(&l, &r),
            "**" => return jsops::pow(&l, &r),
            "/" | "%" if is_zero(&r, true) => {
                return Err(Error::DivisionByZero(
                    if op == "/" {
                        "Division by zero."
                    } else {
                        "Modulo by zero."
                    }
                    .into(),
                ))
            }
            "/" => return jsops::div(&l, &r),
            "%" => return jsops::modulo(&l, &r),
            "==" => return Ok(Value::Bool(jsops::loose_eq(&l, &r))),
            "!=" => return Ok(Value::Bool(!jsops::loose_eq(&l, &r))),
            "<" | ">" | "<=" | ">=" => return Ok(Value::Bool(jsops::compare(op, &l, &r))),
            "|" | "^" | "&" | "<<" | ">>" => return jsops::bit_op(op, &l, &r),
            _ => {}
        }
    }
    match op {
        "in" => Ok(Value::Bool(ops::in_array_strict(&l, &r)?)),
        "not in" => Ok(Value::Bool(!ops::in_array_strict(&l, &r)?)),
        "**" => ops::pow(&l, &r),
        ".." => ops::range_with(&l, &r, ctx.budget),
        "contains" | "starts with" | "ends with" => {
            let (func, arg1) = match op {
                "contains" => ("str_contains", "haystack"),
                "starts with" => ("str_starts_with", "haystack"),
                _ => ("str_ends_with", "haystack"),
            };
            let haystack = ops::string_arg(&l, func, 1, arg1)?;
            let needle = ops::string_arg(&r, func, 2, "needle")?;
            Ok(Value::Bool(match op {
                "contains" => haystack.contains(&needle),
                "starts with" => haystack.starts_with(&needle),
                _ => haystack.ends_with(&needle),
            }))
        }
        "|" | "^" | "&" | "<<" | ">>" => ops::bit_op(op, &l, &r),
        "==" => Ok(Value::Bool(ops::loose_eq(&l, &r))),
        "===" => Ok(Value::Bool(ops::strict_eq(&l, &r))),
        "!=" => Ok(Value::Bool(!ops::loose_eq(&l, &r))),
        "!==" => Ok(Value::Bool(!ops::strict_eq(&l, &r))),
        "<" => Ok(Value::Bool(ops::less(&l, &r))),
        ">" => Ok(Value::Bool(ops::greater(&l, &r))),
        ">=" => Ok(Value::Bool(ops::greater_eq(&l, &r))),
        "<=" => Ok(Value::Bool(ops::less_eq(&l, &r))),
        "+" => ops::add(&l, &r),
        "-" => ops::sub(&l, &r),
        "~" => ops::concat_with(&l, &r, ctx.budget),
        "*" => ops::mul(&l, &r),
        "/" => {
            if is_zero(&r, js) {
                return Err(Error::DivisionByZero("Division by zero.".into()));
            }
            ops::div(&l, &r)
        }
        "%" => {
            if is_zero(&r, js) {
                return Err(Error::DivisionByZero("Modulo by zero.".into()));
            }
            ops::modulo(&l, &r)
        }
        "matches" => {
            let regexp = match &*r {
                Value::Null | Value::Array(_) | Value::Object(_) => {
                    return Err(Error::Type(format!(
                        "Symfony\\Component\\ExpressionLanguage\\Node\\BinaryNode::evaluateMatches(): Argument #1 ($regexp) must be of type string, {} given",
                        r.zend_type_name()
                    )))
                }
                other => ops::to_php_string(other)?,
            };
            let subject = match &*l {
                Value::Null => String::new(),
                Value::Array(_) => {
                    return Err(Error::Type(format!(
                        "Symfony\\Component\\ExpressionLanguage\\Node\\BinaryNode::evaluateMatches(): Argument #2 ($str) must be of type ?string, {} given",
                        l.zend_type_name()
                    )))
                }
                other => ops::to_php_string(other)?,
            };
            Ok(Value::Int(i64::from(matches_checked_with(
                &regexp,
                &subject,
                &RegexLimits::from_limits(ctx.budget.limits()),
            )?)))
        }
        other if js => Err(Error::Php(format!("Operator \"{}\" not supported.", other))),
        other => Err(Error::Logic(format!(
            "\"{}\" does not support the \"{}\" operator.",
            "Symfony\\Component\\ExpressionLanguage\\Node\\BinaryNode", other
        ))),
    }
}

/// Whether `x in a..b` may skip building `a..b`. Always, except in this
/// crate's own tests, which compare it with the plain evaluation.
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn in_range_fast_path() -> bool {
    true
}

#[cfg(test)]
pub(crate) fn in_range_fast_path() -> bool {
    !tests::NAIVE_IN_RANGE.with(std::cell::Cell::get)
}

/// `needle in first..last`, the right operand being the `..` node whose
/// operands are `first` and `last`.
///
/// Everything the plain evaluation of that node does is done in the same
/// order: it is charged as an operation, its two operands are evaluated, the
/// range is validated (types, range cap, array and size limits, so the same
/// errors come out) and the size of the array it would be is measured. Only
/// the array itself is not built when the range is a run of integers, as
/// every range of integers is: the answer is a comparison with its ends.
/// Float, character and fractional ranges are built and searched as usual.
fn evaluate_in_range(
    needle: &Value,
    first: &Node,
    last: &Node,
    js: bool,
    ctx: &EvalContext<'_>,
) -> Result<bool> {
    let budget = ctx.budget;
    // the `..` node, as `evaluate_with` charges it
    let measured = budget.needs_inspection();
    if measured {
        budget.enter()?;
    } else {
        budget.tick()?;
    }
    let plan = (|| {
        let start = first.evaluate_with(ctx)?;
        let end = last.evaluate_with(ctx)?;
        if js {
            ops::js_range_plan(&start, &end, budget)
        } else {
            ops::range_plan(&start, &end, budget)
        }
    })();
    if measured {
        budget.leave();
    }
    let plan = plan?;

    if let Some((min, max, count)) = plan.int_run() {
        if measured {
            budget.inspect_int_list(count)?;
        }
        return Ok(if js {
            // `Array.prototype.includes()` on integers: any number equal to one of them
            matches!(needle, Value::Int(_) | Value::Float(_)) && {
                let n = ops::js_to_number(needle);
                n >= min as f64 && n <= max as f64 && n.fract() == 0.0
            }
        } else {
            // `in_array(..., true)`: only an integer is identical to an integer
            matches!(needle, Value::Int(n) if (min..=max).contains(n))
        });
    }

    let range = plan.materialise();
    if measured {
        budget.inspect(&range)?;
    }
    if js {
        ops::js_in_array(needle, &range)
    } else {
        ops::in_array_strict(needle, &range)
    }
}

/// The divisor check: PHP's `0 == $right`, JavaScript's `right === 0`.
fn is_zero(r: &Value, js: bool) -> bool {
    if js {
        matches!(r, Value::Int(0)) || matches!(r, Value::Float(f) if *f == 0.0)
    } else {
        ops::loose_eq(&Value::Int(0), r)
    }
}

pub(crate) fn attribute_name(g: &GetAttrNode) -> String {
    match &g.attribute {
        Node::Constant(c) => ops::to_php_string(&c.value).unwrap_or_default(),
        _ => String::new(),
    }
}

pub(crate) fn attribute_is_null_safe(g: &GetAttrNode) -> bool {
    matches!(&g.attribute, Node::Constant(c) if c.is_null_safe)
}

/// The dotted path of the chain below an access, for the policy: variables,
/// properties, methods and constant keys are known, anything else is an
/// unknown segment (which only a `*` of a pattern matches).
fn access_path(node: &Node) -> String {
    match node {
        Node::Name(name) | Node::NullCoalescedName(name) => name.clone(),
        Node::GetAttr(g) => {
            let base = access_path(&g.node);
            match g.kind {
                GetAttrType::Property | GetAttrType::Method => {
                    format!("{}.{}", base, attribute_name(g))
                }
                GetAttrType::Array => match &g.attribute {
                    Node::Constant(c) => format!(
                        "{}.{}",
                        base,
                        ops::to_php_string(&c.value).unwrap_or_default()
                    ),
                    _ => format!("{}.{}", base, UNKNOWN_SEGMENT),
                },
            }
        }
        _ => UNKNOWN_SEGMENT.to_owned(),
    }
}

/// `path.name` for the member a [`GetAttrNode`] reads.
pub(crate) fn member_path(g: &GetAttrNode, name: &str) -> String {
    format!("{}.{}", access_path(&g.node), name)
}

/// A key of an offset read, as the name the policy sees.
pub(crate) fn key_name(key: &Value) -> String {
    ops::to_php_string(key).unwrap_or_default()
}

/// Evaluates `a.b`, `a.b()` and `a[b]` chains. A variable at the base of the
/// chain is borrowed, not cloned, and so are the elements of arrays read from
/// it: indexing a big array does not copy it.
fn evaluate_chain<'v>(
    g: &GetAttrNode,
    ctx: &EvalContext<'v>,
    short_circuited: &mut bool,
) -> Result<Cow<'v, Value>> {
    // each link of the chain is a node of the tree
    ctx.budget.enter()?;
    let result = evaluate_link(g, ctx, short_circuited);
    ctx.budget.leave();
    result
}

fn evaluate_link<'v>(
    g: &GetAttrNode,
    ctx: &EvalContext<'v>,
    short_circuited: &mut bool,
) -> Result<Cow<'v, Value>> {
    let functions = ctx.functions;
    let null_safe = g.is_null_safe;
    let value: Cow<'v, Value> = match &g.node {
        Node::GetAttr(inner) => evaluate_chain(inner, ctx, short_circuited)?,
        Node::Name(name) => {
            ctx.budget.enter()?;
            ctx.budget.leave();
            match ctx.values.get(name) {
                Some(v) => Cow::Borrowed(v),
                None => Cow::Owned(Value::Null),
            }
        }
        other => Cow::Owned(other.evaluate_with(ctx)?),
    };

    match g.kind {
        GetAttrType::Property => {
            if value.is_null() && (attribute_is_null_safe(g) || g.is_null_coalesce) {
                *short_circuited = true;
                return Ok(Cow::Owned(Value::Null));
            }
            if value.is_null() && *short_circuited {
                return Ok(Cow::Owned(Value::Null));
            }
            let name = attribute_name(g);
            if ctx.policy.restricts_properties() {
                ctx.policy.check_property(&member_path(g, &name), &name)?;
            }
            if functions.dialect() == Dialect::Js {
                // `value?.[property] ?? null` inside `??`, a plain
                // `value[property]` on anything that is an object
                if g.is_null_coalesce || matches!(*value, Value::Array(_) | Value::Object(_)) {
                    ctx.budget.property_access()?;
                    return Ok(Cow::Owned(js_property(&value, &name)));
                }
                return Err(Error::Runtime(format!(
                    "Unable to get property \"{}\" of non-object \"{}\".",
                    g.attribute.dump(),
                    g.node.dump()
                )));
            }
            let Value::Object(object) = &*value else {
                if g.is_null_coalesce {
                    return Ok(Cow::Owned(Value::Null));
                }
                return Err(Error::Runtime(format!(
                    "Unable to get property \"{}\" of non-object \"{}\".",
                    g.attribute.dump(),
                    g.node.dump()
                )));
            };
            ctx.budget.property_access()?;
            Ok(Cow::Owned(
                object.get_property(&name).unwrap_or(Value::Null),
            ))
        }
        GetAttrType::Method => {
            if value.is_null() && attribute_is_null_safe(g) {
                *short_circuited = true;
                return Ok(Cow::Owned(Value::Null));
            }
            if value.is_null() && *short_circuited {
                return Ok(Cow::Owned(Value::Null));
            }
            let name = attribute_name(g);
            if ctx.policy.restricts_methods() {
                ctx.policy.check_method(&member_path(g, &name), &name)?;
            }
            let Value::Object(object) = &*value else {
                return Err(Error::Runtime(format!(
                    "Unable to call method \"{}\" of non-object \"{}\".",
                    g.attribute.dump(),
                    g.node.dump()
                )));
            };
            let mut args = Vec::with_capacity(g.arguments.len());
            for a in &g.arguments {
                args.push(a.evaluate_with(ctx)?);
            }
            // right before host code runs: a cancellation point
            ctx.budget.method_call()?;
            match object.call_method(&name, &args) {
                Some(result) => result.map(Cow::Owned),
                None => Err(Error::Runtime(format!(
                    "Unable to call method \"{}\" of object \"{}\".",
                    name,
                    object.class_name()
                ))),
            }
        }
        GetAttrType::Array => {
            if value.is_null() && (null_safe || *short_circuited) {
                *short_circuited = true;
                return Ok(Cow::Owned(Value::Null));
            }
            let is_object = matches!(&*value, Value::Object(_));
            let accessible = match &*value {
                Value::Array(_) => true,
                Value::Object(o) => o.is_array_access(),
                _ => false,
            };
            if !accessible && (!g.is_null_coalesce || is_object) {
                return Err(Error::Runtime(format!(
                    "Unable to get an item of non-array \"{}\".",
                    g.node.dump()
                )));
            }
            let key = g.attribute.evaluate_with(ctx)?;
            match value {
                Cow::Borrowed(Value::Array(a)) => {
                    let k = Key::from_value(&key)?;
                    Ok(match a.get(&k) {
                        Some(v) => Cow::Borrowed(v),
                        None => Cow::Owned(Value::Null),
                    })
                }
                Cow::Owned(Value::Array(a)) => ops::array_get(&a, &key).map(Cow::Owned),
                other => match &*other {
                    Value::Object(o) => {
                        if ctx.policy.restricts_properties() {
                            let name = key_name(&key);
                            ctx.policy.check_property(&member_path(g, &name), &name)?;
                        }
                        ctx.budget.property_access()?;
                        o.offset_get(&key).map(Cow::Owned)
                    }
                    Value::String(s)
                        if g.is_null_coalesce && functions.dialect() == Dialect::Js =>
                    {
                        Ok(Cow::Owned(js_string_offset(s, &key)))
                    }
                    Value::String(s) if g.is_null_coalesce => {
                        string_offset(s, &key).map(Cow::Owned)
                    }
                    _ => Ok(Cow::Owned(Value::Null)),
                },
            }
        }
    }
}

/// `"abc"[1] ?? null`, with the keys PHP takes as a string offset: integers,
/// booleans, floats, `null` and strings that start like an integer.
fn string_offset(s: &str, key: &Value) -> Result<Value> {
    let i = match key {
        Value::Int(i) => *i,
        Value::Null => 0,
        Value::Bool(b) => i64::from(*b),
        Value::Float(f) => float_to_int(*f),
        Value::String(k) => match ops::parse_numeric_prefix(k) {
            Some((ops::Num::Int(i), _)) => i,
            _ => return Ok(Value::Null),
        },
        other => {
            return Err(Error::Type(format!(
                "Cannot access offset of type {} on string",
                other.type_name()
            )))
        }
    };
    let bytes = s.as_bytes();
    let idx = if i < 0 {
        (bytes.len() as i64).saturating_add(i)
    } else {
        i
    };
    if idx < 0 || idx as usize >= bytes.len() {
        return Ok(Value::Null);
    }
    let idx = idx as usize;
    Ok(Value::String(
        String::from_utf8_lossy(&bytes[idx..=idx]).into_owned(),
    ))
}

/// JavaScript's `value[property]` for a property name: `length` and indexes
/// of strings, `length` and keys of arrays, properties of objects. A missing
/// property is `undefined`, which this crate represents as `null`.
fn js_property(value: &Value, name: &str) -> Value {
    match value {
        Value::String(s) if name == "length" => Value::Int(s.encode_utf16().count() as i64),
        Value::String(s) => js_string_offset(s, &Value::String(name.to_owned())),
        Value::Array(a) => match a.get(&Key::from_str(name)) {
            Some(v) => v.clone(),
            None if name == "length" && a.is_list() => Value::Int(a.len() as i64),
            None => Value::Null,
        },
        Value::Object(o) => o.get_property(name).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// `"abc"[1]`: the UTF-16 code unit at an index (an integer or a canonical
/// numeric string), `null` when out of range.
fn js_string_offset(s: &str, key: &Value) -> Value {
    let index = match key {
        Value::Int(i) => *i,
        Value::Float(f) if f.fract() == 0.0 => *f as i64,
        Value::String(k) => match k.parse::<i64>() {
            Ok(i) if i.to_string() == *k => i,
            _ => {
                return if k == "length" {
                    Value::Int(s.encode_utf16().count() as i64)
                } else {
                    Value::Null
                }
            }
        },
        _ => return Value::Null,
    };
    if index < 0 {
        return Value::Null;
    }
    match s.encode_utf16().nth(index as usize) {
        Some(unit) => Value::String(String::from_utf16_lossy(&[unit])),
        None => Value::Null,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::language::ExpressionLanguage;
    use crate::limits::{ExecutionLimits, ExecutionReport};
    use crate::parser::Name;
    use std::cell::Cell;

    thread_local! {
        /// Makes `x in a..b` build the range, like it did before it was optimised.
        pub(crate) static NAIVE_IN_RANGE: Cell<bool> = const { Cell::new(false) };
        /// Makes the operands that are variables be cloned, like they were before they were borrowed.
        pub(crate) static NAIVE_OPERANDS: Cell<bool> = const { Cell::new(false) };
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
        fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
            &items[self.below(items.len() as u64) as usize]
        }
        fn limit(&mut self, choices: &[usize]) -> Option<usize> {
            match self.below(3) {
                0 => None,
                _ => Some(*self.pick(choices)),
            }
        }
    }

    fn random_limits(rng: &mut Rng) -> ExecutionLimits {
        ExecutionLimits::unlimited()
            .with_max_operations(rng.limit(&[1, 2, 3, 5, 8, 13, 21, 40]))
            .with_max_array_size(rng.limit(&[0, 1, 5, 50, 100, 101, 1000]))
            .with_max_total_size(
                rng.limit(&[0, 16, 17, 60, 64, 65, 500, 4_000, 4_864, 4_865, 20_000]),
            )
            .with_max_range_length(rng.limit(&[1, 2, 10, 100, 101, 1000]))
            .with_max_eval_depth(rng.limit(&[1, 2, 3, 5, 9]))
    }

    fn random_scalar(rng: &mut Rng) -> Value {
        match rng.below(14) {
            0 => Value::Int(0),
            1 => Value::Int(1),
            2 => Value::Int(7),
            3 => Value::Int(-3),
            4 => Value::Int(50),
            5 => Value::Int(100),
            6 => Value::Int(101),
            7 => Value::Float(7.0),
            8 => Value::Float(2.5),
            9 => Value::String("5".into()),
            10 => Value::String("m".into()),
            11 => Value::Bool(true),
            12 => Value::Null,
            _ => Value::Int(i64::MAX),
        }
    }

    fn run(
        el: &ExpressionLanguage,
        expression: &str,
        values: &Values,
        limits: &ExecutionLimits,
    ) -> (Result<Value>, ExecutionReport) {
        let names: Vec<Name> = values.keys().map(|k| Name::new(k.as_str())).collect();
        let parsed = el.parse(expression, &names, 0).unwrap();
        let budget = Budget::new(limits);
        let ctx = EvalContext::new(el.functions(), values, &budget, &ALLOW_ALL);
        let result = parsed.nodes().evaluate_with(&ctx);
        (result, budget.report())
    }

    fn same(a: &(Result<Value>, ExecutionReport), b: &(Result<Value>, ExecutionReport)) -> bool {
        let value_eq = match (&a.0, &b.0) {
            // `Debug`, not `==`: NaN is not identical to itself
            (Ok(x), Ok(y)) => format!("{x:?}") == format!("{y:?}"),
            (Err(x), Err(y)) => x == y,
            _ => false,
        };
        value_eq && a.1 == b.1
    }

    /// `x in a..b` must charge, measure and fail exactly like the evaluation that builds the range.
    #[test]
    fn in_range_is_charged_like_the_materialised_range() {
        let expressions = [
            "n in a..b",
            "n not in a..b",
            "n in 1..100",
            "n in 100..1",
            "n in a..a",
            "n in 1..b",
            "n in -5..5",
            "n in a..(b + 1)",
            "n in (a - 1)..b",
            "n in 'a'..'z'",
            "n in c..'z'",
            "(n in 1..100) and (n in 0..9)",
            "n in 1..100 ? 'yes' : 'no'",
            "[n in 1..10, n in 5..50]",
            "count([1..5]) + (n in 1..3 ? 1 : 0)",
            "n in 0..1000000",
            "n in 1..1000001",
            "n in -9223372036854775808..9223372036854775807",
            "n in 1.5..10",
            "n in 1..10.5",
            "n in 3..3",
        ];
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut compared = 0;
        let mut errors = 0;
        for dialect in [
            crate::Dialect::Php,
            crate::Dialect::Js,
            crate::Dialect::Strict,
        ] {
            let el = ExpressionLanguage::with_dialect(dialect);
            for _ in 0..4_000 {
                let mut values = Values::new();
                values.insert("n".into(), random_scalar(&mut rng));
                values.insert("a".into(), random_scalar(&mut rng));
                values.insert("b".into(), random_scalar(&mut rng));
                values.insert("c".into(), random_scalar(&mut rng));
                let limits = random_limits(&mut rng);
                let expression = *rng.pick(&expressions);
                NAIVE_IN_RANGE.with(|f| f.set(true));
                let naive = run(&el, expression, &values, &limits);
                NAIVE_IN_RANGE.with(|f| f.set(false));
                let fast = run(&el, expression, &values, &limits);
                assert!(
                    same(&naive, &fast),
                    "{dialect:?} {expression} with {values:?} under {limits:?}\nnaive: {naive:?}\nfast:  {fast:?}"
                );
                compared += 1;
                errors += usize::from(naive.0.is_err());
            }
        }
        // both outcomes are well represented
        assert!(
            compared > 0 && errors > 500 && errors < compared - 500,
            "{errors}/{compared}"
        );
    }

    /// A variable that is an operand is borrowed, charged and measured like the clone it replaces.
    #[test]
    fn borrowed_operands_are_charged_like_cloned_ones() {
        let expressions = [
            "a ~ b",
            "a == b",
            "a === b",
            "a < b",
            "a + b",
            "a contains b",
            "a starts with b",
            "a matches b",
            "a in b",
            "a not in b",
            "a and b",
            "a or b",
            "a xor b",
            "a && b",
            "a || b",
            "a ** 2 + b",
            "a ~ a ~ b ~ b",
            "(a ~ b) == (b ~ a)",
            "a .. b",
            "a / b",
            "a % b",
            "a | b",
            "a ?? b",
            "a ? b : a",
            "missing == a",
            "a + missing",
            "count(a) + count(b)",
        ];
        let mut rng = Rng(0x0DDB_A11D_EAD5_0001);
        let samples = |rng: &mut Rng| -> Value {
            match rng.below(8) {
                0 => Value::String("abc".into()),
                1 => Value::String("x".repeat(rng.below(80) as usize)),
                2 => Value::String("12".into()),
                3 => Value::list((0..rng.below(8) as i64).map(Value::Int)),
                4 => Value::Int(rng.below(9) as i64),
                5 => Value::Null,
                6 => Value::Bool(rng.below(2) == 0),
                _ => Value::Float(1.5),
            }
        };
        let mut compared = 0;
        for dialect in [
            crate::Dialect::Php,
            crate::Dialect::Js,
            crate::Dialect::Strict,
        ] {
            let el = ExpressionLanguage::with_dialect(dialect);
            for _ in 0..4_000 {
                let mut values = Values::new();
                values.insert("a".into(), samples(&mut rng));
                values.insert("b".into(), samples(&mut rng));
                let limits = random_limits(&mut rng)
                    .with_max_string_length(rng.limit(&[0, 3, 10, 40, 79, 80]));
                let expression = *rng.pick(&expressions);
                // `missing` is not declared: parse it with a name that is not a variable
                let names = [Name::new("a"), Name::new("b"), Name::new("missing")];
                let parsed = el.parse(expression, &names, 0).unwrap();
                let go = |naive: bool| {
                    NAIVE_OPERANDS.with(|f| f.set(naive));
                    let budget = Budget::new(&limits);
                    let ctx = EvalContext::new(el.functions(), &values, &budget, &ALLOW_ALL);
                    let result = parsed.nodes().evaluate_with(&ctx);
                    NAIVE_OPERANDS.with(|f| f.set(false));
                    (result, budget.report())
                };
                let (naive, borrowed) = (go(true), go(false));
                assert!(
                    same(&naive, &borrowed),
                    "{dialect:?} {expression} with {values:?} under {limits:?}\nnaive:    {naive:?}\nborrowed: {borrowed:?}"
                );
                compared += 1;
            }
        }
        assert_eq!(compared, 12_000);
    }

    /// The cap of the size accounting is replayed exactly, whatever is left of the budget.
    #[test]
    fn in_range_total_size_errors_report_the_same_total() {
        for dialect in [
            crate::Dialect::Php,
            crate::Dialect::Js,
            crate::Dialect::Strict,
        ] {
            let el = ExpressionLanguage::with_dialect(dialect);
            let mut values = Values::new();
            values.insert("n".into(), Value::Int(3));
            for max in 0..400 {
                for len in [1, 2, 3, 5, 8] {
                    let limits = ExecutionLimits::unlimited().with_max_total_size(max);
                    let expression = format!("n in 1..{len}");
                    NAIVE_IN_RANGE.with(|f| f.set(true));
                    let naive = run(&el, &expression, &values, &limits);
                    NAIVE_IN_RANGE.with(|f| f.set(false));
                    let fast = run(&el, &expression, &values, &limits);
                    assert!(
                        same(&naive, &fast),
                        "{expression} max {max}: {naive:?} vs {fast:?}"
                    );
                }
            }
        }
    }
}
