//! Port of `odoo/addons/mail/models: mail_thread_blacklist.py (131),
//! mail_thread_main_attachment.py (52), mail_thread_subject_suggested.py (31),
//! mail_track_mixin.py (667), mail_tracking_duration_mixin.py (191)` (unit
//! mail-mdl-mail_thread_blacklist): `MailThreadBlacklist`
//! (`mail.thread.blacklist`), `MailThreadMainAttachment`
//! (`mail.thread.main.attachment`), `MailThreadSubjectSuggest`
//! (`mail.thread.subject.suggested`), `MailTrackMixin` (`mail.track.mixin`)
//! and `MailTrackingDurationMixin` (`mail.tracking.duration.mixin`).
//!
//! The method bodies live in the submodules next to this file: [`blacklist`]
//! (the blacklist mixin and its SQL search), [`main_attachment`],
//! [`subject_suggested`], [`track_mixin`] (the tracking storage on the
//! precommit data) with [`track_values`] (the tracking value generation) and
//! [`duration_mixin`] (the stage-duration mixin and its rotting search).

#[path = "mail_thread_blacklist/blacklist.rs"]
pub mod blacklist;
#[path = "mail_thread_blacklist/duration_mixin.rs"]
pub mod duration_mixin;
#[path = "mail_thread_blacklist/main_attachment.rs"]
pub mod main_attachment;
#[path = "mail_thread_blacklist/subject_suggested.rs"]
pub mod subject_suggested;
#[path = "mail_thread_blacklist/track_mixin.rs"]
pub mod track_mixin;
#[path = "mail_thread_blacklist/track_values.rs"]
pub mod track_values;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;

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

/// The key a record id takes in the `Value` dicts the tracking data uses
/// (Python keys those dicts by the id objects themselves; a `Value` object has
/// string keys).
pub(crate) fn record_key(id: &Id) -> String {
    id.to_value().to_string()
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

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub(crate) fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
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

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// `value or alt`: the Python `or` on two dynamic values (the falsy forms of
/// ``value`` fall back on ``alt``).
pub(crate) fn or_value(value: &Value, alt: Value) -> Value {
    if value.is_truthy() {
        value.clone()
    } else {
        alt
    }
}

/// The legacy domain value of a [`odoo_orm::domains::Domain`]: the shape a
/// search method returns through a dynamic call (`Domain.iter_legacy()`).
pub(crate) fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(blacklist::MailThreadBlacklist),
        Arc::new(main_attachment::MailThreadMainAttachment),
        Arc::new(subject_suggested::MailThreadSubjectSuggest),
        Arc::new(track_mixin::MailTrackMixin),
        Arc::new(duration_mixin::MailTrackingDurationMixin),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_five_models_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("mail.thread.blacklist".to_string()),
                Some("mail.thread.main.attachment".to_string()),
                Some("mail.thread.subject.suggested".to_string()),
                Some("mail.track.mixin".to_string()),
                Some("mail.tracking.duration.mixin".to_string()),
            ]
        );
        // the three mixins extend `mail.thread`
        let inherit_of = |index: usize| defs[index].meta().inherit.clone();
        assert_eq!(inherit_of(0), vec!["mail.thread".to_string()]);
        assert_eq!(inherit_of(1), vec!["mail.thread".to_string()]);
        assert_eq!(inherit_of(2), vec!["mail.thread".to_string()]);
        // the duration mixin too; the track mixin defines a stand-alone model
        assert_eq!(inherit_of(4), vec!["mail.thread".to_string()]);
        assert_eq!(defs[3].meta().inherit, Vec::<String>::new());
        for def in &defs {
            assert!(def.meta().abstract_);
        }
    }

    #[test]
    fn test_or_value_follows_python_truthiness() {
        assert_eq!(or_value(&v!(false), v!("None")), v!("None"));
        assert_eq!(or_value(&null, v!(0)), v!(0));
        assert_eq!(or_value(&v!(3), v!("None")), v!(3));
        assert_eq!(or_value(&v!(""), v!("None")), v!("None"));
    }
}
