//! The thread message update methods of `mail.thread`
//! (`mail_thread.py:5149-5318`): `message_change_thread`,
//! `_message_update_content` (with its HTML "edited" span, driven by the
//! `odoo_tools::mail::Dom` port of lxml), `_clean_empty_message` and the
//! no-op `_store_message_update_extra_fields`.

use odoo::prelude::*;
use odoo_orm::fields_temporal;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{id_or_false, ids_value_list, message_of, model_and_ids_of_value, or_value, ret_value};

method! {
    /// `message_change_thread(self, new_thread, new_parent_message=False)`
    /// (mail_thread.py:5149): transfer the list of the mail thread messages
    /// from an model to another.
    ///
    /// :param id : the old res_id of the mail.message
    /// :param new_res_id : the new res_id of the mail.message
    /// :param new_model : the name of the new model of the mail.message
    ///
    /// Example :   my_lead.message_change_thread(my_project_task)
    ///             will transfer the context of the thread of my_lead to
    ///             my_project_task
    ///
    /// `new_thread` and `new_parent_message` are recordsets of models the
    /// receiver cannot know: they travel through the dynamic call as
    /// `[model_name, [ids...]]` values (contract §13).
    pub async fn message_change_thread(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let new_thread_value: Value = p.get("new_thread", Value::Null)?;
        let new_parent_message: Value = p.get("new_parent_message", Value::Bool(false))?;
        p.done()?;
        let (new_thread_model, new_thread_ids) = model_and_ids_of_value(&new_thread_value);
        let new_thread_model = new_thread_model
            .ok_or_else(|| OdooError::internal("new_thread should travel as a [model_name, [ids]] value"))?;
        recs.ensure_one()?;
        recs.check_access("read").await?;
        let new_thread = recs.env().model(&new_thread_model).browse(new_thread_ids);
        new_thread.check_access("read").await?;
        // get the ids of the comment and not-comment of the thread
        // TDE check: sudo on mail.message, to be sure all messages are moved ?
        let mail_message = recs.env().model("mail.message");
        let messages = mail_message
            .search(
                &v!([
                    v!(["model", "=", recs.model_name()]),
                    v!(["res_id", "=", id_or_false(recs)?]),
                    v!(["message_type", "!=", "user_notification"]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        let non_generic_messages = messages
            .filtered(|m| {
                Box::pin(async move { Ok(m.recs("subtype_id").await?.get("res_model").await?.is_truthy()) })
            })
            .await?;
        let generic_messages = messages.difference(&non_generic_messages)?;

        // update the messages
        let mut msg_vals = vals! {
            "res_id": id_or_false(&new_thread)?,
            "model": v!(new_thread.model_name()),
        };
        if new_parent_message.is_truthy() {
            msg_vals.insert("parent_id".to_string(), id_or_false(&records_of_parent(&recs, &new_parent_message)?)?);
        }
        generic_messages.sudo(true).write(msg_vals.clone()).await?;

        let mut messages_with_description = recs.env().model("mail.message");
        if recs.model_name() != new_thread.model_name() {
            msg_vals.insert("subtype_id".to_string(), Value::Null);
            messages_with_description = non_generic_messages
                .filtered(|msg| {
                    Box::pin(async move { Ok(msg.recs("subtype_id").await?.get("description").await?.is_truthy()) })
                })
                .await?;
            for message in messages_with_description.iter() {
                let description = message.recs("subtype_id").await?.get("description").await?.to_string();
                let body = message.get("body").await?.to_string();
                let content = odoo_tools::mail::append_content_to_html(&description, &body, true, false, None, true);
                // only admin can modify model and res_id, so use sudo
                let mut message_vals = msg_vals.clone();
                message_vals.insert("body".to_string(), Value::from(content));
                message.sudo(true).write(message_vals).await?;
            }
        }

        non_generic_messages
            .difference(&messages_with_description)?
            .sudo(true)
            .write(msg_vals)
            .await?;
        Ok(Ret::Value(v!(true)))
    }
}

/// The `new_parent_message` argument of `message_change_thread`: a mail
/// message record (it travels as its id, the receiver browses it on
/// `mail.message`).
fn records_of_parent(recs: &Records, value: &Value) -> OdooResult<Records> {
    let ids = super::shared::db_ids_of_value(value).into_iter().map(Id::Db).collect::<Vec<_>>();
    Ok(recs.env().model("mail.message").browse(ids))
}

method! {
    /// `_message_update_content(self, message, /, *, body,
    /// attachment_ids=None, partner_ids=None, strict=True, **kwargs)`
    /// (mail_thread.py:5199): update message content. Currently does not
    /// support attachments specific code (see
    /// ``_process_attachments_for_post``), to be added when necessary.
    ///
    /// Private method to use for tooling, do not expose to interface as
    /// editing messages should be avoided at all costs (think of:
    /// notifications already sent, ...).
    ///
    /// :param <mail.message> message: message to update, should be linked to
    ///   self through model and res_id;
    /// :param str body: new body (None to skip its update);
    /// :param list attachment_ids: list of new attachments IDs, replacing old
    ///   one (None to skip its update);
    /// :param list attachment_ids: list of new partner IDs that are mentioned;
    /// :param bool strict: whether to check for allowance before updating
    ///   content. This should be skipped only when really necessary as it
    ///   creates issues with already-sent notifications, lack of content
    ///   tracking, ...
    ///
    /// Kwargs are supported, notably to match mail.message fields to update.
    /// See content of this method for more details about supported keys.
    pub async fn _message_update_content(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        let body: Value = p.get("body", Value::Null)?;
        let attachment_ids: Value = p.get("attachment_ids", Value::Null)?;
        let partner_ids: Value = p.get("partner_ids", Value::Null)?;
        let strict: bool = p.get("strict", true)?;
        let (_rest_args, rest_kwargs) = p.remaining();
        let message = message_of(recs, &message_value);
        recs.ensure_one()?;
        if strict {
            recs.call("_check_can_update_message_content", &[message_value.clone()], &Object::new()).await?;
        }

        let mut msg_values = Object::new();
        if !body.is_null() {
            // Python: `if body or not message._filter_empty():`
            let filter_empty = ret_value(message.call("_filter_empty", &[], &Object::new()).await?, "mail.message._filter_empty")?
                .is_truthy();
            if body.is_truthy() || !filter_empty {
                // Python: `html.fragment_fromstring(escape(body), create_parent="div")`
                // — the bodies that reach this method are markupsafe Markup
                // values and `escape` is the identity on them, so the port
                // (which has no Markup marker) parses the body as is
                let mut dom = odoo_tools::mail::Dom::parse_html(&format!("<div>{}</div>", body.to_string()), false);
                let tree = dom
                    .structure_children(dom.root())
                    .into_iter()
                    .find(|&child| dom.is_element(child))
                    .ok_or_else(|| OdooError::internal("the parsed message body has no wrapper element"))?;
                for edited_span in dom
                    .iter_elements(tree)
                    .into_iter()
                    .filter(|&id| {
                        dom.tag(id) == Some("span") && dom.attr(id, "class") == Some("o-mail-Message-edited")
                    })
                    .collect::<Vec<_>>()
                {
                    dom.drop_tree(edited_span);
                }
                let children = dom.structure_children(tree);
                if !children.is_empty() {
                    // body is a valid html. If the last element is a div or p,
                    // add the edited span inside it to avoid the edit markup
                    // to be on its own line. Otherwise, append it to the end of
                    // the last element.
                    let email_add_signature = message.get("email_add_signature").await?.is_truthy();
                    let target_index =
                        if !email_add_signature && children.len() >= 2 { children.len() - 2 } else { children.len() - 1 };
                    let target_tag = dom.tag(children[target_index]).unwrap_or_default().to_string();
                    let last_div_element =
                        if target_tag == "div" || target_tag == "p" { children[target_index] } else { tree };
                    if dom.structure_child_count(last_div_element) > 0 {
                        let last_child = dom.structure_children(last_div_element)[dom.structure_child_count(last_div_element) - 1];
                        if let Some(tail) = dom.tail(last_child) {
                            if !tail.ends_with(' ') {
                                dom.set_tail(last_child, Some(&format!("{tail} ")));
                            }
                        }
                    } else if let Some(text) = dom.text(last_div_element) {
                        if !text.ends_with(' ') {
                            dom.set_text(last_div_element, Some(&format!("{text} ")));
                        }
                    }
                    let now_string = fields_temporal::datetime_to_string(&Value::Datetime(fields_temporal::datetime_now()))?
                        .to_string();
                    let span = dom.append_element(last_div_element, "span");
                    dom.set_attr(span, "class", Some("o-mail-Message-edited"));
                    dom.set_attr(span, "data-o-datetime", Some(now_string.as_str()));
                    // Python: `(tree.text or "") + Markup("".join(etree.tostring(child,
                    //          encoding="unicode") for child in tree))` — lxml's
                    // tostring includes the tail of the serialized element
                    let mut body_html = dom.text(tree).unwrap_or_default();
                    for child in dom.structure_children(tree) {
                        body_html.push_str(&odoo_tools::mail::dom_serialize(&dom, child, "html"));
                        if let Some(tail) = dom.tail(child) {
                            body_html.push_str(&escape_html_text(&tail));
                        }
                    }
                    msg_values.insert("body".to_string(), Value::from(body_html));
                } else {
                    // body is plain text
                    let text = dom.text(tree).unwrap_or_default();
                    let now_string =
                        fields_temporal::datetime_to_string(&Value::Datetime(fields_temporal::datetime_now()))?
                            .to_string();
                    msg_values.insert(
                        "body".to_string(),
                        Value::from(format!(
                            "{}<span class='o-mail-Message-edited' data-o-datetime='{now_string}'/>",
                            odoo_tools::misc::html_escape(&Value::from(text)),
                        )),
                    );
                }
            } else {
                msg_values.insert("body".to_string(), Value::from(""));
            }
        }
        if !attachment_ids.is_null() {
            // None means "no update"
            let target_attachments = recs
                .env()
                .model("ir.attachment")
                .browse(super::shared::db_ids_of_value(&attachment_ids).into_iter().map(Id::Db).collect::<Vec<_>>())
                .exists()
                .await?;
            let message_attachments = message.recs("attachment_ids").await?;
            let attachments_to_remove = message_attachments.difference(&target_attachments)?;
            if !attachments_to_remove.is_empty() {
                attachments_to_remove.call("_delete_and_notify", &[message_value.clone()], &Object::new()).await?;
            }
            let attachments_to_add = target_attachments.difference(&message_attachments)?;
            if !attachments_to_add.is_empty() {
                let processed = ret_value(
                    recs
                        .call(
                            "_process_attachments_for_post",
                            &[v!([]), Value::from_vec(ids_value_list(&attachments_to_add)?)],
                            &vals! {
                                "body": body.clone(),
                                "model": v!(recs.model_name()),
                                "res_id": id_or_false(recs)?,
                            },
                        )
                        .await?,
                    "_process_attachments_for_post",
                )?;
                if let Some(processed) = processed.as_object() {
                    for (key, value) in processed {
                        msg_values.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        if !partner_ids.is_null() {
            // Python: `[int(pid) for pid in partner_ids] or False`
            let ids = Value::from_vec(super::shared::db_ids_of_value(&partner_ids).into_iter().map(Value::Int).collect::<Vec<_>>());
            msg_values.insert("partner_ids".to_string(), or_value(&ids, Value::Bool(false)));
        }
        if rest_kwargs.contains_key("subject") {
            msg_values.insert("subject".to_string(), rest_kwargs.get("subject").cloned().unwrap_or(Value::Bool(false)));
        }
        if !msg_values.is_empty() {
            message.write(msg_values).await?;
        }
        if ret_value(message.call("_filter_empty", &[], &Object::new()).await?, "mail.message._filter_empty")?.is_truthy() {
            recs.call("_clean_empty_message", &[message_value.clone()], &Object::new()).await?;
        }

        if rest_kwargs.contains_key("scheduled_date") {
            let scheduled_date = rest_kwargs.get("scheduled_date").cloned().unwrap_or(Value::Bool(false));
            if scheduled_date.is_truthy() {
                // update scheduled datetime
                recs
                    .env()
                    .model("mail.message.schedule")
                    .sudo(true)
                    .call(
                        "_update_message_scheduled_datetime",
                        &[message_value.clone(), scheduled_date],
                        &Object::new(),
                    )
                    .await?;
            } else {
                // (re)send notifications
                recs.env().model("mail.message.schedule").sudo(true).call("_send_message_notifications", &[message_value.clone()], &Object::new()).await?;
            }
        }
        if !body.is_null() {
            // sudo: mail.message.translation - discarding translations of
            // message after editing it
            recs
                .env()
                .model("mail.message.translation")
                .sudo(true)
                .search(&v!([v!(["message_id", "=", id_or_false(&message)?])]), 0, None, None)
                .await?
                .unlink()
                .await?;
        }
        // Python: `Store(bus_channel=message).add(message, lambda res: (...
        //         res.many("attachment_ids", "_store_attachment_fields", sort="id"),
        //         res.attr("body"), res.many("partner_ids", ..., sort="id"),
        //         res.attr("pinned_at"), res.attr("subject"), res.attr("write_date"),
        //         res.from_method("_store_linked_messages_fields"),
        //         self._store_message_update_extra_fields(res),
        //         res.attr("translationValue", False, predicate=...),))`
        todo!("TODO(port): mail_thread.py:5294 needs mail.tools.discuss::Store (mail/tools/discuss.py is not ported)")
    }
}

/// `&`/`<`/`>` escaping of a text run (the lxml text serializer, used for the
/// tails the DOM serializer leaves out).
fn escape_html_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

method! {
    /// `_clean_empty_message(self, message)` (mail_thread.py:5314).
    pub async fn _clean_empty_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_value: Value = p.get("message", Value::Null)?;
        p.done()?;
        let message = message_of(recs, &message_value);
        message.recs("message_link_preview_ids").await?.call("_unlink_and_notify", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_store_message_update_extra_fields(self, res)` (mail_thread.py:5317):
    /// an extension point — the body of the Python method is `pass`.
    pub async fn _store_message_update_extra_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}
