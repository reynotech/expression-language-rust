//! String escapes: the PHP dialect applies `stripcslashes()` (results recorded
//! from PHP 8.5).

use expression_language::*;

#[test]
fn string_literals_apply_stripcslashes() {
    // (source between the quotes, result)
    let cases: &[(&str, &str)] = &[
        (r"\n", "\n"),
        (r"\t", "\t"),
        (r"\r", "\r"),
        (r"\a", "\x07"),
        (r"\v", "\x0b"),
        (r"\b", "\x08"),
        (r"\f", "\x0c"),
        (r"\x41", "A"),
        (r"\x4", "\x04"),
        (r"\x414", "A4"),
        (r"\xg", "xg"),
        (r"\x", "x"),
        (r"\x7Az", "zz"),
        (r"\101", "A"),
        (r"\7", "\x07"),
        (r"\1018", "A8"),
        (r"\501", "A"),
        (r"\8", "8"),
        (r"\q", "q"),
        (r"\\", "\\"),
        (r"\0", "\0"),
        (r"a\tb\x20c", "a\tb c"),
    ];
    let el = ExpressionLanguage::new();
    for (source, want) in cases {
        for quote in ['"', '\''] {
            let expression = format!("{quote}{source}{quote}");
            let got = el.evaluate(expression.as_str(), &Values::new()).unwrap();
            assert_eq!(got, Value::from(*want), "{expression}");
        }
    }
}

#[test]
fn the_lexer_reports_its_dialect() {
    assert_eq!(Lexer::new().dialect(), Dialect::Php);
}
