//! `DateProvider`: `checkdate`, `date`, `date_parse`, `gmdate`, `gmmktime`,
//! `mktime`, `strtotime`, `time`. Everything is UTC (PHP's default timezone).

use super::args::Args;
use super::php_function;
use super::strtotime::{self, Parsed, UNSET};
use crate::error::Result;
use crate::function::{ExpressionFunction, ExpressionFunctionProvider};
use crate::value::{Array, Key, Value};
use std::time::{SystemTime, UNIX_EPOCH};

/// PHP's date/time functions (UTC only).
#[derive(Debug, Clone, Copy, Default)]
pub struct DateProvider;

impl ExpressionFunctionProvider for DateProvider {
    fn functions(&self) -> Vec<ExpressionFunction> {
        vec![
            php_function("checkdate", checkdate),
            php_function("date", |a| date_fn("date", a, false)),
            php_function("date_parse", date_parse),
            php_function("gmdate", |a| date_fn("gmdate", a, true)),
            php_function("gmmktime", |a| mktime("gmmktime", a)),
            php_function("mktime", |a| mktime("mktime", a)),
            php_function("strtotime", strtotime_fn),
            php_function("time", |a| {
                Args::new("time", a, 0, 0)?;
                Ok(Value::Int(now()))
            }),
        ]
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Calendar arithmetic (proleptic Gregorian)
// ---------------------------------------------------------------------------

pub(crate) fn floor_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}

pub(crate) fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

pub(crate) fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
    }
}

/// Days since 1970-01-01 of the given (already valid) civil date.
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    days_from_civil_wide(y as i128, m as i128, d as i128).clamp(i64::MIN as i128, i64::MAX as i128)
        as i64
}

pub(crate) fn days_from_civil_wide(y: i128, m: i128, d: i128) -> i128 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = floor_div(z, 146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 0 = Sunday ... 6 = Saturday.
pub(crate) fn day_of_week(y: i64, m: i64, d: i64) -> i64 {
    (days_from_civil(y, m, d) + 4).rem_euclid(7)
}

fn day_of_year(y: i64, m: i64, d: i64) -> i64 {
    days_from_civil(y, m, d) - days_from_civil(y, 1, 1)
}

/// ISO-8601 (year, week).
fn iso_week(y: i64, m: i64, d: i64) -> (i64, i64) {
    let dow = (day_of_week(y, m, d) + 6) % 7; // Monday = 0
    let doy = day_of_year(y, m, d);
    let mut week = (doy - dow + 10) / 7;
    let mut year = y;
    if week < 1 {
        year -= 1;
        let dec31_dow = (day_of_week(year, 12, 31) + 6) % 7;
        let dec31_doy = day_of_year(year, 12, 31);
        week = (dec31_doy - dec31_dow + 10) / 7;
    } else if week == 53 {
        let jan1_next = (day_of_week(y + 1, 1, 1) + 6) % 7;
        if jan1_next <= 3 {
            week = 1;
            year += 1;
        }
    }
    (year, week)
}

// ---------------------------------------------------------------------------
// date() / gmdate()
// ---------------------------------------------------------------------------

const DAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn format_year(y: i64) -> String {
    if y < 0 {
        format!("-{:04}", -y)
    } else {
        format!("{:04}", y)
    }
}

fn format_date(format: &str, ts: i64, gmt: bool) -> String {
    let days = floor_div(ts, 86400);
    let sod = ts.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    let (h, i, s) = (sod / 3600, sod % 3600 / 60, sod % 60);
    let dow = day_of_week(y, m, d);
    let mut out = String::new();
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        match c {
            'd' => out.push_str(&format!("{:02}", d)),
            'D' => out.push_str(&DAY_NAMES[dow as usize][..3]),
            'j' => out.push_str(&d.to_string()),
            'l' => out.push_str(DAY_NAMES[dow as usize]),
            'N' => out.push_str(&(if dow == 0 { 7 } else { dow }).to_string()),
            'S' => out.push_str(match d {
                1 | 21 | 31 => "st",
                2 | 22 => "nd",
                3 | 23 => "rd",
                _ => "th",
            }),
            'w' => out.push_str(&dow.to_string()),
            'z' => out.push_str(&day_of_year(y, m, d).to_string()),
            'W' => out.push_str(&format!("{:02}", iso_week(y, m, d).1)),
            'F' => out.push_str(MONTH_NAMES[m as usize - 1]),
            'm' => out.push_str(&format!("{:02}", m)),
            'M' => out.push_str(&MONTH_NAMES[m as usize - 1][..3]),
            'n' => out.push_str(&m.to_string()),
            't' => out.push_str(&days_in_month(y, m).to_string()),
            'L' => out.push(if is_leap(y) { '1' } else { '0' }),
            'o' => out.push_str(&iso_week(y, m, d).0.to_string()),
            'Y' => out.push_str(&format_year(y)),
            'y' => out.push_str(&format!("{:02}", y.rem_euclid(100))),
            'x' | 'X' => {
                let body = format!("{:04}", y.abs());
                if y < 0 {
                    out.push('-');
                } else if c == 'X' || y >= 10000 {
                    out.push('+');
                }
                out.push_str(&body);
            }
            'a' => out.push_str(if h >= 12 { "pm" } else { "am" }),
            'A' => out.push_str(if h >= 12 { "PM" } else { "AM" }),
            'B' => {
                let beat = ((sod + 3600).rem_euclid(86400) * 10 / 864) % 1000;
                out.push_str(&format!("{:03}", beat));
            }
            'g' => out.push_str(&(if h % 12 == 0 { 12 } else { h % 12 }).to_string()),
            'G' => out.push_str(&h.to_string()),
            'h' => out.push_str(&format!("{:02}", if h % 12 == 0 { 12 } else { h % 12 })),
            'H' => out.push_str(&format!("{:02}", h)),
            'i' => out.push_str(&format!("{:02}", i)),
            's' => out.push_str(&format!("{:02}", s)),
            'u' => out.push_str("000000"),
            'v' => out.push_str("000"),
            'e' => out.push_str("UTC"),
            'I' => out.push('0'),
            'O' => out.push_str("+0000"),
            'P' => out.push_str("+00:00"),
            'p' => out.push('Z'),
            'T' => out.push_str(if gmt { "GMT" } else { "UTC" }),
            'Z' => out.push('0'),
            'c' => out.push_str(&format!(
                "{}-{:02}-{:02}T{:02}:{:02}:{:02}+00:00",
                format_year(y),
                m,
                d,
                h,
                i,
                s
            )),
            'r' => out.push_str(&format!(
                "{}, {:02} {} {} {:02}:{:02}:{:02} +0000",
                &DAY_NAMES[dow as usize][..3],
                d,
                &MONTH_NAMES[m as usize - 1][..3],
                format_year(y),
                h,
                i,
                s
            )),
            'U' => out.push_str(&ts.to_string()),
            '\\' => match chars.next() {
                Some(n) => out.push(n),
                None => out.push('\0'),
            },
            other => out.push(other),
        }
    }
    out
}

fn date_fn(name: &'static str, args: &[Value], gmt: bool) -> Result<Value> {
    let a = Args::new(name, args, 1, 2)?;
    let format = a.string(0, "format")?;
    let ts = a.nullable_int(1, "timestamp")?.unwrap_or_else(now);
    Ok(Value::String(format_date(&format, ts, gmt)))
}

fn checkdate(args: &[Value]) -> Result<Value> {
    let a = Args::new("checkdate", args, 3, 3)?;
    let (m, d, y) = (a.int(0, "month")?, a.int(1, "day")?, a.int(2, "year")?);
    Ok(Value::Bool(
        (1..=32767).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m),
    ))
}

fn mktime(name: &'static str, args: &[Value]) -> Result<Value> {
    let a = Args::new(name, args, 1, 6)?;
    let cur = now();
    let (cy, cm, cd) = civil_from_days(floor_div(cur, 86400));
    let csod = cur.rem_euclid(86400);
    // PHP keeps these as C ints (32 bit); the seconds stay 64 bit
    let wrap = |v: i64| i64::from(v as i32);
    let hour = wrap(a.int(0, "hour")?);
    let minute = wrap(a.nullable_int(1, "minute")?.unwrap_or(csod % 3600 / 60));
    let second = a.nullable_int(2, "second")?.unwrap_or(csod % 60);
    let month = wrap(a.nullable_int(3, "month")?.unwrap_or(cm));
    let day = wrap(a.nullable_int(4, "day")?.unwrap_or(cd));
    let mut year = a.nullable_int(5, "year")?.unwrap_or(cy);
    if a.get_nonnull(5).is_some() {
        year = wrap(year);
    }
    if a.get_nonnull(5).is_some() {
        if (0..70).contains(&year) {
            year += 2000;
        } else if (70..=100).contains(&year) {
            year += 1900;
        }
    }
    // normalise month into the year, then add days and time linearly
    let m0 = month as i128 - 1;
    let y = year as i128 + m0.div_euclid(12);
    let m = m0.rem_euclid(12) as i64 + 1;
    let days = days_from_civil_wide(y, m as i128, 1) + day as i128 - 1;
    let ts = days * 86400 + hour as i128 * 3600 + minute as i128 * 60 + second as i128;
    Ok(Value::Int(ts as i64))
}

fn strtotime_fn(args: &[Value]) -> Result<Value> {
    let a = Args::new("strtotime", args, 1, 2)?;
    let s = a.string(0, "datetime")?;
    let base = a.nullable_int(1, "baseTimestamp")?.unwrap_or_else(now);
    let parsed = strtotime::parse(&s);
    if !parsed.errors.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::Int(strtotime::to_timestamp(&parsed, base)))
}

fn int_or_false(v: i64) -> Value {
    if v == UNSET {
        Value::Bool(false)
    } else {
        Value::Int(v)
    }
}

fn messages(list: &[(usize, String)]) -> Value {
    let mut arr = Array::new();
    for (pos, msg) in list {
        arr.insert(Key::Int(*pos as i64), Value::String(msg.clone()));
    }
    Value::Array(arr)
}

fn date_parse(args: &[Value]) -> Result<Value> {
    let a = Args::new("date_parse", args, 1, 1)?;
    let s = a.string(0, "datetime")?;
    let p: Parsed = strtotime::parse(&s);
    let mut out = Array::new();
    let mut put = |k: &str, v: Value| out.insert(Key::Str(k.to_owned()), v);
    put("year", int_or_false(p.y));
    put("month", int_or_false(p.m));
    put("day", int_or_false(p.d));
    put("hour", int_or_false(p.h));
    put("minute", int_or_false(p.i));
    put("second", int_or_false(p.s));
    put(
        "fraction",
        if p.us == UNSET {
            Value::Bool(false)
        } else {
            Value::Float(p.us as f64 / 1_000_000.0)
        },
    );
    put("warning_count", Value::Int(p.warnings.len() as i64));
    put("warnings", messages(&p.warnings));
    put("error_count", Value::Int(p.errors.len() as i64));
    put("errors", messages(&p.errors));
    put("is_localtime", Value::Bool(p.tz.is_some()));
    if let Some(tz) = &p.tz {
        put("zone_type", Value::Int(i64::from(tz.kind)));
        match tz.kind {
            1 => {
                put("zone", Value::Int(tz.offset));
                put("is_dst", Value::Bool(tz.dst));
            }
            2 => {
                put("zone", Value::Int(tz.offset));
                put("is_dst", Value::Bool(tz.dst));
                put("tz_abbr", Value::String(tz.abbr.clone()));
            }
            3 => {
                if !tz.abbr.is_empty() {
                    put("tz_abbr", Value::String(tz.abbr.clone()));
                }
                put("tz_id", Value::String(tz.id.clone()));
            }
            _ => {}
        }
    }
    if p.have_relative {
        let r = &p.rel;
        let mut rel = Array::new();
        let mut putr = |k: &str, v: Value| rel.insert(Key::Str(k.to_owned()), v);
        putr("year", Value::Int(r.y));
        putr("month", Value::Int(r.m));
        putr("day", Value::Int(r.d));
        putr("hour", Value::Int(r.h));
        putr("minute", Value::Int(r.i));
        putr("second", Value::Int(r.s));
        if r.have_weekday_relative {
            putr("weekday", Value::Int(r.weekday));
        }
        if r.have_special && r.special_type == 1 {
            putr("weekdays", Value::Int(r.special_amount));
        }
        match r.first_last_day_of {
            1 => putr("first_day_of_month", Value::Bool(true)),
            2 => putr("last_day_of_month", Value::Bool(true)),
            _ => {}
        }
        put("relative", Value::Array(rel));
    }
    Ok(Value::Array(out))
}
