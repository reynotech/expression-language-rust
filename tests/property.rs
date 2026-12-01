//! Property-based tests (`proptest`): arbitrary input never panics, never runs
//! away, and the engine's invariants (idempotent dumps, determinism, cache
//! namespaces, monotonic limits, serde round trips, PHP/JS agreement on
//! integer arithmetic) hold for generated expressions.
//!
//! A failing case is shrunk and recorded in `tests/property.proptest-regressions`
//! (commit that file: it is replayed first on every run). `PROPTEST_CASES=N`
//! raises the number of cases (256 by default).
#![allow(clippy::type_complexity)]

use expression_language::providers::{ArrayProvider, DateProvider, MathProvider, StringProvider};
use expression_language::*;
use proptest::prelude::*;
use proptest::test_runner::{Config, FileFailurePersistence};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// a counting allocator: per-thread live bytes and their peak
// ---------------------------------------------------------------------------

struct Tracking;

thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
}

static WORST_PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards to the system allocator, only adding bookkeeping in
// thread-local cells (no allocation, no panics).
unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = System.alloc(layout);
        if !ptr.is_null() {
            let _ = LIVE.try_with(|live| {
                let now = live.get().saturating_add(layout.size());
                live.set(now);
                let _ = PEAK.try_with(|peak| {
                    if now > peak.get() {
                        peak.set(now)
                    }
                });
            });
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
        let _ = LIVE.try_with(|live| live.set(live.get().saturating_sub(layout.size())));
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new = System.realloc(ptr, layout, new_size);
        if !new.is_null() {
            let _ = LIVE.try_with(|live| {
                let now = live
                    .get()
                    .saturating_sub(layout.size())
                    .saturating_add(new_size);
                live.set(now);
                let _ = PEAK.try_with(|peak| {
                    if now > peak.get() {
                        peak.set(now)
                    }
                });
            });
        }
        new
    }
}

#[global_allocator]
static ALLOCATOR: Tracking = Tracking;

/// Starts measuring the memory this thread holds on top of what it holds now.
fn reset_peak() {
    LIVE.with(|live| PEAK.with(|peak| peak.set(live.get())));
}

fn peak_since_reset() -> usize {
    PEAK.with(Cell::get)
}

/// What one input may cost under the `untrusted()` profile. The profile bounds
/// values to about 4 Mi units, so anything near this is a runaway.
const MEMORY_CEILING: usize = 256 * 1024 * 1024;
/// A case under the `untrusted()` profile finishes in milliseconds (debug
/// builds included); this only has to catch a hang.
const TIME_CEILING: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// configuration and engines
// ---------------------------------------------------------------------------

fn config() -> Config {
    Config {
        failure_persistence: Some(Box::new(FileFailurePersistence::WithSource(
            "proptest-regressions",
        ))),
        max_shrink_time: 20_000,
        ..Config::default()
    }
}

const DIALECTS: [Dialect; 2] = [Dialect::Php, Dialect::Js];

fn quiet() -> DeprecationHandler {
    Arc::new(|_| {})
}

/// An engine with the math, string and array providers (and the date one when
/// asked: `time()` is not deterministic).
fn engine(dialect: Dialect, limits: ExecutionLimits, dates: bool) -> ExpressionLanguage {
    let mut builder = ExpressionLanguage::builder()
        .dialect(dialect)
        .limits(limits)
        .deprecation_handler(quiet())
        .provider(&MathProvider)
        .provider(&StringProvider)
        .provider(&ArrayProvider);
    if dates {
        builder = builder.provider(&DateProvider);
    }
    builder.build().unwrap()
}

/// Shared engines (and caches) for the properties that need no isolation.
fn shared_engine(dialect: Dialect, kind: Kind) -> &'static ExpressionLanguage {
    static ENGINES: OnceLock<Vec<ExpressionLanguage>> = OnceLock::new();
    let engines = ENGINES.get_or_init(|| {
        let mut all = Vec::new();
        for kind in [Kind::Untrusted, Kind::UntrustedDates, Kind::Default] {
            for dialect in DIALECTS {
                let limits = match kind {
                    Kind::Default => ExecutionLimits::default(),
                    _ => ExecutionLimits::untrusted(),
                };
                all.push(engine(dialect, limits, kind == Kind::UntrustedDates));
            }
        }
        all
    });
    let k = match kind {
        Kind::Untrusted => 0,
        Kind::UntrustedDates => 1,
        Kind::Default => 2,
    };
    &engines[k * 2 + usize::from(dialect == Dialect::Js)]
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Untrusted,
    UntrustedDates,
    Default,
}

fn sample_values() -> Values {
    let mut v = Values::new();
    v.insert("a".into(), Value::Int(7));
    v.insert("b".into(), Value::Int(-3));
    v.insert("c".into(), Value::Float(2.5));
    v.insert("s".into(), Value::from("héllo wörld"));
    v.insert("t".into(), Value::Bool(true));
    v.insert("n".into(), Value::Null);
    v.insert(
        "arr".into(),
        Value::list([
            Value::Int(1),
            Value::Int(2),
            Value::Int(3),
            Value::from("x"),
        ]),
    );
    v.insert(
        "h".into(),
        Value::hash([
            (Key::from_str("k"), Value::Int(1)),
            (
                Key::from_str("z"),
                Value::list([Value::Int(1), Value::Int(2)]),
            ),
        ]),
    );
    v.insert(
        "o".into(),
        DynObject::new("O")
            .property("p", 5)
            .method("m", |args| Ok(Value::Int(args.len() as i64)))
            .into_value(),
    );
    v
}

fn names_of(values: &Values) -> Vec<Name> {
    values.keys().map(|k| Name::new(k.as_str())).collect()
}

/// The outcome of an evaluation as text: the value (debug form) or the error.
fn show(result: &Result<Value>) -> String {
    match result {
        Ok(v) => format!("ok {v:?}"),
        Err(e) => format!("err {}: {e}", e.kind()),
    }
}

/// A value as text. In the JS dialect numbers are doubles, so `1000` and
/// `1000.0` are the same value (dumps print one and the lexer reads the other
/// back as an integer).
fn canon(v: &Value, dialect: Dialect) -> String {
    match v {
        Value::Float(f)
            if dialect == Dialect::Js && f.is_finite() && f.fract() == 0.0 && f.abs() < 9e15 =>
        {
            format!("Int({})", *f as i64)
        }
        Value::Array(a) => {
            let mut items: Vec<String> = a
                .iter()
                .map(|(k, v)| format!("{k:?} => {}", canon(v, dialect)))
                .collect();
            if dialect == Dialect::Js {
                // the JS dump lists keys in JavaScript object order (integer keys first)
                items.sort();
            }
            format!("Array[{}]", items.join(", "))
        }
        other => format!("{other:?}"),
    }
}

/// Like [`show`] but an error is only its class (messages carry the source
/// text and positions, which differ between an expression and its dump) and
/// numbers are compared the way the dialect sees them.
fn show_kind(result: &Result<Value>, dialect: Dialect) -> String {
    match result {
        Ok(v) => format!("ok {}", canon(v, dialect)),
        Err(e) => format!("err {}", e.kind()),
    }
}

fn panic_text(payload: Box<dyn std::any::Any + Send>) -> String {
    match payload.downcast::<String>() {
        Ok(s) => *s,
        Err(p) => match p.downcast::<&'static str>() {
            Ok(s) => (*s).to_owned(),
            Err(_) => "<non-string panic payload>".to_owned(),
        },
    }
}

/// Runs `f`; a panic is re-raised with the input that caused it.
fn guarded<T>(what: &str, dialect: Dialect, input: &str, f: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(payload) => panic!(
            "PANIC in {what} ({dialect:?}) for input {input:?} (bytes {:?}): {}",
            input.as_bytes(),
            panic_text(payload)
        ),
    }
}

// ---------------------------------------------------------------------------
// generators: expression trees
// ---------------------------------------------------------------------------

/// A syntax tree of the test language, rendered to source with `render`.
#[derive(Clone, Debug)]
enum Ex {
    Int(i64),
    Digits(String),
    Float(String),
    Str(String),
    Regex(&'static str),
    Bool(bool),
    Null,
    Var(&'static str),
    Unary(&'static str, Box<Ex>),
    Bin(&'static str, Box<Ex>, Box<Ex>),
    Cond(Box<Ex>, Option<Box<Ex>>, Box<Ex>),
    Coalesce(Box<Ex>, Box<Ex>),
    Prop(Box<Ex>, &'static str, bool),
    Method(Box<Ex>, &'static str, Vec<Ex>, bool),
    Index(Box<Ex>, Box<Ex>, bool),
    Call(&'static str, Vec<Ex>),
    List(Vec<Ex>),
    Hash(Vec<(HKey, Ex)>),
    /// `(x op x op x ...)`: grows the work and the values without growing the
    /// tree depth.
    Chain(Box<Ex>, &'static str, usize),
}

#[derive(Clone, Debug)]
enum HKey {
    Str(String),
    Int(i64),
    Ident(&'static str),
    Expr(Box<Ex>),
}

const VARS: &[&str] = &["a", "b", "c", "s", "t", "n", "arr", "h", "o"];
const IDENTS: &[&str] = &["p", "m", "k", "z", "name", "x_1", "é"];
const UNARY: &[&str] = &["not", "!", "-", "+", "~"];
const BINARY: &[&str] = &[
    "or",
    "||",
    "xor",
    "and",
    "&&",
    "|",
    "^",
    "&",
    "==",
    "===",
    "!=",
    "!==",
    "<",
    ">",
    ">=",
    "<=",
    "not in",
    "in",
    "contains",
    "starts with",
    "ends with",
    "matches",
    "..",
    "<<",
    ">>",
    "+",
    "-",
    "~",
    "*",
    "/",
    "%",
    "**",
];
#[rustfmt::skip]
const FUNCTIONS: &[&str] = &[
    "min", "max", "count", "abs", "sqrt", "pow", "round", "strlen", "strtoupper", "strtolower",
    "ucfirst", "strrev", "implode", "explode", "substr", "str_replace", "array_values",
    "array_keys", "array_reverse", "array_unique", "array_sum", "array_slice", "in_array",
];
const REGEXES: &[&str] = &[
    "'/a+/'",
    "'/^h.*o$/u'",
    "'~[a-z]+~i'",
    "'/(/'",
    "'/(a|b)*c/'",
    "'/\\d+/'",
    "'nodelimiters'",
    "'/a{1000}/'",
];
const CHAIN_OPS: &[&str] = &["~", "+", "*", "..", "-", "and", "??"];

fn string_content() -> impl Strategy<Value = String> {
    let ch = prop_oneof![
        6 => proptest::char::range('a', 'z'),
        2 => proptest::char::range(' ', '~'),
        1 => Just('\''),
        1 => Just('"'),
        2 => Just('\\'),
        1 => Just('\n'),
        1 => Just('\t'),
        1 => Just('\r'),
        1 => Just('\0'),
        1 => Just('é'),
        1 => Just('€'),
        1 => Just('😀'),
        1 => Just('\u{7f}'),
    ];
    prop::collection::vec(ch, 0..10).prop_map(|cs| cs.into_iter().collect())
}

fn int_literal() -> impl Strategy<Value = i64> {
    prop_oneof![
        8 => 0..20i64,
        3 => 0..300i64,
        1 => 0..30_000i64,
        1 => Just(i64::MAX),
    ]
}

fn leaf() -> impl Strategy<Value = Ex> {
    prop_oneof![
        4 => int_literal().prop_map(Ex::Int),
        1 => prop_oneof![
            Just("9223372036854775808".to_owned()),
            Just("123456789012345678901234567890".to_owned()),
            Just("1_000".to_owned()),
        ]
        .prop_map(Ex::Digits),
        1 => prop_oneof![
            Just("1.5".to_owned()),
            Just("0.25".to_owned()),
            Just("1e3".to_owned()),
            Just("2.5e-3".to_owned()),
            Just("1e999".to_owned()),
            Just("0.1".to_owned()),
            Just(".5".to_owned()),
        ]
        .prop_map(Ex::Float),
        3 => string_content().prop_map(Ex::Str),
        1 => prop::sample::select(REGEXES).prop_map(Ex::Regex),
        1 => any::<bool>().prop_map(Ex::Bool),
        1 => Just(Ex::Null),
        4 => prop::sample::select(VARS).prop_map(Ex::Var),
    ]
}

fn ex() -> impl Strategy<Value = Ex> {
    leaf().prop_recursive(5, 40, 4, |inner| {
        let arg_list = prop::collection::vec(inner.clone(), 0..4);
        prop_oneof![
            3 => (prop::sample::select(UNARY), inner.clone())
                .prop_map(|(op, e)| Ex::Unary(op, Box::new(e))),
            8 => (prop::sample::select(BINARY), inner.clone(), inner.clone())
                .prop_map(|(op, l, r)| Ex::Bin(op, Box::new(l), Box::new(r))),
            2 => (inner.clone(), prop::option::of(inner.clone()), inner.clone())
                .prop_map(|(c, x, y)| Ex::Cond(Box::new(c), x.map(Box::new), Box::new(y))),
            2 => (inner.clone(), inner.clone())
                .prop_map(|(l, r)| Ex::Coalesce(Box::new(l), Box::new(r))),
            2 => (inner.clone(), prop::sample::select(IDENTS), any::<bool>())
                .prop_map(|(o, name, ns)| Ex::Prop(Box::new(o), name, ns)),
            2 => (inner.clone(), prop::sample::select(IDENTS), arg_list.clone(), any::<bool>())
                .prop_map(|(o, name, args, ns)| Ex::Method(Box::new(o), name, args, ns)),
            2 => (inner.clone(), inner.clone(), any::<bool>())
                .prop_map(|(o, k, ns)| Ex::Index(Box::new(o), Box::new(k), ns)),
            4 => (prop::sample::select(FUNCTIONS), arg_list.clone())
                .prop_map(|(name, args)| Ex::Call(name, args)),
            2 => prop::collection::vec(inner.clone(), 0..4).prop_map(Ex::List),
            2 => prop::collection::vec((hash_key(inner.clone()), inner.clone()), 0..4)
                .prop_map(Ex::Hash),
            1 => (leaf(), prop::sample::select(CHAIN_OPS), 2..40usize)
                .prop_map(|(e, op, n)| Ex::Chain(Box::new(e), op, n)),
        ]
    })
}

fn hash_key(inner: impl Strategy<Value = Ex> + Clone) -> impl Strategy<Value = HKey> {
    prop_oneof![
        3 => string_content().prop_map(HKey::Str),
        3 => (0..8i64).prop_map(HKey::Int),
        2 => prop::sample::select(IDENTS).prop_map(HKey::Ident),
        1 => inner.prop_map(|e| HKey::Expr(Box::new(e))),
    ]
}

/// A string literal that reads back as `s` (for the PHP dialect: with escapes
/// for the characters the lexer rewrites; the JS lexer has none, see
/// [`js_safe`]).
fn quote(s: &str, dialect: Dialect) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' if dialect == Dialect::Php => out.push_str("\\n"),
            '\t' if dialect == Dialect::Php => out.push_str("\\t"),
            '\r' if dialect == Dialect::Php => out.push_str("\\r"),
            '\u{b}' if dialect == Dialect::Php => out.push_str("\\v"),
            '\u{c}' if dialect == Dialect::Php => out.push_str("\\f"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// What a string literal holds once the lexer has turned the whitespace
/// controls that have no escape in the JS dialect into spaces.
fn js_safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(c, '\n' | '\t' | '\r' | '\u{b}' | '\u{c}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn render_list(items: &[Ex], d: Dialect, out: &mut String) {
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        render(item, d, out);
    }
}

fn render(e: &Ex, d: Dialect, out: &mut String) {
    match e {
        Ex::Int(n) => out.push_str(&n.to_string()),
        Ex::Digits(s) | Ex::Float(s) => out.push_str(s),
        Ex::Str(s) => out.push_str(&quote(s, d)),
        Ex::Regex(r) => out.push_str(r),
        Ex::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Ex::Null => out.push_str("null"),
        Ex::Var(v) => out.push_str(v),
        Ex::Unary(op, x) => {
            out.push('(');
            out.push_str(op);
            out.push(' ');
            render(x, d, out);
            out.push(')');
        }
        Ex::Bin(op, l, r) => {
            out.push('(');
            render(l, d, out);
            out.push(' ');
            out.push_str(op);
            out.push(' ');
            render(r, d, out);
            out.push(')');
        }
        Ex::Cond(c, x, y) => {
            out.push('(');
            render(c, d, out);
            match x {
                Some(x) => {
                    out.push_str(" ? ");
                    render(x, d, out);
                    out.push_str(" : ");
                }
                None => out.push_str(" ?: "),
            }
            render(y, d, out);
            out.push(')');
        }
        Ex::Coalesce(l, r) => {
            out.push('(');
            render(l, d, out);
            out.push_str(" ?? ");
            render(r, d, out);
            out.push(')');
        }
        Ex::Prop(o, name, ns) => {
            out.push('(');
            render(o, d, out);
            out.push(')');
            out.push_str(if *ns { "?." } else { "." });
            out.push_str(name);
        }
        Ex::Method(o, name, args, ns) => {
            out.push('(');
            render(o, d, out);
            out.push(')');
            out.push_str(if *ns { "?." } else { "." });
            out.push_str(name);
            out.push('(');
            render_list(args, d, out);
            out.push(')');
        }
        Ex::Index(o, k, ns) => {
            out.push('(');
            render(o, d, out);
            out.push(')');
            out.push_str(if *ns { "?.[" } else { "[" });
            render(k, d, out);
            out.push(']');
        }
        Ex::Call(name, args) => {
            out.push_str(name);
            out.push('(');
            render_list(args, d, out);
            out.push(')');
        }
        Ex::List(items) => {
            out.push('[');
            render_list(items, d, out);
            out.push(']');
        }
        Ex::Hash(entries) => {
            out.push('{');
            for (i, (k, v)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                match k {
                    HKey::Str(s) => out.push_str(&quote(s, d)),
                    HKey::Int(n) => out.push_str(&n.to_string()),
                    HKey::Ident(n) => out.push_str(n),
                    HKey::Expr(e) => {
                        out.push('(');
                        render(e, d, out);
                        out.push(')');
                    }
                }
                out.push_str(": ");
                render(v, d, out);
            }
            out.push('}');
        }
        Ex::Chain(e, op, n) => {
            out.push('(');
            for i in 0..*n {
                if i > 0 {
                    out.push(' ');
                    out.push_str(op);
                    out.push(' ');
                }
                render(e, d, out);
            }
            out.push(')');
        }
    }
}

/// Whether `f` holds for the node or any node under it.
fn any_ex(e: &Ex, f: &dyn Fn(&Ex) -> bool) -> bool {
    if f(e) {
        return true;
    }
    let any_of = |items: &[Ex]| items.iter().any(|x| any_ex(x, f));
    match e {
        Ex::Unary(_, x) | Ex::Chain(x, _, _) | Ex::Prop(x, _, _) => any_ex(x, f),
        Ex::Bin(_, l, r) | Ex::Coalesce(l, r) | Ex::Index(l, r, _) => any_ex(l, f) || any_ex(r, f),
        Ex::Cond(c, x, y) => {
            any_ex(c, f) || x.as_deref().is_some_and(|x| any_ex(x, f)) || any_ex(y, f)
        }
        Ex::Method(o, _, args, _) => any_ex(o, f) || any_of(args),
        Ex::Call(_, args) | Ex::List(args) => any_of(args),
        Ex::Hash(entries) => entries.iter().any(|(k, v)| {
            any_ex(v, f)
                || match k {
                    HKey::Str(s) => f(&Ex::Str(s.clone())),
                    HKey::Expr(x) => any_ex(x, f),
                    _ => false,
                }
        }),
        _ => false,
    }
}

/// Shapes whose `dump()` does not read back in either dialect (DUMP-1: the
/// literal `1e999` is infinite and dumped as `INF`/`Infinity`, an unknown name).
fn dump_gap(e: &Ex) -> bool {
    any_ex(e, &|n| matches!(n, Ex::Float(f) if f == "1e999"))
}

/// Shapes whose JS `dump()` does not read back, see `tests/regressions.rs`:
///
/// * JS-DUMP-1: a member access on a scalar literal loses its parentheses;
/// * JS-DUMP-2: a NUL in a string is dumped as `\000`, which the JS lexer keeps
///   verbatim;
/// * JS-DUMP-3: `a ?? b` is dumped without outer parentheses, so any operator
///   around it binds differently when the dump is parsed again;
/// * JS-DUMP-4: a computed hash key `{(k): v}` is dumped as `{"undefined": v}`;
/// * JS-DUMP-5: hash literals follow JS object key order and drop repeated keys.
fn js_dump_gap(e: &Ex) -> bool {
    let is_coalesce = |n: &Ex| matches!(n, Ex::Coalesce(..)) || matches!(n, Ex::Chain(_, "??", _));
    let nested_coalesce = match e {
        Ex::Coalesce(l, r) => any_ex(l, &is_coalesce) || any_ex(r, &is_coalesce),
        // a chain of `??` is the root's own business, but its operand may not nest one
        Ex::Chain(x, "??", _) => any_ex(x, &is_coalesce),
        other => any_ex(other, &is_coalesce),
    };
    nested_coalesce
        || any_ex(e, &|n| match n {
            Ex::Prop(o, ..) | Ex::Method(o, ..) | Ex::Index(o, ..) => matches!(
                **o,
                Ex::Int(_)
                    | Ex::Digits(_)
                    | Ex::Float(_)
                    | Ex::Str(_)
                    | Ex::Regex(_)
                    | Ex::Bool(_)
                    | Ex::Null
            ),
            Ex::Str(s) => s.contains('\0'),
            // JS-DUMP-5: the dump lists the keys the way a JS object would (integer
            // keys first, a repeated key kept once), changing the order of the
            // elements and dropping the evaluation of the overridden values
            Ex::Hash(entries) => {
                entries.len() > 1 || entries.iter().any(|(k, _)| matches!(k, HKey::Expr(_)))
            }
            _ => false,
        })
}

fn source(e: &Ex, d: Dialect) -> String {
    let mut out = String::new();
    render(e, d, &mut out);
    out
}

// ---------------------------------------------------------------------------
// generators: arbitrary text
// ---------------------------------------------------------------------------

#[rustfmt::skip]
const PIECES: &[&str] = &[
    // operators and punctuation
    "+", "-", "*", "/", "%", "**", "~", "..", "&", "|", "^", "<<", ">>", "==", "===", "!=", "!==",
    "<", ">", "<=", ">=", "&&", "||", "!", "and", "or", "xor", "not", "in", "not in", "contains",
    "matches", "starts with", "ends with", "(", ")", "[", "]", "{", "}", ",", ":", "?", "??", "?.",
    ".", "?:",
    // names
    "a", "b", "s", "arr", "h", "o", "n", "t", "min", "max", "count", "isset", "constant", "enum",
    "strlen", "implode", "true", "false", "null", "TRUE", "NULL", "_", "é", "p", "m",
    // numbers
    "0", "1", "2", "42", "1.5", ".5", "1.", "1e3", "1E-3", "1_000", "1__0", "9223372036854775807",
    "9223372036854775808", "1e999", "0x10", "00", "-0",
    // strings and comments
    "'x'", "\"y\"", "'\\''", "\"\\\\\"", "'a\\d'", "'/a+/'", "'/(a|b)*/'", "'unterminated",
    "\"unterminated", "/* c */", "/*", "*/", "/**/", "'\\x41\\101'",
    // noise
    " ", "  ", "\n", "\t", "\0", "\\", "#", "@", "$", ";", "`", "😀", "€", "\u{7f}", "\u{ff}",
];

fn token_soup() -> impl Strategy<Value = String> {
    (
        prop::collection::vec(prop::sample::select(PIECES), 0..60),
        any::<bool>(),
    )
        .prop_map(|(pieces, spaced)| pieces.join(if spaced { " " } else { "" }))
}

fn deep() -> impl Strategy<Value = String> {
    let opener = prop::sample::select(
        &[
            "(", "[", "{", "- ", "not ", "a ? ", "a ?? ", "min(", "1 + ", "a[",
        ][..],
    );
    (opener, 1..3000usize, any::<bool>()).prop_map(|(open, n, close)| {
        let mut s = open.repeat(n);
        s.push('1');
        if close {
            let closer = match open {
                "(" | "min(" => ")",
                "[" => "]",
                "{" => "}",
                "a[" => "]",
                _ => "",
            };
            s.push_str(&closer.repeat(n));
        }
        s
    })
}

/// Anything: token soup, arbitrary Unicode, arbitrary bytes (lossily decoded),
/// deeply nested input, and rendered valid expressions with a random edit.
fn any_input() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => token_soup(),
        3 => any::<String>(),
        2 => prop::collection::vec(any::<u8>(), 0..300)
            .prop_map(|b| String::from_utf8_lossy(&b).into_owned()),
        1 => deep(),
        3 => (ex(), any::<prop::sample::Index>(), prop::sample::select(PIECES)).prop_map(
            |(e, at, piece)| {
                let mut s = source(&e, Dialect::Php);
                let mut i = at.index(s.len() + 1);
                while !s.is_char_boundary(i) {
                    i -= 1;
                }
                s.insert_str(i, piece);
                s
            }
        ),
    ]
}

// ---------------------------------------------------------------------------
// 1. arbitrary input never panics, never runs away
// ---------------------------------------------------------------------------

/// Lexes, parses, lints, evaluates and compiles `input` under the `untrusted()`
/// profile, with every provider, and checks the bounds.
fn exercise(dialect: Dialect, input: &str) {
    let values = sample_values();
    let names = names_of(&values);
    let started = Instant::now();
    reset_peak();

    guarded("lexer", dialect, input, || {
        let lexer = Lexer::with_dialect(dialect).limited_by(&ExecutionLimits::untrusted());
        if let Ok(stream) = lexer.tokenize(input) {
            let tokens = stream.tokens();
            assert!(tokens.len() <= 2049, "more tokens than the limit allows");
            assert_eq!(tokens.last().map(|t| t.kind), Some(TokenType::Eof));
            let limit = match dialect {
                Dialect::Php => input.len(),
                Dialect::Js => input.encode_utf16().count(),
            } + 1;
            let mut previous = 0;
            for token in tokens {
                assert!(token.cursor >= previous, "cursors go backwards");
                assert!(token.cursor <= limit, "cursor past the end");
                previous = token.cursor;
            }
        }
    });

    for kind in [Kind::Untrusted, Kind::UntrustedDates] {
        let el = shared_engine(dialect, kind);
        guarded("parse", dialect, input, || {
            let _ = el.parse(input, &names, 0);
            let _ = el.parse(
                input,
                &[],
                IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS,
            );
            let _ = el.lint(input, &names, 0);
            let _ = el.lint(
                input,
                &[],
                IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS,
            );
        });
        guarded("evaluate", dialect, input, || {
            let (result, report) = el.evaluate_with_report(input, &values);
            let max_ops = el.limits().max_operations.unwrap();
            assert!(
                report.operations <= max_ops + 1,
                "{} operations charged, the limit is {max_ops}",
                report.operations
            );
            // the budget says what an error means
            if let Err(Error::Limit(l)) = &result {
                assert!(l.max > 0 || l.limit != LimitKind::MaxOperations);
            }
        });
        guarded("compile", dialect, input, || {
            let _ = el.compile(input, &names);
        });
    }

    assert!(
        started.elapsed() < TIME_CEILING,
        "{dialect:?}: {:?} for input {input:?}",
        started.elapsed()
    );
    let peak = peak_since_reset();
    WORST_PEAK.fetch_max(peak, Ordering::Relaxed);
    assert!(
        peak < MEMORY_CEILING,
        "{dialect:?}: {peak} bytes held at once for input {input:?}"
    );
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn arbitrary_input_never_panics_php(input in any_input()) {
        exercise(Dialect::Php, &input);
    }

    #[test]
    fn arbitrary_input_never_panics_js(input in any_input()) {
        exercise(Dialect::Js, &input);
    }

    /// Generated valid expressions through the whole pipeline under the strict
    /// profile: the same bounds, with much more code reached than soup does.
    #[test]
    fn generated_expressions_stay_bounded(e in ex()) {
        for d in DIALECTS {
            exercise(d, &source(&e, d));
        }
    }
}

/// The generator must reach the evaluator, not just trip over type errors: a fixed sample of its output
/// mostly evaluates, and exercises the limits too.
#[test]
fn the_generator_exercises_the_engine() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;

    let mut runner = TestRunner::deterministic();
    let strategy = ex();
    let values = sample_values();
    let (mut total, mut ok, mut limited, mut kinds) = (0usize, 0usize, 0usize, BTreeSet::new());
    for _ in 0..400 {
        let e = strategy.new_tree(&mut runner).unwrap().current();
        for d in DIALECTS {
            let result =
                shared_engine(d, Kind::Untrusted).evaluate(source(&e, d).as_str(), &values);
            total += 1;
            match &result {
                Ok(v) => {
                    ok += 1;
                    kinds.insert(match v {
                        Value::Null => "null",
                        Value::Bool(_) => "bool",
                        Value::Int(_) => "int",
                        Value::Float(_) => "float",
                        Value::String(_) => "string",
                        Value::Array(_) => "array",
                        Value::Object(_) => "object",
                    });
                }
                Err(Error::Limit(_)) => limited += 1,
                // an invalid regular expression is reported when it is first used
                Err(Error::Syntax(m)) if m.starts_with("Regexp") => {}
                Err(Error::Syntax(m)) => panic!("a generated expression does not parse: {m}"),
                Err(_) => {}
            }
        }
    }
    println!("generated {total}: {ok} evaluate, {limited} hit a limit, result types {kinds:?}");
    assert!(
        ok * 5 >= total,
        "only {ok} of {total} generated expressions evaluate"
    );
    assert!(limited > 0, "no generated expression reaches a limit");
    assert!(kinds.len() >= 6, "result types seen: {kinds:?}");
}

#[test]
fn memory_probe_reports_something() {
    // the counting allocator works (so the ceiling above means something)
    reset_peak();
    let big = vec![0u8; 5_000_000];
    assert!(peak_since_reset() >= 5_000_000);
    drop(big);
}

// ---------------------------------------------------------------------------
// 2. generated expressions: parse, determinism, dump, compile
// ---------------------------------------------------------------------------

fn parse_ok(el: &ExpressionLanguage, src: &str, names: &[Name]) -> ParsedExpression {
    match el.parse(src, names, 0) {
        Ok(p) => p,
        Err(e) => panic!("a generated expression does not parse: {src:?}: {e}"),
    }
}

proptest! {
    #![proptest_config(config())]

    /// The generator only produces valid expressions, in both dialects.
    #[test]
    fn generated_expressions_parse(e in ex()) {
        let values = sample_values();
        let names = names_of(&values);
        for d in DIALECTS {
            let src = source(&e, d);
            let el = shared_engine(d, Kind::Default);
            parse_ok(el, &src, &names);
            prop_assert!(el.lint(src.as_str(), &names, 0).is_ok());
        }
    }

    /// Evaluating twice gives the same result; so does a fresh engine, and
    /// going through `parse` + `evaluate_nodes`.
    #[test]
    fn evaluation_is_deterministic(e in ex()) {
        let values = sample_values();
        let names = names_of(&values);
        for d in DIALECTS {
            let src = source(&e, d);
            let el = shared_engine(d, Kind::Untrusted);
            let first = show(&el.evaluate(src.as_str(), &values));
            let second = show(&el.evaluate(src.as_str(), &values));
            prop_assert_eq!(&first, &second, "{:?} evaluated twice: {}", d, src);

            let fresh = engine(d, ExecutionLimits::untrusted(), false);
            let third = show(&fresh.evaluate(src.as_str(), &values));
            prop_assert_eq!(&first, &third, "{:?} fresh engine: {}", d, src);

            let nodes = el.parse(src.as_str(), &names, 0);
            match nodes {
                Ok(parsed) => {
                    let via_nodes = show(&el.evaluate_nodes(parsed.nodes(), &values));
                    // a parse error is the only way `evaluate` can fail before the
                    // nodes exist, and this one parsed
                    prop_assert_eq!(&first, &via_nodes, "{:?} evaluate_nodes: {}", d, src);
                    // an already parsed expression is accepted as is
                    let via_parsed = show(&el.evaluate(&parsed, &values));
                    prop_assert_eq!(&first, &via_parsed, "{:?} parsed expression: {}", d, src);
                }
                Err(err) => {
                    prop_assert_eq!(first, format!("err {}: {}", err.kind(), err));
                }
            }
        }
    }

    /// `compile()` is deterministic (same engine, fresh engine, no cache).
    #[test]
    fn compile_is_deterministic(e in ex()) {
        let values = sample_values();
        let names = names_of(&values);
        for d in DIALECTS {
            let src = source(&e, d);
            let el = shared_engine(d, Kind::Untrusted);
            let first = el.compile(src.as_str(), &names);
            let second = el.compile(src.as_str(), &names);
            prop_assert_eq!(&first, &second, "{:?}: {}", d, src);
            let fresh = engine(d, ExecutionLimits::untrusted(), false);
            let third = fresh.compile(src.as_str(), &names);
            prop_assert_eq!(&first, &third, "{:?}: {}", d, src);
        }
    }

    /// `dump()` re-parses to a tree with the same dump, which evaluates to the
    /// same value.
    #[test]
    fn dump_is_idempotent_and_equivalent(e in ex()) {
        let values = sample_values();
        let names = names_of(&values);
        for d in DIALECTS {
            if dump_gap(&e) || (d == Dialect::Js && js_dump_gap(&e)) {
                continue;
            }
            let src = source(&e, d);
            let el = shared_engine(d, Kind::Default);
            let parsed = parse_ok(el, &src, &names);
            let dump1 = parsed.nodes().dump_with(d);
            let reparsed = match el.parse(dump1.as_str(), &names, 0) {
                Ok(p) => p,
                Err(err) => {
                    return Err(TestCaseError::fail(format!(
                        "{d:?}: the dump of {src:?} does not parse: {dump1:?}: {err}"
                    )));
                }
            };
            let dump2 = reparsed.nodes().dump_with(d);
            prop_assert_eq!(&dump1, &dump2, "{:?}: {}", d, src);

            let before = show_kind(&el.evaluate_nodes(parsed.nodes(), &values), d);
            let after = show_kind(&el.evaluate_nodes(reparsed.nodes(), &values), d);
            prop_assert_eq!(before, after, "{:?}: {} -> {}", d, src, dump1);
        }
    }
}

// ---------------------------------------------------------------------------
// 3. string literals
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(config())]

    /// A quoted string evaluates to its content, in both dialects.
    #[test]
    fn string_literals_read_back(s in string_content()) {
        for d in DIALECTS {
            let el = shared_engine(d, Kind::Untrusted);
            let expected = match d {
                Dialect::Php => s.clone(),
                Dialect::Js => js_safe(&s),
            };
            let got = el.evaluate(quote(&s, d).as_str(), &Values::new());
            prop_assert_eq!(got, Ok(Value::String(expected)), "{:?}: {:?}", d, s);
        }
    }
}

// ---------------------------------------------------------------------------
// 4. cache namespaces
// ---------------------------------------------------------------------------

const POOL: &[&str] = &["f1", "f2", "f3", "f4", "f5", "f6"];

/// A function registry: the registered names (in order, with whether each is
/// deprecated) and the dialect.
#[derive(Clone, Debug, PartialEq)]
struct Config1 {
    dialect: Dialect,
    functions: Vec<(usize, bool)>,
    max_ast_nodes: Option<usize>,
    max_operations: usize,
}

fn config1() -> impl Strategy<Value = Config1> {
    (
        prop::sample::select(&DIALECTS[..]),
        prop::collection::vec((0..POOL.len(), any::<bool>()), 0..4),
        prop::option::of(1..5usize),
        1..4usize,
    )
        .prop_map(
            |(dialect, functions, max_ast_nodes, max_operations)| Config1 {
                dialect,
                functions,
                max_ast_nodes: max_ast_nodes.map(|n| n * 100),
                max_operations,
            },
        )
}

fn build1(c: &Config1, cache: Option<Arc<dyn ExpressionCache>>) -> ExpressionLanguage {
    let mut b = ExpressionLanguage::builder()
        .dialect(c.dialect)
        .deprecation_handler(quiet())
        .limits(
            ExecutionLimits::default()
                .with_max_ast_nodes(c.max_ast_nodes)
                .with_max_operations(c.max_operations),
        );
    if let Some(cache) = cache {
        b = b.cache(cache);
    }
    for (i, deprecated) in &c.functions {
        let f = ExpressionFunction::simple(POOL[*i], |_| Ok(Value::Null));
        b = b.function(if *deprecated { f.deprecate("old") } else { f });
    }
    b.build().unwrap()
}

/// What the namespace must tell apart, normalised the way the registry
/// normalises it: later registrations of a name replace earlier ones in place.
fn registry_identity(c: &Config1) -> Vec<(usize, bool)> {
    let mut seen: Vec<(usize, bool)> = Vec::new();
    for (i, d) in &c.functions {
        match seen.iter_mut().find(|(j, _)| j == i) {
            Some(slot) => slot.1 = *d,
            None => seen.push((*i, *d)),
        }
    }
    seen
}

proptest! {
    #![proptest_config(config())]

    /// Different dialect, function set, deprecations or parse limits give
    /// different namespaces; the same configuration gives the same one; the
    /// evaluation-only limits do not matter.
    #[test]
    fn cache_namespace_invariants(x in config1(), y in config1()) {
        let nx = build1(&x, None).cache_namespace().to_owned();
        let nx2 = build1(&x, None).cache_namespace().to_owned();
        prop_assert_eq!(&nx, &nx2, "the namespace of one configuration is stable");

        let ny = build1(&y, None).cache_namespace().to_owned();
        let same_rules = x.dialect == y.dialect
            && registry_identity(&x) == registry_identity(&y)
            && x.max_ast_nodes == y.max_ast_nodes;
        if same_rules {
            prop_assert_eq!(&nx, &ny, "same parsing rules, same namespace: {:?} / {:?}", x, y);
        }
        if x.dialect != y.dialect {
            prop_assert_ne!(&nx, &ny, "dialect: {:?} / {:?}", x, y);
        }
        if x.max_ast_nodes != y.max_ast_nodes {
            prop_assert_ne!(&nx, &ny, "parse limits: {:?} / {:?}", x, y);
        }
        let names = |c: &Config1| -> BTreeSet<usize> { c.functions.iter().map(|(i, _)| *i).collect() };
        if names(&x) != names(&y) {
            prop_assert_ne!(&nx, &ny, "function sets: {:?} / {:?}", x, y);
        }
        if x.dialect == y.dialect && names(&x) == names(&y) && registry_identity(&x) != registry_identity(&y) {
            // the same names, a different deprecation or order: either is allowed to
            // collide only when the registries are really the same, which the
            // identity above already ruled out
            let mut dx = registry_identity(&x);
            let mut dy = registry_identity(&y);
            dx.sort();
            dy.sort();
            if dx != dy {
                prop_assert_ne!(&nx, &ny, "deprecations: {:?} / {:?}", x, y);
            }
        }
    }

    /// Instances with different rules sharing one cache behave exactly as if
    /// each had its own, whatever the order of the calls.
    #[test]
    fn a_shared_cache_changes_nothing(
        calls in prop::collection::vec((any::<bool>(), 0..4usize), 1..12),
        exprs in prop::collection::vec(ex(), 4),
        raw in prop::collection::vec(token_soup(), 0..2),
    ) {
        let values = sample_values();
        let cache: Arc<dyn ExpressionCache> = Arc::new(Mutex::new(ArrayCache::new()));
        let mk = |dialect: Dialect, cache: Option<Arc<dyn ExpressionCache>>| {
            let mut b = ExpressionLanguage::builder()
                .dialect(dialect)
                .limits(ExecutionLimits::untrusted())
                .deprecation_handler(quiet())
                .provider(&MathProvider)
                .provider(&StringProvider)
                .provider(&ArrayProvider);
            if let Some(c) = cache {
                b = b.cache(c);
            }
            b.build().unwrap()
        };
        let shared = [mk(Dialect::Php, Some(cache.clone())), mk(Dialect::Js, Some(cache.clone()))];
        let alone = [mk(Dialect::Php, None), mk(Dialect::Js, None)];
        // a third instance: other functions, same dialect, same cache
        let other = ExpressionLanguage::builder()
            .limits(ExecutionLimits::untrusted())
            .deprecation_handler(quiet())
            .function(ExpressionFunction::simple("strlen", |_| Ok(Value::Int(-1))))
            .provider(&MathProvider)
            .cache(cache.clone())
            .build()
            .unwrap();
        let other_alone = ExpressionLanguage::builder()
            .limits(ExecutionLimits::untrusted())
            .deprecation_handler(quiet())
            .function(ExpressionFunction::simple("strlen", |_| Ok(Value::Int(-1))))
            .provider(&MathProvider)
            .build()
            .unwrap();

        for (js, which) in calls {
            let d = if js { Dialect::Js } else { Dialect::Php };
            let src = match raw.get(which) {
                Some(r) => r.clone(),
                None => source(&exprs[which % exprs.len()], d),
            };
            let i = usize::from(js);
            prop_assert_eq!(
                show(&shared[i].evaluate(src.as_str(), &values)),
                show(&alone[i].evaluate(src.as_str(), &values)),
                "{:?}: {}", d, src
            );
            if !js {
                prop_assert_eq!(
                    show(&other.evaluate(src.as_str(), &values)),
                    show(&other_alone.evaluate(src.as_str(), &values)),
                    "other registry: {}", src
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 5. limits
// ---------------------------------------------------------------------------

type Setter = fn(ExecutionLimits, usize) -> ExecutionLimits;

/// Every limit that can matter to an expression, with the range of values
/// worth trying.
const LIMITS: &[(&str, Setter, usize)] = &[
    (
        "max_expression_length",
        |l, v| l.with_max_expression_length(v),
        400,
    ),
    ("max_tokens", |l, v| l.with_max_tokens(v), 80),
    ("max_ast_depth", |l, v| l.with_max_ast_depth(v), 14),
    ("max_ast_nodes", |l, v| l.with_max_ast_nodes(v), 120),
    ("max_eval_depth", |l, v| l.with_max_eval_depth(v), 14),
    ("max_operations", |l, v| l.with_max_operations(v), 300),
    ("max_function_calls", |l, v| l.with_max_function_calls(v), 6),
    (
        "max_property_accesses",
        |l, v| l.with_max_property_accesses(v),
        6,
    ),
    ("max_method_calls", |l, v| l.with_max_method_calls(v), 4),
    ("max_array_size", |l, v| l.with_max_array_size(v), 60),
    ("max_string_length", |l, v| l.with_max_string_length(v), 120),
    (
        "max_range_length",
        |l, v| l.with_max_range_length(v),
        40_000,
    ),
    ("max_total_size", |l, v| l.with_max_total_size(v), 30_000),
    (
        "max_regex_pattern_length",
        |l, v| l.with_max_regex_pattern_length(v),
        40,
    ),
    (
        "max_regex_compiled_size",
        |l, v| l.with_max_regex_compiled_size(v),
        5_000,
    ),
    (
        "max_regex_dfa_size",
        |l, v| l.with_max_regex_dfa_size(v),
        5_000,
    ),
];

proptest! {
    #![proptest_config(config())]

    /// Raising one limit never turns a success into a failure (and keeps the
    /// value); an error under the higher limit is also an error under the lower.
    #[test]
    fn raising_a_limit_is_monotonic(
        e in ex(),
        which in 0..LIMITS.len(),
        a in 0..1000usize,
        b in 0..1000usize,
    ) {
        let (name, set, scale) = LIMITS[which];
        let (lo, hi) = {
            let (a, b) = (a * scale / 1000, b * scale / 1000);
            (a.min(b), a.max(b))
        };
        let values = sample_values();
        for d in DIALECTS {
            let src = source(&e, d);
            let strict = engine(d, set(ExecutionLimits::untrusted(), lo), false);
            let loose = engine(d, set(ExecutionLimits::untrusted(), hi), false);
            let under_lo = strict.evaluate(src.as_str(), &values);
            let under_hi = loose.evaluate(src.as_str(), &values);
            if let Ok(v) = &under_lo {
                prop_assert!(
                    under_hi.is_ok(),
                    "{name}: ok at {lo} but {:?} at {hi}: {d:?} {src}", under_hi
                );
                prop_assert_eq!(
                    format!("{v:?}"),
                    format!("{:?}", under_hi.as_ref().unwrap()),
                    "{}: the value changed from {} to {}: {:?} {}", name, lo, hi, d, src
                );
            }
            if under_hi.is_err() {
                prop_assert!(
                    under_lo.is_err(),
                    "{name}: {:?} at {hi} but ok at {lo}: {d:?} {src}", under_hi
                );
            }
            // an error that names this limit must name a value the limit allowed to
            // be exceeded, and cannot be more generous than the setting
            if let Err(Error::Limit(l)) = &under_lo {
                if l.limit.as_str() == name {
                    prop_assert_eq!(l.max, lo);
                }
            }
        }
    }

    /// `a..b`: the result has exactly `|b - a| + 1` elements when that fits in
    /// the limit and is refused (as a limit error) when it does not, for any
    /// bounds including the extremes of `i64`.
    #[test]
    fn range_size_limit_is_respected(
        from in prop_oneof![any::<i64>(), -50..50i64, Just(i64::MIN), Just(i64::MAX)],
        to in prop_oneof![any::<i64>(), -50..50i64, Just(i64::MIN), Just(i64::MAX)],
        limit in prop_oneof![0..100usize, 100..20_000usize, Just(usize::MAX)],
    ) {
        let len = (i128::from(to) - i128::from(from)).abs() + 1;
        // `-9223372036854775808` is a float literal (its magnitude does not fit)
        let lit = |n: i64| {
            if n == i64::MIN {
                "(-9223372036854775807 - 1)".to_owned()
            } else {
                format!("({n})")
            }
        };
        let src = format!("{} .. {}", lit(from), lit(to));
        for d in DIALECTS {
            // With the cap lifted the JS dialect has no 2^30 limit like PHP's: it would try to
            // build `i64::MIN .. 0` (RANGE-2 in tests/regressions.rs).
            if d == Dialect::Js && limit > 20_000 && len > 100_000 {
                continue;
            }
            let el = ExpressionLanguage::builder()
                .dialect(d)
                .limits(ExecutionLimits::unlimited().with_max_range_length(limit))
                .build()
                .unwrap();
            let result = el.evaluate(src.as_str(), &Values::new());
            if len > 1 << 30 {
                // PHP's own cap answers first, with PHP's ValueError (RANGE-1 in tests/regressions.rs)
                prop_assert!(
                    matches!(&result, Err(Error::Value(_)) | Err(Error::Limit(_))),
                    "{:?} {}: {:?}", d, src, result
                );
            } else if len <= limit as i128 {
                match &result {
                    Ok(Value::Array(a)) => prop_assert_eq!(a.len() as i128, len, "{:?} {}", d, src),
                    other => prop_assert!(false, "{:?} {}: expected an array, got {:?}", d, src, other),
                }
            } else {
                match &result {
                    Err(Error::Limit(l)) => {
                        prop_assert_eq!(l.limit, LimitKind::MaxRangeLength, "{:?} {}", d, src)
                    }
                    other => prop_assert!(false, "{:?} {}: expected a limit error, got {:?}", d, src, other),
                }
            }
        }
    }

    /// Array literals, concatenations and ranges respect `max_array_size` and
    /// `max_string_length` for any size.
    #[test]
    fn array_and_string_limits_are_respected(
        n in 0..300usize,
        max_array in 0..300usize,
        max_string in 0..120usize,
        piece in prop::sample::select(&["a", "é", "😀", ""][..]),
    ) {
        for d in DIALECTS {
            let limits = ExecutionLimits::unlimited()
                .with_max_array_size(max_array)
                .with_max_string_length(max_string);
            let el = ExpressionLanguage::builder().dialect(d).limits(limits).build().unwrap();

            let list = format!("[{}]", vec!["1"; n].join(", "));
            let result = el.evaluate(list.as_str(), &Values::new());
            if n <= max_array {
                match &result {
                    Ok(Value::Array(a)) => prop_assert_eq!(a.len(), n),
                    other => prop_assert!(false, "{:?} list of {}: {:?}", d, n, other),
                }
            } else {
                prop_assert!(matches!(&result, Err(Error::Limit(l)) if l.limit == LimitKind::MaxArraySize),
                    "{:?} list of {} over {}: {:?}", d, n, max_array, result);
            }

            // a left-nested chain: keep it far from the parser's nesting cap, whose
            // frames overflow the 2 MiB stack of a debug test thread
            let m = (n % 40).max(1);
            let text = vec![format!("'{piece}'"); m].join(" ~ ");
            let bytes = piece.len() * m;
            let result = el.evaluate(text.as_str(), &Values::new());
            if bytes <= max_string {
                prop_assert!(result.is_ok(), "{:?} {} bytes under {}: {:?}", d, bytes, max_string, result);
            } else {
                prop_assert!(matches!(&result, Err(Error::Limit(l)) if l.limit == LimitKind::MaxStringLength),
                    "{:?} {} bytes over {}: {:?}", d, bytes, max_string, result);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 6. PHP and JS agree on pure integer arithmetic
// ---------------------------------------------------------------------------

/// Integer arithmetic over small literals: `+ - *` and unary minus, `%` and
/// `/` by a non-zero literal, comparisons and ternaries. Operands stay far
/// below 2^53 so both dialects compute exactly.
fn arithmetic(allow_div: bool, allow_mod: bool) -> impl Strategy<Value = String> {
    let leaf = (0..=9i64).prop_map(|n| n.to_string());
    leaf.prop_recursive(4, 16, 2, move |inner| {
        let mut options: Vec<BoxedStrategy<String>> = vec![
            (
                inner.clone(),
                prop::sample::select(&["+", "-", "*"][..]),
                inner.clone(),
            )
                .prop_map(|(l, op, r)| format!("({l} {op} {r})"))
                .boxed(),
            inner.clone().prop_map(|x| format!("(- {x})")).boxed(),
            (
                inner.clone(),
                prop::sample::select(&["<", ">", "<=", ">=", "==", "!="][..]),
                inner.clone(),
                inner.clone(),
                inner.clone(),
            )
                .prop_map(|(l, op, r, x, y)| format!("(({l} {op} {r}) ? {x} : {y})"))
                .boxed(),
        ];
        if allow_div {
            options.push(
                (inner.clone(), 1..=9i64)
                    .prop_map(|(l, r)| format!("({l} / {r})"))
                    .boxed(),
            );
        }
        if allow_mod {
            options.push(
                (inner.clone(), 1..=9i64)
                    .prop_map(|(l, r)| format!("({l} % {r})"))
                    .boxed(),
            );
        }
        proptest::strategy::Union::new(options)
    })
}

fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        _ => None,
    }
}

fn agree(src: &str) -> std::result::Result<(), TestCaseError> {
    let values = Values::new();
    let php = shared_engine(Dialect::Php, Kind::Untrusted).evaluate(src, &values);
    let js = shared_engine(Dialect::Js, Kind::Untrusted).evaluate(src, &values);
    match (&php, &js) {
        (Ok(Value::Bool(a)), Ok(Value::Bool(b))) => prop_assert_eq!(a, b, "{}", src),
        (Ok(a), Ok(b)) => match (as_f64(a), as_f64(b)) {
            (Some(x), Some(y)) => prop_assert!(
                x == y || (x.is_nan() && y.is_nan()),
                "{src}: PHP {a:?}, JS {b:?}"
            ),
            _ => prop_assert!(false, "{src}: PHP {a:?}, JS {b:?}"),
        },
        _ => prop_assert!(false, "{src}: PHP {php:?}, JS {js:?}"),
    }
    Ok(())
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn php_and_js_agree_on_integer_arithmetic(src in arithmetic(false, true)) {
        agree(&src)?;
    }

    #[test]
    fn php_and_js_agree_on_division(src in arithmetic(true, false)) {
        agree(&src)?;
    }

    /// The bitwise operators agree on non-negative operands below 2^31.
    #[test]
    fn php_and_js_agree_on_bitwise_operators(
        a in 0..(1i64 << 31),
        b in 0..(1i64 << 31),
        shift in 0..31u32,
        op in prop::sample::select(&["&", "|", "^"][..]),
    ) {
        agree(&format!("({a} {op} {b})"))?;
        agree(&format!("({a} >> {shift})"))?;
    }

    /// `==`, `<` and friends on integer literals.
    #[test]
    fn php_and_js_agree_on_integer_comparisons(
        a in -1000..1000i64,
        b in -1000..1000i64,
        op in prop::sample::select(&["==", "!=", "===", "!==", "<", ">", "<=", ">="][..]),
    ) {
        agree(&format!("(({a}) {op} ({b}))"))?;
    }
}

// ---------------------------------------------------------------------------
// 7. serde
// ---------------------------------------------------------------------------

#[cfg(feature = "serde")]
mod with_serde {
    use super::*;

    /// A byte-level edit of a serialized tree.
    fn mutate(json: &str, at: usize, how: u8, byte: u8) -> String {
        let mut bytes = json.as_bytes().to_vec();
        if bytes.is_empty() {
            return String::new();
        }
        let i = at % bytes.len();
        match how % 4 {
            0 => bytes[i] = byte,
            1 => {
                bytes.remove(i);
            }
            2 => bytes.insert(i, byte),
            _ => bytes.truncate(i),
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    proptest! {
        #![proptest_config(config())]

        /// serialize -> deserialize gives a tree with the same dump, tree and
        /// value; an expression carrying its serialized nodes evaluates the same.
        #[test]
        fn trees_survive_a_serde_round_trip(e in ex()) {
            let values = sample_values();
            let names = names_of(&values);
            for d in DIALECTS {
                let src = source(&e, d);
                let el = shared_engine(d, Kind::Default);
                let parsed = parse_ok(el, &src, &names);
                let json = match parsed.serialize() {
                    Ok(json) => json,
                    Err(err) => {
                        return Err(TestCaseError::fail(format!(
                            "{d:?}: serializing the tree of {src:?} fails: {err}"
                        )));
                    }
                };
                let payload = SerializedParsedExpression::new(src.as_str(), json.clone());
                let back = match payload.get_nodes() {
                    Ok(n) => n,
                    Err(err) => {
                        return Err(TestCaseError::fail(format!(
                            "{d:?}: the serialized tree of {src:?} does not load: {err}\n{json}"
                        )));
                    }
                };
                prop_assert_eq!(parsed.nodes().dump_with(d), back.dump_with(d), "{:?}: {}", d, src);
                prop_assert_eq!(parsed.nodes().tree(), back.tree(), "{:?}: {}", d, src);
                prop_assert_eq!(
                    show(&el.evaluate_nodes(parsed.nodes(), &values)),
                    show(&el.evaluate_nodes(&back, &values)),
                    "{:?}: {}", d, src
                );
                prop_assert_eq!(
                    show(&el.evaluate(src.as_str(), &values)),
                    show(&el.evaluate(&payload, &values)),
                    "{:?}: {}", d, src
                );
                // serializing again gives the same text
                let again = ParsedExpression::new(src.as_str(), back).serialize().unwrap();
                prop_assert_eq!(json, again, "{:?}: {}", d, src);
            }
        }

        /// Whatever the bytes, loading a serialized tree never panics, honours the
        /// deserialization limits, and evaluating what loads stays bounded.
        #[test]
        fn damaged_payloads_never_panic(
            e in ex(),
            at in any::<usize>(),
            how in any::<u8>(),
            byte in any::<u8>(),
            junk in any::<String>(),
            use_junk in any::<bool>(),
        ) {
            let values = sample_values();
            let names = names_of(&values);
            for d in DIALECTS {
                let src = source(&e, d);
                let el = shared_engine(d, Kind::Default);
                let Ok(parsed) = el.parse(src.as_str(), &names, 0) else { continue };
                let Ok(json) = parsed.serialize() else { continue };
                let payload_text = if use_junk { junk.clone() } else { mutate(&json, at, how, byte) };
                let limits = ExecutionLimits::untrusted();
                let payload = SerializedParsedExpression::new(src.as_str(), payload_text.clone())
                    .with_limits(&limits);
                let strict = shared_engine(d, Kind::Untrusted);
                guarded("deserialize", d, &payload_text, || {
                    if let Ok(nodes) = payload.get_nodes() {
                        let _ = nodes.dump_with(d);
                        let _ = nodes.tree();
                        let _ = strict.evaluate_nodes(&nodes, &values);
                        let mut compiler = Compiler::new(strict.functions());
                        let _ = compiler.compile(&nodes);
                    }
                    let _ = strict.evaluate(&payload, &values);
                });
                if payload_text.len() > limits.max_deserialized_size.unwrap() {
                    prop_assert!(matches!(payload.get_nodes(), Err(Error::Limit(_))));
                }
            }
        }
    }
}
