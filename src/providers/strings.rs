//! `StringProvider`: PHP string functions (byte semantics, ASCII case mapping).

use super::args::Args;
use super::{bytes_to_string, php_function};
use crate::error::{Error, Result};
use crate::function::{ExpressionFunction, ExpressionFunctionProvider};
use crate::ops::to_php_string;
use crate::value::{Array, Value};

/// PHP's string functions.
#[derive(Debug, Clone, Copy, Default)]
pub struct StringProvider;

impl ExpressionFunctionProvider for StringProvider {
    fn functions(&self) -> Vec<ExpressionFunction> {
        vec![
            php_function("strtolower", |a| {
                let a = Args::new("strtolower", a, 1, 1)?;
                Ok(Value::String(a.string(0, "string")?.to_ascii_lowercase()))
            }),
            php_function("strtoupper", |a| {
                let a = Args::new("strtoupper", a, 1, 1)?;
                Ok(Value::String(a.string(0, "string")?.to_ascii_uppercase()))
            }),
            php_function("strlen", |a| {
                let a = Args::new("strlen", a, 1, 1)?;
                Ok(Value::Int(a.string(0, "string")?.len() as i64))
            }),
            php_function("trim", |a| trim_fn("trim", a, true, true)),
            php_function("ltrim", |a| trim_fn("ltrim", a, true, false)),
            php_function("rtrim", |a| trim_fn("rtrim", a, false, true)),
            php_function("ucfirst", |a| {
                let a = Args::new("ucfirst", a, 1, 1)?;
                let mut b = a.string(0, "string")?.into_bytes();
                if let Some(c) = b.first_mut() {
                    *c = c.to_ascii_uppercase();
                }
                Ok(Value::String(bytes_to_string(b)))
            }),
            php_function("lcfirst", |a| {
                let a = Args::new("lcfirst", a, 1, 1)?;
                let mut b = a.string(0, "string")?.into_bytes();
                if let Some(c) = b.first_mut() {
                    *c = c.to_ascii_lowercase();
                }
                Ok(Value::String(bytes_to_string(b)))
            }),
            php_function("ucwords", ucwords),
            php_function("strrev", |a| {
                let a = Args::new("strrev", a, 1, 1)?;
                let mut b = a.string(0, "string")?.into_bytes();
                b.reverse();
                Ok(Value::String(bytes_to_string(b)))
            }),
            php_function("explode", explode),
            php_function("str_replace", str_replace),
            php_function("substr", substr),
        ]
    }
}

/// PHP's `php_charmask()`: expands `a..z` ranges.
fn charmask(chars: &[u8]) -> [bool; 256] {
    let mut mask = [false; 256];
    let n = chars.len();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if i + 3 < n && chars[i + 1] == b'.' && chars[i + 2] == b'.' && chars[i + 3] >= c {
            for m in c..=chars[i + 3] {
                mask[m as usize] = true;
            }
            i += 4;
            continue;
        } else if i + 1 < n && c == b'.' && chars[i + 1] == b'.' {
            // invalid range (PHP warns and skips the first dot)
            i += 1;
            continue;
        }
        mask[c as usize] = true;
        i += 1;
    }
    mask
}

fn trim_fn(name: &'static str, args: &[Value], left: bool, right: bool) -> Result<Value> {
    let a = Args::new(name, args, 1, 2)?;
    let s = a.string(0, "string")?.into_bytes();
    let chars = a.opt_string(1, "characters", " \n\r\t\u{0b}\0")?;
    let mask = charmask(chars.as_bytes());
    let mut start = 0;
    let mut end = s.len();
    if left {
        while start < end && mask[s[start] as usize] {
            start += 1;
        }
    }
    if right {
        while end > start && mask[s[end - 1] as usize] {
            end -= 1;
        }
    }
    Ok(Value::String(bytes_to_string(s[start..end].to_vec())))
}

fn ucwords(args: &[Value]) -> Result<Value> {
    let a = Args::new("ucwords", args, 1, 2)?;
    let mut b = a.string(0, "string")?.into_bytes();
    let seps = a.opt_string(1, "separators", " \t\r\n\u{0c}\u{0b}")?;
    let mask = charmask(seps.as_bytes());
    let mut up = true;
    for c in b.iter_mut() {
        if up {
            *c = c.to_ascii_uppercase();
        }
        up = mask[*c as usize];
    }
    Ok(Value::String(bytes_to_string(b)))
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.len() > hay.len() || from > hay.len() - needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

fn explode(args: &[Value]) -> Result<Value> {
    let a = Args::new("explode", args, 2, 3)?;
    let sep = a.string(0, "separator")?.into_bytes();
    let s = a.string(1, "string")?.into_bytes();
    let limit = a.opt_int(2, "limit", i64::MAX)?;
    if sep.is_empty() {
        return Err(Error::Value(
            "explode(): Argument #1 ($separator) must not be empty".into(),
        ));
    }
    let mut parts: Vec<Vec<u8>> = Vec::new();
    if s.is_empty() {
        if limit >= 0 {
            parts.push(Vec::new());
        }
    } else {
        let max = if limit > 0 { limit as u64 } else { u64::MAX };
        let mut pos = 0;
        while (parts.len() as u64) + 1 < max {
            match find(&s, &sep, pos) {
                Some(i) => {
                    parts.push(s[pos..i].to_vec());
                    pos = i + sep.len();
                }
                None => break,
            }
        }
        parts.push(s[pos..].to_vec());
        if limit == 0 {
            // limit 0 behaves like 1
            parts = vec![s.clone()];
        } else if limit < 0 {
            let drop = limit.unsigned_abs() as usize;
            let keep = parts.len().saturating_sub(drop);
            parts.truncate(keep);
        }
    }
    Ok(Value::list(
        parts.into_iter().map(|p| Value::String(bytes_to_string(p))),
    ))
}

fn replace_in(subject: &[u8], search: &[Vec<u8>], replace: &[Option<Vec<u8>>]) -> Vec<u8> {
    let mut cur = subject.to_vec();
    for (i, s) in search.iter().enumerate() {
        if s.is_empty() {
            continue;
        }
        let r: &[u8] = replace.get(i).and_then(|r| r.as_deref()).unwrap_or(b"");
        let mut out = Vec::with_capacity(cur.len());
        let mut pos = 0;
        while let Some(i) = find(&cur, s, pos) {
            out.extend_from_slice(&cur[pos..i]);
            out.extend_from_slice(r);
            pos = i + s.len();
        }
        out.extend_from_slice(&cur[pos..]);
        cur = out;
    }
    cur
}

fn str_replace(args: &[Value]) -> Result<Value> {
    let a = Args::new("str_replace", args, 3, 4)?;
    if a.len() == 4 {
        return Err(Error::Php(
            "str_replace(): Argument #4 ($count) could not be passed by reference".into(),
        ));
    }
    let bad = |i: usize, name: &str, v: &Value| {
        Error::Type(format!(
            "str_replace(): Argument #{} (${}) must be of type array|string, {} given",
            i,
            name,
            v.zend_type_name()
        ))
    };
    let to_bytes = |v: &Value| -> Result<Vec<u8>> { Ok(to_php_string(v)?.into_bytes()) };

    let (search_v, replace_v, subject_v) =
        (a.get(0).unwrap(), a.get(1).unwrap(), a.get(2).unwrap());
    let search: Vec<Vec<u8>> = match search_v {
        Value::Array(arr) => arr.values().map(to_bytes).collect::<Result<_>>()?,
        Value::Object(_) => return Err(bad(1, "search", search_v)),
        v => vec![to_bytes(v)?],
    };
    let replace: Vec<Option<Vec<u8>>> = match (search_v, replace_v) {
        (Value::Array(_), Value::Array(arr)) => arr
            .values()
            .map(|v| to_bytes(v).map(Some))
            .collect::<Result<_>>()?,
        (Value::Array(_), Value::Object(_)) => return Err(bad(2, "replace", replace_v)),
        (Value::Array(_), v) => {
            let r = to_bytes(v)?;
            vec![Some(r); search.len()]
        }
        (_, Value::Array(_)) => {
            return Err(Error::Type(
                "str_replace(): Argument #2 ($replace) must be of type string when argument #1 ($search) is a string".into(),
            ))
        }
        (_, Value::Object(_)) => return Err(bad(2, "replace", replace_v)),
        (_, v) => vec![Some(to_bytes(v)?)],
    };
    match subject_v {
        Value::Array(arr) => {
            let mut out = Array::new();
            for (k, v) in arr.iter() {
                let r = replace_in(&to_bytes(v)?, &search, &replace);
                out.insert(k.clone(), Value::String(bytes_to_string(r)));
            }
            Ok(Value::Array(out))
        }
        Value::Object(_) => Err(bad(3, "subject", subject_v)),
        v => Ok(Value::String(bytes_to_string(replace_in(
            &to_bytes(v)?,
            &search,
            &replace,
        )))),
    }
}

fn substr(args: &[Value]) -> Result<Value> {
    let a = Args::new("substr", args, 2, 3)?;
    let s = a.string(0, "string")?.into_bytes();
    let n = s.len() as i64;
    let mut offset = a.int(1, "offset")?;
    let length = a.nullable_int(2, "length")?;
    if offset > n {
        return Ok(Value::String(String::new()));
    }
    if offset < 0 {
        offset = (n + offset).max(0);
    }
    let mut len = match length {
        None => n - offset,
        Some(l) => l,
    };
    if len < 0 {
        len = (n - offset + len).max(0);
    } else if len > n - offset {
        len = n - offset;
    }
    let (o, l) = (offset as usize, len as usize);
    Ok(Value::String(bytes_to_string(s[o..o + l].to_vec())))
}
