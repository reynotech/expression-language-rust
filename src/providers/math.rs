//! `MathProvider`: `abs`, `ceil`, `floor`, `round`, `sqrt`, `pow`.

use super::args::Args;
use super::php_function;
use crate::error::{Error, Result};
use crate::function::{ExpressionFunction, ExpressionFunctionProvider};
use crate::ops::{self, Num};
use crate::value::Value;

/// PHP's math functions (`min` and `max` are already built in).
#[derive(Debug, Clone, Copy, Default)]
pub struct MathProvider;

impl ExpressionFunctionProvider for MathProvider {
    fn functions(&self) -> Vec<ExpressionFunction> {
        vec![
            php_function("abs", abs),
            php_function("ceil", |a| float_fn("ceil", a, f64::ceil)),
            php_function("floor", |a| float_fn("floor", a, f64::floor)),
            php_function("round", round),
            php_function("sqrt", sqrt),
            php_function("pow", pow),
        ]
    }
}

fn abs(args: &[Value]) -> Result<Value> {
    let a = Args::new("abs", args, 1, 1)?;
    Ok(match a.num(0, "num")? {
        Num::Int(i) => match i.checked_abs() {
            Some(v) => Value::Int(v),
            None => Value::Float(-(i as f64)),
        },
        Num::Float(f) => Value::Float(f.abs()),
    })
}

fn float_fn(name: &'static str, args: &[Value], f: fn(f64) -> f64) -> Result<Value> {
    let a = Args::new(name, args, 1, 1)?;
    Ok(Value::Float(f(a.num(0, "num")?.as_f64())))
}

fn sqrt(args: &[Value]) -> Result<Value> {
    let a = Args::new("sqrt", args, 1, 1)?;
    Ok(Value::Float(a.float(0, "num")?.sqrt()))
}

fn pow(args: &[Value]) -> Result<Value> {
    let a = Args::new("pow", args, 2, 2)?;
    let (base, exp) = (a.get(0).unwrap(), a.get(1).unwrap());
    let result = ops::pow(base, exp)?;
    // PHP's integer power keeps the sign of an overflowing odd power
    if let (Value::Float(f), Value::Int(b), Value::Int(e)) = (&result, base, exp) {
        if f.is_infinite() && *b < 0 && *e % 2 != 0 {
            return Ok(Value::Float(f64::NEG_INFINITY));
        }
    }
    Ok(result)
}

const ROUND_HALF_UP: i64 = 1;
const ROUND_HALF_DOWN: i64 = 2;
const ROUND_HALF_EVEN: i64 = 3;
const ROUND_HALF_ODD: i64 = 4;

fn round(args: &[Value]) -> Result<Value> {
    let a = Args::new("round", args, 1, 3)?;
    let num = a.num(0, "num")?;
    let precision = a.opt_int(1, "precision", 0)?;
    let mode = a.opt_int(2, "mode", ROUND_HALF_UP)?;
    if !(ROUND_HALF_UP..=ROUND_HALF_ODD).contains(&mode) {
        return Err(Error::Value(
            "round(): Argument #3 ($mode) must be a valid rounding mode (RoundingMode::*)".into(),
        ));
    }
    let places = precision.clamp(i64::from(i32::MIN) + 1, i64::from(i32::MAX)) as i32;
    Ok(Value::Float(match num {
        Num::Int(i) if places >= 0 => i as f64,
        n => php_round(n.as_f64(), places, mode),
    }))
}

/// Rounds `value` like PHP >= 8.4: the decision is taken on the shortest
/// decimal representation of the number, so `round(1.005, 2)` is `1.01`.
fn php_round(value: f64, places: i32, mode: i64) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    if places < -400 {
        return 0.0;
    }
    let neg = value < 0.0;
    let sci = format!("{:e}", value.abs());
    let (mant, exp) = sci.split_once('e').expect("scientific format");
    let exp: i64 = exp.parse().expect("exponent");
    let digits: Vec<u8> = mant
        .bytes()
        .filter(|b| *b != b'.')
        .map(|b| b - b'0')
        .collect();
    let keep = exp + 1 + i64::from(places);
    let signed_zero = if neg { -0.0 } else { 0.0 };
    if keep >= digits.len() as i64 {
        return value;
    }
    if keep < 0 {
        return signed_zero;
    }
    let keep = keep as usize;
    let rest = &digits[keep..];
    let first = rest[0];
    let rest_nonzero = rest[1..].iter().any(|d| *d != 0);
    let last_kept = if keep == 0 { 0 } else { digits[keep - 1] };
    let up = match first.cmp(&5) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal if rest_nonzero => true,
        std::cmp::Ordering::Equal => match mode {
            ROUND_HALF_UP => true,
            ROUND_HALF_DOWN => false,
            ROUND_HALF_EVEN => last_kept % 2 == 1,
            _ => last_kept % 2 == 0,
        },
    };
    let mut n: u128 = digits[..keep]
        .iter()
        .fold(0u128, |acc, d| acc * 10 + u128::from(*d));
    if up {
        n += 1;
    }
    if n == 0 {
        return signed_zero;
    }
    let text = format!("{}{}e{}", if neg { "-" } else { "" }, n, -i64::from(places));
    text.parse::<f64>().unwrap_or(value)
}
