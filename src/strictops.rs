//! Value semantics of [`Dialect::Strict`](crate::Dialect::Strict).
//!
//! `Strict` shares the lexer, the parser, the tree and the budget with the
//! other dialects; what differs is what the operators do with their operands.
//! This module is the only place that knows (see `docs/strict-dialect.md`):
//! [`eval_node`] is entered once, from [`Node::evaluate_with`], when the
//! registry of the evaluation says `Strict`, so the `Php` and `Js` paths are
//! untouched.
//!
//! The rules in one paragraph: there is no implicit conversion between kinds
//! (the only widening is `int` to `float`); a condition must be a `bool`;
//! integer arithmetic is checked; a float result is always finite; `==` is
//! total and false across kinds; strings compare by code point; a missing
//! variable, key or property is an error unless `??` is used.

use crate::compiler::matches_checked_with;
use crate::error::{Error, Result};
use crate::evaluate::{
    attribute_is_null_safe, attribute_name, evaluate_function, key_name, member_path, operand,
};
use crate::function::ExpressionFunction;
use crate::limits::{Budget, EvalContext};
use crate::node::{ArrayNode, GetAttrNode, GetAttrType, Node};
use crate::ops::{float_repr, range_plan, RangePlan};
use crate::pcre::RegexLimits;
use crate::value::{ArrayBuilder, Key, Value};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

pub(crate) fn undefined_variable(name: &str) -> Error {
    Error::Runtime(format!("Undefined variable \"{}\".", name))
}

fn operands_error(l: &Value, op: &str, r: &Value) -> Error {
    Error::Type(format!(
        "Unsupported operand types: {} {} {}",
        l.type_name(),
        op,
        r.type_name()
    ))
}

fn unary_error(op: &str, v: &Value) -> Error {
    Error::Type(format!(
        "Unsupported operand type for unary \"{}\": {}",
        op,
        v.type_name()
    ))
}

fn bool_error(op: &str, v: &Value) -> Error {
    Error::Type(format!(
        "Operator \"{}\" expects a bool operand, {} given",
        op,
        v.type_name()
    ))
}

fn offset_error(v: &Value, on: &str) -> Error {
    Error::Type(format!(
        "Cannot access offset of type {} on {}",
        v.type_name(),
        on
    ))
}

fn non_finite(f: f64) -> Error {
    Error::Value(format!(
        "Float operand must be finite, {} given",
        float_repr(f)
    ))
}

/// A number as the messages show it: decimal for an `int`, `float_repr` for a `float`.
fn shown(v: &Value) -> String {
    match v {
        Value::Int(i) => i.to_string(),
        Value::Float(f) => float_repr(*f),
        other => other.type_name(),
    }
}

fn overflow(l: &Value, op: &str, r: &Value) -> Error {
    Error::Arithmetic(format!(
        "Integer overflow: {} {} {}",
        shown(l),
        op,
        shown(r)
    ))
}

fn not_finite_result(l: &Value, op: &str, r: &Value) -> Error {
    Error::Arithmetic(format!(
        "Float result is not finite: {} {} {}",
        shown(l),
        op,
        shown(r)
    ))
}

// ---------------------------------------------------------------------------
// Evaluation of a node
// ---------------------------------------------------------------------------

/// Evaluates a node under the rules of the Strict dialect. The node was
/// already charged by the caller.
pub(crate) fn eval_node(node: &Node, ctx: &EvalContext<'_>) -> Result<Value> {
    match node {
        Node::Constant(c) => Ok(c.value.clone()),
        Node::Name(name) => match ctx.values.get(name) {
            Some(v) => Ok(v.clone()),
            None => Err(undefined_variable(name)),
        },
        Node::NullCoalescedName(_) => Ok(Value::Null),
        Node::Unary { operator, node } => {
            let value = node.evaluate_with(ctx)?;
            unary(operator, &value)
        }
        Node::Binary {
            operator,
            left,
            right,
        } => binary(operator, left, right, ctx),
        Node::Conditional {
            expr1,
            expr2,
            expr3,
        } => {
            let value = expr1.evaluate_with(ctx)?;
            let Value::Bool(condition) = value else {
                return Err(bool_error(if expr2.is_some() { "?" } else { "?:" }, &value));
            };
            match (condition, expr2) {
                (true, Some(e)) => e.evaluate_with(ctx),
                // a tree that did not come from the parser: `a ?: b` is `a or b`, `b` of any kind
                (true, None) => Ok(value),
                (false, _) => expr3.evaluate_with(ctx),
            }
        }
        Node::NullCoalesce { expr1, expr2 } => {
            let value = match &**expr1 {
                // a variable that is not defined is absent, not an error
                Node::Name(name) if !ctx.values.contains_key(name) => {
                    if ctx.budget.needs_inspection() {
                        ctx.budget.enter_leaf()?;
                    } else {
                        ctx.budget.tick()?;
                    }
                    Value::Null
                }
                other => other.evaluate_with(ctx)?,
            };
            if value.is_null() {
                expr2.evaluate_with(ctx)
            } else {
                Ok(value)
            }
        }
        Node::Function { name, arguments } => evaluate_function(name, arguments, ctx),
        Node::GetAttr(g) => {
            let mut short_circuited = false;
            link(g, ctx, &mut short_circuited).map(Cow::into_owned)
        }
        Node::Array(a) => array(a, ctx),
    }
}

fn array(a: &ArrayNode, ctx: &EvalContext<'_>) -> Result<Value> {
    ctx.budget.check_array_len(a.pairs().len())?;
    let mut result = ArrayBuilder::with_capacity(a.pairs().len());
    for (k, v) in a.pairs() {
        let key = Key::strict_from_value(&k.evaluate_with(ctx)?)?;
        result.insert(key, v.evaluate_with(ctx)?);
    }
    Ok(Value::Array(result.build()))
}

// ---------------------------------------------------------------------------
// Operators
// ---------------------------------------------------------------------------

fn unary(op: &str, v: &Value) -> Result<Value> {
    match op {
        "not" | "!" => match v {
            Value::Bool(b) => Ok(Value::Bool(!b)),
            other => Err(bool_error(op, other)),
        },
        "-" => match v {
            Value::Int(i) => i
                .checked_neg()
                .map(Value::Int)
                .ok_or_else(|| Error::Arithmetic(format!("Integer overflow: -({})", i))),
            Value::Float(f) if f.is_finite() => Ok(Value::Float(-f)),
            Value::Float(f) => Err(non_finite(*f)),
            other => Err(unary_error(op, other)),
        },
        "+" => match v {
            Value::Int(_) => Ok(v.clone()),
            Value::Float(f) if f.is_finite() => Ok(v.clone()),
            Value::Float(f) => Err(non_finite(*f)),
            other => Err(unary_error(op, other)),
        },
        "~" => match v {
            Value::Int(i) => Ok(Value::Int(!i)),
            other => Err(unary_error(op, other)),
        },
        _ => Err(Error::Logic(format!(
            "\"{}\" does not support the \"{}\" operator.",
            "Symfony\\Component\\ExpressionLanguage\\Node\\UnaryNode", op
        ))),
    }
}

fn as_bool(op: &str, v: &Value) -> Result<bool> {
    match v {
        Value::Bool(b) => Ok(*b),
        other => Err(bool_error(op, other)),
    }
}

fn binary(op: &str, left: &Node, right: &Node, ctx: &EvalContext<'_>) -> Result<Value> {
    let l = operand(left, ctx)?;
    match op {
        "and" | "&&" => {
            if !as_bool(op, &l)? {
                return Ok(Value::Bool(false));
            }
            let r = operand(right, ctx)?;
            return Ok(Value::Bool(as_bool(op, &r)?));
        }
        "or" | "||" => {
            if as_bool(op, &l)? {
                return Ok(Value::Bool(true));
            }
            let r = operand(right, ctx)?;
            return Ok(Value::Bool(as_bool(op, &r)?));
        }
        "xor" => {
            let r = operand(right, ctx)?;
            return Ok(Value::Bool(as_bool(op, &l)? ^ as_bool(op, &r)?));
        }
        "in" | "not in" if crate::evaluate::in_range_fast_path() => {
            if let Node::Binary {
                operator,
                left: first,
                right: last,
            } = right
            {
                if operator == ".." {
                    let found = in_range(&l, first, last, ctx)?;
                    return Ok(Value::Bool(found == (op == "in")));
                }
            }
        }
        _ => {}
    }

    let r = operand(right, ctx)?;
    match op {
        "==" | "===" => Ok(Value::Bool(equals(&l, &r))),
        "!=" | "!==" => Ok(Value::Bool(!equals(&l, &r))),
        "<" | ">" | "<=" | ">=" => compare(op, &l, &r),
        "+" | "-" | "*" => arithmetic(op, &l, &r),
        "/" => divide(&l, &r),
        "%" => modulo(&l, &r),
        "**" => power(&l, &r),
        "~" => match (&*l, &*r) {
            (Value::String(a), Value::String(b)) => {
                ctx.budget
                    .check_string_len(a.len().saturating_add(b.len()))?;
                let mut s = String::with_capacity(a.len() + b.len());
                s.push_str(a);
                s.push_str(b);
                Ok(Value::String(s))
            }
            _ => Err(operands_error(&l, op, &r)),
        },
        "&" | "|" | "^" | "<<" | ">>" => bitwise(op, &l, &r),
        ".." => range(&l, &r, ctx.budget),
        "in" | "not in" => {
            let Value::Array(haystack) = &*r else {
                return Err(Error::Type(format!(
                    "in_array(): Argument #2 ($haystack) must be of type array, {} given",
                    r.type_name()
                )));
            };
            let found = haystack.values().any(|v| equals(&l, v));
            Ok(Value::Bool(found == (op == "in")))
        }
        "contains" | "starts with" | "ends with" => {
            let (function, haystack_name) = match op {
                "contains" => ("str_contains", "haystack"),
                "starts with" => ("str_starts_with", "haystack"),
                _ => ("str_ends_with", "haystack"),
            };
            let haystack = string_argument(&l, function, 1, haystack_name)?;
            let needle = string_argument(&r, function, 2, "needle")?;
            Ok(Value::Bool(match op {
                "contains" => haystack.contains(needle),
                "starts with" => haystack.starts_with(needle),
                _ => haystack.ends_with(needle),
            }))
        }
        "matches" => match (&*l, &*r) {
            (Value::String(subject), Value::String(pattern)) => {
                Ok(Value::Bool(matches_checked_with(
                    pattern,
                    subject,
                    &RegexLimits::from_limits(ctx.budget.limits()),
                )?))
            }
            _ => Err(operands_error(&l, op, &r)),
        },
        other => Err(Error::Logic(format!(
            "\"{}\" does not support the \"{}\" operator.",
            "Symfony\\Component\\ExpressionLanguage\\Node\\BinaryNode", other
        ))),
    }
}

fn string_argument<'a>(
    v: &'a Value,
    function: &str,
    position: usize,
    name: &str,
) -> Result<&'a str> {
    match v {
        Value::String(s) => Ok(s),
        other => Err(Error::Type(format!(
            "{}(): Argument #{} (${}) must be of type string, {} given",
            function,
            position,
            name,
            other.type_name()
        ))),
    }
}

// ---------------------------------------------------------------------------
// Equality and ordering
// ---------------------------------------------------------------------------

/// `==` of the Strict dialect: total, no coercion, `int` and `float` compare exactly.
pub(crate) fn equals(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Int(i), Value::Float(f)) | (Value::Float(f), Value::Int(i)) => {
            f.is_finite() && cmp_int_float(*i, *f) == Ordering::Equal
        }
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|other| equals(v, other)))
        }
        (Value::Object(x), Value::Object(y)) => Arc::ptr_eq(x, y),
        _ => false,
    }
}

/// Compares an integer with a finite float exactly, never through an `as f64`
/// of the integer.
fn cmp_int_float(i: i64, f: f64) -> Ordering {
    if f >= 9_223_372_036_854_775_808.0 {
        return Ordering::Less;
    }
    if f < -9_223_372_036_854_775_808.0 {
        return Ordering::Greater;
    }
    let t = f.trunc();
    match i.cmp(&(t as i64)) {
        Ordering::Equal => 0.0f64.partial_cmp(&(f - t)).unwrap_or(Ordering::Equal),
        other => other,
    }
}

/// A number operand.
#[derive(Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

fn num(v: &Value) -> Option<Num> {
    match v {
        Value::Int(i) => Some(Num::Int(*i)),
        Value::Float(f) => Some(Num::Float(*f)),
        _ => None,
    }
}

/// Fails on a non-finite float operand.
fn finite(n: Num) -> Result<()> {
    match n {
        Num::Float(f) if !f.is_finite() => Err(non_finite(f)),
        _ => Ok(()),
    }
}

fn to_f64(n: Num) -> f64 {
    match n {
        Num::Int(i) => i as f64,
        Num::Float(f) => f,
    }
}

fn compare(op: &str, l: &Value, r: &Value) -> Result<Value> {
    let ordering = match (l, r) {
        (Value::String(a), Value::String(b)) => a.as_bytes().cmp(b.as_bytes()),
        _ => match (num(l), num(r)) {
            (Some(a), Some(b)) => {
                finite(a)?;
                finite(b)?;
                match (a, b) {
                    (Num::Int(x), Num::Int(y)) => x.cmp(&y),
                    (Num::Float(x), Num::Float(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
                    (Num::Int(x), Num::Float(y)) => cmp_int_float(x, y),
                    (Num::Float(x), Num::Int(y)) => cmp_int_float(y, x).reverse(),
                }
            }
            _ => return Err(operands_error(l, op, r)),
        },
    };
    Ok(Value::Bool(match op {
        "<" => ordering == Ordering::Less,
        ">" => ordering == Ordering::Greater,
        "<=" => ordering != Ordering::Greater,
        _ => ordering != Ordering::Less,
    }))
}

// ---------------------------------------------------------------------------
// Arithmetic
// ---------------------------------------------------------------------------

/// The two number operands of `op`, or the type error of the pair.
fn numbers(l: &Value, op: &str, r: &Value) -> Result<(Num, Num)> {
    match (num(l), num(r)) {
        (Some(a), Some(b)) => Ok((a, b)),
        _ => Err(operands_error(l, op, r)),
    }
}

fn float_result(value: f64, l: &Value, op: &str, r: &Value) -> Result<Value> {
    if value.is_finite() {
        Ok(Value::Float(value))
    } else {
        Err(not_finite_result(l, op, r))
    }
}

fn arithmetic(op: &str, l: &Value, r: &Value) -> Result<Value> {
    let (a, b) = numbers(l, op, r)?;
    if let (Num::Int(x), Num::Int(y)) = (a, b) {
        let result = match op {
            "+" => x.checked_add(y),
            "-" => x.checked_sub(y),
            _ => x.checked_mul(y),
        };
        return result.map(Value::Int).ok_or_else(|| overflow(l, op, r));
    }
    finite(a)?;
    finite(b)?;
    let (x, y) = (to_f64(a), to_f64(b));
    float_result(
        match op {
            "+" => x + y,
            "-" => x - y,
            _ => x * y,
        },
        l,
        op,
        r,
    )
}

fn divide(l: &Value, r: &Value) -> Result<Value> {
    let (a, b) = numbers(l, "/", r)?;
    finite(a)?;
    finite(b)?;
    let (x, y) = (to_f64(a), to_f64(b));
    if y == 0.0 {
        return Err(Error::DivisionByZero("Division by zero.".into()));
    }
    float_result(x / y, l, "/", r)
}

fn modulo(l: &Value, r: &Value) -> Result<Value> {
    match (l, r) {
        (Value::Int(_), Value::Int(0)) => Err(Error::DivisionByZero("Modulo by zero.".into())),
        // `i64::MIN % -1` is 0, mathematically
        (Value::Int(x), Value::Int(y)) => Ok(Value::Int(x.checked_rem(*y).unwrap_or(0))),
        _ => Err(operands_error(l, "%", r)),
    }
}

fn power(l: &Value, r: &Value) -> Result<Value> {
    let (a, b) = numbers(l, "**", r)?;
    if let (Num::Int(base), Num::Int(exponent)) = (a, b) {
        if exponent < 0 {
            return Err(Error::Arithmetic(format!(
                "Negative exponent with integer operands: {} ** {}",
                base, exponent
            )));
        }
        let result = match base {
            0 => Some(i64::from(exponent == 0)),
            1 => Some(1),
            -1 => Some(if exponent % 2 == 0 { 1 } else { -1 }),
            _ => u32::try_from(exponent)
                .ok()
                .and_then(|e| base.checked_pow(e)),
        };
        return result.map(Value::Int).ok_or_else(|| overflow(l, "**", r));
    }
    finite(a)?;
    finite(b)?;
    float_result(to_f64(a).powf(to_f64(b)), l, "**", r)
}

fn bitwise(op: &str, l: &Value, r: &Value) -> Result<Value> {
    let (Value::Int(x), Value::Int(y)) = (l, r) else {
        return Err(operands_error(l, op, r));
    };
    let (x, y) = (*x, *y);
    Ok(Value::Int(match op {
        "&" => x & y,
        "|" => x | y,
        "^" => x ^ y,
        _ => {
            if !(0..=63).contains(&y) {
                return Err(Error::Arithmetic(format!(
                    "Bit shift count {} is out of range 0..63",
                    y
                )));
            }
            if op == "<<" {
                x.wrapping_shl(y as u32)
            } else {
                x >> y
            }
        }
    }))
}

// ---------------------------------------------------------------------------
// Ranges
// ---------------------------------------------------------------------------

/// A validated `a..b`: `None` is the empty range of `a > b`.
fn range_of(l: &Value, r: &Value, budget: &Budget<'_>) -> Result<Option<RangePlan>> {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) if a > b => Ok(None),
        (Value::Int(_), Value::Int(_)) => range_plan(l, r, budget).map(Some),
        _ => Err(operands_error(l, "..", r)),
    }
}

fn range(l: &Value, r: &Value, budget: &Budget<'_>) -> Result<Value> {
    Ok(match range_of(l, r, budget)? {
        Some(plan) => plan.materialise(),
        None => Value::Array(ArrayBuilder::new().build()),
    })
}

/// `needle in first..last` without building the range: everything the plain
/// evaluation of the `..` node does is done in the same order (it is charged,
/// its operands are evaluated, the range is validated and its size measured),
/// only the array itself is not built.
fn in_range(needle: &Value, first: &Node, last: &Node, ctx: &EvalContext<'_>) -> Result<bool> {
    let budget = ctx.budget;
    let measured = budget.needs_inspection();
    if measured {
        budget.enter()?;
    } else {
        budget.tick()?;
    }
    let plan = (|| {
        let start = first.evaluate_with(ctx)?;
        let end = last.evaluate_with(ctx)?;
        range_of(&start, &end, budget)
    })();
    if measured {
        budget.leave();
    }
    let Some(plan) = plan? else {
        if measured {
            budget.inspect(&Value::Array(ArrayBuilder::new().build()))?;
        }
        return Ok(false);
    };
    let Some((min, max, count)) = plan.int_run() else {
        let range = plan.materialise();
        if measured {
            budget.inspect(&range)?;
        }
        return Ok(matches!(&range, Value::Array(a) if a.values().any(|v| equals(needle, v))));
    };
    if measured {
        budget.inspect_int_list(count)?;
    }
    Ok(match needle {
        Value::Int(n) => (min..=max).contains(n),
        Value::Float(f) => {
            f.is_finite()
                && cmp_int_float(min, *f) != Ordering::Greater
                && cmp_int_float(max, *f) != Ordering::Less
                && f.fract() == 0.0
        }
        _ => false,
    })
}

// ---------------------------------------------------------------------------
// Access: `a.b`, `a.b()`, `a[b]`
// ---------------------------------------------------------------------------

/// `Undefined array key 3.` / `Undefined array key "k".`
fn undefined_key(key: &Key) -> Error {
    Error::Runtime(match key {
        Key::Int(i) => format!("Undefined array key {}.", i),
        Key::Str(s) => format!(
            "Undefined array key \"{}\".",
            s.replace('\\', "\\\\").replace('"', "\\\"")
        ),
    })
}

fn chain<'v>(
    g: &GetAttrNode,
    ctx: &EvalContext<'v>,
    short_circuited: &mut bool,
) -> Result<Cow<'v, Value>> {
    ctx.budget.enter()?;
    let result = link(g, ctx, short_circuited);
    ctx.budget.leave();
    result
}

fn link<'v>(
    g: &GetAttrNode,
    ctx: &EvalContext<'v>,
    short_circuited: &mut bool,
) -> Result<Cow<'v, Value>> {
    let null_safe = g.is_null_safe;
    let value: Cow<'v, Value> = match &g.node {
        Node::GetAttr(inner) => chain(inner, ctx, short_circuited)?,
        Node::Name(name) => {
            ctx.budget.enter()?;
            ctx.budget.leave();
            match ctx.values.get(name) {
                Some(v) => Cow::Borrowed(v),
                // under `??` an undefined variable is absent (but the receiver
                // of a method call is never absent)
                None if g.is_null_coalesce && g.kind != GetAttrType::Method => {
                    Cow::Owned(Value::Null)
                }
                None => return Err(undefined_variable(name)),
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
            let Value::Object(object) = &*value else {
                return Err(Error::Runtime(format!(
                    "Unable to get property \"{}\" of non-object \"{}\".",
                    g.attribute.dump(),
                    g.node.dump()
                )));
            };
            ctx.budget.property_access()?;
            match object.get_property(&name) {
                Some(v) => Ok(Cow::Owned(v)),
                None if g.is_null_coalesce => Ok(Cow::Owned(Value::Null)),
                None => Err(Error::Runtime(format!(
                    "Unable to get property \"{}\" of object \"{}\".",
                    name,
                    object.class_name()
                ))),
            }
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
            if value.is_null() && g.is_null_coalesce {
                return Ok(Cow::Owned(Value::Null));
            }
            let accessible = match &*value {
                Value::Array(_) => true,
                Value::Object(o) => o.is_array_access(),
                _ => false,
            };
            if !accessible {
                return Err(Error::Runtime(format!(
                    "Unable to get an item of non-array \"{}\".",
                    g.node.dump()
                )));
            }
            let key = g.attribute.evaluate_with(ctx)?;
            match value {
                Cow::Borrowed(Value::Array(a)) => {
                    let k = Key::strict_from_value(&key)?;
                    match a.get(&k) {
                        Some(v) => Ok(Cow::Borrowed(v)),
                        None if g.is_null_coalesce => Ok(Cow::Owned(Value::Null)),
                        None => Err(undefined_key(&k)),
                    }
                }
                Cow::Owned(Value::Array(a)) => {
                    let k = Key::strict_from_value(&key)?;
                    match a.get(&k) {
                        Some(v) => Ok(Cow::Owned(v.clone())),
                        None if g.is_null_coalesce => Ok(Cow::Owned(Value::Null)),
                        None => Err(undefined_key(&k)),
                    }
                }
                other => match &*other {
                    Value::Object(o) => {
                        if !matches!(key, Value::Int(_) | Value::String(_)) {
                            return Err(offset_error(&key, &o.class_name()));
                        }
                        if ctx.policy.restricts_properties() {
                            let name = key_name(&key);
                            ctx.policy.check_property(&member_path(g, &name), &name)?;
                        }
                        ctx.budget.property_access()?;
                        o.offset_get(&key).map(Cow::Owned)
                    }
                    _ => Err(Error::Runtime(format!(
                        "Unable to get an item of non-array \"{}\".",
                        g.node.dump()
                    ))),
                },
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Built-in functions
// ---------------------------------------------------------------------------

/// The built-ins of the Strict dialect, in registration order: `min`, `max`,
/// `count`, `len`, `str`, `int`, `float`, `intdiv`, `floor`, `ceil`, `round`.
pub(crate) fn builtin_functions() -> Vec<ExpressionFunction> {
    fn function(
        name: &'static str,
        evaluator: impl Fn(&[Value]) -> Result<Value> + Send + Sync + 'static,
    ) -> ExpressionFunction {
        ExpressionFunction::new(
            name,
            move |args| format!("{}({})", name, args.join(", ")),
            move |_, args| evaluator(args),
        )
    }
    vec![
        function("min", |args| min_max("min", args, Ordering::Less)),
        function("max", |args| min_max("max", args, Ordering::Greater)),
        function("count", |args| {
            let [value] = exactly("count", args)?;
            match value {
                Value::Array(a) => Ok(Value::Int(a.len() as i64)),
                other => Err(argument_type("count", 1, "value", "array", other)),
            }
        }),
        function("len", |args| {
            let [value] = exactly("len", args)?;
            match value {
                Value::String(s) => Ok(Value::Int(s.chars().count() as i64)),
                other => Err(argument_type("len", 1, "value", "string", other)),
            }
        }),
        function("str", |args| {
            let [value] = exactly("str", args)?;
            match value {
                Value::String(_) => Ok(value.clone()),
                Value::Int(i) => Ok(Value::String(i.to_string())),
                Value::Bool(b) => Ok(Value::String(b.to_string())),
                Value::Float(f) if f.is_finite() => Ok(Value::String(positional(*f))),
                Value::Float(f) => Err(non_finite(*f)),
                other => Err(argument_type(
                    "str",
                    1,
                    "value",
                    "string|int|float|bool",
                    other,
                )),
            }
        }),
        function("int", |args| {
            let [value] = exactly("int", args)?;
            match value {
                Value::Int(_) => Ok(value.clone()),
                Value::Float(f) if !f.is_finite() => Err(non_finite(*f)),
                Value::Float(f) => {
                    if f.fract() == 0.0 && fits_i64(*f) {
                        Ok(Value::Int(*f as i64))
                    } else {
                        Err(Error::Value(format!(
                            "int(): Argument #1 ($value) must be an integral float within the 64-bit range, {} given",
                            float_repr(*f)
                        )))
                    }
                }
                Value::String(s) => decimal_integer(s).map(Value::Int).ok_or_else(|| {
                    Error::Value(format!(
                        "int(): Argument #1 ($value) must be a decimal integer string, \"{}\" given",
                        s
                    ))
                }),
                other => Err(argument_type("int", 1, "value", "string|int|float", other)),
            }
        }),
        function("float", |args| {
            let [value] = exactly("float", args)?;
            match value {
                Value::Float(f) if !f.is_finite() => Err(non_finite(*f)),
                Value::Float(_) => Ok(value.clone()),
                Value::Int(i) => Ok(Value::Float(*i as f64)),
                Value::String(s) => decimal_float(s).map(Value::Float).ok_or_else(|| {
                    Error::Value(format!(
                        "float(): Argument #1 ($value) must be a finite decimal number string, \"{}\" given",
                        s
                    ))
                }),
                other => Err(argument_type("float", 1, "value", "string|int|float", other)),
            }
        }),
        function("intdiv", |args| {
            let [a, b] = exactly("intdiv", args)?;
            let Value::Int(x) = a else {
                return Err(argument_type("intdiv", 1, "num1", "int", a));
            };
            let Value::Int(y) = b else {
                return Err(argument_type("intdiv", 2, "num2", "int", b));
            };
            if *y == 0 {
                return Err(Error::DivisionByZero("Division by zero.".into()));
            }
            x.checked_div(*y)
                .map(Value::Int)
                .ok_or_else(|| Error::Arithmetic(format!("Integer overflow: intdiv({}, {})", x, y)))
        }),
        function("floor", |args| rounding("floor", args, f64::floor)),
        function("ceil", |args| rounding("ceil", args, f64::ceil)),
        function("round", |args| rounding("round", args, f64::round)),
    ]
}

/// The arguments of a function that takes exactly `N`.
fn exactly<'a, const N: usize>(name: &str, args: &'a [Value]) -> Result<&'a [Value; N]> {
    args.try_into().map_err(|_| {
        Error::Type(format!(
            "{}() expects exactly {} argument{}, {} given",
            name,
            N,
            if N == 1 { "" } else { "s" },
            args.len()
        ))
    })
}

fn argument_type(
    function: &str,
    position: usize,
    name: &str,
    expected: &str,
    given: &Value,
) -> Error {
    Error::Type(format!(
        "{}(): Argument #{} (${}) must be of type {}, {} given",
        function,
        position,
        name,
        expected,
        given.type_name()
    ))
}

/// A float as `str()` writes it: the shortest digits that read back, in plain
/// positional notation, with at least one fractional digit.
fn positional(f: f64) -> String {
    let mut s = format!("{}", f);
    if !s.contains('.') {
        s.push_str(".0");
    }
    s
}

fn fits_i64(f: f64) -> bool {
    (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&f)
}

/// `^[+-]?[0-9]+$` that fits an `i64`.
fn decimal_integer(s: &str) -> Option<i64> {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `^[+-]?[0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?$` with a finite value.
fn decimal_float(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let digits = |mut i: usize| {
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        (i > start).then_some(i)
    };
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    i = digits(i)?;
    if b.get(i) == Some(&b'.') {
        i = digits(i + 1)?;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        i = digits(j)?;
    }
    if i != b.len() {
        return None;
    }
    s.parse::<f64>().ok().filter(|f| f.is_finite())
}

fn rounding(name: &str, args: &[Value], round: fn(f64) -> f64) -> Result<Value> {
    let [value] = exactly(name, args)?;
    match value {
        Value::Int(_) => Ok(value.clone()),
        Value::Float(f) if !f.is_finite() => Err(non_finite(*f)),
        Value::Float(f) => {
            let rounded = round(*f);
            if fits_i64(rounded) {
                Ok(Value::Int(rounded as i64))
            } else {
                Err(Error::Value(format!(
                    "{}(): Result does not fit in a 64-bit integer",
                    name
                )))
            }
        }
        other => Err(argument_type(name, 1, "num", "int|float", other)),
    }
}

/// What `min`/`max` compare.
#[derive(PartialEq)]
enum Class {
    Number,
    Text,
    Other,
}

fn class(v: &Value) -> Class {
    match v {
        Value::Int(_) | Value::Float(_) => Class::Number,
        Value::String(_) => Class::Text,
        _ => Class::Other,
    }
}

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
        [other] => return Err(argument_type(name, 1, "value", "array", other)),
        many => many.iter().collect(),
    };
    let first = class(items[0]);
    if first == Class::Other || items.iter().any(|v| class(v) != first) {
        // the first value that does not match the first one (or the second, when
        // the first one can not be compared at all)
        let other = items
            .iter()
            .skip(1)
            .find(|v| first == Class::Other || class(v) != first)
            .unwrap_or(&items[0]);
        return Err(Error::Type(format!(
            "{}(): Values must all be numbers or all be strings, {} and {} given",
            name,
            items[0].type_name(),
            other.type_name()
        )));
    }
    for item in &items {
        if let Value::Float(f) = item {
            if !f.is_finite() {
                return Err(non_finite(*f));
            }
        }
    }
    let mut best = items[0];
    for item in &items[1..] {
        let ordering = match (best, *item) {
            (Value::String(a), Value::String(b)) => b.as_bytes().cmp(a.as_bytes()),
            (a, b) => match (num(a), num(b)) {
                (Some(Num::Int(x)), Some(Num::Int(y))) => y.cmp(&x),
                (Some(Num::Float(x)), Some(Num::Float(y))) => {
                    y.partial_cmp(&x).unwrap_or(Ordering::Equal)
                }
                (Some(Num::Int(x)), Some(Num::Float(y))) => cmp_int_float(x, y).reverse(),
                (Some(Num::Float(x)), Some(Num::Int(y))) => cmp_int_float(y, x),
                _ => Ordering::Equal,
            },
        };
        if ordering == wanted {
            best = item;
        }
    }
    Ok(best.clone())
}
