//! JavaScript operator semantics ([`Dialect::Js`](crate::Dialect::Js)).
//!
//! The TypeScript port evaluates `+ - * / % == != < > <= >= | & ^ << >>` and
//! the unary `+ - ~` with the raw JavaScript operators. This module
//! reproduces them over [`Value`]:
//!
//! * a JavaScript number is a [`Value::Int`] when it is integral and within
//!   ±2^53, a [`Value::Float`] otherwise (see [`js_number_value`]); `-0`
//!   therefore comes back as `Int(0)`;
//! * arrays and objects convert to primitives like in JavaScript (`[1, 2]`
//!   is `"1,2"`, a hash or an object is `"[object Object]"`);
//! * an array or an object is only ever equal to itself, and arrays have no
//!   identity here, so `==` between two arrays is always `false`.

use crate::error::Result;
use crate::ops::{js_number_to_string, js_number_value, js_to_number, js_to_string};
use crate::value::Value;
use std::cmp::Ordering;
use std::sync::Arc;

/// A JavaScript primitive.
enum Prim {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
}

/// `ToPrimitive(value)` with the default hint: arrays and objects become strings.
fn to_primitive(v: &Value) -> Prim {
    match v {
        Value::Null => Prim::Null,
        Value::Bool(b) => Prim::Bool(*b),
        Value::Int(_) | Value::Float(_) => Prim::Num(js_to_number(v)),
        Value::String(s) => Prim::Str(s.clone()),
        Value::Array(_) | Value::Object(_) => Prim::Str(js_to_string(v)),
    }
}

fn prim_to_number(p: &Prim) -> f64 {
    match p {
        Prim::Null => 0.0,
        Prim::Bool(b) => f64::from(u8::from(*b)),
        Prim::Num(n) => *n,
        Prim::Str(s) => js_to_number(&Value::String(s.clone())),
    }
}

fn prim_to_string(p: Prim) -> String {
    match p {
        Prim::Null => "null".into(),
        Prim::Bool(b) => b.to_string(),
        Prim::Num(n) => js_number_to_string(n),
        Prim::Str(s) => s,
    }
}

/// `ToInt32`.
fn to_int32(f: f64) -> i32 {
    if !f.is_finite() {
        return 0;
    }
    f.trunc().rem_euclid(4_294_967_296.0) as u32 as i32
}

fn num(v: &Value) -> f64 {
    js_to_number(v)
}

/// `left + right`.
pub fn add(l: &Value, r: &Value) -> Result<Value> {
    let (l, r) = (to_primitive(l), to_primitive(r));
    if matches!(l, Prim::Str(_)) || matches!(r, Prim::Str(_)) {
        let mut s = prim_to_string(l);
        s.push_str(&prim_to_string(r));
        return Ok(Value::String(s));
    }
    Ok(js_number_value(prim_to_number(&l) + prim_to_number(&r)))
}

/// `left - right`.
pub fn sub(l: &Value, r: &Value) -> Result<Value> {
    Ok(js_number_value(num(l) - num(r)))
}

/// `left * right`.
pub fn mul(l: &Value, r: &Value) -> Result<Value> {
    Ok(js_number_value(num(l) * num(r)))
}

/// `left / right` (the division by exactly 0 is rejected by the caller).
pub fn div(l: &Value, r: &Value) -> Result<Value> {
    Ok(js_number_value(num(l) / num(r)))
}

/// `left % right` (the modulo by exactly 0 is rejected by the caller).
pub fn modulo(l: &Value, r: &Value) -> Result<Value> {
    Ok(js_number_value(num(l) % num(r)))
}

/// `Math.pow(left, right)`.
pub fn pow(l: &Value, r: &Value) -> Result<Value> {
    let (x, y) = (num(l), num(r));
    // where JavaScript differs from C's pow()
    let result = if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) {
        f64::NAN
    } else {
        x.powf(y)
    };
    Ok(js_number_value(result))
}

/// `-value`.
pub fn neg(v: &Value) -> Result<Value> {
    Ok(js_number_value(-num(v)))
}

/// `+value`.
pub fn plus(v: &Value) -> Result<Value> {
    Ok(js_number_value(num(v)))
}

/// `~value`.
pub fn bit_not(v: &Value) -> Result<Value> {
    Ok(Value::Int(i64::from(!to_int32(num(v)))))
}

/// `| & ^ << >>`.
pub fn bit_op(op: &str, l: &Value, r: &Value) -> Result<Value> {
    let (a, b) = (to_int32(num(l)), to_int32(num(r)));
    let shift = (b as u32) & 31;
    Ok(Value::Int(i64::from(match op {
        "|" => a | b,
        "&" => a & b,
        "^" => a ^ b,
        "<<" => a.wrapping_shl(shift),
        _ => a >> shift,
    })))
}

/// `left == right` (abstract equality).
pub fn loose_eq(l: &Value, r: &Value) -> bool {
    let is_object = |v: &Value| matches!(v, Value::Array(_) | Value::Object(_));
    match (l, r) {
        (Value::Object(a), Value::Object(b)) => return Arc::ptr_eq(a, b),
        (a, b) if is_object(a) && is_object(b) => return false,
        _ => {}
    }
    let (l, r) = (to_primitive(l), to_primitive(r));
    prim_loose_eq(&l, &r)
}

fn prim_loose_eq(l: &Prim, r: &Prim) -> bool {
    match (l, r) {
        (Prim::Null, Prim::Null) => true,
        (Prim::Null, _) | (_, Prim::Null) => false,
        (Prim::Str(a), Prim::Str(b)) => a == b,
        _ => prim_to_number(l) == prim_to_number(r),
    }
}

/// The relational operators: `<`, `>`, `<=` and `>=`.
pub fn compare(op: &str, l: &Value, r: &Value) -> bool {
    let (l, r) = (to_primitive(l), to_primitive(r));
    if let (Prim::Str(a), Prim::Str(b)) = (&l, &r) {
        let ordering = a.encode_utf16().cmp(b.encode_utf16());
        return match op {
            "<" => ordering == Ordering::Less,
            ">" => ordering == Ordering::Greater,
            "<=" => ordering != Ordering::Greater,
            _ => ordering != Ordering::Less,
        };
    }
    let (a, b) = (prim_to_number(&l), prim_to_number(&r));
    match op {
        "<" => a < b,
        ">" => a > b,
        "<=" => a <= b,
        _ => a >= b,
    }
}
