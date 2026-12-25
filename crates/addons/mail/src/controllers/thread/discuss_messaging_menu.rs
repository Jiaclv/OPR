//! Port of `odoo/addons/mail/controllers/discuss/messaging_menu.py` (unit
//! mail-ctl-thread): `class DiscussMessagingMenuController(WebclientController)`
//! — the discuss channel extension of the messaging menu (tab domains,
//! counters, load more).
//!
//! The parent `MessagingMenuController` (`mail/controllers/messaging_menu.py`)
//! and its helpers (`_get_menu_tab_domain` fallback, `get_menu_counter_domain_by_tab_id`,
//! `_add_menu_tab_counters_to_store`, `_get_menu_load_more_domain`, the
//! registered `store_messaging_menu_initialize_counters`) belong to the
//! `mail-ctl-attachment` unit: the `super()` / `self.` calls on them stay
//! `todo!` seams (see the status file).

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::prelude::*;
use odoo_http::requestlib::Request;

use crate::tools::discuss::fields::{FieldFn, Fields, RelationParams};
use crate::tools::discuss::{AttrValue, StoreHandle};

use super::shared;

/// This module carries no route; the store handlers are registered by the
/// specs below (`initialize_counters` is overridden without its own
/// `@store_handler` — the registration of the parent applies).
pub fn store_handler_specs() -> Vec<(&'static str, &'static str, &'static str, bool)> {
    vec![
        (
            "/mail/messaging_menu/discuss.channel/load_more",
            "store_messaging_menu_discuss_channel_load_more",
            "everyone",
            true,
        ),
        (
            "/mail/messaging_menu/get_most_popular_channels",
            "store_messaging_menu_get_most_popular_channels",
            "everyone",
            true,
        ),
    ]
}

pub fn defs() -> Vec<odoo_http::routing_map::Route> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// The `super()` seams of the parent `MessagingMenuController`
// (mail/controllers/messaging_menu.py, unit mail-ctl-attachment).
// ---------------------------------------------------------------------------

/// `MessagingMenuController._get_menu_tab_domain` (unit mail-ctl-attachment).
async fn menu_menu_tab_domain_of_parent(env: &odoo_orm::environments::Environment, tab_id: &str) -> OdooResult<Domain> {
    let _ = (env, tab_id);
    todo!(
        "TODO(port): discuss/messaging_menu.py:15 uses mail.controllers.messaging_menu.\
         MessagingMenuController._get_menu_tab_domain (unit mail-ctl-attachment)"
    )
}

/// `MessagingMenuController._get_menu_tab_filter_domain` (unit
/// mail-ctl-attachment).
async fn menu_tab_filter_domain_of_parent(
    env: &odoo_orm::environments::Environment,
    tab_id: &str,
    filter_id: &str,
) -> OdooResult<Domain> {
    let _ = (env, tab_id, filter_id);
    todo!(
        "TODO(port): discuss/messaging_menu.py:86 uses mail.controllers.messaging_menu.\
         MessagingMenuController._get_menu_tab_filter_domain (unit mail-ctl-attachment)"
    )
}

/// `MessagingMenuController.store_messaging_menu_initialize_counters` (unit
/// mail-ctl-attachment) — the registered handler this override extends.
async fn store_messaging_menu_initialize_counters_of_parent(
    req: &Request,
    store: &StoreHandle,
    filter_id_by_tab_id_by_record_type: &Object,
) -> OdooResult<()> {
    let _ = (req, store, filter_id_by_tab_id_by_record_type);
    todo!(
        "TODO(port): discuss/messaging_menu.py:100 uses mail.controllers.messaging_menu.\
         MessagingMenuController.store_messaging_menu_initialize_counters (unit mail-ctl-attachment)"
    )
}

/// `MessagingMenuController.get_menu_counter_domain_by_tab_id` (unit
/// mail-ctl-attachment): the map of tab id to its full domain, as a
/// `{tab_id: domain}` object (the domains cross as their polish-notation
/// lists).
async fn menu_counter_domain_by_tab_id(
    env: &odoo_orm::environments::Environment,
    filter_id_by_tab_id: &Object,
) -> OdooResult<Object> {
    let _ = (env, filter_id_by_tab_id);
    todo!(
        "TODO(port): discuss/messaging_menu.py:132 uses mail.controllers.messaging_menu.\
         MessagingMenuController.get_menu_counter_domain_by_tab_id (unit mail-ctl-attachment)"
    )
}

/// `MessagingMenuController._add_menu_tab_counters_to_store` (unit
/// mail-ctl-attachment).
async fn add_menu_tab_counters_to_store(
    store: &StoreHandle,
    candidate_records: &odoo_orm::records::Records,
    domain_by_tab_id: &Object,
) -> OdooResult<()> {
    let _ = (store, candidate_records, domain_by_tab_id);
    todo!(
        "TODO(port): discuss/messaging_menu.py:133 uses mail.controllers.messaging_menu.\
         MessagingMenuController._add_menu_tab_counters_to_store (unit mail-ctl-attachment)"
    )
}

/// `MessagingMenuController._get_menu_load_more_domain` (unit
/// mail-ctl-attachment).
async fn menu_load_more_domain(
    env: &odoo_orm::environments::Environment,
    tab_id: &str,
    filter_ids: Option<&Value>,
    exclude_ids: Option<&Value>,
) -> OdooResult<Domain> {
    let _ = (env, tab_id, filter_ids, exclude_ids);
    todo!(
        "TODO(port): discuss/messaging_menu.py:145 uses mail.controllers.messaging_menu.\
         MessagingMenuController._get_menu_load_more_domain (unit mail-ctl-attachment)"
    )
}

// ---------------------------------------------------------------------------
// The override
// ---------------------------------------------------------------------------

/// `_get_menu_tab_domain(self, tab_id)` (discuss/messaging_menu.py:12).
pub async fn _get_menu_tab_domain(
    env: &odoo_orm::environments::Environment,
    tab_id: &str,
) -> OdooResult<Domain> {
    // the ids of the user's own pinned members, per tab (the chat / channel /
    // meeting cases)
    async fn pinned_channel_ids(env: &odoo_orm::environments::Environment) -> OdooResult<Vec<Value>> {
        // sudo: discuss.channel.member - only the user's own members, for
        // performance: the channels are then searched with their access rules.
        let members = env
            .model("discuss.channel.member")
            .sudo(true)
            .search_fetch(
                &v!([v!(["is_self", "=", true]), v!(["is_pinned", "=", true])]),
                None,
                0,
                None,
                None,
            )
            .await?;
        let channels = members.recs("channel_id").await?;
        Ok(channels.ids().iter().map(Id::to_value).collect())
    }
    match tab_id {
        "notification" => {
            Ok(menu_menu_tab_domain_of_parent(env, tab_id)
                .await?
                .and_(Domain::condition("model", "!=", CondValue::from_value("discuss.channel"))))
        }
        "chat" => {
            let pinned_channel_ids = pinned_channel_ids(env).await?;
            Ok(Domain::condition(
                "channel_type",
                "in",
                CondValue::from_value(v!(["chat", "group"])),
            )
            .and_(Domain::condition("default_display_mode", "!=", CondValue::from_value("video_full_screen")))
            .and_(Domain::condition("id", "in", CondValue::from_value(Value::from_vec(pinned_channel_ids)))))
        }
        "channel" => {
            let mut channel_ids = pinned_channel_ids(env).await?;
            if shared::ret_value(
                env.user().call("_is_internal", &[], &Object::new()).await?,
                "res.users._is_internal",
            )?
            .is_truthy()
            {
                // sudo: mail.message - only the user's own unread
                // notifications (needaction = True)
                let groups = env
                    .model("mail.message")
                    .sudo(true)
                    ._read_group(
                        &v!([
                            v!(["model", "=", "discuss.channel"]),
                            v!(["message_type", "!=", "user_notification"]),
                            v!(["needaction", "=", true]),
                        ]),
                        &["res_id".to_string()],
                        &[],
                        &[],
                        0,
                        None,
                        None,
                    )
                    .await?;
                for group in &groups {
                    // `[res_id for [res_id] in groups]`
                    if let Some(res_id) = group.as_slice().and_then(|row| row.first()) {
                        channel_ids.push(res_id.clone());
                    }
                }
            }
            Ok(Domain::condition("channel_type", "=", CondValue::from_value("channel"))
                .and_(Domain::condition("id", "in", CondValue::from_value(Value::from_vec(channel_ids)))))
        }
        "meeting" => {
            let pinned_channel_ids = pinned_channel_ids(env).await?;
            let is_video_full_screen = Domain::condition(
                "default_display_mode",
                "=",
                CondValue::from_value("video_full_screen"),
            )
            .or_(Domain::condition(
                "parent_channel_id.default_display_mode",
                "=",
                CondValue::from_value("video_full_screen"),
            ));
            Ok(Domain::condition("channel_type", "=", CondValue::from_value("group"))
                .and_(Domain::condition("id", "in", CondValue::from_value(Value::from_vec(pinned_channel_ids))))
                .and_(is_video_full_screen))
        }
        _ => menu_menu_tab_domain_of_parent(env, tab_id).await,
    }
}

/// `_get_menu_tab_filter_domain(self, tab_id, filter_id)` (discuss/messaging_menu.py:70).
pub async fn _get_menu_tab_filter_domain(
    env: &odoo_orm::environments::Environment,
    tab_id: &str,
    filter_id: &str,
) -> OdooResult<Domain> {
    match (tab_id, filter_id) {
        ("chat", "chat_unread") | ("channel", "channel_unread") | ("meeting", "meeting_unread") => {
            Ok(Domain::condition("self_member_id.is_unread", "=", CondValue::from_value(true)))
        }
        ("chat", "chat_group") => Ok(Domain::condition("channel_type", "=", CondValue::from_value("group"))),
        ("channel", "channel_thread") | ("meeting", "meeting_thread") => {
            Ok(Domain::condition("parent_channel_id", "!=", CondValue::from_value(false)))
        }
        ("meeting", "meeting_today") => {
            let domain = shared::ret_value(
                env.model("discuss.channel").call("_get_meeting_today_domain", &[], &Object::new()).await?,
                "discuss.channel._get_meeting_today_domain",
            )?;
            Ok(Domain::new(&domain)?)
        }
        _ => menu_tab_filter_domain_of_parent(env, tab_id, filter_id).await,
    }
}

/// `_get_menu_tab_priority_domain(self, tab_id)` (discuss/messaging_menu.py:88):
/// optional domain whose matching records are fetched first by the load more
/// route.
pub async fn _get_menu_tab_priority_domain(
    env: &odoo_orm::environments::Environment,
    tab_id: &str,
) -> OdooResult<Option<Domain>> {
    if tab_id == "meeting" {
        let domain = shared::ret_value(
            env.model("discuss.channel").call("_get_meeting_ongoing_domain", &[], &Object::new()).await?,
            "discuss.channel._get_meeting_ongoing_domain",
        )?;
        return Ok(Some(Domain::new(&domain)?));
    }
    Ok(None)
}

/// `store_messaging_menu_initialize_counters(self, store,
/// filter_id_by_tab_id_by_record_type)` (discuss/messaging_menu.py:95) — the
/// override of the registered handler.
pub async fn store_messaging_menu_initialize_counters(
    req: &Request,
    store: &StoreHandle,
    filter_id_by_tab_id_by_record_type: &Object,
) -> OdooResult<()> {
    let env = req.env()?;
    store_messaging_menu_initialize_counters_of_parent(req, store, filter_id_by_tab_id_by_record_type)
        .await?;
    let Some(filter_id_by_tab_id) = filter_id_by_tab_id_by_record_type
        .get("discuss.channel")
        .and_then(Value::as_object)
        .filter(|value| !value.is_empty())
    else {
        return Ok(());
    };
    // sudo: discuss.channel.member - only the user's own members, for
    // performance: the channels are then searched with their access rules.
    let unread_members = env
        .model("discuss.channel.member")
        .sudo(true)
        .search_fetch(
            &v!([
                v!(["is_self", "=", true]),
                v!(["is_pinned", "=", true]),
                v!(["is_unread", "=", true]),
                v!(["mute_until_dt", "=", false]),
            ]),
            None,
            0,
            None,
            None,
        )
        .await?;
    let unread_channel_ids = unread_members.recs("channel_id").await?;
    let mut important_domain = Domain::condition(
        "id",
        "in",
        CondValue::from_value(Value::from_vec(unread_channel_ids.ids().iter().map(Id::to_value).collect::<Vec<_>>())),
    );
    if shared::ret_value(
        env.user().call("_is_internal", &[], &Object::new()).await?,
        "res.users._is_internal",
    )?
    .is_truthy()
    {
        // sudo: mail.message - only the user's own unread notifications
        // (needaction = True)
        let groups = env
            .model("mail.message")
            .sudo(true)
            ._read_group(
                &v!([
                    v!(["model", "=", "discuss.channel"]),
                    v!(["message_type", "!=", "user_notification"]),
                    v!(["needaction", "=", true]),
                ]),
                &["res_id".to_string()],
                &[],
                &[],
                0,
                None,
                None,
            )
            .await?;
        let needaction_ids: Vec<Value> = groups
            .iter()
            .filter_map(|group| group.as_slice().and_then(|row| row.first()).cloned())
            .collect();
        important_domain =
            important_domain.or_(Domain::condition("id", "in", CondValue::from_value(Value::from_vec(needaction_ids))));
    }
    let important_channels = env
        .model("discuss.channel")
        .search_fetch(
            &domain_to_value(&Domain::condition("active", "=", CondValue::from_value(true)).and_(important_domain)),
            None,
            0,
            None,
            None,
        )
        .await?;
    let domain_by_tab_id = menu_counter_domain_by_tab_id(&env, filter_id_by_tab_id).await?;
    add_menu_tab_counters_to_store(store, &important_channels, &domain_by_tab_id).await?;
    Ok(())
}

/// The polish-notation list of a domain — the `Value` the search calls carry
/// (`Domain.__iter__`).
fn domain_to_value(domain: &Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// `store_messaging_menu_discuss_channel_load_more(self, store, tab_id, limit,
/// filter_ids=None, exclude_ids=None, search_term=None)`
/// (discuss/messaging_menu.py:136).
#[allow(clippy::too_many_arguments)]
pub async fn store_messaging_menu_discuss_channel_load_more(
    req: &Request,
    store: &StoreHandle,
    tab_id: &str,
    limit: i64,
    filter_ids: Option<&Value>,
    exclude_ids: Option<&Value>,
    search_term: Option<&str>,
) -> OdooResult<()> {
    let env = req.env()?;
    let mut domain =
        menu_load_more_domain(&env, tab_id, filter_ids, exclude_ids).await?;
    if let Some(search_term) = search_term.filter(|term| !term.is_empty()) {
        domain = domain.and_(Domain::condition("name", "ilike", CondValue::from_value(search_term)));
    }
    // Favorites first, plus any tab specific priority.
    let mut priority_domain = Domain::condition("self_member_id.is_favorite", "=", CondValue::from_value(true));
    if let Some(priority_extra_domain) = _get_menu_tab_priority_domain(&env, tab_id).await? {
        priority_domain = priority_domain.or_(priority_extra_domain);
    }
    let order = "last_interest_dt DESC NULLS LAST, id DESC";
    let mut channels = env
        .model("discuss.channel")
        .search_fetch(&domain_to_value(&domain.clone().and_(priority_domain.clone())), None, 0, Some(limit), Some(order))
        .await?;
    let remaining = limit - channels.len() as i64;
    if remaining > 0 {
        let exclude = Domain::condition(
            "id",
            "not in",
            CondValue::from_value(Value::from_vec(channels.ids().iter().map(Id::to_value).collect::<Vec<_>>())),
        );
        let rest = env
            .model("discuss.channel")
            .search_fetch(&domain_to_value(&domain.and_(exclude)), None, 0, Some(remaining), Some(order))
            .await?;
        channels = channels.union_one(&rest)?;
    }
    req.update_context(vals! {
        "channels": shared::rec_ids_value(&{
            let stored = env
                .model("discuss.channel")
                .browse(shared::ids_of(&shared::context_value(&env, "channels")?));
            stored.union_one(&channels)?
        })?,
        "add_channels_last_message": true,
        "add_channels_last_needaction": true,
    })?;
    // `store.resolve_data_request(lambda res: res.attr("is_fully_loaded",
    //  len(channels) < limit))`
    let is_fully_loaded = (channels.len() as i64) < limit;
    let fields = Fields::Fn(FieldFn::new(move |res| {
        let res = res.clone();
        Box::pin(async move {
            res.attr(
                "is_fully_loaded",
                AttrValue::Static(Value::Bool(is_fully_loaded)),
                None,
                false,
                false,
            )
            .await?;
            Ok(())
        })
    }));
    store.resolve_data_request(Some(fields), None).await?;
    Ok(())
}

/// `store_messaging_menu_get_most_popular_channels(self, store)`
/// (discuss/messaging_menu.py:174).
pub async fn store_messaging_menu_get_most_popular_channels(req: &Request, store: &StoreHandle) -> OdooResult<()> {
    let env = req.env()?;
    let results = env
        .model("discuss.channel.member")
        ._read_group(
            &v!([v!(["channel_id.channel_type", "=", "channel"])]),
            &["channel_id".to_string()],
            &[],
            &[],
            0,
            Some(3),
            Some("__count DESC, channel_id DESC"),
        )
        .await?;
    // `channels = self.env["discuss.channel"].browse([r[0].id for r in results])`
    let channel_ids: Vec<Id> = results
        .iter()
        .filter_map(|row| row.as_slice().and_then(|values| values.first()))
        .filter_map(Value::as_i64)
        .map(Id::Db)
        .collect();
    let channels = env.model("discuss.channel").browse(channel_ids);
    let stored = env
        .model("discuss.channel")
        .browse(shared::ids_of(&shared::context_value(&env, "channels")?));
    let channels = stored.union_one(&channels)?;
    // `store.add_global_values(lambda res: res.many("most_popular_channels", [],
    //  value=channels.ids))`
    let ids = shared::rec_ids_value(&channels)?;
    let fields = Fields::Fn(FieldFn::new(move |res| {
        let res = res.clone();
        let ids = ids.clone();
        Box::pin(async move {
            shared::many_with_ids_value(&res, "most_popular_channels", ids, &RelationParams::default()).await
        })
    }));
    store.add_global_values(Some(fields), Object::new()).await?;
    Ok(())
}
