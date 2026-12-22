//! Port of `odoo/orm/fields_temporal.py` (unit: orm-fields-1).
//!
//! The classes `BaseDate` (shared by `Date` and `Datetime`), `Date` and
//! `Datetime`. The per-type conversion functions take the [`FieldDef`] as
//! first argument (`self`): `date_convert_to_cache(field, ...)` is
//! `Date.convert_to_cache(self, ...)`, and the staticmethods are
//! `date_today()`, `datetime_now()`, ... The methods the Python classes
//! inherit from the base `Field` are dispatched by `fields.rs` to its own
//! base implementations (`base_convert_*`).
//!
//! Value conventions: the cache format holds `Value::Null` where Python
//! holds `None`, `Value::Date` / `Value::Datetime` for the date objects
//! (always naive UTC, like Odoo stores them); the record/read formats hold
//! `Value::Bool(false)` where Python holds `False`.

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Utc};
use chrono_tz::Tz;
use odoo::prelude::*;
use odoo_tools::date_utils::{DateLike, RelativeDelta};

use crate::fields::{FieldDef, FieldType};
use crate::records::Records;

/// `DEFAULT_SERVER_DATE_FORMAT` (odoo/tools/date_utils...): `%Y-%m-%d`.
pub const DATE_FORMAT: &str = "%Y-%m-%d";
/// `DEFAULT_SERVER_DATETIME_FORMAT`: `%Y-%m-%d %H:%M:%S`.
pub const DATETIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

/// `DATE_LENGTH = len(date.today().strftime(DATE_FORMAT))` (10).
pub const DATE_LENGTH: usize = 10;
/// `DATETIME_LENGTH = len(datetime.now().strftime(DATETIME_FORMAT))` (19).
pub const DATETIME_LENGTH: usize = 19;

/// `record.env.tz` (environments.py:317): the context timezone, falling back
/// on the user's timezone (`Environment::tz_of_record`), then UTC. The port's
/// sync `Environment::tz` only reads the context; this composes both halves
/// with Python's `or` semantics.
async fn env_tz(recs: &Records) -> Tz {
    let env = recs.env();
    if let Some(timezone) = env.context().get("tz").and_then(Value::as_str) {
        if let Ok(tz) = timezone.parse::<Tz>() {
            return tz;
        }
    }
    env.tz_of_record().await
}

//
// BaseDate (fields_temporal.py:29) — the staticmethods shared by Date and
// Datetime.
//

/// `BaseDate.start_of` (a staticmethod of `date_utils.start_of`).
pub fn start_of<D: DateLike>(value: D, granularity: &str) -> OdooResult<D> {
    odoo_tools::date_utils::start_of(value, granularity)
}

/// `BaseDate.end_of` (a staticmethod of `date_utils.end_of`).
pub fn end_of<D: DateLike>(value: D, granularity: &str) -> OdooResult<D> {
    odoo_tools::date_utils::end_of(value, granularity)
}

/// `BaseDate.add` (a staticmethod of `date_utils.add`).
pub fn add<D: DateLike>(value: D, delta: RelativeDelta) -> OdooResult<D> {
    odoo_tools::date_utils::add(value, delta)
}

/// `BaseDate.subtract` (a staticmethod of `date_utils.subtract`).
pub fn subtract<D: DateLike>(value: D, delta: RelativeDelta) -> OdooResult<D> {
    odoo_tools::date_utils::subtract(value, delta)
}

/// `BaseDate._expression_property_getter(property_name)`, applied to a value:
/// the Python method returns a callable mapping a field value (date or
/// datetime) to the given property; the port applies it eagerly. `'tz'`
/// returns the value itself, the number properties an `Int`.
pub fn base_date_expression_property_value(field: &FieldDef, property_name: &str, value: &Value) -> OdooResult<Value> {
    let dt = match value {
        Value::Date(d) => d.and_time(NaiveTime::MIN),
        Value::Datetime(dt) => *dt,
        other => {
            return Err(OdooError::internal(format!(
                "expected a date or datetime value, got {}",
                other.py_repr()
            )))
        }
    };
    let _ = field;
    match property_name {
        "tz" => Ok(value.clone()),
        "year_number" => Ok(Value::Int(dt.year() as i64)),
        "quarter_number" => Ok(Value::Int(((dt.month() as i64 - 1) / 3) + 1)),
        "month_number" => Ok(Value::Int(dt.month() as i64)),
        "iso_week_number" => Ok(Value::Int(dt.iso_week().week() as i64)),
        "day_of_year" => Ok(Value::Int(dt.ordinal() as i64)),
        "day_of_month" => Ok(Value::Int(dt.day() as i64)),
        "day_of_week" => Ok(Value::Int((dt.weekday().num_days_from_sunday() as i64) % 7)),
        "hour_number" if field.ty == FieldType::Datetime => Ok(Value::Int(dt.hour() as i64)),
        "minute_number" if field.ty == FieldType::Datetime => Ok(Value::Int(dt.minute() as i64)),
        "second_number" if field.ty == FieldType::Datetime => Ok(Value::Int(dt.second() as i64)),
        // for dates, it is always 0
        "hour_number" | "minute_number" | "second_number" => Ok(Value::Int(0)),
        _ => Err(OdooError::internal(format!(
            "Error when processing the granularity {property_name} is not supported. Only year_number, quarter_number, \
             month_number, iso_week_number, day_of_year, day_of_month, day_of_week, hour_number, minute_number, second_number are supported"
        ))),
    }
}

/// `BaseDate.expression_getter(field_expr)`: the getter used by the search
/// machinery (`record.field.property`); it needs the record reads of the
/// search unit.
pub fn base_date_expression_getter(_field: &FieldDef, _field_expr: &str) -> OdooResult<crate::fields::ExpressionGetter> {
    todo!("TODO(port): fields_temporal.py:37 needs the search expression machinery (unit orm-search)")
}

/// `BaseDate.property_to_sql(field_sql, property_name)` /
/// `BaseDate._generic_property_to_sql(...)`: the SQL expression extracting a
/// property (date_part / date_trunc, with the context timezone); it needs the
/// `get_lang` helper (`res.lang`) and the `READ_GROUP_*_GRANULARITY`
/// constants of the read-group module.
pub fn base_date_property_to_sql(
    _field: &FieldDef,
    _field_sql: &crate::query::FieldSQL,
    _property_name: &str,
) -> OdooResult<odoo_tools::sql::SQL> {
    todo!("TODO(port): fields_temporal.py:82 needs get_lang + READ_GROUP_*_GRANULARITY (unit orm-read-group)")
}

/// The shared body of `Date.convert_to_column` /
/// `Datetime.convert_to_column` (fields_temporal.py:118): convert to the
/// cache format, and render company-dependent fields as strings.
async fn base_date_convert_to_column(
    field: &FieldDef,
    _value: &Value,
    _recs: &Records,
    _validate: bool,
    to_cache: impl std::future::Future<Output = OdooResult<Value>>,
    to_string: fn(&Value) -> OdooResult<Value>,
) -> OdooResult<Value> {
    // we can write date/datetime directly using psycopg
    // except for company_dependent fields where we expect a string value
    let value = to_cache.await?;
    if value.is_truthy() && field.company_dependent {
        return to_string(&value);
    }
    Ok(value)
}

//
// Date (fields_temporal.py:127)
//

/// `Date.today()`: return the current day in the format expected by the ORM.
///
/// Python's `date.today()` reads the *local* date; the server process runs
/// with `TZ=UTC` (`odoo/_monkeypatches/__init__.py::patch_init`), so the
/// local date is UTC and the port reads the clock in UTC directly.
pub fn date_today() -> NaiveDate {
    Utc::now().date_naive()
}

/// `Date.context_today(record, timestamp=None)`: return the current date as
/// seen in the client's timezone in a format fit for date fields.
///
/// `timestamp`: optional datetime value to use instead of the current date
/// and time (must be a datetime, regular dates can't be converted between
/// timezones). The current time is `datetime.now()` — naive *local* in
/// Python, i.e. naive UTC under the server's `TZ=UTC` (see `date_today`).
pub async fn date_context_today(recs: &Records, timestamp: Option<NaiveDateTime>) -> OdooResult<NaiveDate> {
    let today = timestamp.unwrap_or_else(|| Utc::now().naive_utc());
    let tz = env_tz(recs).await;
    // Python: `today.replace(tzinfo=UTC).astimezone(tz).date()`
    let today_utc = DateTime::<Utc>::from_naive_utc_and_offset(today, Utc);
    Ok(today_utc.with_timezone(&tz).date_naive())
}

/// `Date.to_date(value)`: attempt to convert ``value`` to a date object.
///
/// If a datetime object is given as value, it will be converted to a date
/// object and all datetime-specific information will be lost (HMS, TZ, ...).
pub fn date_to_date(value: &Value) -> OdooResult<Option<NaiveDate>> {
    if !value.is_truthy() {
        return Ok(None);
    }
    match value {
        Value::Date(d) => Ok(Some(*d)),
        Value::Datetime(dt) => Ok(Some(dt.date())),
        Value::Str(s) => {
            let value = s.chars().take(DATE_LENGTH).collect::<String>();
            NaiveDate::parse_from_str(&value, DATE_FORMAT)
                .map(Some)
                .map_err(|_| OdooError::internal(format!("time data {value:?} does not match format {DATE_FORMAT:?}")))
        }
        other => Err(OdooError::internal(format!(
            "'{}' value cannot be converted to a date: {}",
            other.type_name(),
            other.py_repr()
        ))),
    }
}

/// `Date.from_string` — kept for backwards compatibility, but consider
/// `from_string` as deprecated, will probably be removed after V12.
pub fn date_from_string(value: &Value) -> OdooResult<Option<NaiveDate>> {
    date_to_date(value)
}

/// `Date.to_string(value)`: convert a date or datetime object to a string in
/// the server's date format; if ``value`` is of type datetime, the hours,
/// minute, seconds, tzinfo will be truncated. Python returns `False` for a
/// falsy value.
pub fn date_to_string(value: &Value) -> OdooResult<Value> {
    match value {
        Value::Date(d) => Ok(Value::Str(d.format(DATE_FORMAT).to_string())),
        Value::Datetime(dt) => Ok(Value::Str(dt.date().format(DATE_FORMAT).to_string())),
        _ if !value.is_truthy() => Ok(Value::Bool(false)),
        other => Err(OdooError::internal(format!(
            "'{}' object has no attribute 'strftime'",
            other.type_name()
        ))),
    }
}

/// `Date.convert_to_cache(value, records, validate=True)`.
pub async fn date_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    let _ = (field, recs, validate);
    Ok(date_to_date(value)?.map(Value::Date).unwrap_or(Value::Null))
}

/// `Date.convert_to_column(value, record, values=None, validate=True)`
/// (the shared `BaseDate.convert_to_column`).
pub async fn date_convert_to_column(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    base_date_convert_to_column(
        field,
        value,
        recs,
        validate,
        date_convert_to_cache(field, value, recs, validate),
        date_to_string,
    )
    .await
}

/// `Date.convert_to_export(value, record)`: the date, or `''`.
pub async fn date_convert_to_export(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    Ok(date_to_date(value)?.map(Value::Date).unwrap_or(Value::Str(String::new())))
}

/// `Date.convert_to_display_name(value, record)`.
pub async fn date_convert_to_display_name(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    date_to_string(value)
}

//
// Datetime (fields_temporal.py:206)
//

/// `Datetime.now()`: return the current day and time in the format expected
/// by the ORM; microseconds must be annihilated as they don't comply with the
/// server datetime format.
///
/// Python's `datetime.now()` is naive *local*; the server process runs with
/// `TZ=UTC` (`odoo/_monkeypatches/__init__.py::patch_init`), so the port
/// reads the clock in UTC directly (like the stored naive-UTC datetimes).
pub fn datetime_now() -> NaiveDateTime {
    Utc::now().naive_utc().with_nanosecond(0).expect("nanosecond 0 is valid")
}

/// `Datetime.today()`: return the current day, at midnight (00:00:00).
pub fn datetime_today() -> NaiveDateTime {
    datetime_now().date().and_time(NaiveTime::MIN)
}

/// `Datetime.context_timestamp(record, timestamp)`: return the given
/// timestamp converted to the client's timezone.
///
/// This method is *not* meant for use as a default initializer, because
/// datetime fields are automatically converted upon display on client side.
/// For default values, [`datetime_now`] should be used instead.
///
/// `timestamp`: naive datetime value (expressed in UTC) to be converted to
/// the client timezone; the result is a timezone-aware datetime.
pub async fn datetime_context_timestamp(recs: &Records, timestamp: NaiveDateTime) -> OdooResult<DateTime<Tz>> {
    let tz = env_tz(recs).await;
    let utc_timestamp = DateTime::<Utc>::from_naive_utc_and_offset(timestamp, Utc);
    Ok(utc_timestamp.with_timezone(&tz))
}

/// `Datetime.to_datetime(value)`: convert an ORM ``value`` into a datetime
/// value; supports providing a partial value like `"2020-04"`.
pub fn datetime_to_datetime(value: &Value) -> OdooResult<Option<NaiveDateTime>> {
    if !value.is_truthy() {
        return Ok(None);
    }
    match value {
        Value::Datetime(dt) => Ok(Some(*dt)),
        Value::Date(d) => Ok(Some(d.and_time(NaiveTime::MIN))),
        Value::Str(s) => {
            // Python parses with `DATETIME_FORMAT[:len(value) - 2]`: the
            // format truncated to the value's length; only the whole
            // directives parse, the other lengths raise (the port raises
            // too). chrono needs a full date for a `NaiveDateTime`, so the
            // date-only prefixes are parsed as dates with default time parts.
            let parsed = match s.len() {
                4 => NaiveDate::from_ymd_opt(parse_i64(s, 0, 4)? as i32, 1, 1)
                    .map(|d| d.and_time(NaiveTime::MIN)),
                7 => NaiveDate::from_ymd_opt(parse_i64(s, 0, 4)? as i32, parse_i64(s, 5, 7)? as u32, 1)
                    .map(|d| d.and_time(NaiveTime::MIN)),
                10 => NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().map(|d| d.and_time(NaiveTime::MIN)),
                // chrono needs a full time for a NaiveDateTime: complete the
                // truncated format with the missing (zero) parts
                13 => NaiveDateTime::parse_from_str(&format!("{s}:00:00"), "%Y-%m-%d %H:%M:%S").ok(),
                16 => NaiveDateTime::parse_from_str(&format!("{s}:00"), "%Y-%m-%d %H:%M:%S").ok(),
                19 => NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok(),
                _ => None,
            };
            parsed.map(Some).ok_or_else(|| {
                OdooError::internal(format!("time data {s:?} does not match format {DATETIME_FORMAT:?}"))
            })
        }
        other => Err(OdooError::internal(format!(
            "'{}' value cannot be converted to a datetime: {}",
            other.type_name(),
            other.py_repr()
        ))),
    }
}

/// Parse `s[from..to]` as a number, the `strptime` way (an error otherwise).
fn parse_i64(s: &str, from: usize, to: usize) -> OdooResult<i64> {
    s.get(from..to)
        .and_then(|part| part.parse::<i64>().ok())
        .ok_or_else(|| OdooError::internal(format!("time data {s:?} does not match format {DATETIME_FORMAT:?}")))
}

/// `Datetime.from_string` — kept for backwards compatibility, but consider
/// `from_string` as deprecated, will probably be removed after V12.
pub fn datetime_from_string(value: &Value) -> OdooResult<Option<NaiveDateTime>> {
    datetime_to_datetime(value)
}

/// `Datetime.to_string(value)`: convert a datetime or date object to a string
/// in the server's datetime format; if ``value`` is of type date, the time
/// portion will be midnight (00:00:00). Python returns `False` for a falsy
/// value.
pub fn datetime_to_string(value: &Value) -> OdooResult<Value> {
    match value {
        Value::Datetime(dt) => Ok(Value::Str(dt.format(DATETIME_FORMAT).to_string())),
        Value::Date(d) => Ok(Value::Str(d.and_time(NaiveTime::MIN).format(DATETIME_FORMAT).to_string())),
        _ if !value.is_truthy() => Ok(Value::Bool(false)),
        other => Err(OdooError::internal(format!(
            "'{}' object has no attribute 'strftime'",
            other.type_name()
        ))),
    }
}

/// `Datetime.convert_to_cache(value, records, validate=True)`.
pub async fn datetime_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    let _ = (field, recs, validate);
    Ok(datetime_to_datetime(value)?.map(Value::Datetime).unwrap_or(Value::Null))
}

/// `Datetime.convert_to_column(value, record, values=None, validate=True)`
/// (the shared `BaseDate.convert_to_column`).
pub async fn datetime_convert_to_column(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    base_date_convert_to_column(
        field,
        value,
        recs,
        validate,
        datetime_convert_to_cache(field, value, recs, validate),
        datetime_to_string,
    )
    .await
}

/// `Datetime.convert_to_export(value, record)`: the datetime in the client's
/// timezone, or `''`.
pub async fn datetime_convert_to_export(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    let display = datetime_convert_to_display_name(field, value, recs).await?;
    Ok(datetime_to_datetime(&display)?.map(Value::Datetime).unwrap_or(Value::Str(String::new())))
}

/// `Datetime.convert_to_display_name(value, record)`.
pub async fn datetime_convert_to_display_name(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    if !value.is_truthy() {
        return Ok(Value::Bool(false));
    }
    let dt = match value {
        Value::Datetime(dt) => *dt,
        other => {
            return Err(OdooError::internal(format!(
                "Datetime instance expected, got {}",
                other.py_repr()
            )))
        }
    };
    let _ = field;
    let local = datetime_context_timestamp(recs, dt).await?;
    Ok(Value::Str(local.format(DATETIME_FORMAT).to_string()))
}

/// `Datetime.expression_getter(field_expr)`: the getter used by the search
/// machinery; it needs the READ_GROUP constants and the tz handling of the
/// search unit (unit orm-search).
pub fn datetime_expression_getter(_field: &FieldDef, _field_expr: &str) -> OdooResult<crate::fields::ExpressionGetter> {
    todo!("TODO(port): fields_temporal.py:282 needs the READ_GROUP constants + tz handling of the search unit (unit orm-search)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// A registry with `res.partner(name)`, and a recordset with a `tz`
    /// context (so `env.tz()` does not need the database).
    fn test_recs(tz: &str) -> Records {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        class.fields.insert("date_deadline".into(), FieldDef::date("date_deadline"));
        class.fields.insert("create_date".into(), FieldDef::datetime("create_date"));
        registry.set_model("res.partner", Arc::new(class));
        let registry = Arc::new(registry);
        let cursor = odoo::sql_db::Cursor::detached("test_db");
        let mut context = Object::new();
        context.insert("tz".into(), Value::from(tz));
        let env = Environment::new(cursor, 2, context, false, registry).expect("environment");
        let class = env.registry().get_model("res.partner").expect("model registered");
        Records::new(env, class, vec![1_i64])
    }

    #[tokio::test]
    async fn test_date_to_date_and_to_string() {
        // falsy values: None
        for falsy in [&null, &v!(false), &Value::Str(String::new())] {
            assert_eq!(date_to_date(falsy).unwrap(), None);
        }
        // date values pass through; datetime values are truncated
        let d = NaiveDate::from_ymd_opt(2020, 4, 5).unwrap();
        assert_eq!(date_to_date(&Value::Date(d)).unwrap(), Some(d));
        let dt = NaiveDate::from_ymd_opt(2020, 4, 5).unwrap().and_hms_opt(10, 30, 45).unwrap();
        assert_eq!(date_to_date(&Value::Datetime(dt)).unwrap(), Some(d));
        // strings are parsed in the server format, extra chars truncated
        assert_eq!(date_to_date(&Value::Str("2020-04-05".into())).unwrap(), Some(d));
        assert_eq!(date_to_date(&Value::Str("2020-04-05T10:30:00".into())).unwrap(), Some(d));
        assert!(date_to_date(&Value::Str("2020-13-05".into())).is_err());
        assert!(date_to_date(&Value::Str("nonsense".into())).is_err());
        // to_string / from_string
        assert_eq!(date_to_string(&Value::Date(d)).unwrap(), Value::Str("2020-04-05".into()));
        assert_eq!(date_to_string(&Value::Datetime(dt)).unwrap(), Value::Str("2020-04-05".into()));
        assert_eq!(date_to_string(&null).unwrap(), Value::Bool(false));
        assert_eq!(date_from_string(&Value::Str("2020-04-05".into())).unwrap(), Some(d));
    }

    #[tokio::test]
    async fn test_datetime_to_datetime_and_to_string() {
        // falsy values: None
        for falsy in [&null, &v!(false), &Value::Str(String::new())] {
            assert_eq!(datetime_to_datetime(falsy).unwrap(), None);
        }
        // date values become midnight; datetime values pass through
        let d = NaiveDate::from_ymd_opt(2020, 4, 5).unwrap();
        let dt = d.and_hms_opt(10, 30, 45).unwrap();
        assert_eq!(datetime_to_datetime(&Value::Date(d)).unwrap(), Some(d.and_time(NaiveTime::MIN)));
        assert_eq!(datetime_to_datetime(&Value::Datetime(dt)).unwrap(), Some(dt));
        // partial string values, like "2020-04"
        assert_eq!(datetime_to_datetime(&Value::Str("2020".into())).unwrap(), Some(NaiveDate::from_ymd_opt(2020, 1, 1).unwrap().and_time(NaiveTime::MIN)));
        assert_eq!(datetime_to_datetime(&Value::Str("2020-04".into())).unwrap(), Some(NaiveDate::from_ymd_opt(2020, 4, 1).unwrap().and_time(NaiveTime::MIN)));
        assert_eq!(datetime_to_datetime(&Value::Str("2020-04-05".into())).unwrap(), Some(d.and_time(NaiveTime::MIN)));
        assert_eq!(datetime_to_datetime(&Value::Str("2020-04-05 10".into())).unwrap(), Some(d.and_hms_opt(10, 0, 0).unwrap()));
        assert_eq!(datetime_to_datetime(&Value::Str("2020-04-05 10:30".into())).unwrap(), Some(d.and_hms_opt(10, 30, 0).unwrap()));
        assert_eq!(datetime_to_datetime(&Value::Str("2020-04-05 10:30:45".into())).unwrap(), Some(dt));
        // bad lengths and bad values raise like strptime
        assert!(datetime_to_datetime(&Value::Str("2020-4".into())).is_err());
        assert!(datetime_to_datetime(&Value::Str("2020-04-05 10:".into())).is_err());
        assert!(datetime_to_datetime(&Value::Str("2020-04-05 10:30:45.123".into())).is_err());
        assert!(datetime_to_datetime(&Value::Str("2020-13-05 10:30:45".into())).is_err());
        // to_string / from_string
        assert_eq!(datetime_to_string(&Value::Datetime(dt)).unwrap(), Value::Str("2020-04-05 10:30:45".into()));
        assert_eq!(datetime_to_string(&Value::Date(d)).unwrap(), Value::Str("2020-04-05 00:00:00".into()));
        assert_eq!(datetime_to_string(&null).unwrap(), Value::Bool(false));
        assert_eq!(datetime_from_string(&Value::Str("2020-04-05 10:30:45".into())).unwrap(), Some(dt));
    }

    #[tokio::test]
    async fn test_date_and_datetime_conversions() {
        let recs = test_recs("UTC");
        let date_field = FieldDef::date("date_deadline");
        let dt_field = FieldDef::datetime("create_date");
        let d = NaiveDate::from_ymd_opt(2020, 4, 5).unwrap();
        let dt = d.and_hms_opt(10, 30, 45).unwrap();
        // cache: date objects, None for falsy
        assert_eq!(date_convert_to_cache(&date_field, &Value::Str("2020-04-05".into()), &recs, true).await.unwrap(), Value::Date(d));
        assert_eq!(date_convert_to_cache(&date_field, &null, &recs, true).await.unwrap(), null);
        assert_eq!(datetime_convert_to_cache(&dt_field, &Value::Str("2020-04-05 10:30:45".into()), &recs, true).await.unwrap(), Value::Datetime(dt));
        // record: the base implementation (False for None)
        let record_value = crate::fields::base_convert_to_record(&date_field, &null, &recs).await.unwrap();
        assert_eq!(record_value, Value::Bool(false));
        // export: the value, or ''
        assert_eq!(date_convert_to_export(&date_field, &Value::Date(d), &recs).await.unwrap(), Value::Date(d));
        assert_eq!(date_convert_to_export(&date_field, &null, &recs).await.unwrap(), Value::Str("".into()));
        // display name
        assert_eq!(date_convert_to_display_name(&date_field, &Value::Date(d), &recs).await.unwrap(), Value::Str("2020-04-05".into()));
        assert_eq!(date_convert_to_display_name(&date_field, &null, &recs).await.unwrap(), Value::Bool(false));
        assert_eq!(
            datetime_convert_to_display_name(&dt_field, &Value::Datetime(dt), &recs).await.unwrap(),
            Value::Str("2020-04-05 10:30:45".into())
        );
        assert_eq!(datetime_convert_to_display_name(&dt_field, &null, &recs).await.unwrap(), Value::Bool(false));
        // export of a datetime: parsed back from the display name (UTC here)
        assert_eq!(
            datetime_convert_to_export(&dt_field, &Value::Datetime(dt), &recs).await.unwrap(),
            Value::Datetime(dt)
        );
        assert_eq!(datetime_convert_to_export(&dt_field, &null, &recs).await.unwrap(), Value::Str("".into()));
    }

    #[tokio::test]
    async fn test_context_today_and_timestamp_with_timezone() {
        // context_today converts the current time to the client timezone;
        // Python takes `datetime.now()` — naive UTC on the server (TZ=UTC,
        // see patch_init) — and treats it as UTC, so the expected value is
        // computed from the UTC clock the same way
        let recs = test_recs("Asia/Tokyo");
        let today = date_context_today(&recs, None).await.unwrap();
        let now_utc = Utc::now().naive_utc();
        let expected = DateTime::<Utc>::from_naive_utc_and_offset(now_utc, Utc)
            .with_timezone(&chrono_tz::Asia::Tokyo)
            .date_naive();
        assert_eq!(today, expected);
        // with an explicit timestamp: 2020-04-05 20:00 UTC is 2020-04-06 in Tokyo
        let timestamp = NaiveDate::from_ymd_opt(2020, 4, 5).unwrap().and_hms_opt(20, 0, 0).unwrap();
        assert_eq!(date_context_today(&recs, Some(timestamp)).await.unwrap(), NaiveDate::from_ymd_opt(2020, 4, 6).unwrap());
        // context_timestamp converts a naive UTC datetime to the client tz
        let local = datetime_context_timestamp(&recs, timestamp).await.unwrap();
        assert_eq!(local.format(DATETIME_FORMAT).to_string(), "2020-04-06 05:00:00");
        // in UTC it stays the same day
        let recs = test_recs("UTC");
        let local = datetime_context_timestamp(&recs, timestamp).await.unwrap();
        assert_eq!(local.format(DATETIME_FORMAT).to_string(), "2020-04-05 20:00:00");
    }

    #[test]
    fn test_today_and_now() {
        // Date.today() is today; Datetime.now() has no microseconds;
        // Datetime.today() is midnight (the server clock is UTC, TZ=UTC)
        assert_eq!(date_today(), Utc::now().date_naive());
        let now = datetime_now();
        assert_eq!(now.nanosecond(), 0);
        let today = datetime_today();
        assert_eq!((today.hour(), today.minute(), today.second()), (0, 0, 0));
        assert_eq!(today.date(), now.date());
    }

    #[tokio::test]
    async fn test_expression_property_values() {
        let recs = test_recs("UTC");
        let date_field = recs.class().field("date_deadline").expect("date field").clone();
        let dt_field = recs.class().field("create_date").expect("datetime field").clone();
        let dt = NaiveDate::from_ymd_opt(2020, 4, 5).unwrap().and_hms_opt(10, 30, 45).unwrap();
        let value = Value::Datetime(dt);
        // 2020-04-05 is a Sunday: isoweekday() == 7, %7 == 0; ISO week 14;
        // day of year 96; quarter 2
        assert_eq!(base_date_expression_property_value(&dt_field, "year_number", &value).unwrap(), Value::Int(2020));
        assert_eq!(base_date_expression_property_value(&dt_field, "quarter_number", &value).unwrap(), Value::Int(2));
        assert_eq!(base_date_expression_property_value(&dt_field, "month_number", &value).unwrap(), Value::Int(4));
        assert_eq!(base_date_expression_property_value(&dt_field, "iso_week_number", &value).unwrap(), Value::Int(14));
        assert_eq!(base_date_expression_property_value(&dt_field, "day_of_year", &value).unwrap(), Value::Int(96));
        assert_eq!(base_date_expression_property_value(&dt_field, "day_of_month", &value).unwrap(), Value::Int(5));
        assert_eq!(base_date_expression_property_value(&dt_field, "day_of_week", &value).unwrap(), Value::Int(0));
        assert_eq!(base_date_expression_property_value(&dt_field, "hour_number", &value).unwrap(), Value::Int(10));
        assert_eq!(base_date_expression_property_value(&dt_field, "minute_number", &value).unwrap(), Value::Int(30));
        assert_eq!(base_date_expression_property_value(&dt_field, "second_number", &value).unwrap(), Value::Int(45));
        assert_eq!(base_date_expression_property_value(&dt_field, "tz", &value).unwrap(), value);
        // on a date field, the time properties are always 0
        assert_eq!(base_date_expression_property_value(&date_field, "hour_number", &value).unwrap(), Value::Int(0));
        assert_eq!(base_date_expression_property_value(&date_field, "second_number", &value).unwrap(), Value::Int(0));
        // unsupported granularity
        assert!(base_date_expression_property_value(&dt_field, "nonsense", &value).is_err());
    }
}
