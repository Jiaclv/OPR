//! Port of the constraint checkers, computes and mixin overrides of
//! `odoo/addons/mail/wizard/mail_compose_message.py` lines 50-759 (unit
//! mail-wiz-mail_compose_message): `default_get`, `_check_res_ids`,
//! `_check_res_domain`, the content/origin/composition/recipient/sending
//! computes, and the overrides of `mail.compose.mixin` /
//! `mail.render.mixin` / the BaseModel `_compute_field_value`.
//!
//! Same-class override seams (`_evaluate_res_ids`, `_evaluate_res_domain`,
//! `_set_value_from_template`, `_generate_template_for_composer`) go through
//! `recs.call(...)` so the implementations of the mail_compose_message_2 unit
//! dispatch; cross-model calls go through `recs.model(...).call(...)`.

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

use super::shared::{
    db_id, domain_value, id_or_false, into_value, is_thread_subject_suggested, parse_res_ids,
    rec_ids_value, res_id_key, ret_object, ret_records, ret_value,
};

method! {
    /// `default_get(self, fields)` (mail_compose_message.py:50), `@api.model`:
    /// handle composition mode and contextual computation, until moving to
    /// computed fields. Support active_model / active_id(s) as valid default
    /// values, as this comes from standard web client usage.
    ///
    /// Note that supporting active_ids through composer is still done, as we
    /// may have to give a huge list of IDs that won't fit into res_ids field.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        // support subtype xmlid, like ``message_post``, when easier than using ``ref``
        let mut composer = recs.clone();
        if let Some(xmlid) = recs.env().context().get("default_subtype_xmlid").filter(|v| v.is_truthy()) {
            let subtype_id = ret_value(
                recs.model("ir.model.data").call("_xmlid_to_res_id", &[xmlid.clone()], &Object::new()).await?,
                "ir.model.data._xmlid_to_res_id",
            )?;
            composer = composer.with_context(vals! {"default_subtype_id": subtype_id});
        }
        // deprecated record context management
        if recs.env().context().contains_key("default_res_id") {
            return Err(OdooError::internal(
                "Deprecated usage of 'default_res_id', should use 'default_res_ids'.",
            ));
        }
        // Python:
        //   if ('body' in fields and self.env.context.get('default_body')
        //       and self.env.context.get('body_contains_signature_only')
        //       and super().default_get(['template_id']).get('template_id')):
        let reset_body = fields.iter().any(|fname| fname == "body")
            && recs.env().context().get("default_body").is_some_and(Value::is_truthy)
            && recs.env().context().get("body_contains_signature_only").is_some_and(Value::is_truthy)
            && ret_object(
                cx.call_super(recs, &[Value::from_vec(vec![v!("template_id")])], &Object::new()).await?,
                "default_get",
            )?
            .get("template_id")
            .is_some_and(Value::is_truthy);
        if reset_body {
            let mut ctx = composer.env().context().clone();
            ctx.shift_remove("default_body");
            composer = composer.with_context(ContextReplace(ctx));
        }

        // Python: `result = super(MailComposeMessage, composer).default_get(fields)`
        let mut result = ret_object(
            cx.call_super(&composer, &[Value::from_vec(fields.iter().map(Value::from))], &Object::new()).await?,
            "default_get",
        )?;

        // when being in new mode, create_uid is not granted -> ACLs issue may arise
        if fields.iter().any(|fname| fname == "create_uid") && !result.contains_key("create_uid") {
            result.insert("create_uid".to_string(), v!(recs.env().uid()));
        }

        // Python: `return {fname: result[fname] for fname in result if fname in fields}`
        let result = result
            .into_iter()
            .filter(|(fname, _)| fields.iter().any(|asked| asked == fname))
            .collect::<Object>();
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_check_res_ids(self)` (mail_compose_message.py:223),
    /// `@api.constrains('res_ids')`: check res_ids is a valid list of integers
    /// (or Falsy).
    pub async fn _check_res_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            composer.call("_evaluate_res_ids", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_res_domain(self)` (mail_compose_message.py:229),
    /// `@api.constrains('res_domain')`: check domain is a valid domain if set
    /// (otherwise it is considered as a Falsy leaf.
    pub async fn _check_res_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            composer.call("_evaluate_res_domain", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_subject(self)` (mail_compose_message.py:236),
    /// `@api.depends('composition_mode', 'model', 'parent_id', 'res_domain',
    /// 'res_ids', 'template_id')`: computation is coming either form template,
    /// either from context. When having a template with a value set, copy it
    /// (in batch mode) or render it (in monorecord comment mode) on the
    /// composer. Otherwise it comes from the parent (if set), or computed
    /// based on the generic '_message_compute_subject' method or to the record
    /// display_name in monorecord comment mode, or set to False. When removing
    /// the template, reset it.
    pub async fn _compute_subject(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            if !template.is_empty() {
                composer.call("_set_value_from_template", &[v!("subject")], &Object::new()).await?;
            }
            // Python: `if not composer.template_id or not composer.subject:`
            if template.is_empty() || !composer.get("subject").await?.is_truthy() {
                let mut subject = composer.recs("parent_id").await?.get("subject").await?;
                let model = composer.get("model").await?;
                if !subject.is_truthy()
                    && model.is_truthy()
                    && composer.get("composition_mode").await?.as_str() == Some("comment")
                    && !composer.get("composition_batch").await?.is_truthy()
                {
                    let res_ids = into_value(composer.call("_evaluate_res_ids", &[], &Object::new()).await?);
                    // Python: `if record := res_ids and self.env[composer.model].browse(res_ids[0]):`
                    if let Some(first) = parse_res_ids(&res_ids)?.first().copied() {
                        let record = recs.env().try_model(model.as_str().unwrap_or_default())?.browse(Id::Db(first));
                        if is_thread_subject_suggested(&record) {
                            subject = ret_value(
                                record.call("_message_get_suggested_subject", &[], &Object::new()).await?,
                                "_message_get_suggested_subject",
                            )?;
                        } else if composer.get("model_is_thread").await?.is_truthy() {
                            subject = ret_value(
                                record.call("_message_compute_subject", &[], &Object::new()).await?,
                                "_message_compute_subject",
                            )?;
                        } else {
                            subject = record.get("display_name").await?;
                        }
                    } else {
                        subject = v!("");
                    }
                }
                composer.set("subject", subject).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_subject_placeholder(self)` (mail_compose_message.py:266),
    /// `@api.depends('composition_mode', 'model', 'res_domain', 'res_ids')`:
    /// show what the subject will fallback to in single-recipient mode.
    pub async fn _compute_subject_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let mut subject = Value::Null;
            if composer.get("composition_mode").await?.as_str() == Some("comment")
                && !composer.get("composition_batch").await?.is_truthy()
            {
                let res_ids = into_value(composer.call("_evaluate_res_ids", &[], &Object::new()).await?);
                // Python: `if record := res_ids and self.env[composer.model].browse(res_ids[0]):`
                if let Some(first) = parse_res_ids(&res_ids)?.first().copied() {
                    let model = composer.get("model").await?;
                    let record = recs.env().try_model(model.as_str().unwrap_or_default())?.browse(Id::Db(first));
                    // Python: `subject = record._message_compute_subject() or record.display_name`
                    let computed = ret_value(
                        record.call("_message_compute_subject", &[], &Object::new()).await?,
                        "_message_compute_subject",
                    )?;
                    subject = if computed.is_truthy() { computed } else { record.get("display_name").await? };
                }
            }
            // Python: `if not subject: subject = _('e.g. Welcome to MyCompany!')`
            if !subject.is_truthy() {
                subject = v!("e.g. Welcome to MyCompany!");
            }
            composer.set("subject_placeholder", subject).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_body(self)` (mail_compose_message.py:279),
    /// `@api.depends('composition_mode', 'model', 'res_domain', 'res_ids',
    /// 'template_id')`: computation is coming either from template, either
    /// reset. When having a template with a value set, copy it (in batch mode)
    /// or render it (in monorecord comment mode) on the composer. When
    /// removing the template, reset it.
    pub async fn _compute_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            if !template.is_empty() {
                composer.call("_set_value_from_template", &[v!("body_html"), v!("body")], &Object::new()).await?;
            }
            if template.is_empty() {
                composer.set("body", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_attachment_ids(self)` (mail_compose_message.py:292),
    /// `@api.depends('composition_mode', 'model', 'res_domain', 'res_ids',
    /// 'template_id')`: computation is based on template and composition mode.
    /// In monorecord comment mode, template is used to generate attachments
    /// based on both attachment_ids of template, and reports coming from
    /// report_template_ids. Those are generated based on the current record to
    /// display. As template generation returns a list of tuples, new
    /// attachments are created on the fly during the compute.
    ///
    /// In batch or email mode, only attachment_ids from template are used on
    /// the composer. Reports will be generated at sending time.
    ///
    /// When template is removed, attachments are reset.
    pub async fn _compute_attachment_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            let res_ids = {
                let evaluated = into_value(composer.call("_evaluate_res_ids", &[], &Object::new()).await?);
                let mut ids = parse_res_ids(&evaluated)?;
                if ids.is_empty() {
                    ids.push(0); // Python: `res_ids = composer._evaluate_res_ids() or [0]`
                }
                ids
            };
            let composition_mode = composer.get("composition_mode").await?;
            let composition_batch = composer.get("composition_batch").await?.is_truthy();
            let template_attachments = template.recs("attachment_ids").await?;
            if !template_attachments.is_empty() && (composition_mode.as_str() == Some("mass_mail") || composition_batch) {
                composer.set("attachment_ids", rec_ids_value(&template_attachments)?).await?;
            } else if !template.is_empty() && composition_mode.as_str() == Some("comment") && res_ids.len() == 1 {
                let rendered_values = ret_object(
                    composer
                        .call(
                            "_generate_template_for_composer",
                            &[Value::from_vec(res_ids.iter().map(|id| v!(*id)))],
                            &vals! {"render_fields": Value::from_vec(vec![v!("attachment_ids"), v!("attachments")])},
                        )
                        .await?,
                    "_generate_template_for_composer",
                )?
                .get(&res_id_key(res_ids[0]))
                .cloned()
                .unwrap_or(Value::Object(Object::new()))
                .as_object()
                .cloned()
                .unwrap_or_default();
                // Python: `attachment_ids = rendered_values.get('attachment_ids') or []`
                let mut attachment_ids = rendered_values
                    .get("attachment_ids")
                    .filter(|value| value.is_truthy())
                    .and_then(Value::as_slice)
                    .map(<[Value]>::to_vec)
                    .unwrap_or_default();
                // transform attachments into attachment_ids; not attached to the
                // document because this will be done further in the posting
                // process, allowing to clean database if email not send
                if rendered_values.get("attachments").is_some_and(Value::is_truthy) {
                    let mut create_vals = Vec::new();
                    for attach in rendered_values["attachments"].as_slice().unwrap_or_default() {
                        // Python: `for attach_fname, attach_raw in rendered_values.pop('attachments')`
                        let parts = attach.as_slice().unwrap_or_default();
                        let attach_fname = parts.first().cloned().unwrap_or(Value::Bool(false));
                        let attach_raw = parts.get(1).cloned().unwrap_or(Value::Bool(false));
                        create_vals.push(vals! {
                            "name": attach_fname,
                            "raw": attach_raw,
                            "res_model": "mail.compose.message",
                            "res_id": 0,
                            // override default_type from context, possibly meant for another model!
                            "type": "binary",
                        });
                    }
                    let created = recs.model("ir.attachment").create(create_vals).await?;
                    attachment_ids.extend(created.int_ids()?.into_iter().map(Value::Int));
                }
                if !attachment_ids.is_empty() {
                    composer.set("attachment_ids", Value::from_vec(attachment_ids)).await?;
                }
            } else if template.is_empty() {
                composer.set("attachment_ids", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_attachment_links(self)` (mail_compose_message.py:333),
    /// `@api.depends('attachment_ids', 'body')`: the links replace the
    /// attachments that would make the email exceed the maximum size.
    pub async fn _compute_attachment_links(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.len() != 1 {
            recs.set("attachment_links_info", Value::Bool(false)).await?;
            recs.set("attachment_links", Value::Bool(false)).await?;
            return Ok(Ret::None);
        }
        // Headers are not yet defined at this stage, so we add a default size for them for the email size estimation.
        let default_estimated_header_size = 5000.0_f64;
        let max_email_size_bytes = ret_value(
            recs.model("ir.mail_server").call("_get_max_email_size", &[], &Object::new()).await?,
            "ir.mail_server._get_max_email_size",
        )?
        .to_f64()
        .unwrap_or(0.0)
            * 1024.0
            * 1024.0;
        // We consider only attachments not already in the body (added through the html editor)
        // Python: `self.env['ir.attachment'].browse(
        //     list(set(self.attachment_ids.ids) - extract_attachment_ids_from_html(self.body or '')))`
        let body = recs.get("body").await?;
        let body_text = body.as_str().unwrap_or_default();
        let in_body = super::shared::extract_attachment_ids_from_html(body_text);
        let attachments = recs
            .model("ir.attachment")
            .browse(recs.recs("attachment_ids").await?.int_ids()?
                .into_iter()
                .filter(|id| !in_body.contains(id))
                .collect::<Vec<_>>());
        // Python: `self.env['mail.mail']._estimate_email_size({}, self.body, attachments.mapped('file_size'))`
        let sizes = attachments.mapped("file_size").await?;
        let estimate_size = ret_value(
            recs.model("mail.mail").call(
                "_estimate_email_size",
                &[v!({}), body.clone(), Value::from_vec(sizes)],
                &Object::new(),
            ).await?,
            "mail.mail._estimate_email_size",
        )?
        .to_f64()
        .unwrap_or(0.0)
            + default_estimated_header_size;
        if attachments.is_empty() || estimate_size <= max_email_size_bytes {
            recs.set("attachment_links_info", Value::Bool(false)).await?;
            recs.set("attachment_links", Value::Bool(false)).await?;
            return Ok(Ret::None);
        }
        recs.set(
            "attachment_links",
            ret_value(
                recs.model("ir.qweb").call(
                    "_render",
                    &[v!("mail.mail_attachment_links"), v!({"attachments": rec_ids_value(&attachments)?, "is_preview": true})],
                    &Object::new(),
                ).await?,
                "ir.qweb._render",
            )?,
        )
        .await?;
        // Python:
        //   _("Your attachments exceed %(max_email_size)s and will be sent as
        //      secure links to ensure they reach your recipients",
        //      max_email_size=human_size(max_email_size_bytes))
        let human_size = odoo_tools::misc::human_size(max_email_size_bytes).unwrap_or_default();
        recs.set(
            "attachment_links_info",
            format!(
                "Your attachments exceed {human_size} and will be sent as secure links to ensure they reach your recipients"
            ),
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_email_add_signature(self)` (mail_compose_message.py:357),
    /// `@api.depends('template_id')`: when having a template, consider it
    /// defines completely body and do not add signature. Without template,
    /// add signature by default in comment due to post processing for
    /// notification emails. Mailing mode does not handle signature.
    pub async fn _compute_email_add_signature(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            if composer.get("composition_mode").await?.as_str() == Some("mass_mail") {
                composer.set("email_add_signature", Value::Bool(false)).await?; // not supported
            } else {
                // Python: `composer.email_add_signature = not bool(composer.template_id)`
                let has_template = !composer.recs("template_id").await?.is_empty();
                composer.set("email_add_signature", Value::from(!has_template)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_email_layout_xmlid(self)` (mail_compose_message.py:369),
    /// `@api.depends('template_id')`: computation is coming either from
    /// template, either reset. When having a template with a value set, set it
    /// on composer.When removing the template, reset it.
    pub async fn _compute_email_layout_xmlid(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            if template.get("email_layout_xmlid").await?.is_truthy() {
                composer.set("email_layout_xmlid", template.get("email_layout_xmlid").await?).await?;
            }
            if template.is_empty() {
                composer.set("email_layout_xmlid", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_authorship(self)` (mail_compose_message.py:380),
    /// `@api.depends('composition_mode', 'email_from', 'model', 'res_domain',
    /// 'res_ids', 'template_id')`: computation is coming either from template,
    /// either from context. When having a template with a value set, copy it
    /// (in batch mode) or render it (in monorecord comment mode) on the
    /// composer. Otherwise try to take current user's email. When removing the
    /// template, fallback on default thread behavior (which is current user's
    /// email).
    ///
    /// Author is not controllable from the template currently. We therefore
    /// try to synchronize it with the given email_from (in rendered mode to
    /// avoid trying to find partner based on qweb expressions), or fallback on
    /// current user.
    pub async fn _compute_authorship(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `Thread = self.env['mail.thread'].with_context(active_test=False)`
        let thread = recs.model("mail.thread").with_context(vals! {"active_test": false});
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            // Python: `rendering_mode = composer.composition_mode == 'comment' and not composer.composition_batch`
            let rendering_mode = composer.get("composition_mode").await?.as_str() == Some("comment")
                && !composer.get("composition_batch").await?.is_truthy();
            let mut updated_author_id: Option<Value> = None;

            // update email_from first as it is the main used field currently
            if template.get("email_from").await?.is_truthy() {
                composer.call("_set_value_from_template", &[v!("email_from")], &Object::new()).await?;
            // switch to a template without email_from -> fallback on current user as default
            } else if !template.is_empty() {
                let email_formatted = recs.env().user().get("email_formatted").await?;
                composer.set("email_from", email_formatted).await?;
            // removing template or void from -> fallback on current user as default
            } else if template.is_empty() || !composer.get("email_from").await?.is_truthy() {
                if let Some(default_email_from) = recs.env().context().get("default_email_from").filter(|v| v.is_truthy()) {
                    composer.set("email_from", default_email_from.clone()).await?;
                } else {
                    let email_formatted = recs.env().user().get("email_formatted").await?;
                    composer.set("email_from", email_formatted).await?;
                    updated_author_id = Some(id_or_false(&recs.env().user().recs("partner_id").await?)?);
                }
            }

            // Update author. When being in rendered mode: link with rendered
            // email_from or fallback on current user if email does not match.
            // When changing template in raw mode or resetting also fallback.
            let email_from = composer.get("email_from").await?;
            if email_from.is_truthy() && rendering_mode && updated_author_id.is_none() {
                // Python:
                //   updated_author_id, _ = Thread._message_compute_author(None, composer.email_from)
                let (author_id, _) = authorship_pair(ret_value(
                    thread.call("_message_compute_author", &[Value::Null, email_from.clone()], &Object::new()).await?,
                    "mail.thread._message_compute_author",
                )?)?;
                updated_author_id = Some(if author_id.is_truthy() { author_id } else {
                    id_or_false(&recs.env().user().recs("partner_id").await?)?
                });
            }
            if !rendering_mode || template.is_empty() {
                updated_author_id = Some(id_or_false(&recs.env().user().recs("partner_id").await?)?);
            }

            if let Some(updated_author_id) = updated_author_id.filter(|id| id.is_truthy()) {
                composer.set("author_id", updated_author_id).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The `(author_id, email_from)` pair `_message_compute_author` returns over
/// the `Value` boundary.
fn authorship_pair(value: Value) -> OdooResult<(Value, Value)> {
    let parts = value
        .as_slice()
        .ok_or_else(|| OdooError::internal("mail.thread._message_compute_author did not return a pair"))?;
    Ok((
        parts.first().cloned().unwrap_or(Value::Bool(false)),
        parts.get(1).cloned().unwrap_or(Value::Bool(false)),
    ))
}

method! {
    /// `_compute_composition_batch(self)` (mail_compose_message.py:427),
    /// `@api.depends('res_domain', 'res_ids')`: determine if batch mode is
    /// activated:
    ///
    /// * using res_domain: always batch (even if result is singleton at a
    ///   given time, it is user and time dependent, hence batch);
    /// * res_ids: if more than one item in the list (void and singleton are
    ///   not batch);
    pub async fn _compute_composition_batch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            if composer.get("res_domain").await?.is_truthy() {
                composer.set("composition_batch", Value::Bool(true)).await?;
                continue;
            }
            let res_ids = into_value(composer.call("_evaluate_res_ids", &[], &Object::new()).await?);
            // Python: `composer.composition_batch = len(res_ids) > 1 if res_ids else False`
            let len = parse_res_ids(&res_ids)?.len();
            let batch = if len > 0 { len > 1 } else { false };
            composer.set("composition_batch", Value::from(batch)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_model(self)` (mail_compose_message.py:443),
    /// `@api.depends('composition_mode', 'parent_id')`: model can be set from
    /// parent or using 'active_model' context key frequently used as the
    /// composer is most invoked from list or form views.
    pub async fn _compute_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let parent = composer.recs("parent_id").await?;
            if !parent.is_empty() && composer.get("composition_mode").await?.as_str() == Some("comment") {
                let parent_model = parent.get("model").await?;
                composer.set("model", parent_model).await?;
            } else if !composer.get("model").await?.is_truthy() {
                let active_model = recs.env().context().get("active_model").cloned().unwrap_or(Value::Null);
                composer.set("model", active_model).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_model_is_thread(self)` (mail_compose_message.py:454),
    /// `@api.depends('model')`: determine if model is thread enabled.
    pub async fn _compute_model_is_thread(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let model_name = composer.get("model").await?;
            let model = ret_records(
                recs.model("ir.model").call("_get", &[model_name], &Object::new()).await?,
                &recs.model("ir.model"),
                "ir.model._get",
            )?;
            let is_mail_thread = model.get("is_mail_thread").await?;
            composer.set("model_is_thread", is_mail_thread).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_res_ids(self)` (mail_compose_message.py:461),
    /// `@api.depends('composition_mode', 'parent_id')`: computation may come
    /// from parent in comment mode, if set. It takes the parent message's
    /// res_id. Otherwise the composer uses the 'active_ids' context key,
    /// unless it is too big to be stored in database. Indeed when invoked for
    /// big mailings, 'active_ids' may be a very big list. Support of
    /// 'active_ids' when sending is granted in order to not always rely on
    /// 'res_ids' field. When 'active_ids' is not present, fallback on
    /// 'active_id'.
    pub async fn _compute_res_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `for composer in self.filtered(lambda composer: not composer.res_ids)`
        let composers = recs
            .filtered(|composer| {
                Box::pin(async move { Ok(!composer.get("res_ids").await?.is_truthy()) })
            })
            .await?;
        for composer in composers.iter() {
            let parent = composer.recs("parent_id").await?;
            if !parent.is_empty() && composer.get("composition_mode").await?.as_str() == Some("comment") {
                // Python: `composer.res_ids = f"{[composer.parent_id.res_id]}"` — the
                // Python repr of a one-element list (`[5]`, `[False]`)
                let parent_res_id = parent.get("res_id").await?;
                composer.set("res_ids", format!("[{}]", parent_res_id.to_string())).await?;
            } else {
                let active_ids = recs.env().context().get("active_ids").cloned().unwrap_or(Value::Null);
                let active_res_ids = parse_res_ids(&active_ids)?;
                // beware, field is limited in storage, usage of active_ids in context still required
                if !active_res_ids.is_empty() && active_res_ids.len() <= 500 {
                    // Python: `composer.res_ids = f"{self.env.context['active_ids']}"` — the
                    // repr of the list
                    let items = active_ids.as_slice().unwrap_or_default();
                    let rendered = items.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
                    composer.set("res_ids", format!("[{rendered}]")).await?;
                } else if active_res_ids.is_empty() {
                    if let Some(active_id) = recs.env().context().get("active_id").filter(|v| v.is_truthy()) {
                        composer.set("res_ids", format!("[{}]", active_id.to_string())).await?;
                    }
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_record_environment(self)` (mail_compose_message.py:481),
    /// `@api.depends('composition_mode', 'model', 'res_domain', 'res_ids')`:
    /// in monorecord mode, fetch record company and the linked alias domain,
    /// easing future processing notably at post and notification sending time.
    ///
    /// In batch mode it makes no sense to compute a single company, it will be
    /// dynamically generated.
    pub async fn _compute_record_environment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `toreset = self.filtered(lambda comp: (comp.record_company_id or
        //          comp.record_alias_domain_id) and comp.composition_batch)`
        let toreset = recs
            .filtered(|comp| {
                Box::pin(async move {
                    Ok((comp.get("record_company_id").await?.is_truthy()
                        || comp.get("record_alias_domain_id").await?.is_truthy())
                        && comp.get("composition_batch").await?.is_truthy())
                })
            })
            .await?;
        if !toreset.is_empty() {
            toreset.set("record_alias_domain_id", Value::Bool(false)).await?;
            toreset.set("record_company_id", Value::Bool(false)).await?;
        }

        // Python: `toupdate = self.filtered(lambda comp: not comp.composition_batch)`
        let toupdate = recs
            .filtered(|comp| Box::pin(async move { Ok(!comp.get("composition_batch").await?.is_truthy()) }))
            .await?;
        for composer in toupdate.iter() {
            let res_ids = into_value(composer.call("_evaluate_res_ids", &[], &Object::new()).await?);
            let model = composer.get("model").await?;
            let model_name = model.as_str().unwrap_or_default().to_string();
            if recs.env().contains_model(&model_name) && parse_res_ids(&res_ids)?.len() == 1 {
                let ids = parse_res_ids(&res_ids)?;
                let record = recs.env().try_model(&model_name)?.browse(ids.iter().copied().map(Id::Db).collect::<Vec<_>>());
                let company = recs.env().company().await?;
                // Python: `record._mail_get_companies(default=self.env.company)[record.id]` —
                // the record-to-company dict travels as `{res_id: company_id}`
                let companies = ret_object(
                    record.call("_mail_get_companies", &[], &vals! {"default": rec_ids_value(&company)?}).await?,
                    "_mail_get_companies",
                )?;
                let alias_domains = ret_object(
                    record.call(
                        "_mail_get_alias_domains",
                        &[],
                        &vals! {"default_company": rec_ids_value(&company)?},
                    ).await?,
                    "_mail_get_alias_domains",
                )?;
                let record_id = db_id(record.ids().first().expect("one record id"))?;
                composer.set("record_company_id", companies.get(&res_id_key(record_id)).cloned().unwrap_or(Value::Bool(false))).await?;
                composer.set("record_alias_domain_id", alias_domains.get(&res_id_key(record_id)).cloned().unwrap_or(Value::Bool(false))).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_subtype_id(self)` (mail_compose_message.py:509),
    /// `@api.depends('composition_mode')`: computation defaults from
    /// composition mode. Subtype is not used in mass mail mode, and is
    /// comment for comment mode.
    pub async fn _compute_subtype_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let comment_composers = recs
            .filtered(|comp| {
                Box::pin(async move {
                    Ok(comp.get("composition_mode").await?.as_str() == Some("comment"))
                })
            })
            .await?;
        if !comment_composers.is_empty() {
            let subtype_id = ret_value(
                recs.model("ir.model.data").call("_xmlid_to_res_id", &[v!("mail.mt_comment")], &Object::new()).await?,
                "ir.model.data._xmlid_to_res_id",
            )?;
            comment_composers.set("subtype_id", subtype_id).await?;
        }
        recs.difference(&comment_composers)?.set("subtype_id", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_subtype_is_log(self)` (mail_compose_message.py:518),
    /// `@api.depends('subtype_id')`: in comment mode, tells whether the
    /// subtype is a note. Subtype has no use in email mode, and this field
    /// will be False.
    pub async fn _compute_subtype_is_log(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let note_id = ret_value(
            recs.model("ir.model.data").call("_xmlid_to_res_id", &[v!("mail.mt_note")], &Object::new()).await?,
            "ir.model.data._xmlid_to_res_id",
        )?;
        recs.set("subtype_is_log", Value::Bool(false)).await?;
        // Python: `for composer in self.filtered('subtype_id'):`
        let with_subtype = recs
            .filtered(|composer| Box::pin(async move { Ok(composer.get("subtype_id").await?.is_truthy()) }))
            .await?;
        for composer in with_subtype.iter() {
            let subtype_id = composer.get("subtype_id").await?;
            composer
                .set("subtype_is_log", Value::from(subtype_id.py_eq(&note_id)))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_reply_to(self)` (mail_compose_message.py:527),
    /// `@api.depends('composition_mode', 'model', 'res_domain', 'res_ids',
    /// 'template_id')`: computation is coming either from template, either
    /// reset. When having a template with a value set, copy it (in batch mode)
    /// or render it (in monorecord comment mode) on the composer. When
    /// removing the template, reset it.
    pub async fn _compute_reply_to(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            if !template.is_empty() {
                composer.call("_set_value_from_template", &[v!("reply_to")], &Object::new()).await?;
            } else {
                composer.set("reply_to", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_reply_to_force_new(self)` (mail_compose_message.py:540),
    /// `@api.depends('model', 'reply_to')`: if model does not inherit from
    /// MailThread, avoid replies to be considered as thread updates, they will
    /// instead follow the routing rules (alias, ...). Other models by default
    /// collect replies in the same thread, unless a reply_to is forced,
    /// usually either throuh a template, either because of mailing mode.
    pub async fn _compute_reply_to_force_new(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `non_thread = self.filtered(lambda composer: not composer.model or not composer.model_is_thread)`
        let non_thread = recs
            .filtered(|composer| {
                Box::pin(async move {
                    Ok(!composer.get("model").await?.is_truthy() || !composer.get("model_is_thread").await?.is_truthy())
                })
            })
            .await?;
        non_thread.set("reply_to_force_new", Value::Bool(true)).await?;
        for composer in recs.difference(&non_thread)?.iter() {
            let reply_to = composer.get("reply_to").await?;
            composer.set("reply_to_force_new", Value::from(reply_to.is_truthy())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_reply_to_mode(self)` (mail_compose_message.py:554),
    /// `@api.depends('reply_to_force_new')`.
    pub async fn _compute_reply_to_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let mode = if composer.get("reply_to_force_new").await?.is_truthy() { "new" } else { "update" };
            composer.set("reply_to_mode", mode).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_reply_to_mode(self)` (mail_compose_message.py:559).
    pub async fn _inverse_reply_to_mode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let reply_to_mode = composer.get("reply_to_mode").await?;
            composer
                .set("reply_to_force_new", Value::from(reply_to_mode.as_str() == Some("new")))
                .await?;
            if reply_to_mode.as_str() != Some("new") {
                composer.set("reply_to", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_partner_cc_allowed(self)` (mail_compose_message.py:565),
    /// `@api.depends('partner_cc_ids')`: display the cc field when a cc
    /// partner is modified and not empty (ex: when using a template).
    pub async fn _compute_partner_cc_allowed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            if !composer.recs("partner_cc_ids").await?.is_empty() {
                composer.set("partner_cc_allowed", Value::Bool(true)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_recipient_partners(self)` (mail_compose_message.py:572),
    /// `@api.depends('composition_mode', 'model', 'parent_id', 'res_domain',
    /// 'res_ids', 'subtype_id', 'template_id')`: computation is coming either
    /// from template, either from context. When having a template it uses its
    /// 4 fields 'email_cc', 'email_to', 'partner_to' and 'partner_cc', in
    /// monorecord comment mode. Emails are converted into partners, creating
    /// new ones when the email does not match any existing partner. Composer
    /// does not deal with emails but only with partners. When having a
    /// template in other modes, no recipients are computed as it is done at
    /// sending time. When removing the template, reset it.
    ///
    /// When not having a template, recipients may come from the parent in
    /// comment mode, to be sure to notify the same people.
    pub async fn _compute_recipient_partners(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            let composition_mode = composer.get("composition_mode").await?;
            let composition_batch = composer.get("composition_batch").await?.is_truthy();
            // Use template in comment mode only if there are no partners yet or if the template specifies different ones
            // as suggested recipients should normally not change and we don't want to re-add them every time
            let use_template = !template.is_empty()
                && composition_mode.as_str() == Some("comment")
                && !composition_batch
                && (!template.get("use_default_to").await?.is_truthy() || composer.recs("partner_ids").await?.is_empty());
            if use_template {
                let res_ids = {
                    let evaluated = into_value(composer.call("_evaluate_res_ids", &[], &Object::new()).await?);
                    let mut ids = parse_res_ids(&evaluated)?;
                    if ids.is_empty() {
                        ids.push(0); // Python: `composer._evaluate_res_ids() or [0]`
                    }
                    ids
                };
                // Python:
                //   rendered_values = composer._generate_template_for_composer(
                //       res_ids, {'email_cc', 'email_to', 'partner_ids', 'partner_cc_ids'},
                //       allow_suggested=composer.message_type == 'comment' and not composer.subtype_is_log,
                //       find_or_create_partners=True)[res_ids[0]]
                let allow_suggested = composer.get("message_type").await?.as_str() == Some("comment")
                    && !composer.get("subtype_is_log").await?.is_truthy();
                let rendered = ret_object(
                    composer
                        .call(
                            "_generate_template_for_composer",
                            &[Value::from_vec(res_ids.iter().map(|id| v!(*id)))],
                            &vals! {
                                "render_fields": Value::from_vec(vec![
                                    v!("email_cc"),
                                    v!("email_to"),
                                    v!("partner_ids"),
                                    v!("partner_cc_ids"),
                                ]),
                                "allow_suggested": allow_suggested,
                                "find_or_create_partners": true,
                            },
                        )
                        .await?,
                    "_generate_template_for_composer",
                )?;
                let rendered_values = rendered
                    .get(&res_id_key(res_ids[0]))
                    .cloned()
                    .unwrap_or(Value::Object(Object::new()))
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                if rendered_values.get("partner_ids").is_some_and(Value::is_truthy) {
                    composer.set("partner_ids", rendered_values["partner_ids"].clone()).await?;
                }
                if rendered_values.get("partner_cc_ids").is_some_and(Value::is_truthy) {
                    composer.set("partner_cc_ids", rendered_values["partner_cc_ids"].clone()).await?;
                }
            } else if !composer.recs("parent_id").await?.is_empty() && composition_mode.as_str() == Some("comment") {
                let parent = composer.recs("parent_id").await?;
                composer.set("partner_ids", rec_ids_value(&parent.recs("partner_ids").await?)?).await?;
                composer.set("partner_cc_ids", rec_ids_value(&parent.recs("partner_cc_ids").await?)?).await?;
            } else if template.is_empty() {
                composer.set("partner_ids", Value::Bool(false)).await?;
                composer.set("partner_cc_ids", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_partner_ids_all_have_email(self)` (mail_compose_message.py:611),
    /// `@api.depends('partner_ids', 'partner_cc_ids')`.
    pub async fn _compute_partner_ids_all_have_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // Python: `all((record.partner_ids + record.partner_cc_ids).mapped('email'))`
            let partners = record.recs("partner_ids").await?.concat_one(&record.recs("partner_cc_ids").await?)?;
            let emails = partners.mapped("email").await?;
            let all_have_email = emails.iter().all(Value::is_truthy);
            record.set("partner_ids_all_have_email", Value::from(all_have_email)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_notified_bcc_contains_share(self)` (mail_compose_message.py:616),
    /// `@api.depends('composition_batch', 'composition_mode', 'message_type',
    /// 'model', 'res_ids', 'subtype_id')`: when being in monorecord comment
    /// mode, compute 'bcc' which are followers that are going to be 'silently'
    /// notified by the message.
    pub async fn _compute_notified_bcc_contains_share(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python:
        //   post_composers = self.filtered(lambda comp: comp.model
        //       and comp.composition_mode == 'comment' and not comp.composition_batch)
        let post_composers = recs
            .filtered(|comp| {
                Box::pin(async move {
                    Ok(comp.get("model").await?.is_truthy()
                        && comp.get("composition_mode").await?.as_str() == Some("comment")
                        && !comp.get("composition_batch").await?.is_truthy())
                })
            })
            .await?;
        recs.difference(&post_composers)?.set("notified_bcc_contains_share", Value::Bool(false)).await?;
        for composer in post_composers.iter() {
            let res_ids = into_value(composer.call("_evaluate_res_ids", &[], &Object::new()).await?);
            let ids = parse_res_ids(&res_ids)?; // Python: `composer._evaluate_res_ids()[:1]`
            let model = composer.get("model").await?;
            let record = recs
                .env()
                .try_model(model.as_str().unwrap_or_default())?
                .browse(ids.first().copied().into_iter().map(Id::Db).collect::<Vec<_>>());
            let record_id = db_id(record.ids().first().ok_or_else(|| {
                OdooError::internal("_compute_notified_bcc_contains_share: no record to notify")
            })?)?;
            let subtype_id = composer.get("subtype_id").await?;
            // Python:
            //   recipients_data = self.env['mail.followers']._get_recipient_data(
            //       record, composer.message_type, composer.subtype_id.id)[record.id]
            let recipients_data = ret_object(
                recs.model("mail.followers").call(
                    "_get_recipient_data",
                    &[rec_ids_value(&record)?, composer.get("message_type").await?, subtype_id],
                    &Object::new(),
                ).await?,
                "mail.followers._get_recipient_data",
            )?;
            let recipients = recipients_data
                .get(&res_id_key(record_id))
                .cloned()
                .unwrap_or(Value::Object(Object::new()))
                .as_object()
                .cloned()
                .unwrap_or_default();
            // Since it is only an informative field let's accept duplicates with partner_ids field
            let author_partner = recs.env().user().recs("partner_id").await?;
            let author_partner_id = db_id(&author_partner.id()?)?;
            let partner_ids = recipients
                .iter()
                .filter_map(|(pid, pdata)| {
                    let pid = pid.parse::<i64>().ok()?;
                    let active = pdata.as_object()?.get("active").is_some_and(Value::is_truthy);
                    Some((pid, active))
                })
                .filter(|(pid, active)| *active && pid != &author_partner_id)
                .map(|(pid, _)| pid)
                .collect::<Vec<_>>();
            // Python: `notified_bcc = self.env['res.partner'].search([('id', 'in', partner_ids)])`
            let domain = odoo_orm::domains::Domain::condition(
                "id",
                "in",
                Value::from_vec(partner_ids.iter().map(|pid| v!(*pid))),
            );
            let notified_bcc = recs.model("res.partner").search(&domain_value(&domain), 0, None, None).await?;
            let partner_share = notified_bcc.mapped("partner_share").await?;
            composer
                .set("notified_bcc_contains_share", Value::from(partner_share.iter().any(Value::is_truthy)))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_auto_delete(self)` (mail_compose_message.py:642),
    /// `@api.depends('composition_mode', 'template_id')`: computation is
    /// coming either from template, either from composition mode. When having
    /// a template, its value is copied. Without template it is True in
    /// comment mode to remove notification emails by default. In email mode
    /// we keep emails (backward compatibility mode).
    pub async fn _compute_auto_delete(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            if !template.is_empty() {
                composer.set("auto_delete", template.get("auto_delete").await?).await?;
            } else {
                let is_comment = composer.get("composition_mode").await?.as_str() == Some("comment");
                composer.set("auto_delete", Value::from(is_comment)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_auto_delete_keep_log(self)` (mail_compose_message.py:654),
    /// `@api.depends('composition_mode', 'auto_delete')`: keep logs is used
    /// only in email mode. It is used to keep the core message when unlinking
    /// sent emails. It allows to keep the message as a trace in the record's
    /// chatter. In other modes it has no use and can be set to False. When
    /// auto_delete is turned off it has no usage.
    pub async fn _compute_auto_delete_keep_log(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python:
        //   toreset = self.filtered(lambda comp: comp.composition_mode != 'mass_mail'
        //                           or not comp.auto_delete)
        let toreset = recs
            .filtered(|comp| {
                Box::pin(async move {
                    Ok(comp.get("composition_mode").await?.as_str() != Some("mass_mail")
                        || !comp.get("auto_delete").await?.is_truthy())
                })
            })
            .await?;
        toreset.set("auto_delete_keep_log", Value::Bool(false)).await?;
        recs.difference(&toreset)?.set("auto_delete_keep_log", Value::Bool(true)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_force_send(self)` (mail_compose_message.py:667),
    /// `@api.depends('composition_mode', 'model', 'res_domain', 'res_ids')`:
    /// when being in single record mode, we force_send (post on a record or
    /// send a single email right away). In batch mode: comment always uses
    /// the email queue (lot of potentially different emails to craft). Mass
    /// mailing mode depends on number of recipients and is configurable using
    /// 'mail.mail.force.send.limit' configuration parameter (default=100).
    /// Using a domain forces the email queue usage as it depends on actual
    /// evaluation and is generally used for big batches anyway.
    pub async fn _compute_force_send(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let composition_batch = composer.get("composition_batch").await?.is_truthy();
            let force_send = if !composition_batch {
                Value::Bool(true)
            } else if composer.get("composition_mode").await?.as_str() == Some("comment")
                || composer.get("res_domain").await?.is_truthy()
            {
                Value::Bool(false)
            } else {
                let force_send_limit = ret_value(
                    recs.model("ir.config_parameter").sudo(true).call(
                        "get_int",
                        &[v!("mail.mail.force.send.limit")],
                        &vals! {"default": 100},
                    ).await?,
                    "ir.config_parameter.get_int",
                )?
                .to_i64()
                .unwrap_or(100);
                let res_ids = into_value(composer.call("_evaluate_res_ids", &[], &Object::new()).await?);
                Value::from(parse_res_ids(&res_ids)?.len() as i64 <= force_send_limit)
            };
            composer.set("force_send", force_send).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_mail_server_id(self)` (mail_compose_message.py:686),
    /// `@api.depends('template_id')`: copy value from template when updating
    /// it, if set on template. When removing the template, reset it.
    pub async fn _compute_mail_server_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            if template.get("mail_server_id").await?.is_truthy() {
                composer.set("mail_server_id", template.get("mail_server_id").await?).await?;
            }
            if template.is_empty() {
                composer.set("mail_server_id", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_notify_author(self)` (mail_compose_message.py:696),
    /// `@api.depends('composition_mode')`: used only in 'comment' mode,
    /// controls 'notify_author' notification parameter.
    pub async fn _compute_notify_author(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.filtered(lambda c: c.composition_mode != 'comment').notify_author = False`
        let others = recs
            .filtered(|c| {
                Box::pin(async move { Ok(c.get("composition_mode").await?.as_str() != Some("comment")) })
            })
            .await?;
        others.set("notify_author", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_notify_author_mention(self)` (mail_compose_message.py:702),
    /// `@api.depends('composition_mode')`: used only in 'comment' mode,
    /// controls 'notify_author_mention' notification parameter.
    pub async fn _compute_notify_author_mention(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.filtered(lambda c: c.composition_mode != 'comment').notify_author_mention = False`
        let others = recs
            .filtered(|c| {
                Box::pin(async move { Ok(c.get("composition_mode").await?.as_str() != Some("comment")) })
            })
            .await?;
        others.set("notify_author_mention", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_notify_skip_followers(self)` (mail_compose_message.py:708),
    /// `@api.depends('composition_mode', 'composition_comment_option')`: used
    /// only in 'comment' mode, controls 'notify_skip_followers' notification
    /// parameter. 'Reply-All' behavior triggers skipping followers.
    pub async fn _compute_notify_skip_followers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.filtered(lambda c: c.composition_mode != 'comment').notify_skip_followers = False`
        let others = recs
            .filtered(|c| {
                Box::pin(async move { Ok(c.get("composition_mode").await?.as_str() != Some("comment")) })
            })
            .await?;
        others.set("notify_skip_followers", Value::Bool(false)).await?;
        // Python:
        //   self.filtered(lambda c: c.composition_mode == 'comment'
        //                 and c.composition_comment_option == 'forward').notify_skip_followers = True
        let forwards = recs
            .filtered(|c| {
                Box::pin(async move {
                    Ok(c.get("composition_mode").await?.as_str() == Some("comment")
                        && c.get("composition_comment_option").await?.as_str() == Some("forward"))
                })
            })
            .await?;
        forwards.set("notify_skip_followers", Value::Bool(true)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_scheduled_date(self)` (mail_compose_message.py:717),
    /// `@api.depends('composition_mode', 'model', 'res_ids', 'template_id')`:
    /// computation is coming either from template, either reset. When having
    /// a template with a value set, copy it (in batch mode) or render it (in
    /// monorecord comment mode) on the composer. When removing the template,
    /// reset it.
    pub async fn _compute_scheduled_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            if !template.is_empty() {
                composer.call("_set_value_from_template", &[v!("scheduled_date")], &Object::new()).await?;
            }
            if template.is_empty() {
                composer.set("scheduled_date", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_lang(self)` (mail_compose_message.py:730),
    /// `@api.depends('template_id')`: computation is coming either from
    /// template, either reset. When having a template with a value set, copy
    /// it (in batch mode) or render it (in monorecord comment mode) on the
    /// composer. When removing the template, reset it. (Override of
    /// mail.compose.mixin.)
    pub async fn _compute_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let template = composer.recs("template_id").await?;
            if !template.is_empty() {
                composer.call("_set_value_from_template", &[v!("lang")], &Object::new()).await?;
            }
            if template.is_empty() {
                composer.set("lang", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_render_model(self)` (mail_compose_message.py:743),
    /// `@api.depends('model')` (override of mail.render.mixin).
    pub async fn _compute_render_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for composer in recs.iter() {
            let model = composer.get("model").await?;
            composer.set("render_model", model).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_edit_body(self)` (mail_compose_message.py:748): can edit
    /// the body if we are not in "mass_mail" mode because the template is
    /// rendered before it's modified.
    pub async fn _compute_can_edit_body(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `non_mass_mail = self.filtered(lambda m: m.composition_mode != 'mass_mail')`
        let non_mass_mail = recs
            .filtered(|m| {
                Box::pin(async move { Ok(m.get("composition_mode").await?.as_str() != Some("mass_mail")) })
            })
            .await?;
        non_mass_mail.set("can_edit_body", Value::Bool(true)).await?;
        // Python: `super(MailComposeMessage, self - non_mass_mail)._compute_can_edit_body()`
        cx.call_super(&recs.difference(&non_mass_mail)?, args, kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_field_value(self, field)` (mail_compose_message.py:756):
    /// the compute_sudo fields run on a `prefetch_fields=False` environment
    /// (the `mail.composer.mixin` compute_sudo=False fields).
    pub async fn _compute_field_value(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: Value = p.get("field", Value::Null)?;
        p.done()?;
        // Python: `if field.compute_sudo:` — the field crosses the boundary as
        // its name; the compute_sudo of the class field decides
        let compute_sudo = field
            .as_str()
            .and_then(|name| recs.class().field(name))
            .map(|field| field.compute_sudo == Some(true))
            .unwrap_or(false);
        if compute_sudo {
            // Python:
            //   return super(MailComposeMessage, self.with_context(prefetch_fields=False))._compute_field_value(field)
            return cx
                .call_super(&recs.with_context(vals! {"prefetch_fields": false}), args, kwargs)
                .await;
        }
        cx.call_super(recs, args, kwargs).await
    }
}
