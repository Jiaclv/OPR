//! Port of the business methods of `MailActivity`
//! (`odoo/addons/mail/models/mail_activity.py`, unit mail-mdl-ir_ui_menu):
//! `action_notify`, the done/feedback actions, `_action_done`, the dialog and
//! document actions, the reschedule actions, `_store_activity_fields` and
//! `get_activity_data`.

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;

method! {
    /// `action_notify(self)` (mail_activity.py:619): send the notification to
    /// the assigned users.
    pub async fn action_notify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // classified = self._classify_by_model()
        let mut classified = super::mail_activity::classify_by_model(recs).await?;
        for (_model, activity_data) in classified.iter_mut() {
            // records_sudo = self.env[model].sudo().browse(activity_data['record_ids'])
            // activity_data['record_ids'] = set(records_sudo.exists().ids)
            //   (in case record was cascade-deleted in DB, skipping unlink override)
            let records_sudo = recs
                .env()
                .model(&_model)
                .sudo(true)
                .browse(activity_data.record_ids.iter().map(|id| Id::Db(*id)).collect::<Vec<_>>());
            let existing = records_sudo.exists().await?;
            let existing_ids: HashSet<i64> = existing.ids().iter().filter_map(Id::as_i64).collect();
            activity_data.record_ids.retain(|id| existing_ids.contains(id));
        }

        // to_notify = self.filtered(lambda act: act.res_model and act.user_id
        //     and act.res_id in classified[act.res_model]['record_ids'])
        let to_notify = recs
            .filtered(|act| {
                let classified = classified.clone();
                Box::pin(async move {
                    let res_model = act.get("res_model").await?;
                    if !res_model.is_truthy() || !act.get("user_id").await?.is_truthy() {
                        return Ok(false);
                    }
                    let Some(model) = res_model.as_str() else {
                        return Ok(false);
                    };
                    let res_id = act.get("res_id").await?;
                    let Some(entry) = classified.iter().find(|(name, _)| name == model) else {
                        return Ok(false);
                    };
                    Ok(res_id.as_i64().is_some_and(|res_id| entry.1.record_ids.contains(&res_id)))
                })
            })
            .await?;
        // prefetch_per_model = {res_model: activities.mapped('res_id')
        //     for res_model, activities in to_notify.grouped('res_model').items()}
        //   (the port's `with_prefetch` keeps the recordset unchanged — the
        //   prefetch hint is dropped, see models_recordset.rs)
        let mut prefetch_per_model: Vec<(String, Vec<i64>)> = Vec::new();
        for (_key, (res_model, activities)) in to_notify.grouped_field("res_model").await? {
            let res_ids: Vec<i64> = activities
                .mapped("res_id")
                .await?
                .iter()
                .filter_map(Value::as_i64)
                .collect();
            prefetch_per_model.push((res_model.as_str().unwrap_or_default().to_string(), res_ids));
        }
        // act_per_notif = to_notify.grouped(
        //     lambda act: (act.user_id, act.res_model, act.res_id, act.create_uid))
        let act_per_notif = to_notify
            .grouped(|act| async move {
                Ok(v!([
                    act.get("user_id").await?,
                    act.get("res_model").await?,
                    act.get("res_id").await?,
                    act.get("create_uid").await?,
                ]))
            })
            .await?;
        for (key_json, (_key, activities)) in act_per_notif {
            // the key parts, back from their JSON form
            let key = Value::from_json(
                serde_json::from_str(&key_json)
                    .map_err(|err| OdooError::internal(format!("invalid grouped key: {err}")))?,
            );
            let user_id = key.idx(0).and_then(Value::as_i64).unwrap_or(0);
            let res_model = key.idx(1).and_then(Value::as_str).unwrap_or_default().to_string();
            let res_id = key.idx(2).and_then(Value::as_i64).unwrap_or(0);
            let create_uid = key.idx(3).and_then(Value::as_i64).unwrap_or(0);
            let user = recs.model("res.users").browse(vec![Id::Db(user_id)]);
            // user.partner_id.ids — read before the vals! literal below
            let user_partner_ids =
                Value::from_vec(user.recs("partner_id").await?.ids().iter().map(Id::to_value).collect::<Vec<_>>());

            // if user.lang: send the notification in the assigned user's language
            let mut activities = activities;
            if user.get("lang").await?.is_truthy() {
                let lang = user.get("lang").await?;
                activities = activities.with_context(vals! {"lang": lang});
            }

            // model_description = activities.env['ir.model']._get(res_model).display_name
            let ret = activities
                .env()
                .model("ir.model")
                .call("_get", &[v!(res_model.as_str())], &Object::new())
                .await?;
            let model_recs = super::ret_records(ret, "ir.model._get")?;
            let model_description = model_recs.get("display_name").await?;

            // tpl_base_values = {'model_description': ..., 'is_html_empty': is_html_empty,
            //     'author': user_author_id.partner_id} — the `is_html_empty`
            // function cannot travel in a `Value`; the qweb render receives the
            // model description and the author record (as [model, [ids]]).
            let user_author = recs.model("res.users").browse(vec![Id::Db(create_uid)]);
            let author = user_author.recs("partner_id").await?;

            let mut subtitles: Vec<Value> = Vec::new();
            let subject;
            if activities.len() == 1 {
                // subject = activities.env._('"%(activity_name)s: %(summary)s" assigned to you', ...)
                let activity_name = activities.get("res_name").await?;
                let type_name = activities.recs("activity_type_id").await?.get("name").await?;
                let summary = {
                    let summary = activities.get("summary").await?;
                    if summary.is_truthy() {
                        summary
                    } else if type_name.is_truthy() {
                        type_name.clone()
                    } else {
                        v!("")
                    }
                };
                subject = Value::from(format!(
                    "\"{activity_name}: {summary}\" assigned to you",
                ));
                if type_name.is_truthy() {
                    subtitles.push(Value::from(format!("Activity: {type_name}")));
                } else {
                    subtitles.push(v!("Activity: Todo"));
                }
            } else {
                // activities = activities.sorted('date_deadline'); first_activity = activities[0]
                activities = activities.sorted(Some("date_deadline"), false).await?;
                let first_activity = activities.at(0)?;
                let res_name = first_activity.get("res_name").await?;
                subject = Value::from(format!(
                    "{} activities on \"{res_name}\" ({model_description}) assigned to you",
                    activities.len(),
                ));
                let type_name = first_activity.recs("activity_type_id").await?.get("name").await?;
                if type_name.is_truthy() {
                    subtitles.push(Value::from(format!("First Activity: {type_name}")));
                } else {
                    subtitles.push(v!("Activity: Todo"));
                }
            }
            // subtitles.append(activities.env._('Deadline: %s', format_date(...)))
            let first_activity = activities.at(0)?;
            let deadline = first_activity.get("date_deadline").await?;
            let formatted_deadline = odoo_orm::lang::format_date(&activities, &deadline, None, None).await?;
            subtitles.push(Value::from(format!("Deadline: {formatted_deadline}")));

            // body = activities.env['ir.qweb']._render('mail.message_activity_assigned',
            //     {'activities': activities, **tpl_base_values}, minimal_qcontext=True)
            let mut render_values = odoo::value::Object::new();
            render_values.insert("model_description".to_string(), model_description.clone());
            render_values.insert("author".to_string(), super::value_of_records(&author));
            let activities_value = super::value_of_records(&activities);
            render_values.insert("activities".to_string(), activities_value);
            let ret = activities
                .env()
                .model("ir.qweb")
                .call(
                    "_render",
                    &[v!("mail.message_activity_assigned"), Value::Object(render_values)],
                    &vals! {"minimal_qcontext": true},
                )
                .await?;
            let body = super::ret_value(ret, "ir.qweb._render")?;

            // record = self.env[res_model].browse(res_id).with_prefetch(prefetch_per_model[res_model])
            let record = recs.env().model(&res_model).browse(vec![Id::Db(res_id)]);
            let prefetch_res_ids = prefetch_per_model
                .iter()
                .find(|(model, _)| model == &res_model)
                .map(|(_, ids)| ids.iter().map(|id| Id::Db(*id)).collect::<Vec<_>>())
                .unwrap_or_default();
            let _ = record.with_prefetch(Some(&prefetch_res_ids));
            record
                .with_context(vals! {
                    "email_notification_force_header": true,
                    "email_notification_force_footer": true,
                })
                .call(
                    "message_notify",
                    &[],
                    &vals! {
                        // author_id not passed to let _message_compute_author resolve it
                        "partner_ids": user_partner_ids,
                        "body": body,
                        "model_description": model_description,
                        "email_layout_xmlid": "mail.mail_notification_layout",
                        "subject": subject,
                        "subtitles": Value::from_vec(subtitles),
                    },
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_done(self)` (mail_activity.py:678): wrapper without feedback
    /// because web button add context as parameter, therefore setting context
    /// to feedback.
    pub async fn action_done(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // return self.filtered(lambda r: r.active).action_feedback()
        let active = recs.filtered_field("active").await?;
        active.call("action_feedback", &[], &Object::new()).await
    }
}

method! {
    /// `action_done_redirect_to_other(self)` (mail_activity.py:683): mark
    /// activity as done and return action
    /// mail.mail_activity_without_access_action.
    ///
    /// Goal: Unless "keep done" activity is enabled, when marking an activity
    /// as done, the activity is deleted and can no more be displayed. To
    /// overcome this, we return an action that will launch the list view
    /// displaying the activities corresponding to the active_ids from the
    /// context (i.e.: the remaining "other activities"). If the right context
    /// is not available, we recompute the activities to display.
    pub async fn action_done_redirect_to_other(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("action_done", &[], &Object::new()).await?;
        // action = self.env["ir.actions.actions"]._for_xml_id('mail.mail_activity_without_access_action')
        let ret = recs
            .model("ir.actions.actions")
            .call("_for_xml_id", &[v!("mail.mail_activity_without_access_action")], &Object::new())
            .await?;
        let action = super::ret_value(ret, "_for_xml_id")?
            .as_object()
            .cloned()
            .unwrap_or_default();
        // action_context = literal_eval(action.get('context', '{}')) —
        // `ast.literal_eval` is not ported in odoo-tools yet; the tail of the
        // method (the `active_ids` recompute and the `action['context']`
        // update) builds on it.
        let _ = &action;
        todo!("TODO(port): mail_activity.py:694 uses ast.literal_eval (missing in odoo-tools)")
    }
}

method! {
    /// `action_feedback(feedback=False, attachment_ids=None)` (mail_activity.py:709).
    pub async fn action_feedback(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let feedback: Value = p.get("feedback", v!(false))?;
        let attachment_ids: Option<Value> = p.opt("attachment_ids")?;
        p.done()?;
        // messages = self.with_context(clean_context(self.env.context))._action_done(...)
        let cleaned = odoo_tools::misc::clean_context(recs.env().context());
        let messages = recs
            .with_context(cleaned)
            .call("_action_done", &[], &vals! {"feedback": feedback, "attachment_ids": attachment_ids.unwrap_or(Value::Null)})
            .await?;
        let messages = super::ret_records(messages, "_action_done")?;
        // return messages[0].id if messages else False
        if messages.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let first = messages.at(0)?;
        Ok(Ret::Value(first.id()?.to_value()))
    }
}

method! {
    /// `action_done_schedule_next(self)` (mail_activity.py:715): wrapper
    /// without feedback because web button add context as parameter,
    /// therefore setting context to feedback.
    pub async fn action_done_schedule_next(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // return self.action_feedback_schedule_next()
        recs.call("action_feedback_schedule_next", &[], &Object::new()).await
    }
}

method! {
    /// `action_feedback_schedule_next(feedback=False, attachment_ids=None)`
    /// (mail_activity.py:720).
    pub async fn action_feedback_schedule_next(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let feedback: Value = p.get("feedback", v!(false))?;
        let attachment_ids: Option<Value> = p.opt("attachment_ids")?;
        p.done()?;
        // ctx = dict(clean_context(self.env.context), activity_previous_deadline=self.date_deadline,
        //     active_id=self.res_id, active_model=self.res_model)
        let mut ctx = odoo_tools::misc::clean_context(recs.env().context());
        ctx.insert("activity_previous_deadline".to_string(), recs.get("date_deadline").await?);
        ctx.insert("active_id".to_string(), recs.get("res_id").await?);
        ctx.insert("active_model".to_string(), recs.get("res_model").await?);
        // Only set if suggested; sending False disables compute fallback
        // if self.activity_type_id.suggested_next_type_id:
        let suggested = recs.recs("activity_type_id").await?.recs("suggested_next_type_id").await?;
        if !suggested.is_empty() {
            ctx.insert("default_activity_type_id".to_string(), suggested.id()?.to_value());
        }
        // self._action_done(feedback=feedback, attachment_ids=attachment_ids)
        //   (will unlink activity, dont access self after that)
        recs
            .call(
                "_action_done",
                &[],
                &vals! {"feedback": feedback, "attachment_ids": attachment_ids.unwrap_or(Value::Null)},
            )
            .await?;
        // return {...}
        Ok(Ret::Value(v!({
            "name": "Schedule Activity",
            "context": Value::Object(ctx),
            "view_mode": "form",
            "res_model": "mail.activity.schedule",
            "views": v!([v!([false, "form"])]),
            "type": "ir.actions.act_window",
            "target": "new",
        })))
    }
}

method! {
    /// `_action_done(feedback=False, attachment_ids=None)` (mail_activity.py:741):
    /// private implementation of marking activity as done: posting a message
    /// and archiving activity (since done).
    ///
    /// :param feedback: optional feedback from user when marking activity as done
    /// :param attachment_ids: list of ir.attachment ids to attach to the posted mail.message
    /// :returns: recordset of posted mail.message
    pub async fn _action_done(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let feedback: Value = p.get("feedback", v!(false))?;
        let attachment_ids: Option<Value> = p.opt("attachment_ids")?;
        p.done()?;
        // marking as 'done'
        // messages = self.env['mail.message']
        let mut messages = recs.model("mail.message");
        // ongoing_activities = self.filtered(lambda a: not a.date_done)
        let ongoing_activities = recs
            .filtered(|a| Box::pin(async move { Ok(!a.get("date_done").await?.is_truthy()) }))
            .await?;

        // Search for all attachments linked to the activities we are about to archive.
        // This way, we can link them to the message posted and prevent their disparition.
        // The move is done in sudo to avoid losing inaccessible attachments.
        // activity_attachments = self.env['ir.attachment'].sudo().search_fetch(
        //     [('res_model', '=', self._name), ('res_id', 'in', self.ids)], ['res_id']).grouped('res_id')
        let self_ids = recs.int_ids()?;
        let activity_attachments = recs
            .model("ir.attachment")
            .sudo(true)
            .search_fetch(
                &v!([
                    v!(["res_model", "=", recs.model_name()]),
                    v!(["res_id", "in", Value::from_vec(self_ids)]),
                ]),
                Some(&["res_id"]),
                0,
                None,
                None,
            )
            .await?
            .grouped_field("res_id")
            .await?;
        let attachments_of = |activity_id: &Id| -> Option<&Records> {
            let key = activity_id.as_i64().map(|id| v!(id).to_json().to_string());
            activity_attachments
                .iter()
                .find(|(k, _)| key.as_deref() == Some(k.as_str()))
                .map(|(_, (_, attachments))| attachments)
        };
        // attachments_to_remove = self.env['ir.attachment']; activities_to_remove = self.browse()
        let mut attachments_to_remove = recs.model("ir.attachment");
        let mut activities_to_remove = recs.browse(());

        // for model, activity_data in ongoing_activities.filtered('res_model')._classify_by_model().items():
        let classified =
            super::mail_activity::classify_by_model(&ongoing_activities.filtered_field("res_model").await?).await?;
        for (model, activity_data) in classified {
            // Allow user without access to the record to "mark as done" activities assigned
            // to them. At the end of the method, the activity is archived which ensure the
            // user has enough right on the activities.
            // records_sudo = self.env[model].sudo().browse(activity_data['record_ids'])
            let records_sudo = recs
                .env()
                .model(&model)
                .sudo(true)
                .browse(activity_data.record_ids.iter().map(|id| Id::Db(*id)).collect::<Vec<_>>());
            // existing = records_sudo.exists()  (in case record was cascade-deleted in DB)
            let existing = records_sudo.exists().await?;
            let existing_ids: HashSet<i64> = existing.ids().iter().filter_map(Id::as_i64).collect();
            // for record_sudo, activity in zip(records_sudo, activity_data['activities']):
            for (record_sudo, activity) in records_sudo.iter().zip(activity_data.activities.iter()) {
                // post message on activity, before deleting it
                // if record_sudo in existing:
                let activity_message = if record_sudo.id()?.as_i64().is_some_and(|id| existing_ids.contains(&id)) {
                    // author_id = self.env.user.partner_id.id
                    let author_id = recs.env().user().recs("partner_id").await?.id()?;
                    // display_assignee = activity.user_id != self.env.user
                    let assignee = activity.recs("user_id").await?;
                    let display_assignee = assignee.ids() != recs.env().user().ids();
                    // render_values = {'activity': activity, 'feedback': feedback,
                    //     'display_assignee': ..., **self._get_activity_done_message_extra_values(activity)}
                    let extra = super::mail_activity::get_activity_done_message_extra_values(recs, &activity).await?;
                    let mut render_values = extra.as_object().cloned().unwrap_or_default();
                    render_values.insert("activity".to_string(), super::value_of_records(&activity));
                    render_values.insert("feedback".to_string(), feedback.clone());
                    render_values.insert("display_assignee".to_string(), Value::Bool(display_assignee));
                    // activity_message = record_sudo.message_post_with_source('mail.message_activity_done',
                    //     attachment_ids=..., author_id=..., render_values=...,
                    //     mail_activity_type_id=activity.activity_type_id.id,
                    //     subtype_xmlid='mail.mt_activities')
                    let mail_activity_type_id = activity.recs("activity_type_id").await?.id()?;
                    let ret = record_sudo
                        .call(
                            "message_post_with_source",
                            &[v!("mail.message_activity_done")],
                            &vals! {
                                "attachment_ids": attachment_ids.clone().map_or(Value::Null, |value| value),
                                "author_id": author_id.to_value(),
                                "render_values": Value::Object(render_values),
                                "mail_activity_type_id": mail_activity_type_id.to_value(),
                                "subtype_xmlid": "mail.mt_activities",
                            },
                        )
                        .await?;
                    super::ret_records(ret, "message_post_with_source")?
                } else {
                    // activity_message = self.env['mail.message']; activities_to_remove += activity
                    activities_to_remove = activities_to_remove.concat_one(&activity)?;
                    recs.model("mail.message")
                };

                // message_attachments = activity_attachments.get(activity.id) or self.env['ir.attachment']
                let message_attachments =
                    attachments_of(&activity.id()?).cloned().unwrap_or_else(|| recs.model("ir.attachment"));
                // activity_attachment_ids = (attachment_ids or []) + message_attachments.ids
                let mut activity_attachment_ids: Vec<Id> = match &attachment_ids {
                    Some(attachment_ids) => super::ids_of_value(attachment_ids),
                    None => Vec::new(),
                };
                activity_attachment_ids.extend(message_attachments.ids().iter().cloned());
                // if activity_attachment_ids: activity.attachment_ids = activity_attachment_ids
                if !activity_attachment_ids.is_empty() {
                    activity
                        .set(
                            "attachment_ids",
                            Value::from_vec(activity_attachment_ids.iter().map(Id::to_value).collect::<Vec<_>>()),
                        )
                        .await?;
                }

                // Moving the attachments in the message
                // TODO: Fix void res_id on attachment when you create an activity with an image
                // directly, see route /web_editor/attachment/add
                // if message_attachments and activity_message:
                let linked = attachments_of(&activity.id()?);
                if linked.is_some_and(|attachments| !attachments.is_empty()) && !activity_message.is_empty() {
                    let message_attachments = linked.expect("checked above").clone();
                    // message_attachments.write({'res_id': activity_message.id, 'res_model': activity_message._name})
                    message_attachments
                        .write(vals! {
                            "res_id": activity_message.id()?.to_value(),
                            "res_model": activity_message.model_name(),
                        })
                        .await?;
                    // activity_message.attachment_ids = message_attachments.ids
                    activity_message
                        .set(
                            "attachment_ids",
                            Value::from_vec(
                                message_attachments.ids().iter().map(Id::to_value).collect::<Vec<_>>(),
                            ),
                        )
                        .await?;
                } else if linked.is_some_and(|attachments| !attachments.is_empty()) {
                    // removing attachments linked to activity if record is missing
                    attachments_to_remove = attachments_to_remove.concat_one(linked.expect("checked above"))?;
                }
                // messages += activity_message
                messages = messages.concat_one(&activity_message)?;
            }
        }

        // remove lost activities and attachments, not actionnable anyway anymore
        if !attachments_to_remove.is_empty() {
            attachments_to_remove.unlink().await?;
        }
        if !activities_to_remove.is_empty() {
            activities_to_remove.unlink().await?;
        }

        // once done, archive to keep history without keeping them alive
        recs.difference(&activities_to_remove)?.action_archive().await?;
        if feedback.is_truthy() {
            recs.difference(&activities_to_remove)?.set("feedback", feedback).await?;
        }
        Ok(Ret::Records(messages))
    }
}

method! {
    /// `action_close_dialog(self)` (mail_activity.py:821), `@api.readonly`.
    pub async fn action_close_dialog(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})))
    }
}

method! {
    /// `action_open_document(self)` (mail_activity.py:825), `@api.readonly`:
    /// opens the related record based on the model and ID, or activity if
    /// user has no access to the related record.
    pub async fn action_open_document(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // if not self.res_model:
        let res_model = recs.get("res_model").await?;
        if !res_model.is_truthy() {
            // view_id = self.env.ref('mail.mail_activity_view_form_popup').id
            let view = recs.env().ref_("mail.mail_activity_view_form_popup", true).await?;
            let view_id = view.ok_or_else(|| OdooError::internal("env.ref did not return the popup view"))?.id()?;
            return Ok(Ret::Value(v!({
                "res_id": recs.id()?.to_value(),
                "type": "ir.actions.act_window",
                "view_mode": "form",
                "res_model": "mail.activity",
                "view_id": view_id.to_value(),
                "views": v!([v!([view_id.to_value(), "form"])]),
                "target": "new",
            })));
        }
        // if not self.env[self.res_model].browse(self.res_id).has_access('read'):
        let Some(model_name) = res_model.as_str() else {
            return Err(OdooError::internal("action_open_document: res_model is not a string"));
        };
        let res_id = recs.get("res_id").await?;
        let record = recs.env().try_model(model_name)?.browse(super::ids_of_value(&res_id));
        if !record.has_access("read").await? {
            let view = recs
                .env()
                .ref_("mail.mail_activity_view_form_without_record_access", true)
                .await?;
            let view_id =
                view.ok_or_else(|| OdooError::internal("env.ref did not return the no-access view"))?.id()?;
            return Ok(Ret::Value(v!({
                "res_id": recs.id()?.to_value(),
                "res_model": "mail.activity",
                "target": "current",
                "type": "ir.actions.act_window",
                "view_mode": "form",
                "views": v!([v!([view_id.to_value(), "form"])]),
            })));
        }
        Ok(Ret::Value(v!({
            "res_id": res_id,
            "res_model": res_model,
            "target": "current",
            "type": "ir.actions.act_window",
            "view_mode": "form",
            "views": v!([v!([false, "form"])]),
        })))
    }
}

method! {
    /// `action_reschedule_today(self)` (mail_activity.py:858).
    pub async fn action_reschedule_today(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.filtered('active').date_deadline = fields.Date.context_today(self)
        let today = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
        recs.filtered_field("active").await?.set("date_deadline", Value::Date(today)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_reschedule_tomorrow(self)` (mail_activity.py:861).
    pub async fn action_reschedule_tomorrow(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.filtered('active').date_deadline = fields.Date.context_today(self) + timedelta(days=1)
        let today = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
        let tomorrow = today + chrono::Duration::days(1);
        recs.filtered_field("active").await?.set("date_deadline", Value::Date(tomorrow)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_reschedule_nextweek(self)` (mail_activity.py:864).
    pub async fn action_reschedule_nextweek(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.filtered('active').date_deadline =
        //     fields.Date.context_today(self) + relativedelta(weeks=1, weekday=MO(-1))
        let today = odoo_orm::fields_temporal::date_context_today(recs, None).await?;
        let delta = odoo_tools::date_utils::RelativeDelta {
            weekday: Some(odoo_tools::date_utils::MO.with_n(-1)),
            ..odoo_tools::date_utils::RelativeDelta::weeks(1)
        };
        let nextweek = (today + delta).as_date().expect("a date plus relativedelta(weeks=1, weekday=MO(-1))");
        recs.filtered_field("active").await?.set("date_deadline", Value::Date(nextweek)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_reschedule_customdate(date_deadline)` (mail_activity.py:867).
    pub async fn action_reschedule_customdate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date_deadline: Value = p.get("date_deadline", Value::Null)?;
        p.done()?;
        // date_deadline = fields.Date.to_date(date_deadline)
        let date_deadline = odoo_orm::fields_temporal::date_to_date(&date_deadline)?
            .ok_or_else(|| OdooError::user(format!("Invalid date {date_deadline}")))?;
        // self.filtered('active').date_deadline = date_deadline
        recs.filtered_field("active").await?.set("date_deadline", Value::Date(date_deadline)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_store_activity_fields(res)` (mail_activity.py:871): the fields the
    /// discuss `Store` reads on an activity.
    ///
    // TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    // ported yet (mail tools unit); the `res` parameter will then carry the
    // field list instead of a plain value.
    pub async fn _store_activity_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        todo!("TODO(port): mail_activity.py:871 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `get_activity_data(res_model, domain, limit=None, offset=0, fetch_done=False)`
    /// (mail_activity.py:885), `@api.readonly` + `@api.model`: get aggregate
    /// data about records and their activities.
    ///
    /// The goal is to fetch and compute aggregated data about records and
    /// their activities to display them in the activity views and the
    /// chatter. For example, the activity view displays it as a table with
    /// columns and rows being respectively the activity types and the
    /// activity ``res_ids``, and the grouped activities being the table
    /// entries with the aggregated data.
    ///
    /// :param res_model: model of the records to fetch.
    /// :param domain: record search domain.
    /// :param limit: maximum number of records to fetch.
    /// :param offset: offset of the first record to fetch.
    /// :param fetch_done: determines whether "done" activities are
    ///     integrated in the aggregated data or not.
    ///
    /// :returns: a dict with the keys ``activity_res_ids`` (the record ids,
    ///     ordered by closest date), ``activity_types`` (dicts of activity
    ///     type info) and ``grouped_activities`` (``res_id ->
    ///     activity_type_id -> aggregated info``).
    pub async fn get_activity_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_model: String = p.get("res_model", String::new())?;
        let domain: Value = p.get("domain", Value::Null)?;
        let limit: Option<Value> = p.opt("limit")?;
        let offset: i64 = p.get("offset", 0)?;
        let fetch_done: bool = p.get("fetch_done", false)?;
        p.done()?;
        // user_tz = self.user_id.sudo().tz
        let user_tz = recs.recs("user_id").await?.sudo(true).get("tz").await?;
        // DocModel = self.env[res_model]; Activity = self.env['mail.activity']
        let doc_model = recs.env().try_model(&res_model)?;
        let activity = recs.model("mail.activity");

        // 1. Retrieve all ongoing and completed activities according to the parameters
        // activity_types = self.env['mail.activity.type'].search([('res_model', 'in', (res_model, False))])
        let activity_types = recs
            .model("mail.activity.type")
            .search(
                &v!([v!(["res_model", "in", Value::Tuple(vec![
                    Value::from(res_model.as_str()),
                    Value::Bool(false),
                ])])]),
                0,
                None,
                None,
            )
            .await?;
        // activity_domain = [('res_model', '=', res_model)]
        let mut activity_domain: Vec<Value> = vec![v!(["res_model", "=", res_model])];
        // is_filtered = domain or limit or offset
        let is_filtered = domain.is_truthy() || limit.as_ref().is_some_and(Value::is_truthy) || offset != 0;
        if is_filtered {
            // activity_domain.append(('res_id', 'in', DocModel._search(domain or [], offset, limit,
            //     DocModel._order) if is_filtered else []))
            let kwargs = vals! {
                "domain": if domain.is_truthy() { domain.clone() } else { v!([]) },
                "offset": offset,
                "limit": limit.clone().map_or(Value::Null, |value| value),
                "order": doc_model.class().order(),
            };
            let ret = doc_model.call("_search", &[], &kwargs).await?;
            let query_token = super::ret_value(ret, "_search")?;
            activity_domain.push(v!(["res_id", "in", query_token]));
        }
        // all_activities = Activity.with_context(active_test=not fetch_done).search(
        //     activity_domain, order='date_done DESC, date_deadline ASC')
        let all_activities = activity
            .with_context(vals! {"active_test": Value::Bool(!fetch_done)})
            .search(
                &Value::from_vec(activity_domain),
                0,
                None,
                Some("date_done DESC, date_deadline ASC"),
            )
            .await?;
        // all_ongoing = all_activities.filtered('active')
        let all_ongoing = all_activities.filtered_field("active").await?;
        // all_completed = all_activities.filtered(lambda act: not act.active)
        let all_completed = all_activities
            .filtered(|act| Box::pin(async move { Ok(!act.get("active").await?.is_truthy()) }))
            .await?;

        // 2. Get attachment of completed activities
        // attachments_by_id = {a['id']: a for a in self.env['ir.attachment'].search_read(
        //     [['id', 'in', attachment_ids]], ['create_date', 'name'])} if attachment_ids else {}
        let mut attachments_by_id: Vec<(String, Value)> = Vec::new(); // {id json: attachment row}
        let completed_attachment_ids = all_completed.mapped_recs("attachment_ids").await?.ids().to_vec();
        if !completed_attachment_ids.is_empty() {
            let rows = recs
                .model("ir.attachment")
                .search_read(
                    Some(&v!([v!(["id", "in", Value::from_vec(
                        completed_attachment_ids.iter().map(Id::to_value).collect::<Vec<_>>(),
                    )])])),
                    Some(vec!["create_date".to_string(), "name".to_string()]),
                    0,
                    None,
                    None,
                    Object::new(),
                )
                .await?;
            if let Some(rows) = rows.as_slice() {
                for row in rows {
                    let key = row.get("id").map(|id| id.to_json().to_string()).unwrap_or_default();
                    attachments_by_id.push((key, row.clone()));
                }
            }
        }
        let attachment_row_of = |attach_id: &Id| -> OdooResult<Value> {
            let key = attach_id.as_i64().map(|id| v!(id).to_json().to_string()).unwrap_or_default();
            attachments_by_id
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, row)| row.clone())
                .ok_or_else(|| OdooError::internal(format!("KeyError: {attach_id:?} (attachments_by_id)")))
        };

        // 3. Group activities per records and activity type
        // grouped_completed = {group: Activity.browse([v.id for v in values])
        //     for group, values in groupby(all_completed, key=lambda a: (a.res_id, a.activity_type_id))}
        let grouped_completed = group_records(&all_completed).await?;
        let grouped_ongoing = group_records(&all_ongoing).await?;

        // 4. Filter out unreadable records
        // res_id_type_tuples = grouped_ongoing.keys() | grouped_completed.keys()
        let mut res_id_type_tuples: Vec<(i64, i64)> = Vec::new();
        for groups in [&grouped_ongoing, &grouped_completed] {
            for (key, _ids) in groups {
                let tuple = parse_group_key(key)?;
                if !res_id_type_tuples.contains(&tuple) {
                    res_id_type_tuples.push(tuple);
                }
            }
        }
        // if not is_filtered:
        if !is_filtered {
            // filtered = set(DocModel.search([('id', 'in', [r[0] for r in res_id_type_tuples])]).ids)
            let doc_ids = doc_model
                .search(
                    &v!([v!(["id", "in", Value::from_vec(
                        res_id_type_tuples.iter().map(|(res_id, _)| v!(*res_id)).collect::<Vec<_>>(),
                    )])]),
                    0,
                    None,
                    None,
                )
                .await?;
            let filtered: HashSet<i64> = doc_ids.ids().iter().filter_map(Id::as_i64).collect();
            // res_id_type_tuples = list(filter(lambda r: r[0] in filtered, res_id_type_tuples))
            res_id_type_tuples.retain(|(res_id, _)| filtered.contains(res_id));
        }

        // 5. Format data
        let mut res_id_to_date_done: Vec<(i64, Value)> = Vec::new();
        let mut res_id_to_deadline: Vec<(i64, Value)> = Vec::new();
        // grouped_activities = defaultdict(dict)
        let mut grouped_activities = odoo::value::Object::new();
        for (res_id, activity_type_id) in &res_id_type_tuples {
            let key = v!([*res_id, *activity_type_id]).to_json().to_string();
            // ongoing = grouped_ongoing.get(res_id_tuple, Activity)
            let ongoing = browse_group(&activity, grouped_ongoing.iter().find(|(k, _)| *k == key));
            let completed = browse_group(&activity, grouped_completed.iter().find(|(k, _)| *k == key));
            // activities = ongoing | completed
            let activities = ongoing.union_one(&completed)?;

            // As completed is sorted on date_done DESC, we take here the max date_done
            let date_done = if !completed.is_empty() { completed.at(0)?.get("date_done").await? } else { Value::Bool(false) };
            // As ongoing is sorted on date_deadline ASC, we take here the min date_deadline
            let date_deadline = if !ongoing.is_empty() {
                ongoing.at(0)?.get("date_deadline").await?
            } else {
                Value::Bool(false)
            };
            // if date_deadline and (res_id not in res_id_to_deadline or date_deadline < res_id_to_deadline[res_id]):
            if date_deadline.is_truthy() {
                let replace = match res_id_to_deadline.iter().find(|(existing, _)| existing == res_id) {
                    Some((_, value)) => date_deadline.py_cmp(value) == Some(std::cmp::Ordering::Less),
                    None => true,
                };
                if replace {
                    res_id_to_deadline.retain(|(existing, _)| existing != res_id);
                    res_id_to_deadline.push((*res_id, date_deadline.clone()));
                }
            }
            // if date_done and (res_id not in res_id_to_date_done or date_done > res_id_to_date_done[res_id]):
            if date_done.is_truthy() {
                let replace = match res_id_to_date_done.iter().find(|(existing, _)| existing == res_id) {
                    Some((_, value)) => date_done.py_cmp(value) == Some(std::cmp::Ordering::Greater),
                    None => true,
                };
                if replace {
                    res_id_to_date_done.retain(|(existing, _)| existing != res_id);
                    res_id_to_date_done.push((*res_id, date_done.clone()));
                }
            }
            // As ongoing is sorted on date_deadline, we get assignees on activity with
            // oldest deadline first
            let user_assigned_ids = ongoing.mapped_recs("user_id").await?.ids().to_vec();
            let role_to_assign_ids = ongoing
                .filtered(|a| Box::pin(async move { Ok(!a.get("user_id").await?.is_truthy()) }))
                .await?
                .mapped_recs("role_id")
                .await?
                .ids()
                .to_vec();
            // attachments = [attachments_by_id[attach.id] for attach in completed.attachment_ids]
            let mut attachments: Vec<Value> = Vec::new();
            let completed_attachments = completed.mapped_recs("attachment_ids").await?;
            for attach in completed_attachments.ids() {
                attachments.push(attachment_row_of(attach)?);
            }

            // count_by_state = dict(Counter(self._compute_state_from_date(act.date_deadline, user_tz)
            //     if act.active else 'done' for act in activities))
            let mut count_by_state: Vec<(String, i64)> = Vec::new();
            for act in activities.iter() {
                let state = if act.get("active").await?.is_truthy() {
                    let date_deadline = act.get("date_deadline").await?;
                    super::mail_activity::compute_state_from_date(recs, &date_deadline, &user_tz).await?
                } else {
                    v!("done")
                };
                let state = state.to_string();
                match count_by_state.iter_mut().find(|(name, _)| *name == state) {
                    Some((_, count)) => *count += 1,
                    None => count_by_state.push((state, 1)),
                }
            }
            let count_by_state =
                Value::Object(count_by_state.into_iter().map(|(state, count)| (state, v!(count))).collect());
            let mut entry = odoo::value::Object::new();
            entry.insert("count_by_state".to_string(), count_by_state);
            entry.insert(
                "ids".to_string(),
                Value::from_vec(activities.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
            );
            // reporting_date = ongoing and date_deadline or date_done or None
            let reporting_date = if !ongoing.is_empty() && date_deadline.is_truthy() {
                date_deadline.clone()
            } else if date_done.is_truthy() {
                date_done.clone()
            } else {
                Value::Null
            };
            entry.insert("reporting_date".to_string(), reporting_date);
            // state = self._compute_state_from_date(date_deadline, user_tz) if ongoing else 'done'
            let state = if !ongoing.is_empty() {
                super::mail_activity::compute_state_from_date(recs, &date_deadline, &user_tz).await?
            } else {
                v!("done")
            };
            entry.insert("state".to_string(), state);
            entry.insert(
                "user_assigned_ids".to_string(),
                Value::from_vec(user_assigned_ids.iter().map(Id::to_value).collect::<Vec<_>>()),
            );
            entry.insert(
                "role_to_assign_ids".to_string(),
                Value::from_vec(role_to_assign_ids.iter().map(Id::to_value).collect::<Vec<_>>()),
            );
            // summaries = [act.summary if act.summary else '' for act in activities]
            let mut summaries: Vec<Value> = Vec::new();
            for act in activities.iter() {
                let summary = act.get("summary").await?;
                summaries.push(if summary.is_truthy() { summary } else { v!("") });
            }
            entry.insert("summaries".to_string(), Value::from_vec(summaries));
            if !attachments.is_empty() {
                // most_recent_attachment = max(attachments, key=lambda a: (a['create_date'], a['id']))
                let mut most_recent = attachments
                    .first()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("max() arg is an empty sequence"))?;
                for row in &attachments {
                    let key_of = |row: &Value| -> OdooResult<Value> {
                        Ok(v!([
                            row.get("create_date").cloned().unwrap_or(Value::Null),
                            row.get("id").cloned().unwrap_or(Value::Null),
                        ]))
                    };
                    if key_of(row)?.py_cmp(&key_of(&most_recent)?) == Some(std::cmp::Ordering::Greater) {
                        most_recent = row.clone();
                    }
                }
                entry.insert(
                    "attachments_info".to_string(),
                    v!({
                        "most_recent_id": most_recent.get("id").cloned().unwrap_or(Value::Null),
                        "most_recent_name": most_recent.get("name").cloned().unwrap_or(Value::Null),
                        "count": attachments.len(),
                    }),
                );
            }

            // grouped_activities[res_id][activity_type_id.id] = entry
            let per_res_id = grouped_activities
                .entry(res_id.to_string())
                .or_insert_with(|| Value::Object(odoo::value::Object::new()));
            let Value::Object(per_res_id) = per_res_id else {
                return Err(OdooError::internal("grouped_activities[res_id] is not a dict"));
            };
            per_res_id.insert(activity_type_id.to_string(), Value::Object(entry));
        }

        // Get record ids ordered by oldest deadline (urgent one first)
        res_id_to_deadline.sort_by(|a, b| a.1.py_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let ongoing_res_ids: Vec<Value> =
            res_id_to_deadline.iter().map(|(res_id, _)| v!(*res_id)).collect();
        // Get record ids with only completed activities ordered by date done reversed
        // (most recently done first)
        res_id_to_date_done.sort_by(|a, b| b.1.py_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let completed_res_ids: Vec<Value> = res_id_to_date_done
            .iter()
            .filter(|(res_id, _)| !res_id_to_deadline.iter().any(|(existing, _)| existing == res_id))
            .map(|(res_id, _)| v!(*res_id))
            .collect();

        // activity_types: [{'id': ..., 'name': ..., 'template_ids': [{'id': ..., 'name': ...}]}]
        let mut activity_types_rows: Vec<Value> = Vec::new();
        for activity_type in activity_types.iter() {
            let mail_template_ids = activity_type.mapped_recs("mail_template_ids").await?;
            let mut template_ids: Vec<Value> = Vec::new();
            for mail_template_id in mail_template_ids.iter() {
                template_ids.push(v!({
                    "id": mail_template_id.id()?.to_value(),
                    "name": mail_template_id.get("name").await?,
                }));
            }
            activity_types_rows.push(v!({
                "id": activity_type.id()?.to_value(),
                "name": activity_type.get("name").await?,
                "template_ids": Value::from_vec(template_ids),
            }));
        }

        Ok(Ret::Value(v!({
            "activity_res_ids": Value::from_vec(ongoing_res_ids.into_iter().chain(completed_res_ids).collect::<Vec<_>>()),
            "activity_types": Value::from_vec(activity_types_rows),
            "grouped_activities": Value::Object(grouped_activities),
        })))
    }
}

/// The `(res_id, activity_type_id)` group key of the Python
/// `groupby(..., key=lambda a: (a.res_id, a.activity_type_id))`, as the JSON
/// of the pair (the port groups by the JSON string; a `Value` has no
/// `Hash`/`Eq`).
async fn record_group_key(record: &Records) -> OdooResult<String> {
    Ok(v!([record.get("res_id").await?, record.get("activity_type_id").await?])
        .to_json()
        .to_string())
}

/// The groups of ``records`` by `(res_id, activity_type_id)` in first-seen
/// order, as `(key, [ids])` pairs (Python: `tools.groupby` over the
/// recordset, the values browsed back on `mail.activity`).
async fn group_records(records: &Records) -> OdooResult<Vec<(String, Vec<Id>)>> {
    let mut groups: Vec<(String, Vec<Id>)> = Vec::new();
    for record in records.iter() {
        let key = record_group_key(&record).await?;
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, ids)) => ids.push(record.id()?),
            None => groups.push((key, vec![record.id()?])),
        }
    }
    Ok(groups)
}

/// Parse a group key back into `(res_id, activity_type_id)`.
fn parse_group_key(key: &str) -> OdooResult<(i64, i64)> {
    let value = Value::from_json(
        serde_json::from_str(key).map_err(|err| OdooError::internal(format!("invalid group key {key:?}: {err}")))?,
    );
    let res_id = value
        .idx(0)
        .and_then(Value::as_i64)
        .ok_or_else(|| OdooError::internal(format!("invalid group key {key:?}")))?;
    let activity_type_id = value
        .idx(1)
        .and_then(Value::as_i64)
        .ok_or_else(|| OdooError::internal(format!("invalid group key {key:?}")))?;
    Ok((res_id, activity_type_id))
}

/// `grouped.get(res_id_tuple, Activity)`: the records of a group, or an empty
/// `mail.activity` recordset.
fn browse_group(activity: &Records, group: Option<&(String, Vec<Id>)>) -> Records {
    match group {
        Some((_key, ids)) => activity.browse(ids.clone()),
        None => activity.browse(()),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The group key: the JSON of the `(res_id, activity_type_id)` pair.
    #[test]
    fn test_parse_group_key() {
        let key = v!([42, 7]).to_json().to_string();
        assert_eq!(parse_group_key(&key).unwrap(), (42, 7));
        assert!(parse_group_key("[42]").is_err());
        assert!(parse_group_key("not json").is_err());
    }

    /// `action_reschedule_nextweek`'s relativedelta:
    /// `relativedelta(weeks=1, weekday=MO(-1))` lands on the Monday of the
    /// next week (Odoo's weekstart keeps a matching day).
    #[test]
    fn test_nextweek_delta() {
        use odoo_tools::date_utils::{RelativeDelta, MO};
        let delta = RelativeDelta { weekday: Some(MO.with_n(-1)), ..RelativeDelta::weeks(1) };
        let monday = chrono::NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        // a Monday stays itself (the deadline moves by one week)
        assert_eq!((monday + &delta).as_date().unwrap(), chrono::NaiveDate::from_ymd_opt(2026, 12, 28).unwrap());
        let friday = chrono::NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        assert_eq!((friday + &delta).as_date().unwrap(), chrono::NaiveDate::from_ymd_opt(2026, 12, 28).unwrap());
    }
}
