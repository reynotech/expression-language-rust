//! Evaluation of the AST, following PHP semantics.

use crate::compiler::matches_checked;
use crate::error::{Error, Result};
use crate::function::{Dialect, Functions};
use crate::jsops;
use crate::node::{GetAttrNode, GetAttrType, Node};
use crate::ops;
use crate::value::{Array, Key, Value, Values};

impl Node {
    /// Evaluates the node with the registered functions and variables.
    pub fn evaluate(&self, functions: &Functions, values: &Values) -> Result<Value> {
        match self {
            Node::Constant(c) => Ok(c.value.clone()),
            Node::Name(name) => Ok(values.get(name).cloned().unwrap_or(Value::Null)),
            Node::NullCoalescedName(_) => Ok(Value::Null),
            Node::Unary { operator, node } => {
                let value = node.evaluate(functions, values)?;
                match operator.as_str() {
                    "not" | "!" if functions.dialect() == Dialect::Js => {
                        Ok(Value::Bool(!ops::js_truthy(&value)))
                    }
                    "not" | "!" => Ok(Value::Bool(!ops::to_bool(&value))),
                    "+" if functions.dialect() == Dialect::Js => jsops::plus(&value),
                    "-" if functions.dialect() == Dialect::Js => jsops::neg(&value),
                    "~" if functions.dialect() == Dialect::Js => jsops::bit_not(&value),
                    "+" => ops::plus(&value),
                    "-" => ops::neg(&value),
                    "~" => ops::bit_not(&value),
                    _ => Ok(value),
                }
            }
            Node::Binary {
                operator,
                left,
                right,
            } => evaluate_binary(operator, left, right, functions, values),
            Node::Conditional {
                expr1,
                expr2,
                expr3,
            } => {
                let value = expr1.evaluate(functions, values)?;
                let truthy = if functions.dialect() == Dialect::Js {
                    ops::js_truthy(&value)
                } else {
                    ops::to_bool(&value)
                };
                if truthy {
                    match expr2 {
                        None => Ok(value),
                        Some(e) => e.evaluate(functions, values),
                    }
                } else {
                    expr3.evaluate(functions, values)
                }
            }
            Node::NullCoalesce { expr1, expr2 } => {
                let value = expr1.evaluate(functions, values)?;
                if value.is_null() {
                    expr2.evaluate(functions, values)
                } else {
                    Ok(value)
                }
            }
            Node::Function { name, arguments } => {
                let mut args = Vec::with_capacity(arguments.len());
                for a in arguments {
                    args.push(a.evaluate(functions, values)?);
                }
                let function = functions.get(name).ok_or_else(|| {
                    Error::Logic(format!("The function \"{}\" does not exist.", name))
                })?;
                (function.evaluator())(values, &args)
            }
            Node::GetAttr(g) => {
                let mut short_circuited = false;
                evaluate_chain(g, functions, values, &mut short_circuited)
            }
            Node::Array(a) => {
                let mut result = Array::new();
                for (k, v) in a.pairs() {
                    let key = Key::from_value(&k.evaluate(functions, values)?)?;
                    result.insert(key, v.evaluate(functions, values)?);
                }
                Ok(Value::Array(result))
            }
        }
    }
}

fn evaluate_binary(
    op: &str,
    left: &Node,
    right: &Node,
    functions: &Functions,
    values: &Values,
) -> Result<Value> {
    let l = left.evaluate(functions, values)?;
    let js = functions.dialect() == Dialect::Js;

    // short-circuit operators
    if js {
        // JavaScript: `||` and `&&` return one of their operands
        match op {
            "or" | "||" => {
                return if ops::js_truthy(&l) {
                    Ok(l)
                } else {
                    right.evaluate(functions, values)
                }
            }
            "and" | "&&" => {
                return if ops::js_truthy(&l) {
                    right.evaluate(functions, values)
                } else {
                    Ok(l)
                }
            }
            "xor" => {
                let r = right.evaluate(functions, values)?;
                return Ok(Value::Bool(ops::js_truthy(&l) != ops::js_truthy(&r)));
            }
            _ => {}
        }
    }
    match op {
        "or" | "||" => {
            return Ok(Value::Bool(
                ops::to_bool(&l) || ops::to_bool(&right.evaluate(functions, values)?),
            ))
        }
        "and" | "&&" => {
            return Ok(Value::Bool(
                ops::to_bool(&l) && ops::to_bool(&right.evaluate(functions, values)?),
            ))
        }
        "xor" => {
            return Ok(Value::Bool(
                ops::to_bool(&l) ^ ops::to_bool(&right.evaluate(functions, values)?),
            ))
        }
        _ => {}
    }

    let r = right.evaluate(functions, values)?;
    if js {
        match op {
            "in" => return Ok(Value::Bool(ops::js_in_array(&l, &r)?)),
            "not in" => return Ok(Value::Bool(!ops::js_in_array(&l, &r)?)),
            ".." => return ops::js_range(&l, &r),
            "===" => return Ok(Value::Bool(ops::js_strict_eq(&l, &r))),
            "!==" => return Ok(Value::Bool(!ops::js_strict_eq(&l, &r))),
            "~" => {
                return Ok(Value::String(format!(
                    "{}{}",
                    ops::js_to_string(&l),
                    ops::js_to_string(&r)
                )))
            }
            "matches" => {
                let subject = if l.is_null() {
                    String::new()
                } else {
                    ops::js_to_string(&l)
                };
                return Ok(Value::Bool(ops::js_matches(
                    &ops::js_to_string(&r),
                    &subject,
                )?));
            }
            "+" => return jsops::add(&l, &r),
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
        ".." => ops::range(&l, &r),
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
        "~" => ops::concat(&l, &r),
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
            let regexp = match &r {
                Value::Null | Value::Array(_) | Value::Object(_) => {
                    return Err(Error::Type(format!(
                        "Symfony\\Component\\ExpressionLanguage\\Node\\BinaryNode::evaluateMatches(): Argument #1 ($regexp) must be of type string, {} given",
                        r.zend_type_name()
                    )))
                }
                other => ops::to_php_string(other)?,
            };
            let subject = match &l {
                Value::Null => String::new(),
                Value::Array(_) => {
                    return Err(Error::Type(format!(
                        "Symfony\\Component\\ExpressionLanguage\\Node\\BinaryNode::evaluateMatches(): Argument #2 ($str) must be of type ?string, {} given",
                        l.zend_type_name()
                    )))
                }
                other => ops::to_php_string(other)?,
            };
            Ok(Value::Int(i64::from(matches_checked(&regexp, &subject)?)))
        }
        other if js => Err(Error::Php(format!("Operator \"{}\" not supported.", other))),
        other => Err(Error::Logic(format!(
            "\"{}\" does not support the \"{}\" operator.",
            "Symfony\\Component\\ExpressionLanguage\\Node\\BinaryNode", other
        ))),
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

fn attribute_name(g: &GetAttrNode) -> String {
    match &g.attribute {
        Node::Constant(c) => ops::to_php_string(&c.value).unwrap_or_default(),
        _ => String::new(),
    }
}

fn attribute_is_null_safe(g: &GetAttrNode) -> bool {
    matches!(&g.attribute, Node::Constant(c) if c.is_null_safe)
}

fn evaluate_chain(
    g: &GetAttrNode,
    functions: &Functions,
    values: &Values,
    short_circuited: &mut bool,
) -> Result<Value> {
    let null_safe = g.is_null_safe;
    let value = match &g.node {
        Node::GetAttr(inner) => evaluate_chain(inner, functions, values, short_circuited)?,
        other => other.evaluate(functions, values)?,
    };

    match g.kind {
        GetAttrType::Property => {
            if value.is_null() && (attribute_is_null_safe(g) || g.is_null_coalesce) {
                *short_circuited = true;
                return Ok(Value::Null);
            }
            if value.is_null() && *short_circuited {
                return Ok(Value::Null);
            }
            if functions.dialect() == Dialect::Js {
                // `value?.[property] ?? null` inside `??`, a plain
                // `value[property]` on anything that is an object
                let js_property = || js_property(&value, &attribute_name(g));
                if g.is_null_coalesce {
                    return Ok(js_property());
                }
                if matches!(value, Value::Array(_) | Value::Object(_)) {
                    return Ok(js_property());
                }
                return Err(Error::Runtime(format!(
                    "Unable to get property \"{}\" of non-object \"{}\".",
                    g.attribute.dump(),
                    g.node.dump()
                )));
            }
            let Value::Object(object) = &value else {
                if g.is_null_coalesce {
                    return Ok(Value::Null);
                }
                return Err(Error::Runtime(format!(
                    "Unable to get property \"{}\" of non-object \"{}\".",
                    g.attribute.dump(),
                    g.node.dump()
                )));
            };
            Ok(object
                .get_property(&attribute_name(g))
                .unwrap_or(Value::Null))
        }
        GetAttrType::Method => {
            if value.is_null() && attribute_is_null_safe(g) {
                *short_circuited = true;
                return Ok(Value::Null);
            }
            if value.is_null() && *short_circuited {
                return Ok(Value::Null);
            }
            let Value::Object(object) = &value else {
                return Err(Error::Runtime(format!(
                    "Unable to call method \"{}\" of non-object \"{}\".",
                    g.attribute.dump(),
                    g.node.dump()
                )));
            };
            let mut args = Vec::with_capacity(g.arguments.len());
            for a in &g.arguments {
                args.push(a.evaluate(functions, values)?);
            }
            match object.call_method(&attribute_name(g), &args) {
                Some(result) => result,
                None => Err(Error::Runtime(format!(
                    "Unable to call method \"{}\" of object \"{}\".",
                    attribute_name(g),
                    object.class_name()
                ))),
            }
        }
        GetAttrType::Array => {
            if value.is_null() && (null_safe || *short_circuited) {
                *short_circuited = true;
                return Ok(Value::Null);
            }
            let is_object = matches!(&value, Value::Object(_));
            let accessible = match &value {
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
            let key = g.attribute.evaluate(functions, values)?;
            match &value {
                Value::Array(a) => ops::array_get(a, &key),
                Value::Object(o) => o.offset_get(&key),
                Value::String(s) if g.is_null_coalesce && functions.dialect() == Dialect::Js => {
                    Ok(js_string_offset(s, &key))
                }
                Value::String(s) if g.is_null_coalesce => Ok(string_offset(s, &key)),
                _ => Ok(Value::Null),
            }
        }
    }
}

/// `"abc"[1] ?? null`
fn string_offset(s: &str, key: &Value) -> Value {
    let Value::Int(i) = key else {
        return Value::Null;
    };
    let bytes = s.as_bytes();
    let idx = if *i < 0 { bytes.len() as i64 + i } else { *i };
    if idx < 0 || idx as usize >= bytes.len() {
        return Value::Null;
    }
    Value::String(String::from_utf8_lossy(&bytes[idx as usize..=idx as usize]).into_owned())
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
