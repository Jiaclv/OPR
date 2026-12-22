//! The "DEFAULTS", "COMPUTE METHODS", "CONSTRAINS" and "HELPERS" sections of
//! `odoo/addons/account/wizard/account_move_send_wizard.py` (lines 90-349).

use odoo::prelude::*;
use odoo_orm::fields::{FieldArgs, SelectionSpec};
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{
    call_recs, call_value, concat_seq, get_lang, ids_list_value_of, m2o_id_value, move_data_key,
    or_empty_object, or_empty_seq, rec_ids_value, req_key, ret_object,
};

// ---------------------------------------------------------------------------
// DEFAULTS
// ---------------------------------------------------------------------------

method! {
    /// `default_get(self, fields)` (account_move_send_wizard.py:95),
    /// `@api.model` — extends 'base': add the active move to the defaults.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.opt("fields")?
            .ok_or_else(|| OdooError::internal("default_get() missing 1 required positional argument: 'fields'"))?;
        p.done()?;
        let mut results = ret_object(cx.call_super(recs, args, kwargs).await?, "default_get")?;
        if fields.iter().any(|name| name == "move_id") && !results.contains_key("move_id") {
            // `self.env.context.get('active_ids', [])[0]`
            let active_ids = recs.env().context().get("active_ids").cloned().unwrap_or_else(|| v!([]));
            let move_id = active_ids
                .idx(0)
                .cloned()
                .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
            results.insert("move_id".to_string(), move_id);
        }
        Ok(Ret::Value(Value::Object(results)))
    }
}

// ---------------------------------------------------------------------------
// COMPUTE METHODS
// ---------------------------------------------------------------------------

method! {
    /// `_compute_alerts(self)` (account_move_send_wizard.py:108),
    /// `@api.depends('sending_methods', 'extra_edis', 'mail_partner_ids')`.
    pub async fn _compute_alerts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let mv = wizard.recs("move_id").await?;
            // Python keys `move_data` by recordsets; the port keys it by the
            // move id (see `move_data_key`) and carries `mail_partner_ids` as
            // ids, the shapes a dynamic call can transport.
            let move_data = {
                let mut settings = Object::new();
                settings.insert("sending_methods".to_string(), or_empty_object(&wizard.get("sending_methods").await?));
                settings.insert("invoice_edi_format".to_string(), wizard.get("invoice_edi_format").await?);
                settings.insert("extra_edis".to_string(), or_empty_object(&wizard.get("extra_edis").await?));
                settings.insert("mail_partner_ids".to_string(), rec_ids_value(&wizard.recs("mail_partner_ids").await?)?);
                let mut move_data = Object::new();
                move_data.insert(move_data_key(&mv)?, Value::Object(settings));
                Value::Object(move_data)
            };
            let alerts = call_value(recs.call("_get_alerts", &[rec_ids_value(&mv)?, move_data], &Object::new()).await?);
            wizard.set("alerts", alerts).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sending_methods(self)` (account_move_send_wizard.py:121),
    /// `@api.depends('sending_method_checkboxes')`.
    pub async fn _compute_sending_methods(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let selected = call_value(
                recs.call("_get_selected_checkboxes", &[wizard.get("sending_method_checkboxes").await?], &Object::new())
                    .await?,
            );
            wizard.set("sending_methods", selected).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_sending_methods(self)` (account_move_send_wizard.py:125).
    pub async fn _inverse_sending_methods(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            // Python: `{method_key: {'checked': True} for method_key in
            // wizard.sending_methods or {}}` — a truthy dict is iterated by
            // keys, a list by items.
            let sending_methods = or_empty_object(&wizard.get("sending_methods").await?);
            let method_keys: Vec<Value> = match &sending_methods {
                Value::Object(object) => object.keys().map(|key| Value::from(key.as_str())).collect(),
                other => other.as_slice().unwrap_or(&[]).to_vec(),
            };
            let mut checkboxes = Object::new();
            for method_key in method_keys {
                checkboxes.insert(method_key.to_string(), v!({"checked": true}));
            }
            wizard.set("sending_method_checkboxes", Value::Object(checkboxes)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sending_method_checkboxes(self)` (account_move_send_wizard.py:130),
    /// `@api.depends('move_id')`: select one applicable sending method given
    /// the following priority 1. preferred method set on partner, 2. email.
    pub async fn _compute_sending_method_checkboxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self.env['ir.model.fields'].get_field_selection('res.partner', 'invoice_sending_method')`
        let selection = call_value(
            recs.model("ir.model.fields")
                .call("get_field_selection", &[v!("res.partner"), v!("invoice_sending_method")], &Object::new())
                .await?,
        );
        // We never want to display the manual method.
        let methods: Vec<(String, String)> = selection
            .as_slice()
            .unwrap_or(&[])
            .iter()
            .filter_map(|pair| {
                let pair = pair.as_slice()?;
                let method_key = pair.first()?.to_string();
                if method_key == "manual" {
                    return None;
                }
                Some((method_key, pair.get(1)?.to_string()))
            })
            .collect();
        for wizard in recs.iter() {
            let move_ids = rec_ids_value(&wizard.recs("move_id").await?)?;
            let preferred = call_value(recs.call("_get_default_sending_methods", &[move_ids.clone()], &Object::new()).await?);
            let mut checkboxes = Object::new();
            for (method_key, method_label) in &methods {
                // `if self._is_applicable_to_company(method_key, wizard.company_id)`
                let company_ids = rec_ids_value(&wizard.recs("company_id").await?)?;
                let applicable = call_value(
                    recs.call("_is_applicable_to_company", &[Value::from(method_key.as_str()), company_ids], &Object::new())
                        .await?,
                );
                if !applicable.is_truthy() {
                    continue;
                }
                // `method_key in preferred_methods and (method_key == 'email' or
                //  self._is_applicable_to_move(method_key, wizard.move_id,
                //  **self._get_default_sending_settings(wizard.move_id)))` — the
                // email method is always ok in single mode since the email can
                // be added if it's missing
                let preferred_match = preferred
                    .as_slice()
                    .unwrap_or(&[])
                    .iter()
                    .any(|method| method.py_eq(&Value::from(method_key.as_str())));
                let checked = preferred_match
                    && (method_key == "email" || {
                        let settings = ret_object(
                            recs.call("_get_default_sending_settings", &[move_ids.clone()], &Object::new()).await?,
                            "_get_default_sending_settings",
                        )?;
                        call_value(recs.call("_is_applicable_to_move", &[Value::from(method_key.as_str()), move_ids.clone()], &settings).await?)
                            .is_truthy()
                    });
                checkboxes.insert(method_key.clone(), v!({"checked": checked, "label": method_label.as_str()}));
            }
            wizard.set("sending_method_checkboxes", Value::Object(checkboxes)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_attachments_widget(self)` (account_move_send_wizard.py:155),
    /// `@api.depends('invoice_edi_format', 'extra_edis')`.
    pub async fn _compute_display_attachments_widget(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            // `(wizard.sending_methods or []) + (wizard.extra_edis or [])`
            let sending_methods = concat_seq(
                &or_empty_seq(&wizard.get("sending_methods").await?),
                &or_empty_seq(&wizard.get("extra_edis").await?),
            );
            let kwargs = vals! {
                "edi_format": wizard.get("invoice_edi_format").await?,
                "sending_methods": sending_methods,
            };
            let display = call_value(wizard.call("_display_attachments_widget", &[], &kwargs).await?);
            wizard.set("display_attachments_widget", Value::Bool(display.is_truthy())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_extra_edis(self)` (account_move_send_wizard.py:163),
    /// `@api.depends('extra_edi_checkboxes')`.
    pub async fn _compute_extra_edis(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let selected = call_value(
                recs.call("_get_selected_checkboxes", &[wizard.get("extra_edi_checkboxes").await?], &Object::new())
                    .await?,
            );
            wizard.set("extra_edis", selected).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_extra_edis(self)` (account_move_send_wizard.py:167).
    pub async fn _inverse_extra_edis(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            // Python: `{method_key: {'checked': True} for method_key in
            // wizard.extra_edis or {}}` — a truthy dict is iterated by keys, a
            // list by items.
            let extra_edis = or_empty_object(&wizard.get("extra_edis").await?);
            let edi_keys: Vec<Value> = match &extra_edis {
                Value::Object(object) => object.keys().map(|key| Value::from(key.as_str())).collect(),
                other => other.as_slice().unwrap_or(&[]).to_vec(),
            };
            let mut checkboxes = Object::new();
            for edi_key in edi_keys {
                checkboxes.insert(edi_key.to_string(), v!({"checked": true}));
            }
            wizard.set("extra_edi_checkboxes", Value::Object(checkboxes)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_extra_edi_checkboxes(self)` (account_move_send_wizard.py:172),
    /// `@api.depends('move_id')`.
    pub async fn _compute_extra_edi_checkboxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let all_extra_edis = ret_object(recs.call("_get_all_extra_edis", &[], &Object::new()).await?, "_get_all_extra_edis")?;
        for wizard in recs.iter() {
            let move_ids = rec_ids_value(&wizard.recs("move_id").await?)?;
            let default_extra_edis = call_value(recs.call("_get_default_extra_edis", &[move_ids.clone()], &Object::new()).await?);
            let mut checkboxes = Object::new();
            for (edi_key, edi_vals) in &all_extra_edis {
                // Python: `edi_vals['is_applicable'](wizard.move_id)` — the
                // port carries the callable as the name of the method to call
                // (a `Value` cannot carry a closure; the `account.move.send`
                // unit documents the convention).
                let is_applicable = edi_vals
                    .get("is_applicable")
                    .and_then(Value::as_str)
                    .ok_or_else(|| OdooError::internal(format!("_get_all_extra_edis: {edi_key:?} carries no 'is_applicable' method name")))?;
                if !call_value(recs.call(is_applicable, &[move_ids.clone()], &Object::new()).await?).is_truthy() {
                    continue;
                }
                let checked = default_extra_edis
                    .as_slice()
                    .unwrap_or(&[])
                    .iter()
                    .any(|edi| edi.py_eq(&Value::from(edi_key.as_str())));
                checkboxes.insert(
                    edi_key.clone(),
                    v!({
                        "checked": checked,
                        "label": req_key(edi_vals, "label")?.clone(),
                        "help": edi_vals.get("help").cloned().unwrap_or(Value::Null),
                    }),
                );
            }
            wizard.set("extra_edi_checkboxes", Value::Object(checkboxes)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_invoice_edi_format(self)` (account_move_send_wizard.py:182),
    /// `@api.depends('move_id', 'sending_methods')`.
    pub async fn _compute_invoice_edi_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let move_ids = rec_ids_value(&wizard.recs("move_id").await?)?;
            let kwargs = vals! {"sending_methods": or_empty_object(&wizard.get("sending_methods").await?)};
            let edi_format = call_value(recs.call("_get_default_invoice_edi_format", &[move_ids], &kwargs).await?);
            wizard.set("invoice_edi_format", edi_format).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_pdf_report_id(self)` (account_move_send_wizard.py:187),
    /// `@api.depends('move_id')`.
    pub async fn _compute_pdf_report_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let move_ids = rec_ids_value(&wizard.recs("move_id").await?)?;
            let default_report = call_recs(
                recs.call("_get_default_pdf_report_id", &[move_ids], &Object::new()).await?,
                &recs.model("ir.actions.report"),
            );
            wizard.set("pdf_report_id", m2o_id_value(&default_report)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_available_pdf_report_ids(self)` (account_move_send_wizard.py:192),
    /// `@api.depends('move_id')`.
    pub async fn _compute_available_pdf_report_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `available_reports = self.move_id._get_available_action_reports()`
        // — read once, like Python, before the loop
        let available_reports = call_recs(
            recs.recs("move_id").await?.call("_get_available_action_reports", &[], &Object::new()).await?,
            &recs.model("ir.actions.report"),
        );
        let available_ids = rec_ids_value(&available_reports)?;
        for wizard in recs.iter() {
            wizard.set("available_pdf_report_ids", available_ids.clone()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_pdf_report_id(self)` (account_move_send_wizard.py:198),
    /// `@api.depends('move_id')`: show PDF template selection if there are
    /// more than 1 template available for invoices.
    pub async fn _compute_display_pdf_report_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let more_than_one = wizard.recs("available_pdf_report_ids").await?.len() > 1;
            let has_move_template = !wizard.recs("move_id").await?.recs("invoice_pdf_report_id").await?.is_empty();
            wizard.set("display_pdf_report_id", Value::Bool(more_than_one && !has_move_template)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_template_id(self)` (account_move_send_wizard.py:204),
    /// `@api.depends('move_id')`.
    pub async fn _compute_template_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let move_ids = rec_ids_value(&wizard.recs("move_id").await?)?;
            let template = call_recs(
                recs.call("_get_default_mail_template_id", &[move_ids], &Object::new()).await?,
                &recs.model("mail.template"),
            );
            wizard.set("template_id", m2o_id_value(&template)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_lang(self)` (account_move_send_wizard.py:209),
    /// `@api.depends('template_id')` — override 'mail.composer.mixin'.
    pub async fn _compute_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let template = wizard.recs("template_id").await?;
            let lang = if template.is_empty() {
                Value::from(get_lang(recs).await?.code)
            } else {
                call_value(
                    recs.call(
                        "_get_default_mail_lang",
                        &[rec_ids_value(&wizard.recs("move_id").await?)?, rec_ids_value(&template)?],
                        &Object::new(),
                    )
                    .await?,
                )
            };
            wizard.set("lang", lang).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_mail_partners(self)` (account_move_send_wizard.py:215),
    /// `@api.depends('template_id', 'lang')`.
    pub async fn _compute_mail_partners(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            // Python: `commercial_partner if (commercial_partner :=
            // wizard.move_id.commercial_partner_id).email else None`
            let commercial_partner = wizard.recs("move_id").await?.recs("commercial_partner_id").await?;
            if commercial_partner.get("email").await?.is_truthy() {
                wizard.set("mail_partner_ids", rec_ids_value(&commercial_partner)?).await?;
            } else {
                // Python: None — the cache shape of an unset relational field
                wizard.set("mail_partner_ids", Value::Bool(false)).await?;
            }
            let template = wizard.recs("template_id").await?;
            if !template.is_empty() {
                let partners = call_recs(
                    recs.call(
                        "_get_default_mail_partner_ids",
                        &[
                            rec_ids_value(&wizard.recs("move_id").await?)?,
                            rec_ids_value(&template)?,
                            wizard.get("lang").await?,
                        ],
                        &Object::new(),
                    )
                    .await?,
                    &recs.model("res.partner"),
                );
                wizard.set("mail_partner_ids", rec_ids_value(&partners)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_subject(self)` (account_move_send_wizard.py:222),
    /// `@api.depends('template_id', 'lang')` — override 'mail.composer.mixin'.
    pub async fn _compute_subject(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            wizard.set("subject", Value::Null).await?; // Python: None
            let template = wizard.recs("template_id").await?;
            if !template.is_empty() {
                let subject = call_value(
                    recs.call(
                        "_get_default_mail_subject",
                        &[
                            rec_ids_value(&wizard.recs("move_id").await?)?,
                            rec_ids_value(&template)?,
                            wizard.get("lang").await?,
                        ],
                        &Object::new(),
                    )
                    .await?,
                );
                wizard.set("subject", subject).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_body(self)` (account_move_send_wizard.py:231),
    /// `@api.depends('template_id', 'lang')` — override 'mail.composer.mixin'.
    pub async fn _compute_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            wizard.set("body", Value::Null).await?; // Python: None
            let template = wizard.recs("template_id").await?;
            if !template.is_empty() {
                let body = call_value(
                    recs.call(
                        "_get_default_mail_body",
                        &[
                            rec_ids_value(&wizard.recs("move_id").await?)?,
                            rec_ids_value(&template)?,
                            wizard.get("lang").await?,
                        ],
                        &Object::new(),
                    )
                    .await?,
                );
                wizard.set("body", body).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_mail_attachments_widget(self)` (account_move_send_wizard.py:240),
    /// `@api.depends('template_id', 'invoice_edi_format', 'extra_edis', 'pdf_report_id')`.
    pub async fn _compute_mail_attachments_widget(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            // `[x for x in wizard.mail_attachments_widget or [] if x.get('manual')]`
            let current = or_empty_seq(&wizard.get("mail_attachments_widget").await?);
            let manual_attachments_data: Vec<Value> = current
                .as_slice()
                .unwrap_or(&[])
                .iter()
                .filter(|data| data.get("manual").map_or(false, Value::is_truthy))
                .cloned()
                .collect();
            // `wizard.with_context(sending_method=wizard.sending_methods or {})`
            let wizard = wizard.with_context(vals! {
                "sending_method": or_empty_object(&wizard.get("sending_methods").await?),
            });
            let widget = call_value(
                wizard
                    .call(
                        "_get_default_mail_attachments_widget",
                        &[
                            rec_ids_value(&wizard.recs("move_id").await?)?,
                            rec_ids_value(&wizard.recs("template_id").await?)?,
                        ],
                        &vals! {
                            "invoice_edi_format": wizard.get("invoice_edi_format").await?,
                            "extra_edis": or_empty_object(&wizard.get("extra_edis").await?),
                            "pdf_report": rec_ids_value(&wizard.recs("pdf_report_id").await?)?,
                        },
                    )
                    .await?,
            );
            // `+ manual_attachments_data`
            let mut combined = widget.as_slice().unwrap_or(&[]).to_vec();
            combined.extend(manual_attachments_data);
            wizard.set("mail_attachments_widget", Value::from_vec(combined)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_res_ids(self)` (account_move_send_wizard.py:256),
    /// `@api.depends('template_id')` — similar of mail.compose.message.
    pub async fn _compute_res_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            // Python: `wizard.res_ids = wizard.move_id.ids` — a Text field
            // stores the stringified list ("[7]").
            let mv = wizard.recs("move_id").await?;
            wizard.set("res_ids", Value::from_vec(ids_list_value_of(&mv))).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_model(self)` (account_move_send_wizard.py:262),
    /// `@api.depends('template_id')` — similar of mail.compose.message.
    pub async fn _compute_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            if wizard.get("model").await?.is_truthy() {
                continue;
            }
            // `self.env.context.get('active_model')`
            let active_model = recs.env().context().get("active_model").cloned().unwrap_or(Value::Null);
            wizard.set("model", active_model).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_can_edit_body(self)` (account_move_send_wizard.py:270),
    /// `@api.depends('sending_methods')` — similar of mail.compose.message.
    pub async fn _compute_can_edit_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let sending_methods = record.get("sending_methods").await?;
            let can_edit_body = if !sending_methods.is_truthy() {
                // Python: the falsy `sending_methods` — False for the Boolean field
                Value::Bool(false)
            } else {
                Value::Bool(sending_methods.as_slice().unwrap_or(&[]).iter().any(|method| method.as_str() == Some("email")))
            };
            record.set("can_edit_body", can_edit_body).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_render_model(self)` (account_move_send_wizard.py:275),
    /// `@api.depends('model')` (fake trigger otherwise not computed in new
    /// mode) — override 'mail.composer.mixin'.
    pub async fn _compute_render_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("render_model", v!("account.move")).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_attachments_not_supported(self)` (account_move_send_wizard.py:328),
    /// `@api.depends('invoice_edi_format', 'mail_attachments_widget')`.
    pub async fn _compute_attachments_not_supported(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            wizard.set("attachments_not_supported", v!({})).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// CONSTRAINS
// ---------------------------------------------------------------------------

method! {
    /// `_check_move_id_constraints(self)` (account_move_send_wizard.py:337),
    /// `@api.constrains('move_id')`.
    pub async fn _check_move_id_constraints(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let move_ids = rec_ids_value(&wizard.recs("move_id").await?)?;
            recs.call("_check_move_constraints", &[move_ids], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// HELPERS
// ---------------------------------------------------------------------------

method! {
    /// `_get_selected_checkboxes(self, json_checkboxes)` (account_move_send_wizard.py:346),
    /// `@api.model`.
    pub async fn _get_selected_checkboxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let json_checkboxes = p.opt::<Value>("json_checkboxes")?
            .ok_or_else(|| OdooError::internal("_get_selected_checkboxes() missing 1 required positional argument: 'json_checkboxes'"))?;
        p.done()?;
        if !json_checkboxes.is_truthy() {
            return Ok(Ret::Value(v!({})));
        }
        let items = json_checkboxes.as_object().ok_or_else(|| {
            OdooError::internal(format!("'{}' object has no attribute 'items'", json_checkboxes.type_name()))
        })?;
        let mut selected = Vec::new();
        for (checkbox_key, checkbox_vals) in items {
            if req_key(checkbox_vals, "checked")?.is_truthy() {
                selected.push(Value::from(checkbox_key.as_str()));
            }
        }
        Ok(Ret::Value(Value::from_vec(selected)))
    }
}

method! {
    /// The `selection` lambda of `invoice_edi_format` (account_move_send_wizard.py:43):
    /// `lambda self: self.env['res.partner']._fields['invoice_edi_format'].selection`
    /// — the selection of the partner field, read from the registry like the
    /// lambda reads the field attribute. Registered as a method so the
    /// selection machinery (`SelectionSpec::Method`) can call it.
    pub async fn _selection_invoice_edi_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let class = recs
            .env()
            .registry()
            .get_model("res.partner")
            .map_err(|_| OdooError::internal("model 'res.partner' is not loaded"))?;
        let field = class
            .get_field("invoice_edi_format")
            .map_err(|_| OdooError::internal("res.partner has no field 'invoice_edi_format'"))?;
        let FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } = &field.args else {
            todo!("TODO(port): account_move_send_wizard.py:43 res.partner carries a method selection for invoice_edi_format")
        };
        Ok(Ret::Value(Value::from_vec(pairs.iter().map(|(key, label)| {
            Value::Tuple(vec![Value::from(key.as_str()), Value::from(label.as_str())])
        }).collect::<Vec<_>>())))
    }
}
