//! Port of `odoo/addons/mail/models: mail_message_link_preview.py (42),
//! mail_message_reaction.py (23), mail_message_schedule.py (141),
//! mail_message_subtype.py (147), mail_message_translation.py (63),
//! mail_notification.py (144), mail_poll.py (91), mail_poll_option.py (102),
//! mail_poll_vote.py (97), mail_presence.py (117), mail_push.py (71),
//! mail_push_device.py (89)` (unit mail-mdl-mail_message_link_preview).
//!
//! The method bodies live in the submodules next to this file: one module per
//! Python file, keeping the Python file order.
//!
//! Python class attributes with no `ModelMeta` equivalent (kept here for the
//! integrator): `mail.message.subtype._clear_cache_name = 'default'`
//! (mail_message_subtype.py:13) — the ORM port resolves the cache-to-clear on
//! write/create through `models_cached::cached_spec` only, with no per-model
//! override slot.

#[path = "mail_message_link_preview/mail_message_link_preview.rs"]
pub mod mail_message_link_preview;
#[path = "mail_message_link_preview/mail_message_reaction.rs"]
pub mod mail_message_reaction;
#[path = "mail_message_link_preview/mail_message_schedule.rs"]
pub mod mail_message_schedule;
#[path = "mail_message_link_preview/mail_message_subtype.rs"]
pub mod mail_message_subtype;
#[path = "mail_message_link_preview/mail_message_translation.rs"]
pub mod mail_message_translation;
#[path = "mail_message_link_preview/mail_notification.rs"]
pub mod mail_notification;
#[path = "mail_message_link_preview/mail_poll.rs"]
pub mod mail_poll;
#[path = "mail_message_link_preview/mail_poll_option.rs"]
pub mod mail_poll_option;
#[path = "mail_message_link_preview/mail_poll_vote.rs"]
pub mod mail_poll_vote;
#[path = "mail_message_link_preview/mail_presence.rs"]
pub mod mail_presence;
#[path = "mail_message_link_preview/mail_push.rs"]
pub mod mail_push;
#[path = "mail_message_link_preview/mail_push_device.rs"]
pub mod mail_push_device;

use std::collections::HashSet;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers: the dynamic-call plumbing (a recordset travels through a
// dynamic call as `[model, [ids]]`, contract §14; the receiver decodes it on
// the model it knows).
// ---------------------------------------------------------------------------

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value), as `browse` input.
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

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a dynamic call returned, when it must carry one.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// A recordset encoded to travel through a dynamic call: `[model, [ids]]`
/// (a `Value` cannot hold a recordset, contract §14; the receiver decodes it
/// with [`records_of_value`] on the model it knows).
pub(crate) fn value_of_records(recs: &Records) -> Value {
    v!([
        recs.model_name(),
        Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
    ])
}

/// A recordset that travelled through a dynamic call as `[model, [ids]]`
/// (see [`value_of_records`]); a falsy value reads as no record.
pub(crate) fn records_of_value(env: &Environment, value: &Value) -> OdooResult<Option<Records>> {
    let Some(parts) = value.as_slice().filter(|parts| parts.len() == 2) else {
        if value.is_truthy() {
            return Err(OdooError::internal(format!(
                "expected a recordset as [model, ids], got {}",
                value.py_repr()
            )));
        }
        return Ok(None);
    };
    let Some(model_name) = parts[0].as_str() else {
        return Err(OdooError::internal(format!(
            "expected a model name in {}, got {}",
            value.py_repr(),
            parts[0].py_repr()
        )));
    };
    if !env.contains_model(model_name) {
        return Err(OdooError::internal(format!("KeyError: {model_name}")));
    }
    Ok(Some(env.model(model_name).browse(ids_of_value(&parts[1]))))
}

/// The ids of a recordset as the list of int `Value`s a domain leaf carries.
pub(crate) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// Python `recordset == other` (models.py:6125): the same model and the same
/// ids *as a set* — the environment is not part of the comparison (the port's
/// `PartialEq` is stronger, contract §6, so comparisons that cross
/// environments — `vote.user_id == user` — go through this helper instead).
pub(crate) fn records_ids_eq(a: &Records, b: &Records) -> bool {
    if a.model_name() != b.model_name() {
        return false;
    }
    let left: HashSet<&Id> = a.ids().iter().collect();
    let right: HashSet<&Id> = b.ids().iter().collect();
    left == right
}

/// `user, guest = self.env["res.users"]._get_current_persona()`: decode the
/// persona the method returned.
///
/// The Python method returns a pair of recordsets (res.users, mail.guest); a
/// `Value` cannot hold recordsets (contract §14), so the wire shape is
/// `[[model, [ids]], [model, [ids]]]` — fixed with the unit porting
/// `res.users._get_current_persona` (mail-mdl-res_role).
pub(crate) async fn current_persona(recs: &Records) -> OdooResult<(Option<Records>, Option<Records>)> {
    let ret = recs.model("res.users").call("_get_current_persona", &[], &Object::new()).await?;
    let value = ret_value(ret, "res.users._get_current_persona")?;
    let Some(pair) = value.as_slice().filter(|pair| pair.len() == 2) else {
        return Err(OdooError::internal(format!(
            "res.users._get_current_persona did not return a pair, got {}",
            value.py_repr()
        )));
    };
    let user = records_of_value(recs.env(), &pair[0])?;
    let guest = records_of_value(recs.env(), &pair[1])?;
    Ok((user, guest))
}

/// `tools.format_list(self.env, items, style="standard")` (the Python helper
/// lives in `odoo/tools/i18n.py`; the port calls the `odoo-tools` twin, whose
/// body is still a `todo!()` of unit tools-a).
pub(crate) fn format_list(items: &[Value]) -> OdooResult<String> {
    odoo_tools::i18n::format_list(&Value::Null, items, "standard", None)
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(mail_message_link_preview::MessageMailLinkPreview),
        Arc::new(mail_message_reaction::MailMessageReaction),
        Arc::new(mail_message_schedule::MailMessageSchedule),
        Arc::new(mail_message_subtype::MailMessageSubtype),
        Arc::new(mail_message_translation::MailMessageTranslation),
        Arc::new(mail_notification::MailNotification),
        Arc::new(mail_poll::MailPoll),
        Arc::new(mail_poll_option::MailPollOption),
        Arc::new(mail_poll_vote::MailPollVote),
        Arc::new(mail_presence::MailPresence),
        Arc::new(mail_push::MailPush),
        Arc::new(mail_push_device::MailPushDevice),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_twelve_models_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("mail.message.link.preview".to_string()),
                Some("mail.message.reaction".to_string()),
                Some("mail.message.schedule".to_string()),
                Some("mail.message.subtype".to_string()),
                Some("mail.message.translation".to_string()),
                Some("mail.notification".to_string()),
                Some("mail.poll".to_string()),
                Some("mail.poll.option".to_string()),
                Some("mail.poll.vote".to_string()),
                Some("mail.presence".to_string()),
                Some("mail.push".to_string()),
                Some("mail.push.device".to_string()),
            ]
        );
    }

    #[test]
    fn test_ids_of_value_shapes() {
        assert_eq!(ids_of_value(&v!(42)), vec![Id::Db(42)]);
        assert_eq!(ids_of_value(&v!([1, 2, 3])), vec![Id::Db(1), Id::Db(2), Id::Db(3)]);
        assert!(ids_of_value(&Value::Bool(false)).is_empty());
        assert!(ids_of_value(&Value::Null).is_empty());
    }

    #[test]
    fn test_recordset_roundtrip_through_a_value() {
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "res.partner",
            odoo_orm::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        registry.set_model("res.partner", Arc::new(class));
        let env = Environment::null_cursor(Arc::new(registry));

        let recs = env.model("res.partner").browse(vec![Id::Db(1), Id::Db(2)]);
        let value = value_of_records(&recs);
        let decoded = records_of_value(&env, &value).unwrap().unwrap();
        assert_eq!(decoded.model_name(), "res.partner");
        assert_eq!(decoded.ids(), recs.ids());

        // a falsy value decodes to no record
        assert!(records_of_value(&env, &Value::Bool(false)).unwrap().is_none());
        // a truthy non-recordset value is an error
        assert!(records_of_value(&env, &v!(42)).is_err());
    }
}
