//! The date / datetime value conversions and optimizations of
//! `odoo/orm/domains.py` (unit: orm-domain): `_value_to_date`,
//! `_value_to_datetime`, and the `date` / `datetime` field-type
//! optimizations.
//!
//! The Python functions read `model.env` for the user timezone, the
//! transaction "now" and the lang-aware date parsing; the port takes the
//! recordset as an explicit `env` parameter and resolves all of those from it
//! (`env.env().tz()`, `env.cr().now()`, `parse_date(value, now, week_start)`
//! — with the Monday week start, since the per-lang `week_start` is not
//! resolvable yet, see the status file).

use chrono::{DateTime, Datelike, NaiveDateTime, NaiveTime, TimeZone, Timelike};
use chrono_tz::Tz;

use odoo::prelude::*;

use odoo_tools::date_utils::{parse_date, parse_iso_date, DateOrDatetime};

use super::domain::{condition_from, Domain, DomainCondition};
use super::value::{CondValue, OrderedSet};
use crate::fields::BoxedFieldFuture;
use crate::records::Records;

/// The transaction "now" of the environment, in the user timezone
/// (`date_utils.parse_date` wants an aware `now`).
async fn env_now(env: &Records) -> OdooResult<DateTime<Tz>> {
    let tz = env.env().tz();
    let now = env.env().cr().now().await?;
    Ok(tz.from_utc_datetime(&now))
}

/// The user timezone of the environment (defaults to UTC, like
/// `Environment::tz`).
fn env_tz(env: &Records) -> Tz {
    env.env().tz()
}

/// Python `parse_date`'s head: `re.match(r'\d+-', value)` — an ISO-prefixed
/// string is handled by `parse_iso_date` alone (no environment needed);
/// anything else is a relative/technical term and needs the environment's
/// "now".
fn starts_with_iso(value: &str) -> bool {
    let mut chars = value.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_digit()) {
        return false;
    }
    for c in chars {
        if c == '-' {
            return true;
        }
        if !c.is_ascii_digit() {
            return false;
        }
    }
    false
}

/// `_value_to_date(value, env, iso_only=False)`: cast a value into a date.
pub(super) fn _value_to_date<'a>(
    value: &'a CondValue,
    env: Option<&'a Records>,
    iso_only: bool,
) -> BoxedFieldFuture<'a, CondValue> {
    Box::pin(_value_to_date_inner(value, env, iso_only))
}

async fn _value_to_date_inner(
    value: &CondValue,
    env: Option<&Records>,
    iso_only: bool,
) -> OdooResult<CondValue> {
    // check datetime first, because it's a subclass of date
    match value {
        CondValue::Set(set) => {
            let mut result = OrderedSet::default();
            for item in set.iter() {
                match _value_to_date(&CondValue::Value(item.clone()), env, iso_only).await? {
                    CondValue::Value(v) => result.add(v),
                    _ => return Err(OdooError::internal("unexpected nested date value")),
                }
            }
            Ok(CondValue::Set(result))
        }
        CondValue::Value(v) if matches!(v, Value::Array(_) | Value::Tuple(_)) => {
            let items = match v {
                Value::Array(items) | Value::Tuple(items) => items,
                _ => unreachable!(),
            };
            let mut result = OrderedSet::default();
            for item in items {
                match _value_to_date(&CondValue::Value(item.clone()), env, iso_only).await? {
                    CondValue::Value(v) => result.add(v),
                    _ => return Err(OdooError::internal("unexpected nested date value")),
                }
            }
            Ok(CondValue::Set(result))
        }
        CondValue::Value(v) => match v {
            Value::Datetime(dt) => Ok(CondValue::Value(Value::Date(dt.date()))),
            Value::Date(_) | Value::Bool(false) => Ok(value.clone()),
            Value::Null => Ok(CondValue::Value(Value::Bool(false))), // Python `value is False` / None
            Value::Str(s) => {
                let s = s.clone();
                if iso_only {
                    return match parse_iso_date(&s) {
                        Ok(DateOrDatetime::Date(d)) => {
                            _value_to_date(&CondValue::Value(Value::Date(d)), env, iso_only).await
                        }
                        Ok(DateOrDatetime::Datetime(dt)) => {
                            _value_to_date(&CondValue::Value(Value::Datetime(dt)), env, iso_only).await
                        }
                        Err(_) => {
                            // check format: parse_date(value, env) raises when
                            // the string is not a date, and the raw string is
                            // kept otherwise
                            let Some(env) = env else {
                                todo!("TODO(port): orm/domains.py:1602 needs the env for parse_date — no environment on this call path")
                            };
                            let now = env_now(env).await?;
                            let week_start = 0; // Monday; the lang week_start is not resolvable yet
                            parse_date(&s, now, week_start)?;
                            Ok(CondValue::Value(Value::Str(s)))
                        }
                    };
                }
                // Python: value = parse_date(value, env) — parse_date itself
                // uses parse_iso_date for `\d+-`-prefixed strings (no env
                // needed), then _value_to_date casts a naive-UTC datetime into
                // the user's timezone before taking the date
                if starts_with_iso(&s) {
                    match parse_iso_date(&s) {
                        Ok(DateOrDatetime::Date(d)) => {
                            return _value_to_date(&CondValue::Value(Value::Date(d)), env, iso_only).await;
                        }
                        Ok(DateOrDatetime::Datetime(dtv)) => {
                            let local = match env {
                                Some(env) => env_tz(env).from_utc_datetime(&dtv).date_naive(),
                                None => dtv.date(),
                            };
                            return _value_to_date(&CondValue::Value(Value::Date(local)), env, iso_only).await;
                        }
                        Err(_) => {}
                    }
                }
                let Some(env) = env else {
                    todo!("TODO(port): orm/domains.py:1606 needs the env for parse_date — no environment on this call path")
                };
                let now = env_now(env).await?;
                let tz = env_tz(env);
                let week_start = 0; // Monday; the lang week_start is not resolvable yet
                match parse_date(&s, now, week_start)? {
                    DateOrDatetime::Date(d) => {
                        _value_to_date(&CondValue::Value(Value::Date(d)), Some(env), iso_only).await
                    }
                    DateOrDatetime::Datetime(dtv) => {
                        // value.replace(tzinfo=timezone.utc).astimezone(env.tz).date()
                        let local = tz.from_utc_datetime(&dtv).date_naive();
                        _value_to_date(&CondValue::Value(Value::Date(local)), Some(env), iso_only).await
                    }
                }
            }
            other => Err(OdooError::internal(format!("Failed to cast {} into a date", other.py_repr()))),
        },
        _ => Err(OdooError::internal("Failed to cast the value into a date")),
    }
}

/// `_value_to_datetime(value, env, iso_only=False)`: convert a value(s) to
/// datetime. Returns the converted value and a boolean indicating that all
/// input values were dates (they are handled differently during rewrites).
pub(super) fn _value_to_datetime<'a>(
    value: &'a CondValue,
    env: Option<&'a Records>,
    iso_only: bool,
) -> BoxedFieldFuture<'a, (CondValue, bool)> {
    Box::pin(_value_to_datetime_inner(value, env, iso_only))
}

async fn _value_to_datetime_inner(
    value: &CondValue,
    env: Option<&Records>,
    iso_only: bool,
) -> OdooResult<(CondValue, bool)> {
    match value {
        CondValue::Set(set) => {
            let mut result = OrderedSet::default();
            let mut all_dates = true;
            for item in set.iter() {
                let (converted, is_date) =
                    _value_to_datetime(&CondValue::Value(item.clone()), env, iso_only).await?;
                match converted {
                    CondValue::Value(v) => result.add(v),
                    _ => return Err(OdooError::internal("unexpected nested datetime value")),
                }
                all_dates = all_dates && is_date;
            }
            Ok((CondValue::Set(result), all_dates))
        }
        CondValue::Value(v) if matches!(v, Value::Array(_) | Value::Tuple(_)) => {
            let items = match v {
                Value::Array(items) | Value::Tuple(items) => items,
                _ => unreachable!(),
            };
            let mut result = OrderedSet::default();
            let mut all_dates = true;
            for item in items {
                let (converted, is_date) =
                    _value_to_datetime(&CondValue::Value(item.clone()), env, iso_only).await?;
                match converted {
                    CondValue::Value(v) => result.add(v),
                    _ => return Err(OdooError::internal("unexpected nested datetime value")),
                }
                all_dates = all_dates && is_date;
            }
            Ok((CondValue::Set(result), all_dates))
        }
        CondValue::Value(v) => match v {
            Value::Bool(false) | Value::Null => Ok((CondValue::Value(Value::Bool(false)), true)),
            Value::Datetime(dt) => {
                // Python: cast tz-aware datetimes to naive UTC (with a
                // warning) — `Value::Datetime` is always naive here
                Ok((CondValue::Value(Value::Datetime(*dt)), false))
            }
            Value::Str(s) => {
                let s = s.clone();
                if iso_only {
                    return match parse_iso_date(&s) {
                        // Python: value = parse_iso_date(value) then
                        // _value_to_datetime(value, env) — a parsed date goes
                        // through the date branch (is_date=True)
                        Ok(DateOrDatetime::Date(d)) => {
                            let (converted, is_date) =
                                _value_to_datetime(&CondValue::Value(Value::Date(d)), env, iso_only).await?;
                            Ok((converted, is_date))
                        }
                        Ok(DateOrDatetime::Datetime(dtv)) => {
                            Ok((CondValue::Value(Value::Datetime(dtv)), false))
                        }
                        Err(_) => {
                            // check formatting: _value_to_datetime(parse_date(value, env), env)
                            let Some(env) = env else {
                                todo!("TODO(port): orm/domains.py:1666 needs the env for parse_date — no environment on this call path")
                            };
                            let now = env_now(env).await?;
                            let week_start = 0; // Monday; the lang week_start is not resolvable yet
                            match parse_date(&s, now, week_start) {
                                Ok(parsed) => {
                                    let (_, is_date) =
                                        _value_to_datetime(
                                            &CondValue::from_value(parsed_to_value(parsed)),
                                            Some(env),
                                            iso_only,
                                        )
                                        .await?;
                                    Ok((CondValue::Value(Value::Str(s)), is_date))
                                }
                                Err(err) => Err(err),
                            }
                        }
                    };
                }
                // Python: value = parse_date(value, env) — ISO-prefixed
                // strings are handled by parse_iso_date alone
                if starts_with_iso(&s) {
                    match parse_iso_date(&s) {
                        Ok(DateOrDatetime::Date(d)) => {
                            return _value_to_datetime(&CondValue::Value(Value::Date(d)), env, iso_only).await;
                        }
                        Ok(DateOrDatetime::Datetime(dtv)) => {
                            return Ok((CondValue::Value(Value::Datetime(dtv)), false));
                        }
                        Err(_) => {}
                    }
                }
                let Some(env) = env else {
                    todo!("TODO(port): orm/domains.py:1669 needs the env for parse_date — no environment on this call path")
                };
                let now = env_now(env).await?;
                let week_start = 0; // Monday; the lang week_start is not resolvable yet
                let parsed = parse_date(&s, now, week_start)?;
                _value_to_datetime(&CondValue::from_value(parsed_to_value(parsed)), Some(env), iso_only).await
            }
            Value::Date(d) => {
                let value = NaiveDateTime::new(*d, NaiveTime::MIN);
                // Python: `if value.year not in (1, 9999) and env.tz != UTC` —
                // shift to UTC with the user timezone
                let value = match env {
                    Some(env) => {
                        let tz = env_tz(env);
                        if value.year() != 1 && value.year() != 9999 && tz != chrono_tz::UTC {
                            tz.from_local_datetime(&value)
                                .earliest()
                                .map(|localized| localized.with_timezone(&chrono::Utc).naive_utc())
                                .unwrap_or(value)
                        } else {
                            value
                        }
                    }
                    None => value,
                };
                Ok((CondValue::Value(Value::Datetime(value)), true))
            }
            other => Err(OdooError::internal(format!("Failed to cast {} into a datetime", other.py_repr()))),
        },
        _ => Err(OdooError::internal("Failed to cast the value into a datetime")),
    }
}

/// The `DateOrDatetime` of `parse_date` as a dynamic value.
fn parsed_to_value(parsed: DateOrDatetime) -> Value {
    match parsed {
        DateOrDatetime::Date(d) => Value::Date(d),
        DateOrDatetime::Datetime(dt) => Value::Datetime(dt),
    }
}

/// Whether the condition operates on a plain date/datetime comparison (the
/// operators the temporal optimizations handle, and a non-path field).
fn applies(condition: &DomainCondition) -> bool {
    matches!(condition.operator.as_str(), "in" | "not in" | ">" | "<" | "<=" | ">=")
        && !condition.field_expr.contains('.')
}

/// Make sure we have a date type in the value (`_optimize_type_date`).
pub(super) fn _optimize_type_date<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        if !applies(condition) {
            return Ok(Domain::Condition(condition.clone()));
        }
        let value = _value_to_date(&condition.value, Some(model), true).await?;
        let is_false = matches!(&value, CondValue::Value(Value::Bool(false)));
        let comparison = condition.operator.starts_with('<') || condition.operator.starts_with('>');
        if is_false && comparison {
            // comparison to False results in an empty domain
            return Ok(Domain::false_());
        }
        Ok(condition_from(condition.field_expr.clone(), condition.operator.clone(), value))
    })
}

/// Expand relative date strings (`_optimize_type_date_relative`).
pub(super) fn _optimize_type_date_relative<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        if !applies(condition) {
            return Ok(Domain::Condition(condition.clone()));
        }
        let is_relative =
            matches!(condition.value.as_value(), Some(Value::Str(_))) || matches!(condition.value, CondValue::Set(_));
        if !is_relative {
            return Ok(Domain::Condition(condition.clone()));
        }
        let value = _value_to_date(&condition.value, Some(model), false).await?;
        Ok(condition_from(condition.field_expr.clone(), condition.operator.clone(), value))
    })
}

/// Make sure we have a datetime type in the value (`_optimize_type_datetime`).
pub(super) fn _optimize_type_datetime<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let field_expr = condition.field_expr.clone();
        if !applies(condition) {
            return Ok(Domain::Condition(condition.clone()));
        }
        let (value, is_date) = _value_to_datetime(&condition.value, Some(model), true).await?;

        // Handle inequality
        if condition.operator.starts_with('<') || condition.operator.starts_with('>') {
            let CondValue::Value(value) = &value else {
                return Ok(Domain::Condition(condition.clone()));
            };
            if matches!(value, Value::Bool(false)) {
                return Ok(Domain::false_());
            }
            let Value::Datetime(value) = value else {
                return Ok(Domain::Condition(condition.clone()));
            };
            let mut value = *value;
            let subsec_nanos = value.nanosecond() as i64;
            if subsec_nanos != 0 {
                // Python: value.replace(microsecond=0) — drop the whole
                // sub-second part
                debug_assert!(!is_date, "date don't have microseconds");
                value -= chrono::Duration::nanoseconds(subsec_nanos);
            }
            let delta = if is_date { chrono::Duration::days(1) } else { chrono::Duration::seconds(1) };
            let mut operator = condition.operator.clone();
            if operator == ">" {
                let Some(shifted) = value.checked_add_signed(delta) else {
                    // higher than max, not possible
                    return Ok(Domain::false_());
                };
                value = shifted;
                operator = ">=".to_string();
            } else if operator == "<=" {
                let Some(shifted) = value.checked_add_signed(delta) else {
                    // lower than max, just check if field is set
                    return Ok(condition_from(field_expr, "!=", CondValue::from_value(Value::Bool(false))));
                };
                value = shifted;
                operator = "<".to_string();
            }
            return Ok(condition_from(field_expr, operator, CondValue::Value(Value::Datetime(value))));
        }

        // Handle equality: compare to the whole second
        if matches!(condition.operator.as_str(), "in" | "not in") {
            let items = value.as_value_list();
            if items.iter().any(|v| matches!(v, Value::Datetime(_))) {
                let second = chrono::Duration::seconds(1);
                let mut terms: Vec<Domain> = Vec::new();
                for v in items {
                    if let Value::Datetime(v) = v {
                        // Python: v.replace(microsecond=0)
                        let start = v - chrono::Duration::nanoseconds(v.nanosecond() as i64);
                        let lower =
                            condition_from(field_expr.clone(), ">=", CondValue::from_value(Value::Datetime(start)));
                        let upper = condition_from(
                            field_expr.clone(),
                            "<",
                            CondValue::from_value(Value::Datetime(start + second)),
                        );
                        terms.push(lower.and_(upper));
                    } else {
                        terms.push(condition_from(field_expr.clone(), "=", CondValue::Value(v.clone())));
                    }
                }
                let domain = Domain::or_all(terms);
                return Ok(if condition.operator == "not in" { domain.not() } else { domain });
            }
        }

        Ok(condition_from(field_expr, condition.operator.clone(), value))
    })
}

/// Expand relative datetime strings (`_optimize_type_datetime_relative`).
pub(super) fn _optimize_type_datetime_relative<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        if !applies(condition) {
            return Ok(Domain::Condition(condition.clone()));
        }
        let is_relative =
            matches!(condition.value.as_value(), Some(Value::Str(_))) || matches!(condition.value, CondValue::Set(_));
        if !is_relative {
            return Ok(Domain::Condition(condition.clone()));
        }
        let (value, _is_date) = _value_to_datetime(&condition.value, Some(model), false).await?;
        Ok(condition_from(condition.field_expr.clone(), condition.operator.clone(), value))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::domain::NaryKind;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use chrono::NaiveDate;
    use std::sync::Arc as StdArc;

    fn date(y: i32, m: u32, d: u32) -> Value {
        Value::Date(NaiveDate::from_ymd_opt(y, m, d).unwrap())
    }

    fn dt(y: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> Value {
        Value::Datetime(NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, mi, s).unwrap())
    }

    fn as_date(value: &CondValue) -> Value {
        value.as_value().expect("a plain value").clone()
    }

    /// The test model ('due' date, 'created' datetime).
    fn model() -> Records {
        let mut registry = Registry::init("temporal_test_db", Vec::new());
        let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("due".into(), FieldDef::date("due"));
        class.fields.insert("created".into(), FieldDef::datetime("created"));
        registry.models.insert("test.model".into(), StdArc::new(class));
        let registry = StdArc::new(registry);
        let env = Environment::detached(StdArc::clone(&registry));
        env.model("test.model")
    }

    #[tokio::test]
    async fn value_to_date() {
        let model = model();
        // datetime → date
        let value = CondValue::from_value(dt(2020, 1, 2, 3, 4, 5));
        assert_eq!(as_date(&_value_to_date(&value, Some(&model), true).await.unwrap()), date(2020, 1, 2));
        // date stays
        let value = CondValue::from_value(date(2020, 1, 2));
        assert_eq!(as_date(&_value_to_date(&value, Some(&model), true).await.unwrap()), date(2020, 1, 2));
        // False stays False
        let value = CondValue::from_value(Value::Bool(false));
        assert_eq!(
            as_date(&_value_to_date(&value, Some(&model), true).await.unwrap()),
            Value::Bool(false)
        );
        // ISO strings
        let value = CondValue::from_value(Value::from("2020-01-02"));
        assert_eq!(as_date(&_value_to_date(&value, Some(&model), true).await.unwrap()), date(2020, 1, 2));
        let value = CondValue::from_value(Value::from("2020-01-02T03:04:05"));
        assert_eq!(as_date(&_value_to_date(&value, Some(&model), true).await.unwrap()), date(2020, 1, 2));
        // collections → sets
        let value = CondValue::from_value(Value::from_vec([date(2020, 1, 2), Value::Bool(false)]));
        let converted = _value_to_date(&value, Some(&model), true).await.unwrap();
        let CondValue::Set(set) = converted else { panic!("expected a set") };
        assert_eq!(set.len(), 2);
        // garbage
        let value = CondValue::from_value(Value::Int(3));
        assert!(_value_to_date(&value, Some(&model), true).await.is_err());
    }

    #[tokio::test]
    async fn value_to_datetime() {
        let model = model();
        // False → (False, is_date=True)
        let value = CondValue::from_value(Value::Bool(false));
        let (converted, is_date) = _value_to_datetime(&value, Some(&model), true).await.unwrap();
        assert_eq!(as_date(&converted), Value::Bool(false));
        assert!(is_date);
        // datetime → (datetime, is_date=False)
        let value = CondValue::from_value(dt(2020, 1, 2, 3, 4, 5));
        let (converted, is_date) = _value_to_datetime(&value, Some(&model), true).await.unwrap();
        assert_eq!(as_date(&converted), dt(2020, 1, 2, 3, 4, 5));
        assert!(!is_date);
        // date → midnight (is_date=True)
        let value = CondValue::from_value(date(2020, 1, 2));
        let (converted, is_date) = _value_to_datetime(&value, Some(&model), true).await.unwrap();
        assert_eq!(as_date(&converted), dt(2020, 1, 2, 0, 0, 0));
        assert!(is_date);
        // ISO datetime string → (datetime, is_date=False)
        let value = CondValue::from_value(Value::from("2020-01-02T03:04:05"));
        let (converted, is_date) = _value_to_datetime(&value, Some(&model), true).await.unwrap();
        assert_eq!(as_date(&converted), dt(2020, 1, 2, 3, 4, 5));
        assert!(!is_date);
        // ISO date string → midnight (is_date=True)
        let value = CondValue::from_value(Value::from("2020-01-02"));
        let (converted, is_date) = _value_to_datetime(&value, Some(&model), true).await.unwrap();
        assert_eq!(as_date(&converted), dt(2020, 1, 2, 0, 0, 0));
        assert!(is_date);
        // collections: all_dates only when every item is a date
        let value = CondValue::from_value(Value::from_vec([date(2020, 1, 2), dt(2020, 1, 2, 3, 4, 5)]));
        let (converted, is_date) = _value_to_datetime(&value, Some(&model), true).await.unwrap();
        let CondValue::Set(set) = converted else { panic!("expected a set") };
        assert_eq!(set.len(), 2);
        assert!(!is_date);
        // garbage
        let value = CondValue::from_value(Value::Int(3));
        assert!(_value_to_datetime(&value, Some(&model), true).await.is_err());
    }

    #[tokio::test]
    async fn optimize_type_date() {
        let model = model();
        // ('due', '>', '2020-01-01') → ('due', '>', date)
        let condition = DomainCondition::new("due", ">", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_date(&condition, &model).await.unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, ">");
        assert_eq!(c.value.as_value(), Some(&date(2020, 1, 1)));
        // ('due', '>', False) → FALSE
        let condition = DomainCondition::new("due", ">", CondValue::from_value(Value::Bool(false)));
        assert_eq!(_optimize_type_date(&condition, &model).await.unwrap(), Domain::false_());
        // ('due', '=', False) unchanged (not a comparison)
        let condition = DomainCondition::new("due", "=", CondValue::from_value(Value::Bool(false)));
        let domain = _optimize_type_date(&condition, &model).await.unwrap();
        assert_eq!(domain.as_condition().unwrap().value.as_value(), Some(&Value::Bool(false)));
        // ('due', '<=', datetime) → date
        let condition = DomainCondition::new("due", "<=", CondValue::from_value(dt(2020, 1, 2, 3, 4, 5)));
        let domain = _optimize_type_date(&condition, &model).await.unwrap();
        assert_eq!(domain.as_condition().unwrap().value.as_value(), Some(&date(2020, 1, 2)));
        // paths are left alone
        let condition = DomainCondition::new("d.e", ">", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_date(&condition, &model).await.unwrap();
        assert!(matches!(&domain.as_condition().unwrap().value, CondValue::Value(Value::Str(_))));
        // unsupported operators left alone
        let condition = DomainCondition::new("due", "like", CondValue::from_value(Value::from("x")));
        let domain = _optimize_type_date(&condition, &model).await.unwrap();
        assert_eq!(domain.as_condition().unwrap().operator, "like");
    }

    #[tokio::test]
    async fn optimize_type_datetime_inequality() {
        let model = model();
        // ('created', '>', '2020-01-01') → ('created', '>=', 2020-01-02
        // 00:00:00): the value is a date, the next possible datetime is one
        // day later
        let condition = DomainCondition::new("created", ">", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_datetime(&condition, &model).await.unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, ">=");
        assert_eq!(c.value.as_value(), Some(&dt(2020, 1, 2, 0, 0, 0)));
        // ('created', '<=', '2020-01-01') → ('created', '<', 2020-01-02 00:00:00)
        let condition = DomainCondition::new("created", "<=", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_datetime(&condition, &model).await.unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, "<");
        assert_eq!(c.value.as_value(), Some(&dt(2020, 1, 2, 0, 0, 0)));
        // ('created', '<', '2020-01-01') → ('created', '<', 2020-01-01 00:00:00)
        let condition = DomainCondition::new("created", "<", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_datetime(&condition, &model).await.unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, "<");
        assert_eq!(c.value.as_value(), Some(&dt(2020, 1, 1, 0, 0, 0)));
        // ('created', '>', '2020-01-01T10:30:00.5') → truncate to the second,
        // one second later
        let condition =
            DomainCondition::new("created", ">", CondValue::from_value(Value::from("2020-01-01T10:30:00.5")));
        let domain = _optimize_type_datetime(&condition, &model).await.unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, ">=");
        assert_eq!(c.value.as_value(), Some(&dt(2020, 1, 1, 10, 30, 1)));
        // ('created', '>=', False) → FALSE
        let condition = DomainCondition::new("created", ">=", CondValue::from_value(Value::Bool(false)));
        assert_eq!(_optimize_type_datetime(&condition, &model).await.unwrap(), Domain::false_());
    }

    #[tokio::test]
    async fn optimize_type_datetime_in() {
        let model = model();
        // ('created', 'in', ['2020-01-01T10:30:00.5']) → ('created', '>=
        // 10:30:00' & '< 10:30:01')
        let condition = DomainCondition::new(
            "created",
            "in",
            CondValue::from_value(Value::from_vec([Value::from("2020-01-01T10:30:00.5")])),
        );
        let domain = _optimize_type_datetime(&condition, &model).await.unwrap();
        let nary = domain.as_nary().expect("an AND of the range");
        assert_eq!(nary.kind, NaryKind::And);
        assert_eq!(nary.children.len(), 2);
        let lower = nary.children[0].as_condition().unwrap();
        let upper = nary.children[1].as_condition().unwrap();
        assert_eq!(
            (lower.operator.as_str(), lower.value.as_value()),
            (">=", Some(&dt(2020, 1, 1, 10, 30, 0)))
        );
        assert_eq!(
            (upper.operator.as_str(), upper.value.as_value()),
            ("<", Some(&dt(2020, 1, 1, 10, 30, 1)))
        );
        // 'not in' negates the whole range — Python: domain = ~domain, and the
        // range is an nary, so ~ gives an OR of the inverted conditions
        let condition = DomainCondition::new(
            "created",
            "not in",
            CondValue::from_value(Value::from_vec([Value::from("2020-01-01T10:30:00.5")])),
        );
        let domain = _optimize_type_datetime(&condition, &model).await.unwrap();
        let nary = domain.as_nary().expect("an OR of the inverted range");
        assert_eq!(nary.kind, NaryKind::Or);
        assert_eq!(nary.children.len(), 2);
        // plain (non-datetime) values in the set stay as 'in'
        let condition = DomainCondition::new(
            "created",
            "in",
            CondValue::from_value(Value::from_vec([Value::Bool(false)])),
        );
        let domain = _optimize_type_datetime(&condition, &model).await.unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, "in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.contains(&Value::Bool(false))));
    }

    #[tokio::test]
    async fn relative_optimizations_expand_dates() {
        let model = model();
        // ('due', '>', '2020-01-01') at the dynamic level: ISO strings are
        // parsed (relative terms like '+3d' resolve against the env "now" —
        // covered by the same code path)
        let condition = DomainCondition::new("due", ">", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_date_relative(&condition, &model).await.unwrap();
        assert_eq!(domain.as_condition().unwrap().value.as_value(), Some(&date(2020, 1, 1)));
        // non-relative values are left alone
        let condition = DomainCondition::new("due", ">", CondValue::from_value(date(2020, 1, 1)));
        let domain = _optimize_type_date_relative(&condition, &model).await.unwrap();
        assert_eq!(domain.as_condition().unwrap().value.as_value(), Some(&date(2020, 1, 1)));
        // datetime expansion
        let condition =
            DomainCondition::new("created", ">", CondValue::from_value(Value::from("2020-01-01T10:30:00")));
        let domain = _optimize_type_datetime_relative(&condition, &model).await.unwrap();
        assert_eq!(domain.as_condition().unwrap().value.as_value(), Some(&dt(2020, 1, 1, 10, 30, 0)));
    }
}
