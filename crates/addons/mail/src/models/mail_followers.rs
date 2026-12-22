//! Port of `odoo/addons/mail/models: mail_followers.py (535),
//! mail_gateway_allowed.py (49), mail_ice_server.py (54), mail_link_preview.py
//! (132)` (unit mail-mdl-mail_followers): `MailFollowers` (`mail.followers`),
//! `MailGatewayAllowed` (`mail.gateway.allowed`), `MailIceServer`
//! (`mail.ice.server`) and `MailLinkPreview` (`mail.link.preview`).
//!
//! The method bodies live in the submodules next to this file: `followers`
//! (the `MailFollowers` description, its display-name compute and its Store
//! hook), `recipients` (the follower/recipient data queries),
//! `subscription` (the subscription data and the follower insert/update
//! helpers) and one module per remaining Python file.

#[path = "mail_followers/followers.rs"]
pub mod followers;
#[path = "mail_followers/mail_gateway_allowed.rs"]
pub mod mail_gateway_allowed;
#[path = "mail_followers/mail_ice_server.rs"]
pub mod mail_ice_server;
#[path = "mail_followers/mail_link_preview.rs"]
pub mod mail_link_preview;
#[path = "mail_followers/recipients.rs"]
pub mod recipients;
#[path = "mail_followers/subscription.rs"]
pub mod subscription;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;

// ---------------------------------------------------------------------------
// Shared helpers: the dynamic-call plumbing (a recordset travels through a
// dynamic call as its ids, contract §13; the receiver browses them on the
// model it knows).
// ---------------------------------------------------------------------------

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

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(followers::MailFollowers),
        Arc::new(mail_gateway_allowed::MailGatewayAllowed),
        Arc::new(mail_ice_server::MailIceServer),
        Arc::new(mail_link_preview::MailLinkPreview),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_four_models_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("mail.followers".to_string()),
                Some("mail.gateway.allowed".to_string()),
                Some("mail.ice.server".to_string()),
                Some("mail.link.preview".to_string()),
            ]
        );
    }
}
