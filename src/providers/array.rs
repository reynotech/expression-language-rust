//! `ArrayProvider`: `count`, `implode`, `array_*`, `in_array`.

use super::args::Args;
use super::php_function;
use crate::error::{Error, Result};
use crate::function::{ExpressionFunction, ExpressionFunctionProvider};
use crate::ops::{self, loose_eq, parse_numeric_prefix, strict_eq, to_php_string, Num};
use crate::value::{Array, Key, Value};
use std::cmp::Ordering;
use std::collections::HashSet;

/// PHP's array functions.
#[derive(Debug, Clone, Copy, Default)]
pub struct ArrayProvider;

impl ExpressionFunctionProvider for ArrayProvider {
    fn functions(&self) -> Vec<ExpressionFunction> {
        vec![
            php_function("count", count),
            php_function("implode", implode),
            php_function("array_keys", array_keys),
            php_function("array_values", |a| {
                let a = Args::new("array_values", a, 1, 1)?;
                Ok(Value::list(a.array(0, "array")?.values().cloned()))
            }),
            php_function("array_merge", array_merge),
            php_function("array_reverse", array_reverse),
            php_function("array_unique", array_unique),
            php_function("array_sum", array_sum),
            php_function("in_array", in_array),
            php_function("array_intersect", array_intersect),
            php_function("array_slice", array_slice),
        ]
    }
}

fn count_array(a: &Array, recursive: bool) -> i64 {
    a.values().fold(a.len() as i64, |n, v| match v {
        Value::Array(inner) if recursive => n + count_array(inner, true),
        _ => n,
    })
}

fn count(args: &[Value]) -> Result<Value> {
    let a = Args::new("count", args, 1, 2)?;
    let mode = a.opt_int(1, "mode", 0)?;
    if mode != 0 && mode != 1 {
        return Err(Error::Value(
            "count(): Argument #2 ($mode) must be either COUNT_NORMAL or COUNT_RECURSIVE".into(),
        ));
    }
    let arr = match a.get(0).unwrap() {
        Value::Array(arr) => arr,
        _ => {
            return Err(Error::Type(format!(
                "count(): Argument #1 ($value) must be of type Countable|array, {} given",
                a.get(0).unwrap().zend_type_name()
            )))
        }
    };
    Ok(Value::Int(count_array(arr, mode == 1)))
}

fn implode(args: &[Value]) -> Result<Value> {
    let a = Args::new("implode", args, 1, 2)?;
    let null_pieces = || {
        Error::Type(
            "implode(): If argument #1 ($separator) is of type string, argument #2 ($array) must be of type array, null given".into(),
        )
    };
    let (sep, pieces): (String, &Array) = if a.len() == 1 {
        match a.get(0).unwrap() {
            Value::Array(p) => (String::new(), p),
            _ => return Err(null_pieces()),
        }
    } else {
        let pieces = match a.get(1).unwrap() {
            Value::Array(p) => p,
            Value::Null => match a.get(0).unwrap() {
                Value::Array(p) => {
                    return Ok(Value::String(join(p, "")?));
                }
                _ => return Err(null_pieces()),
            },
            _ => return Err(a.type_error(1, "array", "?array")),
        };
        if matches!(a.get(0).unwrap(), Value::Array(_)) {
            return Err(a.type_error(0, "separator", "string"));
        }
        (a.string(0, "separator")?, pieces)
    };
    Ok(Value::String(join(pieces, &sep)?))
}

fn join(pieces: &Array, sep: &str) -> Result<String> {
    let mut out = String::new();
    for (i, v) in pieces.values().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        out.push_str(&to_php_string(v)?);
    }
    Ok(out)
}

fn array_keys(args: &[Value]) -> Result<Value> {
    let a = Args::new("array_keys", args, 1, 3)?;
    let arr = a.array(0, "array")?;
    if a.len() == 1 {
        return Ok(Value::list(arr.keys().map(Key::to_value)));
    }
    let needle = a.get(1).unwrap();
    let strict = a.opt_bool(2, "strict", false)?;
    Ok(Value::list(
        arr.iter()
            .filter(|(_, v)| {
                if strict {
                    strict_eq(needle, v)
                } else {
                    loose_eq(needle, v)
                }
            })
            .map(|(k, _)| k.to_value()),
    ))
}

fn variadic_arrays<'a>(name: &'static str, args: &'a [Value]) -> Result<Vec<&'a Array>> {
    let mut out = Vec::new();
    for (i, v) in args.iter().enumerate() {
        match v {
            Value::Array(a) => out.push(a),
            other => {
                return Err(Error::Type(format!(
                    "{}(): Argument #{} must be of type array, {} given",
                    name,
                    i + 1,
                    other.zend_type_name()
                )))
            }
        }
    }
    Ok(out)
}

fn array_merge(args: &[Value]) -> Result<Value> {
    let arrays = variadic_arrays("array_merge", args)?;
    let mut out = Array::new();
    for arr in arrays {
        for (k, v) in arr.iter() {
            match k {
                Key::Int(_) => out.push(v.clone()),
                Key::Str(_) => out.insert(k.clone(), v.clone()),
            }
        }
    }
    Ok(Value::Array(out))
}

fn array_reverse(args: &[Value]) -> Result<Value> {
    let a = Args::new("array_reverse", args, 1, 2)?;
    let arr = a.array(0, "array")?;
    let preserve = a.opt_bool(1, "preserve_keys", false)?;
    let items: Vec<(&Key, &Value)> = arr.iter().collect();
    let mut out = Array::new();
    for (k, v) in items.into_iter().rev() {
        match k {
            Key::Int(_) if !preserve => out.push(v.clone()),
            _ => out.insert(k.clone(), v.clone()),
        }
    }
    Ok(Value::Array(out))
}

const SORT_NUMERIC: i64 = 1;
const SORT_STRING: i64 = 2;
const SORT_LOCALE_STRING: i64 = 5;

fn to_f64(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        Value::String(s) => parse_numeric_prefix(s).map_or(0.0, |(n, _)| n.as_f64()),
        Value::Array(a) => f64::from(u8::from(!a.is_empty())),
        Value::Object(_) => 1.0,
    }
}

fn array_unique(args: &[Value]) -> Result<Value> {
    let a = Args::new("array_unique", args, 1, 2)?;
    let arr = a.array(0, "array")?;
    let flags = a.opt_int(1, "flags", SORT_STRING)?;
    let mut out = Array::new();
    if flags == SORT_STRING || flags == SORT_LOCALE_STRING {
        let mut seen = HashSet::new();
        for (k, v) in arr.iter() {
            if seen.insert(to_php_string(v)?) {
                out.insert(k.clone(), v.clone());
            }
        }
        return Ok(Value::Array(out));
    }
    // sort-based: sort (stably), then drop elements equal to the last kept one
    let items: Vec<(&Key, &Value)> = arr.iter().collect();
    let cmp = |x: &Value, y: &Value| -> Ordering {
        if flags == SORT_NUMERIC {
            to_f64(x)
                .partial_cmp(&to_f64(y))
                .unwrap_or(Ordering::Greater)
        } else {
            ops::compare(x, y).unwrap_or(Ordering::Greater)
        }
    };
    let mut order: Vec<usize> = (0..items.len()).collect();
    for i in 1..order.len() {
        let mut j = i;
        while j > 0 && cmp(items[order[j - 1]].1, items[order[j]].1) == Ordering::Greater {
            order.swap(j - 1, j);
            j -= 1;
        }
    }
    let mut removed = vec![false; items.len()];
    if let Some(&first) = order.first() {
        let mut last = first;
        for &idx in &order[1..] {
            if cmp(items[last].1, items[idx].1) == Ordering::Equal {
                removed[idx] = true;
            } else {
                last = idx;
            }
        }
    }
    for (i, (k, v)) in items.into_iter().enumerate() {
        if !removed[i] {
            out.insert(k.clone(), v.clone());
        }
    }
    Ok(Value::Array(out))
}

fn array_sum(args: &[Value]) -> Result<Value> {
    let a = Args::new("array_sum", args, 1, 1)?;
    let arr = a.array(0, "array")?;
    let mut sum = Value::Int(0);
    for v in arr.values() {
        let n = match v {
            Value::Array(_) | Value::Object(_) => continue,
            Value::Null => Num::Int(0),
            Value::Bool(b) => Num::Int(i64::from(*b)),
            Value::Int(i) => Num::Int(*i),
            Value::Float(f) => Num::Float(*f),
            Value::String(s) => parse_numeric_prefix(s).map_or(Num::Int(0), |(n, _)| n),
        };
        sum = ops::add(&sum, &n.into_value())?;
    }
    Ok(sum)
}

fn in_array(args: &[Value]) -> Result<Value> {
    let a = Args::new("in_array", args, 2, 3)?;
    let hay = a.array(1, "haystack")?;
    let strict = a.opt_bool(2, "strict", false)?;
    let needle = a.get(0).unwrap();
    Ok(Value::Bool(hay.values().any(|v| {
        if strict {
            strict_eq(needle, v)
        } else {
            loose_eq(needle, v)
        }
    })))
}

fn array_intersect(args: &[Value]) -> Result<Value> {
    let a = Args::new("array_intersect", args, 1, usize::MAX)?;
    let first = a.array(0, "array")?;
    let mut others: Vec<HashSet<String>> = Vec::new();
    for (i, v) in args.iter().enumerate().skip(1) {
        match v {
            Value::Array(arr) => {
                let mut set = HashSet::new();
                for x in arr.values() {
                    set.insert(to_php_string(x)?);
                }
                others.push(set);
            }
            other => {
                return Err(Error::Type(format!(
                    "array_intersect(): Argument #{} must be of type array, {} given",
                    i + 1,
                    other.zend_type_name()
                )))
            }
        }
    }
    let mut out = Array::new();
    for (k, v) in first.iter() {
        let s = to_php_string(v)?;
        if others.iter().all(|set| set.contains(&s)) {
            out.insert(k.clone(), v.clone());
        }
    }
    Ok(Value::Array(out))
}

fn array_slice(args: &[Value]) -> Result<Value> {
    let a = Args::new("array_slice", args, 2, 4)?;
    let arr = a.array(0, "array")?;
    let mut offset = a.int(1, "offset")?;
    let length = a.nullable_int(2, "length")?;
    let preserve = a.opt_bool(3, "preserve_keys", false)?;
    let n = arr.len() as i64;
    if offset > n {
        return Ok(Value::Array(Array::new()));
    }
    if offset < 0 {
        offset = (n + offset).max(0);
    }
    let mut len = length.unwrap_or(n);
    if len < 0 {
        len += n - offset;
    } else if offset.saturating_add(len) > n {
        len = n - offset;
    }
    let mut out = Array::new();
    if len <= 0 {
        return Ok(Value::Array(out));
    }
    for (k, v) in arr.iter().skip(offset as usize).take(len as usize) {
        match k {
            Key::Int(_) if !preserve => out.push(v.clone()),
            _ => out.insert(k.clone(), v.clone()),
        }
    }
    Ok(Value::Array(out))
}
