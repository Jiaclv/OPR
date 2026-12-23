//! Port of `odoo/addons/mail/models: mail_alias_domain.py (272),
//! mail_alias_mixin.py (50), mail_alias_mixin_optional.py (209),
//! mail_blacklist.py (113), mail_call_artifact.py (161),
//! mail_canned_response.py (90), mail_composer_mixin.py (208)` (unit
//! mail-mdl-mail_alias_domain): `MailAliasDomain` (`mail.alias.domain`),
//! `MailAliasMixin` (`mail.alias.mixin`), `MailAliasMixinOptional`
//! (`mail.alias.mixin.optional`), `MailBlacklist` (`mail.blacklist`),
//! `MailCallArtifact` (`mail.call.artifact`), `MailCannedResponse`
//! (`mail.canned.response`) and `MailComposerMixin` (`mail.composer.mixin`).
//!
//! The method bodies live in the submodules next to this file, one per Python
//! file. The submodules carry explicit `#[path]` attributes: the unit crate
//! includes this file through a `#[path]` on `mod mail_alias_domain`, which
//! makes implicit submodule resolution look next to the including file instead
//! of next to this one. With the explicit paths both the unit crate and the
//! real crate (`src/models.rs` doing a plain `pub mod mail_alias_domain;`)
//! resolve the same files.

#[path = "mail_alias_domain/alias_domain.rs"]
pub mod alias_domain;
#[path = "mail_alias_domain/alias_mixin.rs"]
pub mod alias_mixin;
#[path = "mail_alias_domain/alias_mixin_optional.rs"]
pub mod alias_mixin_optional;
#[path = "mail_alias_domain/blacklist.rs"]
pub mod blacklist;
#[path = "mail_alias_domain/call_artifact.rs"]
pub mod call_artifact;
#[path = "mail_alias_domain/canned_response.rs"]
pub mod canned_response;
#[path = "mail_alias_domain/composer_mixin.rs"]
pub mod composer_mixin;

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

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a dynamic-call `Ret` carries (`Ret::None` reads as the empty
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

/// The `Value` of a dynamic call known to return one (`Ret::None` reads as the
/// falsy `False`; a recordset result is an internal error).
pub(crate) async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    ret_value(recs.call(method, args, kwargs).await?, method)
}

/// The `vals_list` argument of a `@api.model_create_multi` method: a list of
/// dicts, or a single dict (backward compatibility, `models.py:4100`).
pub(crate) fn vals_list_value(value: &Value) -> OdooResult<Vec<Object>> {
    match value {
        Value::Object(_) => Ok(vec![Object::from_value(value)?]),
        _ => {
            let items = Vec::<Value>::from_value(value)?;
            let mut vals_list = Vec::with_capacity(items.len());
            for item in &items {
                vals_list.push(Object::from_value(item)?);
            }
            Ok(vals_list)
        }
    }
}

/// `_mail_get_companies()[record.id]` through the dynamic call: the result of
/// the `mail.thread` method (unit mail-mdl-mail_thread, `models.py:141`)
/// travels as `{record id: company ids}`; browse it back on `res.company`.
/// The Python dict is kept as `(record id, company)` pairs in recordset order.
pub(crate) async fn record_companies(recs: &Records) -> OdooResult<Vec<(i64, Records)>> {
    let value = call_value(recs, "_mail_get_companies", &[], &Object::new()).await?;
    let mut companies: Vec<(i64, Records)> = Vec::new();
    if let Some(entries) = value.as_object() {
        for (key, ids) in entries {
            let Ok(id) = key.parse::<i64>() else {
                return Err(OdooError::internal(format!(
                    "_mail_get_companies returned a non-integer record key {key:?}"
                )));
            };
            companies.push((id, recs.model("res.company").browse(ids_of_value(ids))));
        }
    }
    Ok(companies)
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(alias_domain::MailAliasDomain),
        Arc::new(alias_mixin::MailAliasMixin),
        Arc::new(alias_mixin_optional::MailAliasMixinOptional),
        Arc::new(blacklist::MailBlacklist),
        Arc::new(call_artifact::MailCallArtifact),
        Arc::new(canned_response::MailCannedResponse),
        Arc::new(composer_mixin::MailComposerMixin),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_seven_models_in_python_file_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("mail.alias.domain".to_string()),
                Some("mail.alias.mixin".to_string()),
                Some("mail.alias.mixin.optional".to_string()),
                Some("mail.blacklist".to_string()),
                Some("mail.call.artifact".to_string()),
                Some("mail.canned.response".to_string()),
                Some("mail.composer.mixin".to_string()),
            ]
        );
    }

    #[test]
    fn test_vals_list_value_accepts_a_dict_and_a_list() {
        let single = vals_list_value(&Value::Object(vals! {"name": "x"})).unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].get("name").and_then(Value::as_str), Some("x"));
        let many = vals_list_value(&v!([vals! {"a": 1}, vals! {"b": 2}])).unwrap();
        assert_eq!(many.len(), 2);
        assert!(vals_list_value(&v!("nope")).is_err());
    }
}
