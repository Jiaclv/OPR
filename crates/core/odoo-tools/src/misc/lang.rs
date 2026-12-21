//! Port of the string / localisation-formatting part of `odoo/tools/misc.py`:
//! `str2bool`, `human_size`, `remove_accents`, `posix_to_ldml`,
//! `babel_locale_parse`, `get_lang`, `formatLang`, `format_date`,
//! `parse_date`, `format_datetime`, `format_time`, `_format_time_ago`,
//! `format_decimalized_number`, `format_decimalized_amount`, `format_amount`,
//! `format_duration`, `named_to_positional_printf` (+ `_PrintfArgs`),
//! `html_escape`, and the module constants.
//!
//! Babel / ORM deviations:
//! - There is no embedded CLDR database in Rust. [`Locale`] keeps the only
//!   pieces `posix_to_ldml` needs (the `%x` / `%X` patterns of the locale,
//!   defaulting to the `en_US` ones), and [`LangInfo`] is the pure-data
//!   stand-in for a `res.lang` record: the functions that took
//!   `(env, lang_code)` in Python take the already-resolved `LangInfo` here
//!   (resolving it is the caller's job — `get_lang(env)` needs the ORM and is
//!   a `todo!()` call site).
//! - Formatting uses `chrono` on the POSIX/strftime patterns of the lang;
//!   explicit `date_format` / `dt_format` arguments are LDML patterns and go
//!   through the small LDML formatter implemented here (English month/day
//!   names). Babel renders locale-specific month names; that needs a CLDR
//!   data crate and is documented in the status file.
//! - Rounding uses a private [`float_round`] port of `tools/float_utils.py`;
//!   on integration it must be replaced by `float_utils::float_round`
//!   (unit tools-d).
//!
//! `get_lang(env, lang_code)` — see [`get_lang`].

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use regex::Regex;
use std::str::FromStr as _;
use unicode_normalization::UnicodeNormalization;

use odoo::prelude::*;

pub const DEFAULT_SERVER_DATE_FORMAT: &str = "%Y-%m-%d";
pub const DEFAULT_SERVER_TIME_FORMAT: &str = "%H:%M:%S";
/// `"%s %s" % (DEFAULT_SERVER_DATE_FORMAT, DEFAULT_SERVER_TIME_FORMAT)`
pub const DEFAULT_SERVER_DATETIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

/// `u'\N{NO-BREAK SPACE}'`
pub const NON_BREAKING_SPACE: char = '\u{00A0}';

/// `ROUNDING_UNIT_CHARS`
pub const ROUNDING_UNIT_CHARS: [(&str, char); 3] = [("thousands", 'k'), ("lakhs", 'L'), ("millions", 'M')];

/// Length of a date in server format (`len(date.today().strftime(...))`).
pub const DATE_LENGTH: usize = 10;

/// Python's strftime only supports the directives of the platform libc, so to
/// be cross-platform these directives are mapped to the C standard (1989)
/// ones. Used by `res_lang.py` (`_disallowed_datetime_patterns` and the
/// server-side format expansion).
pub const DATETIME_FORMATS_MAP: [(&str, &str); 24] = [
    ("%C", ""),               // century
    ("%D", "%m/%d/%Y"),       // modified %y->%Y
    ("%e", "%d"),
    ("%E", ""),               // special modifier
    ("%F", "%Y-%m-%d"),
    ("%g", "%Y"),             // modified %y->%Y
    ("%G", "%Y"),
    ("%h", "%b"),
    ("%k", "%H"),
    ("%l", "%I"),
    ("%n", "\n"),
    ("%O", ""),               // special modifier
    ("%P", "%p"),
    ("%R", "%H:%M"),
    ("%r", "%I:%M:%S %p"),
    ("%s", ""),               // num of seconds since epoch
    ("%T", "%H:%M:%S"),
    ("%t", " "),              // tab
    ("%u", " %w"),
    ("%V", "%W"),
    ("%y", "%Y"), // Even if %y works, it's ambiguous, so we should use %Y
    ("%+", "%Y-%m-%d %H:%M:%S"),
    // %z/%Z are stripped completely from format strings (see the Python
    // comments about pytz names and empty strftime replacements)
    ("%z", ""),
    ("%Z", ""),
];

/// The static mapping used by [`posix_to_ldml`].
pub const POSIX_TO_LDML: [(&str, &str); 19] = [
    ("a", "E"),
    ("A", "EEEE"),
    ("b", "MMM"),
    ("B", "MMMM"),
    ("d", "dd"),
    ("-d", "d"),
    ("H", "HH"),
    ("I", "hh"),
    ("j", "DDD"),
    ("m", "MM"),
    ("-m", "M"),
    ("M", "mm"),
    ("p", "a"),
    ("S", "ss"),
    ("U", "w"),
    ("w", "e"),
    ("W", "w"),
    ("y", "yy"),
    ("Y", "yyyy"),
];

/// The `str2bool` truthy tokens.
const TRUE_WORDS: [&str; 6] = ["y", "yes", "1", "true", "t", "on"];
/// The `str2bool` falsy tokens.
const FALSE_WORDS: [&str; 6] = ["n", "no", "0", "false", "f", "off"];

const MONTHS_FULL: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];
const MONTHS_ABBR: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS_FULL: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const WEEKDAYS_ABBR: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// `html_escape = markupsafe.escape`: escape a value for HTML output.
pub fn html_escape(value: &Value) -> String {
    value
        .to_string()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&#34;")
        .replace('\'', "&#39;")
}

/// Get the first lang object installed, by checking the parameter lang_code,
/// the context and then the company. If no lang is installed from those
/// variables, fallback on english or on the first lang installed in the
/// system.
///
/// Requires the ORM (`env['res.lang']`, `env.context`, `env.user`) and is a
/// `todo!()` call site: the ported callers pass the already-resolved
/// [`LangInfo`] instead.
pub fn get_lang(_env: &Value, _lang_code: Option<&str>) -> LangInfo {
    todo!("TODO(port): misc.py:1277 uses env['res.lang'] and env.user (unit odoo-orm)")
}

/// `babel.Locale.parse(lang_code)` stand-in: a locale reduced to what
/// `posix_to_ldml` uses (`%x` / `%X` patterns). Without an embedded CLDR
/// database, unknown locales get the `en_US` patterns (`MM/dd/yy`,
/// `HH:mm:ss`), the Python fallback (`Locale.default()` / `en_US`) included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locale {
    /// babel `Locale.language`, e.g. `"en"`.
    pub language: String,
    /// babel `Locale.territory`, e.g. `Some("US")`.
    pub territory: Option<String>,
    /// babel `locale.date_formats['short'].pattern`, used for `%x`.
    pub short_date_pattern: String,
    /// babel `locale.time_formats['medium'].pattern`, used for `%X`.
    pub medium_time_pattern: String,
}

impl Locale {
    /// The `en_US` locale (babel's default), with its CLDR patterns.
    pub fn en_us() -> Locale {
        Locale {
            language: "en".to_string(),
            territory: Some("US".to_string()),
            short_date_pattern: "MM/dd/yy".to_string(),
            medium_time_pattern: "HH:mm:ss".to_string(),
        }
    }
}

/// `@lru_cache def babel_locale_parse(lang_code=None) -> Locale`: parse a lang
/// code (`en_US`), falling back to the default locale (`en_US`) like Python
/// when the code is empty or unknown. (The Python result is cached with
/// `lru_cache`; here parsing is cheap.)
pub fn babel_locale_parse(lang_code: Option<&str>) -> Locale {
    if let Some(lang_code) = lang_code {
        let mut parts = lang_code.splitn(2, ['_', '-']);
        if let Some(language) = parts.next() {
            let territory = parts.next().map(str::to_string);
            if !language.is_empty() && language.chars().all(|c| c.is_ascii_alphabetic()) {
                let mut locale = Locale::en_us();
                locale.language = language.to_lowercase();
                locale.territory = territory.map(|t| t.to_uppercase());
                return locale;
            }
        }
    }
    // fallback on the default locale, `en_US` like Python's babel
    Locale::en_us()
}

/// Converts a posix/strftime pattern into an LDML date format pattern.
///
/// * `fmt`: non-extended C89/C90 strftime pattern
/// * `locale`: locale used for locale-specific conversions (`%x` and `%X`)
///
/// Returns the LDML pattern (an error where Python raises `KeyError` for an
/// unknown directive).
pub fn posix_to_ldml(fmt: &str, locale: &Locale) -> OdooResult<String> {
    let lookup = |key: &str| -> OdooResult<&'static str> {
        POSIX_TO_LDML
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
            .ok_or_else(|| OdooError::internal(format!("unknown strftime directive %{key}")))
    };
    let mut buf: Vec<String> = Vec::new();
    let mut pc = false;
    let mut minus = false;
    let mut quoted = String::new();

    for c in fmt.chars() {
        // LDML date format patterns use letters, so letters must be quoted
        if !pc && c.is_alphabetic() {
            if c == '\'' {
                quoted.push_str("''");
            } else {
                quoted.push(c);
            }
            continue;
        }
        if !quoted.is_empty() {
            buf.push("'".to_string());
            buf.push(std::mem::take(&mut quoted));
            buf.push("'".to_string());
        }

        if pc {
            if c == '%' {
                // escaped percent
                buf.push("%".to_string());
            } else if c == 'x' {
                // date format, short seems to match
                buf.push(locale.short_date_pattern.clone());
            } else if c == 'X' {
                // time format, seems to include seconds. short does not
                buf.push(locale.medium_time_pattern.clone());
            } else if c == '-' {
                minus = true;
                continue;
            } else {
                // look up format char in static mapping
                if minus {
                    buf.push(lookup(&format!("-{c}"))?.to_string());
                    minus = false;
                } else {
                    buf.push(lookup(&c.to_string())?.to_string());
                }
            }
            pc = false;
        } else if c == '%' {
            pc = true;
        } else {
            buf.push(c.to_string());
        }
    }

    // flush anything remaining in quoted buffer
    if !quoted.is_empty() {
        buf.push("'".to_string());
        buf.push(quoted);
        buf.push("'".to_string());
    }

    Ok(buf.join(""))
}

/// The rounding methods of `float_utils.py` / `formatLang`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundingMethod {
    /// Round to the closest number with ties going away from zero.
    HalfUp,
    /// Round to the closest number with ties going towards zero.
    HalfDown,
    /// Round to the closest number with ties going to the closest even
    /// number.
    HalfEven,
    /// Always round away from 0.
    Up,
    /// Always round towards 0.
    Down,
}

/// The subset of a `res.lang` record used by the formatting functions (the
/// Python functions take `env` + `lang_code` and browse `res.lang`; the Rust
/// callers resolve the record themselves — `get_lang` needs the ORM).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LangInfo {
    /// `res.lang.id` (used by the Python code to `browse` the record).
    pub id: i64,
    /// `res.lang.code`, e.g. `"en_US"`.
    pub code: String,
    /// `res.lang.date_format` (POSIX/strftime), e.g. `"%B %e, %Y"`.
    pub date_format: String,
    /// `res.lang.time_format` (POSIX/strftime), e.g. `"%H:%M:%S"`.
    pub time_format: String,
    /// `res.lang.decimal_point`, e.g. `"."`.
    pub decimal_point: String,
    /// `res.lang.thousands_sep`, e.g. `","`.
    pub thousands_sep: String,
    /// `res.lang.grouping`, the Python literal of the grouping list, e.g.
    /// `"[3, 0]"`.
    pub grouping: String,
}

impl LangInfo {
    /// The `en_US` data as installed by default (`res.lang` field defaults:
    /// `date_format='%m/%d/%Y'`, `time_format='%H:%M:%S'`).
    pub fn default_en_us() -> LangInfo {
        LangInfo {
            id: 1,
            code: "en_US".to_string(),
            date_format: "%m/%d/%Y".to_string(),
            time_format: "%H:%M:%S".to_string(),
            decimal_point: ".".to_string(),
            thousands_sep: ",".to_string(),
            grouping: "[3, 0]".to_string(),
        }
    }
}

/// The subset of a `res.currency` record used by the formatting functions
/// (the Python functions take the currency record; the callers resolve it).
#[derive(Debug, Clone, PartialEq)]
pub struct CurrencyInfo {
    /// `currency.symbol` (may be empty/falsy).
    pub symbol: Option<String>,
    /// `currency.position`: `"before"` or `"after"`.
    pub position: String,
    /// `currency.decimal_places`.
    pub decimal_places: i32,
}

impl CurrencyInfo {
    /// `currency.round(amount)`: `float_round(amount,
    /// precision_digits=decimal_places, rounding_method='HALF-UP')`.
    pub fn round(&self, amount: f64) -> f64 {
        float_round(amount, self.decimal_places, RoundingMethod::HalfUp)
    }
}

// ------------------------------------------------------------------
// float_round — private port of tools/float_utils.py (unit tools-d);
// integration must switch to `float_utils::float_round`.
// ------------------------------------------------------------------

/// `round(f)` shim of float_utils (Python 2 semantics: round-half-even on
/// floats, keeps the sign of zero).
fn py_round(f: f64) -> f64 {
    let roundf = round_half_even(f);
    if round_half_even(f + 1.0) - roundf != 1.0 {
        f + 0.5f64.copysign(f)
    } else {
        roundf.copysign(f)
    }
}

/// Python 3 `round()` on floats: half to even.
fn round_half_even(f: f64) -> f64 {
    let r = f.round();
    if (f - f.trunc()).abs() == 0.5 && r % 2.0 != 0.0 {
        r - f.signum()
    } else {
        r
    }
}

/// `_INVERTDICT` of float_utils: exact inverses of the common decimal
/// rounding factors.
const INVERT_DICT: [(f64, f64); 30] = [
    (1e-1, 1e1), (1e-2, 1e2), (1e-3, 1e3), (1e-4, 1e4), (1e-5, 1e5),
    (1e-6, 1e6), (1e-7, 1e7), (1e-8, 1e8), (1e-9, 1e9), (1e-10, 1e10),
    (2e-1, 5e0), (2e-2, 5e1), (2e-3, 5e2), (2e-4, 5e3), (2e-5, 5e4),
    (2e-6, 5e5), (2e-7, 5e6), (2e-8, 5e7), (2e-9, 5e8), (2e-10, 5e9),
    (5e-1, 2e0), (5e-2, 2e1), (5e-3, 2e2), (5e-4, 2e3), (5e-5, 2e4),
    (5e-6, 2e5), (5e-7, 2e6), (5e-8, 2e7), (5e-9, 2e8), (5e-10, 2e9),
];

/// `float_invert` of float_utils: invert a floating point number with
/// increased accuracy.
fn float_invert(value: f64) -> f64 {
    for (k, v) in INVERT_DICT {
        if k == value {
            return v;
        }
    }
    // coefficient, exponent = f'{value:.15e}'.split('e')
    let formatted = format!("{value:.15e}");
    let (coefficient, exponent) = formatted.split_once('e').expect("float format has an exponent");
    // invert exponent by changing sign, and coefficient by dividing by its
    // square
    let coefficient: f64 = coefficient.parse().unwrap_or(value);
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let result: f64 = format!("{coefficient}e{}", -exponent).parse().unwrap_or(value);
    result / (coefficient * coefficient)
}

/// `float_round(value, precision_digits, rounding_method)` of
/// `tools/float_utils.py`: return `value` rounded to `precision_digits`
/// decimal digits, minimizing IEEE-754 floating point representation errors,
/// and applying the tie-breaking rule selected with `rounding_method`, by
/// default HALF-UP (away from zero).
///
/// PRIVATE LOCAL COPY: integration must use `float_utils::float_round`
/// (unit tools-d) — see the status file, "For the integrator".
fn float_round(value: f64, precision_digits: i32, rounding_method: RoundingMethod) -> f64 {
    let rounding_factor = 10f64.powi(-precision_digits);
    if rounding_factor == 0.0 || value == 0.0 {
        return 0.0;
    }

    // NORMALIZE - ROUND - DENORMALIZE
    // In order to easily support rounding to arbitrary 'steps' (e.g. coin
    // values), we normalize the value before rounding it as an integer, and
    // de-normalize after rounding: e.g. float_round(1.3, precision_rounding=.5) == 1.5
    // (normalize = /factor, denormalize = *factor)
    let mut factor = rounding_factor;
    let mut swapped = false;

    // inverting small rounding factors reduces rounding errors
    if rounding_factor < 1.0 {
        factor = float_invert(rounding_factor);
        // normalize, denormalize = denormalize, normalize
        swapped = true;
    }

    let normalized_value = if swapped { value * factor } else { value / factor };

    // Due to IEEE-754 float/double representation limits, the approximation
    // of the real value may be slightly below the tie limit, resulting in an
    // error of 1 ulp after rounding (e.g. 2.675 == 2.6749999999999998). Add a
    // very small epsilon, scaled to the magnitude of the value, to tip the
    // tie-break in the right direction.
    let epsilon_magnitude = normalized_value.abs().log2();
    let epsilon = 2f64.powf(epsilon_magnitude - 50.0);

    let result = match rounding_method {
        RoundingMethod::HalfUp => py_round(normalized_value + epsilon.copysign(normalized_value)),
        RoundingMethod::HalfEven => {
            let integral = normalized_value.floor();
            let remainder = (normalized_value - integral).abs();
            let is_half = (0.5 - remainder).abs() < epsilon;
            // if is_half & integral is odd, add odd bit to make it even
            if is_half {
                integral + (integral as i64 & 1) as f64
            } else {
                py_round(normalized_value)
            }
        }
        RoundingMethod::HalfDown => py_round(normalized_value - epsilon.copysign(normalized_value)),
        RoundingMethod::Up => (normalized_value + (1.0 - epsilon).copysign(normalized_value)).trunc(),
        RoundingMethod::Down => (normalized_value + epsilon.copysign(normalized_value)).trunc(),
    };

    if swapped {
        result / factor
    } else {
        result * factor
    }
}

/// `str2bool(s, default=None)`: interpret `s` as a boolean
/// (`0`/`1`/`yes`/`no`/`true`/`false`/`on`/`off`).
///
/// `s` may be a `Value::Bool` (allowed because it is used for `get_param`) or
/// a string; other types warn (Python: `DeprecationWarning`) and use the
/// default, raising (`ValueError` → `OdooError`) when there is none.
pub fn str2bool(s: &Value, default: Option<bool>) -> OdooResult<bool> {
    // allow this (for now?) because it's used for get_param
    if let Value::Bool(b) = s {
        return Ok(*b);
    }
    let Some(text) = s.as_str() else {
        log::warn!("Passed a non-str to `str2bool`: {s}");
        return match default {
            Some(default) => Ok(default),
            None => Err(OdooError::internal("Use 0/1/yes/no/true/false/on/off")),
        };
    };

    let lowered = text.to_lowercase();
    if TRUE_WORDS.contains(&lowered.as_str()) {
        return Ok(true);
    }
    if FALSE_WORDS.contains(&lowered.as_str()) {
        return Ok(false);
    }
    match default {
        Some(default) => Ok(default),
        None => Err(OdooError::internal("Use 0/1/yes/no/true/false/on/off")),
    }
}

/// `human_size(sz)`: return the size in a human readable format.
/// (`False` for falsy sizes becomes `None`.)
pub fn human_size(sz: f64) -> Option<String> {
    if sz == 0.0 {
        return None;
    }
    let units = ["bytes", "Kb", "Mb", "Gb", "Tb"];
    let mut s = sz;
    let mut i = 0usize;
    while round2(s) >= 1024.0 && i < units.len() - 1 {
        s /= 1024.0;
        i += 1;
    }
    Some(format!("{s:.2} {}", units[i]))
}

/// `human_size(len(sz))` string branch: the size of the string's content.
pub fn human_size_of_str(sz: &str) -> Option<String> {
    human_size(sz.chars().count() as f64)
}

fn round2(x: f64) -> f64 {
    round_half_even(x * 100.0) / 100.0
}

/// Suboptimal-but-better-than-nothing way to replace accented latin letters
/// by an ASCII equivalent. Will obviously change the meaning of input_str and
/// work only for some cases.
///
/// NFKD-normalizes then drops the combining marks; the combining-mark ranges
/// covered here are the main Unicode combining blocks (0300-036F, 1AB0-1AFF,
/// 1DC0-1DFF, 20D0-20F0, FE20-FE2F), which is what `unicodedata.combining`
/// returns nonzero for in practice on the inputs Odoo feeds this.
pub fn remove_accents(input_str: &str) -> String {
    if input_str.is_empty() {
        return input_str.to_string();
    }
    input_str
        .nfkd()
        .filter(|c| {
            !matches!(
                c,
                '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
                | '\u{20D0}'..='\u{20F0}' | '\u{FE20}'..='\u{FE2F}'
            )
        })
        .collect()
}

/// The `babel.dates.format_date`-style LDML pattern formatter (English
/// month/day names; babel has per-locale CLDR names). Supports the tokens
/// POSIX_TO_LDML can produce plus `a`, `h`, `S`, `D`, `w` and quoted
/// literals.
pub fn format_ldml_datetime(dt: NaiveDateTime, pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    let mut in_literal = false;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            // quoted literal; '' is an escaped quote, inside or outside
            if chars.get(i + 1) == Some(&'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            in_literal = !in_literal;
            i += 1;
            continue;
        }
        if in_literal {
            out.push(c);
            i += 1;
            continue;
        }
        if c.is_alphabetic() {
            let mut n = 0usize;
            while i + n < chars.len() && chars[i + n] == c {
                n += 1;
            }
            i += n;
            out.push_str(&ldml_token(dt, c, n));
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

fn ldml_token(dt: NaiveDateTime, c: char, n: usize) -> String {
    match c {
        'y' => match n {
            2 => format!("{:02}", dt.year().rem_euclid(100)),
            _ => dt.year().to_string(),
        },
        'M' => match n {
            1 => dt.month().to_string(),
            2 => format!("{:02}", dt.month()),
            3 => MONTHS_ABBR[dt.month0() as usize].to_string(),
            4 => MONTHS_FULL[dt.month0() as usize].to_string(),
            5 => MONTHS_FULL[dt.month0() as usize].chars().next().map(String::from).unwrap_or_default(),
            _ => MONTHS_FULL[dt.month0() as usize].to_string(),
        },
        'd' => match n {
            1 => dt.day().to_string(),
            _ => format!("{:02}", dt.day()),
        },
        'E' => {
            let weekday = dt.weekday().num_days_from_monday() as usize;
            if n >= 4 {
                WEEKDAYS_FULL[weekday].to_string()
            } else {
                WEEKDAYS_ABBR[weekday].to_string()
            }
        }
        'a' => {
            if dt.hour() < 12 {
                "AM".to_string()
            } else {
                "PM".to_string()
            }
        }
        'h' => {
            let (_, hour12) = dt.hour12();
            match n {
                1 => hour12.to_string(),
                _ => format!("{hour12:02}"),
            }
        }
        'H' => match n {
            1 => dt.hour().to_string(),
            _ => format!("{:02}", dt.hour()),
        },
        'm' => match n {
            1 => dt.minute().to_string(),
            _ => format!("{:02}", dt.minute()),
        },
        's' => match n {
            1 => dt.second().to_string(),
            _ => format!("{:02}", dt.second()),
        },
        'S' => {
            let width = n.max(1).min(6);
            let micros = format!("{:06}", dt.nanosecond() / 1_000);
            micros[..width].to_string()
        }
        'D' => format!("{:0width$}", dt.ordinal(), width = n.max(1)),
        'w' => {
            // week of year (Sunday-based, like %U)
            let sunday = dt.weekday().num_days_from_sunday() as i32;
            format!("{:02}", (dt.ordinal() as i32 + 6 - sunday) / 7)
        }
        // timezone tokens have no meaning on a naive datetime
        'z' | 'Z' => String::new(),
        other => other.to_string(),
    }
}

/// Parse `s` as a datetime according to a POSIX/strftime pattern (numeric
/// directives and English month names only — the subset `res.lang` formats
/// use). This is the chrono/strftime stand-in for `babel.dates.parse_date`.
fn parse_strftime(s: &str, fmt: &str) -> Option<NaiveDateTime> {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Directive {
        Year4,
        Year2,
        MonthNum,
        DayNum,
        Hour,
        Minute,
        Second,
        MonthName,
        MonthAbbr,
    }
    let mut pattern = String::from("^");
    let mut directives: Vec<Directive> = Vec::new();
    let mut chars = fmt.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            pattern.push_str(&regex::escape(&c.to_string()));
            continue;
        }
        match chars.next() {
            Some('Y') => {
                pattern.push_str(r"(\d{4})");
                directives.push(Directive::Year4);
            }
            Some('y') => {
                pattern.push_str(r"(\d{2})");
                directives.push(Directive::Year2);
            }
            Some('m') => {
                pattern.push_str(r"(\d{1,2})");
                directives.push(Directive::MonthNum);
            }
            Some('d') | Some('e') => {
                pattern.push_str(r"\s?(\d{1,2})");
                directives.push(Directive::DayNum);
            }
            Some('H') => {
                pattern.push_str(r"(\d{1,2})");
                directives.push(Directive::Hour);
            }
            Some('M') => {
                pattern.push_str(r"(\d{1,2})");
                directives.push(Directive::Minute);
            }
            Some('S') => {
                pattern.push_str(r"(\d{1,2})");
                directives.push(Directive::Second);
            }
            Some('B') => {
                let names = MONTHS_FULL.iter().map(|m| regex::escape(m)).collect::<Vec<_>>().join("|");
                pattern.push_str(&format!("({names})"));
                directives.push(Directive::MonthName);
            }
            Some('b') => {
                let names = MONTHS_ABBR.iter().map(|m| regex::escape(m)).collect::<Vec<_>>().join("|");
                pattern.push_str(&format!("({names})"));
                directives.push(Directive::MonthAbbr);
            }
            Some(other) => pattern.push_str(&regex::escape(&format!("%{other}"))),
            None => pattern.push('%'),
        }
    }
    pattern.push('$');
    let re = Regex::new(&pattern).ok()?;
    let caps = re.captures(s.trim())?;

    let mut year: i32 = 1900; // Python strptime default
    let mut month: u32 = 1;
    let mut day: u32 = 1;
    let mut hour: u32 = 0;
    let mut minute: u32 = 0;
    let mut second: u32 = 0;
    for (index, directive) in directives.iter().enumerate() {
        let value = caps.get(index + 1)?.as_str();
        match directive {
            Directive::Year4 => year = value.parse().ok()?,
            Directive::Year2 => {
                let yy: i32 = value.parse().ok()?;
                // POSIX: 69-99 → 1969-1999, 00-68 → 2000-2068
                year = if yy >= 69 { 1900 + yy } else { 2000 + yy };
            }
            Directive::MonthNum => month = value.parse().ok()?,
            Directive::DayNum => day = value.parse().ok()?,
            Directive::Hour => hour = value.parse().ok()?,
            Directive::Minute => minute = value.parse().ok()?,
            Directive::Second => second = value.parse().ok()?,
            Directive::MonthName | Directive::MonthAbbr => {
                let list = match directive {
                    Directive::MonthName => &MONTHS_FULL,
                    _ => &MONTHS_ABBR,
                };
                month = list.iter().position(|m| m.eq_ignore_ascii_case(value))? as u32 + 1;
            }
        }
    }
    NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, minute, second)
}

/// Formats the date in a given format (Python: `format_date(env, value,
/// lang_code=None, date_format=False)`; the `LangInfo` is the resolved lang).
///
/// * `value`: the date to format (date, datetime or server-format string).
/// * `lang`: the resolved lang (`get_lang(env, lang_code)`).
/// * `date_format`: the format of the date (LDML format); when empty, the
///   default format of the lang (POSIX, formatted with chrono) is used.
///
/// Strings longer than the server date format are datetimes; the Python
/// version converts them to the user's timezone
/// (`Datetime.context_timestamp`), which needs the env — here the UTC value
/// is used as is.
pub fn format_date(value: &Value, lang: &LangInfo, date_format: Option<&str>) -> OdooResult<String> {
    if !value.is_truthy() {
        return Ok(String::new());
    }
    let date: NaiveDate = match value {
        Value::Date(d) => *d,
        Value::Datetime(dt) => dt.date(),
        Value::Str(text) => {
            if text.len() < DATE_LENGTH {
                return Ok(String::new());
            }
            if text.len() > DATE_LENGTH {
                // a datetime string (converted to the user's timezone in
                // Python; UTC here)
                odoo::value::parse_datetime(text).map(|dt| dt.date()).ok_or_else(|| {
                    OdooError::internal(format!("Invalid datetime string '{text}' passed to format_date"))
                })?
            } else {
                odoo::value::parse_date(text).ok_or_else(|| {
                    OdooError::internal(format!("Invalid date string '{text}' passed to format_date"))
                })?
            }
        }
        other => return Err(OdooError::internal(format!("Unexpected value {other} passed to format_date"))),
    };
    Ok(match date_format.filter(|f| !f.is_empty()) {
        Some(date_format) => format_ldml_datetime(date.and_hms_opt(0, 0, 0).expect("midnight"), date_format),
        None => date.format(&lang.date_format).to_string(),
    })
}

/// Parse the date from a given format. If it is not a valid format for the
/// localization, return the original string (Python: `parse_date(env, value,
/// lang_code=None)`; the `LangInfo` is the resolved lang).
///
/// Without babel's CLDR patterns, this parses server-format / ISO dates and
/// the lang's POSIX date format (numeric directives and English month names).
pub fn parse_date(value: &str, lang: &LangInfo) -> Value {
    if let Some(date) = odoo::value::parse_date(value) {
        return Value::Date(date);
    }
    if let Some(datetime) = parse_strftime(value, &lang.date_format) {
        return Value::Date(datetime.date());
    }
    Value::from(value)
}

/// Formats the datetime in a given format (Python: `format_datetime(env,
/// value, tz=False, dt_format='medium', lang_code=None)`; the `LangInfo` is
/// the resolved lang and `tz` the timezone name, defaulting to `"UTC"` where
/// Python used `env.user.tz`).
///
/// * `value`: naive datetime (UTC) to format, in string or datetime form.
/// * `dt_format`: `"medium"`, or `"short"` to use res.lang format with or
///   without the seconds. Or a custom date/time pattern compatible with the
///   `babel` lib (LDML).
pub fn format_datetime(
    value: &Value,
    tz: Option<&str>,
    dt_format: &str,
    lang: &LangInfo,
) -> OdooResult<String> {
    if !value.is_truthy() {
        return Ok(String::new());
    }
    let timestamp: NaiveDateTime = match value {
        Value::Datetime(dt) => *dt,
        Value::Str(text) => odoo::value::parse_datetime(text)
            .ok_or_else(|| OdooError::internal(format!("Invalid datetime string '{text}' passed to format_datetime")))?,
        other => return Err(OdooError::internal(format!("Unexpected value {other} passed to format_datetime"))),
    };

    let tz_name = tz.filter(|t| !t.is_empty()).unwrap_or("UTC");
    let utc_datetime = chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(timestamp, chrono::Utc);
    let localized_datetime = match chrono_tz::Tz::from_str(tz_name) {
        Ok(context_tz) => utc_datetime.with_timezone(&context_tz).naive_local(),
        Err(_) => timestamp, // like Python's `except Exception: localized = utc`
    };

    let locale = babel_locale_parse(Some(&lang.code));
    let pattern = match dt_format {
        "" | "medium" => format!(
            "{} {}",
            posix_to_ldml(&lang.date_format, &locale)?,
            posix_to_ldml(&lang.time_format, &locale)?
        ),
        "short" => format!(
            "{} {}",
            posix_to_ldml(&lang.date_format, &locale)?,
            posix_to_ldml(&lang.time_format.replace(":%S", ""), &locale)?
        ),
        custom => custom.to_string(),
    };
    // Babel allows to format datetime in a specific language without changing
    // locale: month 1 = January in English, janvier in French (English names
    // here — no embedded CLDR).
    Ok(format_ldml_datetime(localized_datetime, &pattern))
}

/// Format the given time (hour, minute and second) with the current user
/// preference (language, format, ...) (Python: `format_time(env, value,
/// tz=False, time_format='medium', lang_code=None)`).
///
/// * `value`: a datetime (naive UTC, string or value), whose time part is
///   localized in `tz` (default `"UTC"`; Python used `env.user.tz`).
/// * `time_format`: `"medium"`, `"short"`, or a custom LDML pattern.
pub fn format_time(
    value: &Value,
    tz: Option<&str>,
    time_format: &str,
    lang: &LangInfo,
) -> OdooResult<String> {
    if !value.is_truthy() {
        return Ok(String::new());
    }
    let timestamp: NaiveDateTime = match value {
        Value::Datetime(dt) => *dt,
        Value::Str(text) => odoo::value::parse_datetime(text)
            .ok_or_else(|| OdooError::internal(format!("Invalid datetime string '{text}' passed to format_time")))?,
        other => return Err(OdooError::internal(format!("Unexpected value {other} passed to format_time"))),
    };
    let tz_name = tz.filter(|t| !t.is_empty()).unwrap_or("UTC");
    let utc_datetime = chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(timestamp, chrono::Utc);
    let localized_time = match chrono_tz::Tz::from_str(tz_name) {
        Ok(context_tz) => utc_datetime.with_timezone(&context_tz).naive_local(),
        Err(_) => timestamp,
    };

    let locale = babel_locale_parse(Some(&lang.code));
    let pattern = match time_format {
        "" | "medium" => posix_to_ldml(&lang.time_format, &locale)?,
        "short" => posix_to_ldml(&lang.time_format.replace(":%S", ""), &locale)?,
        custom => custom.to_string(),
    };
    Ok(format_ldml_datetime(localized_time, &pattern))
}

/// `_format_time_ago(env, time_delta, lang_code=None, add_direction=True)`:
/// approximate `babel.dates.format_timedelta(-time_delta,
/// add_direction=add_direction)` in English (the env-based `lang_code`
/// resolution is the caller's job; per-locale wording needs CLDR data).
pub fn _format_time_ago(time_delta: TimeDelta, add_direction: bool) -> String {
    let seconds = -time_delta.total_seconds();
    let days = seconds / 86400.0;
    let unit: (&str, f64) = if days.abs() >= 365.0 {
        ("year", days / 365.0)
    } else if days.abs() >= 30.0 {
        ("month", days / 30.0)
    } else if days.abs() >= 7.0 {
        ("week", days / 7.0)
    } else if days.abs() >= 1.0 {
        ("day", days)
    } else if seconds.abs() >= 3600.0 {
        ("hour", seconds / 3600.0)
    } else if seconds.abs() >= 60.0 {
        ("minute", seconds / 60.0)
    } else {
        ("second", seconds)
    };
    let value = round_half_even(unit.1.abs()) as i64;
    let plural = if value == 1 { "" } else { "s" };
    let span = format!("{value} {}{plural}", unit.0);
    if add_direction {
        if seconds < 0.0 {
            format!("{span} ago")
        } else {
            format!("in {span}")
        }
    } else {
        span
    }
}

/// Python `%g` (default precision 6, trailing zeros stripped) for the
/// non-exponent range used by `format_decimalized_number`.
fn py_format_g(x: f64) -> String {
    if x == 0.0 {
        return "0".to_string();
    }
    let exponent = x.abs().log10().floor();
    let s = if !(-4.0..6.0).contains(&exponent) {
        // scientific notation, 6 significant digits, Python exponent shape
        let s = format!("{x:.5e}"); // e.g. "1.23450e6"
        let (mantissa, exp) = s.split_once('e').expect("e format");
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        let exp: i32 = exp.parse().unwrap_or(0);
        format!("{mantissa}e{exp:+03}")
    } else {
        let decimals = (5 - exponent as i32).max(0) as usize;
        format!("{x:.decimals$}").trim_end_matches('0').trim_end_matches('.').to_string()
    };
    if s == "-0" {
        "0".to_string()
    } else {
        s
    }
}

/// `round(number, ndigits)` on floats (half to even).
fn py_round_ndigits(x: f64, ndigits: i32) -> f64 {
    let factor = 10f64.powi(ndigits);
    round_half_even(x * factor) / factor
}

/// Format a number to display to nearest metrics unit next to it.
///
/// Do not display digits if all visible digits are null. Do not display
/// units higher than "Tera" because most people don't know what a "Yotta"
/// is.
///
/// ```text
/// format_decimalized_number(123_456.789, 1) == "123.5k"
/// format_decimalized_number(123_000.789, 1) == "123k"
/// format_decimalized_number(-123_456.789, 1) == "-123.5k"
/// format_decimalized_number(0.789, 1) == "0.8"
/// ```
pub fn format_decimalized_number(mut number: f64, decimal: i32) -> String {
    for unit in ["", "k", "M", "G"] {
        if number.abs() < 1000.0 {
            return format!("{}{}", py_format_g(py_round_ndigits(number, decimal)), unit);
        }
        number /= 1000.0;
    }
    format!("{}T", py_format_g(py_round_ndigits(number, decimal)))
}

/// Format an amount to display the currency and also display the metric unit
/// of the amount (Python: `format_decimalized_amount(amount, currency=None)`).
///
/// ```text
/// // usd: symbol "$", position "before"
/// format_decimalized_amount(123_456.789, Some(&usd)) == "$123.5k"
/// ```
pub fn format_decimalized_amount(amount: f64, currency: Option<&CurrencyInfo>) -> String {
    let formatted_amount = format_decimalized_number(amount, 1);

    match currency {
        None => formatted_amount,
        Some(currency) if currency.position == "before" => {
            format!("{}{}", currency.symbol.as_deref().unwrap_or(""), formatted_amount)
        }
        Some(currency) => format!("{} {}", formatted_amount, currency.symbol.as_deref().unwrap_or("")),
    }
}

/// This function will format a number `value` to the appropriate format of
/// the language used (Python: `formatLang(env, value, digits=2,
/// grouping=True, dp=None, currency_obj=None, rounding_method='HALF-EVEN',
/// rounding_unit='decimals')`; the `LangInfo` is the resolved lang).
///
/// * `dp`: the value of the `decimal.precision` record named `dp` in Python —
///   the caller fetches it (`env['decimal.precision'].precision_get(dp)`).
///   Overrides `digits` and `currency` precision.
/// * `currency_obj`: overrides `digits` precision (uses
///   `currency.decimal_places`).
/// * `rounding_method`: `'HALF-UP'`, `'HALF-DOWN'`, `'HALF-EVEN'`, `'UP'` or
///   `'DOWN'`.
/// * `rounding_unit`: `'decimals'`, `'units'`, `'thousands'`, `'lakhs'` or
///   `'millions'`.
///
/// The empty-string `value` of the Python version is not representable; the
/// callers check it themselves.
pub fn format_lang(
    lang: &LangInfo,
    value: f64,
    digits: i32,
    grouping: bool,
    dp: Option<i64>,
    currency: Option<&CurrencyInfo>,
    rounding_method: RoundingMethod,
    rounding_unit: &str,
) -> OdooResult<String> {
    let mut digits = digits;
    if rounding_unit == "decimals" {
        if let Some(dp) = dp {
            digits = dp as i32;
        } else if let Some(currency) = currency {
            digits = currency.decimal_places;
        }
    } else {
        digits = 0;
    }

    let rounding_unit_mapping: HashMap<&str, f64> = HashMap::from([
        ("decimals", 1.0),
        ("thousands", 1e3),
        ("lakhs", 1e5),
        ("millions", 1e6),
        ("units", 1.0),
    ]);
    let factor = rounding_unit_mapping
        .get(rounding_unit)
        .ok_or_else(|| OdooError::internal(format!("Unknown rounding unit '{rounding_unit}'")))?;
    let value = value / factor;

    let rounded_value = float_round(value, digits, rounding_method);
    let formatted_value = lang_format(lang, &format!("%.{digits}f"), rounded_value, grouping)?;

    let unit_char = ROUNDING_UNIT_CHARS.iter().find(|(unit, _)| *unit == rounding_unit).map(|(_, c)| *c);
    let formatted_value = match unit_char {
        Some(unit_char) => format!("{formatted_value}{unit_char}"),
        None => formatted_value,
    };

    if let Some(currency) = currency {
        if currency.symbol.as_deref().map_or(false, |s| !s.is_empty()) {
            let symbol = currency.symbol.as_deref().unwrap_or("");
            return if currency.position == "after" {
                Ok(format!("{formatted_value}{NON_BREAKING_SPACE}{symbol}"))
            } else {
                Ok(format!("{symbol}{NON_BREAKING_SPACE}{formatted_value}"))
            };
        }
    }

    Ok(formatted_value)
}

/// Format a float: used to display integral or fractional values as
/// human-readable time spans (e.g. 1.5 as "01:30").
pub fn format_duration(value: f64) -> String {
    let total_minutes = value.abs() * 60.0;
    let mut hours = (total_minutes / 60.0).floor() as i64;
    let mut minutes = round_half_even(total_minutes % 60.0) as i64;
    if minutes == 60 {
        minutes = 0;
        hours += 1;
    }
    if value < 0.0 {
        format!("-{hours:02}:{minutes:02}")
    } else {
        format!("{hours:02}:{minutes:02}")
    }
}

/// `format_amount(env, amount, currency, lang_code=None, trailing_zeroes=True)`:
/// format an amount with the currency symbol; the `LangInfo` is the resolved
/// lang.
pub fn format_amount(lang: &LangInfo, amount: f64, currency: &CurrencyInfo, trailing_zeroes: bool) -> OdooResult<String> {
    let fmt = format!("%.{}f", currency.decimal_places);
    let formatted_amount = lang_format(lang, &fmt, currency.round(amount), true)?
        .replace(' ', &NON_BREAKING_SPACE.to_string())
        .replace('-', &format!("-\u{FEFF}")); // NO-BREAK SPACE, ZERO WIDTH NO-BREAK SPACE

    let formatted_amount = if !trailing_zeroes && currency.decimal_places != 0 {
        let re = Regex::new(&format!(r"{}?0+$", regex::escape(&lang.decimal_point)))
            .map_err(|e| OdooError::internal(format!("bad regex: {e}")))?;
        re.replace(&formatted_amount, "").to_string()
    } else {
        formatted_amount
    };

    let symbol = currency.symbol.as_deref().unwrap_or("");
    let (pre, post) = if currency.position == "before" {
        (format!("{symbol}{NON_BREAKING_SPACE}"), String::new())
    } else {
        (String::new(), format!("{NON_BREAKING_SPACE}{symbol}"))
    };

    Ok(format!("{pre}{formatted_amount}{post}"))
}

/// Helper object to turn a named printf-style format string into a positional
/// one (`_PrintfArgs`): looking up a key appends the mapped value to
/// [`PrintfArgs::values`] and contributes a positional `%s`.
pub struct PrintfArgs<'a> {
    mapping: &'a Object,
    /// The values, in order of appearance in the format string.
    pub values: Vec<Value>,
}

impl<'a> PrintfArgs<'a> {
    pub fn new(mapping: &'a Object) -> PrintfArgs<'a> {
        PrintfArgs { mapping, values: Vec::new() }
    }

    /// `string.replace('%%', '%%%%') % pargs`: rewrite `%(name)s` fields into
    /// positional `%s` fields, collecting the values (a missing key raises
    /// `KeyError` in Python → `Err` here; any other `%` usage is a format
    /// error like Python's `ValueError`/`TypeError`).
    pub fn convert(&mut self, string: &str) -> OdooResult<String> {
        let chars: Vec<char> = string.chars().collect();
        let mut out = String::new();
        let mut i = 0usize;
        while i < chars.len() {
            if chars[i] != '%' {
                out.push(chars[i]);
                i += 1;
                continue;
            }
            match chars.get(i + 1) {
                Some('%') => {
                    // The Python source doubles `%%` before formatting, so that
                    // the `%` operator turns it back into `%%`: a literal `%`
                    // stays escaped in the result (it is formatted again later).
                    out.push_str("%%");
                    i += 2;
                }
                Some('(') => {
                    let close = chars[i + 2..]
                        .iter()
                        .position(|c| *c == ')')
                        .ok_or_else(|| OdooError::internal("incomplete format key"))?;
                    let key: String = chars[i + 2..i + 2 + close].iter().collect();
                    let value = self
                        .mapping
                        .get(&key)
                        .ok_or_else(|| OdooError::internal(format!("missing key '{key}'")))?;
                    self.values.push(value.clone());
                    out.push_str("%s");
                    i += close + 4; // skip `%(key)` and the trailing `s`
                    // Python only accepts the `s` conversion here
                    // (`_PrintfArgs.__getitem__` returns `"%s"`, which no
                    // other conversion can format); anything else is a
                    // TypeError. The caller controls the inputs.
                }
                _ => return Err(OdooError::internal("unsupported format character")),
            }
        }
        Ok(out)
    }
}

/// Convert a named printf-style format string with its arguments to an
/// equivalent positional format string with its arguments:
/// `"%(name)s" → ("%s", [value])`.
pub fn named_to_positional_printf(string: &str, args: &Object) -> OdooResult<(String, Vec<Value>)> {
    let mut pargs = PrintfArgs::new(args);
    let converted = pargs.convert(string)?;
    Ok((converted, pargs.values))
}

// ------------------------------------------------------------------
// lang_format — port of res.lang.format + its helpers (the lang record's
// number formatter used by formatLang / format_amount).
// ------------------------------------------------------------------

/// `res.lang.split(l, counts)` (used to place the thousands separators).
fn split_str(l: &str, counts: &[i32]) -> Vec<String> {
    let chars: Vec<char> = l.chars().collect();
    let mut res: Vec<String> = Vec::new();
    let mut position = 0usize;
    let mut saved_count = chars.len(); // count to use when encountering a zero
    for count in counts {
        if position >= chars.len() {
            break;
        }
        match *count {
            -1 => break,
            0 => {
                while position < chars.len() {
                    let end = (position + saved_count).min(chars.len());
                    res.push(chars[position..end].iter().collect());
                    position = end;
                }
                break;
            }
            count => {
                let end = (position + count as usize).min(chars.len());
                res.push(chars[position..end].iter().collect());
                position = end;
                saved_count = count as usize;
            }
        }
    }
    if position < chars.len() {
        res.push(chars[position..].iter().collect());
    }
    res
}

/// `res.lang.intersperse(string, counts, separator)`.
fn intersperse(string: &str, counts: &[i32], separator: &str) -> String {
    static INTERSPERSE_PAT: once_cell::sync::Lazy<Regex> =
        once_cell::sync::Lazy::new(|| Regex::new(r"([^0-9]*)([^ ]*)(.*)").unwrap());
    let caps = INTERSPERSE_PAT.captures(string).expect("intersperse pattern always matches");
    let left = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let rest = caps.get(2).map(|m| m.as_str()).unwrap_or("");
    let right = caps.get(3).map(|m| m.as_str()).unwrap_or("");
    let reversed_rest: String = rest.chars().rev().collect();
    let mut splits = split_str(&reversed_rest, counts);
    splits.reverse();
    let pieces: Vec<String> = splits.iter().map(|s| s.chars().rev().collect()).collect();
    format!("{}{}{}", left, pieces.join(separator), right)
}

/// `res.lang.format(percent, value, grouping=False)`: the language-specific
/// output for float values (`percent` like `"%.2f"`, `"%.3f"`, `"%d"`; the
/// float/integer conversions are the ones Odoo code produces).
pub fn lang_format(lang: &LangInfo, percent: &str, value: f64, grouping: bool) -> OdooResult<String> {
    let Some(percent_body) = percent.strip_prefix('%') else {
        return Err(OdooError::internal("format() must be given exactly one %char format specifier"));
    };
    if percent_body.is_empty() {
        return Err(OdooError::internal("format() must be given exactly one %char format specifier"));
    }
    // printf spec: %[flags][width][.precision]conversion
    let conversion = percent_body.chars().last().unwrap();
    let specs = &percent_body[..percent_body.len() - conversion.len_utf8()];
    if conversion == '%' || specs.contains('%') {
        return Err(OdooError::internal("format() must be given exactly one %char format specifier"));
    }
    let precision: Option<usize> = specs.rsplit_once('.').and_then(|(_, digits)| digits.parse().ok());
    let formatted = match conversion {
        'f' | 'F' => format!("{value:.precision$}", precision = precision.unwrap_or(6)),
        'e' => format!("{value:.precision$e}", precision = precision.unwrap_or(6)),
        'E' => format!("{value:.precision$e}", precision = precision.unwrap_or(6)).to_uppercase(),
        'g' => py_format_g(value),
        'G' => py_format_g(value).to_uppercase(),
        'd' | 'i' | 'u' => format!("{}", value as i64), // int(value): truncation
        other => {
            return Err(OdooError::internal(format!(
                "format() must be given exactly one %char format specifier, got %{other}"
            )))
        }
    };

    let thousands_sep = lang.thousands_sep.as_str();
    if grouping {
        let counts = parse_grouping(&lang.grouping)?;
        if "eEfFgG".contains(conversion) {
            let mut parts: Vec<String> = formatted.split('.').map(str::to_string).collect();
            parts[0] = intersperse(&parts[0], &counts, thousands_sep);
            Ok(parts.join(&lang.decimal_point))
        } else {
            Ok(intersperse(&formatted, &counts, thousands_sep))
        }
    } else if "eEfFgG".contains(conversion) && formatted.contains('.') {
        Ok(formatted.replace('.', &lang.decimal_point))
    } else {
        Ok(formatted)
    }
}

/// `ast.literal_eval(lang.grouping)` — the grouping string is a Python
/// literal list of ints, e.g. `"[3, 0]"`.
fn parse_grouping(grouping: &str) -> OdooResult<Vec<i32>> {
    let trimmed = grouping.trim().trim_start_matches('[').trim_end_matches(']');
    trimmed
        .split(',')
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            part.trim()
                .parse::<i32>()
                .map_err(|e| OdooError::internal(format!("invalid lang grouping '{grouping}': {e}")))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_str2bool() {
        assert!(str2bool(&Value::from("y"), None).unwrap());
        assert!(str2bool(&Value::from("Yes"), None).unwrap());
        assert!(str2bool(&Value::from("TRUE"), None).unwrap());
        assert!(str2bool(&Value::from("on"), None).unwrap());
        assert!(str2bool(&Value::from("1"), None).unwrap());
        assert!(!str2bool(&Value::from("n"), None).unwrap());
        assert!(!str2bool(&Value::from("false"), None).unwrap());
        assert!(!str2bool(&Value::from("0"), None).unwrap());
        assert!(!str2bool(&Value::from("Off"), None).unwrap());
        // bool input is allowed (used for get_param)
        assert!(str2bool(&Value::Bool(true), None).unwrap());
        // unknown → error without default, default otherwise
        assert!(str2bool(&Value::from("maybe"), None).is_err());
        assert!(!str2bool(&Value::from("maybe"), Some(false)).unwrap());
        assert!(str2bool(&Value::from("maybe"), Some(true)).unwrap());
        // non-str warns and uses the default
        assert!(str2bool(&Value::Int(1), Some(true)).unwrap());
        assert!(str2bool(&Value::Int(1), None).is_err());
    }

    #[test]
    fn test_human_size() {
        assert_eq!(human_size(0.0), None);
        assert_eq!(human_size(10.0).as_deref(), Some("10.00 bytes"));
        assert_eq!(human_size(1024.0).as_deref(), Some("1.00 Kb"));
        assert_eq!(human_size(1024.0 * 1024.0 * 2.5).as_deref(), Some("2.50 Mb"));
        assert_eq!(
            human_size(1024.0 * 1024.0 * 1024.0 * 1024.0 * 1024.0 * 5.0).as_deref(),
            // like the Python version, sizes beyond the last unit are not
            // scaled further
            Some("5120.00 Tb")
        );
        // string sizes use the string length
        assert_eq!(human_size_of_str("12345").as_deref(), Some("5.00 bytes"));
        assert_eq!(human_size_of_str(""), None);
    }

    #[test]
    fn test_remove_accents() {
        assert_eq!(remove_accents("hello"), "hello");
        assert_eq!(remove_accents("héllo wörld"), "hello world");
        assert_eq!(remove_accents("HÉLLO"), "HELLO");
        assert_eq!(remove_accents("ççàáâã"), "ccaaaa");
        assert_eq!(remove_accents(""), "");
    }

    #[test]
    fn test_posix_to_ldml() {
        let locale = Locale::en_us();
        // simple date format
        assert_eq!(posix_to_ldml("%Y-%m-%d", &locale).unwrap(), "yyyy-MM-dd");
        // the res.lang default date format
        assert_eq!(posix_to_ldml("%m/%d/%Y", &locale).unwrap(), "MM/dd/yyyy");
        // %x and %X come from the locale
        assert_eq!(posix_to_ldml("%x", &locale).unwrap(), "MM/dd/yy");
        assert_eq!(posix_to_ldml("%X", &locale).unwrap(), "HH:mm:ss");
        // minus modifier
        assert_eq!(posix_to_ldml("%-d/%-m", &locale).unwrap(), "d/M");
        // percent escape
        assert_eq!(posix_to_ldml("100%%", &locale).unwrap(), "100%");
        // unknown directives → KeyError in Python (%e, %Q are not mapped)
        assert!(posix_to_ldml("%e", &locale).is_err());
        assert!(posix_to_ldml("%Q", &locale).is_err());
    }

    #[test]
    fn test_babel_locale_parse() {
        let locale = babel_locale_parse(Some("fr_FR"));
        assert_eq!(locale.language, "fr");
        assert_eq!(locale.territory.as_deref(), Some("FR"));
        // invalid → default locale
        assert_eq!(babel_locale_parse(Some("")), Locale::en_us());
        assert_eq!(babel_locale_parse(None), Locale::en_us());
    }

    #[test]
    fn test_format_date() {
        let lang = LangInfo::default_en_us();
        // falsy → ''
        assert_eq!(format_date(&Value::Null, &lang, None).unwrap(), "");
        assert_eq!(format_date(&Value::from(""), &lang, None).unwrap(), "");
        // date value with the lang POSIX format
        let date = NaiveDate::from_ymd_opt(2023, 12, 25).unwrap();
        assert_eq!(format_date(&Value::Date(date), &lang, None).unwrap(), "12/25/2023");
        // server-format string
        assert_eq!(format_date(&Value::from("2023-12-25"), &lang, None).unwrap(), "12/25/2023");
        // datetime string (UTC value used as is)
        assert_eq!(format_date(&Value::from("2023-12-25 10:30:00"), &lang, None).unwrap(), "12/25/2023");
        // too-short string → ''
        assert_eq!(format_date(&Value::from("2023"), &lang, None).unwrap(), "");
        // explicit LDML format
        assert_eq!(format_date(&Value::Date(date), &lang, Some("yyyy-MM-dd")).unwrap(), "2023-12-25");
        assert_eq!(format_date(&Value::Date(date), &lang, Some("MMMM d, yyyy")).unwrap(), "December 25, 2023");
        // another lang
        let fr = LangInfo { date_format: "%d/%m/%Y".to_string(), ..lang.clone() };
        assert_eq!(format_date(&Value::Date(date), &fr, None).unwrap(), "25/12/2023");
    }

    #[test]
    fn test_parse_date() {
        let lang = LangInfo::default_en_us();
        // server format parses
        assert_eq!(
            parse_date("2023-12-25", &lang),
            Value::Date(NaiveDate::from_ymd_opt(2023, 12, 25).unwrap())
        );
        // lang date format parses
        assert_eq!(
            parse_date("12/25/2023", &lang),
            Value::Date(NaiveDate::from_ymd_opt(2023, 12, 25).unwrap())
        );
        // a lang with month names in its format
        let lang = LangInfo { date_format: "%B %d, %Y".to_string(), ..lang };
        assert_eq!(
            parse_date("December 25, 2023", &lang),
            Value::Date(NaiveDate::from_ymd_opt(2023, 12, 25).unwrap())
        );
        // invalid → the original string
        assert_eq!(parse_date("not a date", &lang), Value::from("not a date"));
    }

    #[test]
    fn test_format_datetime() {
        let lang = LangInfo::default_en_us();
        assert_eq!(format_datetime(&Value::Null, None, "medium", &lang).unwrap(), "");
        // medium: date + time with seconds, UTC default
        assert_eq!(
            format_datetime(&Value::from("2023-12-25 10:30:45"), None, "medium", &lang).unwrap(),
            "12/25/2023 10:30:45"
        );
        // short: no seconds
        assert_eq!(
            format_datetime(&Value::from("2023-12-25 10:30:45"), None, "short", &lang).unwrap(),
            "12/25/2023 10:30"
        );
        // with a timezone
        assert_eq!(
            format_datetime(&Value::from("2023-12-25 10:30:45"), Some("Australia/Sydney"), "short", &lang).unwrap(),
            "12/25/2023 21:30"
        );
        // custom LDML pattern
        assert_eq!(
            format_datetime(&Value::from("2023-12-25 10:30:45"), None, "yyyy-MM-dd HH:mm", &lang).unwrap(),
            "2023-12-25 10:30"
        );
        // datetime value
        let dt = NaiveDateTime::parse_from_str("2023-12-25 10:30:45", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(format_datetime(&Value::Datetime(dt), None, "short", &lang).unwrap(), "12/25/2023 10:30");
    }

    #[test]
    fn test_format_time() {
        let lang = LangInfo::default_en_us();
        assert_eq!(format_time(&Value::Null, None, "medium", &lang).unwrap(), "");
        assert_eq!(format_time(&Value::from("2023-12-25 10:30:45"), None, "medium", &lang).unwrap(), "10:30:45");
        assert_eq!(format_time(&Value::from("2023-12-25 10:30:45"), None, "short", &lang).unwrap(), "10:30");
        // timezone conversion on the time part
        assert_eq!(
            format_time(&Value::from("2023-12-25 10:30:45"), Some("Australia/Sydney"), "medium", &lang).unwrap(),
            "21:30:45"
        );
    }

    #[test]
    fn test_format_time_ago() {
        // babel examples (English approximation)
        assert_eq!(_format_time_ago(TimeDelta::from_minutes(-90), true), "in 2 hours");
        assert_eq!(_format_time_ago(TimeDelta::from_minutes(90), true), "2 hours ago");
        assert_eq!(_format_time_ago(TimeDelta::from_days(-1), true), "in 1 day");
        assert_eq!(_format_time_ago(TimeDelta::from_days(365), false), "1 year");
    }

    #[test]
    fn test_format_decimalized_number() {
        // doctest examples
        assert_eq!(format_decimalized_number(123_456.789, 1), "123.5k");
        assert_eq!(format_decimalized_number(123_000.789, 1), "123k");
        assert_eq!(format_decimalized_number(-123_456.789, 1), "-123.5k");
        assert_eq!(format_decimalized_number(0.789, 1), "0.8");
    }

    #[test]
    fn test_format_decimalized_amount() {
        let usd = CurrencyInfo { symbol: Some("$".to_string()), position: "before".to_string(), decimal_places: 2 };
        // doctest example
        assert_eq!(format_decimalized_amount(123_456.789, Some(&usd)), "$123.5k");
        assert_eq!(format_decimalized_amount(123_456.789, None), "123.5k");
        let eur = CurrencyInfo { symbol: Some("€".to_string()), position: "after".to_string(), decimal_places: 2 };
        assert_eq!(format_decimalized_amount(123_456.789, Some(&eur)), "123.5k €");
    }

    #[test]
    fn test_format_lang() {
        let lang = LangInfo::default_en_us();
        // plain formatting
        assert_eq!(
            format_lang(&lang, 1234.567, 2, false, None, None, RoundingMethod::HalfEven, "decimals").unwrap(),
            "1234.57"
        );
        // grouping
        assert_eq!(
            format_lang(&lang, 1234567.0, 0, true, None, None, RoundingMethod::HalfEven, "decimals").unwrap(),
            "1,234,567"
        );
        // currency adds the symbol (before position)
        let usd = CurrencyInfo { symbol: Some("$".to_string()), position: "before".to_string(), decimal_places: 2 };
        assert_eq!(
            format_lang(&lang, 1234.5, 2, true, None, Some(&usd), RoundingMethod::HalfEven, "decimals").unwrap(),
            "$\u{00A0}1,234.50"
        );
        // rounding units
        assert_eq!(
            format_lang(&lang, 1234567.0, 0, false, None, None, RoundingMethod::HalfEven, "thousands").unwrap(),
            "1235k"
        );
        assert_eq!(
            format_lang(&lang, 1234567.0, 0, false, None, None, RoundingMethod::HalfEven, "millions").unwrap(),
            "1M"
        );
        assert_eq!(
            format_lang(&lang, 1234567.0, 0, false, None, None, RoundingMethod::HalfEven, "units").unwrap(),
            "1234567"
        );
        // dp overrides digits
        assert_eq!(
            format_lang(&lang, 1.23456, 2, false, Some(4), None, RoundingMethod::HalfEven, "decimals").unwrap(),
            "1.2346"
        );
    }

    #[test]
    fn test_format_amount() {
        let lang = LangInfo::default_en_us();
        let usd = CurrencyInfo { symbol: Some("$".to_string()), position: "before".to_string(), decimal_places: 2 };
        assert_eq!(format_amount(&lang, 1234567.891, &usd, true).unwrap(), "$\u{00A0}1,234,567.89");
        // trailing zeroes can be dropped
        assert_eq!(format_amount(&lang, 1234.5, &usd, false).unwrap(), "$\u{00A0}1,234.5");
        assert_eq!(format_amount(&lang, 1234.0, &usd, false).unwrap(), "$\u{00A0}1,234");
        // negative amounts keep a zero-width space after the sign
        let formatted = format_amount(&lang, -1234.5, &usd, true).unwrap();
        assert!(formatted.contains("\u{FEFF}"));
        // after position
        let eur = CurrencyInfo { symbol: Some("€".to_string()), position: "after".to_string(), decimal_places: 2 };
        assert_eq!(format_amount(&lang, 42.0, &eur, true).unwrap(), "42.00\u{00A0}€");
    }

    #[test]
    fn test_format_duration() {
        assert_eq!(format_duration(1.5), "01:30");
        assert_eq!(format_duration(0.0), "00:00");
        assert_eq!(format_duration(-2.25), "-02:15");
        assert_eq!(format_duration(25.0), "25:00");
        // rounding overflow: 0.999999 h → 59.99994 min → rounds to 60 → 01:00
        assert_eq!(format_duration(0.999999), "01:00");
    }

    #[test]
    fn test_named_to_positional_printf() {
        // "%(name)s" → "%s" with the values collected in order
        let args = vals! {"name": "World", "count": 3};
        let (format, values) = named_to_positional_printf("Hello %(name)s, %(count)s times", &args).unwrap();
        assert_eq!(format, "Hello %s, %s times");
        assert_eq!(values, vec![Value::from("World"), Value::Int(3)]);
        // %% stays escaped in the result (Python doubles it before the one
        // formatting round, so the result is formatted again later on):
        // named_to_positional_printf("100%% of %(name)s", ...) == ("100%% of %s", ...)
        let (format, values) = named_to_positional_printf("100%% of %(name)s", &args).unwrap();
        assert_eq!(format, "100%% of %s");
        assert_eq!(values, vec![Value::from("World")]);
        // missing key raises
        assert!(named_to_positional_printf("Hello %(missing)s", &args).is_err());
    }

    #[test]
    fn test_html_escape() {
        // markupsafe.escape semantics
        assert_eq!(html_escape(&Value::from("a<b>&\"'")), "a&lt;b&gt;&amp;&#34;&#39;");
        assert_eq!(html_escape(&Value::Int(5)), "5");
    }

    #[test]
    fn test_lang_format() {
        let lang = LangInfo::default_en_us();
        // res.lang.format("%.2f", 1234.5, grouping=False)
        assert_eq!(lang_format(&lang, "%.2f", 1234.5, false).unwrap(), "1234.50");
        // grouping with thousands_sep
        assert_eq!(lang_format(&lang, "%.2f", 1234567.891, true).unwrap(), "1,234,567.89");
        // integer conversion
        assert_eq!(lang_format(&lang, "%d", 1234567.0, true).unwrap(), "1,234,567");
        // a European lang: decimal_point ',' thousands_sep ' '
        let mut fr = LangInfo::default_en_us();
        fr.decimal_point = ",".to_string();
        fr.thousands_sep = " ".to_string();
        fr.grouping = "[3, 0]".to_string();
        assert_eq!(lang_format(&fr, "%.2f", 1234567.891, false).unwrap(), "1234567,89");
        assert_eq!(lang_format(&fr, "%.2f", 1234567.891, true).unwrap(), "1 234 567,89");
        // not a percent format
        assert!(lang_format(&lang, "0.2f", 1.0, false).is_err());
    }

    #[test]
    fn test_float_round_private() {
        // the extended float range test values of float_utils.__main__
        let try_round = |amount: f64, expected: &str, precision_digits: i32| {
            let repr = format!(
                "{:.*}",
                precision_digits as usize,
                float_round(amount, precision_digits, RoundingMethod::HalfEven)
            );
            assert_eq!(repr, expected, "rounding {amount} at {precision_digits}");
        };
        try_round(0.015, "0.02", 2);
        try_round(0.01499, "0.01", 2);
        try_round(0.675, "0.68", 2);
        try_round(0.67499, "0.67", 2);
        try_round(-0.675, "-0.68", 2);
        try_round(2.675, "2.68", 2);
        // HALF-UP rounds ties away from zero
        assert_eq!(float_round(2.5, 0, RoundingMethod::HalfUp), 3.0);
        assert_eq!(float_round(-2.5, 0, RoundingMethod::HalfUp), -3.0);
        assert_eq!(float_round(2.5, 0, RoundingMethod::HalfEven), 2.0);
        assert_eq!(float_round(1.234, 2, RoundingMethod::Down), 1.23);
        assert_eq!(float_round(1.231, 2, RoundingMethod::Up), 1.24);
        // arbitrary steps: float_round(1.3, precision_rounding=.5) == 1.5 —
        // via an inverted factor
        assert_eq!(float_round(1.3 * 2.0, 0, RoundingMethod::HalfEven) / 2.0, 1.5);
    }

    #[test]
    fn test_currency_round() {
        let usd = CurrencyInfo { symbol: Some("$".to_string()), position: "before".to_string(), decimal_places: 2 };
        assert_eq!(usd.round(1.005), 1.01); // HALF-UP
        assert_eq!(usd.round(2.675), 2.68);
    }

    #[test]
    fn test_ldml_formatter() {
        let dt = NaiveDateTime::parse_from_str("2023-01-05 14:05:09", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(format_ldml_datetime(dt, "yyyy-MM-dd"), "2023-01-05");
        assert_eq!(format_ldml_datetime(dt, "MMM d, yyyy"), "Jan 5, 2023");
        assert_eq!(format_ldml_datetime(dt, "MMMM yyyy"), "January 2023");
        assert_eq!(format_ldml_datetime(dt, "EEE"), "Thu");
        assert_eq!(format_ldml_datetime(dt, "EEEE"), "Thursday");
        assert_eq!(format_ldml_datetime(dt, "HH:mm:ss"), "14:05:09");
        assert_eq!(format_ldml_datetime(dt, "h:mm a"), "2:05 PM");
        assert_eq!(format_ldml_datetime(dt, "'at' HH 'o''clock'"), "at 14 o'clock");
    }

    #[test]
    fn test_datetime_formats_map() {
        // used by res_lang.py as _disallowed_datetime_patterns
        assert!(DATETIME_FORMATS_MAP.iter().any(|(k, _)| *k == "%C"));
        assert_eq!(DATETIME_FORMATS_MAP.iter().find(|(k, _)| *k == "%D").unwrap().1, "%m/%d/%Y");
    }
}
