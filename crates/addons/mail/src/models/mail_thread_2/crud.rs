//! The CRUD side of `mail.thread` (`mail_thread.py:346-536`): `create`,
//! `write`, `unlink`, the empty-list help, `get_views`, the creation subtype
//! and message, and the content-update guard.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{db_id, id_key, rec_ids_value, ret_value};

method! {
    /// `create(self, vals_list)` (mail_thread.py:347) — Chatter override:
    /// subscribe uid, subscribe followers of parent, log a creation message.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_items = vals_list_value
            .as_slice()
            .ok_or_else(|| OdooError::internal("create expects a list of dicts"))?
            .to_vec();

        // when being in 'nosubscribe' mode, also propagate to any message posted
        // during the process, unless specifically asked
        let context = recs.env().context();
        let mut recs = recs.clone();
        if context.get("mail_create_nosubscribe").is_some_and(Value::is_truthy)
            && !context.contains_key("mail_post_autofollow_author_skip")
        {
            recs = recs.with_context(vals! {"mail_post_autofollow_author_skip": v!(true)});
        }

        if recs.env().context().get("tracking_disable").is_some_and(Value::is_truthy) {
            let threads = cx.call_super(&recs, args, kwargs).await?;
            if let Ret::Records(threads) = &threads {
                threads.call("_track_discard", &[], &Object::new()).await?;
            }
            return Ok(threads);
        }

        let threads = match cx.call_super(&recs, args, kwargs).await? {
            Ret::Records(threads) => threads,
            _ => return Err(OdooError::internal("mail.thread.create did not return records")),
        };
        // subscribe uid unless asked not to
        let user = recs.env().user();
        if !recs.env().context().get("mail_create_nosubscribe").is_some_and(Value::is_truthy)
            && !threads.is_empty()
            && user.get("active").await?.is_truthy()
            && !user.get("share").await?.is_truthy()
        {
            let partner_ids = rec_ids_value(&user.recs("partner_id").await?)?;
            let insert_kwargs = vals! {
                "subtypes": null,
                "customer_ids": v!([]),
                "check_existing": v!(false),
            };
            recs.env()
                .model("mail.followers")
                .call(
                    "_insert_followers",
                    &[v!(threads.model_name()), rec_ids_value(&threads)?, partner_ids],
                    &insert_kwargs,
                )
                .await?;
        }

        // auto_subscribe: take values and defaults into account
        let mut create_values_list: Vec<(Id, Object)> = Vec::new();
        for (thread, values) in threads.iter().zip(vals_items.iter()) {
            let mut create_values = Object::from_value(values)?;
            for (key, val) in recs.env().context() {
                if let Some(field) = key.strip_prefix("default_") {
                    if !create_values.contains_key(field) {
                        create_values.insert(field.to_string(), val.clone());
                    }
                }
            }
            thread
                .call(
                    "_message_auto_subscribe",
                    &[Value::Object(create_values.clone())],
                    &vals! {"followers_existing_policy": v!("update")},
                )
                .await?;
            create_values_list.push((thread.id()?, create_values));
        }

        // automatic logging unless asked not to (mainly for various testing purpose)
        if !recs.env().context().get("mail_create_nolog").is_some_and(Value::is_truthy) {
            let mut threads_no_subtype_ids: Vec<Id> = Vec::new();
            for thread in threads.iter() {
                let subtype = match thread.call("_creation_subtype", &[], &Object::new()).await? {
                    Ret::Records(subtype) => subtype,
                    _ => return Err(OdooError::internal("_creation_subtype did not return records")),
                };
                if subtype.is_empty() {
                    threads_no_subtype_ids.push(thread.id()?);
                    continue;
                }
                // if we have a subtype, post message to notify users from _message_auto_subscribe
                let subtype_id = db_id(&subtype.id()?)?;
                let author_id = db_id(&user.recs("partner_id").await?.id()?)?;
                let creation_message = ret_value(
                    thread.call("_creation_message", &[], &Object::new()).await?,
                    "_creation_message",
                )?
                .to_string();
                let post_kwargs = vals! {
                    "subtype_id": subtype_id,
                    "author_id": author_id,
                    "body": format!("<div><p>{creation_message}</p></div>"),
                };
                thread.sudo(true).call("message_post", &[], &post_kwargs).await?;
            }
            if !threads_no_subtype_ids.is_empty() {
                let threads_no_subtype = threads
                    .browse(threads_no_subtype_ids)
                    .with_prefetch(Some(threads.ids()));
                let mut bodies = Object::new();
                for thread in threads_no_subtype.iter() {
                    let creation_message = ret_value(
                        thread.call("_creation_message", &[], &Object::new()).await?,
                        "_creation_message",
                    )?
                    .to_string();
                    bodies.insert(id_key(&thread.id()?)?, v!(creation_message));
                }
                threads_no_subtype
                    .call("_message_log_batch", &[], &vals! {"bodies": Value::Object(bodies)})
                    .await?;
            }
        }

        // post track template if a tracked field changed
        threads.call("_track_discard", &[], &Object::new()).await?;
        if !ret_value(recs.call("_track_disabled", &[], &Object::new()).await?, "_track_disabled")?
            .is_truthy()
        {
            let fnames = ret_value(recs.call("_track_get_fields", &[], &Object::new()).await?, "_track_get_fields")?;
            for thread in threads.iter() {
                let create_values = create_values_list
                    .iter()
                    .find(|(id, _)| *id == thread.id().unwrap_or(Id::Db(i64::MIN)))
                    .map(|(_, values)| values)
                    .ok_or_else(|| OdooError::internal("create: no values for the created thread"))?;
                // based on tracked field to stay consistent with write:
                // we don't consider that a falsy field is a change, to stay
                // consistent with previous implementation
                let changes: Vec<String> = match fnames.as_slice() {
                    Some(names) => names
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|fname| create_values.get(*fname).is_some_and(Value::is_truthy))
                        .map(str::to_string)
                        .collect(),
                    None => Vec::new(),
                };
                if !changes.is_empty() {
                    thread
                        .call("_track_prepare_for_template", &[Value::from_vec(changes)], &Object::new())
                        .await?;
                }
            }
        }
        Ok(Ret::Records(threads))
    }
}

method! {
    /// `write(self, vals)` (mail_thread.py:417): update the followers unless
    /// explicitly skipped.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let result = cx.call_super(recs, args, kwargs).await?;

        // update followers unless explicitly skipped
        if !recs.env().context().get("tracking_disable").is_some_and(Value::is_truthy) {
            let vals = args.first().cloned().unwrap_or(Value::Object(Object::new()));
            recs.call("_message_auto_subscribe", &[vals], &Object::new()).await?;
        }

        Ok(result)
    }
}

method! {
    /// `unlink(self)` (mail_thread.py:426) — Override unlink to delete
    /// (scheduled) messages and followers. This cannot be cascaded, because
    /// link is done through (res_model, res_id).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        if recs.is_empty() {
            return Ok(Ret::Value(v!(true)));
        }
        // discard pending tracking
        // TDE to check: fire tracking depending on those records (e.g. _track_record) ?
        recs.call("_track_discard", &[], &Object::new()).await?;
        let ids = recs.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>();
        let message_domain = v!([v!(["model", "=", recs.model_name()]), v!(["res_id", "in", ids.clone()])]);
        recs.env()
            .model("mail.message")
            .sudo(true)
            .search(&message_domain, 0, None, None)
            .await?
            .unlink()
            .await?;
        let res = cx.call_super(recs, args, kwargs).await?;
        let followers_domain =
            v!([v!(["res_model", "=", recs.model_name()]), v!(["res_id", "in", ids.clone()])]);
        recs.env()
            .model("mail.followers")
            .sudo(true)
            .search(&followers_domain, 0, None, None)
            .await?
            .unlink()
            .await?;
        let scheduled_domain = v!([v!(["model", "=", recs.model_name()]), v!(["res_id", "in", ids])]);
        recs.env()
            .model("mail.scheduled.message")
            .sudo(true)
            .search(&scheduled_domain, 0, None, None)
            .await?
            .unlink()
            .await?;
        Ok(res)
    }
}

method! {
    /// `get_empty_list_help(self, help_message)` (mail_thread.py:443) — Override
    /// of BaseModel.get_empty_list_help() to generate an help message that adds
    /// alias information.
    pub async fn get_empty_list_help(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let help_message: String = p.get("help_message", String::new())?;
        p.done()?;
        let context = recs.env().context();
        let model = context.get("empty_list_help_model").and_then(Value::as_str).map(str::to_string);
        let res_id = context.get("empty_list_help_id").and_then(Value::as_i64);
        let document_name = context
            .get("empty_list_help_document_name")
            .map(Value::to_string)
            .unwrap_or_else(|| "document".to_string());
        let nothing_here = odoo_tools::mail::is_html_empty(Some(help_message.as_str()));
        let mut alias: Option<Records> = None;

        // specific res_id -> find its alias (i.e. section_id specified)
        if let (Some(model), Some(res_id)) = (&model, res_id) {
            let record = recs.env().model(model).sudo(true).browse(Id::Db(res_id));
            // check that the alias effectively creates new records
            if record.contains_field("alias_id") {
                let alias_id = record.recs("alias_id").await?;
                if !alias_id.is_empty()
                    && alias_id.get("alias_name").await?.is_truthy()
                    && alias_id.get("alias_domain").await?.is_truthy()
                    && alias_id.recs("alias_model_id").await?.get("model").await?.to_string() == recs.model_name()
                    // Python `alias_force_thread_id == 0`: a falsy value matches 0
                    && alias_id.get("alias_force_thread_id").await?.to_i64().unwrap_or(0) == 0
                {
                    alias = Some(alias_id);
                }
            }
        }
        // no res_id or res_id not linked to an alias -> generic help message, take a generic alias of the model
        if alias.is_none() {
            if let Some(model) = &model {
                let company = recs.env().company().await?;
                let company_alias_domain = company.recs("alias_domain_id").await?;
                if company_alias_domain.len() == 1 {
                    let aliases_domain = v!([
                        v!(["alias_domain_id", "=", db_id(&company_alias_domain.id()?)?]),
                        v!(["alias_parent_model_id.model", "=", model.as_str()]),
                        v!(["alias_name", "!=", false]),
                        v!(["alias_force_thread_id", "=", false]),
                        v!(["alias_parent_thread_id", "=", false]),
                    ]);
                    let aliases = recs
                        .env()
                        .model("mail.alias")
                        .search(&aliases_domain, 0, None, Some("id ASC"))
                        .await?;
                    if aliases.len() == 1 {
                        alias = Some(aliases.at(0)?);
                    }
                }
            }
        }

        let document = odoo_tools::misc::html_escape(&Value::from(document_name.as_str()));
        if let Some(alias) = alias {
            let display_name = alias.get("display_name").await?.to_string();
            let email_link = format!("<a href='mailto:{display_name}'>{display_name}</a>");
            if nothing_here {
                let dyn_help =
                    format!("Add a new {document} or send an email to {email_link}");
                return cx
                    .call_super(
                        recs,
                        &[v!(format!("<p class='o_view_nocontent_smiling_face'>{dyn_help}</p>"))],
                        &Object::new(),
                    )
                    .await;
            }
            // do not add alias two times if it was added previously
            if !help_message.contains("oe_view_nocontent_alias") {
                let dyn_help =
                    format!("Create new {document} by sending an email to {email_link}");
                return cx
                    .call_super(
                        recs,
                        &[v!(format!(
                            "{help_message}<p class='oe_view_nocontent_alias'>{dyn_help}</p>"
                        ))],
                        &Object::new(),
                    )
                    .await;
            }
        }

        if nothing_here {
            let dyn_help = format!("Create new {document}");
            return cx
                .call_super(
                    recs,
                    &[v!(format!("<p class='o_view_nocontent_smiling_face'>{dyn_help}</p>"))],
                    &Object::new(),
                )
                .await;
        }

        cx.call_super(recs, &[v!(help_message)], &Object::new()).await
    }
}

method! {
    /// `get_views(self, views, options=None)` (mail_thread.py:495): add the
    /// `has_activities` flag of the form views of the models with activities.
    pub async fn get_views(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _views: Value = p.get("views", Value::Null)?;
        let _options: Option<Value> = p.opt("options")?;
        p.done()?;
        let mut res = cx.call_super(recs, args, kwargs).await?;
        if let Ret::Value(Value::Object(res_obj)) = &mut res {
            // Python: `isinstance(self.env[self._name], self.env.registry['mail.activity.mixin'])`
            // — the registry has no ancestry test yet; the membership of a
            // mail.activity.mixin-only method in the class stands in for it.
            let has_activities = recs.class().method_chain("activity_schedule").is_some();
            let has_form = res_obj
                .get("views")
                .and_then(Value::as_object)
                .is_some_and(|views| views.contains_key("form"));
            if has_form && has_activities {
                if let Some(Value::Object(models)) = res_obj.get_mut("models") {
                    if let Some(Value::Object(model_desc)) = models.get_mut(recs.model_name()) {
                        model_desc.insert("has_activities".to_string(), v!(true));
                    }
                }
            }
        }
        Ok(res)
    }
}

method! {
    /// `_compute_field_value(self, field)` (mail_thread.py:505): prepare the
    /// tracking of the stored fields before the standard computation. The
    /// ``field`` travels as its name (a `FieldDef` cannot cross a `Value`).
    pub async fn _compute_field_value(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field", String::new())?;
        p.done()?;
        let field = recs.class().get_field(&field_name)?.clone();
        if !ret_value(recs.call("_track_disabled", &[], &Object::new()).await?, "_track_disabled")?
            .is_truthy()
        {
            // `self._track_prepare(f.name for f in self.pool.field_computed[field] if f.store)`
            let computed = recs.env().registry().field_computed()?;
            let key = odoo_orm::fields::field_key(recs.model_name(), &field.name);
            let group = computed.get(&key).cloned().unwrap_or_else(|| vec![key]);
            let registry = recs.env().registry();
            let mut names: Vec<String> = Vec::new();
            for computed_key in group {
                let class = registry.get_model(&computed_key.0)?;
                let computed_field = class.get_field(&computed_key.1)?.clone();
                if computed_field.store == Some(true) {
                    names.push(computed_field.name.clone());
                }
            }
            recs.call("_track_prepare", &[Value::from_vec(names)], &Object::new()).await?;
        }

        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_creation_subtype(self)` (mail_thread.py:511): give the subtypes
    /// triggered by the creation of a record.
    ///
    /// :returns: a subtype browse record (empty if no subtype is triggered)
    pub async fn _creation_subtype(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Records(recs.env().model("mail.message.subtype")))
    }
}

method! {
    /// `_creation_message(self)` (mail_thread.py:518): get the creation message
    /// to log into the chatter at the record's creation.
    ///
    /// :returns: The message's body to log (either plain text or markup safe html).
    pub async fn _creation_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let doc_name = ret_value(
            recs.env()
                .model("ir.model")
                .call("_get", &[v!(recs.model_name())], &Object::new())
                .await?,
            "ir.model._get",
        )?;
        let doc_name = match doc_name {
            Value::Int(id) => recs.env().model("ir.model").browse(Id::Db(id)).get("name").await?.to_string(),
            value => value.to_string(),
        };
        Ok(Ret::Value(v!(format!("{doc_name} created"))))
    }
}

method! {
    /// `_check_can_update_message_content(self, messages)` (mail_thread.py:526) —
    /// Checks that the current user can update the content of the message.
    /// Current heuristic is
    ///
    ///   * if no tracking;
    ///   * only for user generated content;
    pub async fn _check_can_update_message_content(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let messages_value: Value = p.get("messages", Value::Null)?;
        p.done()?;
        let ids: Vec<Id> =
            super::shared::db_ids_of_value(&messages_value).into_iter().map(Id::Db).collect();
        let messages = recs.env().model("mail.message").browse(ids);
        let mut has_tracking = false;
        let mut has_non_comment = false;
        for message in messages.iter() {
            let message_type = message.get("message_type").await?.to_string();
            if message_type == "tracking" {
                has_tracking = true;
            }
            if message_type != "comment" {
                has_non_comment = true;
            }
        }
        if has_tracking {
            return Err(OdooError::user("Messages with tracking values cannot be modified"));
        }
        if has_non_comment {
            return Err(OdooError::user("Only messages type comment can have their content updated"));
        }
        Ok(Ret::None)
    }
}
