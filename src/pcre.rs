//! A small PCRE-flavoured front end over the `regex` crate: pattern strings
//! with delimiters and modifiers (`/foo/i`), as accepted by PHP's `preg_match`.
//!
//! Only the features the `regex` crate supports are available (no
//! lookaround or backreferences).

use crate::limits::{exceeded, ExecutionLimits, LimitKind, DEFAULT_MAX_REGEX_CACHE_ENTRIES};
use crate::Error;
use regex::{Regex, RegexBuilder};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// The `size_limit` of the `regex` crate when none is configured.
pub(crate) const DEFAULT_SIZE_LIMIT: usize = 10 * (1 << 20);
/// The `dfa_size_limit` of the `regex` crate when none is configured.
pub(crate) const DEFAULT_DFA_SIZE_LIMIT: usize = 2 * (1 << 20);

/// The regular expression limits of an evaluation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RegexLimits {
    pub max_pattern_length: Option<usize>,
    pub compiled_size: Option<usize>,
    pub dfa_size: Option<usize>,
    pub cache_entries: usize,
}

impl RegexLimits {
    pub(crate) const DEFAULT: RegexLimits = RegexLimits {
        max_pattern_length: None,
        compiled_size: None,
        dfa_size: None,
        cache_entries: DEFAULT_MAX_REGEX_CACHE_ENTRIES,
    };

    pub(crate) fn from_limits(limits: &ExecutionLimits) -> Self {
        RegexLimits {
            max_pattern_length: limits.max_regex_pattern_length,
            compiled_size: limits.max_regex_compiled_size,
            dfa_size: limits.max_regex_dfa_size,
            cache_entries: limits
                .max_regex_cache_entries
                .unwrap_or(DEFAULT_MAX_REGEX_CACHE_ENTRIES),
        }
    }

    /// Fails when the pattern is longer than the limit allows.
    pub(crate) fn check_pattern(&self, pattern: &str) -> Result<(), Error> {
        match self.max_pattern_length {
            Some(max) if pattern.len() > max => Err(exceeded(
                LimitKind::MaxRegexPatternLength,
                max,
                pattern.len(),
            )),
            _ => Ok(()),
        }
    }

    pub(crate) fn effective_size(&self) -> usize {
        self.compiled_size.unwrap_or(DEFAULT_SIZE_LIMIT)
    }

    pub(crate) fn effective_dfa(&self) -> usize {
        self.dfa_size.unwrap_or(DEFAULT_DFA_SIZE_LIMIT)
    }

    /// Applies the limits to a builder.
    pub(crate) fn configure<'b>(&self, builder: &'b mut RegexBuilder) -> &'b mut RegexBuilder {
        builder
            .size_limit(self.effective_size())
            .dfa_size_limit(self.effective_dfa())
    }

    /// The limit error for a compilation failure that is a size problem.
    pub(crate) fn size_error(&self, error: &regex::Error) -> Option<Error> {
        match error {
            regex::Error::CompiledTooBig(_) => Some(exceeded(
                LimitKind::MaxRegexCompiledSize,
                self.effective_size(),
                self.effective_size().saturating_add(1),
            )),
            _ => None,
        }
    }
}

/// A compiled regular expression with the limits it was compiled under: it
/// may only be reused for an evaluation whose limits are at least as lenient.
pub(crate) struct Cached {
    pub regex: Regex,
    pub size: usize,
    pub dfa: usize,
}

impl Cached {
    pub(crate) fn fits(&self, limits: &RegexLimits) -> bool {
        self.size <= limits.effective_size() && self.dfa <= limits.effective_dfa()
    }
}

fn cache() -> &'static Mutex<HashMap<String, Cached>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Cached>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The cache of the JavaScript dialect, see [`crate::ops::js_matches_with`].
pub(crate) fn js_cache() -> &'static Mutex<HashMap<String, Cached>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Cached>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Inserts into a cache, emptying it first when it holds `max` entries.
pub(crate) fn cache_insert(
    cache: &mut HashMap<String, Cached>,
    key: String,
    value: Cached,
    max: usize,
) {
    if cache.len() >= max.max(1) {
        cache.clear();
    }
    cache.insert(key, value);
}

/// Runs `preg_match($pattern, $subject)`.
///
/// The error is the text PHP would append after `preg_match()` in its warning,
/// for instance `": Delimiter must not be alphanumeric, backslash, or NUL byte"`.
pub fn preg_match(pattern: &str, subject: &str) -> Result<bool, String> {
    match preg_match_with(pattern, subject, &RegexLimits::DEFAULT) {
        Ok(matched) => Ok(matched),
        Err(PregError::Warning(w)) => Err(w),
        // the default limits are the regex crate's own: a pattern over them is just invalid
        Err(PregError::Limit(_)) => {
            Err(": Compilation failed: regular expression is too large at offset 0".into())
        }
    }
}

/// Why [`preg_match_with`] failed.
pub(crate) enum PregError {
    /// PHP's warning text (an invalid pattern).
    Warning(String),
    /// A resource limit.
    Limit(Error),
}

impl From<String> for PregError {
    fn from(w: String) -> Self {
        PregError::Warning(w)
    }
}

/// Like [`preg_match`], under `limits`.
pub(crate) fn preg_match_with(
    pattern: &str,
    subject: &str,
    limits: &RegexLimits,
) -> Result<bool, PregError> {
    limits.check_pattern(pattern).map_err(PregError::Limit)?;
    if let Some(cached) = cache().lock().unwrap().get(pattern) {
        if cached.fits(limits) {
            return Ok(cached.regex.is_match(subject));
        }
    }
    let re = compile(pattern, limits)?;
    let matched = re.is_match(subject);
    let cached = Cached {
        regex: re,
        size: limits.effective_size(),
        dfa: limits.effective_dfa(),
    };
    cache_insert(
        &mut cache().lock().unwrap(),
        pattern.to_owned(),
        cached,
        limits.cache_entries,
    );
    Ok(matched)
}

fn compile(pattern: &str, limits: &RegexLimits) -> Result<Regex, PregError> {
    let p = pattern.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let mut chars = p.char_indices();
    let Some((_, delim)) = chars.next() else {
        return Err(PregError::Warning(": Empty regular expression".into()));
    };
    if delim.is_alphanumeric() || delim == '\\' || delim == '\0' {
        return Err(PregError::Warning(
            ": Delimiter must not be alphanumeric, backslash, or NUL byte".into(),
        ));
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
        return Err(PregError::Warning(if nested {
            format!(": No ending matching delimiter '{}' found", closing)
        } else {
            format!(": No ending delimiter '{}' found", closing)
        }));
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
            other => {
                return Err(PregError::Warning(format!(
                    ": Unknown modifier '{}'",
                    other
                )))
            }
        }
    }
    let source = if anchored {
        format!("\\A(?:{})", body)
    } else {
        body.to_owned()
    };
    let mut builder = RegexBuilder::new(&source);
    limits
        .configure(&mut builder)
        .case_insensitive(builder_flags.0)
        .multi_line(builder_flags.1)
        .dot_matches_new_line(builder_flags.2)
        .ignore_whitespace(builder_flags.3)
        .swap_greed(builder_flags.4);
    builder.build().map_err(|e| {
        if limits.compiled_size.is_some() {
            if let Some(limit_error) = limits.size_error(&e) {
                return PregError::Limit(limit_error);
            }
        }
        PregError::Warning(format!(
            ": Compilation failed: {} at offset 0",
            e.to_string()
                .lines()
                .last()
                .unwrap_or("invalid pattern")
                .trim()
        ))
    })
}
