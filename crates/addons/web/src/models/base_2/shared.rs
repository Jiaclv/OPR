//! Shared helpers of the second part of `odoo/addons/web/models/models.py`
//! (module constants, the inlined `tools.misc.get_lang`, and the date
//! helpers used by the read-group formatters).

use chrono::{Datelike, NaiveDateTime, TimeZone, Utc};
use odoo::prelude::*;
use odoo_orm::prelude::*;
use odoo_tools::date_utils::RelativeDelta;
use odoo_tools::misc::DEFAULT_SERVER_DATE_FORMAT;
use odoo_tools::misc::DEFAULT_SERVER_DATETIME_FORMAT;

// _lt = LazyTranslate(__name__); the lazy translation strings are kept in
// English (the port's translations are data).

/// `SEARCH_PANEL_ERROR_MESSAGE` (models.py:30): the message returned by the
/// search panel methods when the value limit is reached.
pub const SEARCH_PANEL_ERROR_MESSAGE: &str = "Too many items to display.";

// MAX_NUMBER_OPENED_GROUPS (models.py:31), PENDING_ATTACHMENTS_KEY and
// PENDING_ATTACHMENT_FIELDS_KEY (models.py:32-33) are used only by the first
// part of the Python file (unit web-base-1).

/// `READ_GROUP_DISPLAY_FORMAT` (odoo/orm/models.py:344): the babel pattern
/// of the label of each time granularity. The port renders the patterns with
/// `odoo_tools::misc::format_ldml_datetime` (English month names; babel's
/// per-locale CLDR names need a CLDR data crate).
pub static READ_GROUP_DISPLAY_FORMAT: &[(&str, &str); 6] = &[
    // Careful with week/year formats:
    //  - yyyy (lower) must always be used, *except* for week+year formats
    //  - YYYY (upper) must always be used for week+year format
    //         e.g. 2006-01-01 is W52 2005 in some locales (de_DE),
    //                         and W1 2006 for others
    //
    // Mixing both formats, e.g. 'MMM YYYY' would yield wrong results,
    // such as 2006-01-01 being formatted as "January 2005" in some locales.
    // Cfr: http://babel.pocoo.org/en/latest/dates.html#date-fields
    ("hour", "HH:00 dd MMM"),
    ("day", "dd MMM yyyy"), // yyyy = normal year
    ("week", "'W'w YYYY"),  // w YYYY = ISO week-year
    ("month", "MMMM yyyy"),
    ("quarter", "QQQ yyyy"),
    ("year", "yyyy"),
];

/// Extract a `Value` result from a dynamic model call (recordsets cross the
/// boundary as ids, like over RPC — docs/ORM_DESIGN.md §14).
pub(crate) async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Null),
        Ret::Records(records) => Ok(Value::from(records.int_ids()?)),
    }
}

/// The dict of an argument bound as a `Value` (the port's `FromValue` has
/// no `Object`, so dict arguments come in as dynamic values).
pub(crate) fn as_object(value: Value) -> Object {
    value.as_object().cloned().unwrap_or_default()
}

/// The result of `misc.get_lang(self.env)` (misc.py:1277): the lang is
/// resolved through dynamic `res.lang.get_installed` / `._get_data` calls and
/// returned as the `LangData`-shaped dict (`res.lang._get_data(code=...)`),
/// which carries the fields the formatters need (`week_start`, ...). The
/// `LangInfo` of `odoo_orm::lang::get_lang` is the narrower formatting subset.
pub(crate) async fn get_lang_data(recs: &Records) -> OdooResult<Object> {
    let lang_model = recs.model("res.lang");
    // langs = [code for code, _ in env['res.lang'].get_installed()]
    let installed = call_value(&lang_model, "get_installed", &[], &Object::new()).await?;
    let codes: Vec<String> = match &installed {
        Value::Array(pairs) => pairs
            .iter()
            .filter_map(|pair| pair.idx(0).and_then(Value::as_str).map(String::from))
            .collect(),
        _ => Vec::new(),
    };
    if codes.is_empty() {
        return Err(OdooError::internal("no language installed"));
    }
    // lang = 'en_US' if 'en_US' in langs else langs[0]
    let mut lang = if codes.iter().any(|code| code == "en_US") {
        "en_US".to_string()
    } else {
        codes[0].clone()
    };
    // elif (context_lang := env.context.get('lang')) in langs: lang = context_lang
    let mut matched = false;
    if let Some(context_lang) = recs.env().context().get("lang").and_then(Value::as_str) {
        if codes.iter().any(|code| code == context_lang) {
            lang = context_lang.to_string();
            matched = true;
        }
    }
    if !matched {
        // elif (company_lang := env.user.with_context(lang='en_US')
        //       .company_id.partner_id.lang) in langs: lang = company_lang
        let user = recs.env().user().with_context(vals!({"lang": "en_US"}));
        let company_lang = user.recs("company_id").await?.recs("partner_id").await?.get("lang").await?;
        if let Some(company_lang) = company_lang.as_str() {
            if codes.iter().any(|code| code == company_lang) {
                lang = company_lang.to_string();
            }
        }
    }
    // return env['res.lang']._get_data(code=lang)
    let data = call_value(&lang_model, "_get_data", &[], &vals!({"code": lang})).await?;
    match data {
        Value::Object(data) => Ok(data),
        _ => Err(OdooError::internal("res.lang._get_data did not return a dict")),
    }
}

/// `int(get_lang(self.env).week_start) - 1`: the first day of the week of
/// the current language, 0 = Monday (`res.lang.week_start` is `'1'`..'7').
pub(crate) async fn lang_week_start(recs: &Records) -> OdooResult<u32> {
    let data = get_lang_data(recs).await?;
    let week_start = data
        .get("week_start")
        .and_then(Value::as_i64)
        .or_else(|| data.get("week_start").and_then(Value::as_str).and_then(|s| s.parse().ok()))
        .ok_or_else(|| OdooError::internal("res.lang.week_start is not a number"))?;
    Ok((week_start - 1).max(0) as u32)
}

/// `get_lang(self.env).code`: the code of the current language (unused for
/// now — the port renders the group labels in English — kept for the
/// callers of the next parts).
#[allow(dead_code)]
pub(crate) async fn lang_code(recs: &Records) -> OdooResult<String> {
    let data = get_lang_data(recs).await?;
    Ok(data
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("en_US")
        .to_string())
}

/// The name of the context timezone when it is a valid zone name
/// (`self.env.context.get('tz') in all_timezones`), `None` otherwise
/// (Python: `tz = False`). The `ZoneInfo` itself is `env.tz()` (the ORM
/// resolves `context['tz']`; `chrono_tz` is not a dependency of this crate).
pub(crate) fn context_tz_name(recs: &Records) -> Option<String> {
    let name = recs.env().context().get("tz").and_then(Value::as_str)?.to_string();
    if !odoo_tools::date_utils::all_timezones().iter().any(|tz| *tz == name) {
        return None;
    }
    Some(name)
}

//
// Date helpers on dynamic values (the groupby values are `Date` or
// `Datetime` values coming from `_read_group`).
//

/// The naive datetime of a date or datetime value (a date becomes midnight).
pub(crate) fn value_as_datetime(value: &Value) -> OdooResult<NaiveDateTime> {
    match value {
        Value::Date(date) => Ok(date.and_time(chrono::NaiveTime::MIN)),
        Value::Datetime(dt) => Ok(*dt),
        other => Err(OdooError::internal(format!(
            "expected a date or datetime value, got {}",
            other.py_repr()
        ))),
    }
}

/// `value + interval` on a date or datetime value, keeping the value kind.
pub(crate) fn value_add_interval(value: &Value, interval: &RelativeDelta) -> OdooResult<Value> {
    match value {
        // `NaiveDate + RelativeDelta` yields a `DateOrDatetime` (a date-only
        // interval keeps a date)
        Value::Date(date) => match *date + interval {
            odoo_tools::date_utils::DateOrDatetime::Date(d) => Ok(Value::Date(d)),
            odoo_tools::date_utils::DateOrDatetime::Datetime(_) => Err(OdooError::internal(
                "the interval is not date-only",
            )),
        },
        Value::Datetime(dt) => Ok(Value::Datetime(*dt + interval)),
        other => Err(OdooError::internal(format!(
            "expected a date or datetime value, got {}",
            other.py_repr()
        ))),
    }
}

/// `date_utils.start_of(value, granularity)` on a date or datetime value,
/// keeping the value kind.
pub(crate) fn value_start_of(value: &Value, granularity: &str) -> OdooResult<Value> {
    match value {
        Value::Date(date) => Ok(Value::Date(odoo_tools::date_utils::start_of(*date, granularity)?)),
        Value::Datetime(dt) => Ok(Value::Datetime(odoo_tools::date_utils::start_of(*dt, granularity)?)),
        other => Err(OdooError::internal(format!(
            "expected a date or datetime value, got {}",
            other.py_repr()
        ))),
    }
}

/// `value.strftime(fmt)` with the server date(time) format on a date or
/// datetime value.
pub(crate) fn value_strftime(value: &Value, fmt: &str) -> OdooResult<String> {
    match value {
        Value::Date(date) => Ok(date.format(fmt).to_string()),
        Value::Datetime(dt) => Ok(dt.format(fmt).to_string()),
        other => Err(OdooError::internal(format!(
            "expected a date or datetime value, got {}",
            other.py_repr()
        ))),
    }
}

/// `range_start.replace(tzinfo=tzinfo).astimezone(datetime.UTC)` on a naive
/// datetime: read the value as wall-clock time in ``tz`` and convert to UTC.
/// An ambiguous local time (DST) uses the earlier instant, like Python's
/// `fold=0`; a nonexistent local time keeps the naive value (Python raises
/// only on the reverse conversion, and Odoo's data never holds one here).
pub(crate) fn local_to_utc<TZ: TimeZone>(naive: NaiveDateTime, tz: &TZ) -> NaiveDateTime {
    use chrono::Offset;
    match tz.offset_from_local_datetime(&naive) {
        chrono::LocalResult::Single(offset) => naive - offset.fix(),
        chrono::LocalResult::Ambiguous(earliest, _) => naive - earliest.fix(),
        chrono::LocalResult::None => naive,
    }
}

/// The local wall-clock time of a naive UTC datetime in ``tz``
/// (`.astimezone(tz)` on an aware datetime).
pub(crate) fn utc_to_local<TZ: TimeZone>(naive: NaiveDateTime, tz: &TZ) -> NaiveDateTime {
    Utc.from_utc_datetime(&naive).with_timezone(tz).naive_local()
}

/// `babel.dates.format_datetime/format_date(value, format=
/// READ_GROUP_DISPLAY_FORMAT[granularity], tzinfo=..., locale=...)`. The
/// patterns are rendered with English month names (`format_ldml_datetime`;
/// no CLDR data crate in the port), the quarter pattern `QQQ yyyy` is
/// rendered as `Q<no> <year>` like babel, and the week pattern is rendered
/// with `date_utils.weeknumber` (like `_web_read_group_groupby_formatter`
/// does for weeks) when ``first_week_day`` is given.
pub(crate) fn format_group_label(
    granularity: &str,
    local_value: &Value,
    first_week_day: Option<u32>,
) -> OdooResult<String> {
    if granularity == "quarter" {
        // 'QQQ yyyy': "Q1 2023"
        let dt = value_as_datetime(local_value)?;
        let quarter = (dt.month0() / 3) + 1;
        return Ok(format!("Q{quarter} {}", dt.year()));
    }
    if granularity == "week" {
        return format_week_label(local_value, first_week_day.unwrap_or(0));
    }
    let Some((_, pattern)) = READ_GROUP_DISPLAY_FORMAT.iter().find(|(name, _)| *name == granularity) else {
        return Err(OdooError::internal(format!("{granularity:?} is not a time granularity")));
    };
    let dt = value_as_datetime(local_value)?;
    Ok(odoo_tools::misc::format_ldml_datetime(dt, pattern))
}

/// The `date_utils.weeknumber` label of the 'week' granularity:
/// `f"W{week} {year:04}"` (Python bypasses babel for weeks because "babel is
/// broken *and* ubuntu reverted a change so it's also inconsistent").
///
/// Python derives `first_week_day` from the babel locale; the port uses the
/// language's `week_start` (the same value `_web_read_group_fill_temporal`
/// uses). `min_week_days` is 4 for the Monday-start (ISO) locales, 1
/// otherwise: the CLDR data is not available in the port.
pub(crate) fn format_week_label(value: &Value, first_week_day: u32) -> OdooResult<String> {
    let locale = odoo_tools::date_utils::Locale {
        first_week_day,
        min_week_days: if first_week_day == 0 { 4 } else { 1 },
    };
    let date = value_as_datetime(value)?.date();
    let (year, week) = odoo_tools::date_utils::weeknumber(&locale, date, Some(first_week_day))?;
    Ok(format!("W{week} {year:04}"))
}

/// The server datetime/date format of a field type (`'datetime'` or
/// `'date'`).
pub(crate) fn server_format(field_is_datetime: bool) -> &'static str {
    if field_is_datetime {
        DEFAULT_SERVER_DATETIME_FORMAT
    } else {
        DEFAULT_SERVER_DATE_FORMAT
    }
}
