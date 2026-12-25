//! Port of `odoo/addons/calendar/models: calendar_alarm.py (77),
//! calendar_alarm_manager.py (267), calendar_attendee.py (242),
//! calendar_calendar.py (147)` (unit calendar-mdl-calendar_alarm):
//! `CalendarAlarm` (`calendar.alarm`), `CalendarAlarm_Manager`
//! (`calendar.alarm_manager`), `CalendarAttendee` (`calendar.attendee`) and
//! `CalendarCalendar` (`calendar.calendar`).
//!
//! One submodule per Python file under `calendar_alarm/`, each holding the
//! `ModelDef` of its class and the bodies of its methods. The other calendar
//! models (`calendar.event`, `calendar.recurrence`, `calendar.user`) belong
//! to other units: every cross-model call goes through the method chain
//! (`recs.call`), and the recordsets Python passes around travel as ids.

#[path = "calendar_alarm/alarm.rs"]
pub mod alarm;
#[path = "calendar_alarm/alarm_manager.rs"]
pub mod alarm_manager;
#[path = "calendar_alarm/attendee.rs"]
pub mod attendee;
#[path = "calendar_alarm/calendar_calendar.rs"]
pub mod calendar_calendar;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers: the dynamic-call plumbing (a recordset travels through a
// dynamic call as its ids, contract §13; the receiver browses them on the
// model it knows).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value), as database ids.
pub(crate) fn db_ids_of_value(value: &Value) -> Vec<i64> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(*id),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(Value::as_i64));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a dynamic call returned (Python: a recordset result).
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None | Ret::Value(_) => Err(OdooError::internal(format!(
            "{what} did not return a recordset"
        ))),
    }
}

/// The `Object` a dynamic call returned (Python: a dict result).
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret_value(ret, what)? {
        Value::Object(object) => Ok(object),
        value @ (Value::Bool(false) | Value::Null) => {
            let _ = value;
            Ok(Object::new())
        }
        value => Err(OdooError::internal(format!(
            "{what} did not return a dict, got {}",
            value.py_repr()
        ))),
    }
}

/// `float(value)`: the f64 of a number value (Python raises `TypeError` on
/// the other shapes; `Value::to_f64` gives `None`).
pub(crate) fn py_f64(value: &Value, what: &str) -> OdooResult<f64> {
    value
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not a number, got {}", value.py_repr())))
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(alarm::CalendarAlarm),
        Arc::new(alarm_manager::CalendarAlarmManager),
        Arc::new(attendee::CalendarAttendee),
        Arc::new(calendar_calendar::CalendarCalendar),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_four_classes_in_python_file_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("calendar.alarm".to_string()),
                Some("calendar.alarm_manager".to_string()),
                Some("calendar.attendee".to_string()),
                Some("calendar.calendar".to_string()),
            ]
        );
        // every class is ported by the addon `calendar`
        assert!(defs.iter().all(|def| def.module() == "calendar"));
        // the alarm manager is the AbstractModel of the file
        assert!(defs[1].meta().abstract_);
        assert!(!defs[0].meta().abstract_);
    }
}
