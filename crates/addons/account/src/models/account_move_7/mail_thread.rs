//! The mail.thread extensions of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 8035-8258): the
//! mail-gateway routing, `message_new`, the post-message hook and the
//! notification/rendering helpers.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::mail::{email_re_findall, email_split, generate_tracking_message_id};

use super::helpers::{
    call_recs, call_value, format_amount_env, format_date_with_code, ids_of_value, ids_value,
    is_invoice, is_sale_document,
};

method! {
    /// `_mailing_get_default_domain(self, mailing)` (account_move.py:8039):
    /// the default domain the mailing wizard targets.
    pub async fn _mailing_get_default_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _mailing = p.opt::<Value>("mailing")?;
        p.done()?;
        Ok(Ret::Value(v!(["&", v!(["move_type", "=", "out_invoice"]), v!(["state", "=", "posted"])])))
    }
}

method! {
    /// `_routing_check_route(self, message, message_dict, route, raise_exception=True)`
    /// — `@api.model` (account_move.py:8042): don't create the move when the
    /// route targets account.move without any attachment; bounce instead.
    pub async fn _routing_check_route(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message = p.get("message", Value::Null)?;
        let message_dict_value = p.get("message_dict", Value::Null)?;
        let route = p.get("route", Value::Null)?;
        let raise_exception: bool = p.get("raise_exception", true)?;
        let _ = raise_exception; // passed through to super() with the original kwargs
        p.done()?;
        let message_dict = message_dict_value
            .as_object()
            .ok_or_else(|| OdooError::internal("message_dict must be a dict"))?;
        let route_parts = route
            .as_slice()
            .ok_or_else(|| OdooError::internal("route must be a tuple (model, thread_id, custom_values, author_id, record)"))?
            .to_vec();

        // route[0] == 'account.move' and len(message_dict['attachments']) < 1
        let is_account_move = route_parts
            .first()
            .map(|value| value.py_eq(&v!("account.move")))
            .unwrap_or(false);
        let attachments = message_dict
            .get("attachments")
            .ok_or_else(|| OdooError::internal("KeyError: 'attachments'"))?
            .as_slice()
            .map(<[Value]>::to_vec)
            .unwrap_or_default();
        if is_account_move && attachments.len() < 1 {
            // Don't create the move if no attachment.
            let route_custom_values = route_parts
                .get(2)
                .and_then(Value::as_object)
                .ok_or_else(|| OdooError::internal("route[2] must be a dict"))?;
            // company_id = route[2].get('company_id', self.env.company.id)
            let company_id = match route_custom_values.get("company_id") {
                Some(value) => value.clone(),
                None => {
                    Value::Int(recs.env().company().await?.id()?.as_i64().unwrap_or(0))
                }
            };
            // if not isinstance(company_id, int): raise ValueError(...)
            let company_id = company_id.as_i64().ok_or_else(|| {
                let record = route_parts.get(4).map(Value::to_string).unwrap_or_default();
                OdooError::internal(format!(
                    "Default value for 'company_id' for {record} is not an integer"
                ))
            })?;
            let search_domain =
                Value::Array(vec![Value::Array(vec![v!("id"), v!("="), Value::Int(company_id)])]);
            let journal_alias_company =
                recs.model("res.company").search(&search_domain, 0, None, None).await?;
            let env_company = recs.env().company().await?;
            let company_email = env_company.get("email").await?;
            let company_name = env_company.get("name").await?;
            // journal_alias_company.email or self.env.company.email
            let alias_email = journal_alias_company.get("email").await?;
            let reply_to_journal_company = if alias_email.is_truthy() {
                alias_email.clone()
            } else {
                company_email.clone()
            };
            let alias_company_name = journal_alias_company.get("name").await?;
            let body = call_value(
                recs
                    .model("ir.qweb")
                    .call(
                        "_render",
                        &[v!("account.email_template_mail_gateway_failed")],
                        &vals! {"values": vals! {
                            "company_email": if alias_email.is_truthy() { alias_email } else { company_email },
                            "company_name": if alias_company_name.is_truthy() { alias_company_name } else { company_name },
                        }},
                    )
                    .await?,
            )
            .to_string();
            // references = f'{message_dict["message_id"]}
            //                {generate_tracking_message_id("loop-detection-bounce-email")}'
            let message_id = message_dict
                .get("message_id")
                .ok_or_else(|| OdooError::internal("KeyError: 'message_id'"))?
                .to_string();
            let references =
                format!("{message_id} {}", generate_tracking_message_id("loop-detection-bounce-email"));
            let bounce_from = message_dict
                .get("from")
                .ok_or_else(|| OdooError::internal("KeyError: 'from'"))?
                .clone();
            recs
                .with_company(&journal_alias_company)
                .await?
                .call(
                    "_routing_create_bounce_email",
                    &[bounce_from, Value::from(body), message],
                    &vals! {"references": references, "reply_to": reply_to_journal_company},
                )
                .await?;
            return Ok(Ret::Value(Value::Tuple(Vec::new())));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `message_new(self, msg_dict, custom_values=None)` — `@api.model`
    /// (account_move.py:8063) — EXTENDS mail mail.thread: add custom
    /// behavior when receiving a new invoice through the mail's gateway.
    pub async fn message_new(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let msg_dict_value = p.get("msg_dict", Value::Null)?;
        let custom_values_value = p.opt::<Value>("custom_values")?;
        p.done()?;
        // custom_values = custom_values or {}
        let custom_values = match custom_values_value {
            Some(value) if value.is_truthy() => Object::from_value(&value)?,
            _ => Object::new(),
        };
        // Add custom behavior when receiving a new invoice through the mail's
        // gateway.
        let move_type = custom_values.get("move_type").cloned().unwrap_or(v!("entry"));
        if !(move_type.py_eq(&v!("out_invoice"))
            || move_type.py_eq(&v!("in_invoice"))
            || move_type.py_eq(&v!("entry")))
        {
            return cx.call_super(
                recs,
                &[msg_dict_value],
                &vals! {"custom_values": Value::Object(custom_values)},
            )
            .await;
        }

        let recs = recs.with_context(vals! {"skip_is_manually_modified": true});

        let company = match custom_values.get("company_id") {
            Some(company_id) if company_id.is_truthy() => {
                recs.model("res.company").browse(ids_of_value(company_id))
            }
            _ => recs.env().company().await?,
        };

        // Search for partner that sent the mail.
        let from_value = msg_dict_value
            .as_object()
            .and_then(|object| object.get("from"))
            .cloned()
            .unwrap_or(v!(""));
        let from_mail_addresses = email_split(&from_value.to_string());
        let partners = partner_find_from_emails_single(&recs).await?;
        // if we are in the case when an internal user forwarded the mail manually
        // search for partners in mail's body
        let body_value = msg_dict_value
            .as_object()
            .and_then(|object| object.get("body"))
            .cloned()
            .unwrap_or(v!(""));
        let body_mail_addresses: Vec<String> = {
            let mut addresses = email_re_findall(&body_value.to_string());
            addresses.sort();
            addresses.dedup();
            addresses
        };
        let mut partners = partners;
        if !partners.is_empty() && !body_mail_addresses.is_empty() {
            // is_internal_partner(partners[0]) — Python raises IndexError on
            // an empty recordset, guarded here by the emptiness check
            let first_partner = partners.at(0)?;
            if is_internal_partner(&company, &first_partner).await? {
                // Search for partners in the mail's body.
                partners = partner_find_from_emails_single(&recs).await?;
            }
        }

        // Never return an internal partner
        let company_for_filter = company.clone();
        partners = partners
            .filtered(|partner| {
                let company_clone = company_for_filter.clone();
                Box::pin(async move { Ok(!is_internal_partner(&company_clone, partner).await?) })
            })
            .await?;

        // Little hack: Inject the mail's subject in the body. The port
        // mutates its own copy of the dict (a `Value` argument cannot be
        // mutated in place).
        let mut msg_dict = msg_dict_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("msg_dict must be a dict"))?;
        let subject = msg_dict.get("subject").cloned().unwrap_or(Value::Null);
        let body = msg_dict.get("body").cloned().unwrap_or(Value::Null);
        if subject.is_truthy() && body.is_truthy() {
            // Markup('<div><div><h3>%s</h3></div>%s</div>') % (subject, body)
            let injected = format!(
                "<div><div><h3>{}</h3></div>{}</div>",
                odoo_tools::misc::html_escape(&subject),
                odoo_tools::misc::html_escape(&body),
            );
            msg_dict.insert("body".to_string(), Value::from(injected));
        }

        // Create the invoice.
        let mut values = Object::new();
        values.insert("name".to_string(), v!("/")); // we have to give the name otherwise it will be set to the mail's subject
        let source_email = from_mail_addresses.first().ok_or_else(|| {
            OdooError::internal("IndexError: list index out of range")
        })?;
        values.insert("invoice_source_email".to_string(), Value::from(source_email.clone()));
        let partner_id = if partners.is_empty() {
            Value::Bool(false)
        } else {
            partners.ids()[0].to_value()
        };
        values.insert("partner_id".to_string(), partner_id);
        let move_ctx = recs.with_context(vals! {
            "from_alias": true,
            "default_move_type": move_type,
            "default_journal_id": custom_values.get("journal_id").cloned().unwrap_or(Value::Null),
            "default_company_id": match company.id()? {
                Id::Db(id) => Value::Int(id),
                Id::New(_) => Value::Null,
            },
        });
        let move_ = cx
            .call_super(&move_ctx, &[Value::Object(msg_dict)], &vals! {"custom_values": values})
            .await?;
        let Ret::Records(move_) = move_ else {
            return Err(OdooError::internal("message_new() did not return a recordset"));
        };
        // because the name is given, we need to recompute in case it is the
        // first invoice of the journal
        move_.call("_compute_name", &[], &Object::new()).await?;

        Ok(Ret::Records(move_))
    }
}

/// `_partner_find_from_emails_single(partners_from, filter_found=..., no_create=True)`
/// (mail.thread, unit mail-*): the `filter_found` predicate of this caller is
/// a Rust closure, which cannot travel through a dynamic call (contract §13).
async fn partner_find_from_emails_single(_recs: &Records) -> OdooResult<Records> {
    todo!(
        "TODO(port): account_move.py:8087 uses mail.thread._partner_find_from_emails_single \
         with a filter_found callable (unit mail-*, contract §13)"
    );
}

/// The `is_internal_partner(partner)` helper of `message_new`
/// (account_move.py:8075): whether the partner is an internal one.
async fn is_internal_partner(company: &Records, partner: &Records) -> OdooResult<bool> {
    let parent = partner.recs("parent_id").await?;
    let partner_and_parent = partner.union_one(&parent)?;
    // company.partner_id in (partner | partner.parent_id)
    let company_partner = company.recs("partner_id").await?;
    let in_company = if partner_and_parent.is_empty() {
        false
    } else {
        partner_and_parent.contains(&company_partner)?
    };
    if in_company {
        return Ok(true);
    }
    // (partner.user_ids and all(user._is_internal() for user in partner.user_ids))
    let user_ids = partner.recs("user_ids").await?;
    if user_ids.is_empty() {
        return Ok(false);
    }
    for user in user_ids.iter() {
        let is_internal = call_value(user.call("_is_internal", &[], &Object::new()).await?);
        if !is_internal.is_truthy() {
            return Ok(false);
        }
    }
    Ok(true)
}

method! {
    /// `_attachment_fields_to_clear(self)` (account_move.py:8118) — EXTENDS
    /// mail mail.thread.main.attachment.
    pub async fn _attachment_fields_to_clear(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(base) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal(
                "_attachment_fields_to_clear() did not return a value",
            ));
        };
        let mut fields = base.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        fields.push(v!("message_main_attachment_id"));
        Ok(Ret::Value(Value::from_vec(fields)))
    }
}

method! {
    /// `_message_post_after_hook(self, new_message)` (account_move.py:8121) —
    /// EXTENDS mail mail.thread: process the attachments of a new
    /// mail.message. The `new_message` recordset travels as its ids (contract
    /// §14), and the file-data dicts stay opaque (the shapes of
    /// `_to_files_data` and friends are defined by the
    /// account.document.import.mixin port, unit
    /// account-mdl-account_document_import_mixin).
    pub async fn _message_post_after_hook(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let new_message_value = p.get("new_message", Value::Null)?;
        p.done()?;
        let new_message = recs.model("mail.message").browse(ids_of_value(&new_message_value));

        let attachments = new_message.recs("attachment_ids").await?;
        let message_type = new_message.get("message_type").await?;
        let is_email_or_comment =
            message_type.py_eq(&v!("email")) || message_type.py_eq(&v!("comment"));
        let disable_attachment_import = recs
            .env()
            .context()
            .get("disable_attachment_import")
            .is_some_and(Value::is_truthy);
        if attachments.is_empty() || !is_email_or_comment || disable_attachment_import {
            // No attachments, or the message was created in application code,
            // so don't do anything.
            return cx.call_super(recs, args, kwargs).await;
        }

        // files_data = self._to_files_data(attachments)
        let mut files_data = call_value(
            recs.call("_to_files_data", &[ids_value(&attachments)], &Object::new()).await?,
        )
        .as_slice()
        .map(<[Value]>::to_vec)
        .unwrap_or_default();

        // Extract embedded files. Note that `_unwrap_attachments` may create
        // ir.attachment records - for example see l10n_{es,it}_edi, so to
        // retrieve those attachments you should use the `_from_files_data`
        // method.
        let unwrapped = call_value(
            recs.call("_unwrap_attachments", &[Value::from_vec(files_data.clone())], &Object::new()).await?,
        );
        files_data.extend(unwrapped.as_slice().map(<[Value]>::to_vec).unwrap_or_default());

        // Dispatch the attachments into groups, and create a new invoice for
        // each group beyond the first.
        let mut valid_files_data: Vec<Value> = Vec::new();
        let mut extra_files_data: Vec<Value> = Vec::new();
        let is_email = message_type.py_eq(&v!("email"));
        for file_data in &files_data {
            let attachment = file_data
                .as_object()
                .and_then(|object| object.get("attachment"))
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'attachment'"))?;
            let should_attach = call_value(
                recs
                    .with_context(vals! {"from_email": is_email})
                    .call("_should_attach_to_record", &[attachment], &Object::new())
                    .await?,
            )
            .is_truthy();
            let xml_tree = file_data
                .as_object()
                .and_then(|object| object.get("xml_tree"))
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'xml_tree'"))?;
            if should_attach || !xml_tree.is_null() {
                valid_files_data.push(file_data.clone());
            } else {
                extra_files_data.push(file_data.clone());
            }
        }

        if recs.env().context().get("from_alias").is_some_and(Value::is_truthy) {
            // This is a newly-created invoice from a mail alias.
            let groups_value = call_value(
                recs
                    .call(
                        "_group_files_data_into_groups_of_mixed_types",
                        &[Value::from_vec(valid_files_data.clone())],
                        &Object::new(),
                    )
                    .await?,
            );
            // file_data_groups = ... or [[]]
            let file_data_groups = groups_value
                .as_slice()
                .map(<[Value]>::to_vec)
                .filter(|groups| !groups.is_empty())
                .unwrap_or_else(|| vec![Value::Array(Vec::new())]);
            let mut invoices = recs.clone();
            if file_data_groups.len() > 1 {
                let copy_data = recs.copy_data(None).await?;
                // create_vals = (len(file_data_groups) - 1) * self.copy_data()
                let mut create_vals: Vec<Object> = Vec::new();
                for _ in 0..(file_data_groups.len() - 1) {
                    for vals in &copy_data {
                        create_vals.push(vals.clone().unwrap_or_default());
                    }
                }
                let created = recs
                    .with_context(vals! {"skip_is_manually_modified": true})
                    .create(create_vals)
                    .await?;
                invoices = invoices.union_one(&created)?;
            }

            let mut res: Option<Ret> = None;
            for (invoice, file_data_group) in invoices.iter().zip(file_data_groups.iter()) {
                let attachment_records = call_recs(
                    recs.call("_from_files_data", &[file_data_group.clone()], &Object::new()).await?,
                    &recs.model("ir.attachment"),
                );
                if invoice == *recs {
                    let extra_attachment_records = call_recs(
                        recs
                            .call("_from_files_data", &[Value::from_vec(extra_files_data.clone())], &Object::new())
                            .await?,
                        &recs.model("ir.attachment"),
                    );
                    let attachment_records = attachment_records.union_one(&extra_attachment_records)?;
                    // new_message.attachment_ids = [Command.set(attachment_records.ids)]
                    new_message
                        .set(
                            "attachment_ids",
                            Value::from_vec([set_command(&attachment_records)?]),
                        )
                        .await?;
                    res = Some(
                        cx.call_super(
                            &recs.with_context(vals! {"no_document": true}),
                            &[ids_value(&new_message)],
                            &Object::new(),
                        )
                        .await?,
                    );
                } else {
                    let mut sub_message_vals = Object::new();
                    sub_message_vals.insert("res_id".to_string(), invoice.id()?.to_value());
                    sub_message_vals.insert(
                        "attachment_ids".to_string(),
                        Value::from_vec([set_command(&attachment_records)?]),
                    );
                    let sub_new_message = new_message.copy(Some(sub_message_vals)).await?;
                    cx.call_super(
                        &invoice.with_context(vals! {"no_document": true}),
                        &[ids_value(&sub_new_message)],
                        &Object::new(),
                    )
                    .await?;
                }
                invoice
                    .call(
                        "_fix_attachments_on_record_from_files_data",
                        &[file_data_group.clone(), Value::from_vec(extra_files_data.clone())],
                        &Object::new(),
                    )
                    .await?;
            }

            for (invoice, file_data_group) in invoices.iter().zip(file_data_groups.iter()) {
                if file_data_group.as_slice().is_some_and(|group| !group.is_empty()) {
                    invoice
                        .call(
                            "_extend_with_attachments",
                            &[file_data_group.clone()],
                            &vals! {"new": true},
                        )
                        .await?;
                }
            }

            return res.ok_or_else(|| {
                OdooError::internal("UnboundLocalError: local variable 'res' referenced before assignment")
            });
        }

        // This is an existing invoice on which a message was posted either by
        // e-mail or via the webclient.
        let attachment_records = call_recs(
            recs
                .call("_from_files_data", &[Value::from_vec(files_data.clone())], &Object::new())
                .await?,
            &recs.model("ir.attachment"),
        );
        recs
            .call(
                "_fix_attachments_on_record_from_files_data",
                &[Value::from_vec(valid_files_data), Value::from_vec(extra_files_data)],
                &Object::new(),
            )
            .await?;
        // Only trigger decoding if the message was sent by an active
        // internal user (note OdooBot is always inactive).
        let env_user = recs.env().user();
        let user_is_internal = env_user.get("active").await?.is_truthy()
            && call_value(env_user.call("_is_internal", &[], &Object::new()).await?).is_truthy();
        if user_is_internal {
            recs
                .call("_extend_with_attachments", &[Value::from_vec(files_data)], &Object::new())
                .await?;
        }

        new_message
            .set("attachment_ids", Value::from_vec([set_command(&attachment_records)?]))
            .await?;
        cx.call_super(recs, &[ids_value(&new_message)], &Object::new()).await
    }
}

/// `[Command.set(ids)]`: the command triple the `attachment_ids` writes carry.
fn set_command(attachment_records: &Records) -> OdooResult<Value> {
    Ok(Value::Tuple(vec![
        Value::Int(odoo::value::Command::Set.code()),
        Value::Int(0),
        Value::from_vec(attachment_records.int_ids()?),
    ]))
}

method! {
    /// `_creation_subtype(self)` (account_move.py:8194) — EXTENDS mail
    /// mail.thread: the subtype of the creation message.
    pub async fn _creation_subtype(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let move_type = recs.get("move_type").await?;
        if move_type.py_eq(&v!("out_invoice")) || move_type.py_eq(&v!("out_receipt")) {
            return Ok(Ret::Records(
                recs.env()
                    .ref_("account.mt_invoice_created", true)
                    .await?
                    .ok_or_else(|| OdooError::internal("No record found for unique ID 'account.mt_invoice_created'"))?,
            ));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_track_log_get_default_subtype(self, track_init_values)`
    /// (account_move.py:8201) — EXTENDS mail mail.thread: the subtype of the
    /// tracking message.
    pub async fn _track_log_get_default_subtype(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let track_init_values = p.get("track_init_values", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let init_values = track_init_values
            .as_object()
            .ok_or_else(|| OdooError::internal("track_init_values must be a dict"))?;

        if init_values.contains_key("payment_state")
            && recs.get("payment_state").await?.py_eq(&v!("paid"))
            && is_invoice(recs, true).await?
        {
            return Ok(Ret::Records(
                recs.env()
                    .ref_("account.mt_invoice_paid", true)
                    .await?
                    .ok_or_else(|| OdooError::internal("No record found for unique ID 'account.mt_invoice_paid'"))?,
            ));
        }
        if init_values.contains_key("state")
            && recs.get("state").await?.py_eq(&v!("posted"))
            && is_invoice(recs, true).await?
            && is_sale_document(recs, true).await?
        {
            return Ok(Ret::Records(
                recs.env()
                    .ref_("account.mt_invoice_validated", true)
                    .await?
                    .ok_or_else(|| {
                        OdooError::internal("No record found for unique ID 'account.mt_invoice_validated'")
                    })?,
            ));
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_creation_message(self)` (account_move.py:8211) — EXTENDS mail
    /// mail.thread: the message logged when the record is created.
    pub async fn _creation_message(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if !is_invoice(recs, true).await? {
            return cx.call_super(recs, args, kwargs).await;
        }
        let message = match recs.get("move_type").await?.to_string().as_str() {
            "out_invoice" => "",
            "out_refund" => "Credit Note Created",
            "in_invoice" => "Vendor Bill Created",
            "in_refund" => "Refund Created",
            "out_receipt" => "Sales Receipt Created",
            "in_receipt" => "Purchase Receipt Created",
            other => {
                return Err(OdooError::internal(format!("KeyError: {other:?}")));
            }
        };
        Ok(Ret::Value(Value::from(message)))
    }
}

method! {
    /// `_notify_by_email_prepare_rendering_context(self, message, model_description=False,
    /// force_email_company=False, force_email_lang=False, force_record_name=False,
    /// force_header=False, force_footer=False)` (account_move.py:8224) —
    /// EXTENDS mail mail.thread. The Python reads `record` back from the
    /// render context; it is `self`, so the port uses the recordset directly.
    pub async fn _notify_by_email_prepare_rendering_context(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _message = p.opt::<Value>("message")?;
        let _model_description = p.opt::<Value>("model_description")?;
        let _force_email_company = p.opt::<Value>("force_email_company")?;
        let _force_email_lang = p.opt::<Value>("force_email_lang")?;
        let _force_record_name = p.opt::<Value>("force_record_name")?;
        let _force_header = p.opt::<Value>("force_header")?;
        let _force_footer = p.opt::<Value>("force_footer")?;
        p.done()?;

        let render_context = cx.call_super(recs, args, kwargs).await?;
        let Ret::Value(render_context) = render_context else {
            return Err(OdooError::internal(
                "_notify_by_email_prepare_rendering_context() did not return a dict",
            ));
        };
        let mut render_context = render_context
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(
                "_notify_by_email_prepare_rendering_context() must return a dict",
            ))?;

        // record = render_context['record'] — the record is `self`
        let record = recs;
        let partner_name = record.recs("partner_id").await?.get("name").await?;
        let display_name = record.get("display_name").await?;
        let mut subtitles: Vec<Value> = Vec::new();
        if partner_name.is_truthy() {
            subtitles.push(Value::from(format!(
                "{} - {}",
                display_name.to_string(),
                partner_name.to_string()
            )));
        } else {
            subtitles.push(display_name);
        }
        if is_invoice(recs, true).await? {
            // Only show the amount in emails for non-miscellaneous moves. It
            // might confuse recipients otherwise.
            let lang_code = render_context
                .get("lang")
                .and_then(Value::as_str)
                .map(str::to_string);
            let invoice_date_due = recs.get("invoice_date_due").await?;
            let payment_state = recs.get("payment_state").await?;
            let amount_total = recs.get("amount_total").await?.to_f64().unwrap_or(0.0);
            let amount = if amount_total != 0.0 {
                amount_total
            } else {
                recs.get("tax_totals")
                    .await?
                    .as_object()
                    .and_then(|object| object.get("total_amount_currency"))
                    .and_then(Value::to_f64)
                    .unwrap_or(0.0)
            };
            let currency = recs.recs("currency_id").await?;
            let formatted_amount =
                format_amount_env(recs, amount, &currency, lang_code.as_deref()).await?;
            if invoice_date_due.is_truthy()
                && !(payment_state.py_eq(&v!("in_payment")) || payment_state.py_eq(&v!("paid")))
            {
                let formatted_date = format_date_with_code(recs, &invoice_date_due, lang_code.as_deref()).await?;
                subtitles.push(Value::from(format!(
                    "{} due\u{00A0}{}",
                    formatted_amount, formatted_date
                )));
            } else {
                subtitles.push(Value::from(formatted_amount));
            }
        }
        render_context.insert("subtitles".to_string(), Value::from_vec(subtitles));
        Ok(Ret::Value(Value::Object(render_context)))
    }
}

method! {
    /// `_get_mail_thread_data_attachments(self)` (account_move.py:8250) —
    /// EXTENDS mail mail.thread: the attachments shown in the chatter.
    pub async fn _get_mail_thread_data_attachments(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let res = call_recs(
            cx.call_super(recs, args, kwargs).await?,
            &recs.model("ir.attachment"),
        );
        // else, attachments with 'res_field' get excluded
        let extra_attachments = call_recs(
            recs
                .model("account.move.send")
                .call("_get_invoice_extra_attachments", &[ids_value(recs)], &Object::new())
                .await?,
            &recs.model("ir.attachment"),
        );
        Ok(Ret::Records(res.union_one(&extra_attachments)?))
    }
}

method! {
    /// `_get_lang(self)` (account_move.py:8255) — EXTENDS mail mail.thread:
    /// the language of the invoice partner.
    pub async fn _get_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // self.partner_id.lang or self.commercial_partner_id.lang
        let partner_lang = recs.recs("partner_id").await?.get("lang").await?;
        if partner_lang.is_truthy() {
            return Ok(Ret::Value(partner_lang));
        }
        Ok(Ret::Value(recs.recs("commercial_partner_id").await?.get("lang").await?))
    }
}
