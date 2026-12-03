//! Helpers for the [`Dialect::Js`](crate::Dialect::Js) compiler and dumper:
//! JavaScript number/string conversion and JavaScript object key ordering.

use crate::function::ExpressionFunction;
use crate::value::{Key, Value};

impl ExpressionFunction {
    /// The JavaScript-flavoured twin of [`simple`](ExpressionFunction::simple)
    /// (the TypeScript port's `ExpressionFunction.fromJs()`): the compiled form
    /// is the plain call `name(args)`, without PHP's leading backslash.
    pub fn simple_js<E>(name: impl Into<String>, evaluator: E) -> Self
    where
        E: Fn(&[Value]) -> crate::error::Result<Value> + Send + Sync + 'static,
    {
        let name = name.into();
        let js_name = name.clone();
        ExpressionFunction::new(
            name,
            move |args| format!("{}({})", js_name, args.join(", ")),
            move |_, args| evaluator(args),
        )
    }
}

/// JavaScript's `String(number)` (`Number::toString`).
pub(crate) fn number_to_string(f: f64) -> String {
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
    // shortest round-trip digits: "d.ddde<exp>"
    let sci = format!("{:e}", f.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let exp: i32 = exp.parse().unwrap_or(0);
    let k = digits.len() as i32;
    let n = exp + 1;
    let body = if k <= n && n <= 21 {
        format!("{}{}", digits, "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{}", "0".repeat((-n) as usize), digits)
    } else {
        let e = n - 1;
        let e_sign = if e < 0 { "-" } else { "+" };
        if k == 1 {
            format!("{}e{}{}", digits, e_sign, e.abs())
        } else {
            format!("{}.{}e{}{}", &digits[..1], &digits[1..], e_sign, e.abs())
        }
    };
    format!("{}{}", sign, body)
}

/// JavaScript's `String(value)` for the values a constant can hold.
pub(crate) fn value_to_string(value: &Value) -> String {
    match value {
        Value::Null | Value::Object(_) => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => number_to_string(*f),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .values()
            .map(|v| match v {
                Value::Null => String::new(),
                other => value_to_string(other),
            })
            .collect::<Vec<_>>()
            .join(","),
    }
}

/// The property key a JavaScript object gets for a constant used as a key.
pub(crate) fn property_key(value: &Value) -> String {
    value_to_string(value)
}

/// What ECMAScript trims: Unicode white space and line terminators, with
/// U+FEFF and without U+0085.
pub(crate) fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// JavaScript's `parseInt(s)` (radix 10), `None` for `NaN`.
pub(crate) fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim_start_matches(is_js_space);
    let (negative, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    let n: i64 = digits.parse().unwrap_or(i64::MAX);
    Some(if negative { -n } else { n })
}

/// Whether a key is a canonical array index (`"0"`, `"17"`, not `"01"`).
fn is_array_index(key: &str) -> Option<u64> {
    if key.is_empty() || key.len() > 10 || !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    let n: u64 = key.parse().ok()?;
    (n < u32::MAX as u64).then_some(n)
}

/// What assigning every `(key, value)` pair to a JavaScript object yields,
/// in `Object.keys()` order: array-index keys ascending first, then the
/// others in insertion order; a repeated key keeps its first position and its
/// last value.
pub(crate) fn object_entries<T: Clone>(
    pairs: impl IntoIterator<Item = (String, T)>,
) -> Vec<(String, T)> {
    let mut entries: Vec<(String, T)> = Vec::new();
    for (key, value) in pairs {
        match entries.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => entries.push((key, value)),
        }
    }
    let (mut indexed, rest): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .partition(|(k, _)| is_array_index(k).is_some());
    indexed.sort_by_key(|(k, _)| is_array_index(k));
    indexed.extend(rest);
    indexed
}

/// `ArrayNode::isHash`: the keys are not `0, 1, 2...` in order.
pub(crate) fn is_hash<T>(entries: &[(String, T)]) -> bool {
    entries
        .iter()
        .enumerate()
        .any(|(i, (k, _))| parse_int(k) != Some(i as i64))
}

/// A string key as the JS dumper shows it: `Key` to JS property string.
pub(crate) fn key_to_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::Str(s) => s.clone(),
    }
}

/// Validates a `matches` pattern the way the TypeScript port does (`/body/flags`
/// or a bare pattern) and compiles it. The error is the message of the
/// underlying engine.
pub(crate) fn compile_regexp(pattern: &str) -> Result<regex::Regex, String> {
    let (body, flags) = split_delimited(pattern);
    let mut builder = regex::RegexBuilder::new(body);
    for flag in flags.chars() {
        match flag {
            'i' => {
                builder.case_insensitive(true);
            }
            'm' => {
                builder.multi_line(true);
            }
            's' => {
                builder.dot_matches_new_line(true);
            }
            'g' | 'u' | 'y' | 'd' => {}
            other => {
                return Err(format!(
                    "Invalid flags supplied to RegExp constructor '{}'",
                    other
                ))
            }
        }
    }
    builder.build().map_err(|e| e.to_string())
}

/// `/^\/(.+)\/([a-z]*)$/.exec(pattern)`: the body and flags, or the whole pattern.
fn split_delimited(pattern: &str) -> (&str, &str) {
    if let Some(inner) = pattern.strip_prefix('/') {
        if let Some(last) = inner.rfind('/') {
            let (body, flags) = (&inner[..last], &inner[last + 1..]);
            if !body.is_empty() && flags.bytes().all(|b| b.is_ascii_lowercase()) {
                return (body, flags);
            }
        }
    }
    (pattern, "")
}

/// Whether the pattern is a syntax error in JavaScript. Features of
/// JavaScript regexps the `regex` crate cannot express (look-around,
/// backreferences) are not reported.
pub(crate) fn regexp_error(pattern: &str) -> Option<String> {
    match compile_regexp(pattern) {
        Ok(_) => None,
        Err(message) => {
            let unsupported = message.contains("look-around") || message.contains("backreference");
            (!unsupported).then_some(message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(number_to_string(42.0), "42");
        assert_eq!(number_to_string(1e-6), "0.000001");
        assert_eq!(number_to_string(1e-7), "1e-7");
        assert_eq!(number_to_string(1.23456789e20), "123456789000000000000");
        assert_eq!(number_to_string(1e21), "1e+21");
        assert_eq!(number_to_string(1.5e300), "1.5e+300");
        assert_eq!(number_to_string(-0.5), "-0.5");
        assert_eq!(number_to_string(3.3), "3.3");
        assert_eq!(number_to_string(f64::NEG_INFINITY), "-Infinity");
    }

    #[test]
    fn object_order() {
        let e = object_entries(vec![("b".to_string(), 1), ("0".to_string(), 2)]);
        assert_eq!(e[0].0, "0");
        assert!(is_hash(&e));
        let e = object_entries(vec![("1".to_string(), 1), ("0".to_string(), 2)]);
        assert!(!is_hash(&e));
    }

    #[test]
    fn regexps() {
        assert!(regexp_error("/^[a-z]+$/i").is_none());
        assert!(regexp_error("/[invalid[/").is_some());
        assert!(regexp_error("^a(?=b)").is_none());
    }
}
