//! PHP operator semantics over [`Value`].
//!
//! Behaviour was checked against PHP 8.5: loose `==`, ordering, numeric strings,
//! integer overflow to float, `TypeError`s for non-numeric operands, etc.

use crate::error::{Error, Result};
use crate::limits::{exceeded, Budget, ExecutionLimits, LimitKind, DEFAULT_MAX_RANGE_LENGTH};
use crate::pcre::{self, Cached, RegexLimits};
use crate::value::{float_to_int, Array, ArrayBuilder, Key, Value};
use regex::{Regex, RegexBuilder};
use std::cmp::Ordering;
use std::sync::{Arc, OnceLock};

/// A PHP number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    pub fn as_f64(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }
    pub fn into_value(self) -> Value {
        match self {
            Num::Int(i) => Value::Int(i),
            Num::Float(f) => Value::Float(f),
        }
    }
}

// ---------------------------------------------------------------------------
// Numeric strings
// ---------------------------------------------------------------------------

fn is_php_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// Parses the numeric prefix of a string.
/// Returns the number and whether the whole string (modulo surrounding
/// whitespace) was consumed.
pub fn parse_numeric_prefix(s: &str) -> Option<(Num, bool)> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && is_php_ws(b[i]) {
        i += 1;
    }
    let start = i;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let digits_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - digits_start;
    let mut is_float = false;
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        let mut j = i + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        frac_digits = j - i - 1;
        if int_digits > 0 || frac_digits > 0 {
            is_float = true;
            i = j;
        }
    }
    if int_digits == 0 && frac_digits == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            is_float = true;
            i = j;
        }
    }
    let text = &s[start..i];
    let mut end = i;
    while end < b.len() && is_php_ws(b[end]) {
        end += 1;
    }
    let whole = end == b.len();
    let num = if is_float {
        Num::Float(text.parse::<f64>().ok()?)
    } else {
        match text.parse::<i64>() {
            Ok(v) => Num::Int(v),
            Err(_) => Num::Float(text.parse::<f64>().ok()?),
        }
    };
    Some((num, whole))
}

/// `is_numeric()` for strings.
pub fn numeric_string(s: &str) -> Option<Num> {
    match parse_numeric_prefix(s) {
        Some((n, true)) => Some(n),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Conversions
// ---------------------------------------------------------------------------

/// PHP truthiness.
pub fn to_bool(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::String(s) => !(s.is_empty() || s == "0"),
        Value::Array(a) => !a.is_empty(),
        Value::Object(_) => true,
    }
}

/// `(string) $float` using PHP's default `precision` (14).
pub fn float_to_string(f: f64) -> String {
    if f.is_nan() {
        return "NAN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "INF" } else { "-INF" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0" } else { "0" }.into();
    }
    format_g(f, 14, false)
}

/// `var_export($float)`: shortest round-trip representation, with `.0` added to
/// integral values.
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "NAN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "INF" } else { "-INF" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    format_g(f, 17, true)
}

/// Mimics PHP's `smart_str_append_double` / `zend_gcvt`.
///
/// With `shortest`, the digits are the shortest round-trip ones (precision -1);
/// otherwise `precision` significant digits are used. Trailing zeros are
/// stripped; `zero_frac` forces a `.0` suffix on integral values.
fn format_g(f: f64, precision: usize, shortest: bool) -> String {
    let neg = f < 0.0;
    let a = f.abs();
    // Scientific formatting yields the digits and the decimal exponent.
    let sci = if shortest {
        format!("{:e}", a)
    } else {
        format!("{:.*e}", precision - 1, a)
    };
    let (mant, exp) = sci.split_once('e').expect("scientific format");
    let exp: i32 = exp.parse().expect("exponent");
    let mut digits: String = mant.chars().filter(|c| *c != '.').collect();
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    let decpt = exp + 1; // position of the decimal point relative to digits
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if decpt < -3 || decpt > precision as i32 {
        // Exponential notation: d.dddE+X
        out.push_str(&digits[..1]);
        out.push('.');
        if digits.len() > 1 {
            out.push_str(&digits[1..]);
        } else {
            out.push('0');
        }
        out.push('E');
        out.push(if exp < 0 { '-' } else { '+' });
        out.push_str(&exp.abs().to_string());
    } else if decpt <= 0 {
        out.push_str("0.");
        for _ in 0..(-decpt) {
            out.push('0');
        }
        out.push_str(&digits);
    } else if digits.len() as i32 <= decpt {
        out.push_str(&digits);
        for _ in 0..(decpt - digits.len() as i32) {
            out.push('0');
        }
        if shortest {
            out.push_str(".0");
        }
    } else {
        out.push_str(&digits[..decpt as usize]);
        out.push('.');
        out.push_str(&digits[decpt as usize..]);
    }
    out
}

/// PHP's string conversion (`(string) $v`) used by `~`.
pub fn to_php_string(v: &Value) -> Result<String> {
    Ok(match v {
        Value::Null => String::new(),
        Value::Bool(true) => "1".into(),
        Value::Bool(false) => String::new(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => float_to_string(*f),
        Value::String(s) => s.clone(),
        Value::Array(_) => "Array".into(),
        Value::Object(o) => o.to_php_string().ok_or_else(|| {
            Error::Type(format!(
                "Object of class {} could not be converted to string",
                o.class_name()
            ))
        })?,
    })
}

/// Coerces an argument of a string-typed built-in (`str_contains` & co).
pub(crate) fn string_arg(v: &Value, func: &str, pos: usize, name: &str) -> Result<String> {
    match v {
        Value::Array(_) => Err(Error::Type(format!(
            "{}(): Argument #{} (${}) must be of type string, array given",
            func, pos, name
        ))),
        Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_) | Value::Null => {
            to_php_string(v)
        }
        Value::Object(o) => o.to_php_string().ok_or_else(|| {
            Error::Type(format!(
                "{}(): Argument #{} (${}) must be of type string, {} given",
                func,
                pos,
                name,
                o.class_name()
            ))
        }),
    }
}

fn operand_error(left: &Value, op: &str, right: &Value) -> Error {
    Error::Type(format!(
        "Unsupported operand types: {} {} {}",
        left.type_name(),
        op,
        right.type_name()
    ))
}

/// Converts an arithmetic operand to a number (PHP 8 rules).
fn to_num(v: &Value, other: &Value, op: &str, left: bool) -> Result<Num> {
    let err = || {
        if left {
            operand_error(v, op, other)
        } else {
            operand_error(other, op, v)
        }
    };
    match v {
        Value::Null => Ok(Num::Int(0)),
        Value::Bool(b) => Ok(Num::Int(i64::from(*b))),
        Value::Int(i) => Ok(Num::Int(*i)),
        Value::Float(f) => Ok(Num::Float(*f)),
        Value::String(s) => parse_numeric_prefix(s).map(|(n, _)| n).ok_or_else(err),
        Value::Array(_) | Value::Object(_) => Err(err()),
    }
}

fn nums(l: &Value, op: &str, r: &Value) -> Result<(Num, Num)> {
    Ok((to_num(l, r, op, true)?, to_num(r, l, op, false)?))
}

/// Integer conversion for `%`, `<<`, `|`...
fn to_int_operand(v: &Value, other: &Value, op: &str, left: bool) -> Result<i64> {
    Ok(match to_num(v, other, op, left)? {
        Num::Int(i) => i,
        // PHP saturates a numeric string beyond 64 bits (an actual float wraps)
        Num::Float(f) if matches!(v, Value::String(_)) => {
            if f.is_finite() {
                f as i64
            } else {
                0
            }
        }
        Num::Float(f) => float_to_int(f),
    })
}

// ---------------------------------------------------------------------------
// Arithmetic
// ---------------------------------------------------------------------------

pub fn add(l: &Value, r: &Value) -> Result<Value> {
    if let (Value::Array(a), Value::Array(b)) = (l, r) {
        let mut out = a.clone();
        for (k, v) in b.iter() {
            if out.get(k).is_none() {
                out.insert(k.clone(), v.clone());
            }
        }
        return Ok(Value::Array(out));
    }
    let (a, b) = nums(l, "+", r)?;
    Ok(match (a, b) {
        (Num::Int(x), Num::Int(y)) => x
            .checked_add(y)
            .map_or(Value::Float(x as f64 + y as f64), Value::Int),
        _ => Value::Float(a.as_f64() + b.as_f64()),
    })
}

pub fn sub(l: &Value, r: &Value) -> Result<Value> {
    let (a, b) = nums(l, "-", r)?;
    Ok(match (a, b) {
        (Num::Int(x), Num::Int(y)) => x
            .checked_sub(y)
            .map_or(Value::Float(x as f64 - y as f64), Value::Int),
        _ => Value::Float(a.as_f64() - b.as_f64()),
    })
}

pub fn mul(l: &Value, r: &Value) -> Result<Value> {
    let (a, b) = nums(l, "*", r)?;
    Ok(match (a, b) {
        (Num::Int(x), Num::Int(y)) => x
            .checked_mul(y)
            .map_or(Value::Float(x as f64 * y as f64), Value::Int),
        _ => Value::Float(a.as_f64() * b.as_f64()),
    })
}

/// `/` (the zero check is done by the caller, like Symfony does).
pub fn div(l: &Value, r: &Value) -> Result<Value> {
    let (a, b) = nums(l, "/", r)?;
    if b.as_f64() == 0.0 {
        return Err(Error::DivisionByZero("Division by zero".into()));
    }
    Ok(match (a, b) {
        (Num::Int(x), Num::Int(y)) => {
            if y == -1 && x == i64::MIN {
                Value::Float(-(x as f64))
            } else if x % y == 0 {
                Value::Int(x / y)
            } else {
                Value::Float(x as f64 / y as f64)
            }
        }
        _ => Value::Float(a.as_f64() / b.as_f64()),
    })
}

pub fn modulo(l: &Value, r: &Value) -> Result<Value> {
    let a = to_int_operand(l, r, "%", true)?;
    let b = to_int_operand(r, l, "%", false)?;
    if b == 0 {
        return Err(Error::DivisionByZero("Modulo by zero".into()));
    }
    Ok(Value::Int(a.checked_rem(b).unwrap_or(0)))
}

pub fn pow(l: &Value, r: &Value) -> Result<Value> {
    let (a, b) = nums(l, "**", r)?;
    if let (Num::Int(base), Num::Int(exp)) = (a, b) {
        if exp >= 0 {
            return Ok(int_pow(base, exp));
        }
    }
    Ok(Value::Float(a.as_f64().powf(b.as_f64())))
}

/// `base ** exp` of two integers, `exp >= 0`, by squaring like PHP's
/// `pow_function`: once a step overflows, the rest is done in floating point,
/// which keeps PHP's rounding and the sign of huge odd powers.
fn int_pow(base: i64, exp: i64) -> Value {
    if exp == 0 {
        return Value::Int(1);
    }
    if base == 0 {
        return Value::Int(0);
    }
    let (mut result, mut square, mut left) = (1i64, base, exp);
    while left >= 1 {
        if left % 2 != 0 {
            left -= 1;
            match result.checked_mul(square) {
                Some(v) => result = v,
                None => {
                    let product = result as f64 * square as f64;
                    return Value::Float(product * (square as f64).powf(left as f64));
                }
            }
        } else {
            left /= 2;
            match square.checked_mul(square) {
                Some(v) => square = v,
                None => {
                    let product = square as f64 * square as f64;
                    return Value::Float(result as f64 * product.powf(left as f64));
                }
            }
        }
    }
    Value::Int(result)
}

pub fn neg(v: &Value) -> Result<Value> {
    // PHP: -$x is $x * -1
    mul(v, &Value::Int(-1))
}

pub fn plus(v: &Value) -> Result<Value> {
    // PHP: +$x is $x * 1
    mul(v, &Value::Int(1))
}

pub fn bit_not(v: &Value) -> Result<Value> {
    match v {
        Value::Int(i) => Ok(Value::Int(!i)),
        Value::Float(f) => Ok(Value::Int(!float_to_int(*f))),
        Value::String(s) => Ok(Value::String(
            String::from_utf8_lossy(&s.bytes().map(|b| !b).collect::<Vec<u8>>()).into_owned(),
        )),
        other => Err(Error::Type(format!(
            "Cannot perform bitwise not on {}",
            other.zend_type_name()
        ))),
    }
}

pub fn bit_op(op: &str, l: &Value, r: &Value) -> Result<Value> {
    // two strings: bytewise operation (lossy when the result is not UTF-8)
    if let (Value::String(a), Value::String(b)) = (l, r) {
        if matches!(op, "|" | "&" | "^") {
            let (a, b) = (a.as_bytes(), b.as_bytes());
            let bytes: Vec<u8> = match op {
                "|" => (0..a.len().max(b.len()))
                    .map(|i| a.get(i).copied().unwrap_or(0) | b.get(i).copied().unwrap_or(0))
                    .collect(),
                "&" => a.iter().zip(b).map(|(x, y)| x & y).collect(),
                _ => a.iter().zip(b).map(|(x, y)| x ^ y).collect(),
            };
            return Ok(Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
    let a = to_int_operand(l, r, op, true)?;
    let b = to_int_operand(r, l, op, false)?;
    Ok(Value::Int(match op {
        "|" => a | b,
        "&" => a & b,
        "^" => a ^ b,
        "<<" => {
            if b < 0 {
                return Err(Error::Arithmetic("Bit shift by negative number".into()));
            }
            if b >= 64 {
                0
            } else {
                a.wrapping_shl(b as u32)
            }
        }
        ">>" => {
            if b < 0 {
                return Err(Error::Arithmetic("Bit shift by negative number".into()));
            }
            if b >= 64 {
                if a < 0 {
                    -1
                } else {
                    0
                }
            } else {
                a >> b
            }
        }
        _ => unreachable!("unknown bit operator {op}"),
    }))
}

pub fn concat(l: &Value, r: &Value) -> Result<Value> {
    let mut s = to_php_string(l)?;
    s.push_str(&to_php_string(r)?);
    Ok(Value::String(s))
}

/// [`concat`] that checks the length of the result against the limits of
/// `budget` before building it.
pub(crate) fn concat_with(l: &Value, r: &Value, budget: &Budget<'_>) -> Result<Value> {
    let mut s = to_php_string(l)?;
    let r = to_php_string(r)?;
    budget.check_string_len(s.len().saturating_add(r.len()))?;
    s.push_str(&r);
    Ok(Value::String(s))
}

// ---------------------------------------------------------------------------
// Comparison
// ---------------------------------------------------------------------------

fn cmp_f64(a: f64, b: f64) -> Option<Ordering> {
    a.partial_cmp(&b)
}

fn cmp_num(a: Num, b: Num) -> Option<Ordering> {
    match (a, b) {
        (Num::Int(x), Num::Int(y)) => Some(x.cmp(&y)),
        _ => cmp_f64(a.as_f64(), b.as_f64()),
    }
}

fn cmp_bool(a: bool, b: bool) -> Option<Ordering> {
    Some(a.cmp(&b))
}

/// `$a <=> $b` (None when the values are uncomparable, e.g. NaN).
pub fn compare(l: &Value, r: &Value) -> Option<Ordering> {
    use Value::*;
    match (l, r) {
        (Null, Null) => Some(Ordering::Equal),
        (Bool(_) | Null, _) | (_, Bool(_) | Null) => {
            if let (Null, String(s)) = (l, r) {
                return Some(if s.is_empty() {
                    Ordering::Equal
                } else {
                    Ordering::Less
                });
            }
            if let (String(s), Null) = (l, r) {
                return Some(if s.is_empty() {
                    Ordering::Equal
                } else {
                    Ordering::Greater
                });
            }
            cmp_bool(to_bool(l), to_bool(r))
        }
        (Int(a), Int(b)) => Some(a.cmp(b)),
        (Int(_) | Float(_), Int(_) | Float(_)) => cmp_num(num_of(l)?, num_of(r)?),
        // NaN is uncomparable with any string, numeric or not
        (Float(f), String(_)) | (String(_), Float(f)) if f.is_nan() => None,
        (Int(_) | Float(_), String(s)) => match numeric_string(s) {
            Some(n) => cmp_num(num_of(l)?, n),
            None => Some(to_php_string(l).ok()?.as_bytes().cmp(s.as_bytes())),
        },
        (String(s), Int(_) | Float(_)) => match numeric_string(s) {
            Some(n) => cmp_num(n, num_of(r)?),
            None => Some(s.as_bytes().cmp(to_php_string(r).ok()?.as_bytes())),
        },
        (String(a), String(b)) => match (numeric_string(a), numeric_string(b)) {
            (Some(x), Some(y)) => cmp_numeric_strings(a, x, b, y),
            _ => Some(a.as_bytes().cmp(b.as_bytes())),
        },
        (Array(a), Array(b)) => {
            if a.len() != b.len() {
                return Some(a.len().cmp(&b.len()));
            }
            for (k, v) in a.iter() {
                match b.get(k) {
                    None => return None,
                    Some(w) => match compare(v, w) {
                        Some(Ordering::Equal) => {}
                        other => return other,
                    },
                }
            }
            Some(Ordering::Equal)
        }
        (Array(_), _) => Some(Ordering::Greater),
        (_, Array(_)) => Some(Ordering::Less),
        (Object(a), Object(b)) => {
            if Arc::ptr_eq(a, b) {
                Some(Ordering::Equal)
            } else {
                None
            }
        }
        (Object(_), _) | (_, Object(_)) => None,
    }
}

/// `Some(1)` / `Some(-1)` for a string written as an integer that does not fit
/// 64 bits (`oflow` in PHP's `is_numeric_string`).
fn integer_overflow(text: &str, value: Num) -> Option<i8> {
    match value {
        Num::Float(f) if !text.contains(['.', 'e', 'E']) => Some(if f < 0.0 { -1 } else { 1 }),
        _ => None,
    }
}

/// PHP's `zendi_smart_str_compare` for two numeric strings: when floating point
/// cannot tell two huge values apart they are compared as strings.
fn cmp_numeric_strings(a: &str, x: Num, b: &str, y: Num) -> Option<Ordering> {
    let (over_a, over_b) = (integer_overflow(a, x), integer_overflow(b, y));
    let as_strings = || Some(a.as_bytes().cmp(b.as_bytes()));
    if over_a.is_some() && over_a == over_b && x.as_f64() - y.as_f64() == 0.0 {
        return as_strings();
    }
    // an integer against a string beyond 64 bits: the overflowing side wins
    match (x, y, over_a, over_b) {
        (Num::Int(_), _, _, Some(side)) => Some(0.cmp(&side)),
        (_, Num::Int(_), Some(side), _) => Some(side.cmp(&0)),
        (Num::Float(p), Num::Float(q), _, _) if p == q && !p.is_finite() => as_strings(),
        _ => cmp_num(x, y),
    }
}

fn num_of(v: &Value) -> Option<Num> {
    match v {
        Value::Int(i) => Some(Num::Int(*i)),
        Value::Float(f) => Some(Num::Float(*f)),
        _ => None,
    }
}

pub fn less(l: &Value, r: &Value) -> bool {
    compare(l, r) == Some(Ordering::Less)
}
pub fn less_eq(l: &Value, r: &Value) -> bool {
    matches!(compare(l, r), Some(Ordering::Less | Ordering::Equal))
}
pub fn greater(l: &Value, r: &Value) -> bool {
    compare(l, r) == Some(Ordering::Greater)
}
pub fn greater_eq(l: &Value, r: &Value) -> bool {
    matches!(compare(l, r), Some(Ordering::Greater | Ordering::Equal))
}

/// PHP's `==`.
pub fn loose_eq(l: &Value, r: &Value) -> bool {
    use Value::*;
    match (l, r) {
        (Array(a), Array(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|w| loose_eq(v, w)))
        }
        (Object(a), Object(b)) => Arc::ptr_eq(a, b),
        (Object(_), Array(_)) | (Array(_), Object(_)) => false,
        (Object(o), String(s)) | (String(s), Object(o)) => {
            o.to_php_string().is_some_and(|t| &t == s)
        }
        (Object(_), Null) | (Null, Object(_)) => false,
        (Object(_), Int(_) | Float(_)) | (Int(_) | Float(_), Object(_)) => false,
        (Array(_), Int(_) | Float(_) | String(_)) | (Int(_) | Float(_) | String(_), Array(_)) => {
            false
        }
        _ => compare(l, r) == Some(Ordering::Equal),
    }
}

/// PHP's `===`.
pub fn strict_eq(l: &Value, r: &Value) -> bool {
    use Value::*;
    match (l, r) {
        (Null, Null) => true,
        (Bool(a), Bool(b)) => a == b,
        (Int(a), Int(b)) => a == b,
        (Float(a), Float(b)) => a == b,
        (String(a), String(b)) => a == b,
        (Array(a), Array(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|((ka, va), (kb, vb))| ka == kb && strict_eq(va, vb))
        }
        (Object(a), Object(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// range()
// ---------------------------------------------------------------------------

/// Maximum number of elements `..` may allocate (PHP's own limit is far
/// higher; this protects against accidental multi-gigabyte arrays).
pub const MAX_RANGE_LENGTH: u64 = 1_000_000;

/// What one element of a range costs in [`Value::approx_size`] units: the
/// entry, its integer key and the value.
const RANGE_ELEMENT_SIZE: usize = 48;

/// Checks that a range of `count` elements may be built: the cap of the
/// `..` operator, then the size limits of the array. `too_large` builds the
/// historical error used while the cap is the default one.
fn check_range_count(
    count: u128,
    budget: &Budget<'_>,
    too_large: impl Fn(u128) -> Error,
) -> Result<()> {
    if let Some(max) = budget.range_cap() {
        if count > max as u128 {
            return Err(if max == DEFAULT_MAX_RANGE_LENGTH {
                too_large(count)
            } else {
                exceeded(
                    LimitKind::MaxRangeLength,
                    max,
                    usize::try_from(count).unwrap_or(usize::MAX),
                )
            });
        }
    }
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    budget.check_array_len(count)?;
    budget.precheck_size(count.saturating_mul(RANGE_ELEMENT_SIZE))
}

/// A validated `a..b`: every check of the range (types, finiteness, the range
/// cap, the array and size limits) has run, but the elements do not exist
/// yet. [`materialise`](Self::materialise) builds them; `x in a..b` does not
/// need to when the range is a run of integers.
pub(crate) enum RangePlan {
    /// Already built (the character ranges of PHP: 256 elements at most).
    Built(Value),
    /// The integers between the two ends, in either direction.
    Ints { first: i64, last: i64 },
    /// PHP's range with a float end: `count` floats from `first` to `last`.
    Floats { first: f64, last: f64, count: u64 },
    /// The JavaScript range of numbers or characters.
    Js {
        first: f64,
        last: f64,
        length: f64,
        chars: bool,
    },
}

/// How many elements of a range are reserved before they are built (a range
/// the limits let through may be much longer: the rest grows as needed).
const MATERIALISE_RESERVE: u128 = 65_536;

impl RangePlan {
    /// The elements of the range.
    pub(crate) fn materialise(self) -> Value {
        match self {
            RangePlan::Built(value) => value,
            RangePlan::Ints { first, last } => {
                let count = (i128::from(first) - i128::from(last)).unsigned_abs() + 1;
                let mut out = ArrayBuilder::with_capacity(count.min(MATERIALISE_RESERVE) as usize);
                if first <= last {
                    for i in first..=last {
                        out.push(Value::Int(i));
                    }
                } else {
                    for i in (last..=first).rev() {
                        out.push(Value::Int(i));
                    }
                }
                Value::Array(out.build())
            }
            RangePlan::Floats { first, last, count } => {
                let mut out = ArrayBuilder::with_capacity(
                    u128::from(count).min(MATERIALISE_RESERVE) as usize,
                );
                for i in 0..count {
                    let step = i as f64;
                    out.push(Value::Float(if first <= last {
                        first + step
                    } else {
                        first - step
                    }));
                }
                Value::Array(out.build())
            }
            RangePlan::Js {
                first,
                last,
                length,
                chars,
            } => {
                let step = if first <= last { 1.0 } else { -1.0 };
                let mut out = ArrayBuilder::with_capacity(
                    u128::from(length as u64).min(MATERIALISE_RESERVE) as usize,
                );
                for i in 0..length as u64 {
                    let n = first + i as f64 * step;
                    out.push(if chars {
                        Value::String(char::from_u32(n as u32).unwrap_or('\u{fffd}').to_string())
                    } else {
                        js_number_value(n)
                    });
                }
                Value::Array(out.build())
            }
        }
    }

    /// For a range that is a list of consecutive integers: the smallest and
    /// the largest of them, and how many there are.
    pub(crate) fn int_run(&self) -> Option<(i64, i64, usize)> {
        match *self {
            RangePlan::Ints { first, last } => {
                let count = (i128::from(first) - i128::from(last)).unsigned_abs() + 1;
                Some((
                    first.min(last),
                    first.max(last),
                    usize::try_from(count).ok()?,
                ))
            }
            RangePlan::Js {
                first,
                last,
                length,
                chars: false,
            } if first.fract() == 0.0
                && last.fract() == 0.0
                && first.abs() <= JS_MAX_SAFE_INT
                && last.abs() <= JS_MAX_SAFE_INT =>
            {
                // every element is an integer of the safe range: `js_number_value` gives an `Int`
                Some((
                    first.min(last) as i64,
                    first.max(last) as i64,
                    usize::try_from(length as u64).ok()?,
                ))
            }
            _ => None,
        }
    }
}

/// PHP's `range($start, $end)` with the default step (PHP >= 8.3 semantics).
pub fn range(start: &Value, end: &Value) -> Result<Value> {
    range_with(start, end, &Budget::new(&ExecutionLimits::DEFAULT))
}

/// [`range`] under the limits of `budget`.
pub(crate) fn range_with(start: &Value, end: &Value, budget: &Budget<'_>) -> Result<Value> {
    range_plan(start, end, budget).map(RangePlan::materialise)
}

/// Every check of [`range_with`], without building the elements.
pub(crate) fn range_plan(start: &Value, end: &Value, budget: &Budget<'_>) -> Result<RangePlan> {
    // PHP refuses ranges above 2^30 elements; we also refuse anything above
    // the range cap (1,000,000 by default) to avoid accidental multi-gigabyte
    // allocations.
    const PHP_MAX_SIZE: u128 = 1_073_741_824;
    fn too_large(a: &Num, b: &Num, count: u128) -> Error {
        if count > PHP_MAX_SIZE {
            return match (a, b) {
                (Num::Int(x), Num::Int(y)) => Error::Value(format!(
                    "The supplied range exceeds the maximum array size by {} elements: start={}, end={}, step=1. Calculated size: {}. Maximum size: {}.",
                    count - PHP_MAX_SIZE, x.min(y), x.max(y), count - 1, PHP_MAX_SIZE
                )),
                _ => Error::Value(format!(
                    "The supplied range exceeds the maximum array size by {} elements: start={}, end={}, step=1.0. Max size: {}",
                    format!("{:.1}", count as f64 - PHP_MAX_SIZE as f64),
                    format!("{:.1}", a.as_f64().min(b.as_f64())),
                    format!("{:.1}", a.as_f64().max(b.as_f64())),
                    PHP_MAX_SIZE
                )),
            };
        }
        Error::Value(format!(
            "The range has {} elements, more than the {} this implementation allows",
            count, MAX_RANGE_LENGTH
        ))
    }

    // Strings: a character range unless one of them is a numeric string of
    // two bytes or more (single-byte strings are never considered numeric).
    if let (Value::String(a), Value::String(b)) = (start, end) {
        if !a.is_empty() && !b.is_empty() {
            let numeric = |s: &str| s.len() >= 2 && numeric_string(s).is_some();
            if !numeric(a) && !numeric(b) {
                let (x, y) = (a.as_bytes()[0], b.as_bytes()[0]);
                let bytes: Vec<u8> = if x <= y {
                    (x..=y).collect()
                } else {
                    (y..=x).rev().collect()
                };
                return Ok(RangePlan::Built(Value::list(
                    bytes
                        .into_iter()
                        .map(|c| Value::String(char::from(c).to_string())),
                )));
            }
        }
    }

    let convert = |v: &Value, pos: usize, name: &str| -> Result<Num> {
        Ok(match v {
            Value::Int(i) => Num::Int(*i),
            Value::Float(f) => Num::Float(*f),
            Value::Bool(b) => Num::Int(i64::from(*b)),
            Value::Null => Num::Int(0),
            Value::String(s) => numeric_string(s).unwrap_or(Num::Int(0)),
            other => {
                return Err(Error::Type(format!(
                    "range(): Argument #{} (${}) must be of type string|int|float, {} given",
                    pos,
                    name,
                    other.zend_type_name()
                )))
            }
        })
    };
    let a = convert(start, 1, "start")?;
    let b = convert(end, 2, "end")?;

    for (n, pos, name) in [(a, 1, "start"), (b, 2, "end")] {
        if let Num::Float(f) = n {
            if !f.is_finite() {
                return Err(Error::Value(format!(
                    "range(): Argument #{} (${}) must be a finite number, {} provided",
                    pos,
                    name,
                    float_to_string(f)
                )));
            }
        }
    }

    if matches!(a, Num::Float(_)) || matches!(b, Num::Float(_)) {
        let (x, y) = (a.as_f64(), b.as_f64());
        let span = (x - y).abs();
        if span != 0.0 && span < 1.0 {
            return Err(Error::Value(
                "range(): Argument #3 ($step) must be less than the range spanned by argument #1 ($start) and argument #2 ($end)".into(),
            ));
        }
        let count = (span.floor() as u128).saturating_add(1);
        check_range_count(count, budget, |c| too_large(&a, &b, c))?;
        // even with every limit lifted, PHP's own maximum array size applies
        if count > PHP_MAX_SIZE {
            return Err(too_large(&a, &b, count));
        }
        return Ok(RangePlan::Floats {
            first: x,
            last: y,
            count: count as u64,
        });
    }

    let (Num::Int(x), Num::Int(y)) = (a, b) else {
        unreachable!("float endpoints handled above")
    };
    let count = (i128::from(x) - i128::from(y)).unsigned_abs() + 1;
    check_range_count(count, budget, |c| too_large(&a, &b, c))?;
    // even with every limit lifted, PHP's own maximum array size applies
    if count > PHP_MAX_SIZE {
        return Err(too_large(&a, &b, count));
    }
    Ok(RangePlan::Ints { first: x, last: y })
}

/// `in_array($needle, $haystack, true)`.
pub fn in_array_strict(needle: &Value, haystack: &Value) -> Result<bool> {
    match haystack {
        Value::Array(a) => Ok(a.values().any(|v| strict_eq(needle, v))),
        other => Err(Error::Type(format!(
            "in_array(): Argument #2 ($haystack) must be of type array, {} given",
            other.zend_type_name()
        ))),
    }
}

/// Array lookup helper used by evaluation of `a[b]`.
pub(crate) fn array_get(a: &Array, key: &Value) -> Result<Value> {
    let k = Key::from_value(key)?;
    Ok(a.get(&k).cloned().unwrap_or(Value::Null))
}

// ---------------------------------------------------------------------------
// JavaScript semantics ([`Dialect::Js`](crate::Dialect::Js))
// ---------------------------------------------------------------------------

/// Largest integer a JavaScript number represents exactly.
const JS_MAX_SAFE_INT: f64 = 9_007_199_254_740_992.0;

/// `Number.prototype.toString()`.
pub fn js_number_to_string(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f == 0.0 {
        return "0".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sign = if f < 0.0 { "-" } else { "" };
    let sci = format!("{:e}", f.abs());
    let (mantissa, exponent) = sci.split_once('e').expect("scientific format");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exponent.parse::<i32>().expect("exponent") + 1;
    let body = if k <= n && n <= 21 {
        format!("{}{}", digits, "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{}", "0".repeat((-n) as usize), digits)
    } else {
        let e = n - 1;
        let exp = format!("e{}{}", if e < 0 { '-' } else { '+' }, e.abs());
        if k == 1 {
            format!("{}{}", digits, exp)
        } else {
            format!("{}.{}{}", &digits[..1], &digits[1..], exp)
        }
    };
    format!("{}{}", sign, body)
}

/// A JavaScript number as a [`Value`]: an `Int` when it is integral and
/// exactly representable, a `Float` otherwise (fractions, `NaN`, infinities).
pub fn js_number_value(f: f64) -> Value {
    if f.is_finite() && f.fract() == 0.0 && f.abs() <= JS_MAX_SAFE_INT {
        Value::Int(f as i64)
    } else {
        Value::Float(f)
    }
}

/// String conversion as done by a JavaScript template literal (`${value}`).
pub fn js_to_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(true) => "true".into(),
        Value::Bool(false) => "false".into(),
        Value::Int(i) => {
            if (*i as f64).abs() <= JS_MAX_SAFE_INT {
                i.to_string()
            } else {
                js_number_to_string(*i as f64)
            }
        }
        Value::Float(f) => js_number_to_string(*f),
        Value::String(s) => s.clone(),
        Value::Array(a) if a.is_list() => a
            .values()
            .map(|item| match item {
                Value::Null => String::new(),
                other => js_to_string(other),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Array(_) => "[object Object]".into(),
        Value::Object(o) => o
            .to_php_string()
            .unwrap_or_else(|| "[object Object]".into()),
    }
}

/// JavaScript truthiness.
pub fn js_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => !(f.is_nan() || *f == 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `Number(value)`.
pub fn js_to_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        Value::String(s) => js_string_to_number(s),
        Value::Array(_) => js_string_to_number(&js_to_string(v)),
        Value::Object(_) => js_string_to_number(&js_to_string(v)),
    }
}

fn js_string_to_number(s: &str) -> f64 {
    let t = s.trim_matches(crate::js::is_js_space);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return u64::from_str_radix(rest, radix).map_or(f64::NAN, |n| n as f64);
        }
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let unsigned = t.strip_prefix(['+', '-']).unwrap_or(t);
    if !unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// `===` between two JavaScript values: numbers compare by value whatever
/// their `Int` / `Float` representation, `NaN` is never equal to itself and
/// two arrays are never equal (arrays have no identity).
pub fn js_strict_eq(l: &Value, r: &Value) -> bool {
    use Value::*;
    match (l, r) {
        (Int(_) | Float(_), Int(_) | Float(_)) => js_to_number(l) == js_to_number(r),
        // arrays have no identity here and are only ever equal to themselves in JS
        (Array(_), Array(_)) => false,
        _ => strict_eq(l, r),
    }
}

/// `Array.prototype.includes()` equality (`SameValueZero`): like `===`, but
/// `NaN` equals `NaN`.
fn js_same_value_zero(l: &Value, r: &Value) -> bool {
    match (l, r) {
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
            let (a, b) = (js_to_number(l), js_to_number(r));
            a == b || (a.is_nan() && b.is_nan())
        }
        _ => js_strict_eq(l, r),
    }
}

/// The `in` operator of the TypeScript port: the haystack must be an array or
/// an object, whose values are searched.
pub fn js_in_array(needle: &Value, haystack: &Value) -> Result<bool> {
    match haystack {
        Value::Array(a) => Ok(a.values().any(|v| js_same_value_zero(needle, v))),
        Value::Object(_) => Ok(false),
        other => Err(Error::Type(format!(
            "in_array(): Argument #2 ($haystack) must be of type array, {} given",
            other.js_type_name()
        ))),
    }
}

/// `BinaryNode.range()` of the TypeScript port.
pub fn js_range(start: &Value, end: &Value) -> Result<Value> {
    js_range_with(start, end, &Budget::new(&ExecutionLimits::DEFAULT))
}

/// [`js_range`] under the limits of `budget`.
pub(crate) fn js_range_with(start: &Value, end: &Value, budget: &Budget<'_>) -> Result<Value> {
    js_range_plan(start, end, budget).map(RangePlan::materialise)
}

/// Every check of [`js_range_with`], without building the elements.
pub(crate) fn js_range_plan(start: &Value, end: &Value, budget: &Budget<'_>) -> Result<RangePlan> {
    static NUMERIC: OnceLock<Regex> = OnceLock::new();
    let numeric_re = NUMERIC.get_or_init(|| {
        Regex::new(r"^[ \t\n\r\x0b\x0c]*[+-]?(\d+(\.\d*)?|\.\d+)([eE][+-]?\d+)?[ \t\n\r\x0b\x0c]*$")
            .expect("valid numeric string pattern")
    });
    let is_numeric = |v: &Value| match v {
        Value::Int(_) | Value::Float(_) => true,
        Value::String(s) => numeric_re.is_match(s),
        _ => false,
    };
    let both_numeric = is_numeric(start) && is_numeric(end);
    let chars = matches!((start, end), (Value::String(_), Value::String(_))) && !both_numeric;
    if !chars && !both_numeric {
        return Err(Error::Type(
            "range(): Argument #1 ($start) and #2 ($end) must both be numbers or both be strings."
                .into(),
        ));
    }
    let first_char = |v: &Value| match v {
        Value::String(s) => s.chars().next().map(|c| f64::from(c as u32)),
        _ => None,
    };
    let (first, last) = if chars {
        (first_char(start), first_char(end))
    } else {
        (Some(js_to_number(start)), Some(js_to_number(end)))
    };
    let (Some(first), Some(last)) = (first, last) else {
        return Err(Error::Type(
            "range(): Argument #1 ($start) and #2 ($end) must be finite and not empty.".into(),
        ));
    };
    if !first.is_finite() || !last.is_finite() {
        return Err(Error::Type(
            "range(): Argument #1 ($start) and #2 ($end) must be finite and not empty.".into(),
        ));
    }
    let length = (last - first).abs().floor() + 1.0;
    // a length beyond u128 cannot be told from "huge"
    let count = if length >= 3.0e38 {
        u128::MAX
    } else {
        length as u128
    };
    check_range_count(count, budget, |_| {
        Error::Value(format!(
            "range(): The range would have {} elements, the maximum is {}.",
            js_number_to_string(length),
            MAX_RANGE_LENGTH
        ))
    })?;
    // no host limit can lift the absolute cap: 2^30 elements, like PHP's maximum array size
    if count > 1_073_741_824 {
        return Err(Error::Value(format!(
            "range(): The range would have {} elements, the maximum is {}.",
            js_number_to_string(length),
            1_073_741_824u64
        )));
    }
    Ok(RangePlan::Js {
        first,
        last,
        length,
        chars,
    })
}

/// `BinaryNode.evaluateMatches()` of the TypeScript port: `/pattern/flags`
/// or a bare pattern, tested against `subject`.
pub fn js_matches(regexp: &str, subject: &str) -> Result<bool> {
    js_matches_with(regexp, subject, &RegexLimits::DEFAULT)
}

/// [`js_matches`] under regular expression limits.
pub(crate) fn js_matches_with(regexp: &str, subject: &str, limits: &RegexLimits) -> Result<bool> {
    limits.check_pattern(regexp)?;
    let invalid = |why: String| {
        Error::Syntax(format!(
            "Regexp \"{}\" passed to \"matches\" is not valid.[SyntaxError: {}]",
            regexp, why
        ))
    };
    let (pattern, flags) = match regexp.rfind('/') {
        Some(end)
            if end >= 2
                && regexp.starts_with('/')
                && !regexp[1..end].contains(['\n', '\r', '\u{2028}', '\u{2029}'])
                && regexp[end + 1..].chars().all(|c| c.is_ascii_lowercase()) =>
        {
            (&regexp[1..end], &regexp[end + 1..])
        }
        _ => (regexp, ""),
    };
    let mut seen = String::new();
    for flag in flags.chars() {
        if !"dgimsuvy".contains(flag) || seen.contains(flag) {
            return Err(invalid(format!(
                "Invalid flags supplied to RegExp constructor '{}'",
                flags
            )));
        }
        seen.push(flag);
    }
    if seen.contains('u') && seen.contains('v') {
        return Err(invalid(format!(
            "Invalid flags supplied to RegExp constructor '{}'",
            flags
        )));
    }

    // a sticky expression only matches at the start (`lastIndex` is 0)
    let sticky = seen.contains('y');
    let test = |regex: &Regex| match sticky {
        true => regex.find(subject).is_some_and(|m| m.start() == 0),
        false => regex.is_match(subject),
    };
    let cache = pcre::js_cache();
    if let Some(cached) = cache.lock().unwrap().get(regexp) {
        if cached.fits(limits) {
            return Ok(test(&cached.regex));
        }
    }
    let mut builder = RegexBuilder::new(pattern);
    limits
        .configure(&mut builder)
        .case_insensitive(seen.contains('i'))
        .multi_line(seen.contains('m'))
        .dot_matches_new_line(seen.contains('s'));
    let re = builder.build().map_err(|e| {
        if limits.compiled_size.is_some() {
            if let Some(limit_error) = limits.size_error(&e) {
                return limit_error;
            }
        }
        invalid(format!(
            "Invalid regular expression: /{}/{}: {}",
            pattern, flags, e
        ))
    })?;
    let matched = test(&re);
    let cached = Cached {
        regex: re,
        size: limits.effective_size(),
        dfa: limits.effective_dfa(),
    };
    pcre::cache_insert(
        &mut cache.lock().unwrap(),
        regexp.to_owned(),
        cached,
        limits.cache_entries,
    );
    Ok(matched)
}
