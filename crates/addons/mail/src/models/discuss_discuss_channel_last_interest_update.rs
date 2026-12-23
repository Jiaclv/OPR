//! Port of `odoo/addons/mail/models: discuss/discuss_channel_last_interest_update.py (28),
//! discuss/discuss_channel_member.py (862), discuss/discuss_channel_rtc_session.py (173),
//! discuss/discuss_gif_favorite.py (15), discuss/discuss_voice_metadata.py (12),
//! discuss/ir_attachment.py (33), discuss/ir_websocket.py (57), discuss/mail_guest.py (187),
//! discuss/mail_message.py (91), discuss/res_groups.py (13)`
//! (unit mail-mdl-discuss_discuss_channel_last_interest_update).
//!
//! Ten Python files, ten classes:
//! - `DiscussChannelLastInterestUpdate` (`discuss_channel_last_interest_update.py:6`,
//!   `discuss.channel.last.interest.update`) — [`last_interest_update::DiscussChannelLastInterestUpdate`];
//! - `DiscussChannelMember` (`discuss_channel_member.py:22`, `discuss.channel.member`) —
//!   [`channel_member::DiscussChannelMember`], with the RTC methods in
//!   [`channel_member_rtc`] and the Store hooks in [`channel_member_store`];
//! - `DiscussChannelRtcSession` (`discuss_channel_rtc_session.py:17`,
//!   `discuss.channel.rtc.session`) — [`rtc_session::DiscussChannelRtcSession`];
//! - `DiscussGifFavorite` (`discuss_gif_favorite.py:6`, `discuss.gif.favorite`) —
//!   [`gif_favorite::DiscussGifFavorite`];
//! - `DiscussVoiceMetadata` (`discuss_voice_metadata.py:6`, `discuss.voice.metadata`) —
//!   [`voice_metadata::DiscussVoiceMetadata`];
//! - `IrAttachment` (`ir_attachment.py:7`, the discuss extension of `ir.attachment`) —
//!   [`ir_attachment::IrAttachment`];
//! - `IrWebsocket` (`ir_websocket.py:9`, the discuss extension of `ir.websocket`) —
//!   [`ir_websocket::IrWebsocket`];
//! - `MailGuest` (`mail_guest.py:18`, `mail.guest`) — [`mail_guest::MailGuest`];
//! - `MailMessage` (`mail_message.py:7`, the discuss extension of `mail.message`) —
//!   [`mail_message::MailMessage`];
//! - `ResGroups` (`res_groups.py:6`, the discuss extension of `res.groups`) —
//!   [`res_groups::ResGroups`].
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on its `mod` declaration, which makes implicit
//! submodule resolution look next to the including file instead of next to
//! this one. With the explicit paths both the unit crate and the real crate
//! (`src/models.rs` doing a plain `pub mod ...;`) resolve the same files.

#[path = "discuss_discuss_channel_last_interest_update/last_interest_update.rs"]
pub mod last_interest_update;
#[path = "discuss_discuss_channel_last_interest_update/channel_member.rs"]
pub mod channel_member;
#[path = "discuss_discuss_channel_last_interest_update/channel_member_rtc.rs"]
pub mod channel_member_rtc;
#[path = "discuss_discuss_channel_last_interest_update/channel_member_store.rs"]
pub mod channel_member_store;
#[path = "discuss_discuss_channel_last_interest_update/gif_favorite.rs"]
pub mod gif_favorite;
#[path = "discuss_discuss_channel_last_interest_update/ir_attachment.rs"]
pub mod ir_attachment;
#[path = "discuss_discuss_channel_last_interest_update/ir_websocket.rs"]
pub mod ir_websocket;
#[path = "discuss_discuss_channel_last_interest_update/mail_guest.rs"]
pub mod mail_guest;
#[path = "discuss_discuss_channel_last_interest_update/mail_message.rs"]
pub mod mail_message;
#[path = "discuss_discuss_channel_last_interest_update/res_groups.rs"]
pub mod res_groups;
#[path = "discuss_discuss_channel_last_interest_update/rtc_session.rs"]
pub mod rtc_session;
#[path = "discuss_discuss_channel_last_interest_update/voice_metadata.rs"]
pub mod voice_metadata;

use std::collections::HashSet;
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

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(recs) => rec_ids_value(&recs)
            .map_err(|err| OdooError::internal(format!("{what}: {err}"))),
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

/// The record ids a recordset stands for in a dynamic call (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(format!(
                    "cannot pass a not-yet-saved recordset of {} through a dynamic call",
                    recs.model_name(),
                )))
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The ids of a recordset as the list of int `Value`s a domain leaf or an SQL
/// parameter carries (an empty recordset gives `[]`, like Python's `self.ids`).
pub(crate) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value), as `browse` input.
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

/// `("field", "operator", value)`: one legacy domain leaf, as the `Value` a
/// domain list carries (the `v!` literal form converts every element through
/// `Value::from`, which a `Value` element does not implement, so the dynamic
/// leaves go through this helper).
pub(crate) fn leaf(field: &str, operator: &str, value: impl Into<Value>) -> Value {
    Value::from_vec([Value::from(field), Value::from(operator), value.into()])
}

/// The legacy domain value of a [`odoo_orm::domains::Domain`]: the shape a
/// search method returns through a dynamic call (`Domain.iter_legacy()`).
pub(crate) fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `value or False`: the falsy forms normalized to `False` (Python evaluates
/// ``a or False`` before comparisons).
pub(crate) fn or_false(value: &Value) -> Value {
    if value.is_truthy() {
        value.clone()
    } else {
        Value::Bool(false)
    }
}

/// Python `recordset == other`: the same model and the same ids *as a set* —
/// the environment is not part of the comparison (the port's `PartialEq` is
/// stronger, contract §6, so the comparisons that cross environments —
/// `member.partner_id == user.partner_id`, a sudoed channel — go through this
/// helper instead).
pub(crate) fn records_ids_eq(a: &Records, b: &Records) -> bool {
    if a.model_name() != b.model_name() {
        return false;
    }
    let left: HashSet<&Id> = a.ids().iter().collect();
    let right: HashSet<&Id> = b.ids().iter().collect();
    left == right
}

/// `consteq(value, other)` (`odoo.tools.misc.consteq`): a constant-time
/// equality check (Python wraps `hmac.compare_digest`); the port folds the
/// bytes to keep the timing independent of the differing position.
pub(crate) fn consteq(left: &str, right: &str) -> bool {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right.iter())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

/// The `database.secret` config parameter, read with sudo (the signing key of
/// `misc.limited_field_access_token`; the same read as `misc.hmac(env, ...)`).
pub(crate) async fn database_secret(recs: &Records) -> OdooResult<String> {
    Ok(ret_value(
        recs.model("ir.config_parameter")
            .sudo(true)
            .call("get_str", &[v!("database.secret")], &Object::new())
            .await?,
        "ir.config_parameter.get_str",
    )?
    .to_string())
}

/// `_bypass_create_check = {}` (`discuss_channel_member.py:27`): the class
/// attribute whose *identity* the `create` compares against the context key
/// `mail_create_bypass_create_check`. A `Value` cannot carry object identity,
/// so the sentinel travels through the context as this string; the caller
/// (mail.thread.create / the controllers) must set the context key to the
/// same constant.
pub(crate) const BYPASS_CREATE_CHECK: &str = "DISCUSS_CHANNEL_MEMBER_BYPASS_CREATE_CHECK";

/// `POST_LEAVE_MESSAGE = object()` (`discuss_channel_member.py:19`): the
/// context sentinel asking `_unlink_notify_channel_left` to post a leave
/// message. A `Value` cannot carry object identity, so the sentinel travels
/// through the context as this string; the caller must set the context key to
/// the same constant.
pub(crate) const POST_LEAVE_MESSAGE: &str = "POST_LEAVE_MESSAGE";

/// `avatar_initials(name)` (`discuss_channel.py:31`): the initials shown on a
/// generated avatar (first letter of the first and last word, uppercased).
/// Transcribed from unit mail-mdl-discuss_discuss_channel, whose module is not
/// visible from a unit crate.
/// INTEGRATION: use `crate::models::discuss_discuss_channel::avatar_initials`.
pub(crate) fn avatar_initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    if words.is_empty() {
        return String::new();
    }
    let mut initials = words[0].chars().next().unwrap_or_default().to_string();
    if words.len() > 1 {
        initials.push(words[words.len() - 1].chars().next().unwrap_or_default());
    }
    initials.to_uppercase()
}

/// The classes of this unit, in the order of the Python files (the directory
/// listing of `mail/models/discuss/`), for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(last_interest_update::DiscussChannelLastInterestUpdate),
        Arc::new(channel_member::DiscussChannelMember),
        Arc::new(rtc_session::DiscussChannelRtcSession),
        Arc::new(gif_favorite::DiscussGifFavorite),
        Arc::new(voice_metadata::DiscussVoiceMetadata),
        Arc::new(ir_attachment::IrAttachment),
        Arc::new(ir_websocket::IrWebsocket),
        Arc::new(mail_guest::MailGuest),
        Arc::new(mail_message::MailMessage),
        Arc::new(res_groups::ResGroups),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_ten_models_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                // discuss_channel_last_interest_update.py
                Some("discuss.channel.last.interest.update".to_string()),
                // discuss_channel_member.py
                Some("discuss.channel.member".to_string()),
                // discuss_channel_rtc_session.py
                Some("discuss.channel.rtc.session".to_string()),
                // discuss_gif_favorite.py
                Some("discuss.gif.favorite".to_string()),
                // discuss_voice_metadata.py
                Some("discuss.voice.metadata".to_string()),
                // ir_attachment.py (`_inherit = "ir.attachment"` — a pure extension)
                None,
                // ir_websocket.py (`_inherit = "ir.websocket"`)
                None,
                // mail_guest.py
                Some("mail.guest".to_string()),
                // mail_message.py (`_inherit = "mail.message"`)
                None,
                // res_groups.py (`_inherit = "res.groups"`)
                None,
            ]
        );
    }

    #[test]
    fn test_consteq_is_an_equality_check() {
        assert!(consteq("abc", "abc"));
        assert!(!consteq("abc", "abd"));
        assert!(!consteq("abc", "ab"));
        assert!(!consteq("", "a"));
        assert!(consteq("", ""));
    }

    #[test]
    fn test_avatar_initials() {
        // the same examples as the discuss_channel unit's tests
        assert_eq!(avatar_initials("John Doe"), "JD");
        assert_eq!(avatar_initials("Jane"), "J");
        assert_eq!(avatar_initials(""), "");
    }

    #[test]
    fn test_sentinels_are_the_shared_constants() {
        // the context sentinels travel as these exact strings
        assert_eq!(POST_LEAVE_MESSAGE, "POST_LEAVE_MESSAGE");
        assert_eq!(v!(POST_LEAVE_MESSAGE), v!("POST_LEAVE_MESSAGE"));
    }
}
