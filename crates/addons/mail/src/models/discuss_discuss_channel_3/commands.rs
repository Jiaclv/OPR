//! The slash commands and the grouped-read override of `discuss.channel`
//! (discuss_channel.py:2085-2181): `execute_command_help`,
//! `_execute_command_help_message_extra`, `execute_command_who` and
//! `web_read_group`.
//!
//! The help/who messages are built like the Python ones: the member list is
//! formatted with `tools.format_list` (whose placeholders `%(member_<id>)s`
//! are then substituted with the member HTML links — a plain `str` `%`
//! substitution, so the links are inserted verbatim). The `Markup("<b>")` /
//! `Markup("<br>")` parts are pre-rendered HTML pieces inserted verbatim.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, format_list, rec_ids_value, ret_value, substitute_member_links};

method! {
    /// `execute_command_help(self, **kwargs)` (discuss_channel.py:2085):
    /// send the help message of the channel as a transient message to the
    /// current user.
    pub async fn execute_command_help(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // **kwargs (unused, like the Python body)
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let channel_type = recs.get("channel_type").await?.to_string();
        let msg = if channel_type == "channel" {
            // _("You are in %(bold_start)s#%(channel_name)s%(bold_end)s.",
            //   bold_start=Markup("<b>"), bold_end=Markup("</b>"),
            //   channel_name=self.name)
            format!("You are in <b>#{}</b>.", recs.get("name").await?.to_string())
        } else {
            // members = self.channel_member_ids - self.self_member_id
            let members = recs
                .recs("channel_member_ids")
                .await?
                .difference(&recs.recs("self_member_id").await?)?;
            if !members.is_empty() {
                // member_names = html_escape(format_list(self.env, [
                //     f"%(member_{member.id})s" for member in members])) % {
                //     f"member_{member.id}": member._get_member_html_link() ...}
                let mut list_items: Vec<Value> = Vec::new();
                for member in members.iter() {
                    list_items.push(v!(format!("%(member_{})s", db_id(&member.id()?)?)));
                }
                let joined = format_list(&list_items)?;
                let mut links: Vec<(i64, String)> = Vec::new();
                for member in members.iter() {
                    let link = ret_value(
                        member
                            .call("_get_member_html_link", &[], &Object::new())
                            .await?,
                        "discuss.channel.member._get_member_html_link",
                    )?;
                    links.push((db_id(&member.id()?)?, link.to_string()));
                }
                let member_names = substitute_member_links(
                    &odoo_tools::misc::html_escape(&Value::from(joined.as_str())),
                    &links,
                );
                format!("You are in a private conversation with {member_names}.")
            } else {
                "You are alone in a private conversation.".to_string()
            }
        };
        // msg += self._execute_command_help_message_extra()
        let extra = ret_value(
            recs.call("_execute_command_help_message_extra", &[], &Object::new()).await?,
            "_execute_command_help_message_extra",
        )?;
        let msg = format!("{msg}{}", extra.to_string());
        recs.env()
            .user()
            .call("_bus_send_transient_message", &[rec_ids_value(recs)?, Value::from(msg)], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_execute_command_help_message_extra(self)` (discuss_channel.py:2109):
    /// the mention / command / emoji hints appended to the help message.
    pub async fn _execute_command_help_message_extra(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // _("%(new_line)s%(new_line)s%(bold_start)s@username%(bold_end)s to
        //    mention someone...") with new_line=Markup("<br>"),
        // bold_start=Markup("<b>"), bold_end=Markup("</b>")
        Ok(Ret::Value(Value::from(
            "<br><br><b>@username</b> to mention someone<br><b>@role</b> to notify multiple people<br><b>/command</b> to run a command<br><b>::shortcut</b> to insert a canned response<br><b>:emoji:</b> to insert an emoji",
        )))
    }
}

method! {
    /// `execute_command_who(self, **kwargs)` (discuss_channel.py:2123):
    /// send the member list of the conversation as a transient message to the
    /// current user (30 members at most, then "more").
    pub async fn execute_command_who(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // **kwargs (unused, like the Python body)
        Params::new(args, kwargs).done()?;
        let all_other_members = recs
            .recs("channel_member_ids")
            .await?
            .difference(&recs.recs("self_member_id").await?)?;
        let msg = if !all_other_members.is_empty() {
            // members = all_other_members[:30]
            let members: Vec<Records> = all_other_members.iter().take(30).collect();
            let mut list_params: Vec<Value> = Vec::new();
            for member in &members {
                list_params.push(v!(format!("%(member_{})s", db_id(&member.id()?)?)));
            }
            if all_other_members.len() != members.len() {
                list_params.push(v!("more"));
            } else {
                list_params.push(v!("you"));
            }
            let joined = format_list(&list_params)?;
            let mut links: Vec<(i64, String)> = Vec::new();
            for member in &members {
                let link = ret_value(
                    member
                        .call("_get_member_html_link", &[], &Object::new())
                        .await?,
                    "discuss.channel.member._get_member_html_link",
                )?;
                links.push((db_id(&member.id()?)?, link.to_string()));
            }
            let member_names = substitute_member_links(
                &odoo_tools::misc::html_escape(&Value::from(joined.as_str())),
                &links,
            );
            format!("Members of this conversation: {member_names}.")
        } else {
            "You are alone in this channel.".to_string()
        };
        recs.env()
            .user()
            .call("_bus_send_transient_message", &[rec_ids_value(recs)?, Value::from(msg)], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `web_read_group(self, domain, groupby, aggregates=(), limit=None,
    /// offset=0, order=None, *, auto_unfold=False, opening_info=None,
    /// unfold_read_specification=None, unfold_read_default_limit=80,
    /// groupby_read_specification=None)` (discuss_channel.py:2144),
    /// `@api.model`: open the "None" group initially when grouping on
    /// `discuss_category_id` (most of the channels aren't linked to any
    /// category), then run the standard `web_read_group`.
    pub async fn web_read_group(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", Value::Null)?;
        let groupby: Value = p.get("groupby", Value::Null)?;
        let aggregates: Value = p.get("aggregates", Value::Tuple(Vec::new()))?;
        let limit: Value = p.get("limit", Value::Null)?;
        let offset: i64 = p.get("offset", 0)?;
        let order: Value = p.get("order", Value::Null)?;
        let auto_unfold: bool = p.get("auto_unfold", false)?;
        let mut opening_info: Value = p.get("opening_info", Value::Null)?;
        let unfold_read_specification: Value = p.get("unfold_read_specification", Value::Null)?;
        let unfold_read_default_limit: Value = p.get("unfold_read_default_limit", v!(80))?;
        let groupby_read_specification: Value = p.get("groupby_read_specification", Value::Null)?;
        p.done()?;
        let first_groupby = groupby.as_slice().unwrap_or_default().first().cloned();
        if opening_info.is_null() && first_groupby.is_some_and(|name| name.py_eq(&v!("discuss_category_id"))) {
            // Open the "None" group initially, most of the channels aren't
            // linked to any category.
            opening_info = v!([Value::Object(vals! {
                "value": false,
                "folded": false,
                "offset": 0,
                "limit": unfold_read_default_limit.clone(),
            })]);
        }
        cx.call_super(
            recs,
            &[domain, groupby, aggregates, limit, Value::from(offset), order],
            &vals! {
                "auto_unfold": auto_unfold,
                "opening_info": opening_info,
                "unfold_read_specification": unfold_read_specification,
                "unfold_read_default_limit": unfold_read_default_limit,
                "groupby_read_specification": groupby_read_specification,
            },
        )
        .await
    }
}
