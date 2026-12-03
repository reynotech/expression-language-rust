//! `matches`: delimiters, modifiers and the pattern errors of PHP's `preg_match`
//! (expected values and messages recorded from PHP 8.5), and the flag handling of
//! the JavaScript dialect (from Node's `RegExp`).

use expression_language::*;

fn matches(dialect: Dialect, subject: &str, pattern: &str) -> Result<Value> {
    let mut el = ExpressionLanguage::new();
    el.set_dialect(dialect).unwrap();
    let mut values = Values::new();
    values.insert("s".into(), Value::String(subject.into()));
    values.insert("p".into(), Value::String(pattern.into()));
    el.evaluate("s matches p", &values)
}

#[test]
fn delimiters_and_modifiers_follow_preg_match() {
    #[rustfmt::skip]
    let cases: &[(&str, &str, bool)] = &[
        ("{^a}", "abc", true),
        ("{a{2}}", "baa", true),
        ("{a{2}}", "ba", false),
        ("(a(b)c)", "xabc", true),
        ("[a[0-9]c]", "a5c", true),
        ("#a\\#b#", "a#b", true),
        ("/a\\/b/", "a/b", true),
        ("/^b$/m", "a\nb\nc", true),
        ("/^b$/", "a\nb\nc", false),
        ("/a.b/s", "a\nb", true),
        ("/a.b/", "a\nb", false),
        ("/a b # c/x", "ab", true),
        ("/a b/", "ab", false),
        ("/b/A", "ab", false),
        ("/a/A", "ab", true),
        ("/a|b/A", "xb", false),
        ("/a+/U", "aaa", true),
        ("/abc/i", "ABC", true),
        (" \n/a/", "a", true),
        ("/a/uDSXJ", "a", true),
        ("/a/ \n", "a", true),
        ("~a~", "a", true),
    ];
    for (pattern, subject, want) in cases {
        // PHP returns the result of `preg_match()`: 1 or 0
        let got = matches(Dialect::Php, subject, pattern).unwrap();
        assert_eq!(
            got,
            Value::Int(i64::from(*want)),
            "{pattern:?} on {subject:?}"
        );
    }
}

#[test]
fn invalid_patterns_report_the_preg_match_warning() {
    #[rustfmt::skip]
    let cases: &[(&str, &str)] = &[
        ("", "Empty regular expression"),
        ("é a é", "Delimiter must not be alphanumeric, backslash, or NUL byte"),
        ("abc", "Delimiter must not be alphanumeric, backslash, or NUL byte"),
        ("\\abc\\", "Delimiter must not be alphanumeric, backslash, or NUL byte"),
        ("/abc", "No ending delimiter '/' found"),
        ("#", "No ending delimiter '#' found"),
        ("{abc", "No ending matching delimiter '}' found"),
        ("(a(b)", "No ending matching delimiter ')' found"),
        ("[abc", "No ending matching delimiter ']' found"),
        ("<abc", "No ending matching delimiter '>' found"),
        ("<a<?c>", "No ending matching delimiter '>' found"),
        ("/abc/k", "Unknown modifier 'k'"),
        ("{a}}", "Unknown modifier '}'"),
        // the detail after "failed:" comes from the `regex` crate, not PCRE
        ("/(/", "Compilation failed:"),
    ];
    for (pattern, want) in cases {
        let error = matches(Dialect::Php, "a", pattern).unwrap_err();
        let message = error.message();
        assert!(
            message.contains("passed to \"matches\" is not valid") && message.contains(want),
            "{pattern:?}: {message}"
        );
    }
}

#[test]
fn js_flags_are_validated_like_the_regexp_constructor() {
    for flags in ["gg", "q", "dd", "uv", "ii"] {
        let error = matches(Dialect::Js, "a", &format!("/a/{flags}")).unwrap_err();
        let want = format!("Invalid flags supplied to RegExp constructor '{flags}'");
        assert!(error.message().contains(&want), "{flags}: {error}");
    }
    for (pattern, subject) in [
        ("/a.b/s", "a\nb"),
        ("/^b/m", "a\nb"),
        ("/a/g", "aaa"),
        ("/A/i", "a"),
        ("/a/dgimsuy", "a"),
        ("/a/v", "a"),
    ] {
        let got = matches(Dialect::Js, subject, pattern).unwrap();
        assert_eq!(got, Value::Bool(true), "{pattern:?} on {subject:?}");
    }
}

/// Node: `/a/y.test("ba") === false` (sticky: only at the start).
#[test]
fn js_sticky_flag_anchors_at_the_start() {
    assert_eq!(
        matches(Dialect::Js, "ba", "/a/y").unwrap(),
        Value::Bool(false)
    );
}
