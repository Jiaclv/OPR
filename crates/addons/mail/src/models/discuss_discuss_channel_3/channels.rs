//! The channel-level methods of `discuss.channel`
//! (discuss_channel.py:1605-1613, 1787-1802, 1872-1936, 2010-2072): the
//! message pinning, the recordings action, the channel-type helpers, the
//! rename / description change, the channel creation and the last-message
//! lateral-join queries.
//!
//! The Python notification bodies are `Markup` (pre-rendered HTML); the port
//! has no `Markup` type, so the bodies travel to `message_post` as strings
//! with `body_is_html=True`, and the plain-`str` operands of the Python
//! `Markup % (...)` formatting are escaped explicitly.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, CustomSql, Domain};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::{Query, TableSQL};
use odoo_tools::sql::{SqlArg, SQL};

use super::shared::{db_id, domain_value, ids_of_value, ids_value_list, ret_records, ret_value};

method! {
    /// `set_message_pin(self, message_id, pinned)` (discuss_channel.py:1605):
    /// pin/unpin a message on the channel; a successful pin is logged in the
    /// chatter. The base implementation (mail_thread.py:3116) returns whether
    /// the message exists and was (un)pinned.
    pub async fn set_message_pin(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_id: Value = p.get("message_id", Value::Null)?;
        let pinned: bool = p.get("pinned", false)?;
        p.done()?;
        recs.ensure_one()?;
        if recs.get("is_readonly").await?.is_truthy()
            && !recs.get("can_self_edit_readonly_channel").await?.is_truthy()
        {
            return Err(OdooError::user("You cannot pin messages in a read-only channel."));
        }
        let result = ret_value(
            cx.call_super(recs, &[message_id.clone(), Value::from(pinned)], &Object::new()).await?,
            "set_message_pin",
        )?;
        if pinned && result.is_truthy() {
            // Markup('<a href="#" data-oe-type="highlight" data-oe-id="%s">%s</a>') % (
            //     message_id,
            //     _('%(user_name)s pinned a message to this channel.',
            //       user_name=self.self_member_id._get_html_link_title()),
            // )
            let html_link_title = ret_value(
                recs.recs("self_member_id")
                    .await?
                    .call("_get_html_link_title", &[], &Object::new())
                    .await?,
                "discuss.channel.member._get_html_link_title",
            )?;
            // the translation `%` inserts the link title verbatim
            let pinned_text =
                format!("{} pinned a message to this channel.", html_link_title.to_string());
            // the outer Markup % escapes its plain-str operands (markupsafe)
            let highlight_link = format!(
                "<a href=\"#\" data-oe-type=\"highlight\" data-oe-id=\"{}\">{}</a>",
                message_id.to_string(),
                odoo_tools::misc::html_escape(&Value::from(pinned_text.as_str())),
            );
            let see_all_pins = odoo_tools::misc::html_escape(&Value::from("See all pinned messages."));
            let notification = format!(
                "\n                <div data-oe-type=\"pin\" class=\"o_mail_notification\">\n                    {highlight_link}\n                    <a href=\"#\" data-oe-type=\"pin-menu\">{see_all_pins}</a>\n                </div>\n            "
            );
            recs.call(
                "message_post",
                &[],
                &vals! {
                    "body": Value::Str(notification),
                    "body_is_html": true, // the Markup body travels as pre-rendered HTML
                    "message_type": "notification",
                    "subtype_xmlid": "mail.mt_comment",
                },
            )
            .await?;
        }
        Ok(Ret::Value(result))
    }
}

method! {
    /// `action_view_recordings(self)` (discuss_channel.py:1787): open the
    /// call histories of the channel (form view directly when there is only
    /// one).
    pub async fn action_view_recordings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let domain = v!([
            v!(["channel_id", "=", Value::Int(db_id(&recs.id()?)?)]),
            v!(["artifact_ids", "any", v!([v!(["recording_upload_pending", "=", false])])]),
        ]);
        let call_histories = recs
            .env()
            .model("discuss.call.history")
            .search(&domain, 0, Some(2), None)
            .await?;
        let action = ret_value(
            recs.env()
                .model("ir.actions.act_window")
                .call("_for_xml_id", &[v!("mail.discuss_call_history_action")], &Object::new())
                .await?,
            "ir.actions.act_window._for_xml_id",
        )?;
        let mut action = Object::from_value(&action)?;
        action.insert("domain".to_string(), domain);
        if call_histories.len() == 1 {
            action.insert("res_id".to_string(), v!(db_id(&call_histories.id()?)?));
            action.insert("view_mode".to_string(), v!("form"));
            // action["views"] = [view for view in action["views"] if view[1] == "form"]
            let views = action.get("views").cloned().unwrap_or(Value::Array(Vec::new()));
            let form_views: Vec<Value> = views
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter(|view| {
                    view.as_slice()
                        .and_then(|parts| parts.get(1))
                        .is_some_and(|mode| mode.py_eq(&v!("form")))
                })
                .cloned()
                .collect();
            action.insert("views".to_string(), Value::from_vec(form_views));
        }
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `_allow_invite_by_email(self)` (discuss_channel.py:1872): whether the
    /// channel can be joined through an email invitation.
    pub async fn _allow_invite_by_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let channel_type = recs.get("channel_type").await?.to_string();
        let group_public_id = recs.get("group_public_id").await?;
        Ok(Ret::Value(Value::from(
            channel_type == "group"
                || channel_type == "chat"
                || (channel_type == "channel" && !group_public_id.is_truthy()),
        )))
    }
}

method! {
    /// `_types_allowing_seen_infos(self)` (discuss_channel.py:1877): the
    /// channel types which allow sending seen infos notification on the
    /// channel.
    pub async fn _types_allowing_seen_infos(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(v!(["chat", "group"]).into())
    }
}

method! {
    /// `_types_allowing_unfollow(self)` (discuss_channel.py:1882): the
    /// channel types which allow leaving the channel, channel will be
    /// unpinned otherwise.
    pub async fn _types_allowing_unfollow(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(v!(["channel", "group"]).into())
    }
}

method! {
    /// `_member_based_naming_channel_types(self)` (discuss_channel.py:1887):
    /// the channel types that use member-based naming, specifically the
    /// `channel_name_member_ids` field.
    pub async fn _member_based_naming_channel_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(v!(["group"]).into())
    }
}

method! {
    /// `_lazy_load_members_channel_types(self)` (discuss_channel.py:1893):
    /// the channel types that load members lazily.
    pub async fn _lazy_load_members_channel_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(v!(["channel", "group"]).into())
    }
}

method! {
    /// `channel_rename(self, name)` (discuss_channel.py:1897): rename the
    /// channel and log the change in the chatter.
    pub async fn channel_rename(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: Value = p.get("name", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        recs.call("write", &[Value::Object(vals! {"name": name.clone()})], &Object::new()).await?;
        // Markup('<div data-oe-type="channel_rename" ...>%s</div>') % name —
        // the plain-str operand is escaped by the Markup formatting
        let body = format!(
            "<div data-oe-type=\"channel_rename\" class=\"o_mail_notification\">{}</div>",
            odoo_tools::misc::html_escape(&name),
        );
        recs.call(
            "message_post",
            &[],
            &vals! {
                "body": Value::Str(body),
                "body_is_html": true, // the Markup body travels as pre-rendered HTML
                "message_type": "notification",
                "subtype_xmlid": "mail.mt_comment",
            },
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `channel_change_description(self, description)`
    /// (discuss_channel.py:1903).
    pub async fn channel_change_description(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let description: Value = p.get("description", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        recs.call("write", &[Value::Object(vals! {"description": description})], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_create_channel(self, name, group_id, is_readonly=False)`
    /// (discuss_channel.py:1918), `@api.model`: create a channel and add the
    /// current partner, broadcast it (to make the user directly listen to it
    /// when polling).
    pub async fn _create_channel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: Value = p.get("name", Value::Null)?;
        let group_id: Value = p.get("group_id", Value::Null)?;
        let is_readonly: bool = p.get("is_readonly", false)?;
        p.done()?;
        // create the channel
        let new_channel = ret_records(
            recs
                .call(
                    "create",
                    &[v!({"channel_type": "channel", "name": name.clone(), "is_readonly": is_readonly})],
                    &Object::new(),
                )
                .await?,
            recs,
            "discuss.channel.create",
        )?;
        // group = self.env['res.groups'].search([('id', '=', group_id)]) if group_id else None
        let group = if group_id.is_truthy() {
            let search_domain = v!([v!(["id", "=", group_id.clone()])]);
            Some(
                ret_records(
                    recs.env().model("res.groups").call("search", &[search_domain], &Object::new()).await?,
                    recs,
                    "res.groups.search",
                )?,
            )
        } else {
            None
        };
        // new_channel.group_public_id = group.id if group else None
        let group_public_id = match &group {
            Some(group) if !group.is_empty() => Value::Int(db_id(&group.id()?)?),
            _ => Value::Null,
        };
        new_channel.set("group_public_id", group_public_id).await?;
        // Markup('<div class="o_mail_notification">%s</div>') % _("created this channel.")
        let notification = format!(
            "<div class=\"o_mail_notification\">{}</div>",
            odoo_tools::misc::html_escape(&Value::from("created this channel.")),
        );
        new_channel
            .call(
                "message_post",
                &[],
                &vals! {
                    "body": Value::Str(notification),
                    "body_is_html": true, // the Markup body travels as pre-rendered HTML
                    "message_type": "notification",
                    "subtype_xmlid": "mail.mt_comment",
                },
            )
            .await?;
        Ok(Ret::Records(new_channel))
    }
}

/// The `Domain.custom(to_sql=...)` of the last-message queries
/// (discuss_channel.py:2023-2025): ``SQL("%s = discuss_channel.id", table.res_id)``
/// — the `res_id` of the searched mail.message table compared to the literal
/// `discuss_channel.id`.
fn res_id_equals_channel_id() -> OdooResult<CustomSql> {
    Ok(Arc::new(|table: &TableSQL| {
        Box::pin(async move {
            Ok(SQL::format(
                "%s = discuss_channel.id",
                [SqlArg::Sql(table.get_path_sql("res_id").await?)],
            )?)
        })
    }))
}

/// Build the lateral-join query of `_get_last_messages` /
/// `_get_last_needaction_messages`: ``messages._search(domain, order='id
/// desc', limit=1)`` runs through the method chain (its `Query` travels as a
/// token) and its `subselect()` is spliced into the SQL.
async fn last_message_sql(
    recs: &Records,
    messages: &Records,
    domain: &Domain,
    select_column: &str,
) -> OdooResult<SQL> {
    let mut kwargs = Object::new();
    kwargs.insert("domain".to_string(), domain_value(domain));
    kwargs.insert("limit".to_string(), v!(1));
    kwargs.insert("order".to_string(), v!("id desc"));
    let token = ret_value(messages.call("_search", &[], &kwargs).await?, "mail.message._search")?;
    let messages_query = Query::from_token(&token).ok_or_else(|| {
        OdooError::internal("mail.message._search did not return its query as a token (Query::to_token)")
    })?;
    Ok(SQL::format(
        format!(
            "\n                   SELECT {select_column}\n                     FROM discuss_channel\n        LEFT JOIN LATERAL %s AS t({select_column}) ON TRUE\n                    WHERE discuss_channel.id IN %s\n                 GROUP BY discuss_channel.id, t.{select_column}\n                 ORDER BY discuss_channel.id\n            ",
        ),
        [
            SqlArg::Sql(messages_query.subselect(&[])?),
            SqlArg::Value(Value::Tuple(ids_value_list(recs)?)),
        ],
    )?)
}

/// The first column of each row (Python unpacks ``for mid, in rows``): a
/// wider row is an internal error, a falsy id is skipped (``if mid``).
fn single_column_truthy_ids(rows: Vec<Vec<Value>>) -> OdooResult<Vec<i64>> {
    let mut ids = Vec::with_capacity(rows.len());
    for mut row in rows {
        if row.len() != 1 {
            return Err(OdooError::internal(
                "the last-message query should return single-column rows",
            ));
        }
        let mid = row.pop().expect("checked len above");
        if mid.is_truthy() {
            ids.push(
                mid.as_i64()
                    .ok_or_else(|| OdooError::internal("the last-message query should return ids"))?,
            );
        }
    }
    Ok(ids)
}

method! {
    /// `_get_last_messages(self)` (discuss_channel.py:2010): return the last
    /// message for each of the given channels.
    pub async fn _get_last_messages(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let messages = recs.env().model("mail.message");
        if recs.is_empty() {
            return Ok(Ret::Records(messages));
        }
        // Build the subquery, we know the model and must inject the same
        // security rules as in the `_search` method. The search is optimized
        // to return a query without executing anything if the model is fixed.
        // ``res_id in`` is copied into the message access rule subquery,
        // which would otherwise list every readable channel.
        let domain = Domain::condition("model", "=", CondValue::from_value(v!(recs.model_name())))
            .and_(Domain::condition(
                "res_id",
                "in",
                CondValue::from_value(Value::from_vec(ids_value_list(recs)?)),
            ))
            .and_(Domain::custom(Some(res_id_equals_channel_id()?), None, None)?);
        let sql = last_message_sql(recs, &messages, &domain, "last_message_id").await?;
        let rows = recs.env().execute_query(&sql).await?;
        Ok(Ret::Records(messages.browse(single_column_truthy_ids(rows)?)))
    }
}

method! {
    /// `_get_last_needaction_messages(self)` (discuss_channel.py:2042): the
    /// last needaction message for each of the given channels.
    pub async fn _get_last_needaction_messages(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let messages = recs.env().model("mail.message");
        if recs.is_empty() {
            return Ok(Ret::Records(messages));
        }
        let domain = Domain::condition("model", "=", CondValue::from_value(v!(recs.model_name())))
            .and_(Domain::condition(
                "res_id",
                "in",
                CondValue::from_value(Value::from_vec(ids_value_list(recs)?)),
            ))
            .and_(Domain::condition("needaction", "=", CondValue::from_value(true)))
            .and_(Domain::custom(Some(res_id_equals_channel_id()?), None, None)?);
        let sql = last_message_sql(recs, &messages, &domain, "last_needaction_message_id").await?;
        let rows = recs.env().execute_query(&sql).await?;
        Ok(Ret::Records(messages.browse(single_column_truthy_ids(rows)?)))
    }
}

method! {
    /// `_clean_empty_message(self, message)` (discuss_channel.py:2070): the
    /// thread link of the emptied message is cleared too (the base method
    /// unlinks the message link previews, mail_thread.py:5314). ``message``
    /// travels as its id.
    pub async fn _clean_empty_message(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        let message = recs.env().model("mail.message").browse(ids_of_value(&message_value));
        message.set("parent_id", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}
