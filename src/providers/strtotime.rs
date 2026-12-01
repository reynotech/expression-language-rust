//! A port of the useful part of timelib's `strtotime()` parser, always in UTC.
//!
//! Rules are tried at the current position and the longest match wins (ties go
//! to the earliest rule), like timelib's re2c scanner. Named time zones other
//! than `UTC` are not supported (there is no tz database).

use super::date::{civil_from_days, day_of_week, days_from_civil, days_in_month, floor_div};
use regex::{Captures, Regex};
use std::sync::OnceLock;

pub(crate) const UNSET: i64 = -9_999_999;

#[derive(Clone, Debug, Default)]
pub(crate) struct Rel {
    pub y: i64,
    pub m: i64,
    pub d: i64,
    pub h: i64,
    pub i: i64,
    pub s: i64,
    pub us: i64,
    pub weekday: i64,
    pub weekday_behavior: i64,
    pub first_last_day_of: u8, // 0 none, 1 first, 2 last
    pub special_type: u8, // 0 none, 1 weekday count, 2 day of week in month, 3 last day of week in month
    pub special_amount: i64,
    pub have_weekday_relative: bool,
    pub have_special: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Tz {
    /// 0 = not found, 1 = offset, 2 = abbreviation, 3 = identifier
    pub kind: u8,
    pub offset: i64,
    pub dst: bool,
    pub abbr: String,
    pub id: String,
}

impl Tz {
    pub fn total_offset(&self) -> i64 {
        self.offset + if self.dst { 3600 } else { 0 }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Parsed {
    pub y: i64,
    pub m: i64,
    pub d: i64,
    pub h: i64,
    pub i: i64,
    pub s: i64,
    pub us: i64,
    pub have_time: bool,
    pub have_date: bool,
    pub have_zone: u32,
    pub have_relative: bool,
    pub tz: Option<Tz>,
    pub rel: Rel,
    pub warnings: Vec<(usize, String)>,
    pub errors: Vec<(usize, String)>,
}

impl Parsed {
    fn new() -> Parsed {
        Parsed {
            y: UNSET,
            m: UNSET,
            d: UNSET,
            h: UNSET,
            i: UNSET,
            s: UNSET,
            us: UNSET,
            have_time: false,
            have_date: false,
            have_zone: 0,
            have_relative: false,
            tz: None,
            rel: Rel::default(),
            warnings: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn unhave_time(&mut self) {
        self.have_time = false;
        self.h = 0;
        self.i = 0;
        self.s = 0;
        self.us = 0;
    }

    fn have_time_fn(&mut self, pos: usize) -> bool {
        if self.have_time {
            self.errors.push((pos, "Double time specification".into()));
            return false;
        }
        self.have_time = true;
        self.h = 0;
        self.i = 0;
        self.s = 0;
        self.us = 0;
        true
    }

    fn have_date_fn(&mut self, pos: usize) -> bool {
        if self.have_date {
            self.errors.push((pos, "Double date specification".into()));
            return false;
        }
        self.have_date = true;
        true
    }

    fn unhave_date(&mut self) {
        self.have_date = false;
        self.d = 0;
        self.m = 0;
        self.y = 0;
    }
}

// ---------------------------------------------------------------------------
// Rules
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum R {
    Yesterday,
    Now,
    Noon,
    Midnight,
    Tomorrow,
    Timestamp,
    TimestampMs,
    FirstLast,
    WeekdayOf,
    Time12,
    BackFront,
    TimeTiny24,
    Clf,
    Time24,
    GnuNoColon,
    IsoNoColon,
    American,
    IsoDate4,
    DateSlash,
    IsoDate2,
    GnuShorter,
    GnuShort,
    DateFull,
    Pointed4,
    Pointed2,
    DateNoDay,
    DateNoDayRev,
    DateTextual,
    DateNoYearRev,
    DateShortTime,
    DateShortTimeTz,
    DateShortTime12,
    DateNoColon,
    PgYDotD,
    IsoWeek,
    PgTextShort,
    PgTextRev,
    Year4,
    Ago,
    Weekday,
    RelTextWeek,
    RelText,
    MonthOnly,
    Tz,
    Relative,
}

fn rules() -> &'static Vec<(R, Regex)> {
    static RULES: OnceLock<Vec<(R, Regex)>> = OnceLock::new();
    RULES.get_or_init(|| {
        let h24 = r"(?:2[0-4]|[01]?[0-9])";
        let h24lz = r"(?:[01][0-9]|2[0-4])";
        let h12 = r"(?:1[0-2]|0?[1-9])";
        let min = r"[0-5]?[0-9]";
        let minlz = r"[0-5][0-9]";
        let sec = r"(?:60|[0-5]?[0-9])";
        let seclz = r"(?:60|[0-5][0-9])";
        let frac = r"\.[0-9]+";
        let day = r"(?:3[01]|[0-2]?[0-9])(?:st|nd|rd|th)?";
        let daylz = r"(?:0[0-9]|[1-2][0-9]|3[01])";
        let month = r"(?:1[0-2]|0?[0-9])";
        let monthlz = r"(?:0[0-9]|1[0-2])";
        let year = r"[0-9]{1,4}";
        let year2 = r"[0-9]{2}";
        let year4 = r"[0-9]{4}";
        let monthtext = r"(?:january|february|march|april|may|june|july|august|september|october|november|december|sept|jan|feb|mar|apr|jun|jul|aug|sep|oct|nov|dec)";
        let monthabbr = r"(?:jan|feb|mar|apr|may|jun|jul|aug|sept|sep|oct|nov|dec)";
        let daytext = r"(?:sunday|monday|tuesday|wednesday|thursday|friday|saturday|sun|mon|tues|tue|wednes|wed|thurs|thur|thu|fri|sat)";
        let relnum = r"(?:first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth|eleventh|twelfth)";
        let reltext = r"(?:next|last|previous|this)";
        let unit = format!(
            r"(?:milliseconds?|microseconds?|msecs?|usecs?|µsecs?|ms|µs|seconds?|secs?|minutes?|mins?|hours?|days?|fortnights?|forthnights?|months?|years?|weekdays?|weeks?|{})",
            daytext
        );
        let unit_text = unit.replace("weeks?", "weeks");
        let time24 = format!(
            r"t?{h24}[:.]{min}(?:[:.]{sec})?",
            h24 = h24,
            min = min,
            sec = sec
        );
        let tzc = r"(?:gmt)?[+-](?:(?:[01][0-9]|2[0-4])(?::?[0-5][0-9]){2}|(?:2[0-4]|[01]?[0-9])(?::?[0-5]?[0-9])?)";
        let tzn = r"(?-i:[A-Z][a-z]+(?:[_/-][A-Za-z]+)+)|\(?[a-z]{1,6}\)?";
        let defs: Vec<(R, String)> = vec![
            (R::Yesterday, "yesterday".into()),
            (R::Now, "now".into()),
            (R::Noon, "noon".into()),
            (R::Midnight, "midnight|today".into()),
            (R::Tomorrow, "tomorrow".into()),
            (R::Timestamp, r"@(?P<n>-?[0-9]+)".into()),
            (R::TimestampMs, r"@(?P<n>-?[0-9]+)\.(?P<f>[0-9]{0,6})".into()),
            (R::FirstLast, r"(?P<w>first|last) day of".into()),
            (
                R::WeekdayOf,
                format!(r"(?P<t>{rn}|{rt})[ \t]+(?P<u>{dt})[ \t]+of", rn = relnum, rt = reltext, dt = daytext),
            ),
            (
                R::Time12,
                format!(
                    r"(?P<h>{h12})(?:[:.](?P<i>{minlz})(?:[:.](?P<s>{seclz}))?)?[ \t]?(?P<mer>[ap]\.?m\.?)(?:[\t ]|$)",
                    h12 = h12, minlz = minlz, seclz = seclz
                ),
            ),
            (
                R::BackFront,
                format!(r"(?P<w>back|front) of (?P<h>{h24})(?:[ \t]?(?P<mer>[ap]\.?m\.?))?", h24 = h24),
            ),
            (
                R::Clf,
                format!(
                    r"(?P<d>{day})/(?P<m>{ma})/(?P<y>{year4}):(?P<h>{h24lz}):(?P<i>{minlz}):(?P<s>{seclz})[ \t](?P<tz>[+-][0-9]{{4}})",
                    day = day, ma = monthabbr, year4 = year4, h24lz = h24lz, minlz = minlz, seclz = seclz
                ),
            ),
            (R::TimeTiny24, format!(r"t(?P<h>{h24})", h24 = h24)),
            (
                R::Time24,
                format!(
                    r"t?(?P<h>{h24})[:.](?P<i>{min})(?:[:.](?P<s>{sec})(?P<f>{frac})?)?",
                    h24 = h24, min = min, sec = sec, frac = frac
                ),
            ),
            (R::GnuNoColon, format!(r"t?(?P<h>{h24lz})(?P<i>{minlz})", h24lz = h24lz, minlz = minlz)),
            (
                R::IsoNoColon,
                format!(r"t?(?P<h>{h24lz})(?P<i>{minlz})(?P<s>{seclz})", h24lz = h24lz, minlz = minlz, seclz = seclz),
            ),
            (
                R::American,
                format!(r"(?P<m>{month})/(?P<d>{day})(?:/(?P<y>{year}))?", month = month, day = day, year = year),
            ),
            (
                R::IsoDate4,
                format!(r"(?P<y>[+-]?{year4})-(?P<m>{monthlz})-(?P<d>{daylz})", year4 = year4, monthlz = monthlz, daylz = daylz),
            ),
            (
                R::DateSlash,
                format!(r"(?P<y>{year4})/(?P<m>{month})/(?P<d>{day})/?", year4 = year4, month = month, day = day),
            ),
            (
                R::IsoDate2,
                format!(r"(?P<y>{year2})-(?P<m>{monthlz})-(?P<d>{daylz})", year2 = year2, monthlz = monthlz, daylz = daylz),
            ),
            (R::GnuShorter, format!(r"(?P<y>{year4})-(?P<m>{month})", year4 = year4, month = month)),
            (
                R::GnuShort,
                format!(r"(?P<y>{year})-(?P<m>{month})-(?P<d>{day})", year = year, month = month, day = day),
            ),
            (
                R::DateFull,
                format!(r"(?P<d>{day})[ \t.-]*(?P<m>{mt})[ \t.-]*(?P<y>{year})", day = day, mt = monthtext, year = year),
            ),
            (
                R::Pointed4,
                format!(r"(?P<d>{day})[.\t-](?P<m>{month})[.-](?P<y>{year4})", day = day, month = month, year4 = year4),
            ),
            (
                R::Pointed2,
                format!(r"(?P<d>{day})[.\t](?P<m>{month})\.(?P<y>{year2})", day = day, month = month, year2 = year2),
            ),
            (R::DateNoDay, format!(r"(?P<m>{mt})[ .\t-]*(?P<y>{year4})", mt = monthtext, year4 = year4)),
            (R::DateNoDayRev, format!(r"(?P<y>{year4})[ .\t-]*(?P<m>{mt})", year4 = year4, mt = monthtext)),
            (
                R::DateTextual,
                format!(
                    r"(?P<m>{mt})[ .\t-]*(?P<d>{day})(?:(?-i:[,.stndrh\t ])+(?P<y>{year})|(?-i:[,.stndrh\t ])+|$)",
                    mt = monthtext, day = day, year = year
                ),
            ),
            (
                R::DateNoYearRev,
                format!(r"(?P<d>{day})[ .\t-]*(?P<m>{mt})", day = day, mt = monthtext),
            ),
            (
                R::DateShortTime,
                format!(
                    r"(?P<m>{mt})[ .\t-]*(?P<d>{day})(?-i:[,.stndrh\t ])+(?P<time>{t24})",
                    mt = monthtext, day = day, t24 = time24
                ),
            ),
            (
                R::DateShortTimeTz,
                format!(
                    r"(?P<m>{mt})[ .\t-]*(?P<d>{day})(?-i:[,.stndrh\t ])+(?P<time>t?{h24}[:.]{min}[:.]{sec})[ \t]?(?P<tz>{tzc}|{tzn})",
                    mt = monthtext, day = day, h24 = h24, min = min, sec = sec, tzc = tzc, tzn = tzn
                ),
            ),
            (
                R::DateShortTime12,
                format!(
                    r"(?P<m>{mt})[ .\t-]*(?P<d>{day})(?-i:[,.stndrh\t ])+(?P<h>{h12})[:.](?P<i>{minlz})(?:[:.](?P<s>{seclz}))?[ \t]?(?P<mer>[ap]\.?m\.?)(?:[\t ]|$)",
                    mt = monthtext, day = day, h12 = h12, minlz = minlz, seclz = seclz
                ),
            ),
            (
                R::DateNoColon,
                format!(r"(?P<y>{year4})(?P<m>{monthlz})(?P<d>{daylz})", year4 = year4, monthlz = monthlz, daylz = daylz),
            ),
            (R::PgYDotD, format!(r"(?P<y>{year4})\.?(?P<d>00[1-9]|0[1-9][0-9]|[1-2][0-9][0-9]|3[0-5][0-9]|36[0-6])", year4 = year4)),
            (R::IsoWeek, format!(r"(?P<y>{year4})-?w(?P<w>[0-4][0-9]|5[0-3])(?:-?(?P<d>[0-7]))?", year4 = year4)),
            (
                R::PgTextShort,
                format!(r"(?P<m>{ma})-(?P<d>{daylz})-(?P<y>{year})", ma = monthabbr, daylz = daylz, year = year),
            ),
            (
                R::PgTextRev,
                format!(r"(?P<y>{year})-(?P<m>{ma})-(?P<d>{daylz})", ma = monthabbr, daylz = daylz, year = year),
            ),
            (R::Year4, format!(r"(?P<y>{year4})", year4 = year4)),
            (R::Ago, "ago".into()),
            (R::Weekday, format!(r"(?P<u>{dt}|weekdays?)", dt = daytext)),
            (R::RelTextWeek, format!(r"(?P<t>{rt})[ \t]+week", rt = reltext)),
            (
                R::RelText,
                format!(r"(?P<t>{rn}|{rt})[ \t]+(?P<u>{unit})", rn = relnum, rt = reltext, unit = unit_text),
            ),
            (R::MonthOnly, format!(r"(?P<m>{mt})", mt = monthtext)),
            (
                R::Tz,
                r"(?P<c>(?:gmt)?[+-](?:(?:[01][0-9]|2[0-4])(?::?[0-5][0-9]){2}|(?:2[0-4]|[01]?[0-9])(?::?[0-5]?[0-9])?))|(?P<z>(?-i:[A-Z][a-z]+(?:[_/-][A-Za-z]+)+)|\(?[a-z]{1,6}\)?)".into(),
            ),
            (
                R::Relative,
                format!(r"(?P<n>[+-]*[ \t]*[0-9]{{1,13}})[ \t]*(?P<u>{unit})", unit = unit),
            ),
        ];
        defs.into_iter()
            .map(|(r, pat)| (r, Regex::new(&format!("(?i)^(?:{})", pat)).expect("valid rule")))
            .collect()
    })
}

fn month_number(s: &str) -> i64 {
    match &s.to_ascii_lowercase()[..3] {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        _ => 12,
    }
}

fn weekday_number(s: &str) -> i64 {
    match &s.to_ascii_lowercase()[..3] {
        "sun" => 0,
        "mon" => 1,
        "tue" => 2,
        "wed" => 3,
        "thu" => 4,
        "fri" => 5,
        _ => 6,
    }
}

/// (amount, behavior) of `first`, `next`, `last`, `this`...
fn relative_text(s: &str) -> (i64, i64) {
    match s.to_ascii_lowercase().as_str() {
        "first" | "next" => (1, 0),
        "second" => (2, 0),
        "third" => (3, 0),
        "fourth" => (4, 0),
        "fifth" => (5, 0),
        "sixth" => (6, 0),
        "seventh" => (7, 0),
        "eighth" => (8, 0),
        "ninth" => (9, 0),
        "tenth" => (10, 0),
        "eleventh" => (11, 0),
        "twelfth" => (12, 0),
        "last" | "previous" => (-1, 0),
        _ => (0, 1), // this
    }
}

fn process_year(y: i64, digits: usize) -> i64 {
    if y == UNSET || digits >= 4 {
        y
    } else if y < 100 {
        if y < 70 {
            y + 2000
        } else {
            y + 1900
        }
    } else {
        y
    }
}

fn leading_num(s: &str) -> i64 {
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().unwrap_or(0)
}

fn cap<'a>(c: &'a Captures, name: &str) -> Option<&'a str> {
    c.name(name).map(|m| m.as_str())
}

fn cap_num(c: &Captures, name: &str) -> Option<i64> {
    cap(c, name).map(leading_num)
}

fn cap_year(c: &Captures) -> Option<i64> {
    cap(c, "y").map(|s| {
        let neg = s.starts_with('-');
        let t = s.trim_start_matches(['+', '-']);
        let v = process_year(leading_num(t), t.len());
        if neg {
            -v
        } else {
            v
        }
    })
}

#[derive(Clone, Copy)]
enum Unit {
    Sec(i64),
    Min,
    Hour,
    Day(i64),
    Month,
    Year,
    MSec,
    USec,
    Weekday(i64),
    Special,
}

fn lookup_unit(u: &str) -> Unit {
    let l = u.to_ascii_lowercase();
    match l.as_str() {
        "ms" => return Unit::MSec,
        "µs" => return Unit::USec,
        _ => {}
    }
    match l.trim_end_matches('s') {
        "msec" | "millisecond" => Unit::MSec,
        "µsec" | "usec" | "microsecond" => Unit::USec,
        "sec" | "second" => Unit::Sec(1),
        "min" | "minute" => Unit::Min,
        "hour" => Unit::Hour,
        "day" => Unit::Day(1),
        "week" => Unit::Day(7),
        "fortnight" | "forthnight" => Unit::Day(14),
        "month" => Unit::Month,
        "year" => Unit::Year,
        "weekday" => Unit::Special,
        _ => Unit::Weekday(weekday_number(&l)),
    }
}

fn set_relative(p: &mut Parsed, amount: i64, behavior: i64, unit: &str, keep_time: bool) {
    match lookup_unit(unit) {
        Unit::MSec => p.rel.us += amount * 1000,
        Unit::USec => p.rel.us += amount,
        Unit::Sec(m) => p.rel.s += amount * m,
        Unit::Min => p.rel.i += amount,
        Unit::Hour => p.rel.h += amount,
        Unit::Day(m) => p.rel.d += amount * m,
        Unit::Month => p.rel.m += amount,
        Unit::Year => p.rel.y += amount,
        Unit::Weekday(dow) => {
            p.have_relative = true;
            p.rel.have_weekday_relative = true;
            if !keep_time {
                p.unhave_time();
            }
            p.rel.d += (if amount > 0 { amount - 1 } else { amount }) * 7;
            p.rel.weekday = dow;
            p.rel.weekday_behavior = behavior;
        }
        Unit::Special => {
            p.have_relative = true;
            p.rel.have_special = true;
            if !keep_time {
                p.unhave_time();
            }
            p.rel.special_type = 1;
            p.rel.special_amount = amount;
        }
    }
}

fn set_time(p: &mut Parsed, pos: usize, h: i64, i: Option<i64>, s: Option<i64>, f: Option<&str>) {
    if !p.have_time_fn(pos) {
        return;
    }
    p.h = h;
    p.i = i.unwrap_or(0);
    p.s = s.unwrap_or(0);
    if let Some(f) = f {
        let digits = &f[1..];
        let mut t: String = digits.chars().take(6).collect();
        while t.len() < 6 {
            t.push('0');
        }
        p.us = t.parse().unwrap_or(0);
    }
}

/// Parses `t?hh[:.]mm[:.]ss[.frac]` text with the `Time24` regex pieces.
fn time24_from(p: &mut Parsed, pos: usize, text: &str) {
    let re = &rules().iter().find(|(r, _)| *r == R::Time24).unwrap().1;
    if let Some(c) = re.captures(text) {
        set_time(
            p,
            pos,
            cap_num(&c, "h").unwrap_or(0),
            cap_num(&c, "i"),
            cap_num(&c, "s"),
            cap(&c, "f"),
        );
    }
}

fn zone_table(name: &str) -> Option<(i64, bool)> {
    let n = name.to_ascii_lowercase();
    let r = match n.as_str() {
        "utc" | "gmt" | "z" | "wet" | "ut" | "uct" | "gmt0" => (0, false),
        "west" | "bst" => (0, true),
        "cet" | "met" => (3600, false),
        "cest" | "mest" => (3600, true),
        "eet" => (7200, false),
        "eest" => (7200, true),
        "msk" => (10800, false),
        "est" => (-18000, false),
        "edt" => (-18000, true),
        "cst" => (-21600, false),
        "cdt" => (-21600, true),
        "mst" => (-25200, false),
        "mdt" => (-25200, true),
        "pst" => (-28800, false),
        "pdt" => (-28800, true),
        "akst" => (-32400, false),
        "akdt" => (-32400, true),
        "hst" => (-36000, false),
        "jst" => (32400, false),
        "kst" => (32400, false),
        "hkt" => (28800, false),
        "aest" => (36000, false),
        "aedt" => (36000, true),
        "acst" => (34200, false),
        "awst" => (28800, false),
        "nzst" => (43200, false),
        "nzdt" => (43200, true),
        _ => {
            // military single-letter zones
            if n.len() == 1 {
                let c = n.as_bytes()[0];
                let h: i64 = match c {
                    b'a'..=b'i' => (c - b'a') as i64 + 1,
                    b'k'..=b'm' => (c - b'k') as i64 + 10,
                    b'n'..=b'y' => -((c - b'n') as i64 + 1),
                    _ => return None,
                };
                return Some((h * 3600, false));
            }
            return None;
        }
    };
    Some(r)
}

fn parse_correction(text: &str) -> Option<i64> {
    let t = text.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let neg = t.starts_with('-');
    let body = t.trim_start_matches(['+', '-']);
    let digits: String = body.chars().filter(|c| c.is_ascii_digit()).collect();
    let colon = body.contains(':');
    let (h, m, s) = if colon {
        let mut it = body.split(':');
        let h: i64 = it.next()?.parse().ok()?;
        let m: i64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        let s: i64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        (h, m, s)
    } else {
        match digits.len() {
            1 | 2 => (digits.parse().ok()?, 0, 0),
            3 => (digits[..1].parse().ok()?, digits[1..].parse().ok()?, 0),
            4 => (digits[..2].parse().ok()?, digits[2..].parse().ok()?, 0),
            5 => (
                digits[..1].parse().ok()?,
                digits[1..3].parse().ok()?,
                digits[3..].parse().ok()?,
            ),
            _ => (
                digits[..2].parse().ok()?,
                digits[2..4].parse().ok()?,
                digits[4..6].parse().ok()?,
            ),
        }
    };
    let v = h * 3600 + m * 60 + s;
    Some(if neg { -v } else { v })
}

fn parse_tz(text: &str) -> Tz {
    let t = text.trim_matches(|c| c == '(' || c == ')');
    let upper = t.to_ascii_uppercase();
    let notfound = Tz {
        kind: 0,
        offset: 0,
        dst: false,
        abbr: String::new(),
        id: String::new(),
    };
    let first = t.chars().next().unwrap_or(' ');
    if first == '+' || first == '-' || upper.starts_with("GMT+") || upper.starts_with("GMT-") {
        return match parse_correction(t) {
            Some(off) => Tz {
                kind: 1,
                offset: off,
                dst: false,
                abbr: String::new(),
                id: String::new(),
            },
            None => notfound,
        };
    }
    if upper == "UTC" || upper == "ETC/UTC" || upper == "UCT" || upper == "ETC/GMT" {
        return Tz {
            kind: 3,
            offset: 0,
            dst: false,
            abbr: "UTC".into(),
            id: if upper == "UTC" {
                "UTC".into()
            } else {
                t.to_owned()
            },
        };
    }
    match zone_table(t) {
        Some((off, dst)) => Tz {
            kind: 2,
            offset: off,
            dst,
            abbr: upper,
            id: String::new(),
        },
        None => notfound,
    }
}

fn add_tz(p: &mut Parsed, pos: usize, text: &str) {
    if p.have_zone > 0 {
        if p.have_zone > 1 {
            p.errors.push((pos, "Double timezone specification".into()));
        } else {
            p.warnings
                .push((pos, "Double timezone specification".into()));
        }
        p.have_zone += 1;
        return;
    }
    p.have_zone += 1;
    let tz = parse_tz(text);
    if tz.kind == 0 {
        p.errors.push((
            pos,
            "The timezone could not be found in the database".into(),
        ));
    }
    p.tz = Some(tz);
}

/// The time zone that is part of a composite token (no double-zone checks).
fn set_tz_inline(p: &mut Parsed, pos: usize, text: &str) {
    let tz = parse_tz(text);
    if tz.kind == 0 {
        p.errors.push((
            pos,
            "The timezone could not be found in the database".into(),
        ));
        let kind = p.tz.as_ref().map_or(0, |t| t.kind);
        p.tz = Some(Tz {
            kind,
            offset: 0,
            dst: false,
            abbr: String::new(),
            id: String::new(),
        });
    } else {
        p.tz = Some(tz);
    }
}

fn daynr_from_weeknr(iy: i64, iw: i64, id: i64) -> i64 {
    let dow = day_of_week(iy, 1, 1);
    let day = 0 - if dow > 4 { dow - 7 } else { dow };
    day + (iw - 1) * 7 + id
}

fn apply(p: &mut Parsed, kind: R, c: &Captures, pos: usize) {
    match kind {
        R::Yesterday => {
            p.have_relative = true;
            p.unhave_time();
            p.rel.d = -1;
        }
        R::Now => {}
        R::Noon => {
            p.unhave_time();
            if p.have_time_fn(pos) {
                p.h = 12;
            }
        }
        R::Midnight => p.unhave_time(),
        R::Tomorrow => {
            p.have_relative = true;
            p.unhave_time();
            p.rel.d = 1;
        }
        R::Timestamp | R::TimestampMs => {
            p.have_relative = true;
            p.unhave_date();
            p.unhave_time();
            if p.have_zone > 0 {
                let msg = "Double timezone specification".to_owned();
                if p.have_zone > 1 {
                    p.errors.push((pos, msg));
                } else {
                    p.warnings.push((pos, msg));
                }
                p.have_zone += 1;
                return;
            }
            p.have_zone += 1;
            p.y = 1970;
            p.m = 1;
            p.d = 1;
            p.h = 0;
            p.i = 0;
            p.s = 0;
            p.us = 0;
            let n: i64 = cap(c, "n").and_then(|s| s.parse().ok()).unwrap_or(0);
            p.rel.s += n;
            if kind == R::TimestampMs {
                let f = cap(c, "f").unwrap_or("");
                let mut t = f.to_owned();
                while t.len() < 6 {
                    t.push('0');
                }
                let mut us: i64 = t.parse().unwrap_or(0);
                if cap(c, "n").unwrap_or("").starts_with('-') {
                    us = -us;
                }
                p.rel.us += us;
            }
            p.tz = Some(Tz {
                kind: 1,
                offset: 0,
                dst: false,
                abbr: String::new(),
                id: String::new(),
            });
        }
        R::FirstLast => {
            p.have_relative = true;
            p.rel.first_last_day_of = if cap(c, "w").unwrap().eq_ignore_ascii_case("first") {
                1
            } else {
                2
            };
        }
        R::WeekdayOf => {
            p.have_relative = true;
            p.rel.have_special = true;
            let (i, behavior) = relative_text(cap(c, "t").unwrap());
            let u = cap(c, "u").unwrap();
            if i > 0 {
                p.rel.special_type = 2;
                set_relative(p, i, 1, u, false);
            } else {
                p.rel.special_type = 3;
                set_relative(p, i, behavior, u, false);
            }
        }
        R::Time12 => {
            if !p.have_time_fn(pos) {
                return;
            }
            let mut h = cap_num(c, "h").unwrap_or(0);
            p.i = cap_num(c, "i").unwrap_or(0);
            p.s = cap_num(c, "s").unwrap_or(0);
            let pm = cap(c, "mer").unwrap().to_ascii_lowercase().starts_with('p');
            if h == 12 {
                if !pm {
                    h = 0;
                }
            } else if pm {
                h += 12;
            }
            p.h = h;
        }
        R::BackFront => {
            if !p.have_time_fn(pos) {
                return;
            }
            let mut h = cap_num(c, "h").unwrap_or(0);
            if cap(c, "w").unwrap().eq_ignore_ascii_case("back") {
                p.i = 15;
            } else {
                h -= 1;
                p.i = 45;
            }
            if let Some(mer) = cap(c, "mer") {
                let pm = mer.to_ascii_lowercase().starts_with('p');
                let raw = cap_num(c, "h").unwrap_or(0);
                if raw == 12 {
                    if !pm {
                        h -= 12;
                    }
                } else if pm {
                    h += 12;
                }
            }
            p.h = h;
        }
        R::Clf => {
            if !p.have_time_fn(pos) {
                return;
            }
            p.h = cap_num(c, "h").unwrap_or(0);
            p.i = cap_num(c, "i").unwrap_or(0);
            p.s = cap_num(c, "s").unwrap_or(0);
            if p.have_date_fn(pos) {
                p.d = cap_num(c, "d").unwrap_or(0);
                p.m = month_number(cap(c, "m").unwrap());
                p.y = cap_num(c, "y").unwrap_or(0);
            }
            add_tz(p, pos, cap(c, "tz").unwrap());
        }
        R::Time24 => {
            set_time(
                p,
                pos,
                cap_num(c, "h").unwrap_or(0),
                cap_num(c, "i"),
                cap_num(c, "s"),
                cap(c, "f"),
            );
        }
        R::GnuNoColon => {
            // a lone four digit number is a time first, then a year
            if !p.have_time {
                p.have_time = true;
                p.h = cap_num(c, "h").unwrap_or(0);
                p.i = cap_num(c, "i").unwrap_or(0);
                p.s = 0;
            } else {
                let t = format!("{}{}", cap(c, "h").unwrap(), cap(c, "i").unwrap());
                p.y = t.trim_start_matches('t').parse().unwrap_or(0);
            }
        }
        R::TimeTiny24 => {
            set_time(p, pos, cap_num(c, "h").unwrap_or(0), None, None, None);
        }
        R::IsoNoColon => {
            set_time(
                p,
                pos,
                cap_num(c, "h").unwrap_or(0),
                cap_num(c, "i"),
                cap_num(c, "s"),
                None,
            );
        }
        R::American => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.m = cap_num(c, "m").unwrap_or(0);
            p.d = cap_num(c, "d").unwrap_or(0);
            if let Some(y) = cap(c, "y") {
                p.y = process_year(leading_num(y), y.len());
            }
        }
        R::IsoDate4 | R::DateSlash | R::DateNoColon => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.y = cap_year(c).unwrap_or(0);
            p.m = cap_num(c, "m").unwrap_or(0);
            p.d = cap_num(c, "d").unwrap_or(0);
        }
        R::IsoDate2 | R::GnuShort | R::Pointed4 | R::Pointed2 | R::PgTextShort | R::PgTextRev => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.y = cap_year(c).unwrap_or(0);
            p.m = match kind {
                R::PgTextShort | R::PgTextRev => month_number(cap(c, "m").unwrap()),
                _ => cap_num(c, "m").unwrap_or(0),
            };
            p.d = cap_num(c, "d").unwrap_or(0);
        }
        R::GnuShorter => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.y = cap_year(c).unwrap_or(0);
            p.m = cap_num(c, "m").unwrap_or(0);
            p.d = 1;
        }
        R::DateFull | R::DateTextual => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.d = cap_num(c, "d").unwrap_or(0);
            p.m = month_number(cap(c, "m").unwrap());
            p.y = cap_year(c).unwrap_or(UNSET);
        }
        R::DateNoDay | R::DateNoDayRev => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.m = month_number(cap(c, "m").unwrap());
            p.y = cap_year(c).unwrap_or(0);
            p.d = 1;
        }
        R::DateNoYearRev => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.m = month_number(cap(c, "m").unwrap());
            p.d = cap_num(c, "d").unwrap_or(0);
        }
        R::DateShortTime => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.m = month_number(cap(c, "m").unwrap());
            p.d = cap_num(c, "d").unwrap_or(0);
            time24_from(p, pos, cap(c, "time").unwrap());
        }
        R::DateShortTimeTz => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.m = month_number(cap(c, "m").unwrap());
            p.d = cap_num(c, "d").unwrap_or(0);
            time24_from(p, pos, cap(c, "time").unwrap());
            set_tz_inline(p, pos, cap(c, "tz").unwrap());
        }
        R::DateShortTime12 => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.m = month_number(cap(c, "m").unwrap());
            p.d = cap_num(c, "d").unwrap_or(0);
            if !p.have_time_fn(pos) {
                return;
            }
            let mut h = cap_num(c, "h").unwrap_or(0);
            p.i = cap_num(c, "i").unwrap_or(0);
            p.s = cap_num(c, "s").unwrap_or(0);
            let pm = cap(c, "mer").unwrap().to_ascii_lowercase().starts_with('p');
            if h == 12 {
                if !pm {
                    h = 0;
                }
            } else if pm {
                h += 12;
            }
            p.h = h;
        }
        R::PgYDotD => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.y = cap_year(c).unwrap_or(0);
            p.m = 1;
            p.d = cap_num(c, "d").unwrap_or(0);
        }
        R::IsoWeek => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.have_relative = true;
            let y = cap_num(c, "y").unwrap_or(0);
            let w = cap_num(c, "w").unwrap_or(0);
            let d = cap_num(c, "d").unwrap_or(1);
            p.y = y;
            p.m = 1;
            p.d = 1;
            p.rel.d = daynr_from_weeknr(y, w, d);
        }
        R::Year4 => {
            p.y = cap_num(c, "y").unwrap_or(0);
        }
        R::Ago => {
            p.rel.y = -p.rel.y;
            p.rel.m = -p.rel.m;
            p.rel.d = -p.rel.d;
            p.rel.h = -p.rel.h;
            p.rel.i = -p.rel.i;
            p.rel.s = -p.rel.s;
            p.rel.us = -p.rel.us;
            p.rel.weekday = -p.rel.weekday;
            if p.rel.weekday == 0 {
                p.rel.weekday = -7;
            }
            if p.rel.have_special && p.rel.special_type == 1 {
                p.rel.special_amount = -p.rel.special_amount;
            }
        }
        R::Weekday => {
            p.have_relative = true;
            p.rel.have_weekday_relative = true;
            p.unhave_time();
            let u = cap(c, "u").unwrap();
            p.rel.weekday = if u.to_ascii_lowercase().starts_with("weekday") {
                1
            } else {
                weekday_number(u)
            };
            if p.rel.weekday_behavior != 2 {
                p.rel.weekday_behavior = 1;
            }
        }
        R::RelTextWeek => {
            p.have_relative = true;
            let (i, behavior) = relative_text(cap(c, "t").unwrap());
            set_relative(p, i, behavior, "week", false);
            p.rel.weekday_behavior = 2;
            if !p.rel.have_weekday_relative {
                p.rel.have_weekday_relative = true;
                p.rel.weekday = 1;
            }
        }
        R::RelText => {
            p.have_relative = true;
            let (i, behavior) = relative_text(cap(c, "t").unwrap());
            set_relative(p, i, behavior, cap(c, "u").unwrap(), false);
        }
        R::MonthOnly => {
            if !p.have_date_fn(pos) {
                return;
            }
            p.m = month_number(cap(c, "m").unwrap());
        }
        R::Tz => {
            let text = c.get(0).unwrap().as_str();
            add_tz(p, pos, text);
        }
        R::Relative => {
            p.have_relative = true;
            let n = cap(c, "n").unwrap();
            let neg = n.matches('-').count() % 2 == 1;
            let digits: String = n.chars().filter(|c| c.is_ascii_digit()).collect();
            let mut amount: i64 = digits.parse().unwrap_or(i64::MAX);
            if neg {
                amount = -amount;
            }
            set_relative(p, amount, 1, cap(c, "u").unwrap(), true);
        }
    }
}

/// Parses a date/time string like timelib's `timelib_strtotime()`.
pub(crate) fn parse(input: &str) -> Parsed {
    let mut p = Parsed::new();
    let text =
        input.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\0'));
    if input.is_empty() {
        p.errors.push((0, "Empty string".into()));
        return p;
    }
    let mut pos = 0;
    while pos < text.len() {
        let rest = &text[pos..];
        let ch = rest.chars().next().unwrap();
        if matches!(ch, ' ' | '.' | ',' | '\t' | '\n' | '\0') {
            pos += ch.len_utf8();
            continue;
        }
        let mut best: Option<(usize, R, Captures)> = None;
        for (kind, re) in rules().iter() {
            if let Some(c) = re.captures(rest) {
                let len = c.get(0).unwrap().end();
                if len > 0 && best.as_ref().is_none_or(|(l, _, _)| len > *l) {
                    best = Some((len, *kind, c));
                }
            }
        }
        match best {
            Some((len, kind, c)) => {
                apply(&mut p, kind, &c, pos);
                pos += len;
            }
            None => {
                p.errors.push((pos, "Unexpected character".into()));
                pos += ch.len_utf8();
            }
        }
    }
    let end = text.len() + 1;
    if p.have_time && !(0..=23).contains(&p.h)
        || p.have_time && !(0..=59).contains(&p.i)
        || p.have_time && !(0..=59).contains(&p.s)
    {
        p.warnings.push((end, "The parsed time was invalid".into()));
    }
    if p.have_date {
        let valid = (1..=12).contains(&p.m)
            && p.d >= 1
            && p.d <= days_in_month(if p.y == UNSET { 1 } else { p.y }, p.m);
        if !valid {
            p.warnings.push((end, "The parsed date was invalid".into()));
        }
    }
    p
}

// ---------------------------------------------------------------------------
// Resolution to a timestamp
// ---------------------------------------------------------------------------

struct Fields {
    y: i64,
    m: i64,
    d: i64,
    h: i64,
    i: i64,
    s: i64,
}

fn normalize(f: &mut Fields) {
    // seconds, minutes and hours carry into days; months into years
    let carry = |v: &mut i64, lo_unit: i64, hi: &mut i64| {
        *hi += floor_div(*v, lo_unit);
        *v = v.rem_euclid(lo_unit);
    };
    carry(&mut f.s, 60, &mut f.i);
    carry(&mut f.i, 60, &mut f.h);
    carry(&mut f.h, 24, &mut f.d);
    let m0 = f.m - 1;
    f.y += floor_div(m0, 12);
    f.m = m0.rem_euclid(12) + 1;
    let days = days_from_civil(f.y, f.m, 1) + f.d - 1;
    let (y, m, d) = civil_from_days(days);
    f.y = y;
    f.m = m;
    f.d = d;
}

fn adjust_for_weekday(f: &mut Fields, rel: &mut Rel) {
    let current_dow = day_of_week(f.y, f.m, f.d);
    if rel.weekday_behavior == 2 {
        if current_dow == 0 && rel.weekday != 0 {
            rel.weekday -= 7;
        }
        if rel.weekday == 0 && current_dow != 0 {
            rel.weekday = 7;
        }
        f.d -= current_dow;
        f.d += rel.weekday;
        return;
    }
    let mut difference = rel.weekday - current_dow;
    if (rel.d < 0 && difference < 0) || (rel.d >= 0 && difference <= -rel.weekday_behavior) {
        difference += 7;
    }
    if rel.weekday >= 0 {
        f.d += difference;
    } else {
        f.d -= 7 - (rel.weekday.abs() - current_dow);
    }
    rel.have_weekday_relative = false;
}

fn adjust_special_weekday(f: &mut Fields, count: i64) {
    let dow = day_of_week(f.y, f.m, f.d);
    f.d += (count / 5) * 7;
    let rem = count % 5;
    if count > 0 {
        if rem == 0 {
            if dow == 0 {
                f.d -= 2;
            } else if dow == 6 {
                f.d -= 1;
            }
        } else if dow == 6 {
            f.d += 1;
        } else if dow + rem > 5 {
            f.d += 2;
        }
    } else if rem == 0 {
        if dow == 6 {
            f.d += 2;
        } else if dow == 0 {
            f.d += 1;
        }
    } else if dow == 0 {
        f.d -= 1;
    } else if dow + rem < 1 {
        f.d -= 2;
    }
    f.d += rem;
}

/// The Unix timestamp for the parsed string, relative to `base` (UTC).
pub(crate) fn to_timestamp(p: &Parsed, base: i64) -> i64 {
    let days = floor_div(base, 86400);
    let secs = base.rem_euclid(86400);
    let (ny, nm, nd) = civil_from_days(days);
    let mut f = Fields {
        y: p.y,
        m: p.m,
        d: p.d,
        h: p.h,
        i: p.i,
        s: p.s,
    };
    if p.have_date && !p.have_time {
        f.h = 0;
        f.i = 0;
        f.s = 0;
    }
    if f.y == UNSET {
        f.y = ny;
    }
    if f.m == UNSET {
        f.m = nm;
    }
    if f.d == UNSET {
        f.d = nd;
    }
    if f.h == UNSET {
        f.h = secs / 3600;
    }
    if f.i == UNSET {
        f.i = secs % 3600 / 60;
    }
    if f.s == UNSET {
        f.s = secs % 60;
    }
    let mut rel = p.rel.clone();

    // do_adjust_special_early
    if rel.have_special {
        match rel.special_type {
            2 => {
                f.d = 1;
                f.m += rel.m;
                rel.m = 0;
            }
            3 => {
                f.d = 1;
                f.m += rel.m + 1;
                rel.m = 0;
            }
            _ => {}
        }
    }
    match rel.first_last_day_of {
        1 => f.d = 1,
        2 => {
            f.d = 0;
            f.m += 1;
        }
        _ => {}
    }
    normalize(&mut f);

    // do_adjust_relative
    if rel.have_weekday_relative {
        adjust_for_weekday(&mut f, &mut rel);
    }
    normalize(&mut f);
    if p.have_relative {
        f.s += rel.s;
        f.i += rel.i;
        f.h += rel.h;
        f.d += rel.d;
        f.m += rel.m;
        f.y += rel.y;
    }
    match rel.first_last_day_of {
        1 => f.d = 1,
        2 => {
            f.d = 0;
            f.m += 1;
        }
        _ => {}
    }
    normalize(&mut f);

    // do_adjust_special
    if rel.have_special && rel.special_type == 1 {
        adjust_special_weekday(&mut f, rel.special_amount);
    }
    normalize(&mut f);

    let mut ts = days_from_civil(f.y, f.m, f.d) as i128 * 86400
        + f.h as i128 * 3600
        + f.i as i128 * 60
        + f.s as i128;
    if let Some(tz) = &p.tz {
        ts -= tz.total_offset() as i128;
    }
    ts.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}
