//! The public helpers of `ops` that the evaluator does not reach through an
//! expression, and float formatting against PHP 8.5 (`(string)` and
//! `var_export`) and Node 24 (`String`).

use expression_language::ops;
use expression_language::*;

/// (bits, PHP `(string)$f`, PHP `var_export($f)`, JavaScript `String(f)`)
#[rustfmt::skip]
const FLOATS: &[(u64, &str, &str, &str)] = &[
    (0x0000000000000000, "0", "0.0", "0"),
    (0x8000000000000000, "-0", "-0.0", "0"),
    (0x3ff0000000000000, "1", "1.0", "1"),
    (0xbff0000000000000, "-1", "-1.0", "-1"),
    (0x3fe0000000000000, "0.5", "0.5", "0.5"),
    (0x3ff8000000000000, "1.5", "1.5", "1.5"),
    (0x4059000000000000, "100", "100.0", "100"),
    (0x42d6bcc41e900000, "1.0E+14", "100000000000000.0", "100000000000000"),
    (0x430c6bf526340000, "1.0E+15", "1000000000000000.0", "1000000000000000"),
    (0x4341c37937e08000, "1.0E+16", "10000000000000000.0", "10000000000000000"),
    (0x4376345785d8a000, "1.0E+17", "1.0E+17", "100000000000000000"),
    (0x4415af1d78b58c40, "1.0E+20", "1.0E+20", "100000000000000000000"),
    (0x444b1ae4d6e2ef50, "1.0E+21", "1.0E+21", "1e+21"),
    (0x4480f0cf064dd592, "1.0E+22", "1.0E+22", "1e+22"),
    (0x42dc12218377de40, "1.2345678901234E+14", "123456789012345.0", "123456789012345"),
    (0x43118b54f22aeb00, "1.2345678901235E+15", "1234567890123456.0", "1234567890123456"),
    (0x4345ee2a2eb5a5c4, "1.2345678901235E+16", "12345678901234568.0", "12345678901234568"),
    (0x3f1a36e2eb1c432d, "0.0001", "0.0001", "0.0001"),
    (0x3ee4f8b588e368f1, "1.0E-5", "1.0E-5", "0.00001"),
    (0x3eb0c6f7a0b5ed8d, "1.0E-6", "1.0E-6", "0.000001"),
    (0x3e7ad7f29abcaf48, "1.0E-7", "1.0E-7", "1e-7"),
    (0x3e8421f5f40d8376, "1.5E-7", "1.5E-7", "1.5e-7"),
    (0x0000000000000001, "4.9406564584125E-324", "5.0E-324", "5e-324"),
    (0x7fefffffffffffff, "1.7976931348623E+308", "1.7976931348623157E+308", "1.7976931348623157e+308"),
    (0xbdf12e0be826d695, "-2.5E-10", "-2.5E-10", "-2.5e-10"),
    (0x4340000000000000, "9.007199254741E+15", "9007199254740992.0", "9007199254740992"),
    (0x432fffffffffffff, "4.5035996273705E+15", "4503599627370495.5", "4503599627370495.5"),
    (0x3fd3333333333334, "0.3", "0.30000000000000004", "0.30000000000000004"),
    (0x3fd5555555555555, "0.33333333333333", "0.3333333333333333", "0.3333333333333333"),
    (0xbfd5555555555555, "-0.33333333333333", "-0.3333333333333333", "-0.3333333333333333"),
    (0x45208b2a2c280291, "1.0E+25", "1.0E+25", "1e+25"),
    (0x400921f9f01b866e, "3.14159", "3.14159", "3.14159"),
    (0x7ff0000000000000, "INF", "INF", "Infinity"),
    (0xfff0000000000000, "-INF", "-INF", "-Infinity"),
    (0x7ff8000000000000, "NAN", "NAN", "NaN"),
    (0x4029000000000000, "12.5", "12.5", "12.5"),
    (0xbf5437c5692b3cc5, "-0.001234", "-0.001234", "-0.001234"),
    (0x430c6bf526340004, "1.0E+15", "1000000000000000.5", "1000000000000000.5"),
    // the largest exponents still written without `E` at precision 14
    (0x42a2309ce5400000, "10000000000000", "10000000000000.0", "10000000000000"),
    (0xc2a2309ce5400000, "-10000000000000", "-10000000000000.0", "-10000000000000"),
    (0x42d6bcc41e8fffc0, "99999999999999", "99999999999999.0", "99999999999999"),
    (0x42a674e79c5fe400, "12345678901234", "12345678901234.0", "12345678901234"),
];

#[test]
fn floats_are_formatted_like_php_and_javascript() {
    for &(bits, string, repr, js) in FLOATS {
        let f = f64::from_bits(bits);
        assert_eq!(ops::float_to_string(f), string, "{bits:016x}");
        assert_eq!(ops::float_repr(f), repr, "{bits:016x}");
        assert_eq!(ops::js_number_to_string(f), js, "{bits:016x}");
    }
}

#[test]
fn public_operator_helpers() {
    let s = |t: &str| Value::String(t.into());
    assert_eq!(ops::concat(&s("a"), &Value::Int(1)).unwrap(), s("a1"));
    assert!(ops::concat(&s("a"), &Value::object(DynObject::new("X"))).is_err());

    let list = Value::list([Value::Int(1), Value::Int(2), Value::Int(3)]);
    assert_eq!(ops::range(&Value::Int(1), &Value::Int(3)).unwrap(), list);
    assert_eq!(ops::js_range(&Value::Int(1), &Value::Int(3)).unwrap(), list);
    assert!(ops::range(&Value::Int(0), &Value::Int(2_000_000)).is_err());
    assert!(ops::js_range(&Value::Int(0), &Value::Int(2_000_000)).is_err());

    assert!(ops::js_matches("/^a+$/i", "AAa").unwrap());
    assert!(!ops::js_matches("/^a+$/", "b").unwrap());
    assert!(ops::js_matches("/(/", "b").is_err());
}
