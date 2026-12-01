//! A small PCRE-flavoured front end over the `regex` crate: pattern strings
//! with delimiters and modifiers (`/foo/i`), as accepted by PHP's `preg_match`.
//!
//! Only the features the `regex` crate supports are available (no
//! lookaround or backreferences).

use regex::{Regex, RegexBuilder};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const CACHE_LIMIT: usize = 4096;

fn cache() -> &'static Mutex<HashMap<String, Regex>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Regex>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Runs `preg_match($pattern, $subject)`.
///
/// The error is the text PHP would append after `preg_match()` in its warning,
/// for instance `": Delimiter must not be alphanumeric, backslash, or NUL byte"`.
pub fn preg_match(pattern: &str, subject: &str) -> Result<bool, String> {
    if let Some(re) = cache().lock().unwrap().get(pattern) {
        return Ok(re.is_match(subject));
    }
    let re = compile(pattern)?;
    let matched = re.is_match(subject);
    let mut cache = cache().lock().unwrap();
    if cache.len() >= CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(pattern.to_owned(), re);
    Ok(matched)
}

fn compile(pattern: &str) -> Result<Regex, String> {
    let p = pattern.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let mut chars = p.char_indices();
    let Some((_, delim)) = chars.next() else {
        return Err(": Empty regular expression".into());
    };
    if delim.is_alphanumeric() || delim == '\\' || delim == '\0' {
        return Err(": Delimiter must not be alphanumeric, backslash, or NUL byte".into());
    }
    let (closing, nested) = match delim {
        '(' => (')', true),
        '[' => (']', true),
        '{' => ('}', true),
        '<' => ('>', true),
        d => (d, false),
    };
    let body_start = delim.len_utf8();
    let mut depth = 1;
    let mut end = None;
    let mut iter = p[body_start..].char_indices();
    while let Some((i, c)) = iter.next() {
        if c == '\\' {
            iter.next();
            continue;
        }
        if nested && c == delim {
            depth += 1;
        } else if c == closing {
            depth -= 1;
            if depth == 0 || !nested {
                end = Some(body_start + i);
                break;
            }
        }
    }
    let Some(end) = end else {
        return Err(if nested {
            format!(": No ending matching delimiter '{}' found", closing)
        } else {
            format!(": No ending delimiter '{}' found", closing)
        });
    };
    let body = &p[body_start..end];
    let modifiers = &p[end + closing.len_utf8()..];

    let mut builder_flags = (false, false, false, false, false); // i m s x U
    let mut anchored = false;
    for m in modifiers.chars() {
        match m {
            'i' => builder_flags.0 = true,
            'm' => builder_flags.1 = true,
            's' => builder_flags.2 = true,
            'x' => builder_flags.3 = true,
            'U' => builder_flags.4 = true,
            'A' => anchored = true,
            'u' | 'D' | 'S' | 'X' | 'J' | 'n' | ' ' | '\n' | '\r' => {}
            other => return Err(format!(": Unknown modifier '{}'", other)),
        }
    }
    let source = if anchored {
        format!("\\A(?:{})", body)
    } else {
        body.to_owned()
    };
    RegexBuilder::new(&source)
        .case_insensitive(builder_flags.0)
        .multi_line(builder_flags.1)
        .dot_matches_new_line(builder_flags.2)
        .ignore_whitespace(builder_flags.3)
        .swap_greed(builder_flags.4)
        .build()
        .map_err(|e| {
            format!(
                ": Compilation failed: {} at offset 0",
                e.to_string()
                    .lines()
                    .last()
                    .unwrap_or("invalid pattern")
                    .trim()
            )
        })
}
