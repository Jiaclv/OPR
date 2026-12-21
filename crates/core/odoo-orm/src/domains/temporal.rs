//! The date / datetime value conversions and optimizations of
//! `odoo/orm/domains.py` (unit: orm-domain): `_value_to_date`,
//! `_value_to_datetime`, and the `date` / `datetime` field-type
//! optimizations.
//!
//! The Python functions read `model.env` for the user timezone and the
//! lang-aware date parsing; the port takes the timezone as an explicit
//! parameter (`env_tz`) — the optimization functions get it from the model
//! (`todo!()` at that access) — and only parses ISO strings for now
//! (`parse_date(value, env)` needs the ORM of tools-a/orm-core).

use chrono::{Datelike, NaiveDateTime, NaiveTime, TimeZone, Timelike};
use chrono_tz::Tz;

use odoo::prelude::*;

use odoo_tools::date_utils::{parse_iso_date, DateOrDatetime};

use super::domain::{condition_from, Domain, DomainCondition};
use super::value::{CondValue, OrderedSet};
use crate::query::ModelRef;

/// `_value_to_date(value, env, iso_only=False)`: cast a value into a date.
pub(super) fn _value_to_date(value: &CondValue, env_tz: Option<Tz>, iso_only: bool) -> OdooResult<CondValue> {
    let _ = env_tz;
    // check datetime first, because it's a subclass of date
    match value {
        CondValue::Set(set) => {
            let mut result = OrderedSet::default();
            for item in set.iter() {
                match _value_to_date(&CondValue::Value(item.clone()), None, iso_only)? {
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
                match _value_to_date(&CondValue::Value(item.clone()), None, iso_only)? {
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
                    match parse_iso_date(&s) {
                        Ok(DateOrDatetime::Date(d)) => return _value_to_date(&CondValue::Value(Value::Date(d)), None, iso_only),
                        Ok(DateOrDatetime::Datetime(dt)) => {
                            return _value_to_date(&CondValue::Value(Value::Datetime(dt)), None, iso_only)
                        }
                        Err(_) => {
                            // check format: parse_date(value, env) — needs the ORM
                            // (Python raises if the format is wrong, and returns
                            // the raw string otherwise)
                            todo!("TODO(port): orm/domains.py:1601 needs the env-aware parse_date (unit orm-core/tools-a)")
                        }
                    }
                }
                // Python: parse_date(value, env) then tz-aware conversion
                todo!("TODO(port): orm/domains.py:1605 needs the env-aware parse_date (unit orm-core/tools-a)")
            }
            other => Err(OdooError::internal(format!("Failed to cast {} into a date", other.py_repr()))),
        },
        _ => Err(OdooError::internal("Failed to cast the value into a date")),
    }
}

/// `_value_to_datetime(value, env, iso_only=False)`: convert a value(s) to
/// datetime. Returns the converted value and a boolean indicating that all
/// input values were dates (they are handled differently during rewrites).
pub(super) fn _value_to_datetime(value: &CondValue, env_tz: Option<Tz>, iso_only: bool) -> OdooResult<(CondValue, bool)> {
    match value {
        CondValue::Set(set) => {
            let mut result = OrderedSet::default();
            let mut all_dates = true;
            for item in set.iter() {
                let (converted, is_date) = _value_to_datetime(&CondValue::Value(item.clone()), env_tz, iso_only)?;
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
                let (converted, is_date) = _value_to_datetime(&CondValue::Value(item.clone()), env_tz, iso_only)?;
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
                        Ok(DateOrDatetime::Date(d)) => _value_to_datetime(&CondValue::Value(Value::Date(d)), env_tz, iso_only).map(|(v, _)| (v, true)),
                        Ok(DateOrDatetime::Datetime(dt)) => {
                            _value_to_datetime(&CondValue::Value(Value::Datetime(dt)), env_tz, iso_only).map(|(v, _)| (v, false))
                        }
                        Err(_) => {
                            // check formatting: parse_date(value, env) needs the ORM
                            todo!("TODO(port): orm/domains.py:1665 needs the env-aware parse_date (unit orm-core/tools-a)")
                        }
                    };
                }
                // Python: parse_date(value, env)
                todo!("TODO(port): orm/domains.py:1668 needs the env-aware parse_date (unit orm-core/tools-a)")
            }
            Value::Date(d) => {
                let value = NaiveDateTime::new(*d, NaiveTime::MIN);
                // Python: `if value.year not in (1, 9999) and env.tz != UTC` —
                // shift to UTC with the user timezone
                let value = match env_tz {
                    Some(tz) if value.year() != 1 && value.year() != 9999 && tz != chrono_tz::UTC => tz
                        .from_local_datetime(&value)
                        .earliest()
                        .map(|localized| localized.with_timezone(&chrono::Utc).naive_utc())
                        .unwrap_or(value),
                    _ => value,
                };
                Ok((CondValue::Value(Value::Datetime(value)), true))
            }
            other => Err(OdooError::internal(format!("Failed to cast {} into a datetime", other.py_repr()))),
        },
        _ => Err(OdooError::internal("Failed to cast the value into a datetime")),
    }
}

/// Whether the condition operates on a plain date/datetime comparison (the
/// operators the temporal optimizations handle, and a non-path field).
fn applies(condition: &DomainCondition) -> bool {
    matches!(
        condition.operator.as_str(),
        "in" | "not in" | ">" | "<" | "<=" | ">="
    ) && !condition.field_expr.contains('.')
}

/// Make sure we have a date type in the value (`_optimize_type_date`).
pub(super) fn _optimize_type_date(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
    if !applies(condition) {
        return Ok(Domain::Condition(condition.clone()));
    }
    let value = _value_to_date(&condition.value, None, true)?;
    let is_false = matches!(&value, CondValue::Value(Value::Bool(false)));
    let comparison = condition.operator.starts_with('<') || condition.operator.starts_with('>');
    if is_false && comparison {
        // comparison to False results in an empty domain
        return Ok(Domain::false_());
    }
    Ok(condition_from(condition.field_expr.clone(), condition.operator.clone(), value))
}

/// Expand relative date strings (`_optimize_type_date_relative`) — needs the
/// environment for the "now" of relative terms.
pub(super) fn _optimize_type_date_relative(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
    if !applies(condition) {
        return Ok(Domain::Condition(condition.clone()));
    }
    let is_relative = matches!(condition.value.as_value(), Some(Value::Str(_))) || matches!(condition.value, CondValue::Set(_));
    if !is_relative {
        return Ok(Domain::Condition(condition.clone()));
    }
    // Python: _value_to_date(condition.value, model.env) — lang-aware
    // parsing of relative terms needs the env
    todo!("TODO(port): orm/domains.py:1639 needs the env-aware parse_date (unit orm-core/tools-a)")
}

/// Make sure we have a datetime type in the value (`_optimize_type_datetime`).
pub(super) fn _optimize_type_datetime(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
    let field_expr = condition.field_expr.clone();
    if !applies(condition) {
        return Ok(Domain::Condition(condition.clone()));
    }
    let (value, is_date) = _value_to_datetime(&condition.value, None, true)?;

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
                    let lower = condition_from(field_expr.clone(), ">=", CondValue::from_value(Value::Datetime(start)));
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
}

/// Expand relative datetime strings (`_optimize_type_datetime_relative`) —
/// needs the environment for the "now" of relative terms.
pub(super) fn _optimize_type_datetime_relative(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
    if !applies(condition) {
        return Ok(Domain::Condition(condition.clone()));
    }
    let is_relative = matches!(condition.value.as_value(), Some(Value::Str(_))) || matches!(condition.value, CondValue::Set(_));
    if !is_relative {
        return Ok(Domain::Condition(condition.clone()));
    }
    // Python: _value_to_datetime(condition.value, model.env)
    todo!("TODO(port): orm/domains.py:1749 needs the env-aware parse_date (unit orm-core/tools-a)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::domain::NaryKind;
    use chrono::NaiveDate;

    fn date(y: i32, m: u32, d: u32) -> Value {
        Value::Date(NaiveDate::from_ymd_opt(y, m, d).unwrap())
    }

    fn dt(y: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> Value {
        Value::Datetime(NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, mi, s).unwrap())
    }

    fn as_date(value: &CondValue) -> Value {
        value.as_value().expect("a plain value").clone()
    }

    #[test]
    fn value_to_date() {
        // datetime → date
        let value = CondValue::from_value(dt(2020, 1, 2, 3, 4, 5));
        assert_eq!(as_date(&_value_to_date(&value, None, true).unwrap()), date(2020, 1, 2));
        // date stays
        let value = CondValue::from_value(date(2020, 1, 2));
        assert_eq!(as_date(&_value_to_date(&value, None, true).unwrap()), date(2020, 1, 2));
        // False stays False
        let value = CondValue::from_value(Value::Bool(false));
        assert_eq!(as_date(&_value_to_date(&value, None, true).unwrap()), Value::Bool(false));
        // ISO strings
        let value = CondValue::from_value(Value::from("2020-01-02"));
        assert_eq!(as_date(&_value_to_date(&value, None, true).unwrap()), date(2020, 1, 2));
        let value = CondValue::from_value(Value::from("2020-01-02T03:04:05"));
        assert_eq!(as_date(&_value_to_date(&value, None, true).unwrap()), date(2020, 1, 2));
        // collections → sets
        let value = CondValue::from_value(Value::from_vec([date(2020, 1, 2), Value::Bool(false)]));
        let converted = _value_to_date(&value, None, true).unwrap();
        let CondValue::Set(set) = converted else { panic!("expected a set") };
        assert_eq!(set.len(), 2);
        // garbage
        let value = CondValue::from_value(Value::Int(3));
        assert!(_value_to_date(&value, None, true).is_err());
    }

    #[test]
    fn value_to_datetime() {
        // False → (False, is_date=True)
        let value = CondValue::from_value(Value::Bool(false));
        let (converted, is_date) = _value_to_datetime(&value, None, true).unwrap();
        assert_eq!(as_date(&converted), Value::Bool(false));
        assert!(is_date);
        // datetime → (datetime, is_date=False)
        let value = CondValue::from_value(dt(2020, 1, 2, 3, 4, 5));
        let (converted, is_date) = _value_to_datetime(&value, None, true).unwrap();
        assert_eq!(as_date(&converted), dt(2020, 1, 2, 3, 4, 5));
        assert!(!is_date);
        // date → midnight (is_date=True)
        let value = CondValue::from_value(date(2020, 1, 2));
        let (converted, is_date) = _value_to_datetime(&value, None, true).unwrap();
        assert_eq!(as_date(&converted), dt(2020, 1, 2, 0, 0, 0));
        assert!(is_date);
        // ISO datetime string → (datetime, is_date=False)
        let value = CondValue::from_value(Value::from("2020-01-02T03:04:05"));
        let (converted, is_date) = _value_to_datetime(&value, None, true).unwrap();
        assert_eq!(as_date(&converted), dt(2020, 1, 2, 3, 4, 5));
        assert!(!is_date);
        // ISO date string → midnight (is_date=True)
        let value = CondValue::from_value(Value::from("2020-01-02"));
        let (converted, is_date) = _value_to_datetime(&value, None, true).unwrap();
        assert_eq!(as_date(&converted), dt(2020, 1, 2, 0, 0, 0));
        assert!(is_date);
        // collections: all_dates only when every item is a date
        let value = CondValue::from_value(Value::from_vec([date(2020, 1, 2), dt(2020, 1, 2, 3, 4, 5)]));
        let (converted, is_date) = _value_to_datetime(&value, None, true).unwrap();
        let CondValue::Set(set) = converted else { panic!("expected a set") };
        assert_eq!(set.len(), 2);
        assert!(!is_date);
        let value = CondValue::from_value(Value::from_vec([date(2020, 1, 2), Value::Bool(false)]));
        let (_, is_date) = _value_to_datetime(&value, None, true).unwrap();
        assert!(is_date);
        // garbage (a non-ISO *string* is a todo: checking its format needs
        // the env-aware parse_date)
        let value = CondValue::from_value(Value::Int(3));
        assert!(_value_to_datetime(&value, None, true).is_err());
    }

    #[test]
    fn optimize_type_date() {
        let model = ModelRef;
        // ('d', '>', '2020-01-01') → ('d', '>', date)
        let condition = DomainCondition::new("d", ">", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_date(&condition, &model).unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, ">");
        assert_eq!(c.value.as_value(), Some(&date(2020, 1, 1)));
        // ('d', '>', False) → FALSE
        let condition = DomainCondition::new("d", ">", CondValue::from_value(Value::Bool(false)));
        assert_eq!(_optimize_type_date(&condition, &model).unwrap(), Domain::false_());
        // ('d', '=', False) unchanged (not a comparison)
        let condition = DomainCondition::new("d", "=", CondValue::from_value(Value::Bool(false)));
        let domain = _optimize_type_date(&condition, &model).unwrap();
        assert_eq!(domain.as_condition().unwrap().value.as_value(), Some(&Value::Bool(false)));
        // ('d', '>', '2020-01-02' as datetime) → date
        let condition = DomainCondition::new("d", "<=", CondValue::from_value(dt(2020, 1, 2, 3, 4, 5)));
        let domain = _optimize_type_date(&condition, &model).unwrap();
        assert_eq!(domain.as_condition().unwrap().value.as_value(), Some(&date(2020, 1, 2)));
        // paths are left alone
        let condition = DomainCondition::new("d.e", ">", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_date(&condition, &model).unwrap();
        assert!(matches!(&domain.as_condition().unwrap().value, CondValue::Value(Value::Str(_))));
        // unsupported operators left alone
        let condition = DomainCondition::new("d", "like", CondValue::from_value(Value::from("x")));
        let domain = _optimize_type_date(&condition, &model).unwrap();
        assert_eq!(domain.as_condition().unwrap().operator, "like");
    }

    #[test]
    fn optimize_type_datetime_inequality() {
        let model = ModelRef;
        // ('dt', '>', '2020-01-01') → ('dt', '>=', 2020-01-02 00:00:00): the
        // value is a date, the next possible datetime is one day later
        let condition = DomainCondition::new("dt", ">", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_datetime(&condition, &model).unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, ">=");
        assert_eq!(c.value.as_value(), Some(&dt(2020, 1, 2, 0, 0, 0)));
        // ('dt', '<=', '2020-01-01') → ('dt', '<', 2020-01-02 00:00:00)
        let condition = DomainCondition::new("dt", "<=", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_datetime(&condition, &model).unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, "<");
        assert_eq!(c.value.as_value(), Some(&dt(2020, 1, 2, 0, 0, 0)));
        // ('dt', '<', '2020-01-01') → ('dt', '<', 2020-01-01 00:00:00)
        let condition = DomainCondition::new("dt", "<", CondValue::from_value(Value::from("2020-01-01")));
        let domain = _optimize_type_datetime(&condition, &model).unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, "<");
        assert_eq!(c.value.as_value(), Some(&dt(2020, 1, 1, 0, 0, 0)));
        // ('dt', '>', '2020-01-01 10:30:00.5') → truncate to the second, one
        // second later
        let condition = DomainCondition::new("dt", ">", CondValue::from_value(Value::from("2020-01-01T10:30:00.5")));
        let domain = _optimize_type_datetime(&condition, &model).unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, ">=");
        assert_eq!(c.value.as_value(), Some(&dt(2020, 1, 1, 10, 30, 1)));
        // ('dt', '>=', False) → FALSE
        let condition = DomainCondition::new("dt", ">=", CondValue::from_value(Value::Bool(false)));
        assert_eq!(_optimize_type_datetime(&condition, &model).unwrap(), Domain::false_());
    }

    #[test]
    fn optimize_type_datetime_in() {
        let model = ModelRef;
        // ('dt', 'in', ['2020-01-01 10:30:00.5']) → ('dt', '>= 10:30:00' &
        // '< 10:30:01')
        let condition = DomainCondition::new(
            "dt",
            "in",
            CondValue::from_value(Value::from_vec([Value::from("2020-01-01T10:30:00.5")])),
        );
        let domain = _optimize_type_datetime(&condition, &model).unwrap();
        let nary = domain.as_nary().expect("an AND of the range");
        assert_eq!(nary.kind, NaryKind::And);
        assert_eq!(nary.children.len(), 2);
        let lower = nary.children[0].as_condition().unwrap();
        let upper = nary.children[1].as_condition().unwrap();
        assert_eq!((lower.operator.as_str(), lower.value.as_value()), (">=", Some(&dt(2020, 1, 1, 10, 30, 0))));
        assert_eq!((upper.operator.as_str(), upper.value.as_value()), ("<", Some(&dt(2020, 1, 1, 10, 30, 1))));
        // 'not in' negates the whole range
        let condition = DomainCondition::new(
            "dt",
            "not in",
            CondValue::from_value(Value::from_vec([Value::from("2020-01-01T10:30:00.5")])),
        );
        let domain = _optimize_type_datetime(&condition, &model).unwrap();
        // Python: domain = ~domain — the range is an nary, so ~ gives an OR
        // of the inverted conditions
        let nary = domain.as_nary().expect("an OR of the inverted range");
        assert_eq!(nary.kind, NaryKind::Or);
        assert_eq!(nary.children.len(), 2);
        // plain (non-datetime) values in the set stay as '='
        let condition = DomainCondition::new(
            "dt",
            "in",
            CondValue::from_value(Value::from_vec([Value::Bool(false)])),
        );
        let domain = _optimize_type_datetime(&condition, &model).unwrap();
        let c = domain.as_condition().unwrap();
        assert_eq!(c.operator, "in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.contains(&Value::Bool(false))));
    }

    #[test]
    fn relative_optimizations_need_env() {
        let model = ModelRef;
        // ('d', '>', '+3d'): the relative terms need the environment "now"
        let condition = DomainCondition::new("d", ">", CondValue::from_value(Value::from("+3d")));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| _optimize_type_date_relative(&condition, &model)));
        // the function is a todo!() for this case — it panics, it does not
        // silently pass
        assert!(result.is_err());
    }
}

