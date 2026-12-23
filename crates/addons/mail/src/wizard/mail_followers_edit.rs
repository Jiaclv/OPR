//! Port of `odoo/addons/mail/wizard: mail_followers_edit.py (80),
//! mail_template_preview.py (205), mail_template_reset.py (29)` (unit
//! mail-wiz-mail_followers_edit), one Rust submodule per Python file:
//!
//! - [`followers_edit`]: `mail_followers_edit.py` — `MailFollowersEdit`
//!   (`mail.followers.edit`), the wizard adding/removing followers on
//!   documents, together with the `parse_res_ids` helper of
//!   `odoo/addons/mail/tools/parser.py` it imports;
//! - [`template_preview`]: `mail_template_preview.py` —
//!   `MailTemplatePreview` (`mail.template.preview`), the template preview
//!   wizard;
//! - [`template_reset`]: `mail_template_reset.py` — `MailTemplateReset`
//!   (`mail.template.reset`), the template restore wizard.
//!
//! The methods of one model are registered on the model class (other addons
//! may override them), so a wizard's own methods call each other through
//! `recs.call(...)`, like Python's `self.method(...)` walks the MRO. The
//! values travelling through those calls follow the port's serialization
//! contract (a `Records` cannot travel inside a `Value`): recordset
//! arguments and results travel as ids (an empty recordset gives `False`),
//! which the helpers below convert.

#[path = "mail_followers_edit/followers_edit.rs"]
pub mod followers_edit;
#[path = "mail_followers_edit/template_preview.rs"]
pub mod template_preview;
#[path = "mail_followers_edit/template_reset.rs"]
pub mod template_reset;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers of the submodules: the dynamic-call plumbing.
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value).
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

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The dict a dynamic call returned (`Ret::None` reads as the empty dict).
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => Ok(value.as_object().cloned().unwrap_or_default()),
        Ret::None => Ok(Object::new()),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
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

/// `self.env[...]` for a model name read from a field: the fallible form
/// (`Environment::try_model`), since a bad model name is data, not a bug.
pub(crate) fn model_of(recs: &Records, model_name: &str) -> OdooResult<Records> {
    recs.env().try_model(model_name)
}

// ---------------------------------------------------------------------------
// `defs()`: the classes of the unit files, in the order of the Python files.
// ---------------------------------------------------------------------------

/// The model classes of the unit, for `wizard::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(followers_edit::MailFollowersEdit),
        Arc::new(template_preview::MailTemplatePreview),
        Arc::new(template_reset::MailTemplateReset),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_three_models_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("mail.followers.edit".to_string()),
                Some("mail.template.preview".to_string()),
                Some("mail.template.reset".to_string()),
            ]
        );
        // the three wizards are TransientModels
        for def in &defs {
            assert!(def.meta().transient, "{} should be transient", def.meta().name.clone().unwrap_or_default());
        }
    }
}
